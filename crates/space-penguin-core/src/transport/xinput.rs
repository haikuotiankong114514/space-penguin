use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::{encode_global_setting_codes, reassemble_chunks, ControllerTransport};
use crate::model::{ConnectionMode, ControllerModel, DeviceInfo, Slot};
use crate::protocol::frame::{self, xinput};
use crate::protocol::{
    is_apex4_device_id, is_apex4_xinput_serial, is_direwolf4_device_id, is_direwolf4_xinput_serial,
    is_vader4_device_id, Apex4Settings, GlobalSettings, RawFlashBlob, CHUNK_DATA_LEN, NEW_LED_LEN,
    NEW_LED_PACKAGES, PID_XINPUT, RESPONSE_LEN, V30_CONFIG_LEN, V30_PACKAGES, V31_CONFIG_READ_LEN,
    V31_CONFIG_WRITE_LEN, V31_READ_PACKAGES, VID_XINPUT,
};
use crate::{Error, Result};

const READ_TIMEOUT: Duration = Duration::from_millis(100);
const QUERY_TIMEOUT: Duration = Duration::from_millis(1200);
const QUERY_ATTEMPTS: usize = 3;

/// Opt-in timing trace for transport debugging (`SPACE_PENGUIN_TRACE=1` or `VADER4_TRACE=1`).
fn trace(msg: impl FnOnce() -> String) {
    if std::env::var_os("SPACE_PENGUIN_TRACE").is_some()
        || std::env::var_os("VADER4_TRACE").is_some()
    {
        eprintln!(
            "[trace {:?}] {}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() % 100_000)
                .unwrap_or(0),
            msg()
        );
    }
}
#[cfg(not(test))]
const DONGLE_READY_TIMEOUT: Duration = Duration::from_secs(20);
#[cfg(test)]
const DONGLE_READY_TIMEOUT: Duration = Duration::from_millis(200);
#[cfg(not(test))]
const TRANSFER_TIMEOUT: Duration = Duration::from_millis(3000);
#[cfg(test)]
const TRANSFER_TIMEOUT: Duration = Duration::from_millis(40);
const CHUNK_ACK_TIMEOUT: Duration = Duration::from_millis(400);
#[cfg(not(test))]
const SETTING_WRITE_GAP: Duration = Duration::from_millis(100);
#[cfg(test)]
const SETTING_WRITE_GAP: Duration = Duration::from_millis(0);
#[cfg(not(test))]
const CONFIG_TO_LED_SETTLE: Duration = Duration::from_millis(500);
#[cfg(test)]
const CONFIG_TO_LED_SETTLE: Duration = Duration::from_millis(0);

/// Ignore exact retransmissions, reject conflicting or out-of-range data.
fn record_chunk(
    chunks: &mut BTreeMap<u8, [u8; CHUNK_DATA_LEN]>,
    index: u8,
    bytes: [u8; CHUNK_DATA_LEN],
    count: usize,
    label: &str,
) -> Result<()> {
    if usize::from(index) >= count {
        return Err(Error::Protocol(format!(
            "unexpected {label} chunk {index}/{count}"
        )));
    }
    if chunks.get(&index).is_some_and(|prev| *prev != bytes) {
        return Err(Error::Protocol(format!(
            "conflicting {label} chunk {index}"
        )));
    }
    chunks.insert(index, bytes);
    Ok(())
}

/// Low-level interrupt pipe abstraction for wired XInput (`0xA5`) communication.
pub trait XInputPipe {
    fn write_cmd(&mut self, packet: &[u8]) -> Result<()>;
    fn read_report(&mut self, timeout: Duration) -> Result<Option<[u8; RESPONSE_LEN]>>;
}

/// Platform-independent wired XInput session over any [`XInputPipe`].
pub struct XInputSession<P: XInputPipe> {
    pipe: P,
    info: DeviceInfo,
    /// Stable identity for this session. A receiver's serial identifies the
    /// receiver model only; a different pad can appear without a USB detach.
    identity: Option<(u8, [u8; 4], bool)>,
    /// `true` for controllers using the shorter V3.0 (`790` B) config layout (Apex 4).
    v30_layout: bool,
    /// Connected through the 2.4 GHz dongle (`"Flydigi VADER3"`).
    via_dongle: bool,
    /// The controller identified itself as a supported model. Through the dongle this is only
    /// known after `GamePadInfo`; profile and settings writes are refused until then.
    known_model: bool,
    /// User opted in to changes through the dongle.
    wireless_writes: bool,
}

impl<P: XInputPipe> XInputSession<P> {
    fn unverified(pipe: P, serial: Option<String>) -> Self {
        let via_dongle = serial
            .as_deref()
            .is_some_and(crate::protocol::is_dongle_xinput_serial);
        Self {
            pipe,
            info: DeviceInfo {
                model: "Unverified Flydigi controller".to_string(),
                controller_model: ControllerModel::Unknown,
                firmware_version: "unknown".to_string(),
                active_slot: Slot::Slot1,
                mode: if via_dongle {
                    ConnectionMode::WirelessDongle
                } else {
                    ConnectionMode::WiredXInput
                },
                serial,
                vid: VID_XINPUT,
                pid: PID_XINPUT,
            },
            identity: None,
            v30_layout: false,
            via_dongle,
            known_model: false,
            wireless_writes: false,
        }
    }

    /// Compatibility constructor. A failed handshake leaves a non-writable
    /// session. Real USB discovery uses try_new to surface the original error.
    pub fn new(pipe: P, serial: Option<String>) -> Self {
        let mut session = Self::unverified(pipe, serial);
        let _ = session.query_device_metadata();
        session
    }

    /// Do not infer the model or active slot from the generic Xbox VID/PID,
    /// a USB serial alone, or a controller that did not reply.
    pub fn try_new(pipe: P, serial: Option<String>) -> Result<Self> {
        let mut session = Self::unverified(pipe, serial);
        session.query_device_metadata()?;
        session.check_known_model()?;
        Ok(session)
    }

    fn check_identity(&mut self, id: u8, uid: [u8; 4], wired: bool) -> Result<()> {
        if self
            .identity
            .is_some_and(|previous| previous != (id, uid, wired))
        {
            self.known_model = false;
            self.wireless_writes = false;
            return Err(Error::Transport(
                "XInput controller or connection changed. Reconnect, read the profile again and retry.".into(),
            ));
        }
        Ok(())
    }

    fn query_device_metadata(&mut self) -> Result<()> {
        let info = self.request(&xinput::cmd_gamepad_info(), |resp| match *resp {
            xinput::XInputResponse::GamePadInfo {
                device_id,
                mac,
                fw_major,
                fw_minor,
                wired,
                active_slot_idx,
                ..
            } => Some((device_id, mac, fw_major, fw_minor, wired, active_slot_idx)),
            _ => None,
        })?;
        let (device_id, mac, fw_major, fw_minor, wired, active_slot_idx) = info
            .ok_or_else(|| Error::Transport(
                "No XInput GamePadInfo reply. Power on and pair the controller, or try wired DInput via a USB data cable.".into()
            ))?;
        self.check_identity(device_id, mac, wired)?;
        let slot = Slot::try_from(active_slot_idx.saturating_add(1)).map_err(Error::Protocol)?;
        let model = if is_apex4_device_id(device_id) {
            ControllerModel::Apex4
        } else if is_direwolf4_device_id(device_id) {
            ControllerModel::Direwolf4
        } else if is_vader4_device_id(device_id) {
            ControllerModel::Vader4Pro
        } else {
            ControllerModel::Unknown
        };
        let serial_matches = self.info.serial.as_deref().is_some_and(|s| {
            crate::protocol::is_dongle_xinput_serial(s)
                || match model {
                    ControllerModel::Vader4Pro => crate::protocol::is_vader4_xinput_serial(s),
                    ControllerModel::Apex4 => is_apex4_xinput_serial(s),
                    ControllerModel::Direwolf4 => is_direwolf4_xinput_serial(s),
                    ControllerModel::Unknown => false,
                }
        });
        self.via_dongle |= !wired;
        if self.via_dongle {
            self.info.mode = ConnectionMode::WirelessDongle;
        }
        self.v30_layout = model == ControllerModel::Apex4;
        let suffix = if self.via_dongle { ", via dongle" } else { "" };
        self.info.controller_model = model;
        self.info.model = match model {
            ControllerModel::Apex4 => format!("Flydigi Apex 4 (DeviceId {device_id}{suffix})"),
            ControllerModel::Direwolf4 => {
                format!("Flydigi Direwolf 4 (DeviceId {device_id}{suffix})")
            }
            ControllerModel::Vader4Pro => {
                format!("Flydigi Vader 4 Pro (DeviceId {device_id}{suffix})")
            }
            ControllerModel::Unknown => {
                format!("Flydigi Controller (DeviceId {device_id}{suffix})")
            }
        };
        if !serial_matches {
            self.known_model = false;
            self.info.controller_model = ControllerModel::Unknown;
            return Err(Error::Transport(format!(
                "XInput serial does not match GamePadInfo DeviceId {device_id}. Refusing to use this controller."
            )));
        }
        self.info.firmware_version = format!(
            "{}.{}.{}.{}",
            fw_minor >> 4,
            fw_minor & 0x0F,
            fw_major >> 4,
            fw_major & 0x0F
        );
        self.info.active_slot = slot;
        self.identity = Some((device_id, mac, wired));
        self.known_model = model != ControllerModel::Unknown;
        Ok(())
    }

