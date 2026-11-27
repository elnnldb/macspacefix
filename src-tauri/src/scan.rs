use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::classify::classify_dir;
use crate::docker::{attach_docker_lists, load_docker_lists, prepare_docker};
use crate::model::{Category, Item, ItemKind, Progress, ScanReport};
use crate::protect::{
    approve_location, collapse_nested_locks, is_personal_library, locked_dir, snapshot_date,
    usable_project_root, window_path, Guard,
};
use crate::size::{dir_size, file_size, list_dir, modified_ms, now_ms, timed_output};

const SKIP_NAMES: &[&str] = &[".git", ".hg", ".svn", ".Trash", "Movies", "OrbStack"];

pub fn run(cancel: &AtomicBool, mut progress: impl FnMut(Progress)) -> ScanReport {
    let started = Instant::now();
    let home = home_dir();
    let mut guard = Guard::load(&home);
    let mut warnings = Vec::new();
    let mut items = Vec::new();

    progress(tick("Checking Docker", "", 0, 0, 0));
    let mut docker_head = if !cancel.load(Ordering::Acquire) {
        Some(prepare_docker(&guard, cancel))
    } else {
        None
    };
    if let Some(head) = &docker_head {
        guard
            .extra
            .extend(head.scan.protected_paths.iter().cloned());
    }
    let fetch_lists = docker_head.as_ref().is_some_and(|head| head.fetch_lists);

    let mut roots = project_roots(&home, &guard);
    roots.extend(personal_roots(&home));

    let lists = thread::scope(|scope| {
        let fetch = fetch_lists.then(|| scope.spawn(|| load_docker_lists(cancel)));
        if !cancel.load(Ordering::Acquire) {
            let mut last = Instant::now();
            let mut visits = items.len() as u32;
            let mut unread = 0u32;
            for root in &roots {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let phase = if is_personal_root(&home, root) {
                    "Looking through personal folders"
                } else {
                    "Looking through projects"
                };
                walk(
                    root,
                    &home,
                    &guard,
                    cancel,
                    &mut items,
                    &mut warnings,
                    &mut unread,
                    &mut |path| {
                        visits += 1;
                        if last.elapsed() >= Duration::from_millis(150) {
                            progress(tick(
                                phase,
                                &window_path(&home, Path::new(path)),
                                visits,
                                0,
                                0,
                            ));
                            last = Instant::now();
                        }
                    },
                );
            }
            if unread > UNREAD_SHOWN {
                warnings.push(format!(
                    "{} more folders could not be read.",
                    unread - UNREAD_SHOWN
                ));
            }
        }

        if !cancel.load(Ordering::Acquire) {
            progress(tick("Reading caches", "", items.len() as u32, 0, 0));
            collect_known(&home, &guard, cancel, &mut items);
            collect_personal_libraries(&home, &guard, cancel, &mut items, &mut warnings);
            collect_loose_files(&home, &guard, cancel, &mut items);
            collect_temp(&home, &guard, cancel, &mut items);
            collect_trash(&home, &guard, cancel, &mut items);
            collect_volumes(&home, &guard, cancel, &mut items);
            collect_snapshots(cancel, &mut items, &mut warnings);
        }
        fetch.and_then(|job| job.join().ok())
    });

    if let Some(head) = docker_head.as_mut() {
        if let Some(lists) = lists {
            attach_docker_lists(&mut head.scan, &guard, cancel, lists);
        }
        warnings.extend(std::mem::take(&mut head.scan.warnings));
        items.extend(std::mem::take(&mut head.scan.items));
    }

    collapse_nested_locks(&mut items);
    dedup(&mut items);

    let size_total = items.iter().filter(|item| needs_dir_size(item)).count() as u32;
    if !cancel.load(Ordering::Relaxed) {
        measure(&home, &mut items, cancel, size_total, &mut progress);
    }

    items.sort_by(|left, right| {
        right
            .bytes
            .unwrap_or(0)
            .cmp(&left.bytes.unwrap_or(0))
            .then_with(|| left.path.cmp(&right.path))
    });

    let prefixes = guard
        .extra
        .iter()
        .map(|path| path.display().to_string())
        .collect();

    let cancelled = cancel.load(Ordering::Relaxed);
    let duration_ms = started.elapsed().as_millis() as u64;
    log::info!(
        "scan finished items={} cancelled={} warnings={} duration_ms={}",
        items.len(),
        cancelled,
        warnings.len(),
        duration_ms
    );
    for warning in &warnings {
        crate::audit::write("scan-warning", warning);
    }

    ScanReport {
        scan_id: next_scan_id(),
        home: home.display().to_string(),
        scanned_at_ms: now_ms(),
        duration_ms,
        cancelled,
        warnings,
        protected_prefixes: prefixes,
        items,
    }
}

