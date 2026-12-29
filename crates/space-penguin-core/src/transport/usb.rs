use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use hidapi::{DeviceInfo as HidDeviceInfo, HidApi, HidDevice};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::xinput::XInputSession;
use super::{encode_global_setting_codes, reassemble_chunks, ControllerTransport};
use crate::model::{ConnectionMode, ControllerModel, DeviceInfo, Slot};
use crate::protocol::frame::{self, dinput};
use crate::protocol::{
    is_dinput_vid_pid, is_vader4_device_id, Apex4Settings, GlobalSettings, RawFlashBlob,
    CHUNK_DATA_LEN, DINPUT_VENDOR_INTERFACE_INDEX, NEW_LED_LEN, NEW_LED_PACKAGES, PID_XINPUT,
    RESPONSE_LEN, V31_CONFIG_READ_LEN, V31_READ_PACKAGES, VID_XINPUT,
};
use crate::{Error, Result};

const READ_TIMEOUT_MS: i32 = 100;
const QUERY_ATTEMPTS: usize = 3;
const MAX_OUTPUT_LEN: usize = 64;
const QUERY_TIMEOUT: Duration = Duration::from_millis(1200);
const TRANSFER_TIMEOUT: Duration = Duration::from_millis(3000);
const CHUNK_ACK_TIMEOUT: Duration = Duration::from_millis(400);

enum WiredUsbBackend {
    DInput(Box<DInputHidTransport>),
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    XInput(Box<XInputSession<super::xinput::RusbXInputPipe>>),
}

/// Wired USB transport automatically selecting Wired DInput HID or Linux/macOS XInput libusb.
pub struct WiredUsbTransport {
    backend: WiredUsbBackend,
}

impl WiredUsbTransport {
    /// Discovers and opens a supported Flydigi controller (DInput HID `MI_02`, or Linux/macOS XInput/dongle libusb).
    pub fn open() -> Result<Self> {
        let api = HidApi::new().map_err(|e| Error::Transport(format!("HID discovery: {e}")))?;
        // macOS HIDAPI may emit one record per usage pair for the same IOService.
        // Never choose between two independent controllers by enumeration order.
        let mut candidates = api.device_list().filter(|d| is_dinput_candidate(d));
        if let Some(hid_info) = candidates.next() {
            if candidates.any(|d| d.path() != hid_info.path()) {
                return Err(Error::Transport(
                    "multiple Flydigi HID interfaces detected; connect just one controller".into(),
                ));
            }
            let device = api.open_path(hid_info.path()).map_err(|e| Error::Transport(format!(
                "cannot open DInput HID {:04X}:{:04X} interface {}: {e}. Close other controller tools and reconnect the USB cable",
                hid_info.vendor_id(), hid_info.product_id(), hid_info.interface_number()
            )))?;
            #[cfg(target_os = "macos")]
            let output_len = macos_output_len(&device, hid_info.interface_number())?;
            #[cfg(not(target_os = "macos"))]
            let output_len = 0;
            let mut dinput = DInputHidTransport {
                device,
                output_len,
                info: DeviceInfo {
                    model: String::new(),
                    controller_model: ControllerModel::Unknown,
                    firmware_version: String::new(),
                    active_slot: Slot::Slot1,
                    mode: ConnectionMode::WiredDInput,
                    serial: hid_info.serial_number().map(ToString::to_string),
                    vid: hid_info.vendor_id(),
                    pid: hid_info.product_id(),
                },
                identity: None,
                pending_write: None,
            };
            // The Cypress VID/PID alone does not prove the controller's model.
            dinput.refresh_device_info()?;
            return Ok(Self {
                backend: WiredUsbBackend::DInput(Box::new(dinput)),
            });
        }

        #[cfg(any(target_os = "linux", target_os = "macos"))]
        match super::xinput::RusbXInputPipe::open() {
            Ok((pipe, serial)) => {
                return Ok(Self {
                    backend: WiredUsbBackend::XInput(Box::new(XInputSession::try_new(
                        pipe, serial,
                    )?)),
                });
            }
            Err(Error::DeviceNotFound) => {}
            Err(err) => return Err(err),
        }
        if api
            .device_list()
            .any(|d| is_dinput_vid_pid(d.vendor_id(), d.product_id()))
        {
            return Err(Error::Transport(
                "a Flydigi USB device is present, but its vendor HID interface is unavailable. Reconnect in wired DInput mode".into(),
            ));
        }
        if api
            .device_list()
            .any(|d| d.vendor_id() == VID_XINPUT && d.product_id() == PID_XINPUT)
        {
            return Err(Error::Transport(
                "an Xbox-compatible device (045E:028E) is present, but no supported Flydigi USB interface could be opened. Try a USB data cable in DInput mode".into(),
            ));
        }
        Err(Error::DeviceNotFound)
    }
}

