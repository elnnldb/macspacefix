use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One writer at a time. Removal runs several Docker commands at once, and a
/// torn line or a double rotation would make the audit log unreadable.
fn audit_lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

/// Append a local audit line. The terminal log stays free of paths.
pub fn write(action: &str, detail: &str) {
    if cfg!(test) {
        return;
    }
    let Ok(path) = log_file() else {
        log::warn!("audit log was not opened");
        return;
    };
    if let Err(error) = append_line(&path, action, detail) {
        log::warn!("{error}");
    }
}

fn append_line(path: &Path, action: &str, detail: &str) -> Result<(), String> {
    let _guard = audit_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > 2 * 1024 * 1024 {
            let rotated = path.with_extension("log.1");
            fs::rename(path, &rotated)
                .map_err(|error| format!("audit log was not rotated: {error}"))?;
        }
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map_err(|error| format!("audit log was not opened: {error}"))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("audit log permissions were not set: {error}"))?;
    writeln!(file, "{} {action} {detail}", crate::size::now_ms())
        .map_err(|error| format!("audit log was not written: {error}"))?;
    Ok(())
}

fn log_file() -> Result<PathBuf, ()> {
    let home = std::env::var_os("HOME").ok_or(())?;
    let dir = PathBuf::from(home).join("Library/Logs/MacSpaceFix");
    fs::create_dir_all(&dir).map_err(|_| ())?;
    Ok(dir.join("macspacefix.log"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_log_is_owner_only_even_when_it_already_exists() {
        let dir = std::env::temp_dir().join(format!(
            "macspacefix-audit-{}-{}",
            std::process::id(),
            crate::size::now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("macspacefix.log");
        fs::write(&path, "old\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        append_line(&path, "scan", "ok").unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains(" scan ok"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_appends_keep_each_line_whole() {
        let dir = std::env::temp_dir().join(format!(
            "macspacefix-audit-race-{}-{}",
            std::process::id(),
            crate::size::now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("macspacefix.log");
        std::thread::scope(|scope| {
            for worker in 0..8 {
                let path = &path;
                scope.spawn(move || {
                    for n in 0..20 {
                        append_line(path, "trashed", &format!("row-{worker}-{n}")).unwrap();
                    }
                });
            }
        });
        let text = fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 160, "{text}");
        for line in lines {
            assert!(line.contains(" trashed row-"), "{line}");
            assert!(!line.contains("trashed row-") || line.matches("trashed").count() == 1);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