fn next_scan_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    format!(
        "{}-{}-{}",
        now_ms(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

fn tick(phase: &str, path: &str, found: u32, sized: u32, size_total: u32) -> Progress {
    Progress {
        phase: phase.to_string(),
        path: path.to_string(),
        found,
        sized,
        size_total,
    }
}

fn measure_workers(jobs: usize) -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4);
    jobs.min(cpus.clamp(4, 8)).max(1)
}

fn needs_dir_size(item: &Item) -> bool {
    matches!(item.kind, ItemKind::Directory) && item.bytes.is_none()
}

fn measure(
    home: &Path,
    items: &mut [Item],
    cancel: &AtomicBool,
    size_total: u32,
    progress: &mut impl FnMut(Progress),
) {
    let jobs: Vec<(usize, String)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| needs_dir_size(item))
        .map(|(index, item)| (index, item.path.clone()))
        .collect();
    if jobs.is_empty() {
        return;
    }

    let next = AtomicUsize::new(0);
    let (result_tx, result_rx) = mpsc::channel::<(usize, Option<u64>)>();
    let jobs = &jobs;
    let next = &next;

    let workers = measure_workers(jobs.len());
    thread::scope(|scope| {
        for _ in 0..workers {
            let result_tx = result_tx.clone();
            scope.spawn(move || loop {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let cursor = next.fetch_add(1, Ordering::Relaxed);
                if cursor >= jobs.len() {
                    break;
                }
                let (index, path) = &jobs[cursor];
                let bytes = dir_size(Path::new(path), cancel);
                if result_tx.send((*index, bytes)).is_err() {
                    break;
                }
            });
        }
        drop(result_tx);

        let mut sized = 0u32;
        let mut last = Instant::now();
        while let Ok((index, bytes)) = result_rx.recv() {
            if let Some(item) = items.get_mut(index) {
                item.bytes = bytes;
            }
            sized += 1;
            if last.elapsed() >= Duration::from_millis(150) {
                let current = items
                    .get(index)
                    .map(|item| item.path.as_str())
                    .unwrap_or("");
                progress(tick(
                    "Measuring folders",
                    &window_path(home, Path::new(current)),
                    items.len() as u32,
                    sized,
                    size_total,
                ));
                last = Instant::now();
            }
        }
    });
}

#[cfg(test)]
fn discover_files(root: &Path, home: &Path, guard: &Guard) -> Vec<Item> {
    let cancel = AtomicBool::new(false);
    let mut items = Vec::new();
    let mut warnings = Vec::new();
    let mut unread = 0u32;
    walk(
        root,
        home,
        guard,
        &cancel,
        &mut items,
        &mut warnings,
        &mut unread,
        &mut |_| {},
    );
    collapse_nested_locks(&mut items);
    dedup(&mut items);
    items
}

const UNREAD_SHOWN: u32 = 12;