    /// On Vader 4 Pro the last 10 bytes contain motion-curve data. A lost
    /// final packet must not silently turn a full backup into a short one.
    fn config_read_packages(&self) -> usize {
        if self.v30_layout {
            V30_PACKAGES
        } else {
            V31_READ_PACKAGES
        }
    }

    /// Sends an idempotent query and waits for a matching reply, re-sending up to
    /// [`QUERY_ATTEMPTS`] times. Over the 2.4 GHz dongle a command occasionally gets no reply.
    fn request<R>(
        &mut self,
        packet: &[u8],
        mut pick: impl FnMut(&xinput::XInputResponse) -> Option<R>,
    ) -> Result<Option<R>> {
        for _ in 0..QUERY_ATTEMPTS {
            self.send_safe(packet)?;
            let deadline = Instant::now() + QUERY_TIMEOUT;
            while Instant::now() < deadline {
                if let Some(resp) = self.read_packet()? {
                    if let Some(r) = pick(&resp) {
                        return Ok(Some(r));
                    }
                }
            }
        }
        Ok(None)
    }

    fn send_safe(&mut self, packet: &[u8]) -> Result<()> {
        frame::validate_safe_command(packet)?;
        self.pipe.write_cmd(packet)
    }

    fn read_packet(&mut self) -> Result<Option<xinput::XInputResponse>> {
        let Some(buf) = self.pipe.read_report(READ_TIMEOUT)? else {
            return Ok(None);
        };
        Ok(xinput::parse_response(&buf))
    }

