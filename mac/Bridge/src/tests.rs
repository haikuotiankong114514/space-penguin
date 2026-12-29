//! Bridge tests use simulated controllers and a private temporary directory.
//! They do not execute discovery, request HID access, or touch real backups.
use super::*;
use sp::model::{ButtonAction, ButtonMapping, GyroOutputMode, PhysicalButton};
use sp::transport::MockTransport;
use std::os::unix::fs::PermissionsExt;

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        // SystemTime can repeat across test threads on macOS.
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "penguin-{}-{}-{}",
            std::process::id(),
            stamp(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn request(op: &str) -> Request {
    Request {
        op: op.into(),
        ..Request::default()
    }
}
fn parsed<T: serde::de::DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap()
}
fn open_slot(dev: &mut dyn ControllerTransport, dir: &Path, slot: Slot) -> Request {
    let mut r = request("connect");
    r.slot = Some(slot);
    let snapshot = live(&r, dev, dir).unwrap();
    assert_eq!(snapshot["slot"], slot.as_u8());
    Request {
        identity: Some(parsed(&snapshot["identity"])),
        profile: Some(parsed(&snapshot["profile"])),
        baseline: Some(parsed(&snapshot["baseline"])),
        slot: Some(slot),
        ..request("apply")
    }
}
fn archived(path: &Value) -> Archive {
    Archive::load(&fs::read_to_string(path.as_str().unwrap()).unwrap()).unwrap()
}

/// The generic mock has no hardware UID. Give the wired fixtures a test-only
/// identity instead of weakening the production checks for missing IDs.
#[derive(Default)]
struct WiredPad(MockTransport);
impl ControllerTransport for WiredPad {
    fn controller_uid(&self) -> Option<[u8; 4]> {
        Some([0x50, 0x45, 0x4e, 0x47])
    }
    fn device_info(&self) -> Result<DeviceInfo> {
        self.0.device_info()
    }
    fn set_active_slot(&mut self, slot: Slot) -> Result<()> {
        self.0.set_active_slot(slot)
    }
    fn read_raw_slot(&mut self, slot: Slot) -> Result<RawFlashBlob> {
        self.0.read_raw_slot(slot)
    }
    fn write_raw_slot(&mut self, slot: Slot, raw: &RawFlashBlob) -> Result<()> {
        self.0.write_raw_slot(slot, raw)
    }
    fn save_flash(&mut self) -> Result<()> {
        self.0.save_flash()
    }
    fn read_global_settings(&mut self) -> Result<Option<GlobalSettings>> {
        self.0.read_global_settings()
    }
    fn write_global_settings(&mut self, g: &GlobalSettings) -> Result<()> {
        self.0.write_global_settings(g)
    }
}