fn walk(
    dir: &Path,
    home: &Path,
    guard: &Guard,
    cancel: &AtomicBool,
    items: &mut Vec<Item>,
    warnings: &mut Vec<String>,
    unread: &mut u32,
    seen: &mut impl FnMut(&str),
) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    seen(&dir.display().to_string());

    if let Some(hit) = guard.covers(dir) {
        items.push(locked_dir(dir, hit, modified_ms(dir)));
        return;
    }
    if guard.skipped(dir) {
        return;
    }
    if let Some(class) = classify_dir(dir) {
        if guard.seals_descendant(dir) {
            return;
        }
        if approve_location(dir, home, guard).is_ok() {
            let mut item = Item::disk(
                dir.display().to_string(),
                title_of(dir),
                class.category,
                class.reason.to_string(),
                ItemKind::Directory,
                false,
                class.caution,
                modified_ms(dir),
            );
            item.bytes = None;
            items.push(item);
        }
        return;
    }
    if is_personal_library(dir, home) {
        push_dir(
            items,
            home,
            guard,
            dir,
            Category::Disk,
            library_reason(dir),
            true,
        );
        return;
    }

    let entries = match list_dir(dir, cancel) {
        Ok(entries) => entries,
        Err(message) if message == "Stopped." => return,
        Err(message) => {
            *unread += 1;
            if *unread <= UNREAD_SHOWN {
                warnings.push(format!(
                    "Could not read {} ({message})",
                    window_path(home, dir)
                ));
            }
            return;
        }
    };

    for entry in entries {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if entry.is_symlink || !entry.is_dir {
            continue;
        }
        let path = entry.path;
        if skip_name(&path) {
            continue;
        }
        walk(&path, home, guard, cancel, items, warnings, unread, seen);
    }
}

fn skip_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
        return true;
    };
    SKIP_NAMES.contains(&name)
}

fn title_of(path: &Path) -> String {
    path.file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("folder")
        .to_string()
}

