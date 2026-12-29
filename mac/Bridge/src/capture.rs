//! One-shot macOS fallback when the Xbox driver owns interface zero. No agent,
//! driver, service, sudoers entry or persistent privileged process is installed.
use super::*;
use sp::transport::xinput::{RusbXInputPipe, XInputSession};
use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;

fn console_user() -> Result<(u32, u32, PathBuf)> {
    let uid = fs::metadata("/dev/console")?.uid();
    if uid < 501 || unsafe { libc::geteuid() } != 0 {
        return Err(invalid("请从已登录的 macOS 桌面授权访问接收器。"));
    }
    // Copy the passwd entry before creating the libusb event thread.
    unsafe {
        let pw = libc::getpwuid(uid);
        if pw.is_null() || (*pw).pw_dir.is_null() || (*pw).pw_gid == 0 {
            return Err(invalid("无法识别桌面用户。"));
        }
        let home = PathBuf::from(OsStr::from_bytes(CStr::from_ptr((*pw).pw_dir).to_bytes()));
        if !home.is_absolute() || home == Path::new("/") {
            return Err(invalid("无法确定用户目录。"));
        }
        Ok((uid, (*pw).pw_gid, home))
    }
}

fn drop_privileges(uid: u32, gid: u32) -> Result<()> {
    // Permanently relinquish administrator rights before opening any user file,
    // decoding the request or issuing any controller protocol command.
    unsafe {
        if libc::setgroups(1, &gid) != 0
            || libc::setgid(gid) != 0
            || libc::setuid(uid) != 0
            || libc::getuid() != uid
            || libc::geteuid() != uid
            || libc::getegid() != gid
        {
            return Err(invalid("无法切回普通用户，已停止本次访问。"));
        }
    }
    Ok(())
}

pub(super) fn session(path: &Path, changes: bool) -> Result<Value> {
    let (uid, gid, home) = console_user()?;
    let (pipe, serial) = RusbXInputPipe::open_captured()?;
    drop_privileges(uid, gid)?;
    let dir = home.join("Library/Application Support/Space Penguin/Backups");
    let _lock = operation_lock(&dir).map_err(|e| invalid(format!("备份目录不可用 · {e}")))?;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| invalid(format!("读取临时授权请求失败 · {e}")))?;
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != uid || m.mode() & 0o077 != 0 || m.len() > LIMIT {
        return Err(invalid("授权请求文件无效。"));
    }
    let mut data = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(invalid("授权请求文件过大。"));
    }
    let req: Request = serde_json::from_slice(&data)?;
    let allowed = if changes {
        matches!(req.op.as_str(), "apply" | "switch" | "global")
    } else {
        matches!(req.op.as_str(), "connect" | "read" | "backup" | "inspect")
    };
    if !allowed {
        return Err(invalid("操作不在本次授权范围内。"));
    }
    // The Apple driver has just released the pad. Allow its interrupt
    // endpoints to resume before asking for GamePadInfo.
    std::thread::sleep(std::time::Duration::from_millis(250));
    let mut dev = XInputSession::try_new(pipe, serial)?;
    if req.op == "inspect" {
        let info = dev.device_info()?;
        let id = identity(&dev, &info)?;
        let mut result = live(
            &Request {
                op: "connect".into(),
                ..Default::default()
            },
            &mut dev,
            &dir,
        )
        .unwrap_or_else(|e| json!({"error":e.to_string(),"info":info,"identity":id}));
        let backup = live(
            &Request {
                op: "backup".into(),
                identity: result["identity"].as_str().map(str::to_owned),
                ..Default::default()
            },
            &mut dev,
            &dir,
        );
        match backup {
            Ok(value) => result["backup"] = value["backup"].clone(),
            Err(e) => result["backup_error"] = Value::String(e.to_string()),
        }
        return Ok(result);
    }
    live(&req, &mut dev, &dir)
}

pub(super) fn publish(request: &Path, result: &Value) -> Result<()> {
    let uid = unsafe { libc::geteuid() };
    if uid < 501
        || unsafe { libc::getuid() } != uid
        || request.file_name() != Some(OsStr::new("request.json"))
    {
        return Err(invalid("未开启快速回传。"));
    }
    let parent = required(request.parent())?;
    let meta = parent.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return Err(invalid("临时目录权限无效。"));
    }
    let tmp = parent.join("reply.part");
    let mut out = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    out.write_all(&serde_json::to_vec(result)?)?;
    drop(out);
    fs::rename(tmp, parent.join("reply.json"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_reply_is_published_only_to_the_expected_directory() {
        if unsafe { libc::geteuid() } < 501 {
            return;
        }
        let d = std::env::temp_dir().join(format!("sp-publish-{}", stamp()));
        fs::DirBuilder::new().mode(0o700).create(&d).unwrap();
        let obj = json!({"backup":"备份"});
        assert!(publish(&d.join("bad.json"), &obj).is_err());
        publish(&d.join("request.json"), &obj).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(d.join("reply.json")).unwrap()).unwrap(),
            obj
        );
        fs::remove_dir_all(d).unwrap();
    }
}
