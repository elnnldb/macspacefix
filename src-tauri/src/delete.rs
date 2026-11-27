use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use crate::model::{DeleteFailure, DeleteOutcome, DeleteProgress, Item, ItemKind, ScanReport};
use crate::protect::{
    approve_location, is_trash_child, trash_container, valid_docker_id, valid_snapshot_date,
    valid_volume_name, window_path, Guard,
};

pub fn remove(
    report: &ScanReport,
    scan_id: &str,
    ids: &[String],
    cancel: &AtomicBool,
    progress: impl FnMut(DeleteProgress),
) -> Result<DeleteOutcome, String> {
    if report.scan_id != scan_id {
        return Err("The list changed. Review the latest scan before deleting.".into());
    }
    if ids.is_empty() {
        return Err("Select at least one row.".into());
    }
    if ids.len() > 2000 {
        return Err("Select fewer than 2000 rows at a time.".into());
    }

    let home = Path::new(&report.home);
    let mut guard = Guard::load(home);
    guard.extra.extend(
        report
            .protected_prefixes
            .iter()
            .map(|prefix| Path::new(prefix).to_path_buf()),
    );

    let mut outcome = DeleteOutcome {
        removed_ids: Vec::new(),
        failed: Vec::new(),
        cancelled: false,
    };
    let by_id: HashMap<&str, &Item> = report
        .items
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect();
    let mut seen = HashSet::new();
    let mut progress = progress;
    let mut tick = DeleteTick {
        total: ids.iter().collect::<HashSet<_>>().len() as u32,
        removed: 0,
        failed: 0,
        files: 0,
        file_total: 0,
        files_at_row: 0,
        file_total_at_row: 0,
        pending: 0,
        title: String::new(),
        just_removed: Vec::new(),
        emit: &mut progress,
    };
    tick.send();

    let mut jobs = Vec::new();
    for id in ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        let Some(item) = by_id.get(id.as_str()) else {
            outcome.failed.push(DeleteFailure {
                id: id.clone(),
                title: id.clone(),
                message: "That row is not in the latest scan.".into(),
            });
            tick.failed += 1;
            tick.title = id.clone();
            tick.send();
            continue;
        };
        jobs.push(*item);
    }
    let covered: Vec<&Item> = jobs
        .iter()
        .copied()
        .filter(|item| parent_is_selected(item, &jobs))
        .collect();
    let jobs: Vec<&Item> = jobs
        .iter()
        .copied()
        .filter(|item| !parent_is_selected(item, &jobs))
        .collect();

    if !jobs.is_empty() {
        let (disk, remote): (Vec<&Item>, Vec<&Item>) = jobs
            .iter()
            .copied()
            .partition(|item| matches!(item.kind, ItemKind::Directory | ItemKind::File));
        let (tx, rx) = mpsc::channel();
        let next = AtomicUsize::new(0);
        let workers = remote.len().min(4);
        let guard = &guard;
        thread::scope(|scope| {
            if !disk.is_empty() {
                let tx = tx.clone();
                let disk = &disk;
                scope.spawn(move || {
                    for (index, item) in disk.iter().enumerate() {
                        if cancel.load(Ordering::Acquire) {
                            break;
                        }
                        if tx.send(JobEvent::Started(Which::Disk(index))).is_err() {
                            break;
                        }
                        let result = remove_one(item, home, guard, cancel);
                        if tx
                            .send(JobEvent::Finished(Which::Disk(index), result))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            }
            for _ in 0..workers {
                let tx = tx.clone();
                let next = &next;
                let remote = &remote;
                scope.spawn(move || loop {
                    if cancel.load(Ordering::Acquire) {
                        break;
                    }
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = remote.get(index) else {
                        break;
                    };
                    if tx.send(JobEvent::Started(Which::Remote(index))).is_err() {
                        break;
                    }
                    let result = remove_one(item, home, guard, cancel);
                    if tx
                        .send(JobEvent::Finished(Which::Remote(index), result))
                        .is_err()
                    {
                        break;
                    }
                });
            }
            drop(tx);
            while let Ok(event) = rx.recv() {
                match event {
                    JobEvent::Started(which) => {
                        tick.begin_row(job_at(&disk, &remote, which).title.as_str())
                    }
                    JobEvent::Finished(which, result) => {
                        let item = job_at(&disk, &remote, which);
                        let removed = result.is_ok();
                        note_result(&mut outcome, &mut tick, item, result);
                        if removed {
                            absorb_covered(item, &covered, &mut outcome, &mut tick);
                        }
                    }
                }
            }
        });
        if cancel.load(Ordering::Acquire) {
            outcome.cancelled = true;
            tick.send();
        }
    }
    log::info!(
        "delete finished removed={} failed={}",
        outcome.removed_ids.len(),
        outcome.failed.len()
    );
    Ok(outcome)
}

struct DeleteTick<'a> {
    total: u32,
    removed: u32,
    failed: u32,
    files: u64,
    file_total: u64,
    files_at_row: u64,
    file_total_at_row: u64,
    pending: u64,
    title: String,
    just_removed: Vec<String>,
    emit: &'a mut dyn FnMut(DeleteProgress),
}

impl DeleteTick<'_> {
    fn percent(&self) -> u8 {
        if self.total == 0 {
            return 0;
        }
        let finished = (self.removed + self.failed) as f64;
        let mut value = finished;
        if self.removed + self.failed < self.total {
            let row_total = self.file_total.saturating_sub(self.file_total_at_row);
            if row_total > 0 {
                let row_files = self.files.saturating_sub(self.files_at_row);
                value += (row_files as f64 / row_total as f64).min(1.0);
            }
        }
        let percent = (value / self.total as f64) * 100.0;
        percent.round().clamp(0.0, 100.0) as u8
    }

    fn send(&mut self) {
        let progress = DeleteProgress {
            removed: self.removed,
            failed: self.failed,
            total: self.total,
            files: self.files,
            percent: self.percent(),
            title: self.title.clone(),
            ids: std::mem::take(&mut self.just_removed),
        };
        (self.emit)(progress);
    }

    fn begin_row(&mut self, title: &str) {
        self.files_at_row = self.files;
        self.file_total_at_row = self.file_total;
        self.title = title.to_string();
        self.pending = 0;
        self.send();
    }

    fn add_files(&mut self, count: u64) {
        if count == 0 {
            return;
        }
        self.files += count;
        self.pending += count;
        if self.pending >= 25 {
            self.pending = 0;
            self.send();
        }
    }
}