fn collect_known(home: &Path, guard: &Guard, cancel: &AtomicBool, items: &mut Vec<Item>) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let specs = [
        (
            home.join(".npm"),
            Category::Cache,
            "npm cache. Safe to remove; downloads again when needed.",
            false,
        ),
        (
            home.join(".cargo/registry"),
            Category::Dependencies,
            "Cargo registry. Crates download again on the next build.",
            true,
        ),
        (
            home.join(".cargo/git"),
            Category::Dependencies,
            "Cargo git checkouts. They clone again on the next build.",
            true,
        ),
        (
            home.join(".gradle/caches"),
            Category::Cache,
            "Gradle caches.",
            false,
        ),
        (
            home.join(".gradle/daemon"),
            Category::Logs,
            "Gradle daemon logs.",
            true,
        ),
        (
            home.join(".gradle/wrapper/dists"),
            Category::Dependencies,
            "Gradle distributions downloaded by the wrapper.",
            true,
        ),
        (
            home.join(".m2/repository"),
            Category::Dependencies,
            "Maven local repository. Dependencies download again.",
            true,
        ),
        (
            home.join(".pub-cache"),
            Category::Dependencies,
            "Dart and Flutter package cache.",
            true,
        ),
        (
            home.join(".cocoapods"),
            Category::Dependencies,
            "CocoaPods cache.",
            true,
        ),
        (
            home.join(".bundle/cache"),
            Category::Cache,
            "RubyGems cache.",
            false,
        ),
        (
            home.join(".cache"),
            Category::Cache,
            "User cache directory.",
            false,
        ),
        (
            home.join("go/pkg/mod"),
            Category::Dependencies,
            "Go module cache.",
            true,
        ),
        (
            home.join("go/pkg/sumdb"),
            Category::Cache,
            "Go checksum database cache.",
            false,
        ),
        (
            home.join("Library/Developer/CoreSimulator/Caches"),
            Category::Cache,
            "iOS Simulator caches.",
            false,
        ),
        (
            home.join(".android/cache"),
            Category::Cache,
            "Android SDK cache.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/Cache"),
            Category::Cache,
            "Cursor cache. The editor recreates it.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/CachedData"),
            Category::Cache,
            "Cursor cached program data. The editor recreates it.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/CachedProfilesData"),
            Category::Cache,
            "Cursor profile cache.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/Code Cache"),
            Category::Cache,
            "Cursor code cache.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/GPUCache"),
            Category::Cache,
            "Cursor graphics cache.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/DawnGraphiteCache"),
            Category::Cache,
            "Cursor graphics cache.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/DawnWebGPUCache"),
            Category::Cache,
            "Cursor graphics cache.",
            false,
        ),
        (
            home.join("Library/Application Support/Cursor/logs"),
            Category::Logs,
            "Cursor logs.",
            true,
        ),
        (
            home.join("Library/Application Support/Cursor/AgentStores"),
            Category::Disk,
            "Cursor agent store. Removing it drops saved agent data on this Mac.",
            true,
        ),
        (
            home.join("Library/Application Support/Cursor/User/globalStorage"),
            Category::Disk,
            "Cursor local state, including chat history stored on this Mac. Quit Cursor first. The next launch creates an empty database.",
            true,
        ),
        (
            home.join("Library/Application Support/Cursor/User/workspaceStorage"),
            Category::Disk,
            "Cursor workspace state for folders you have opened.",
            true,
        ),
        (
            home.join("Library/Application Support/Cursor/User/History"),
            Category::Disk,
            "Cursor local file history.",
            true,
        ),
    ];

    for (path, category, reason, caution) in specs {
        push_dir(items, home, guard, &path, category, reason, caution);
    }

    push_children(
        items,
        home,
        guard,
        &home.join(".android/avd"),
        Category::Simulator,
        "Android emulator image. Creating that emulator again downloads it.",
        |_| true,
    );

    for bucket in &guard.offer {
        push_dir(
            items,
            home,
            guard,
            bucket,
            Category::Build,
            "Folder from your exclusion list. Confirm it can be created again.",
            true,
        );
    }

    push_children(
        items,
        home,
        guard,
        &home.join("Library/Caches"),
        Category::Cache,
        "Cache folder. macOS and apps recreate it.",
        |name| name.starts_with("com.apple."),
    );
    push_children(
        items,
        home,
        guard,
        &home.join("Library/Logs"),
        Category::Logs,
        "Log folder.",
        |_| true,
    );
    push_children(
        items,
        home,
        guard,
        &home.join("Library/Developer/Xcode/DerivedData"),
        Category::Build,
        "Xcode DerivedData. The next build recreates it.",
        |_| false,
    );
    push_children(
        items,
        home,
        guard,
        &home.join("Library/Developer/Xcode/Archives"),
        Category::Build,
        "Xcode archive. Keep it if you still need that build.",
        |_| true,
    );
    push_children(
        items,
        home,
        guard,
        &home.join("Library/Developer/CoreSimulator/Devices"),
        Category::Simulator,
        "iOS Simulator device. Apps installed in the simulator go with it.",
        |_| true,
    );
    for folder in [
        "Library/Developer/Xcode/iOS DeviceSupport",
        "Library/Developer/Xcode/watchOS DeviceSupport",
        "Library/Developer/Xcode/tvOS DeviceSupport",
    ] {
        push_children(
            items,
            home,
            guard,
            &home.join(folder),
            Category::Disk,
            "Xcode device support. It is copied again the next time that device connects.",
            |_| true,
        );
    }
}

fn push_children(
    items: &mut Vec<Item>,
    home: &Path,
    guard: &Guard,
    dir: &Path,
    category: Category,
    reason: &str,
    caution_for: impl Fn(&str) -> bool,
) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path
            .symlink_metadata()
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(true)
        {
            continue;
        }
        if !path.is_dir() {
            continue;
        }
        let name = title_of(&path);
        push_dir(
            items,
            home,
            guard,
            &path,
            category,
            reason,
            caution_for(&name),
        );
    }
}

