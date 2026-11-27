use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::model::{safety_label, Category, Item, ItemKind};
use crate::protect::{is_engine_path, is_ignored_mount, same_image, Guard, EXCLUDED};
use crate::size::parse_docker_bytes_loose;

pub struct DockerScan {
    pub items: Vec<Item>,
    pub warnings: Vec<String>,
    pub protected_paths: Vec<PathBuf>,
    pub protected_image_ids: Vec<String>,
    pub protected_volumes: Vec<String>,
}

pub(crate) struct DockerHead {
    pub scan: DockerScan,
    pub fetch_lists: bool,
}

pub(crate) fn prepare_docker(guard: &Guard, cancel: &AtomicBool) -> DockerHead {
    let mut scan = DockerScan {
        items: Vec::new(),
        warnings: Vec::new(),
        protected_paths: guard.extra.clone(),
        protected_image_ids: Vec::new(),
        protected_volumes: Vec::new(),
    };

    let ps = match docker(
        cancel,
        &["ps", "-a", "-s", "--no-trunc", "--format", "{{json .}}"],
    ) {
        Ok(text) => text,
        Err(message) => {
            if message == "Stopped." || message.starts_with("Could not run ") {
                if message != "Stopped." {
                    scan.warnings.push(format!(
                        "Docker is not available, so images and volumes were not checked. {message}"
                    ));
                }
                return DockerHead {
                    scan,
                    fetch_lists: false,
                };
            }
            scan.warnings.push(format!(
                "Containers were not listed. Images, volumes, and build cache are still checked. {message}"
            ));
            String::new()
        }
    };

    let mut containers = Vec::new();
    for value in json_lines(&ps) {
        containers.push(ContainerRow {
            id: field(&value, "ID"),
            names: field(&value, "Names"),
            image: field(&value, "Image"),
            status: field(&value, "Status"),
            size: field(&value, "Size"),
        });
    }

    for container in &containers {
        if !(guard.name_matches(&container.names) || guard.name_matches(&container.image)) {
            continue;
        }
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Ok(inspected) = docker(
            cancel,
            &["inspect", "--format", "{{json .}}", &container.id],
        ) {
            if let Ok(value) = serde_json::from_str::<Value>(inspected.trim()) {
                if let Some(image_id) = value.get("Image").and_then(|item| item.as_str()) {
                    scan.protected_image_ids.push(image_id.to_string());
                }
                if let Some(mounts) = value.get("Mounts").and_then(|item| item.as_array()) {
                    for mount in mounts {
                        let kind = field(mount, "Type");
                        let name = field(mount, "Name");
                        let source = field(mount, "Source");
                        if kind == "volume" && !name.is_empty() {
                            scan.protected_volumes.push(name);
                        }
                        if source.is_empty() {
                            continue;
                        }
                        let source_path = PathBuf::from(&source);
                        if is_ignored_mount(&source_path) {
                            continue;
                        }
                        scan.protected_paths.push(source_path.clone());
                        if !is_engine_path(&source_path) && source_path.exists() {
                            scan.items.push(locked_path_item(&source_path));
                        }
                    }
                }
            }
        }
    }

    for container in containers {
        let protected =
            guard.name_matches(&container.names) || guard.name_matches(&container.image);
        let running = container_in_use(&container.status);
        let deletable = !protected && !running;
        let caution = true;
        let reason = if protected {
            EXCLUDED.to_string()
        } else if running {
            format!(
                "Running ({}). Stop it in Docker before removing it.",
                container.status
            )
        } else {
            format!("Stopped container ({}).", container.status)
        };
        scan.items.push(Item {
            id: format!("docker:container:{}", container.id),
            kind: ItemKind::DockerContainer,
            category: Category::Docker,
            title: container.names.clone(),
            path: format!("{}  ·  {}", container.names, container.image),
            reason,
            detail: container.status,
            external_id: short_id(&container.id),
            bytes: parse_docker_bytes_loose(&container.size),
            modified_ms: None,
            protected,
            deletable,
            caution: caution && deletable,
            safety: safety_label(protected, deletable, caution && deletable),
        });
    }

    if cancel.load(Ordering::Acquire) {
        return DockerHead {
            scan,
            fetch_lists: false,
        };
    }
    DockerHead {
        scan,
        fetch_lists: true,
    }
}