enum Which {
    Disk(usize),
    Remote(usize),
}

enum JobEvent {
    Started(Which),
    Finished(Which, Result<(), String>),
}

fn job_at<'a>(disk: &[&'a Item], remote: &[&'a Item], which: Which) -> &'a Item {
    match which {
        Which::Disk(index) => disk[index],
        Which::Remote(index) => remote[index],
    }
}

fn parent_is_selected(item: &Item, jobs: &[&Item]) -> bool {
    if !matches!(item.kind, ItemKind::Directory | ItemKind::File) {
        return false;
    }
    let path = Path::new(&item.path);
    jobs.iter().any(|other| {
        other.id != item.id
            && matches!(other.kind, ItemKind::Directory | ItemKind::File)
            && path.starts_with(Path::new(&other.path))
            && path != Path::new(&other.path)
    })
}

fn absorb_covered(
    parent: &Item,
    covered: &[&Item],
    outcome: &mut DeleteOutcome,
    tick: &mut DeleteTick<'_>,
) {
    if !matches!(parent.kind, ItemKind::Directory | ItemKind::File) {
        return;
    }
    let parent_path = Path::new(&parent.path);
    let mut added = false;
    for child in covered {
        let path = Path::new(&child.path);
        if path.starts_with(parent_path) && path != parent_path {
            outcome.removed_ids.push(child.id.clone());
            tick.just_removed.push(child.id.clone());
            tick.removed += 1;
            added = true;
        }
    }
    if added {
        tick.send();
    }
}

fn note_result(
    outcome: &mut DeleteOutcome,
    tick: &mut DeleteTick<'_>,
    item: &Item,
    result: Result<(), String>,
) {
    tick.title = item.title.clone();
    match result {
        Ok(()) => {
            outcome.removed_ids.push(item.id.clone());
            tick.just_removed.push(item.id.clone());
            if item.kind == ItemKind::File {
                tick.add_files(1);
            }
            tick.removed += 1;
        }
        Err(message) => {
            let stopped = message == "Stopped.";
            let message = if stopped {
                "Stopped before this finished.".to_string()
            } else {
                plain_removal_error(&item.title, &message)
            };
            if !stopped {
                crate::audit::write("delete-failed", &format!("{} {message}", item.title));
            }
            outcome.failed.push(DeleteFailure {
                id: item.id.clone(),
                title: item.title.clone(),
                message,
            });
            tick.failed += 1;
            if stopped {
                outcome.cancelled = true;
            }
        }
    }
    tick.files_at_row = tick.files;
    tick.file_total_at_row = tick.file_total;
    tick.pending = 0;
    tick.send();
}

fn remove_one(item: &Item, home: &Path, guard: &Guard, cancel: &AtomicBool) -> Result<(), String> {
    if item.protected || !item.deletable {
        return Err("This row is locked or in use.".into());
    }
    match item.kind {
        ItemKind::Directory | ItemKind::File => {
            let path = Path::new(&item.path);
            if is_trash_child(path, home) {
                purge_trash(path, home, guard, cancel)
            } else {
                trash_path(path, home, guard, cancel)
            }
        }
        ItemKind::DiskSnapshot => delete_snapshot(&item.external_id, cancel),
        ItemKind::DockerImage => docker_remove(
            "rmi",
            &item.external_id,
            valid_docker_id,
            Duration::from_secs(30),
            cancel,
        ),
        ItemKind::DockerContainer => docker_remove(
            "rm",
            &item.external_id,
            valid_docker_id,
            Duration::from_secs(12),
            cancel,
        ),
        ItemKind::DockerVolume => {
            if !valid_volume_name(&item.external_id) {
                return Err("Volume name is not safe to pass to Docker.".into());
            }
            if guard.name_matches(&item.external_id) {
                return Err("This volume is on your exclusion list.".into());
            }
            run_docker(
                &["volume", "rm", &item.external_id],
                Duration::from_secs(12),
                cancel,
            )
        }
        ItemKind::DockerBuildCache => run_docker(
            &["builder", "prune", "-af"],
            Duration::from_secs(180),
            cancel,
        ),
    }
}

fn trash_path(path: &Path, home: &Path, guard: &Guard, cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| "Already gone.".to_string())?;
    if meta.file_type().is_symlink() {
        let target = path
            .canonicalize()
            .map_err(|_| "Refusing a link whose target cannot be checked.".to_string())?;
        approve_location(&target, home, guard)?;
    } else if let Ok(canonical) = path.canonicalize() {
        approve_location(&canonical, home, guard)?;
    }
    approve_location(path, home, guard)?;
    refuse_locked_name(path, home, &meta, guard, cancel)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        trash_directory(path, cancel)?;
    } else {
        move_to_trash(path)?;
    }
    Ok(())
}