fn push_dir(
    items: &mut Vec<Item>,
    home: &Path,
    guard: &Guard,
    path: &Path,
    category: Category,
    reason: &str,
    caution: bool,
) {
    if !path.is_dir() {
        return;
    }
    if let Some(hit) = guard.covers(path) {
        items.push(locked_dir(path, hit, modified_ms(path)));
        return;
    }
    if guard.seals_descendant(path) {
        items.push(locked_dir(
            path,
            crate::protect::LockHit {
                label: "This folder contains an excluded path.",
            },
            modified_ms(path),
        ));
        return;
    }
    if approve_location(path, home, guard).is_err() {
        return;
    }
    items.push(Item::disk(
        path.display().to_string(),
        title_of(path),
        category,
        reason.to_string(),
        ItemKind::Directory,
        false,
        caution,
        modified_ms(path),
    ));
}

fn collect_temp(home: &Path, guard: &Guard, cancel: &AtomicBool, items: &mut Vec<Item>) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    for root in [
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/tmp"),
        PathBuf::from("/private/var/tmp"),
        std::env::temp_dir(),
        home.join("tmp"),
    ] {
        let key = root.canonicalize().unwrap_or_else(|_| root.clone());
        if !seen.insert(key) {
            continue;
        }
        collect_entries(
            items,
            home,
            guard,
            cancel,
            &root,
            Category::Temporary,
            "Temporary file. Leave it if a build or installer is still using it.",
            "",
        );
    }
}

fn collect_trash(home: &Path, guard: &Guard, cancel: &AtomicBool, items: &mut Vec<Item>) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    collect_entries(
        items,
        home,
        guard,
        cancel,
        &home.join(".Trash"),
        Category::Trash,
        "Already in Trash. Removing this deletes it permanently.",
        "Trash on this Mac",
    );
}

fn collect_volumes(home: &Path, guard: &Guard, cancel: &AtomicBool, items: &mut Vec<Item>) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let entries = match list_dir(Path::new("/Volumes"), cancel) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let home_trash = home.join(".Trash").canonicalize().ok();
    let uid = crate::size::euid().to_string();
    for entry in entries {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        if entry.is_symlink {
            continue;
        }
        let volume = entry.path;
        let Some(name) = volume.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if name.is_empty() || name == "." || name == ".." {
            continue;
        }
        let trash = volume.join(".Trashes").join(&uid);
        if home_trash
            .as_ref()
            .is_some_and(|home_trash| trash.canonicalize().ok().as_ref() == Some(home_trash))
        {
            continue;
        }
        collect_entries(
            items,
            home,
            guard,
            cancel,
            &trash,
            Category::Trash,
            "Already in Trash on another volume. Removing this deletes it permanently.",
            &format!("Trash on {name}"),
        );
        collect_entries(
            items,
            home,
            guard,
            cancel,
            &volume.join(".TemporaryItems"),
            Category::Temporary,
            "Temporary files left on a mounted volume.",
            &format!("Temporary files on {name}"),
        );
    }
}

fn collect_snapshots(cancel: &AtomicBool, items: &mut Vec<Item>, warnings: &mut Vec<String>) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let output = timed_output(
        "tmutil",
        &["listlocalsnapshots", "/"],
        Duration::from_secs(20),
        Some(cancel),
    );
    let output = match output {
        Ok(output) if output.status.success() => output,
        Ok(_) => {
            warnings.push(
                "Local snapshots were not listed. Disk space they use was not checked.".into(),
            );
            return;
        }
        Err(message) => {
            if message != "Stopped." {
                warnings.push(
                    "Local snapshots were not listed. Disk space they use was not checked.".into(),
                );
            }
            return;
        }
    };
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let Some(date) = snapshot_date(line) else {
            continue;
        };
        items.push(Item::snapshot(date, line.trim()));
    }
}

