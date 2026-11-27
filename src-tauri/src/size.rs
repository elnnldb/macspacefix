use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

extern "C" {
    fn geteuid() -> u32;
}

pub fn modified_ms(path: &Path) -> Option<i64> {
    let meta = path.symlink_metadata().ok()?;
    let modified = meta.modified().ok()?;
    millis(modified)
}

pub fn millis(time: SystemTime) -> Option<i64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_millis() as i64)
}

pub fn now_ms() -> i64 {
    millis(SystemTime::now()).unwrap_or(0)
}

pub fn euid() -> u32 {
    unsafe { geteuid() }
}

pub fn dir_size(path: &Path, cancel: &AtomicBool) -> Option<u64> {
    let output = timed_output(
        "du",
        &["-sk", &path.to_string_lossy()],
        Duration::from_secs(90),
        Some(cancel),
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let kb = text.split_whitespace().next()?.parse::<u64>().ok()?;
    Some(kb.saturating_mul(1024))
}

/// Run a command, stop it when `cancel` is set or the timeout elapses, and return its output.
pub fn timed_output(
    program: &str,
    args: &[&str],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<std::process::Output, String> {
    timed_output_with(program, args, timeout, cancel, None)
}

pub fn timed_output_with(
    program: impl AsRef<Path>,
    args: &[&str],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
    path: Option<&str>,
) -> Result<std::process::Output, String> {
    let program = program.as_ref();
    let mut command = Command::new(program);
    command.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    #[cfg(unix)]
    {
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            format!(
                "Could not run {}. Install Docker Desktop or OrbStack, then scan again.",
                program.display()
            )
        } else {
            error.to_string()
        }
    })?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        let _ = stdout_tx.send(buf);
    });
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        let _ = stderr_tx.send(buf);
    });
    let started = Instant::now();
    let status = loop {
        let stopped = cancel.is_some_and(|flag| flag.load(Ordering::Acquire));
        if stopped || started.elapsed() > timeout {
            break Err(if stopped {
                "Stopped.".to_string()
            } else {
                format!("{} took too long and was stopped.", program.display())
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(error) => break Err(error.to_string()),
        }
    };
    let failed = status.is_err();
    if failed {
        release_child(child);
    }
    let wait = if failed {
        Duration::from_millis(400)
    } else {
        Duration::from_secs(5)
    };
    let stdout = stdout_rx.recv_timeout(wait).unwrap_or_default();
    let stderr = stderr_rx.recv_timeout(wait).unwrap_or_default();
    let status = status?;
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

/// Kill the command and return even if it does not exit. Dropping `Child` would
/// wait forever, which is what made Stop look stuck.
fn release_child(mut child: std::process::Child) {
    #[cfg(unix)]
    {
        let pid = child.id();
        if pid > 0 {
            let _ = Command::new("/bin/kill")
                .args(["-KILL", &format!("-{pid}")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    let _ = child.kill();
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) if started.elapsed() >= Duration::from_millis(400) => {
                thread::spawn(move || {
                    let _ = child.wait();
                });
                return;
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

pub fn file_size(path: &Path) -> Option<u64> {
    path.symlink_metadata().ok().map(|meta| meta.len())
}

/// Docker prints sizes with decimal units (`1.5GB`, `32.1kB`).
pub fn parse_docker_bytes(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let split = raw.find(|ch: char| ch.is_ascii_alphabetic())?;
    let number: f64 = raw[..split].trim().parse().ok()?;
    if !number.is_finite() || number < 0.0 {
        return None;
    }
    let unit = raw[split..].trim().to_ascii_lowercase();
    let unit = unit.split_whitespace().next().unwrap_or("");
    let mult: f64 = match unit {
        "b" => 1.0,
        "kb" => 1_000.0,
        "mb" => 1_000_000.0,
        "gb" => 1_000_000_000.0,
        "tb" => 1_000_000_000_000.0,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((number * mult) as u64)
}

pub fn parse_docker_bytes_loose(raw: &str) -> Option<u64> {
    let first = raw.split('(').next()?.trim();
    parse_docker_bytes(first)
}

/// One directory entry. Type and owner come from `lstat`, so a symlink is not followed.
#[derive(Debug)]
pub struct Listed {
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_file: bool,
    pub is_symlink: bool,
}

/// List `dir` on this thread. Stop is checked between entries.
///
/// Type comes from the directory listing, so a symlink is not followed and
/// each entry is not stat'd again.
pub fn list_dir(dir: &Path, cancel: &AtomicBool) -> Result<Vec<Listed>, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    let read = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    let mut entries = Vec::new();
    for entry in read {
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped.".into());
        }
        let entry = entry.map_err(|error| error.to_string())?;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        entries.push(Listed {
            path: entry.path(),
            is_dir: kind.is_dir(),
            is_file: kind.is_file(),
            is_symlink: kind.is_symlink(),
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_units() {
        assert_eq!(parse_docker_bytes("0B"), Some(0));
        assert_eq!(parse_docker_bytes("1.5GB"), Some(1_500_000_000));
        assert_eq!(parse_docker_bytes("32.1kB"), Some(32_100));
        assert_eq!(
            parse_docker_bytes_loose("1.2MB (virtual 100MB)"),
            Some(1_200_000)
        );
        assert!(parse_docker_bytes("nope").is_none());
    }

    #[test]
    fn large_command_output_is_read_while_it_runs() {
        let output = timed_output(
            "/usr/bin/perl",
            &["-e", "print 'x' x 200000"],
            Duration::from_secs(5),
            None,
        )
        .expect("perl");
        assert!(output.status.success());
        assert_eq!(output.stdout.len(), 200_000);
    }

    #[test]
    fn list_dir_returns_a_file_and_stop_skips_the_read() {
        let dir = std::env::temp_dir().join(format!(
            "macspacefix-list-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("note.txt"), "x").unwrap();
        let listed = list_dir(&dir, &AtomicBool::new(false)).unwrap();
        assert!(listed.iter().any(|entry| entry.is_file && !entry.is_symlink));
        let stopped = list_dir(&dir, &AtomicBool::new(true)).unwrap_err();
        assert_eq!(stopped, "Stopped.");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