impl ControllerTransport for WiredUsbTransport {
    fn device_info(&self) -> Result<DeviceInfo> {
        match &self.backend {
            WiredUsbBackend::DInput(t) => t.device_info(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.device_info(),
        }
    }

    fn refresh_device_info(&mut self) -> Result<DeviceInfo> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.refresh_device_info(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.refresh_device_info(),
        }
    }

    fn controller_uid(&self) -> Option<[u8; 4]> {
        match &self.backend {
            WiredUsbBackend::DInput(t) => t.controller_uid(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.controller_uid(),
        }
    }

    fn read_raw_slot(&mut self, slot: Slot) -> Result<RawFlashBlob> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.read_raw_slot(slot),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.read_raw_slot(slot),
        }
    }

    fn write_raw_slot(&mut self, slot: Slot, blob: &RawFlashBlob) -> Result<()> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.write_raw_slot(slot, blob),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.write_raw_slot(slot, blob),
        }
    }

    fn save_flash(&mut self) -> Result<()> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.save_flash(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.save_flash(),
        }
    }

    fn set_active_slot(&mut self, slot: Slot) -> Result<()> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.set_active_slot(slot),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.set_active_slot(slot),
        }
    }

    fn read_global_settings(&mut self) -> Result<Option<GlobalSettings>> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.read_global_settings(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.read_global_settings(),
        }
    }

    fn write_global_settings(&mut self, settings: &GlobalSettings) -> Result<()> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.write_global_settings(settings),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.write_global_settings(settings),
        }
    }

    fn set_trigger_effect(
        &mut self,
        side: crate::model::TriggerSide,
        effect: &crate::model::LiveTriggerEffect,
    ) -> Result<()> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.set_trigger_effect(side, effect),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.set_trigger_effect(side, effect),
        }
    }

    fn allow_wireless_writes(&mut self, allow: bool) {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.allow_wireless_writes(allow),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.allow_wireless_writes(allow),
        }
    }

    fn upload_screen_frames(
        &mut self,
        frames: &[Vec<u8>],
        interval_ms: u32,
        progress: &mut dyn FnMut(usize, usize),
    ) -> Result<()> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.upload_screen_frames(frames, interval_ms, progress),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.upload_screen_frames(frames, interval_ms, progress),
        }
    }

    fn read_apex4_settings(&mut self) -> Result<Option<Apex4Settings>> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.read_apex4_settings(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.read_apex4_settings(),
        }
    }

    fn write_apex4_settings(&mut self, settings: &Apex4Settings) -> Result<()> {
        match &mut self.backend {
            WiredUsbBackend::DInput(t) => t.write_apex4_settings(settings),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            WiredUsbBackend::XInput(t) => t.write_apex4_settings(settings),
        }
    }
}

fn is_dinput_candidate(dev: &HidDeviceInfo) -> bool {
    let path = dev.path().to_string_lossy();
    if path.is_empty() {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        if !matches!(
            dev.bus_type(),
            hidapi::BusType::Usb | hidapi::BusType::Unknown
        ) {
            return false;
        }
        if dev.interface_number() == -1 {
            // Some IORegistry trees omit bInterfaceNumber. Never probe ordinary
            // keyboard, mouse or gamepad usages on this fallback path.
            return matches!(dev.bus_type(), hidapi::BusType::Usb)
                && is_dinput_vid_pid(dev.vendor_id(), dev.product_id())
                && dev.usage_page() >= 0xff00
                && !path.to_ascii_lowercase().contains("col02");
        }
    }
    classify_device_fields(
        dev.vendor_id(),
        dev.product_id(),
        dev.interface_number(),
        &path,
    )
    .is_some()
}

#[cfg(target_os = "macos")]
fn macos_output_len(device: &HidDevice, interface: i32) -> Result<usize> {
    // HIDAPI is built with macos-shared-device. A configuration utility
    // should not seize a gamepad from games or the system.
    if device
        .is_open_exclusive()
        .map_err(|e| Error::Transport(e.to_string()))?
    {
        return Err(Error::Transport(
            "unexpected exclusive macOS HID handle".into(),
        ));
    }
    let mut descriptor = [0; hidapi::MAX_REPORT_DESCRIPTOR_SIZE];
    match device.get_report_descriptor(&mut descriptor) {
        Ok(n) if n > 0 => dinput_report_size(&descriptor[..n]).ok_or_else(|| {
            Error::Protocol(
                "the USB HID descriptor does not expose Flydigi reports 04 (input) and 05 (output)"
                    .into(),
            )
        }),
        // MI_02 is independently identified. Retain the vendor's short-report
        // framing when macOS has not provided the optional descriptor property.
        _ if interface == DINPUT_VENDOR_INTERFACE_INDEX => Ok(0),
        _ => Err(Error::Transport(
            "cannot identify Flydigi HID: missing both USB interface number and report descriptor"
                .into(),
        )),
    }
}

