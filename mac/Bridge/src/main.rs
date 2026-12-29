//! Private, one-command-per-process JSON bridge. Nothing opens a device for an offline command.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sp::model::{ConnectionMode, ControllerModel, DeviceInfo, ForceFeedback, Profile, Slot};
use sp::protocol::{
    codec::{FlydigiCodec, ProfileCodec},
    GlobalSettings, RawFlashBlob,
};
use sp::transport::{usb::WiredUsbTransport, ControllerTransport};
use sp::{Error, Result};
use space_penguin_core as sp;
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
const LIMIT: u64 = 1024 * 1024;
const READ_ONLY_UID: &str =
    "未能获取有效的手柄唯一标识。本次仅可读取和备份，请重新连接后再尝试写入或切换配置。";

fn has_usable_uid(dev: &dyn ControllerTransport) -> bool {
    dev.controller_uid()
        .is_some_and(|uid| uid != [0; 4] && uid != [0xff; 4])
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Request {
    op: String,
    slot: Option<Slot>,
    identity: Option<String>,
    baseline: Option<Vec<u8>>,
    profile: Option<Profile>,
    global: Option<GlobalSettings>,
    original: Option<GlobalSettings>,
    text: Option<String>,
    format: Option<String>,
    wireless: Option<bool>,
    restore: Option<String>,
}
fn invalid(s: impl Into<String>) -> Error {
    Error::Validation(s.into())
}
fn required<T>(v: Option<T>) -> Result<T> {
    v.ok_or_else(|| invalid("操作缺少必要数据，请重新读取。"))
}
fn stamp() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
fn identity(dev: &dyn ControllerTransport, info: &DeviceInfo) -> Result<String> {
    if info.controller_model != ControllerModel::Vader4Pro {
        return Err(invalid("当前应用仅支持飞智黑武士 4 Pro。"));
    }
    let uid = dev
        .controller_uid()
        .map(|v| v.map(|b| format!("{b:02x}")).join(""))
        .unwrap_or_default();
    Ok(format!(
        "{:04x}-{:04x}-{}-{}-{}-{}",
        info.vid, info.pid, info.mode, info.model, info.firmware_version, uid
    ))
}
fn checked(raw: &[u8]) -> Result<RawFlashBlob> {
    if raw.len() != 1340 || raw[0..2] != [1, 3] || !matches!(raw[2], 83 | 84) {
        return Err(invalid(
            "不是完整的黑武士 4 Pro V3.1 配置（840 + 500 字节）。",
        ));
    }
    RawFlashBlob::from_archive_bytes(raw)
}
fn read(dev: &mut dyn ControllerTransport, s: Slot) -> Result<RawFlashBlob> {
    checked(&dev.read_raw_slot(s)?.to_archive_bytes())
}
fn import_profile(req: &Request) -> Result<(Profile, Vec<String>)> {
    let text = required(req.text.as_deref())?;
    // Profile fills absent sections with defaults. Inspect top-level keys in the
    // original document so a sparse import cannot look like an incremental edit.
    type Keys = std::collections::BTreeMap<String, serde::de::IgnoredAny>;
    let (p, keys): (Profile, Keys) = match req.format.as_deref() {
        Some("toml") => (
            sp::profile::from_toml(text)?,
            toml::from_str(text).map_err(|e| Error::Toml(e.to_string()))?,
        ),
        Some("json") => (sp::profile::from_json(text)?, serde_json::from_str(text)?),
        _ => return Err(invalid("请使用 JSON 或 TOML 配置文件。")),
    };
    let missing = [
        ("buttons", "按键映射"),
        ("sticks", "摇杆"),
        ("triggers", "扳机"),
        ("gyro", "体感"),
        ("macros", "硬件宏"),
        ("lighting", "灯光"),
        ("rumble", "振动"),
    ]
    .into_iter()
    .filter_map(|(key, name)| (!keys.contains_key(key)).then_some(name))
    .collect::<Vec<_>>();
    let mut notes = warnings(&p);
    if !missing.is_empty() {
        notes.insert(
            0,
            format!(
                "文件缺少{}。这些项目已使用模板默认值，写入将覆盖手柄中对应的设置。请先核对配置。",
                missing.join("、")
            ),
        );
    }
    Ok((p, notes))
}
// Accidental damage detection for local archives. No authenticity claim.
fn crc(data: &[u8]) -> u32 {
    let mut x = !0u32;
    for b in data {
        x ^= u32::from(*b);
        for _ in 0..8 {
            x = if x & 1 != 0 {
                (x >> 1) ^ 0xedb88320
            } else {
                x >> 1
            };
        }
    }
    !x
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u8,
    identity: String,
    slot: Option<Slot>,
    raw: Option<Vec<u8>>,
    global: Option<GlobalSettings>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    data: Archive,
    crc32: u32,
}
impl Archive {
    fn load(text: &str) -> Result<Self> {
        let env: Envelope = serde_json::from_str(text)?;
        if env.data.version != 1 || crc(&serde_json::to_vec(&env.data)?) != env.crc32 {
            return Err(invalid("备份已损坏或版本不支持。"));
        }
        match (&env.data.raw, &env.data.global, env.data.slot) {
            (Some(b), None, Some(_)) => {
                checked(b)?;
            }
            (None, Some(_), None) => {}
            _ => return Err(invalid("备份结构错误。")),
        };
        Ok(env.data)
    }
    fn save(&self, dir: &Path) -> Result<PathBuf> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        let label = self
            .slot
            .map(|s| format!("Slot-{}", s.as_u8()))
            .unwrap_or("Global".into());
        let file = dir.join(format!(
            "{label}-{}-{}.spbackup",
            stamp(),
            std::process::id()
        ));
        let bytes = serde_json::to_vec(&Envelope {
            data: self.clone(),
            crc32: crc(&serde_json::to_vec(self)?),
        })?;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&file)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        if fs::read(&file)? != bytes {
            return Err(invalid("备份写入校验失败，已中止。"));
        }
        fs::File::open(dir)?.sync_all()?;
        Ok(file)
    }
}
fn slot_backup(identity: &str, s: Slot, raw: &RawFlashBlob, dir: &Path) -> Result<PathBuf> {
    Archive {
        version: 1,
        identity: identity.into(),
        slot: Some(s),
        raw: Some(raw.to_archive_bytes()),
        global: None,
    }
    .save(dir)
}
fn profile_from(req: &Request) -> Result<&Profile> {
    let p = required(req.profile.as_ref())?;
    p.validate()?;
    Ok(p)
}
fn plan(req: &Request, base: &RawFlashBlob) -> Result<RawFlashBlob> {
    if let Some(text) = &req.restore {
        let archive = Archive::load(text)?;
        if Some(&archive.identity) != req.identity.as_ref() || req.slot != archive.slot {
            return Err(invalid(
                "原始恢复仅允许相同手柄、固件、连接模式及配置槽。可改为导入可编辑配置。",
            ));
        }
        let raw = checked(&required(archive.raw)?)?;
        if raw.bytes[..3] != base.bytes[..3] {
            return Err(invalid("备份与当前配置头不匹配。"));
        }
        FlydigiCodec.decode_profile(&raw)?;
        return Ok(raw);
    }
    let p = profile_from(req)?;
    let old = FlydigiCodec.decode_profile(base)?;
    if p.name != old.name
        && (p.name.trim() != p.name
            || p.name.encode_utf16().count() > 10
            || p.name.chars().any(|c| c.is_control() || c == '\u{ffff}'))
    {
        return Err(invalid(
            "手柄配置名最多 10 个 UTF-16 单元，不可包含控制符或首尾空格。",
        ));
    }
    if !FlydigiCodec::host_emulation_warnings(p).is_empty()
        && (p.gyro.output_mode != old.gyro.output_mode || p.buttons != old.buttons)
    {
        // Existing mouse gyro can be preserved while remapping an unrelated button.
        let mut probe = p.clone();
        if p.gyro.output_mode == old.gyro.output_mode {
            probe.gyro.output_mode = sp::model::GyroOutputMode::Off;
        }
        if !FlydigiCodec::host_emulation_warnings(&probe).is_empty() {
            return Err(invalid(
                "键鼠映射依赖电脑端模拟，不能作为独立板载功能写入。",
            ));
        }
    }
    let mut adjusted = p.clone();
    // Vader has impulse motors, not Apex force-feedback actuators.
    adjusted.triggers.left.force_feedback = old.triggers.left.force_feedback;
    adjusted.triggers.right.force_feedback = old.triggers.right.force_feedback;
    FlydigiCodec.encode_profile_onto(&adjusted, Some(base))
}
fn warnings(p: &Profile) -> Vec<String> {
    let mut out = Vec::new();
    if !FlydigiCodec::host_emulation_warnings(p).is_empty() {
        out.push("存在依赖电脑模拟的键鼠功能，无法单独在手柄上运行。".into());
    }
    if p.triggers.left.force_feedback != ForceFeedback::Normal
        || p.triggers.right.force_feedback != ForceFeedback::Normal
    {
        out.push("黑武士 4 Pro 不使用 APEX 力反馈字段，写入时保留原值。".into());
    }
    if p.macros.definitions.iter().any(|m| {
        m.steps
            .iter()
            .any(|s| matches!(s,sp::model::MacroStep::WaitMs{ms} if ms%10!=0))
    }) {
        out.push("宏的时间精度为 10 ms，硬件时间戳将取整。".into());
    }
    if p.basic != Default::default()
        || [&p.sticks.left, &p.sticks.right].iter().any(|s| {
            s.anti_deadzone != 0 || s.center_sensitivity != 100 || s.invert_x || s.invert_y
        })
        || p.gyro.invert_x
        || p.gyro.invert_y
    {
        out.push("文件中的 basic、反向、单侧中心灵敏度与抗死区字段不参与配置槽写入。".into());
    }
    out
}
fn offline(r: &Request) -> Result<Option<Value>> {
    let v = match r.op.as_str() {
        "default" => json!({"profile":Profile::default()}),
        "import" => {
            let (p, notes) = import_profile(r)?;
            json!({"profile":p,"warnings":notes})
        }
        "export" => {
            let p = profile_from(r)?;
            let text = if r.format.as_deref() == Some("toml") {
                sp::profile::to_toml_pretty(p)?
            } else {
                sp::profile::to_json_pretty(p)?
            };
            json!({"text":text,"warnings":warnings(p)})
        }
        "binary" => {
            let raw = checked(required(r.baseline.as_deref())?)?;
            let profile = FlydigiCodec.decode_profile(&raw)?;
            json!({"profile":profile,"warnings":["已导入上游二进制文件的可编辑字段。原始恢复仅支持本应用带校验和的备份。"]})
        }
        "archive" => {
            let a = Archive::load(required(r.text.as_deref())?)?;
            let p = a
                .raw
                .as_ref()
                .map(|b| FlydigiCodec.decode_profile(&checked(b)?))
                .transpose()?;
            json!({"profile":p,"global":a.global,"slot":a.slot,"identity":a.identity})
        }
        "preview" => {
            let base = if let Some(b) = &r.baseline {
                checked(b)?
            } else {
                FlydigiCodec.encode_profile(&Profile::default())?
            };
            let enc = plan(r, &base)?;
            let new = FlydigiCodec.decode_profile(&enc)?;
            let old = FlydigiCodec.decode_profile(&base)?;
            let bytes = base
                .to_archive_bytes()
                .iter()
                .zip(enc.to_archive_bytes())
                .filter(|(a, b)| **a != *b)
                .count();
            let changes: Vec<_> = sp::profile::diff_profiles(&old, &new)?
                .iter()
                .map(|e| e.path.clone())
                .collect();
            let source = if r.restore.is_some() {
                &new
            } else {
                profile_from(r)?
            };
            json!({"profile":new,"changes":changes,"count":bytes,"warnings":warnings(source)})
        }
        _ => return Ok(None),
    };
    Ok(Some(v))
}
fn verify_slot(mode: ConnectionMode, expected: &RawFlashBlob, actual: &RawFlashBlob) -> Result<()> {
    let mut want = expected.to_archive_bytes();
    if mode == ConnectionMode::WiredDInput {
        want[225..227].copy_from_slice(&actual.bytes[225..227]);
    }
    if want != actual.to_archive_bytes() {
        return Err(invalid(
            "写入后读回不一致。请勿重复写入，请重新读取并核对备份。",
        ));
    }
    Ok(())
}
fn check_global(a: &GlobalSettings, b: &GlobalSettings) -> Result<()> {
    if a.keymap_enabled != b.keymap_enabled
        || a.shift_config_switch != b.shift_config_switch
        || (a.sleep_timeout_min != b.sleep_timeout_min && b.sleep_timeout_min > 120)
        || (a.stick_center_sensitivity != b.stick_center_sensitivity
            && !matches!(b.stick_center_sensitivity, 14 | 17 | 20))
        || (a.round_type != b.round_type && !matches!(b.round_type, 0 | 2))
        || !matches!(b.polling_rate_hz, 125 | 250 | 500 | 1000)
        || !(8..=12).contains(&b.stick_resolution_bits)
    {
        return Err(invalid("包含只读或不支持的全局设置。"));
    }
    Ok(())
}
fn live(req: &Request, dev: &mut dyn ControllerTransport, dir: &Path) -> Result<Value> {
    let info = dev.device_info()?;
    let id = identity(dev, &info)?;
    let slot = req.slot.unwrap_or(info.active_slot);
    if req.op != "connect" && req.identity.as_deref() != Some(&id) {
        return Err(invalid("手柄、固件或连接方式已变化，请重新连接。"));
    }
    // Model, firmware and an identical factory slot do not distinguish two
    // units. An absent or placeholder UID must never authorize mutations.
    if !has_usable_uid(dev) && matches!(req.op.as_str(), "apply" | "global" | "switch") {
        return Err(invalid(READ_ONLY_UID));
    }
    let verify = |dev: &mut dyn ControllerTransport| -> Result<DeviceInfo> {
        let i = dev.refresh_device_info()?;
        if identity(dev, &i)? != id {
            return Err(invalid("操作过程中手柄已变化，请重新连接。"));
        }
        Ok(i)
    };
    let authorize = |dev: &mut dyn ControllerTransport| -> Result<()> {
        if info.mode == ConnectionMode::WirelessDongle && req.wireless != Some(true) {
            return Err(invalid(
                "接收器默认只读。请改用 USB 或在本次操作中确认无线写入。",
            ));
        }
        verify(dev)?;
        dev.allow_wireless_writes(req.wireless == Some(true));
        Ok(())
    };
    match req.op.as_str() {
        "connect" | "read" => {
            let raw = read(dev, slot)?;
            let p = FlydigiCodec.decode_profile(&raw)?;
            let (g, mut warning) = match dev.read_global_settings() {
                Ok(Some(g)) => (Some(g), vec![]),
                _ => (None, vec!["无法读取全局设置，本次只开放配置槽。"]),
            };
            let info = verify(dev)?;
            if !has_usable_uid(dev) {
                warning.push(READ_ONLY_UID);
            }
            Ok(
                json!({"identity":id,"info":info,"profile":p,"slot":slot,"baseline":raw.to_archive_bytes(),"global":g,"warnings":warning}),
            )
        }
        "backup" => {
            let batch = dir.join(format!("All-{}", stamp()));
            for n in 1..=4 {
                let s = Slot::try_from(n).map_err(invalid)?;
                let b = read(dev, s)?;
                verify(dev)?;
                slot_backup(&id, s, &b, &batch)?;
            }
            if let Ok(Some(global)) = dev.read_global_settings() {
                verify(dev)?;
                Archive {
                    version: 1,
                    identity: id,
                    slot: None,
                    global: Some(global),
                    raw: None,
                }
                .save(&batch)?;
            }
            Ok(json!({"backup":batch}))
        }
        "switch" => {
            let slot = required(req.slot)?;
            authorize(dev)?;
            if info.active_slot != slot {
                dev.set_active_slot(slot)?;
            }
            let i = verify(dev)?;
            if i.active_slot != slot {
                return Err(invalid("切换后活动槽不一致，请重新读取。"));
            }
            Ok(json!({"info":i}))
        }
        "apply" => {
            let slot = required(req.slot)?;
            let prior = checked(required(req.baseline.as_deref())?)?;
            let next = plan(req, &prior)?;
            if next == prior {
                return Err(invalid("没有需要写入的字节。"));
            }
            let current = read(dev, slot)?;
            if current != prior {
                return Err(invalid(
                    "配置在读取后发生变化。已中止写入，请先导出编辑内容并重新读取。",
                ));
            }
            let backup = slot_backup(&id, slot, &current, dir)?;
            authorize(dev)?;
            dev.write_raw_slot(slot, &next)?;
            dev.save_flash()?;
            let actual = read(dev, slot)?;
            let i = verify(dev)?;
            verify_slot(i.mode, &next, &actual)?;
            Ok(
                json!({"info":i,"slot":slot,"profile":FlydigiCodec.decode_profile(&actual)?,"baseline":actual.to_archive_bytes(),"backup":backup}),
            )
        }
        "global" => {
            let a = required(req.original.as_ref())?;
            let b = required(req.global.as_ref())?;
            check_global(a, b)?;
            if a == b {
                return Err(invalid("全局设置没有变化。"));
            }
            if dev.read_global_settings()?.as_ref() != Some(a) {
                return Err(invalid("全局设置已变化，请重新读取。"));
            }
            let backup = Archive {
                version: 1,
                identity: id.clone(),
                slot: None,
                raw: None,
                global: Some(a.clone()),
            }
            .save(dir)?;
            authorize(dev)?;
            dev.write_global_settings(b)?;
            let actual = dev.read_global_settings()?;
            verify(dev)?;
            if actual.as_ref() != Some(b) {
                return Err(invalid("全局设置读回不一致，可能仅部分生效。请重新读取。"));
            }
            Ok(json!({"global":actual,"backup":backup}))
        }
        _ => Err(invalid("未知操作。")),
    }
}
fn execute() -> Result<Value> {
    let args: Vec<_> = std::env::args_os().collect();
    if args.len() == 3 && (args[1] == "--usb-read" || args[1] == "--usb-change") {
        return capture::session(Path::new(&args[2]), args[1] == "--usb-change");
    }
    if args.len() != 1 || unsafe { libc::geteuid() } == 0 {
        return Err(invalid("请以当前用户身份启动应用。"));
    }
    let mut buf = Vec::new();
    std::io::stdin().take(LIMIT + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > LIMIT {
        return Err(invalid("文件过大。"));
    }
    let req: Request = serde_json::from_slice(&buf)?;
    if let Some(v) = offline(&req)? {
        return Ok(v);
    }
    if !matches!(
        req.op.as_str(),
        "connect" | "read" | "backup" | "apply" | "global" | "switch"
    ) {
        return Err(invalid("未知操作。"));
    }
    let home = std::env::var_os("HOME").ok_or_else(|| invalid("找不到备份目录。"))?;
    let dir = PathBuf::from(home).join("Library/Application Support/Space Penguin/Backups");
    let _lock = operation_lock(&dir)?;
    let mut dev = WiredUsbTransport::open()?;
    live(&req, &mut dev, &dir)
}
fn operation_lock(dir: &Path) -> Result<fs::File> {
    // Prevent concurrent app instances interleaving USB transfers. The OS releases this lock even after a crash.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(dir.join(".device.lock"))?;
    lock.try_lock()
        .map_err(|_| invalid("手柄正忙，请关闭其他配置器后重试。"))?;
    Ok(lock)
}
mod capture;
fn main() {
    let out = match execute() {
        Ok(v) => v,
        Err(e) => json!({"error":match e {
            Error::DeviceNotFound=>"未找到黑武士 4 Pro。请确认 USB 数据线或接收器已接入，手柄已开机。蓝牙不支持配置。".to_string(),
            Error::Validation(s)=>s,
            _=>e.to_string().chars().take(1000).collect()
        }}),
    };
    // AppleScript can linger during system authorization cleanup. Use the
    // private reply path only after the USB handles and operation lock were
    // dropped, and only as the unprivileged caller.
    if let Some(path) = std::env::args_os().nth(2) {
        if capture::publish(Path::new(&path), &out).is_ok() {
            println!("{{}}");
            return;
        }
    }
    println!("{out}");
}

#[cfg(test)]
mod tests;
