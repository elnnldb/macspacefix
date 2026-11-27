mod audit;
mod classify;
mod delete;
mod disk;
mod docker;
mod model;
mod protect;
mod scan;
mod size;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use disk::DiskStatus;
use model::{DeleteOutcome, ScanReport};
use tauri::{AppHandle, Emitter, Manager, State};

const IDLE: u8 = 0;
const SCANNING: u8 = 1;
const DELETING: u8 = 2;

struct ScanStore {
    report: Mutex<Option<ScanReport>>,
    cancel: AtomicBool,
    /// One scan or delete at a time. Reveal stays available.
    activity: AtomicU8,
}

struct ActivityGuard<'a>(&'a AtomicU8);

impl Drop for ActivityGuard<'_> {
    fn drop(&mut self) {
        self.0.store(IDLE, Ordering::Release);
    }
}

fn try_begin(flag: &AtomicU8, next: u8) -> bool {
    flag.compare_exchange(IDLE, next, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

fn lock_report(store: &ScanStore) -> MutexGuard<'_, Option<ScanReport>> {
    store
        .report
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[tauri::command]
async fn scan(app: AppHandle, state: State<'_, Arc<ScanStore>>) -> Result<ScanReport, String> {
    let store = Arc::clone(state.inner());
    if !try_begin(&store.activity, SCANNING) {
        return Err("Wait for the current scan or delete to finish.".into());
    }
    let _activity = ActivityGuard(&store.activity);
    store.cancel.store(false, Ordering::Release);
    *lock_report(&store) = None;
    log::info!("scan started");
    let cancel_store = Arc::clone(&store);
    let report = tauri::async_runtime::spawn_blocking(move || {
        scan::run(&cancel_store.cancel, |progress| {
            let _ = app.emit("scan-progress", progress);
        })
    })
    .await
    .map_err(|error| {
        log::error!("scan task failed: {error}");
        error.to_string()
    })?;
    *lock_report(&store) = Some(report.clone());
    Ok(report)
}

#[tauri::command]
fn cancel_scan(state: State<'_, Arc<ScanStore>>) {
    state.cancel.store(true, Ordering::Release);
    log::info!("stop requested");
}

#[tauri::command]
async fn delete_selected(
    app: AppHandle,
    state: State<'_, Arc<ScanStore>>,
    scan_id: String,
    ids: Vec<String>,
) -> Result<DeleteOutcome, String> {
    let store = Arc::clone(state.inner());
    if !try_begin(&store.activity, DELETING) {
        return Err("Wait for the current scan or delete to finish.".into());
    }
    let _activity = ActivityGuard(&store.activity);
    store.cancel.store(false, Ordering::Release);
    let report = lock_report(&store)
        .clone()
        .ok_or_else(|| "Scan first. Nothing is deleted before a review.".to_string())?;
    let scan_key = scan_id.clone();
    let cancel_store = Arc::clone(&store);
    let apply_store = Arc::clone(&store);
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let listed_scan = scan_id.clone();
        delete::remove(&report, &scan_id, &ids, &cancel_store.cancel, |progress| {
            // One thread applies finished ids. Workers only report results.
            if !progress.ids.is_empty() {
                let mut slot = lock_report(&apply_store);
                if let Some(current) = slot.as_mut() {
                    if current.scan_id == listed_scan {
                        let removed: HashSet<&str> =
                            progress.ids.iter().map(String::as_str).collect();
                        current
                            .items
                            .retain(|item| !removed.contains(item.id.as_str()));
                    }
                }
            }
            let _ = app.emit("delete-progress", &progress);
        })
    })
            .await
            .map_err(|error| {
                log::error!("delete task failed: {error}");
                error.to_string()
            })??;
    {
        let mut slot = lock_report(&store);
        if let Some(current) = slot.as_mut() {
            if current.scan_id == scan_key {
                let removed: HashSet<&str> =
                    outcome.removed_ids.iter().map(String::as_str).collect();
                current
                    .items
                    .retain(|item| !removed.contains(item.id.as_str()));
                current.items.shrink_to_fit();
            }
        }
    }
    Ok(outcome)
}

#[tauri::command]
async fn disk_status() -> Result<DiskStatus, String> {
    tauri::async_runtime::spawn_blocking(disk::startup_disk)
        .await
        .map_err(|error| {
            log::error!("disk status task failed: {error}");
            error.to_string()
        })?
}

#[tauri::command]
fn reveal(state: State<'_, Arc<ScanStore>>, id: String) -> Result<(), String> {
    let store = Arc::clone(state.inner());
    let slot = lock_report(&store);
    let Some(report) = slot.as_ref() else {
        return Err("Scan first.".into());
    };
    let Some(item) = report.items.iter().find(|item| item.id == id) else {
        return Err("That row is not in the latest scan.".into());
    };
    if !matches!(
        item.kind,
        model::ItemKind::Directory | model::ItemKind::File
    ) {
        return Err("This row is not a file in Finder.".into());
    }
    let path = item.path.clone();
    drop(slot);
    let status = std::process::Command::new("open")
        .arg("-R")
        .arg(&path)
        .status()
        .map_err(|error| {
            log::warn!("reveal failed: {error}");
            error.to_string()
        })?;
    if status.success() {
        Ok(())
    } else {
        log::warn!("reveal failed");
        Err("Finder could not show that path.".into())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_secs()
        .try_init();
    tauri::Builder::default()
        .manage(Arc::new(ScanStore {
            report: Mutex::new(None),
            cancel: AtomicBool::new(false),
            activity: AtomicU8::new(IDLE),
        }))
        .invoke_handler(tauri::generate_handler![
            scan,
            cancel_scan,
            delete_selected,
            disk_status,
            reveal
        ])
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.set_title("MacSpaceFix");
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("MacSpaceFix failed to start");
}