#[test]
fn missing_or_placeholder_uid_permits_only_read_and_backup() {
    let mut devices: Vec<Box<dyn ControllerTransport>> = vec![
        Box::new(MockTransport::default()),
        Box::new(Receiver::default()),
        Box::new(Receiver {
            uid: [0xff; 4],
            ..Default::default()
        }),
    ];
    for dev in &mut devices {
        let dir = Scratch::new();
        let dev = dev.as_mut();
        let snapshot = live(&request("connect"), dev, &dir.0).unwrap();
        assert!(snapshot["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == READ_ONLY_UID));
        let mut req = open_slot(dev, &dir.0, Slot::Slot2);
        req.wireless = Some(true);
        req.profile.as_mut().unwrap().name = "Test".into();
        for op in ["apply", "switch", "global"] {
            req.op = op.into();
            assert!(
                matches!(live(&req,dev,&dir.0),Err(Error::Validation(e)) if e == READ_ONLY_UID)
            );
        }
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
        req.op = "backup".into();
        assert!(live(&req, dev, &dir.0).unwrap()["backup"].is_string());
    }
}

#[test]
fn imports_warn_about_defaulted_sections_without_rejecting_sparse_files() {
    for (fmt, text) in [
        (
            "json",
            r#"{"name":"Test","schema_version":1,"buttons":{"mappings":[]}}"#,
        ),
        (
            "toml",
            "name='Test'\nschema_version=1\n# [sticks]\n[buttons]\nmappings=[]",
        ),
    ] {
        let r = Request {
            format: Some(fmt.into()),
            text: Some(text.into()),
            ..request("import")
        };
        let preview = offline(&r).unwrap().unwrap();
        assert_eq!(preview["profile"]["name"], "Test");
        let warning = preview["warnings"][0].as_str().unwrap();
        assert!(warning.contains("摇杆") && warning.contains("硬件宏") && warning.contains("覆盖"));
        assert!(!warning.contains("按键映射"));
    }
}

#[test]
fn restore_preview_does_not_warn_about_unrelated_draft() {
    let dir = Scratch::new();
    let mut dev = WiredPad::default();
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot1);
    r.op = "preview".into();
    r.profile.as_mut().unwrap().gyro.output_mode = GyroOutputMode::Mouse;
    assert!(!warnings(r.profile.as_ref().unwrap()).is_empty());
    let base = checked(r.baseline.as_ref().unwrap()).unwrap();
    let file = slot_backup(r.identity.as_ref().unwrap(), Slot::Slot1, &base, &dir.0).unwrap();
    r.restore = Some(fs::read_to_string(file).unwrap());
    let p = offline(&r).unwrap().unwrap();
    assert_eq!(
        p["warnings"],
        json!(warnings(&FlydigiCodec.decode_profile(&base).unwrap()))
    );
}

#[test]
fn offline_json_and_toml_preserve_profiles_and_preview_actual_device_changes() {
    let p = offline(&request("default")).unwrap().unwrap()["profile"].clone();
    let mut profile: Profile = parsed(&p);
    profile.name = "竞速🎮".into();
    profile.buttons.mappings.push(ButtonMapping {
        physical: PhysicalButton::M1,
        action: ButtonAction::GamepadButton {
            button: PhysicalButton::A,
        },
        turbo: None,
    });
    for fmt in ["json", "toml"] {
        let mut r = request("export");
        r.format = Some(fmt.into());
        r.profile = Some(profile.clone());
        let result = offline(&r).unwrap().unwrap();
        r.op = "import".into();
        r.text = Some(parsed(&result["text"]));
        let decoded = offline(&r).unwrap().unwrap();
        assert_eq!(decoded["warnings"], json!([]));
        assert_eq!(parsed::<Profile>(&decoded["profile"]), profile);
        r.op = "preview".into();
        let preview = offline(&r).unwrap().unwrap();
        assert!(preview["count"].as_u64().unwrap() > 0);
        assert_eq!(preview["profile"]["name"], "竞速🎮");
        assert_eq!(preview["profile"]["buttons"], decoded["profile"]["buttons"]);
        assert!(preview["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|path| path == "name"));
    }
    assert!(offline(&request("connect")).unwrap().is_none());
}

#[test]
fn reject_malformed_offline_documents_and_requests() {
    assert!(serde_json::from_value::<Request>(json!({"op":"apply","slot":0})).is_err());
    assert!(serde_json::from_value::<Request>(json!({"op":"default","unknown":1})).is_err());
    for (fmt, text) in [
        ("json", "{"),
        ("toml", "schema_version = 99"),
        ("xml", "<profile/>"),
    ] {
        let r = Request {
            format: Some(fmt.into()),
            text: Some(text.into()),
            ..request("import")
        };
        assert!(offline(&r).is_err());
    }
    let mut r = request("preview");
    r.profile = Some(Profile::default());
    r.baseline = Some(vec![0; 1340]);
    assert!(offline(&r).is_err());
    for n in [0, 1, 790, 830, 840, 1290, 1330, 1341] {
        assert!(checked(&vec![0; n]).is_err());
    }
}

#[test]
fn plan_rejects_host_only_mapping_and_invalid_device_names() {
    let base = MockTransport::default().read_raw_slot(Slot::Slot1).unwrap();
    let p = FlydigiCodec.decode_profile(&base).unwrap();
    let mut r = request("apply");
    r.profile = Some(p.clone());
    assert_eq!(plan(&r, &base).unwrap(), base);
    for name in [" bad", "bad ", "123456789🎮", "bad\nname"] {
        r.profile.as_mut().unwrap().name = name.into();
        assert!(plan(&r, &base).is_err());
    }
    r.profile = Some(p.clone());
    r.profile.as_mut().unwrap().gyro.output_mode = GyroOutputMode::Mouse;
    assert!(plan(&r, &base).is_err());
    r.profile = Some(p);
    r.profile
        .as_mut()
        .unwrap()
        .buttons
        .mappings
        .push(ButtonMapping {
            physical: PhysicalButton::M2,
            action: ButtonAction::KeyboardKey { key: "A".into() },
            turbo: None,
        });
    assert!(plan(&r, &base).is_err());
}

#[test]
fn untouched_and_stale_edits_do_not_create_backups_or_write_flash() {
    let dir = Scratch::new();
    let mut dev = WiredPad::default();
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot2);
    assert!(live(&r, &mut dev, &dir.0).is_err());
    r.profile.as_mut().unwrap().name = "New".into();
    let mut changed = dev.read_raw_slot(Slot::Slot2).unwrap();
    // Even a change to a reserved LED byte invalidates the snapshot.
    changed.led_bytes.as_mut().unwrap()[499] ^= 1;
    dev.write_raw_slot(Slot::Slot2, &changed).unwrap();
    assert!(live(&r, &mut dev, &dir.0).is_err());
    assert_eq!(dev.read_raw_slot(Slot::Slot2).unwrap(), changed);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn cannot_write_when_backup_path_is_unusable() {
    let dir = Scratch::new();
    let mut dev = WiredPad::default();
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot3);
    r.profile.as_mut().unwrap().name = "New".into();
    let blocked = dir.0.join("file");
    fs::write(&blocked, b"preserve").unwrap();
    assert!(live(&r, &mut dev, &blocked).is_err());
    assert_eq!(fs::read(blocked).unwrap(), b"preserve");
    assert_eq!(
        dev.read_raw_slot(Slot::Slot3).unwrap().to_archive_bytes(),
        r.baseline.unwrap()
    );
}

#[test]
fn apply_backup_and_restore_are_slot_bound_and_reversible() {
    let dir = Scratch::new();
    let mut dev = WiredPad::default();
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot4);
    let before = r.baseline.clone().unwrap();
    r.profile.as_mut().unwrap().name = "射击".into();
    let applied = live(&r, &mut dev, &dir.0).unwrap();
    assert_eq!(applied["profile"]["name"], "射击");
    let first = archived(&applied["backup"]);
    assert_eq!(first.slot, Some(Slot::Slot4));
    assert_eq!(first.raw.unwrap(), before);
    let path = applied["backup"].as_str().unwrap();
    assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
    let archive = fs::read_to_string(path).unwrap();
    let mut inspect = request("archive");
    inspect.text = Some(archive.clone());
    assert_eq!(offline(&inspect).unwrap().unwrap()["slot"], 4);
    let mut restore = open_slot(&mut dev, &dir.0, Slot::Slot4);
    restore.restore = Some(archive);
    restore.profile = None;
    let edited = dev.read_raw_slot(Slot::Slot4).unwrap();
    restore.slot = Some(Slot::Slot3);
    assert!(plan(&restore, &edited).is_err());
    restore.slot = Some(Slot::Slot4);
    restore.identity = Some("different-controller".into());
    assert!(plan(&restore, &edited).is_err());
    assert!(live(&restore, &mut dev, &dir.0).is_err());
    restore.identity = r.identity;
    let result = live(&restore, &mut dev, &dir.0).unwrap();
    assert_ne!(result["backup"], applied["backup"]);
    assert_eq!(
        archived(&result["backup"]).raw.unwrap(),
        edited.to_archive_bytes()
    );
    assert_eq!(
        dev.read_raw_slot(Slot::Slot4).unwrap().to_archive_bytes(),
        before
    );
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
}

#[test]
fn backup_all_preserves_distinct_slots_and_global_settings_without_switching() {
    let dir = Scratch::new();
    let mut dev = WiredPad::default();
    for n in 1..=4u8 {
        let slot = Slot::try_from(n).unwrap();
        let mut b = dev.read_raw_slot(slot).unwrap();
        b.bytes[229] = n;
        dev.write_raw_slot(slot, &b).unwrap();
    }
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot3);
    r.op = "switch".into();
    assert_eq!(
        live(&r, &mut dev, &dir.0).unwrap()["info"]["active_slot"],
        3
    );
    r.op = "backup".into();
    let result = live(&r, &mut dev, &dir.0).unwrap();
    let files = fs::read_dir(result["backup"].as_str().unwrap()).unwrap();
    let mut found = Vec::new();
    for item in files {
        let file = item.unwrap().path();
        let a = Archive::load(&fs::read_to_string(file).unwrap()).unwrap();
        assert_eq!(Some(a.identity), r.identity);
        if let Some(slot) = a.slot {
            assert_eq!(
                a.raw.unwrap(),
                dev.read_raw_slot(slot).unwrap().to_archive_bytes()
            );
            found.push(slot.as_u8());
        } else {
            assert_eq!(a.global, dev.read_global_settings().unwrap());
            found.push(0);
        }
    }
    found.sort_unstable();
    assert_eq!(found, [0, 1, 2, 3, 4]);
    assert_eq!(dev.device_info().unwrap().active_slot, Slot::Slot3);
}