/// Read the bit sizes of just the numbered reports we use. HID short items
/// encode lengths as 0, 1, 2, 4. Global Push/Pop restore ID, size and count.
/// macOS IOHIDDeviceSetReport takes a complete numbered output report.
#[cfg(any(target_os = "macos", test))]
fn dinput_report_size(mut bytes: &[u8]) -> Option<usize> {
    use crate::protocol::{DINPUT_REPORT_ID, DINPUT_RESP_REPORT_ID};
    let (mut id, mut size, mut count) = (0usize, 0usize, 0usize);
    let (mut input, mut output) = (0usize, 0usize);
    let mut stack = Vec::new();
    while let Some((&prefix, rest)) = bytes.split_first() {
        if prefix == 0xfe {
            bytes = rest.get(2 + usize::from(*rest.first()?)..)?;
            continue;
        }
        let len = [0, 1, 2, 4][(prefix & 3) as usize];
        let value = rest
            .get(..len)?
            .iter()
            .rev()
            .fold(0usize, |n, &b| (n << 8) | usize::from(b));
        bytes = &rest[len..];
        match prefix & 0xfc {
            0x74 => size = value,
            0x84 => id = value,
            0x94 => count = value,
            0xa4 => stack.push((id, size, count)),
            0xb4 => (id, size, count) = stack.pop()?,
            0x80 if id == DINPUT_RESP_REPORT_ID as usize => {
                input = input.checked_add(size.checked_mul(count)?)?;
            }
            0x90 if id == DINPUT_REPORT_ID as usize => {
                output = output.checked_add(size.checked_mul(count)?)?;
            }
            _ => {}
        }
    }
    if input != (RESPONSE_LEN - 1) * 8 || !(14 * 8..=(MAX_OUTPUT_LEN - 1) * 8).contains(&output) {
        return None;
    }
    Some(1 + output.div_ceil(8))
}

trait HidIo {
    fn write_packet(&self, packet: &[u8]) -> Result<usize>;
    fn read_packet(&self, buf: &mut [u8]) -> Result<usize>;
}

impl HidIo for HidDevice {
    fn write_packet(&self, packet: &[u8]) -> Result<usize> {
        self.write(packet).map_err(|e| {
            Error::Transport(format!(
                "DInput HID write (command 0x{:02X}): {e}",
                packet[1]
            ))
        })
    }

    fn read_packet(&self, buf: &mut [u8]) -> Result<usize> {
        self.read_timeout(buf, READ_TIMEOUT_MS)
            .map_err(|e| Error::Transport(format!("DInput HID read: {e}")))
    }
}

struct DInputHidTransport<D = HidDevice> {
    device: D,
    output_len: usize,
    info: DeviceInfo,
    identity: Option<(u8, [u8; 4])>,
    pending_write: Option<(Slot, RawFlashBlob)>,
}

impl<D: HidIo> DInputHidTransport<D> {
    fn send_safe(&self, packet: &[u8]) -> Result<()> {
        frame::validate_safe_command(packet)?;
        if !(2..=MAX_OUTPUT_LEN).contains(&packet.len()) || self.output_len > MAX_OUTPUT_LEN {
            return Err(Error::Protocol(
                "invalid DInput output report length".into(),
            ));
        }
        let mut report = [0u8; MAX_OUTPUT_LEN];
        let len = self.output_len.max(packet.len());
        report[..packet.len()].copy_from_slice(packet);
        let written = self.device.write_packet(&report[..len])?;
        if written != len {
            return Err(Error::Transport(format!(
                "short DInput HID write: {written}/{len} bytes"
            )));
        }
        Ok(())
    }

    fn read_dinput_packet(&self) -> Result<Option<dinput::DInputResponse>> {
        // Leave room for one extra byte so an oversized report cannot be
        // mistaken for a valid 32-byte response after truncation by HIDAPI.
        let mut buf = [0u8; RESPONSE_LEN + 1];
        let n = self.device.read_packet(&mut buf)?;
        Ok(dinput::parse_response(&buf[..n]))
    }