pub(crate) fn load_docker_lists(cancel: &AtomicBool) -> DockerLists {
    fetch_docker_lists(cancel)
}

pub(crate) fn attach_docker_lists(
    scan: &mut DockerScan,
    guard: &Guard,
    cancel: &AtomicBool,
    lists: DockerLists,
) {
    let images = match lists.images {
        Ok(text) => text,
        Err(message) => {
            note(
                scan,
                cancel,
                format!("Images were not listed. {message}"),
            );
            if message == "Stopped." {
                return;
            }
            String::new()
        }
    };
    if cancel.load(Ordering::Acquire) {
        return;
    }
    for value in json_lines(&images) {
        let id = field(&value, "ID");
        let repo = field(&value, "Repository");
        let tag = field(&value, "Tag");
        if id.is_empty() {
            continue;
        }
        let reference = if tag.is_empty() || tag == "<none>" {
            repo.clone()
        } else {
            format!("{repo}:{tag}")
        };
        let name_lock = guard.name_matches(&repo)
            || guard.name_matches(&tag)
            || scan
                .protected_image_ids
                .iter()
                .any(|full| same_image(&id, full));
        let containers_using = field(&value, "Containers").parse::<i64>().unwrap_or(0);
        let dangling = repo == "<none>";
        let in_use = containers_using > 0;
        let protected = name_lock;
        let deletable = !protected && !in_use;
        let caution = !dangling;
        let mut reason = if protected {
            EXCLUDED.to_string()
        } else if in_use {
            "Used by a container. MacSpaceFix does not remove images that are in use.".to_string()
        } else if dangling {
            "Dangling image. Nothing is tagged to it.".to_string()
        } else {
            "Tagged image. Removing it does not delete bind-mounted folders.".to_string()
        };
        if protected {
            reason = EXCLUDED.to_string();
        }
        let bytes = parse_docker_bytes_loose(&field(&value, "Size"));
        scan.items.push(Item {
            id: format!("docker:image:{id}"),
            kind: ItemKind::DockerImage,
            category: Category::Docker,
            title: if dangling {
                "Dangling image".to_string()
            } else {
                reference.clone()
            },
            path: reference,
            reason,
            detail: format!("Image {id}"),
            external_id: id.trim_start_matches("sha256:").to_string(),
            bytes,
            modified_ms: None,
            protected,
            deletable,
            caution: caution && deletable,
            safety: safety_label(protected, deletable, caution && deletable),
        });
    }

    let dangling = match lists.dangling {
        Ok(names) => names,
        Err(message) => {
            note(
                scan,
                cancel,
                format!("Unused volumes could not be separated from named ones. {message}"),
            );
            if message == "Stopped." {
                return;
            }
            Vec::new()
        }
    };
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let sizes = match lists.sizes {
        Ok(sizes) => sizes,
        Err(message) => {
            note(
                scan,
                cancel,
                format!("Volume sizes were not measured. {message}"),
            );
            if message == "Stopped." {
                return;
            }
            HashMap::new()
        }
    };
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let volumes = match lists.volumes {
        Ok(text) => text,
        Err(message) => {
            note(
                scan,
                cancel,
                format!("Volumes were not listed. {message}"),
            );
            if message == "Stopped." {
                return;
            }
            String::new()
        }
    };
    if cancel.load(Ordering::Acquire) {
        return;
    }
    for value in json_lines(&volumes) {
        let name = field(&value, "Name");
        if name.is_empty() {
            continue;
        }
        let protected =
            guard.name_matches(&name) || scan.protected_volumes.iter().any(|item| item == &name);
        let is_dangling = dangling.iter().any(|item| item == &name);
        let deletable = !protected;
        let caution = !is_dangling;
        let reason = if protected {
            EXCLUDED.to_string()
        } else if is_dangling {
            "Dangling volume. No container is using it.".to_string()
        } else {
            "Named volume. Confirm it is not data you still need.".to_string()
        };
        scan.items.push(Item {
            id: format!("docker:volume:{name}"),
            kind: ItemKind::DockerVolume,
            category: Category::Docker,
            title: name.clone(),
            path: format!("docker volume {name}"),
            reason,
            detail: format!("Driver {}", field(&value, "Driver")),
            external_id: name.clone(),
            bytes: sizes.get(&name).copied(),
            modified_ms: None,
            protected,
            deletable,
            caution: caution && deletable,
            safety: safety_label(protected, deletable, caution && deletable),
        });
    }

    if cancel.load(Ordering::Acquire) {
        return;
    }
    match lists.cache {
        Ok(Some(cache)) => scan.items.push(cache),
        Ok(None) => {}
        Err(message) => note(
            scan,
            cancel,
            format!("Build cache was not measured. {message}"),
        ),
    }

    scan.protected_paths.sort();
    scan.protected_paths.dedup();
}