    fn await_ack<F>(&mut self, timeout: Duration, mut pred: F) -> Result<bool>
    where
        F: FnMut(&xinput::XInputResponse) -> bool,
    {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(resp) = self.read_packet()? {
                if pred(&resp) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Sends a (re-sendable) start command until it is acknowledged; re-sending restarts the
    /// write session. Over the 2.4 GHz dongle an occasional command gets no reply.
    fn send_until_ack<F>(&mut self, label: &str, packet: &[u8], mut is_ack: F) -> Result<()>
    where
        F: FnMut(&xinput::XInputResponse) -> bool,
    {
        for _ in 0..QUERY_ATTEMPTS {
            self.send_safe(packet)?;
            if self.await_ack(QUERY_TIMEOUT, &mut is_ack)? {
                return Ok(());
            }
        }
        Err(Error::Transport(format!(
            "no acknowledgement for {label} after {QUERY_ATTEMPTS} attempts"
        )))
    }

    fn send_chunk_with_retry<F>(
        &mut self,
        label: &str,
        pkg_idx: u8,
        packet: &[u8],
        mut is_ack: F,
    ) -> Result<()>
    where
        F: FnMut(&xinput::XInputResponse) -> bool,
    {
        for retry in 0..3 {
            self.send_safe(packet)?;
            if self.await_ack(CHUNK_ACK_TIMEOUT, &mut is_ack)? {
                if retry > 0 {
                    trace(|| format!("{label} chunk {pkg_idx} acked after {retry} re-send(s)"));
                }
                return Ok(());
            }
        }
        trace(|| format!("{label} chunk {pkg_idx} NOT acked"));
        Err(Error::Transport(format!(
            "failed writing XInput {label} chunk {pkg_idx}"
        )))
    }

    /// Apex 4 and Direwolf 4 make any slot they read or write the active profile. Returns the slot
    /// that was active beforehand so it can be switched back; `None` on other models.
    fn active_slot_idx_before_transfer(&mut self) -> Result<Option<Slot>> {
        let changes_slot = matches!(
            self.info.controller_model,
            ControllerModel::Apex4 | ControllerModel::Direwolf4
        );
        if changes_slot || self.via_dongle {
            self.refresh_device_info()?;
        }
        Ok(changes_slot.then_some(self.info.active_slot))
    }

    /// The only implicit switch: restore the slot that Apex/Direwolf firmware
    /// changed as a side effect of reading a different profile. Never do this
    /// if a new pad has since paired to the same receiver.
    fn restore_active_slot(&mut self, previous: Option<Slot>, touched: Slot) -> Result<()> {
        let Some(previous) = previous.filter(|slot| *slot != touched) else {
            return Ok(());
        };
        self.check_known_model()?;
        self.switch_slot(previous)
    }

    fn switch_slot(&mut self, slot: Slot) -> Result<()> {
        if self.via_dongle {
            self.refresh_device_info()?;
        }
        let slot_idx = slot.as_u8() - 1;
        let status = self.request(&xinput::cmd_switch_config(slot_idx), |resp| match *resp {
            xinput::XInputResponse::SwitchConfigAck { status } => Some(status),
            _ => None,
        })?;
        match status {
            Some(s) if s == self.switch_ok_status() => {
                self.info.active_slot = slot;
                Ok(())
            }
            Some(_) => Err(Error::Transport(format!(
                "controller rejected switching to {slot}"
            ))),
            None => Err(Error::Transport(format!("timed out switching to {slot}"))),
        }
    }

    /// Never issue state-changing commands without a verified controller.
    fn check_known_model(&self) -> Result<()> {
        if self.known_model {
            Ok(())
        } else {
            Err(Error::Transport(format!(
                "refusing to write: {} did not identify as a supported controller \
                 (is it switched on and paired with the dongle?)",
                self.info.model
            )))
        }
    }

    fn check_write_access(&self) -> Result<()> {
        self.check_known_model()?;
        if self.via_dongle && !self.wireless_writes {
            return Err(Error::Transport(
                "Wireless changes require explicit permission. Use a USB cable or enable 2.4 GHz writes (--wireless).".into(),
            ));
        }
        Ok(())
    }

    /// Never write a profile in one layout to a controller using the other.
    fn check_write_layout(&self, blob: &RawFlashBlob) -> Result<()> {
        self.check_known_model()?;
        if self.v30_layout {
            if blob.bytes.len() != V30_CONFIG_LEN {
                return Err(Error::Protocol(format!(
                    "cannot write {} config bytes to {}; it uses the {V30_CONFIG_LEN}-byte V3.0 layout",
                    blob.bytes.len(),
                    self.info.model
                )));
            }
        } else if !matches!(blob.bytes.len(), V31_CONFIG_WRITE_LEN | V31_CONFIG_READ_LEN) {
            return Err(Error::Protocol(format!(
                "cannot write {} config bytes; expected {V31_CONFIG_WRITE_LEN} or {V31_CONFIG_READ_LEN}",
                blob.bytes.len()
            )));
        }
        if self.info.capabilities().has_rgb_lighting
            && blob
                .led_bytes
                .as_ref()
                .is_some_and(|led| led.len() != NEW_LED_LEN)
        {
            return Err(Error::Protocol(format!("expected {NEW_LED_LEN} LED bytes")));
        }
        Ok(())
    }

    /// Over the 2.4 GHz dongle: poll `GamePadInfo` until the controller answers again
    /// (it goes quiet for several seconds while saving a slot). No-op over the cable.
    fn wait_until_ready(&mut self) -> Result<()> {
        if !self.via_dongle {
            return Ok(());
        }
        let started = Instant::now();
        let deadline = started + DONGLE_READY_TIMEOUT;
        let mut attempts = 0;
        while Instant::now() < deadline {
            attempts += 1;
            self.send_safe(&xinput::cmd_gamepad_info())?;
            let answered = Instant::now() + Duration::from_millis(1000);
            while Instant::now() < answered {
                if let Some(xinput::XInputResponse::GamePadInfo {
                    device_id,
                    mac,
                    wired,
                    ..
                }) = self.read_packet()?
                {
                    self.check_identity(device_id, mac, wired)?;
                    trace(|| format!("ready after {attempts} attempt(s), {:?}", started.elapsed()));
                    return Ok(());
                }
            }
        }
        trace(|| format!("NOT ready after {attempts} attempts"));
        Err(Error::Transport(
            "the controller stopped answering through the wireless dongle".into(),
        ))
    }

    /// Reads `slot` back and compares the written prefix with what was sent.
    fn verify_slot(&mut self, slot: Slot, blob: &RawFlashBlob, write_len: usize) -> Result<()> {
        let mut back = self.read_raw_slot_inner(slot);
        for _ in 1..QUERY_ATTEMPTS {
            if back.is_ok() {
                break;
            }
            back = self.read_raw_slot_inner(slot);
        }
        let back = back?;
        let bytes_ok = back.bytes.len() >= write_len
            && blob.bytes.len() >= write_len
            && back.bytes[..write_len] == blob.bytes[..write_len];
        let led_ok = !self.info.capabilities().has_rgb_lighting
            || blob.led_bytes.is_none()
            || back.led_bytes == blob.led_bytes;
        if bytes_ok && led_ok {
            Ok(())
        } else {
            Err(Error::Transport(format!(
                "{slot} read back different from what was written"
            )))
        }
    }

    /// Status byte the controller returns in `SwitchConfigAck` on success.
    fn switch_ok_status(&self) -> u8 {
        match self.info.controller_model {
            ControllerModel::Apex4 | ControllerModel::Direwolf4 => 1,
            _ => 0,
        }
    }

    fn read_raw_slot_inner(&mut self, slot: Slot) -> Result<RawFlashBlob> {
        let slot_idx = slot.as_u8() - 1;
        self.send_safe(&xinput::cmd_read_config(slot_idx))?;

        let full_packages = self.config_read_packages();
        let mut cfg_chunks: BTreeMap<u8, [u8; CHUNK_DATA_LEN]> = BTreeMap::new();
        let deadline = Instant::now() + TRANSFER_TIMEOUT;
        while Instant::now() < deadline {
            if let Some(xinput::XInputResponse::ConfigChunk { pkg_idx, data }) =
                self.read_packet()?
            {
                // The controller/dongle may still repeat the last chunk of an earlier
                // transfer; only collect once this transfer's first chunk has arrived.
                if pkg_idx != 0 && cfg_chunks.is_empty() {
                    continue;
                }
                record_chunk(&mut cfg_chunks, pkg_idx, data, full_packages, "config")?;
                if cfg_chunks.len() >= full_packages {
                    break;
                }
            }
        }
        let config_bytes = reassemble_chunks(&cfg_chunks, full_packages, "config")?;

        if !self.info.capabilities().has_rgb_lighting {
            return Ok(RawFlashBlob::new(config_bytes));
        }

        self.send_safe(&xinput::cmd_read_led(slot_idx))?;
        let mut led_chunks: BTreeMap<u8, [u8; CHUNK_DATA_LEN]> = BTreeMap::new();
        let led_deadline = Instant::now() + TRANSFER_TIMEOUT;
        while Instant::now() < led_deadline {
            if let Some(xinput::XInputResponse::LedChunk { pkg_idx, data }) = self.read_packet()? {
                if pkg_idx != 0 && led_chunks.is_empty() {
                    continue;
                }
                record_chunk(&mut led_chunks, pkg_idx, data, NEW_LED_PACKAGES, "LED")?;
                if led_chunks.len() >= NEW_LED_PACKAGES {
                    break;
                }
            }
        }

        // An RGB model always has an LED block. Treat a short read as a
        // transport error so backups never lose the lighting configuration.
        let led_bytes = reassemble_chunks(&led_chunks, NEW_LED_PACKAGES, "LED")?;
        Ok(RawFlashBlob::with_led(config_bytes, led_bytes))
    }

    fn write_len_for_blob(&self, blob: &RawFlashBlob) -> usize {
        if self.v30_layout {
            V30_CONFIG_LEN
        } else if blob.bytes.len() >= V31_CONFIG_READ_LEN {
            V31_CONFIG_READ_LEN
        } else {
            V31_CONFIG_WRITE_LEN
        }
    }

    fn write_raw_slot_inner(&mut self, slot: Slot, blob: &RawFlashBlob) -> Result<usize> {
        self.check_write_layout(blob)?;

        let write_len = self.write_len_for_blob(blob);
        let pkg_count = (write_len / CHUNK_DATA_LEN) as u8;
        let slot_idx = slot.as_u8() - 1;
        trace(|| format!("start config write: {pkg_count} chunks to {slot}"));
        self.send_until_ack(
            "start config write",
            &xinput::cmd_start_write_config(pkg_count, slot_idx),
            |r| matches!(r, xinput::XInputResponse::StartWriteConfigAck),
        )?;

        for (idx, slice) in blob.bytes[..write_len]
            .chunks_exact(CHUNK_DATA_LEN)
            .enumerate()
        {
            let mut chunk = [0u8; CHUNK_DATA_LEN];
            chunk.copy_from_slice(slice);
            let pkg_idx = idx as u8;
            let expected_ack = pkg_idx.saturating_add(1);
            let pkt = xinput::cmd_write_config_chunk(pkg_idx, &chunk);
            self.send_chunk_with_retry("config", pkg_idx, &pkt, |r| {
                matches!(r, xinput::XInputResponse::WriteConfigChunkAck { pkg_idx: p } if *p == expected_ack)
            })?;
        }

        // Wait for the MCU to commit the config block before starting an LED write or
        // switching back to the previous active slot (Direwolf 4 skips LED writes).
        if !CONFIG_TO_LED_SETTLE.is_zero() {
            std::thread::sleep(CONFIG_TO_LED_SETTLE);
        }

        if self.info.capabilities().has_rgb_lighting {
            if let Some(led) = &blob.led_bytes {
                if led.len() == NEW_LED_LEN {
                    trace(|| "start LED write".to_string());
                    self.send_until_ack(
                        "start LED write",
                        &xinput::cmd_start_write_led(slot_idx, NEW_LED_PACKAGES as u8),
                        |r| matches!(r, xinput::XInputResponse::StartWriteLedAck),
                    )?;

                    for (idx, slice) in led.chunks_exact(CHUNK_DATA_LEN).enumerate() {
                        let mut chunk = [0u8; CHUNK_DATA_LEN];
                        chunk.copy_from_slice(slice);
                        let pkg_idx = idx as u8;
                        let expected_ack = pkg_idx.saturating_add(1);
                        let pkt = xinput::cmd_write_led_chunk(pkg_idx, &chunk);
                        self.send_chunk_with_retry("LED", pkg_idx, &pkt, |r| {
                            matches!(r, xinput::XInputResponse::WriteLedChunkAck { pkg_idx: p } if *p == expected_ack)
                        })?;
                    }
                }
            }
        }

        Ok(write_len)
    }
}

impl<P: XInputPipe> ControllerTransport for XInputSession<P> {
    fn device_info(&self) -> Result<DeviceInfo> {
        Ok(self.info.clone())
    }

    fn refresh_device_info(&mut self) -> Result<DeviceInfo> {
        self.query_device_metadata()?;
        self.check_known_model()?;
        self.device_info()
    }

    fn controller_uid(&self) -> Option<[u8; 4]> {
        self.identity.map(|(_, mac, _)| mac)
    }

    fn read_raw_slot(&mut self, slot: Slot) -> Result<RawFlashBlob> {
        // Through the dongle the layout is only known once the controller identified itself.
        self.check_known_model()?;
        let prev = self.active_slot_idx_before_transfer()?;
        let mut result = self.read_raw_slot_inner(slot);
        for _ in 1..QUERY_ATTEMPTS {
            if result.is_ok() {
                break;
            }
            result = self.read_raw_slot_inner(slot);
        }
        self.restore_active_slot(prev, slot)?;
        result
    }

    fn write_raw_slot(&mut self, slot: Slot, blob: &RawFlashBlob) -> Result<()> {
        self.check_write_layout(blob)?;
        self.check_write_access()?;
        // Over the dongle the controller stops answering for a few seconds after a write
        // while it saves; commands sent in that window are lost (verified on an Apex 4).
        self.wait_until_ready()?;
        let prev = self.active_slot_idx_before_transfer()?;
        let write_res = self.write_raw_slot_inner(slot, blob);
        let mut result: Result<()> = if self.via_dongle {
            write_res
                .and_then(|write_len| {
                    self.wait_until_ready()?;
                    self.verify_slot(slot, blob, write_len)
                })
                .map_err(|e| {
                    Error::Transport(format!(
                        "Wireless write to {slot} failed ({e}). The profile may be incomplete. Reconnect by USB cable, read it again and restore a verified backup if needed."
                    ))
                })
        } else {
            write_res.map(|_| ())
        };
        if self.via_dongle {
            if result.is_ok() {
                if let Err(e) = self.wait_until_ready() {
                    result = Err(e);
                }
            } else {
                let _ = self.wait_until_ready();
            }
        }
        if result.is_ok() {
            self.restore_active_slot(prev, slot)?;
            Ok(())
        } else {
            let _ = self.restore_active_slot(prev, slot);
            result
        }
    }

    fn allow_wireless_writes(&mut self, allow: bool) {
        self.wireless_writes = allow;
    }

    fn save_flash(&mut self) -> Result<()> {
        self.check_write_access()?;
        self.wait_until_ready()?;
        trace(|| "save_flash".to_string());
        self.send_safe(&xinput::cmd_open_key_map())?;
        self.send_safe(&xinput::cmd_close_macro())?;
        self.wait_until_ready()
    }

    fn set_active_slot(&mut self, slot: Slot) -> Result<()> {
        self.check_write_access()?;
        self.switch_slot(slot)
    }

    fn upload_screen_frames(
        &mut self,
        frames: &[Vec<u8>],
        interval_ms: u32,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        use crate::protocol::screen;
        self.check_write_access()?;
        if !self.v30_layout {
            return Err(Error::Transport(format!(
                "screen upload is not supported on {}",
                self.info.model
            )));
        }
        if self.via_dongle {
            // Space Station only uploads screen images over a cable; a wireless dropout
            // mid-upload could leave a half-written image.
            return Err(Error::Transport(
                "screen upload needs the USB cable; it is disabled over the wireless dongle".into(),
            ));
        }
        let plan = screen::upload_plan(frames, interval_ms)?;
        let total = plan.len();
        for (done, (packet, expected)) in plan.iter().enumerate() {
            // Space Station timeouts: start/finish 500 ms, data 1 s, end 30 s; 3 attempts each.
            let timeout = match expected.cmd {
                screen::CMD_DATA => Duration::from_millis(1000),
                screen::CMD_END => Duration::from_secs(30),
                _ => Duration::from_millis(500),
            };
            let mut acked = false;
            for _attempt in 0..3 {
                self.send_safe(packet)?;
                let deadline = Instant::now() + timeout;
                while Instant::now() < deadline {
                    let Some(report) = self.pipe.read_report(READ_TIMEOUT)? else {
                        continue;
                    };
                    let Some(ack) = screen::parse_ack(&report) else {
                        continue;
                    };
                    if ack.cmd != expected.cmd
                        || (ack.cmd == screen::CMD_DATA && ack.offset != expected.offset)
                    {
                        continue;
                    }
                    if !ack.ok {
                        return Err(Error::Transport(format!(
                            "controller rejected screen upload step 0x{:02X} (offset {}) at packet {done}/{total}",
                            ack.cmd, ack.offset
                        )));
                    }
                    acked = true;
                    break;
                }
                if acked {
                    break;
                }
            }
            // Apex 4 FW 6.8.3.7 ends the upload session on Finish without acknowledging it
            // (every frame was already committed by its acknowledged End step).
            if !acked && expected.cmd != screen::CMD_FINISH {
                return Err(Error::Transport(format!(
                    "no acknowledgement for screen upload step 0x{:02X} at packet {done}/{total}",
                    expected.cmd
                )));
            }
            progress(done + 1, total);
        }
        Ok(())
    }

    fn set_trigger_effect(
        &mut self,
        side: crate::model::TriggerSide,
        effect: &crate::model::LiveTriggerEffect,
    ) -> Result<()> {
        if !self.v30_layout {
            return Err(Error::Transport(format!(
                "live trigger effects are not supported on {}",
                self.info.model
            )));
        }
        self.check_write_access()?;
        if self.via_dongle {
            self.refresh_device_info()?;
        }
        // Preview (apply = 0), like Space Station's adapter-game path: nothing is stored.
        self.send_safe(&xinput::cmd_force_trigger(side, effect, false))
    }

    fn read_apex4_settings(&mut self) -> Result<Option<Apex4Settings>> {
        if !self.v30_layout {
            return Ok(None);
        }
        let sleep = self.request(&xinput::cmd_read_sleep_settings(), |resp| match *resp {
            xinput::XInputResponse::SleepSettings {
                sleep_timeout_min,
                quick_switch_config,
            } => Some((sleep_timeout_min, quick_switch_config)),
            _ => None,
        })?;
        let Some((sleep_timeout_min, quick_switch_config)) = sleep else {
            return Err(Error::Transport(
                "timed out reading Apex 4 sleep settings (A5 30 04)".into(),
            ));
        };

        let status_bar = self.request(&xinput::cmd_read_screen_settings(), |resp| match *resp {
            xinput::XInputResponse::ScreenSettings {
                status_bar_always_on,
            } => Some(status_bar_always_on),
            _ => None,
        })?;
        // The 2.4 GHz dongle does not relay the screen-settings query.
        Ok(Some(Apex4Settings {
            sleep_timeout_min,
            quick_switch_config,
            status_bar_always_on: status_bar,
        }))
    }

    /// Writes only the settings that differ from the controller's current values, then reads
    /// them back: the vendor setters have no acknowledgement.
    fn write_apex4_settings(&mut self, settings: &Apex4Settings) -> Result<()> {
        if !self.v30_layout {
            return Err(Error::Transport(format!(
                "Apex 4 settings are not supported on {}",
                self.info.model
            )));
        }
        settings.validate()?;
        self.check_write_access()?;
        if self.via_dongle {
            self.refresh_device_info()?;
        }
        let current = self
            .read_apex4_settings()?
            .ok_or_else(|| Error::Transport("controller did not return Apex 4 settings".into()))?;
        let mut cmds = Vec::new();
        if current.sleep_timeout_min != settings.sleep_timeout_min {
            cmds.push(xinput::cmd_set_sleep_time(settings.sleep_timeout_min));
        }
        if current.quick_switch_config != settings.quick_switch_config {
            cmds.push(xinput::cmd_set_quick_switch(settings.quick_switch_config));
        }
        match (current.status_bar_always_on, settings.status_bar_always_on) {
            (Some(now), Some(wanted)) if now != wanted => {
                cmds.push(xinput::cmd_set_status_bar_always_on(wanted));
            }
            (None, Some(_)) => {
                return Err(Error::Transport(
                    "the screen status bar setting is not available here (over the wireless \
                     dongle it can only be changed with the USB cable)"
                        .into(),
                ));
            }
            _ => {}
        }
        if cmds.is_empty() {
            return Ok(());
        }
        for cmd in cmds {
            self.send_safe(&cmd)?;
            std::thread::sleep(SETTING_WRITE_GAP);
        }
        let after = self
            .read_apex4_settings()?
            .ok_or_else(|| Error::Transport("controller did not return Apex 4 settings".into()))?;
        let wanted = Apex4Settings {
            status_bar_always_on: settings.status_bar_always_on.or(after.status_bar_always_on),
            ..*settings
        };
        if after != wanted {
            return Err(Error::Transport(format!(
                "controller did not apply all settings: wanted {settings:?}, read back {after:?}"
            )));
        }
        Ok(())
    }

    fn read_global_settings(&mut self) -> Result<Option<GlobalSettings>> {
        self.check_known_model()?;
        if self.v30_layout {
            // Apex 4 does not answer the XInput `80, 7` FuncSetConfig query.
            return Ok(None);
        }
        self.request(&xinput::cmd_get_func_config(), |resp| match resp {
            xinput::XInputResponse::FuncSettings { raw } => Some(GlobalSettings::from_bytes(raw)),
            _ => None,
        })
    }

    fn write_global_settings(&mut self, settings: &GlobalSettings) -> Result<()> {
        self.check_write_access()?;
        if self.via_dongle {
            self.refresh_device_info()?;
        }
        if self.v30_layout {
            return Err(Error::Transport(format!(
                "global settings are not supported on {} (FuncSetConfig is unverified on this model)",
                self.info.model
            )));
        }
        let (rate_wire, res_wire) = encode_global_setting_codes(settings)?;
        // No individual ACKs: minimize the number of commands in flight and
        // preserve unrecognized firmware values in untouched fields.
        let current = self
            .read_global_settings()?
            .ok_or_else(|| Error::Transport("missing XInput global settings".into()))?;
        super::validate_global_changes(&current, settings)?;
        let changes = [
            (
                current.trigger_anti_jitter != settings.trigger_anti_jitter,
                xinput::cmd_set_func_config(8, u8::from(!settings.trigger_anti_jitter)),
            ),
            (
                current.stick_auto_correct != settings.stick_auto_correct,
                xinput::cmd_set_func_config(9, u8::from(!settings.stick_auto_correct)),
            ),
            (
                current.polling_rate_hz != settings.polling_rate_hz,
                xinput::cmd_set_func_config(10, rate_wire),
            ),
            (
                current.stick_resolution_bits != settings.stick_resolution_bits,
                xinput::cmd_set_func_config(11, res_wire),
            ),
            (
                current.stick_center_sensitivity != settings.stick_center_sensitivity,
                xinput::cmd_set_func_config(13, settings.stick_center_sensitivity),
            ),
            (
                current.stick_rebounce_algorithm != settings.stick_rebounce_algorithm,
                xinput::cmd_set_func_config(14, u8::from(!settings.stick_rebounce_algorithm)),
            ),
            (
                current.round_type != settings.round_type,
                xinput::cmd_set_func_config(16, settings.round_type),
            ),
            (
                current.sleep_timeout_min != settings.sleep_timeout_min,
                xinput::cmd_set_sleep_time(settings.sleep_timeout_min),
            ),
        ];
        for (changed, cmd) in changes {
            if changed {
                self.send_safe(&cmd)?;
                std::thread::sleep(SETTING_WRITE_GAP);
            }
        }
        Ok(())
    }
}

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
pub use native::RusbXInputPipe;

#[cfg(all(feature = "usb", any(target_os = "linux", target_os = "macos")))]
mod native {
    use super::*;
    use crate::protocol::{is_dongle_xinput_serial, is_supported_xinput_serial, XINPUT_CMD_LEN};
    use rusb::{TransferType, UsbContext};

    const INTERFACE: u8 = 0;

    /// libusb interrupt pipes for a Flydigi USB pad or 2.4 GHz receiver.
    pub struct RusbXInputPipe {
        handle: rusb::DeviceHandle<rusb::Context>,
        ep_in: u8,
        ep_out: u8,
        captured: bool,
    }

    fn usb_error(stage: &str, err: rusb::Error) -> Error {
        let hint = match err {
            rusb::Error::NoDevice => "Reconnect the controller, then read its settings again.",
            rusb::Error::Access | rusb::Error::Busy | rusb::Error::NotFound => {
                "The interface may be owned by another app or the system driver. Close other controller tools or use wired DInput."
            }
            _ => "Try a USB data cable in DInput mode.",
        };
        Error::Transport(format!("XInput USB 045E:028E, {stage}: {err}. {hint}"))
    }

    /// Never resolve ties by enumeration order. Many owners leave the receiver
    /// plugged in while configuring a pad using the more reliable cable.
    fn choose_device(serials: &[&str]) -> Result<usize> {
        let mut preferred = None;
        let mut count = 0;
        let use_cable = serials.iter().any(|s| !is_dongle_xinput_serial(s));
        for (index, serial) in serials.iter().enumerate() {
            if use_cable && is_dongle_xinput_serial(serial) {
                continue;
            }
            preferred = Some(index);
            count += 1;
        }
        if count > 1 {
            return Err(Error::Transport(
                "Multiple Flydigi XInput devices. Disconnect the other gamepads or receivers before continuing.".into(),
            ));
        }
        preferred.ok_or(Error::DeviceNotFound)
    }

    /// Work on a single alternate setting. Do not pair an IN pipe from one
    /// interface with another interface's OUT pipe, or guess between endpoints.
    fn interrupt_pair(endpoints: impl Iterator<Item = (u8, u16)>) -> Option<(u8, u8)> {
        let (mut ep_in, mut ep_out) = (None, None);
        for (address, max_packet_size) in endpoints {
            if address & 0x0f == 0 || address & 0x70 != 0 {
                return None;
            }
            if address & 0x80 != 0 {
                if !(RESPONSE_LEN..=64).contains(&usize::from(max_packet_size))
                    || ep_in.replace(address).is_some()
                {
                    return None;
                }
            } else if usize::from(max_packet_size) < XINPUT_CMD_LEN
                || ep_out.replace(address).is_some()
            {
                return None;
            }
        }
        Some((ep_in?, ep_out?))
    }

    impl RusbXInputPipe {
        pub fn open() -> Result<(Self, Option<String>)> {
            Self::open_inner(false)
        }

        /// Explicit, one-operation authorization. Never used by ordinary discovery.
        #[cfg(target_os = "macos")]
        pub fn open_captured() -> Result<(Self, Option<String>)> {
            Self::open_inner(true)
        }

        fn open_inner(capture: bool) -> Result<(Self, Option<String>)> {
            let ctx = rusb::Context::new().map_err(|e| usb_error("initialize libusb", e))?;
            let devices = ctx.devices().map_err(|e| usb_error("enumerate", e))?;
            let mut candidates = Vec::new();
            let mut unreadable = None;
            for dev in devices.iter() {
                let Ok(desc) = dev.device_descriptor() else {
                    continue;
                };
                if desc.vendor_id() != VID_XINPUT || desc.product_id() != PID_XINPUT {
                    continue;
                }
                let handle = match dev.open() {
                    Ok(handle) => handle,
                    Err(e) => {
                        unreadable = Some(usb_error("open device", e));
                        continue;
                    }
                };
                // Ordinary Xbox controllers have the same VID/PID. Do not
                // claim an interface or send even a probe on that basis alone.
                let serial = match handle.read_serial_number_string_ascii(&desc) {
                    Ok(s) => s,
                    Err(e) => {
                        unreadable = Some(usb_error("read serial for identification", e));
                        continue;
                    }
                };
                if is_supported_xinput_serial(&serial) {
                    candidates.push((dev, handle, serial));
                }
            }
            let serials: Vec<_> = candidates.iter().map(|(_, _, s)| s.as_str()).collect();
            if let Some(error) = unreadable {
                // Do not fall back to a receiver when the cable may be busy.
                if serials.iter().all(|s| is_dongle_xinput_serial(s)) {
                    return Err(error);
                }
            }
            let index = choose_device(&serials)?;
            let (dev, handle, serial) = candidates.swap_remove(index);
            let config = dev
                .active_config_descriptor()
                .map_err(|e| usb_error("read active configuration", e))?;
            let (ep_in, ep_out) = config.interfaces()
                .filter(|iface| iface.number() == INTERFACE)
                .flat_map(|iface| iface.descriptors())
                .filter(|descriptor| descriptor.setting_number() == 0 && descriptor.class_code() == 0xff)
                .find_map(|descriptor| {
                    interrupt_pair(descriptor.endpoint_descriptors()
                        .filter(|ep| ep.transfer_type() == TransferType::Interrupt)
                        .map(|ep| (ep.address(), ep.max_packet_size())))
                })
                .ok_or_else(|| Error::Transport(
                    "No unambiguous XInput interrupt endpoints on interface 0. Use wired DInput.".into()
                ))?;

            // Linux xpad supports per-interface auto-detach. Darwin's libusb
            // capture may detach a whole device and force re-enumeration;
            // leave macOS in control and fail if interface 0 is unavailable.
            #[cfg(target_os = "linux")]
            let _ = handle.set_auto_detach_kernel_driver(true);
            let mut captured = false;
            if let Err(err) = handle.claim_interface(INTERFACE) {
                let in_use = matches!(err, rusb::Error::Access | rusb::Error::Busy);
                let supported = is_dongle_xinput_serial(&serial) || crate::protocol::is_vader4_xinput_serial(&serial);
                if !(in_use && supported) {
                    return Err(usb_error("claim interface 0", err));
                }
                if !capture {
                    return Err(usb_error("claim interface 0 [USB_CAPTURE_REQUIRED]", err));
                }
                // Only after VID/PID + serial + interface + endpoint checks.
                // The macOS backend captures this device, not the parent hub.
                handle.detach_kernel_driver(INTERFACE)
                    .map_err(|e| usb_error("macOS temporary USB capture", e))?;
                captured = true;
                if let Err(e) = handle.claim_interface(INTERFACE) {
                    let _ = handle.attach_kernel_driver(INTERFACE);
                    return Err(usb_error("claim captured interface 0", e));
                }
            }
            Ok((
                Self {
                    handle,
                    ep_in,
                    ep_out,
                    captured,
                },
                Some(serial),
            ))
        }
    }

    impl XInputPipe for RusbXInputPipe {
        fn write_cmd(&mut self, packet: &[u8]) -> Result<()> {
            frame::validate_safe_command(packet)?;
            let written = self
                .handle
                .write_interrupt(self.ep_out, packet, Duration::from_millis(500))
                .map_err(|e| usb_error("write interrupt", e))?;
            if written != packet.len() {
                return Err(Error::Transport(format!(
                    "short XInput interrupt write: {written} of {} bytes",
                    packet.len()
                )));
            }
            Ok(())
        }

        fn read_report(&mut self, timeout: Duration) -> Result<Option<[u8; RESPONSE_LEN]>> {
            let mut buf = [0u8; 64];
            match self.handle.read_interrupt(self.ep_in, &mut buf, timeout) {
                Ok(n) if n >= RESPONSE_LEN => {
                    let mut out = [0u8; RESPONSE_LEN];
                    out.copy_from_slice(&buf[..RESPONSE_LEN]);
                    Ok(Some(out))
                }
                Ok(_) | Err(rusb::Error::Timeout) => Ok(None),
                Err(e) => Err(usb_error("read interrupt", e)),
            }
        }
    }

    impl Drop for RusbXInputPipe {
        fn drop(&mut self) {
            let _ = self.handle.release_interface(INTERFACE);
            if self.captured {
                let _ = self.handle.attach_kernel_driver(INTERFACE);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn prefer_cable_and_reject_ambiguous_devices() {
            let dongle = "Flydigi VADER3";
            let pad = "Flydigi VADER4";
            assert!(matches!(choose_device(&[]), Err(Error::DeviceNotFound)));
            assert_eq!(choose_device(&[dongle, pad]).unwrap(), 1);
            assert_eq!(choose_device(&[pad, dongle]).unwrap(), 0);
            assert!(choose_device(&[pad, pad, dongle]).is_err());
            assert!(choose_device(&[dongle, dongle]).is_err());
        }

        #[test]
        fn require_one_usable_interrupt_pair() {
            let input = (0x81, 64);
            let output = (0x05, 64);
            assert_eq!(interrupt_pair([output, input].into_iter()), Some((0x81, 5)));
            assert_eq!(interrupt_pair([output].into_iter()), None);
            assert_eq!(
                interrupt_pair([input, output, (0x82, 64)].into_iter()),
                None
            );
            assert_eq!(interrupt_pair([input, (0x05, 8)].into_iter()), None);
            assert_eq!(interrupt_pair([(0x81, 16), output].into_iter()), None);
            assert_eq!(interrupt_pair([(0x80, 64), output].into_iter()), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::protocol::{DEVICE_ID_APEX4, DEVICE_ID_DIREWOLF4, DEVICE_ID_VADER4, XINPUT_PREFIX};

    struct MockXInputPipe {
        tx_log: Vec<Vec<u8>>,
        rx_queue: VecDeque<[u8; RESPONSE_LEN]>,
        device_id: u8,
        wired: u8,
        config_packages: usize,
        led_packages: usize,
        id_byte: u8,
        slot: u8,
        /// Apex 4 settings state: (sleep minutes, quick-switch, status bar raw byte)
        apex_settings: (u8, u8, u8),
    }

    impl MockXInputPipe {
        fn new() -> Self {
            Self {
                tx_log: Vec::new(),
                rx_queue: VecDeque::new(),
                device_id: DEVICE_ID_VADER4,
                wired: 1,
                config_packages: V31_READ_PACKAGES,
                led_packages: NEW_LED_PACKAGES,
                id_byte: 0xaa,
                slot: 2,
                apex_settings: (15, 0, 0),
            }
        }

        fn apex4() -> Self {
            Self {
                device_id: DEVICE_ID_APEX4,
                config_packages: V30_PACKAGES,
                ..Self::new()
            }
        }

        fn direwolf4(wired: bool) -> Self {
            Self {
                device_id: DEVICE_ID_DIREWOLF4,
                wired: u8::from(wired),
                config_packages: V31_READ_PACKAGES,
                ..Self::new()
            }
        }

        fn push_resp(&mut self, sub_cmd: u8, payload: &[u8]) {
            let mut pkt = [0u8; RESPONSE_LEN];
            pkt[14] = XINPUT_PREFIX;
            pkt[15] = sub_cmd;
            let len = payload.len().min(RESPONSE_LEN - 16);
            pkt[16..16 + len].copy_from_slice(&payload[..len]);
            self.rx_queue.push_back(pkt);
        }
    }

    impl XInputPipe for MockXInputPipe {
        fn write_cmd(&mut self, packet: &[u8]) -> Result<()> {
            let cmd = packet.to_vec();
            let sub = cmd[1];
            match sub {
                16 => self.push_resp(
                    16,
                    &[
                        self.device_id,
                        self.id_byte,
                        0xBB,
                        0xCC,
                        0xDD,
                        0x59,
                        0x69,
                        100,
                        1,
                        self.wired,
                        1,
                        self.slot,
                    ],
                ),
                33 => {
                    for idx in 0..self.config_packages as u8 {
                        let mut p = [idx; 11];
                        p[0] = idx;
                        self.push_resp(34, &p);
                    }
                }
                38 => {
                    for idx in 0..self.led_packages as u8 {
                        let mut p = [idx.wrapping_add(10); 11];
                        p[0] = idx;
                        self.push_resp(39, &p);
                    }
                }
                37 => self.push_resp(37, &[]),
                36 => self.push_resp(36, &[cmd[13].saturating_add(1)]),
                42 => self.push_resp(42, &[]),
                41 => self.push_resp(41, &[cmd[13].saturating_add(1)]),
                48 if self.device_id == DEVICE_ID_APEX4 => match cmd[2] {
                    4 => {
                        let (sleep, quick, _) = self.apex_settings;
                        self.push_resp(48, &[4, sleep, quick]);
                    }
                    2 => self.push_resp(48, &[2, self.apex_settings.2]),
                    5 => self.apex_settings.0 = cmd[3],
                    3 => self.apex_settings.2 = cmd[3],
                    _ => {}
                },
                162 if self.device_id == DEVICE_ID_APEX4 => self.apex_settings.1 = cmd[2],
                80 => match cmd[2] {
                    2 => self.push_resp(80, &[2, 0x00, 0x2A, cmd[3]]),
                    3 => self.push_resp(80, &[3, 1]),
                    5 => {
                        let ok = if matches!(self.device_id, DEVICE_ID_APEX4 | DEVICE_ID_DIREWOLF4)
                        {
                            1
                        } else {
                            0
                        };
                        self.push_resp(80, &[5, ok]);
                    }
                    7 => self.push_resp(80, &[7, 1, 0, 0, 15, 1, 2, 3, 14, 0, 1]),
                    _ => {}
                },
                _ => {}
            }
            self.tx_log.push(cmd);
            Ok(())
        }

        fn read_report(&mut self, _timeout: Duration) -> Result<Option<[u8; RESPONSE_LEN]>> {
            Ok(self.rx_queue.pop_front())
        }
    }

    #[test]
    fn xinput_session_reads_writes_saves_switches_and_configures_global() {
        let pipe = MockXInputPipe::new();
        let mut session = XInputSession::new(pipe, Some("FLYDIGI_VADER4".into()));

        let info = session.device_info().expect("device_info");
        assert_eq!(info.mode, ConnectionMode::WiredXInput);
        assert_eq!(info.firmware_version, "6.9.5.9");
        assert_eq!(info.active_slot, Slot::Slot3);

        let blob = session.read_raw_slot(Slot::Slot2).expect("read_raw_slot");
        assert_eq!(blob.bytes.len(), V31_READ_PACKAGES * CHUNK_DATA_LEN);
        assert_eq!(blob.bytes[0], 0);
        assert_eq!(blob.bytes[830], 83);
        assert_eq!(blob.led_bytes.as_ref().map(Vec::len), Some(NEW_LED_LEN));

        session
            .write_raw_slot(Slot::Slot2, &blob)
            .expect("write_raw_slot");
        let start_pkt = session
            .pipe
            .tx_log
            .iter()
            .find(|p| p[1] == 37)
            .expect("start write packet");
        assert_eq!(start_pkt[2], V31_READ_PACKAGES as u8);
        session.save_flash().expect("save_flash");

        // Verify OpenKeyMap (24, 2) + CloseMacro (25) finalization on full write
        assert!(session.pipe.tx_log.iter().any(|p| p[1] == 24 && p[2] == 2));
        assert!(session.pipe.tx_log.iter().any(|p| p[1] == 25));

        session
            .set_active_slot(Slot::Slot4)
            .expect("set_active_slot");
        assert_eq!(session.device_info().unwrap().active_slot, Slot::Slot4);

        let mut gs = session
            .read_global_settings()
            .expect("read_global_settings")
            .expect("Some(gs)");
        assert_eq!(gs.polling_rate_hz, 500);
        assert_eq!(gs.stick_resolution_bits, 12);

        gs.polling_rate_hz = 1000;
        gs.sleep_timeout_min = 30;
        let sent_before = session.pipe.tx_log.len();
        session
            .write_global_settings(&gs)
            .expect("write_global_settings");
        assert_eq!(
            session.pipe.tx_log.len() - sent_before,
            3,
            "one read and two changed fields"
        );
        assert!(session
            .pipe
            .tx_log
            .iter()
            .any(|p| p[1] == 80 && p[2] == 10 && p[3] == 1));
        assert!(session
            .pipe
            .tx_log
            .iter()
            .any(|p| p[1] == 48 && p[2] == 5 && p[3] == 30));
    }

    #[test]
    fn xinput_session_handles_apex4_v30_layout() {
        let pipe = MockXInputPipe::apex4();
        let mut session = XInputSession::new(pipe, Some("Flydigi APEX 4".into()));

        let info = session.device_info().expect("device_info");
        assert_eq!(info.model, "Flydigi Apex 4 (DeviceId 84)");

        let blob = session.read_raw_slot(Slot::Slot1).expect("read_raw_slot");
        assert_eq!(blob.bytes.len(), V30_CONFIG_LEN);
        assert!(blob.is_v30());

        session
            .write_raw_slot(Slot::Slot1, &blob)
            .expect("write_raw_slot");
        let start_pkt = session
            .pipe
            .tx_log
            .iter()
            .find(|p| p[1] == 37)
            .expect("start write packet");
        assert_eq!(start_pkt[2], V30_PACKAGES as u8);
        let chunks_sent = session.pipe.tx_log.iter().filter(|p| p[1] == 36).count();
        assert_eq!(chunks_sent, V30_PACKAGES);

        // A V3.1-sized profile must never be written to a V3.0 controller.
        let v31 = RawFlashBlob::new(vec![0u8; V31_CONFIG_READ_LEN]);
        assert!(session.write_raw_slot(Slot::Slot1, &v31).is_err());

        // Mock reports Slot 3 active; touching Slot 1 must switch back to it (idx 2).
        let switch_backs = session
            .pipe
            .tx_log
            .iter()
            .filter(|p| p[1] == 80 && p[2] == 5 && p[3] == 2)
            .count();
        assert_eq!(
            switch_backs, 2,
            "one switch-back after the read, one after the write"
        );

        // Apex 4 acknowledges a successful switch with status 1.
        session
            .set_active_slot(Slot::Slot4)
            .expect("set_active_slot");
        assert_eq!(session.device_info().unwrap().active_slot, Slot::Slot4);

        assert_eq!(session.read_global_settings().expect("read"), None);
        assert!(session
            .pipe
            .tx_log
            .iter()
            .all(|p| !(p[1] == 80 && p[2] == 7)));
    }

    #[test]
    fn apex4_settings_read_write_and_verify() {
        let mut session =
            XInputSession::new(MockXInputPipe::apex4(), Some("Flydigi APEX 4".into()));
        let current = session.read_apex4_settings().expect("read").expect("Some");
        assert_eq!(
            current,
            Apex4Settings {
                sleep_timeout_min: 15,
                quick_switch_config: false,
                status_bar_always_on: Some(true),
            }
        );

        let wanted = Apex4Settings {
            sleep_timeout_min: 60,
            quick_switch_config: true,
            status_bar_always_on: Some(false),
        };
        session.write_apex4_settings(&wanted).expect("write");
        assert_eq!(session.read_apex4_settings().expect("read"), Some(wanted));
        let log = &session.pipe.tx_log;
        assert!(
            log.iter().any(|p| p[1..4] == [48, 5, 60]),
            "sleep A5 30 05 3C"
        );
        assert!(
            log.iter().any(|p| p[1..3] == [162, 1]),
            "quick-switch A5 A2 01"
        );
        assert!(
            log.iter().any(|p| p[1..4] == [48, 3, 1]),
            "status bar off A5 30 03 01"
        );

        // Unsupported sleep values are rejected before anything is sent.
        let sent = session.pipe.tx_log.len();
        let bad = Apex4Settings {
            sleep_timeout_min: 30,
            ..wanted
        };
        assert!(session.write_apex4_settings(&bad).is_err());
        assert_eq!(session.pipe.tx_log.len(), sent);
    }

    #[test]
    fn vader4_has_no_apex4_settings() {
        let mut session = XInputSession::new(MockXInputPipe::new(), Some("FLYDIGI_VADER4".into()));
        assert_eq!(session.read_apex4_settings().expect("read"), None);
        let any = Apex4Settings {
            sleep_timeout_min: 15,
            quick_switch_config: false,
            status_bar_always_on: Some(true),
        };
        assert!(session.write_apex4_settings(&any).is_err());
    }

    #[test]
    fn dongle_session_takes_model_from_gamepad_info() {
        let mut session =
            XInputSession::new(MockXInputPipe::apex4(), Some("Flydigi VADER3".into()));
        let info = session.device_info().expect("info");
        assert_eq!(info.model, "Flydigi Apex 4 (DeviceId 84, via dongle)");
        assert_eq!(info.mode, ConnectionMode::WirelessDongle);

        let blob = session
            .read_raw_slot(Slot::Slot1)
            .expect("read over dongle");
        assert!(blob.is_v30());
        // Refused unless the user opted in.
        assert!(session.write_raw_slot(Slot::Slot1, &blob).is_err());
        assert!(
            !session.pipe.tx_log.iter().any(|p| p[1] == 37),
            "nothing written"
        );
        session.allow_wireless_writes(true);
        session
            .write_raw_slot(Slot::Slot1, &blob)
            .expect("write over dongle");
        // Waits for the controller to answer again before and after the write.
        let start = session
            .pipe
            .tx_log
            .iter()
            .position(|p| p[1] == 37)
            .expect("start");
        assert_eq!(
            session.pipe.tx_log[start - 2][1],
            16,
            "ready check before the write"
        );

        let frame =
            crate::protocol::screen::encode_frame_rgb888(&vec![0; 160 * 80 * 3]).expect("frame");
        assert!(session
            .upload_screen_frames(&[frame], 0, &mut |_, _| {})
            .is_err());
    }

    #[test]
    fn dongle_refuses_writes_for_unknown_controller() {
        let mut pipe = MockXInputPipe::new();
        pipe.device_id = 0x33; // some other Flydigi controller behind the receiver
        let mut session = XInputSession::new(pipe, Some("Flydigi VADER3".into()));
        assert_eq!(
            session.device_info().expect("info").model,
            "Flydigi Controller (DeviceId 51, via dongle)"
        );
        let blob = RawFlashBlob::new(vec![0u8; V31_CONFIG_READ_LEN]);
        assert!(session.write_raw_slot(Slot::Slot1, &blob).is_err());
        assert!(
            !session.pipe.tx_log.iter().any(|p| p[1] == 37),
            "nothing written"
        );
    }

    #[test]
    fn slot_read_ignores_stale_chunks_from_an_earlier_transfer() {
        let mut session =
            XInputSession::new(MockXInputPipe::apex4(), Some("Flydigi VADER3".into()));
        let clean = session.read_raw_slot(Slot::Slot2).expect("clean read");
        // A repeated last chunk (index 78) from a previous transfer is still queued.
        session.pipe.push_resp(
            34,
            &[
                78, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE,
            ],
        );
        session.pipe.push_resp(
            39,
            &[
                49, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE, 0xEE,
            ],
        );
        let again = session
            .read_raw_slot(Slot::Slot2)
            .expect("read with stale chunk queued");
        assert_eq!(again, clean);
    }

    #[test]
    fn dongle_verify_slot_accepts_830b_write_when_controller_reads_back_840b() {
        let mut session = XInputSession::new(MockXInputPipe::new(), Some("Flydigi VADER3".into()));
        let info = session.device_info().expect("info");
        assert_eq!(info.controller_model, ControllerModel::Vader4Pro);
        assert_eq!(info.mode, ConnectionMode::WirelessDongle);

        let full = session.read_raw_slot(Slot::Slot1).expect("read 840B slot");
        assert_eq!(full.bytes.len(), V31_CONFIG_READ_LEN);
        let short_blob = RawFlashBlob::with_led(
            full.bytes[..V31_CONFIG_WRITE_LEN].to_vec(),
            full.led_bytes.expect("led"),
        );
        session.allow_wireless_writes(true);
        session
            .write_raw_slot(Slot::Slot1, &short_blob)
            .expect("830B write should verify against 840B readback");
    }

    #[test]
    fn xinput_session_handles_direwolf4_wired_v31_without_led() {
        let mut session = XInputSession::new(
            MockXInputPipe::direwolf4(true),
            Some("Flydigi Direwolf 4".into()),
        );
        let info = session.device_info().expect("device_info");
        assert_eq!(info.controller_model, ControllerModel::Direwolf4);
        assert_eq!(info.model, "Flydigi Direwolf 4 (DeviceId 132)");
        assert_eq!(info.mode, ConnectionMode::WiredXInput);

        let blob = session.read_raw_slot(Slot::Slot1).expect("read_raw_slot");
        assert_eq!(blob.bytes.len(), V31_CONFIG_READ_LEN);
        assert_eq!(blob.led_bytes, None);

        // Even if a generic profile blob includes LED bytes, Direwolf 4 must never emit LED commands.
        let blob_with_led = RawFlashBlob::with_led(blob.bytes.clone(), vec![0xAA; NEW_LED_LEN]);
        session
            .write_raw_slot(Slot::Slot1, &blob_with_led)
            .expect("write_raw_slot");

        assert!(
            !session
                .pipe
                .tx_log
                .iter()
                .any(|p| matches!(p[1], 38 | 41 | 42)),
            "Direwolf 4 must not send LED read/write commands"
        );

        // Mock reports Slot 3 active; touching Slot 1 must switch back to it (idx 2).
        let switch_backs = session
            .pipe
            .tx_log
            .iter()
            .filter(|p| p[1] == 80 && p[2] == 5 && p[3] == 2)
            .count();
        assert_eq!(
            switch_backs, 2,
            "one switch-back after the read, one after the write"
        );

        // Direwolf 4 acknowledges a successful switch with status 1.
        session
            .set_active_slot(Slot::Slot4)
            .expect("set_active_slot");
        assert_eq!(session.device_info().unwrap().active_slot, Slot::Slot4);

        let mut gs = session
            .read_global_settings()
            .expect("read_global_settings")
            .expect("Some(gs)");
        gs.polling_rate_hz = 1000;
        gs.sleep_timeout_min = 30;
        let sent_before = session.pipe.tx_log.len();
        session
            .write_global_settings(&gs)
            .expect("write_global_settings");
        assert_eq!(
            session.pipe.tx_log.len() - sent_before,
            3,
            "one read and two changed fields"
        );
        assert!(session
            .pipe
            .tx_log
            .iter()
            .any(|p| p[1] == 80 && p[2] == 10 && p[3] == 1));
    }

    #[test]
    fn xinput_session_handles_direwolf4_via_dongle() {
        let mut session = XInputSession::new(
            MockXInputPipe::direwolf4(false),
            Some("Flydigi Direwolf 4".into()),
        );
        let info = session.device_info().expect("device_info");
        assert_eq!(info.controller_model, ControllerModel::Direwolf4);
        assert_eq!(info.model, "Flydigi Direwolf 4 (DeviceId 132, via dongle)");
        assert_eq!(info.mode, ConnectionMode::WirelessDongle);

        let blob = session
            .read_raw_slot(Slot::Slot1)
            .expect("read over dongle");
        assert_eq!(blob.bytes.len(), V31_CONFIG_READ_LEN);
        assert_eq!(blob.led_bytes, None);

        // Refused unless the user opted in.
        assert!(session.write_raw_slot(Slot::Slot1, &blob).is_err());

        session.allow_wireless_writes(true);
        let blob_with_led = RawFlashBlob::with_led(blob.bytes.clone(), vec![0xAA; NEW_LED_LEN]);
        session
            .write_raw_slot(Slot::Slot1, &blob_with_led)
            .expect("write over dongle");
        assert!(
            !session
                .pipe
                .tx_log
                .iter()
                .any(|p| matches!(p[1], 38 | 41 | 42)),
            "Direwolf 4 dongle must not send LED commands"
        );
    }
    #[test]
    fn incompatible_identity_or_invalid_slot_blocks_commands() {
        for (device_id, slot, serial) in [
            (DEVICE_ID_APEX4, 0, "Flydigi VADER4"),
            (DEVICE_ID_VADER4, 0, "Flydigi APEX 4"),
            (DEVICE_ID_VADER4, 0, "Xbox 360 Controller"),
            (DEVICE_ID_VADER4, 4, "Flydigi VADER4"),
            (0xff, 0, "Flydigi VADER3"),
        ] {
            let pipe = || MockXInputPipe {
                device_id,
                slot,
                ..MockXInputPipe::new()
            };
            assert!(XInputSession::try_new(pipe(), Some(serial.into())).is_err());
            let mut session = XInputSession::new(pipe(), Some(serial.into()));
            session.allow_wireless_writes(true);
            assert!(session.set_active_slot(Slot::Slot1).is_err());
            assert!(session.save_flash().is_err());
            assert!(session.pipe.tx_log.iter().all(|p| p[1] == 16));
        }
    }

    #[test]
    fn controller_uid_and_active_slot_are_requeried() {
        let mut session =
            XInputSession::try_new(MockXInputPipe::new(), Some("Flydigi VADER4".into())).unwrap();
        assert_eq!(session.controller_uid(), Some([0xaa, 0xbb, 0xcc, 0xdd]));
        assert_eq!(session.device_info().unwrap().active_slot, Slot::Slot3);
        session.pipe.slot = 1;
        assert_eq!(
            session.refresh_device_info().unwrap().active_slot,
            Slot::Slot2
        );
        session.pipe.id_byte += 1;
        assert!(session.refresh_device_info().is_err());
        assert!(session.save_flash().is_err());
        assert!(session.pipe.tx_log.iter().all(|p| p[1] == 16));
    }

    #[test]
    fn dongle_cannot_write_after_same_model_repairing() {
        let mut session =
            XInputSession::try_new(MockXInputPipe::new(), Some("Flydigi VADER3".into())).unwrap();
        let blob = session.read_raw_slot(Slot::Slot1).unwrap();
        session.allow_wireless_writes(true);
        session.pipe.id_byte += 1;
        assert!(session.write_raw_slot(Slot::Slot1, &blob).is_err());
        assert!(session.set_active_slot(Slot::Slot2).is_err());
        assert!(!session.pipe.tx_log.iter().any(|p| p[1] == 37 || p[1] == 80));
    }

    #[test]
    fn wireless_opt_in_also_covers_globals_save_and_switch() {
        // A wired-looking serial alone must not bypass read-only mode.
        let pipe = MockXInputPipe {
            wired: 0,
            ..MockXInputPipe::new()
        };
        let mut session = XInputSession::try_new(pipe, Some("Flydigi VADER4".into())).unwrap();
        assert_eq!(
            session.device_info().unwrap().mode,
            ConnectionMode::WirelessDongle
        );
        let settings = session.read_global_settings().unwrap().unwrap();
        let before = session.pipe.tx_log.len();
        assert!(session.write_global_settings(&settings).is_err());
        assert!(session.set_active_slot(Slot::Slot1).is_err());
        assert!(session.save_flash().is_err());
        assert_eq!(session.pipe.tx_log.len(), before);
        session.allow_wireless_writes(true);
        session.set_active_slot(Slot::Slot1).unwrap();
        session.allow_wireless_writes(false);
        assert!(session.set_active_slot(Slot::Slot2).is_err());
    }

    #[test]
    fn no_partial_profile_or_led_backups() {
        for (config_packages, led_packages) in [(83, 50), (84, 49), (84, 0)] {
            let pipe = MockXInputPipe {
                config_packages,
                led_packages,
                ..MockXInputPipe::new()
            };
            let mut session = XInputSession::try_new(pipe, Some("Flydigi VADER4".into())).unwrap();
            assert!(session.read_raw_slot(Slot::Slot1).is_err());
            assert!(!session.pipe.tx_log.iter().any(|p| p[1] == 37));
        }
    }

    #[test]
    fn reject_bad_blob_before_sending_start_write() {
        let mut session =
            XInputSession::try_new(MockXInputPipe::new(), Some("Flydigi VADER4".into())).unwrap();
        for (config_len, led_len) in [(831, 500), (841, 500), (840, 499), (840, 501), (790, 500)] {
            let blob = RawFlashBlob::with_led(vec![0; config_len], vec![0; led_len]);
            assert!(session.write_raw_slot(Slot::Slot1, &blob).is_err());
        }
        assert!(session.pipe.tx_log.iter().all(|p| p[1] == 16));
    }

    #[test]
    fn duplicate_chunks_must_agree() {
        let mut chunks = BTreeMap::new();
        record_chunk(&mut chunks, 0, [1; 10], 50, "LED").unwrap();
        record_chunk(&mut chunks, 0, [1; 10], 50, "LED").unwrap();
        assert!(record_chunk(&mut chunks, 0, [2; 10], 50, "LED").is_err());
        assert!(record_chunk(&mut chunks, 50, [2; 10], 50, "LED").is_err());
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[&0], [1; 10]);
    }

    #[test]
    fn do_not_resend_on_disconnect_or_claim_success_on_failed_probe() {
        struct Unplugged {
            writes: usize,
        }
        impl XInputPipe for Unplugged {
            fn write_cmd(&mut self, _packet: &[u8]) -> Result<()> {
                self.writes += 1;
                Ok(())
            }
            fn read_report(&mut self, _timeout: Duration) -> Result<Option<[u8; RESPONSE_LEN]>> {
                Err(Error::Transport("unplugged".into()))
            }
        }
        assert!(
            XInputSession::try_new(Unplugged { writes: 0 }, Some("Flydigi VADER4".into())).is_err()
        );
        let mut session =
            XInputSession::unverified(Unplugged { writes: 0 }, Some("Flydigi VADER4".into()));
        assert!(session
            .send_until_ack("probe", &xinput::cmd_gamepad_info(), |_| true)
            .is_err());
        assert_eq!(session.pipe.writes, 1);
    }
}