    fn wait_for<T>(
        &self,
        timeout: Duration,
        mut pick: impl FnMut(dinput::DInputResponse) -> Option<T>,
    ) -> Result<Option<T>> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(result) = self.read_dinput_packet()?.and_then(&mut pick) {
                return Ok(Some(result));
            }
        }
        Ok(None)
    }

    /// Retry unanswered idempotent requests and indexed chunks, never
    /// retry a disconnect, short write, negative ACK or flash commit.
    fn request<T>(
        &self,
        label: &str,
        packet: &[u8],
        timeout: Duration,
        mut pick: impl FnMut(dinput::DInputResponse) -> Option<T>,
    ) -> Result<T> {
        for _ in 0..QUERY_ATTEMPTS {
            self.send_safe(packet)?;
            if let Some(result) = self.wait_for(timeout, &mut pick)? {
                return Ok(result);
            }
        }
        Err(Error::Transport(format!(
            "no DInput response for {label} after {QUERY_ATTEMPTS} attempts"
        )))
    }

    fn read_block(&self, slot: Slot, led: bool) -> Result<Vec<u8>> {
        let idx = slot.as_u8() - 1;
        let (cmd, expected, label) = if led {
            (dinput::cmd_read_led(idx), NEW_LED_PACKAGES, "LED")
        } else {
            (dinput::cmd_read_config(idx), V31_READ_PACKAGES, "config")
        };
        // A missing last packet must not be interpreted as a shorter layout.
        // Retry each block independently; never combine two partial snapshots.
        for attempt in 1..=QUERY_ATTEMPTS {
            self.send_safe(&cmd)?;
            let mut chunks = BTreeMap::new();
            let deadline = Instant::now() + TRANSFER_TIMEOUT;
            while Instant::now() < deadline {
                let (index, data) = match self.read_dinput_packet()? {
                    Some(dinput::DInputResponse::ConfigChunk { pkg_idx, data }) if !led => {
                        (pkg_idx, data)
                    }
                    Some(dinput::DInputResponse::LedChunk { pkg_idx, data }) if led => {
                        (pkg_idx, data)
                    }
                    _ => continue,
                };
                // Ignore stale tail packets left over from an earlier transfer.
                if (index != 0 && chunks.is_empty()) || usize::from(index) >= expected {
                    continue;
                }
                if chunks.insert(index, data).is_some_and(|old| old != data) {
                    return Err(Error::Protocol(format!(
                        "conflicting DInput {label} chunk {index}"
                    )));
                }
                if chunks.len() == expected {
                    return reassemble_chunks(&chunks, expected, label);
                }
            }
            if attempt == QUERY_ATTEMPTS {
                return Err(Error::Protocol(format!(
                    "incomplete DInput {slot} {label}: received {} of {expected} packets after {attempt} attempts", chunks.len()
                )));
            }
        }
        unreachable!()
    }

    fn write_block(&self, slot: Slot, bytes: &[u8], led: bool) -> Result<()> {
        let idx = slot.as_u8() - 1;
        let count = (bytes.len() / CHUNK_DATA_LEN) as u8;
        let (cmd, label) = if led {
            (dinput::cmd_start_write_led(idx, count), "LED")
        } else {
            (dinput::cmd_start_write_config(count, idx), "config")
        };
        self.send_safe(&cmd)?;
        self.wait_for(QUERY_TIMEOUT, |r| match r {
            dinput::DInputResponse::StartWriteConfigAck if !led => Some(()),
            dinput::DInputResponse::StartWriteLedAck if led => Some(()),
            _ => None,
        })?
        .ok_or_else(|| {
            Error::Transport(format!("no DInput start-write acknowledgement for {label}"))
        })?;
        for (i, chunk) in bytes.chunks_exact(CHUNK_DATA_LEN).enumerate() {
            let mut data = [0; CHUNK_DATA_LEN];
            data.copy_from_slice(chunk);
            let pkt = if led {
                dinput::cmd_write_led_chunk(i as u8, &data)
            } else {
                dinput::cmd_write_config_chunk(i as u8, &data)
            };
            self.request(
                &format!("{label} chunk {i}"),
                &pkt,
                CHUNK_ACK_TIMEOUT,
                |r| match r {
                    dinput::DInputResponse::WriteConfigChunkAck { pkg_idx }
                        if !led && usize::from(pkg_idx) == i + 1 =>
                    {
                        Some(())
                    }
                    dinput::DInputResponse::WriteLedChunkAck { pkg_idx }
                        if led && usize::from(pkg_idx) == i + 1 =>
                    {
                        Some(())
                    }
                    _ => None,
                },
            )?;
        }
        Ok(())
    }
}

/// Pure device classification helper used by HID enumeration and unit tests.
pub(crate) fn classify_device_fields(
    vid: u16,
    pid: u16,
    interface_number: i32,
    path: &str,
) -> Option<ConnectionMode> {
    if is_dinput_vid_pid(vid, pid)
        && interface_number == DINPUT_VENDOR_INTERFACE_INDEX
        && !path.to_ascii_lowercase().contains("col02")
    {
        return Some(ConnectionMode::WiredDInput);
    }
    None
}

impl<D: HidIo> ControllerTransport for DInputHidTransport<D> {
    fn device_info(&self) -> Result<DeviceInfo> {
        Ok(self.info.clone())
    }

    fn controller_uid(&self) -> Option<[u8; 4]> {
        self.identity.map(|(_, mac)| mac)
    }