/// A folder of files is one Trash move. A folder that contains folders is moved
/// one immediate child at a time, so Stop takes effect between those children
/// without moving every nested file on its own.
fn trash_directory(path: &Path, cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    let read = std::fs::read_dir(path).map_err(|error| format!("Could not read it. {error}"))?;
    let mut children = Vec::new();
    let mut nested = false;
    for entry in read {
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped.".into());
        }
        let entry = entry.map_err(|error| format!("Could not read it. {error}"))?;
        let kind = entry
            .file_type()
            .map_err(|error| format!("Could not read it. {error}"))?;
        let is_dir = kind.is_dir() && !kind.is_symlink();
        nested |= is_dir;
        children.push(entry.path());
    }
    if !nested {
        return move_to_trash(path);
    }
    for child in children {
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped.".into());
        }
        move_to_trash(&child)?;
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    move_to_trash(path)
}

fn move_to_trash(path: &Path) -> Result<(), String> {
    trash::delete(path).map_err(|error| format!("Could not move it to Trash. {error}"))?;
    crate::audit::write("trashed", &path.display().to_string());
    Ok(())
}

/// A name lock is checked by directory listing only. The folder itself is still
/// one Trash move, so a large tree is not copied file by file.
fn refuse_locked_name(
    path: &Path,
    home: &Path,
    meta: &std::fs::Metadata,
    guard: &Guard,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if guard.names.is_empty() || !meta.is_dir() || meta.file_type().is_symlink() {
        return Ok(());
    }
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped.".into());
        }
        let read = std::fs::read_dir(&dir).map_err(|error| {
            format!(
                "Could not check {} for a locked name ({error}). It was left in place.",
                window_path(home, &dir)
            )
        })?;
        for entry in read {
            if cancel.load(Ordering::Acquire) {
                return Err("Stopped.".into());
            }
            let entry = entry.map_err(|error| {
                format!(
                    "Could not check {} for a locked name ({error}). It was left in place.",
                    window_path(home, &dir)
                )
            })?;
            if entry
                .file_name()
                .to_str()
                .is_some_and(|name| guard.name_matches(name))
            {
                return Err("This folder contains a name on your exclusion list.".into());
            }
            let kind = entry.file_type().map_err(|error| {
                format!(
                    "Could not check {} for a locked name ({error}). It was left in place.",
                    window_path(home, &entry.path())
                )
            })?;
            if kind.is_dir() && !kind.is_symlink() {
                stack.push(entry.path());
            }
        }
    }
    Ok(())
}