#[test]
fn crc_and_archive_shape_detect_corruption_and_incompatible_versions() {
    assert_eq!(crc(b"123456789"), 0xcbf43926);
    let dir = Scratch::new();
    let b = MockTransport::default().read_raw_slot(Slot::Slot1).unwrap();
    let path = slot_backup("pad", Slot::Slot1, &b, &dir.0).unwrap();
    let mut env: Envelope = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    env.data.raw.as_mut().unwrap()[1300] ^= 1;
    assert!(Archive::load(&serde_json::to_string(&env).unwrap()).is_err());
    for (version, slot) in [(2, Some(Slot::Slot1)), (1, None)] {
        env.data.version = version;
        env.data.slot = slot;
        env.crc32 = crc(&serde_json::to_vec(&env.data).unwrap());
        assert!(Archive::load(&serde_json::to_string(&env).unwrap()).is_err());
    }
    assert!(Archive::load("{").is_err());
}

#[test]
fn verification_allows_only_dinput_random_id_changes() {
    let expected = MockTransport::default().read_raw_slot(Slot::Slot1).unwrap();
    let mut actual = expected.clone();
    actual.bytes[225] ^= 1;
    verify_slot(ConnectionMode::WiredDInput, &expected, &actual).unwrap();
    assert!(verify_slot(ConnectionMode::WiredXInput, &expected, &actual).is_err());
    assert!(verify_slot(ConnectionMode::WirelessDongle, &expected, &actual).is_err());
    for idx in [0, 224, 227, 839] {
        let mut changed = actual.clone();
        changed.bytes[idx] ^= 1;
        assert!(verify_slot(ConnectionMode::WiredDInput, &expected, &changed).is_err());
    }
    actual.led_bytes.as_mut().unwrap()[499] ^= 1;
    assert!(verify_slot(ConnectionMode::WiredDInput, &expected, &actual).is_err());
}