fn collect_entries(
    items: &mut Vec<Item>,
    home: &Path,
    guard: &Guard,
    cancel: &AtomicBool,
    dir: &Path,
    category: Category,
    reason: &str,
    detail: &str,
) {
    let entries = match list_dir(dir, cancel) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    let uid = crate::size::euid();
    for entry in entries {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        let path = entry.path;
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else {
            continue;
        };
        if name.starts_with('.') || entry.is_symlink || !(entry.is_file || entry.is_dir) {
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.uid() != uid {
            continue;
        }
        let kind = if entry.is_dir {
            ItemKind::Directory
        } else {
            ItemKind::File
        };
        let protected = guard.covers(&path).is_some() || guard.seals_descendant(&path);
        if !protected && approve_location(&path, home, guard).is_err() {
            continue;
        }
        let mut item = Item::disk(
            path.display().to_string(),
            name.to_string(),
            category,
            if protected {
                "This stays locked because it is on your exclusion list.".to_string()
            } else {
                reason.to_string()
            },
            kind,
            protected,
            true,
            modified_ms(&path),
        );
        if !detail.is_empty() {
            item.detail = detail.to_string();
        }
        if entry.is_file {
            item.bytes = file_size(&path);
        }
        items.push(item);
    }
}

fn personal_roots(home: &Path) -> Vec<PathBuf> {
    ["Desktop", "Documents", "Downloads", "Pictures", "Music"]
        .into_iter()
        .map(|name| home.join(name))
        .filter(|path| path.is_dir())
        .collect()
}

fn is_personal_root(home: &Path, path: &Path) -> bool {
    personal_roots(home).iter().any(|root| root == path)
}

fn library_reason(path: &Path) -> &'static str {
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("");
    if name.ends_with(".photoslibrary") {
        "Photo library. Removing it moves the library to Trash."
    } else if name.ends_with(".musiclibrary") {
        "Music library. Removing it moves the library to Trash."
    } else if name == "Mail" {
        "Mail library. Removing it moves your mail to Trash."
    } else {
        "Messages library. Removing it moves your conversations to Trash."
    }
}

fn collect_personal_libraries(
    home: &Path,
    guard: &Guard,
    cancel: &AtomicBool,
    items: &mut Vec<Item>,
    warnings: &mut Vec<String>,
) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    for (path, label) in [
        (home.join("Library/Mail"), "Mail"),
        (home.join("Library/Messages"), "Messages"),
    ] {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        match path.symlink_metadata() {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
                push_dir(
                    items,
                    home,
                    guard,
                    &path,
                    Category::Disk,
                    library_reason(&path),
                    true,
                );
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                warnings.push(format!(
                    "Could not read {label}. macOS privacy protection blocked it. Full Disk Access for this app is required to list it. Root does not bypass that."
                ));
            }
            _ => {}
        }
    }
}

fn collect_loose_files(home: &Path, guard: &Guard, cancel: &AtomicBool, items: &mut Vec<Item>) {
    if cancel.load(Ordering::Acquire) {
        return;
    }
    for root in personal_roots(home) {
        collect_entries(
            items,
            home,
            guard,
            cancel,
            &root,
            Category::Disk,
            "File in a personal folder. It goes to Trash only if you select it.",
            "",
        );
    }
}

fn project_roots(home: &Path, guard: &Guard) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for rel in ["go/src", "src", "dev", "Developer", "code", "projects"] {
        let path = home.join(rel);
        if path.is_dir() {
            roots.push(path);
        }
    }
    for path in &guard.roots {
        if path.is_dir()
            && usable_project_root(home, path)
            && !roots.iter().any(|have| have == path)
        {
            roots.push(path.clone());
        }
    }
    roots
}

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
        .unwrap_or_else(|| PathBuf::from("/Users"))
}