pub(crate) struct DockerLists {
    images: Result<String, String>,
    dangling: Result<Vec<String>, String>,
    sizes: Result<HashMap<String, u64>, String>,
    volumes: Result<String, String>,
    cache: Result<Option<Item>, String>,
}

fn fetch_docker_lists(cancel: &AtomicBool) -> DockerLists {
    thread::scope(|scope| {
        let images = scope.spawn(|| docker(cancel, &["images", "--no-trunc", "--format", "{{json .}}"]));
        let dangling = scope.spawn(|| dangling_volume_names(cancel));
        let sizes = scope.spawn(|| volume_sizes(cancel));
        let volumes = scope.spawn(|| docker(cancel, &["volume", "ls", "--format", "{{json .}}"]));
        let cache = scope.spawn(|| build_cache_item(cancel));
        DockerLists {
            images: images.join().unwrap_or_else(|_| Err("Stopped.".into())),
            dangling: dangling.join().unwrap_or_else(|_| Err("Stopped.".into())),
            sizes: sizes.join().unwrap_or_else(|_| Err("Stopped.".into())),
            volumes: volumes.join().unwrap_or_else(|_| Err("Stopped.".into())),
            cache: cache.join().unwrap_or_else(|_| Err("Stopped.".into())),
        }
    })
}

struct ContainerRow {
    id: String,
    names: String,
    image: String,
    status: String,
    size: String,
}

fn locked_path_item(path: &Path) -> Item {
    let label = EXCLUDED;
    let mut item = crate::protect::locked_dir(
        path,
        crate::protect::LockHit { label },
        crate::size::modified_ms(path),
    );
    if path.is_file() {
        item.kind = ItemKind::File;
    }
    item
}

fn container_in_use(status: &str) -> bool {
    let status = status.to_ascii_lowercase();
    status.starts_with("up ")
        || status.starts_with("up")
        || status.starts_with("restarting")
        || status.starts_with("paused")
}

fn short_id(id: &str) -> String {
    let id = id.trim().trim_start_matches("sha256:");
    id.chars().take(12).collect()
}

fn note(scan: &mut DockerScan, cancel: &AtomicBool, message: String) {
    if cancel.load(Ordering::Relaxed) || message.contains("Stopped.") {
        return;
    }
    scan.warnings.push(message);
}