#[test]
fn global_changes_are_backed_up_validated_and_guarded_against_stale_writes() {
    let dir = Scratch::new();
    let mut dev = WiredPad::default();
    let before = dev.read_global_settings().unwrap().unwrap();
    let mut desired = before.clone();
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot1);
    r.op = "global".into();
    r.original = Some(before.clone());
    desired.polling_rate_hz = 500;
    r.global = Some(desired.clone());
    let changed = live(&r, &mut dev, &dir.0).unwrap();
    assert_eq!(archived(&changed["backup"]).global, Some(before));
    assert!(live(&r, &mut dev, &dir.0).is_err());
    assert_eq!(dev.read_global_settings().unwrap(), Some(desired.clone()));
    r.original = Some(desired.clone());
    r.global.as_mut().unwrap().keymap_enabled = !desired.keymap_enabled;
    assert!(live(&r, &mut dev, &dir.0).is_err());
    r.global = Some(desired.clone());
    r.global.as_mut().unwrap().polling_rate_hz = 2000;
    assert!(live(&r, &mut dev, &dir.0).is_err());
    assert_eq!(dev.read_global_settings().unwrap(), Some(desired));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}

#[test]
fn non_vader_controllers_are_rejected_before_any_backup() {
    let dir = Scratch::new();
    for model in [
        ControllerModel::Apex4,
        ControllerModel::Direwolf4,
        ControllerModel::Unknown,
    ] {
        let mut dev = MockTransport::for_model(model);
        assert!(live(&request("connect"), &mut dev, &dir.0).is_err());
    }
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

/// A receiver that can change its paired controller, disconnect mid-save,
/// or silently fail to persist a write.
#[derive(Default)]
struct Receiver {
    inner: MockTransport,
    uid: [u8; 4],
    re_pair: bool,
    allowed: bool,
    writes: usize,
    commits: usize,
    disconnect_on_commit: bool,
    lose_write: bool,
}

impl ControllerTransport for Receiver {
    fn device_info(&self) -> Result<DeviceInfo> {
        let mut i = self.inner.device_info()?;
        i.mode = ConnectionMode::WirelessDongle;
        Ok(i)
    }
    fn refresh_device_info(&mut self) -> Result<DeviceInfo> {
        if self.re_pair {
            self.uid[3] ^= 1;
        }
        self.device_info()
    }
    fn controller_uid(&self) -> Option<[u8; 4]> {
        Some(self.uid)
    }
    fn allow_wireless_writes(&mut self, allow: bool) {
        self.allowed = allow;
    }
    fn set_active_slot(&mut self, slot: Slot) -> Result<()> {
        assert!(self.allowed);
        self.inner.set_active_slot(slot)
    }
    fn read_raw_slot(&mut self, slot: Slot) -> Result<RawFlashBlob> {
        self.inner.read_raw_slot(slot)
    }
    fn write_raw_slot(&mut self, slot: Slot, blob: &RawFlashBlob) -> Result<()> {
        assert!(self.allowed);
        self.writes += 1;
        if self.lose_write {
            Ok(())
        } else {
            self.inner.write_raw_slot(slot, blob)
        }
    }
    fn save_flash(&mut self) -> Result<()> {
        self.commits += 1;
        if self.disconnect_on_commit {
            Err(Error::Transport("USB disconnected".into()))
        } else {
            self.inner.save_flash()
        }
    }
}

#[test]
fn receiver_writes_require_opt_in_for_every_operation() {
    let dir = Scratch::new();
    let mut dev = Receiver {
        uid: [1, 2, 3, 4],
        ..Default::default()
    };
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot1);
    r.profile.as_mut().unwrap().name = "Wireless".into();
    assert!(live(&r, &mut dev, &dir.0).is_err());
    assert_eq!(dev.writes, 0);
    r.wireless = Some(true);
    live(&r, &mut dev, &dir.0).unwrap();
    assert_eq!((dev.writes, dev.commits), (1, 1));
    r.op = "switch".into();
    r.slot = Some(Slot::Slot2);
    r.wireless = None;
    assert!(live(&r, &mut dev, &dir.0).is_err());
    assert_eq!(dev.device_info().unwrap().active_slot, Slot::Slot1);
}