    fn refresh_device_info(&mut self) -> Result<DeviceInfo> {
        let (device_id, mac, slot, firmware_version) = self.request(
            "GamePadInfo",
            &dinput::cmd_gamepad_info(),
            QUERY_TIMEOUT,
            |r| match r {
                dinput::DInputResponse::GamePadInfo {
                    device_id,
                    mac,
                    active_slot_idx,
                    firmware_version,
                    ..
                } => Some((device_id, mac, active_slot_idx, firmware_version)),
                _ => None,
            },
        )?;
        if !is_vader4_device_id(device_id) {
            return Err(Error::UnsupportedOperation(format!(
                "DInput DeviceId {device_id} is not a Vader 4 Pro. For Apex 4 or Direwolf 4, reconnect in XInput mode"
            )));
        }
        if self.identity.is_some_and(|id| id != (device_id, mac)) {
            return Err(Error::Transport(
                "DInput controller changed during the session. Reconnect and reload the slot"
                    .into(),
            ));
        }
        let active_slot = Slot::try_from(slot.saturating_add(1)).map_err(Error::Protocol)?;
        self.identity = Some((device_id, mac));
        self.info.controller_model = ControllerModel::Vader4Pro;
        self.info.model = format!("Flydigi Vader 4 Pro (DeviceId {device_id})");
        self.info.firmware_version = firmware_version;
        self.info.active_slot = active_slot;
        self.device_info()
    }

    fn read_raw_slot(&mut self, slot: Slot) -> Result<RawFlashBlob> {
        let config = self.read_block(slot, false)?;
        let led = self.read_block(slot, true)?;
        Ok(RawFlashBlob::with_led(config, led))
    }

    fn write_raw_slot(&mut self, slot: Slot, blob: &RawFlashBlob) -> Result<()> {
        if self.pending_write.is_some() {
            return Err(Error::Protocol(
                "DInput write is awaiting flash confirmation".into(),
            ));
        }
        let led = blob.led_bytes.as_deref().unwrap_or_default();
        if blob.bytes.len() != V31_CONFIG_READ_LEN || led.len() != NEW_LED_LEN {
            return Err(Error::Protocol(format!(
                "refusing incomplete DInput profile: expected {V31_CONFIG_READ_LEN} config and {NEW_LED_LEN} LED bytes, got {} and {}",
                blob.bytes.len(), led.len()
            )));
        }
        self.refresh_device_info()?;
        self.write_block(slot, &blob.bytes, false)?;
        #[cfg(not(test))]
        std::thread::sleep(Duration::from_millis(500));
        self.write_block(slot, led, true)?;
        self.pending_write = Some((slot, blob.clone()));
        Ok(())
    }

    fn save_flash(&mut self) -> Result<()> {
        let (slot, expected) = self.pending_write.take().ok_or_else(|| {
            Error::Protocol("no complete DInput write awaiting flash confirmation".into())
        })?;
        let idx = slot.as_u8() - 1;
        let rand_id = self.request(
            "slot random ID",
            &dinput::cmd_read_random_info(idx),
            QUERY_TIMEOUT,
            |r| match r {
                dinput::DInputResponse::ReadRandomAck { rand_id, slot_idx } if slot_idx == idx => {
                    Some(rand_id)
                }
                _ => None,
            },
        )?;
        let next_rand = rand_id.wrapping_add(1).max(1);
        self.send_safe(&dinput::cmd_save_flash_config(next_rand))?;
        match self.wait_for(QUERY_TIMEOUT, |r| match r {
            dinput::DInputResponse::SaveFlashAck { ok } => Some(ok),
            _ => None,
        })? {
            None => {
                return Err(Error::Transport(format!(
                    "DInput flash confirmation timed out; check {slot} before retrying"
                )))
            }
            Some(false) => {
                return Err(Error::Transport(
                    "controller rejected flash save commit".into(),
                ))
            }
            Some(true) => {}
        }
        // Never retry a commit after an ambiguous response. Read the same
        // slot back instead and compare both blocks including the gyro tail.
        let actual = self.read_raw_slot(slot).map_err(|e| Error::Transport(format!(
            "DInput committed {slot}, but verification failed: {e}. Reconnect and check the slot before writing again"
        )))?;
        // ConfigRandom may be replaced by the just-committed ID.
        if (expected.bytes != actual.bytes
            && (actual.bytes[225..227] != next_rand.to_be_bytes()
                || actual.bytes[..225] != expected.bytes[..225]
                || actual.bytes[227..] != expected.bytes[227..]))
            || actual.led_bytes != expected.led_bytes
        {
            return Err(Error::Transport(format!("DInput {slot} read-back did not match the saved data. Check the backup before using this slot")));
        }
        Ok(())
    }

    fn set_active_slot(&mut self, slot: Slot) -> Result<()> {
        self.refresh_device_info()?;
        let ok = self.request(
            "switch slot",
            &dinput::cmd_switch_config(slot.as_u8() - 1),
            QUERY_TIMEOUT,
            |r| match r {
                dinput::DInputResponse::SwitchConfigAck { ok } => Some(ok),
                _ => None,
            },
        )?;
        if !ok || self.refresh_device_info()?.active_slot != slot {
            return Err(Error::Transport(format!(
                "DInput controller did not confirm {slot}"
            )));
        }
        Ok(())
    }