fn dangling_volume_names(cancel: &AtomicBool) -> Result<Vec<String>, String> {
    let text = docker(
        cancel,
        &[
            "volume",
            "ls",
            "-f",
            "dangling=true",
            "--format",
            "{{.Name}}",
        ],
    )?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

fn volume_sizes(cancel: &AtomicBool) -> Result<HashMap<String, u64>, String> {
    let text = docker(
        cancel,
        &["system", "df", "-v", "--format", "{{json .Volumes}}"],
    )?;
    parse_volume_sizes(&text)
}

fn parse_volume_sizes(text: &str) -> Result<HashMap<String, u64>, String> {
    let values: Vec<Value> = serde_json::from_str(text.trim())
        .map_err(|_| "Docker did not return volume sizes.".to_string())?;
    let mut sizes = HashMap::new();
    for value in values {
        let name = field(&value, "Name");
        if name.is_empty() {
            continue;
        }
        if let Some(bytes) = parse_docker_bytes_loose(&field(&value, "Size")) {
            sizes.insert(name, bytes);
        }
    }
    Ok(sizes)
}

fn build_cache_item(cancel: &AtomicBool) -> Result<Option<Item>, String> {
    let text = docker(
        cancel,
        &[
            "system",
            "df",
            "--format",
            "{{.Type}}\t{{.Size}}\t{{.Reclaimable}}",
        ],
    )?;
    for line in text.lines() {
        let mut parts = line.split('\t');
        let Some(kind) = parts.next() else {
            continue;
        };
        if kind.trim() != "Build Cache" {
            continue;
        }
        let size = parts.next().unwrap_or("").trim();
        let reclaimable = parts.next().unwrap_or(size).trim();
        let bytes =
            parse_docker_bytes_loose(reclaimable).or_else(|| parse_docker_bytes_loose(size));
        if bytes.unwrap_or(0) == 0 {
            return Ok(None);
        }
        return Ok(Some(Item {
            id: "docker:build-cache".to_string(),
            kind: ItemKind::DockerBuildCache,
            category: Category::Docker,
            title: "Docker build cache".to_string(),
            path: "docker builder prune".to_string(),
            reason: "Entire Docker build cache. Images, containers, and volumes stay. This is not included in Select safe to delete.".to_string(),
            detail: format!("Reclaimable {reclaimable}"),
            external_id: String::new(),
            bytes,
            modified_ms: None,
            protected: false,
            deletable: true,
            caution: true,
            safety: safety_label(false, true, true),
        }));
    }
    Ok(None)
}

pub fn docker_output(
    args: &[&str],
    timeout: Duration,
    cancel: Option<&AtomicBool>,
) -> Result<std::process::Output, String> {
    let bin = docker_bin();
    let mut path = String::from("/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin");
    if let Some(dir) = bin.parent() {
        path = format!("{}:{path}", dir.display());
    }
    crate::size::timed_output_with(&bin, args, timeout, cancel, Some(&path))
}

fn docker_bin() -> PathBuf {
    if let Some(found) = command_on_path("docker") {
        return found;
    }
    let mut candidates = vec![
        PathBuf::from("/usr/local/bin/docker"),
        PathBuf::from("/opt/homebrew/bin/docker"),
        PathBuf::from("/Applications/OrbStack.app/Contents/MacOS/xbin/docker"),
        PathBuf::from("/Applications/Docker.app/Contents/Resources/bin/docker"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.insert(0, home.join(".orbstack/bin/docker"));
        candidates.insert(1, home.join(".docker/bin/docker"));
    }
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from("docker"))
}

fn command_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let candidate = dir.join(name);
        candidate.is_file().then_some(candidate)
    })
}

fn docker(cancel: &AtomicBool, args: &[&str]) -> Result<String, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Stopped.".into());
    }
    let output = docker_output(args, Duration::from_secs(45), Some(cancel))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let err = String::from_utf8_lossy(&output.stderr);
        let err = err.trim();
        if err.is_empty() {
            Err("Docker returned an error.".into())
        } else {
            Err(err.chars().take(240).collect())
        }
    }
}

fn json_lines(text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                None
            } else {
                serde_json::from_str(line).ok()
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_size_json_maps_name_to_bytes() {
        let sizes = parse_volume_sizes(
            r#"[{"Name":"data","Size":"1.5GB"},{"Name":"empty","Size":"0B"},{"Name":"","Size":"1B"}]"#,
        )
        .unwrap();
        assert_eq!(sizes.get("data").copied(), Some(1_500_000_000));
        assert_eq!(sizes.get("empty").copied(), Some(0));
        assert!(!sizes.contains_key(""));
    }

    #[test]
    fn volume_size_json_rejects_a_non_array() {
        assert!(parse_volume_sizes("null").is_err());
    }

    #[test]
    fn stopped_docker_scan_returns_without_listing() {
        use std::sync::atomic::AtomicBool;
        let head = prepare_docker(&crate::protect::Guard::default(), &AtomicBool::new(true));
        assert!(!head.fetch_lists);
        assert!(head.scan.items.is_empty());
        assert!(!head
            .scan
            .warnings
            .iter()
            .any(|warning| warning.contains("not available")));
    }

    #[test]
    fn cancelled_list_fetch_is_stopped_for_every_query() {
        use std::sync::atomic::AtomicBool;
        let cancel = AtomicBool::new(true);
        let lists = fetch_docker_lists(&cancel);
        assert_eq!(lists.images.unwrap_err(), "Stopped.");
        assert_eq!(lists.dangling.unwrap_err(), "Stopped.");
        assert_eq!(lists.sizes.unwrap_err(), "Stopped.");
        assert_eq!(lists.volumes.unwrap_err(), "Stopped.");
        assert_eq!(lists.cache.unwrap_err(), "Stopped.");
    }
}

fn field(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}