#[test]
fn receiver_pairing_change_between_read_and_apply_aborts_before_first_write() {
    let dir = Scratch::new();
    let mut dev = Receiver {
        uid: [1, 2, 3, 4],
        ..Default::default()
    };
    let mut r = open_slot(&mut dev, &dir.0, Slot::Slot1);
    r.profile.as_mut().unwrap().name = "Race".into();
    r.wireless = Some(true);
    dev.re_pair = true;
    assert!(live(&r, &mut dev, &dir.0).is_err());
    assert_eq!((dev.writes, dev.commits), (0, 0));
}

#[test]
fn lost_or_ambiguous_commit_returns_error_without_auto_retry_and_retains_backup() {
    for disconnect in [false, true] {
        let dir = Scratch::new();
        let mut dev = Receiver {
            uid: [1, 2, 3, 4],
            disconnect_on_commit: disconnect,
            lose_write: !disconnect,
            ..Default::default()
        };
        let mut r = open_slot(&mut dev, &dir.0, Slot::Slot1);
        r.profile.as_mut().unwrap().name = "New".into();
        r.wireless = Some(true);
        assert!(live(&r, &mut dev, &dir.0).is_err());
        assert_eq!((dev.writes, dev.commits), (1, 1));
        let backup_path = fs::read_dir(&dir.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let original = Archive::load(&fs::read_to_string(backup_path).unwrap()).unwrap();
        assert_eq!(original.raw, r.baseline);
    }
}