fn dedup(items: &mut Vec<Item>) {
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.id.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicBool;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn walk_finds_build_output_and_honors_exclusions() {
        let scratch = Scratch(std::env::temp_dir().join(format!(
            "macspacefix-scan-{}-{}",
            std::process::id(),
            now_ms()
        )));
        let root = &scratch.0;
        fs::create_dir_all(root.join("proj/node_modules")).unwrap();
        fs::write(root.join("proj/package.json"), "{}").unwrap();
        fs::write(root.join("proj/node_modules/left.txt"), "x").unwrap();
        fs::create_dir_all(root.join("proj/src")).unwrap();
        fs::write(root.join("proj/src/main.js"), "console.log(1)").unwrap();

        fs::create_dir_all(root.join("rust/target/debug")).unwrap();
        fs::write(root.join("rust/Cargo.toml"), "[package]\nname=\"x\"\n").unwrap();
        fs::write(root.join("rust/target/debug/app"), "bin").unwrap();

        fs::create_dir_all(root.join("plain/target")).unwrap();
        fs::write(root.join("plain/target/notes.txt"), "keep").unwrap();

        fs::create_dir_all(root.join("infra/keep/data")).unwrap();
        fs::write(root.join("infra/keep/data/store.db"), "db").unwrap();
        fs::create_dir_all(root.join("infra/keep/node_modules")).unwrap();
        fs::write(root.join("infra/keep/node_modules/nope.txt"), "no").unwrap();

        fs::create_dir_all(root.join("infra/private/data/build")).unwrap();
        fs::write(root.join("infra/private/data/build/base"), "no").unwrap();

        let home = root;
        let mut guard = Guard::default();
        guard.names.push("keep".into());
        guard.skip.push(root.join("infra/private"));
        let items = discover_files(root, home, &guard);
        let paths: Vec<&str> = items.iter().map(|item| item.path.as_str()).collect();

        assert!(
            paths.iter().any(|path| path.ends_with("proj/node_modules")),
            "{paths:?}"
        );
        assert!(
            paths.iter().any(|path| path.ends_with("rust/target")),
            "{paths:?}"
        );
        assert!(
            paths.iter().any(|path| path.ends_with("infra/keep") && {
                items
                    .iter()
                    .any(|item| item.path.ends_with("infra/keep") && item.protected)
            }),
            "{paths:?}"
        );
        assert!(!paths.iter().any(|path| path.contains("keep/node_modules")));
        assert!(!paths.iter().any(|path| path.contains("plain/target")));
        assert!(!paths.iter().any(|path| path.contains("private")));
        assert!(!paths.iter().any(|path| path.ends_with("src/main.js")));

        let modules = items
            .iter()
            .find(|item| item.path.ends_with("proj/node_modules"))
            .unwrap();
        assert!(modules.deletable);
        assert!(modules.caution);
        assert!(!modules.protected);
    }

    #[test]
    fn unreadable_nested_folder_is_reported() {
        let scratch = Scratch(std::env::temp_dir().join(format!(
            "macspacefix-unread-{}-{}",
            std::process::id(),
            now_ms()
        )));
        let blocked = scratch.0.join("proj/closed");
        fs::create_dir_all(&blocked).unwrap();
        let mut perms = fs::metadata(&blocked).unwrap().permissions();
        perms.set_mode(0);
        fs::set_permissions(&blocked, perms.clone()).unwrap();
        if fs::read_dir(&blocked).is_ok() {
            perms.set_mode(0o755);
            let _ = fs::set_permissions(&blocked, perms);
            return;
        }

        let home = &scratch.0;
        let guard = Guard::default();
        let cancel = AtomicBool::new(false);
        let mut items = Vec::new();
        let mut warnings = Vec::new();
        let mut unread = 0u32;
        walk(
            &scratch.0,
            home,
            &guard,
            &cancel,
            &mut items,
            &mut warnings,
            &mut unread,
            &mut |_| {},
        );
        perms.set_mode(0o755);
        let _ = fs::set_permissions(&blocked, perms);
        assert_eq!(unread, 1);
        assert!(
            warnings
                .iter()
                .any(|line| line.contains("Could not read") && line.contains("closed")),
            "{warnings:?}"
        );
    }
}