fn purge_trash(path: &Path, home: &Path, guard: &Guard, cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| "Already gone.".to_string())?;
    if meta.file_type().is_symlink() {
        return Err("Refusing to delete a link in Trash.".into());
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| "Could not confirm this Trash path.".to_string())?;
    let root = trash_container(&canonical, home).ok_or("That path is not inside Trash.")?;
    let root = root
        .canonicalize()
        .map_err(|_| "Could not confirm the Trash folder.".to_string())?;
    if canonical == root || !canonical.starts_with(&root) {
        return Err("That path is not inside Trash.".into());
    }
    approve_location(&canonical, home, guard)?;
    approve_location(path, home, guard)?;
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    if meta.is_dir() {
        purge_tree(path, &root, cancel)?;
    } else {
        std::fs::remove_file(path)
            .map_err(|error| format!("Could not delete it from Trash. {error}"))?;
    }
    crate::audit::write("purged", &path.display().to_string());
    Ok(())
}

fn purge_tree(path: &Path, root: &Path, cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| "Already gone.".to_string())?;
    if meta.file_type().is_symlink() {
        std::fs::remove_file(path)
            .map_err(|error| format!("Could not delete it from Trash. {error}"))?;
        return Ok(());
    }
    let canonical = path
        .canonicalize()
        .map_err(|_| "Could not confirm this Trash path.".to_string())?;
    if canonical == *root || !canonical.starts_with(root) {
        return Err("That path is not inside Trash.".into());
    }
    if !meta.is_dir() {
        std::fs::remove_file(path)
            .map_err(|error| format!("Could not delete it from Trash. {error}"))?;
        return Ok(());
    }
    let read = std::fs::read_dir(path)
        .map_err(|error| format!("Could not read it ({error}). It was left in place."))?;
    for entry in read {
        if cancel.load(Ordering::Acquire) {
            return Err("Stopped.".into());
        }
        let entry = entry.map_err(|error| format!("Could not read it. {error}"))?;
        let child = entry.path();
        let kind = entry
            .file_type()
            .map_err(|error| format!("Could not read it. {error}"))?;
        if kind.is_dir() && !kind.is_symlink() {
            purge_tree(&child, root, cancel)?;
        } else {
            std::fs::remove_file(&child)
                .map_err(|error| format!("Could not delete it from Trash. {error}"))?;
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    std::fs::remove_dir(path).map_err(|error| format!("Could not delete it from Trash. {error}"))
}

fn delete_snapshot(date: &str, cancel: &AtomicBool) -> Result<(), String> {
    if !valid_snapshot_date(date) {
        return Err("Snapshot date is not safe to pass through.".into());
    }
    let output = crate::size::timed_output(
        "tmutil",
        &["deletelocalsnapshots", date],
        Duration::from_secs(60),
        Some(cancel),
    )?;
    if output.status.success() {
        crate::audit::write("snapshot-removed", date);
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&output.stderr);
        let text = text.trim();
        if text.is_empty() {
            Err("The snapshot was not removed.".into())
        } else {
            Err(text.chars().take(300).collect())
        }
    }
}

fn docker_remove(
    command: &str,
    id: &str,
    valid: fn(&str) -> bool,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if !valid(id) {
        return Err("Docker id is not safe to pass through.".into());
    }
    run_docker(&[command, id], timeout, cancel)
}

fn run_docker(args: &[&str], timeout: Duration, cancel: &AtomicBool) -> Result<(), String> {
    let output = crate::docker::docker_output(args, timeout, Some(cancel))?;
    if output.status.success() {
        crate::audit::write("docker-removed", &args.join(" "));
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&output.stderr);
        let text = text.trim();
        if text.is_empty() {
            Err("Docker refused the removal.".into())
        } else {
            Err(text.chars().take(300).collect())
        }
    }
}