    fn read_global_settings(&mut self) -> Result<Option<GlobalSettings>> {
        let raw = self.request(
            "read settings",
            &dinput::cmd_get_func_config(),
            QUERY_TIMEOUT,
            |r| match r {
                dinput::DInputResponse::FuncSettings { raw } => Some(raw),
                _ => None,
            },
        )?;
        Ok(Some(GlobalSettings::from_bytes(&raw)))
    }

    fn write_global_settings(&mut self, settings: &GlobalSettings) -> Result<()> {
        let (rate, resolution) = encode_global_setting_codes(settings)?;
        self.refresh_device_info()?;
        let now = self
            .read_global_settings()?
            .ok_or_else(|| Error::Transport("missing DInput settings".into()))?;
        super::validate_global_changes(&now, settings)?;

        // No per-setting ACK is defined. Do not overwrite untouched fields
        // (including vendor-specific values) and confirm all changes by reading.
        let commands = [
            (
                settings.trigger_anti_jitter != now.trigger_anti_jitter,
                dinput::cmd_set_func_config(7, u8::from(!settings.trigger_anti_jitter)),
            ),
            (
                settings.stick_auto_correct != now.stick_auto_correct,
                dinput::cmd_set_func_config(8, u8::from(!settings.stick_auto_correct)),
            ),
            (
                settings.polling_rate_hz != now.polling_rate_hz,
                dinput::cmd_set_func_config(9, rate),
            ),
            (
                settings.stick_resolution_bits != now.stick_resolution_bits,
                dinput::cmd_set_func_config(10, resolution),
            ),
            (
                settings.stick_center_sensitivity != now.stick_center_sensitivity,
                dinput::cmd_set_func_config(12, settings.stick_center_sensitivity),
            ),
            (
                settings.stick_rebounce_algorithm != now.stick_rebounce_algorithm,
                dinput::cmd_set_func_config(13, u8::from(!settings.stick_rebounce_algorithm)),
            ),
            (
                settings.round_type != now.round_type,
                dinput::cmd_set_func_config(16, settings.round_type),
            ),
            (
                settings.sleep_timeout_min != now.sleep_timeout_min,
                dinput::cmd_set_sleep_time(settings.sleep_timeout_min),
            ),
        ];
        for (changed, cmd) in commands {
            if changed {
                self.send_safe(&cmd)?;
                #[cfg(not(test))]
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if self.read_global_settings()?.as_ref() != Some(settings) {
            return Err(Error::Transport(
                "DInput settings verification failed; read current settings before retrying".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::DINPUT_VID_PIDS;

    #[test]
    fn classifies_all_dinput_vid_pids_on_mi_02_and_filters_col02() {
        for &(vid, pid) in DINPUT_VID_PIDS {
            let ok_path = format!(r"\\?\hid#vid_{vid:04x}&pid_{pid:04x}&mi_02#8&1234#{{4d1e55b2}}");
            assert_eq!(
                classify_device_fields(vid, pid, 2, &ok_path),
                Some(ConnectionMode::WiredDInput)
            );

            let col02_path = format!(r"\\?\hid#vid_{vid:04x}&pid_{pid:04x}&mi_02&Col02#8&1234");
            assert_eq!(classify_device_fields(vid, pid, 2, &col02_path), None);
            assert_eq!(classify_device_fields(vid, pid, 0, &ok_path), None);
        }

        // XInput VID:PID is NOT opened via HID MI_02
        assert_eq!(
            classify_device_fields(
                VID_XINPUT,
                PID_XINPUT,
                2,
                r"\\?\hid#vid_045e&pid_028e&ig_00"
            ),
            None
        );
    }

    #[test]
    fn reassembles_chunks_and_detects_missing_packages() {
        let mut map = BTreeMap::new();
        for idx in 0..3u8 {
            map.insert(idx, [idx; CHUNK_DATA_LEN]);
        }
        let bytes = reassemble_chunks(&map, 3, "test").expect("reassemble 3 chunks");
        assert_eq!(bytes.len(), 30);
        assert_eq!(&bytes[0..10], &[0; 10]);
        assert_eq!(&bytes[20..30], &[2; 10]);

        map.remove(&1);
        assert!(reassemble_chunks(&map, 2, "test").is_err());
    }
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    type Report = [u8; RESPONSE_LEN];

    #[derive(Default)]
    struct Replay {
        queue: RefCell<VecDeque<Vec<u8>>>,
        writes: RefCell<Vec<Vec<u8>>>,
        short_write: Cell<bool>,
    }

    impl HidIo for Replay {
        fn write_packet(&self, packet: &[u8]) -> Result<usize> {
            self.writes.borrow_mut().push(packet.to_vec());
            Ok(packet.len() - usize::from(self.short_write.get()))
        }

        fn read_packet(&self, buf: &mut [u8]) -> Result<usize> {
            let next = self
                .queue
                .borrow_mut()
                .pop_front()
                .ok_or_else(|| Error::Transport("disconnected".into()))?;
            buf[..next.len()].copy_from_slice(&next);
            Ok(next.len())
        }
    }

    fn reply(cmd: u8, index: u8) -> Report {
        let mut buf = [0; RESPONSE_LEN];
        buf[0] = 4;
        buf[3] = index;
        buf[15] = cmd;
        buf
    }

    fn info(slot_idx: u8) -> Report {
        let mut buf = reply(236, 85);
        buf[4] = slot_idx;
        buf[5..11].copy_from_slice(&[1, 2, 3, 4, 0x12, 0x34]);
        buf
    }

    fn control(sub: u8, args: &[u8]) -> Report {
        let mut buf = reply(0, 80);
        buf[4] = sub;
        buf[5..5 + args.len()].copy_from_slice(args);
        buf
    }

    fn transport(reports: impl IntoIterator<Item = Report>) -> DInputHidTransport<Replay> {
        let device = Replay::default();
        device
            .queue
            .borrow_mut()
            .extend(reports.into_iter().map(|r| r.to_vec()));
        DInputHidTransport {
            device,
            output_len: 32,
            info: DeviceInfo {
                model: String::new(),
                controller_model: ControllerModel::Unknown,
                firmware_version: String::new(),
                active_slot: Slot::Slot1,
                mode: ConnectionMode::WiredDInput,
                serial: None,
                vid: 0x04b4,
                pid: 0x2410,
            },
            identity: None,
            pending_write: None,
        }
    }

    fn archive() -> RawFlashBlob {
        let mut config = vec![0x56; V31_CONFIG_READ_LEN];
        config[..3].copy_from_slice(&[1, 3, 83]);
        RawFlashBlob::with_led(config, vec![0x67; NEW_LED_LEN])
    }

    fn snapshots(blob: &RawFlashBlob) -> Vec<Report> {
        let mut packets = vec![];
        for (cmd, block) in [(235, &blob.bytes), (229, blob.led_bytes.as_ref().unwrap())] {
            packets.push(reply(cmd, 1)); // old transfer's tail
            for (idx, data) in block.chunks_exact(CHUNK_DATA_LEN).enumerate() {
                let mut r = reply(cmd, idx as u8);
                r[5..15].copy_from_slice(data);
                packets.push(r);
            }
        }
        packets
    }

    #[test]
    fn parses_only_compatible_numbered_hid_reports() {
        // Input 04, 31 octets. Output 05, 12 octets + 16 bits of padding.
        let report = [
            0x85, 4, 0x75, 8, 0x95, 31, 0x81, 2, 0x85, 5, 0x95, 12, 0x91, 2, 0xa4, 0x75, 1, 0x95,
            16, 0x91, 1, 0xb4,
        ];
        assert_eq!(dinput_report_size(&report), Some(15));
        assert_eq!(dinput_report_size(&report[..17]), None);
        let mut other = report;
        other[1] = 1;
        assert_eq!(dinput_report_size(&other), None);
        assert_eq!(dinput_report_size(&[0xfe, 0xff, 0]), None);
        assert_eq!(dinput_report_size(&[0xb4]), None);
        assert_eq!(
            dinput_report_size(&[0x85, 4, 0x75, 8, 0x95, 31, 0x81, 2, 0x85, 5, 0x91, 2]),
            Some(32)
        );
    }

    #[test]
    fn dinput_requires_supported_hardware_and_stable_identity() {
        let mut changed = info(1);
        changed[8] = 56;
        let mut t = transport([info(3), changed]);
        let detected = t.refresh_device_info().unwrap();
        assert_eq!(detected.active_slot, Slot::Slot4);
        assert_eq!(detected.firmware_version, "3.4.1.2");
        assert_eq!(t.controller_uid(), Some([1, 2, 3, 4]));
        assert!(t.write_raw_slot(Slot::Slot3, &archive()).is_err());
        assert!(t.device.writes.borrow().iter().all(|cmd| cmd[1] == 236));
        assert!(transport([info(4)]).refresh_device_info().is_err());
        assert!(transport([reply(236, 1)]).refresh_device_info().is_err());
        assert!(transport([]).refresh_device_info().is_err());
    }

    #[test]
    fn rejects_short_writes_and_unexpected_lengths() {
        let mut t = transport([info(2)]);
        t.device.short_write.set(true);
        assert!(t.refresh_device_info().is_err());
        assert_eq!(t.device.writes.borrow().len(), 1);
        let mut q = t.device.queue.borrow_mut();
        q.push_front(vec![4; RESPONSE_LEN - 1]);
        q.push_front(vec![4; RESPONSE_LEN + 1]);
        drop(q);
        assert_eq!(t.read_dinput_packet().unwrap(), None);
        assert_eq!(t.read_dinput_packet().unwrap(), None);
        assert!(t.read_dinput_packet().unwrap().is_some());
    }

    #[test]
    fn refuses_incomplete_backups_and_conflicting_replays() {
        let mut blob = archive();
        let mut missing = snapshots(&blob);
        missing.pop();
        assert!(transport(missing).read_raw_slot(Slot::Slot3).is_err());
        let mut mixed = snapshots(&blob);
        mixed.insert(3, reply(235, 1));
        assert!(transport(mixed).read_raw_slot(Slot::Slot1).is_err());
        let mut t = transport([]);
        blob.led_bytes.as_mut().unwrap().pop();
        assert!(t.write_raw_slot(Slot::Slot1, &blob).is_err());
        blob = archive();
        blob.bytes.truncate(830);
        assert!(t.write_raw_slot(Slot::Slot1, &blob).is_err());
        assert!(t.save_flash().is_err());
        assert!(t.device.writes.borrow().is_empty());
    }

    #[test]
    fn full_vader_dinput_transaction_checks_every_ack_and_verifies_both_blocks() {
        let blob = archive();
        let mut packets = vec![info(0), reply(234, 0)];
        packets.extend((1..=84).map(|i| reply(34, i)));
        packets.push(reply(231, 0));
        packets.extend((1..=50).map(|i| reply(51, i)));
        // Ignore a stale reply for a different slot and wrap the new ID to 1.
        packets.extend([
            control(2, &[0, 2, 1]),
            control(2, &[255, 255, 2]),
            control(3, &[1]),
        ]);
        let mut stored = blob.clone();
        stored.bytes[225..227].copy_from_slice(&[0, 1]);
        packets.extend(snapshots(&stored));
        let mut t = transport(packets);
        t.write_raw_slot(Slot::Slot3, &blob).unwrap();
        t.save_flash().unwrap();
        assert!(t.save_flash().is_err());
        let writes = t.device.writes.borrow();
        assert_eq!(&writes[1][..5], &[5, 234, 84, 160, 2]);
        assert_eq!(&writes[86][..4], &[5, 231, 2, 50]);
        assert_eq!(&writes[138][..6], &[5, 80, 3, 0, 1, 89]);
        assert_eq!(&writes[139][..3], &[5, 235, 2]);
        assert_eq!(&writes[140][..3], &[5, 229, 2]);
        assert!(writes
            .iter()
            .all(|p| p.len() == 32 && p[15..].iter().all(|&b| b == 0)));
        assert!(t.device.queue.borrow().is_empty());
    }

    #[test]
    fn rejects_negative_commit_or_mismatched_readback_without_repeating_commit() {
        for failure in 0..3 {
            let mut stored = archive();
            if failure == 1 {
                stored.bytes[839] ^= 1;
            }
            if failure == 2 {
                stored.led_bytes.as_mut().unwrap()[499] ^= 1;
            }
            let mut packets = vec![
                control(2, &[1, 2, 0]),
                control(3, &[u8::from(failure != 0)]),
            ];
            packets.extend(snapshots(&stored));
            let mut t = transport(packets);
            t.pending_write = Some((Slot::Slot1, archive()));
            assert!(t.save_flash().is_err());
            assert!(t.save_flash().is_err());
            assert_eq!(
                t.device
                    .writes
                    .borrow()
                    .iter()
                    .filter(|p| p[..3] == [5, 80, 3])
                    .count(),
                1
            );
        }
    }

    #[test]
    fn global_settings_write_only_differences_and_require_confirmation() {
        let before = [1, 0, 0, 15, 1, 1, 3, 14, 0, 0];
        let mut after = before;
        after[5] = 2;
        let expected = GlobalSettings::from_bytes(&after);
        for readback in [before, after] {
            let mut t = transport([info(0), control(6, &before), control(6, &readback)]);
            assert_eq!(
                t.write_global_settings(&expected).is_ok(),
                readback == after
            );
            let writes = t.device.writes.borrow();
            assert_eq!(writes.len(), 4);
            assert_eq!(writes[2][..5], dinput::cmd_set_func_config(9, 2));
        }
    }

    #[test]
    fn slot_switch_verifies_actual_controller_state() {
        let mut t = transport([info(0), control(5, &[0]), info(1)]);
        t.set_active_slot(Slot::Slot2).unwrap();
        assert_eq!(t.device_info().unwrap().active_slot, Slot::Slot2);
        let mut mismatch = transport([info(0), control(5, &[0]), info(0)]);
        assert!(mismatch.set_active_slot(Slot::Slot2).is_err());
    }
}