fn plain_removal_error(title: &str, message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("volume is in use")
        || lower.contains("container is in use")
        || lower.contains("is using its referenced image")
        || lower.contains("image is being used")
    {
        return format!("{title} is in use. It was left in place.");
    }
    if lower.contains("no such volume")
        || lower.contains("no such image")
        || lower.contains("no such container")
    {
        return format!("{title} is already gone.");
    }
    let text = message
        .trim()
        .trim_start_matches("Error response from daemon:")
        .trim();
    let text = match text.rfind('[') {
        Some(start) if text.ends_with(']') => text[..start].trim().trim_end_matches('-').trim(),
        _ => text,
    };
    if text.is_empty() {
        format!("{title} could not be removed. It was left in place.")
    } else {
        format!("{title} could not be removed. {text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{safety_label, Category, ItemKind};

    fn sample(path: &str, protected: bool) -> Item {
        Item {
            id: format!("file:{path}"),
            kind: ItemKind::Directory,
            category: if protected {
                Category::Protected
            } else {
                Category::Build
            },
            title: "target".into(),
            path: path.into(),
            reason: "test".into(),
            detail: String::new(),
            external_id: String::new(),
            bytes: Some(10),
            modified_ms: None,
            protected,
            deletable: !protected,
            caution: false,
            safety: safety_label(protected, !protected, false),
        }
    }

    #[test]
    fn delete_refuses_rows_that_were_not_scanned() {
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec!["/Users/me/code/servers/keep/data".into()],
            items: vec![sample("/Users/me/code/app/target", false)],
        };
        let err = remove(
            &report,
            "other",
            &["file:/Users/me/code/app/target".into()],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap_err();
        assert!(err.contains("latest scan"));

        let outcome = remove(
            &report,
            "scan-1",
            &["file:/tmp/not-in-scan".into()],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(outcome.removed_ids.is_empty());
        assert_eq!(outcome.failed.len(), 1);
    }

    #[test]
    fn snapshot_removal_rejects_a_date_that_is_not_a_date() {
        let mut item = sample("/snapshots/x", false);
        item.kind = ItemKind::DiskSnapshot;
        item.id = "snapshot:bad".into();
        item.external_id = "2026-10-24-125501;reboot".into();
        item.deletable = true;
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec![],
            items: vec![item],
        };
        let outcome = remove(
            &report,
            "scan-1",
            &["snapshot:bad".into()],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(outcome.removed_ids.is_empty());
        assert!(outcome.failed[0].message.contains("not safe"));
    }

    #[test]
    fn delete_refuses_a_protected_row() {
        let path = "/Users/me/code/servers/keep";
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec![],
            items: vec![sample(path, true)],
        };
        let outcome = remove(
            &report,
            "scan-1",
            &[format!("file:{path}")],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(outcome.removed_ids.is_empty());
        assert!(outcome.failed[0].message.contains("locked"));
    }

    #[test]
    fn duplicate_ids_are_attempted_once() {
        let path = "/Users/me/code/servers/keep";
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec![],
            items: vec![sample(path, true)],
        };
        let id = format!("file:{path}");
        let outcome = remove(
            &report,
            "scan-1",
            &[id.clone(), id],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert_eq!(outcome.failed.len(), 1);
    }

    #[test]
    fn refuses_a_link_whose_target_is_outside_cleanup() {
        let dir = std::env::temp_dir().join(format!(
            "macspacefix-link-{}-{}",
            std::process::id(),
            crate::size::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("localtime");
        std::os::unix::fs::symlink("/etc/localtime", &link).unwrap();
        let mut item = sample(link.to_str().unwrap(), false);
        item.kind = ItemKind::File;
        item.id = format!("file:{}", link.display());
        item.path = link.display().to_string();
        item.deletable = true;
        item.protected = false;
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec![],
            items: vec![item],
        };
        let outcome = remove(
            &report,
            "scan-1",
            &[format!("file:{}", link.display())],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(link.symlink_metadata().is_ok(), "the link itself must stay");
        assert!(outcome.removed_ids.is_empty());
        assert!(!outcome.failed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn in_use_volume_error_names_the_volume_and_drops_the_container_id() {
        let message = plain_removal_error(
            "app-data",
            "Error response from daemon: remove app-data: volume is in use - [aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa]",
        );
        assert_eq!(message, "app-data is in use. It was left in place.");
    }

    #[test]
    fn unreadable_child_keeps_the_parent_when_names_are_locked() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "macspacefix-lock-{}-{}",
            std::process::id(),
            crate::size::now_ms()
        ));
        let blocked = dir.join("blocked");
        std::fs::create_dir_all(&blocked).unwrap();
        let mut perms = std::fs::metadata(&blocked).unwrap().permissions();
        perms.set_mode(0o000);
        std::fs::set_permissions(&blocked, perms).unwrap();
        let meta = std::fs::symlink_metadata(&dir).unwrap();
        let mut guard = Guard::default();
        guard.names.push("keep".into());
        let error =
            refuse_locked_name(&dir, &dir, &meta, &guard, &AtomicBool::new(false)).unwrap_err();
        assert!(error.contains("left in place"), "{error}");
        let mut perms = std::fs::metadata(&blocked).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&blocked, perms).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cancel_stops_before_any_row_is_removed() {
        let path = "/tmp/macspacefix-cancel-must-not-run";
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec![],
            items: vec![sample(path, false)],
        };
        let outcome = remove(
            &report,
            "scan-1",
            &[format!("file:{path}")],
            &AtomicBool::new(true),
            |_| {},
        )
        .unwrap();
        assert!(outcome.cancelled);
        assert!(outcome.removed_ids.is_empty());
        assert!(outcome.failed.is_empty());
    }

    #[test]
    fn a_selected_parent_covers_its_child() {
        let parent = sample("/tmp/macspacefix-parent", false);
        let mut child = sample("/tmp/macspacefix-parent/nested", false);
        child.id = "file:/tmp/macspacefix-parent/nested".into();
        let jobs = [&parent, &child];
        assert!(!parent_is_selected(&parent, &jobs));
        assert!(parent_is_selected(&child, &jobs));
    }

    #[test]
    fn selected_child_is_removed_with_its_parent() {
        let root = std::env::temp_dir().join(format!(
            "macspacefix-cover-{}-{}",
            std::process::id(),
            crate::size::now_ms()
        ));
        let parent = root.join("parent");
        let child = parent.join("nested");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("note.txt"), "x").unwrap();
        let parent_path = parent.to_string_lossy().to_string();
        let child_path = child.to_string_lossy().to_string();
        let mut parent_item = sample(&parent_path, false);
        parent_item.id = format!("dir:{parent_path}");
        let mut child_item = sample(&child_path, false);
        child_item.id = format!("dir:{child_path}");
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec![],
            items: vec![parent_item, child_item],
        };
        let mut live = Vec::new();
        let outcome = remove(
            &report,
            "scan-1",
            &[format!("dir:{parent_path}"), format!("dir:{child_path}")],
            &AtomicBool::new(false),
            |progress| {
                if !progress.ids.is_empty() {
                    live.push(progress.ids.clone());
                }
            },
        )
        .unwrap();
        let announced: std::collections::HashSet<&str> =
            live.iter().flatten().map(String::as_str).collect();
        assert!(announced.contains(format!("dir:{parent_path}").as_str()));
        assert!(announced.contains(format!("dir:{child_path}").as_str()));
        assert!(
            outcome.failed.is_empty(),
            "{:?}",
            outcome
                .failed
                .iter()
                .map(|row| &row.message)
                .collect::<Vec<_>>()
        );
        assert_eq!(outcome.removed_ids.len(), 2);
        assert!(!parent.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn two_remote_rows_both_finish() {
        let mut first = sample("/snapshots/a", false);
        first.kind = ItemKind::DiskSnapshot;
        first.id = "snapshot:a".into();
        first.external_id = "not-a-date".into();
        first.deletable = true;
        let mut second = sample("/snapshots/b", false);
        second.kind = ItemKind::DiskSnapshot;
        second.id = "snapshot:b".into();
        second.external_id = "also-bad".into();
        second.deletable = true;
        let report = ScanReport {
            scan_id: "scan-1".into(),
            home: "/Users/me".into(),
            scanned_at_ms: 0,
            duration_ms: 0,
            cancelled: false,
            warnings: vec![],
            protected_prefixes: vec![],
            items: vec![first, second],
        };
        let outcome = remove(
            &report,
            "scan-1",
            &["snapshot:a".into(), "snapshot:b".into()],
            &AtomicBool::new(false),
            |_| {},
        )
        .unwrap();
        assert!(outcome.removed_ids.is_empty());
        assert_eq!(outcome.failed.len(), 2);
        assert!(outcome
            .failed
            .iter()
            .all(|row| row.message.contains("not safe")));
    }
}
