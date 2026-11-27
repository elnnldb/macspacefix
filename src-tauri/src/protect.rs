use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use crate::classify::classify_dir;
use crate::model::{Category, Item, ItemKind};

pub const EXCLUDED: &str = "On your exclusion list";

/// Paths and names the person using the app chose to keep.
#[derive(Debug, Clone, Default)]
pub struct Guard {
    pub extra: Vec<PathBuf>,
    pub names: Vec<String>,
    pub skip: Vec<PathBuf>,
    pub offer: Vec<PathBuf>,
    /// Extra project trees to search. The tree itself is not a delete target.
    pub roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockHit {
    pub label: &'static str,
}

#[derive(Debug, Deserialize, Default)]
struct ExclusionFile {
    #[serde(default)]
    lock: Vec<String>,
    #[serde(default)]
    names: Vec<String>,
    #[serde(default)]
    skip: Vec<String>,
    #[serde(default)]
    offer: Vec<String>,
    #[serde(default)]
    roots: Vec<String>,
}

impl Guard {
    /// Reads `~/Library/Application Support/MacSpaceFix/exclusions.json`.
    /// A missing file means nothing extra is locked.
    pub fn load(home: &Path) -> Self {
        let path = home.join("Library/Application Support/MacSpaceFix/exclusions.json");
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        let parsed: ExclusionFile = match serde_json::from_str(&text) {
            Ok(parsed) => parsed,
            Err(error) => {
                log::warn!("exclusions file was not read: {error}");
                return Self::default();
            }
        };
        let mut guard = Self {
            extra: parsed
                .lock
                .iter()
                .filter_map(|raw| expand_path(home, raw))
                .collect(),
            names: parsed
                .names
                .iter()
                .map(|name| name.trim().to_ascii_lowercase())
                .filter(|name| !name.is_empty())
                .collect(),
            skip: parsed
                .skip
                .iter()
                .filter_map(|raw| expand_path(home, raw))
                .collect(),
            offer: parsed
                .offer
                .iter()
                .filter_map(|raw| expand_path(home, raw))
                .collect(),
            roots: parsed
                .roots
                .iter()
                .filter_map(|raw| expand_path(home, raw))
                .filter(|path| usable_project_root(home, path))
                .collect(),
        };
        guard.names.sort();
        guard.names.dedup();
        guard.roots.sort();
        guard.roots.dedup();
        log::info!(
            "exclusions loaded lock={} names={} skip={} offer={} roots={}",
            guard.extra.len(),
            guard.names.len(),
            guard.skip.len(),
            guard.offer.len(),
            guard.roots.len()
        );
        guard
    }

    pub fn covers(&self, path: &Path) -> Option<LockHit> {
        if self.matches_name(path) || self.extra.iter().any(|root| path.starts_with(root)) {
            return Some(LockHit { label: EXCLUDED });
        }
        None
    }

    pub fn name_matches(&self, value: &str) -> bool {
        let value = value.to_ascii_lowercase();
        self.names.iter().any(|token| token_equals(&value, token))
    }

    pub fn skipped(&self, path: &Path) -> bool {
        self.skip
            .iter()
            .any(|root| path == root || path.starts_with(root))
    }

    /// True when `path` is a parent of a locked root.
    pub fn seals_descendant(&self, path: &Path) -> bool {
        self.extra
            .iter()
            .any(|root| root.starts_with(path) && root.as_path() != path)
    }

    fn matches_name(&self, path: &Path) -> bool {
        path.components().any(|component| match component {
            Component::Normal(name) => name.to_str().is_some_and(|value| {
                let value = value.to_ascii_lowercase();
                self.names.iter().any(|token| value == token.as_str())
            }),
            _ => false,
        })
    }
}

/// `keep` matches `keep` and `registry.example/keep:1`. It does not match `keep-data`.
fn token_equals(value: &str, token: &str) -> bool {
    value == token
        || value
            .split(|ch| ch == '/' || ch == ':' || ch == '@')
            .any(|part| part == token)
}

fn expand_path(home: &Path, raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() || raw.contains('\0') {
        return None;
    }
    let path = if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    };
    if !path.is_absolute()
        || path
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return None;
    }
    Some(path)
}

pub fn is_ignored_mount(path: &Path) -> bool {
    let text = path.to_string_lossy();
    text == "/etc/localtime"
        || text.starts_with("/etc/")
        || text.starts_with("/usr/")
        || text.starts_with("/System/")
        || text.starts_with("/bin/")
        || text.starts_with("/sbin/")
        || text == "/bin"
        || text == "/usr"
}

pub fn is_engine_path(path: &Path) -> bool {
    let text = path.to_string_lossy().to_ascii_lowercase();
    text.contains("/var/lib/docker")
        || text.contains("/docker/volumes")
        || text.contains(".orbstack")
        || text.contains("/orbstack/")
        || text.ends_with("/.docker")
        || text.contains("/.docker/")
}

pub fn approve_location(path: &Path, home: &Path, guard: &Guard) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("Path must be absolute.".into());
    }
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        return Err("Path is not allowed.".into());
    }
    if guard.covers(path).is_some() {
        return Err("This path is on your exclusion list.".into());
    }
    if guard.seals_descendant(path) {
        return Err("This folder contains an excluded path.".into());
    }
    if guard
        .offer
        .iter()
        .any(|root| path == root || path.starts_with(root))
    {
        return Ok(());
    }
    if is_engine_path(path) || is_ignored_mount(path) {
        return Err("System and Docker engine files are not cleaned as files.".into());
    }
    if is_tmp_child(path) || is_trash_child(path, home) || is_volume_temp_child(path) {
        return Ok(());
    }
    if path == home {
        return Err("Your home folder is not a cleanup target.".into());
    }
    let Ok(rel) = path.strip_prefix(home) else {
        return Err("Only home and temp folders can be cleaned.".into());
    };
    if guard.roots.iter().any(|root| path.starts_with(root)) {
        if guard.roots.iter().any(|root| path == root) {
            return Err("An extra project folder itself is not a cleanup target.".into());
        }
        return if classify_dir(path).is_some() {
            Ok(())
        } else {
            Err(
                "Only build output and dependency folders inside an extra project folder are offered."
                    .into(),
            )
        };
    }
    if rel.as_os_str().is_empty() {
        return Err("Your home folder is not a cleanup target.".into());
    }
    home_rel_ok(path, rel)
}

fn is_tmp_child(path: &Path) -> bool {
    const ROOTS: &[&str] = &["/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp"];
    if ROOTS.iter().any(|root| {
        let root = Path::new(root);
        path.starts_with(root) && path != root
    }) {
        return true;
    }
    let temp = std::env::temp_dir();
    if path.starts_with(&temp) && path != temp {
        return true;
    }
    temp.canonicalize().is_ok_and(|canonical| {
        canonical != temp && path.starts_with(&canonical) && path != canonical
    })
}

pub fn is_trash_child(path: &Path, home: &Path) -> bool {
    trash_container(path, home).is_some()
}

/// The Trash directory that contains `path`, when `path` is one of its entries.
pub fn trash_container(path: &Path, home: &Path) -> Option<PathBuf> {
    let home_trash = home.join(".Trash");
    if path.starts_with(&home_trash) && path != home_trash {
        return Some(home_trash);
    }
    let mut comps = path.components();
    if comps.next() != Some(Component::RootDir) {
        return None;
    }
    if comps.next()?.as_os_str() != "Volumes" {
        return None;
    }
    let Component::Normal(volume) = comps.next()? else {
        return None;
    };
    if volume.is_empty() || volume == "." || volume == ".." {
        return None;
    }
    if comps.next()?.as_os_str() != ".Trashes" {
        return None;
    }
    let uid = comps.next()?.as_os_str().to_str()?;
    if uid.parse::<u32>().ok()? != crate::size::euid() {
        return None;
    }
    if !matches!(comps.next()?, Component::Normal(_)) {
        return None;
    }
    Some(
        PathBuf::from("/Volumes")
            .join(volume)
            .join(".Trashes")
            .join(uid),
    )
}

pub fn is_volume_temp_child(path: &Path) -> bool {
    let mut comps = path.components();
    if comps.next() != Some(Component::RootDir) {
        return false;
    }
    if comps.next().and_then(|part| part.as_os_str().to_str()) != Some("Volumes") {
        return false;
    }
    let Some(Component::Normal(volume)) = comps.next() else {
        return false;
    };
    if volume.is_empty() || volume == "." || volume == ".." {
        return false;
    }
    if comps.next().and_then(|part| part.as_os_str().to_str()) != Some(".TemporaryItems") {
        return false;
    }
    matches!(comps.next(), Some(Component::Normal(_)))
}

pub fn snapshot_date(name: &str) -> Option<&str> {
    let rest = name.trim().strip_prefix("com.apple.TimeMachine.")?;
    let date = rest.strip_suffix(".local").unwrap_or(rest);
    if valid_snapshot_date(date) {
        Some(date)
    } else {
        None
    }
}

pub fn valid_snapshot_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 17
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7 | 10) || byte.is_ascii_digit())
}

fn home_rel_ok(path: &Path, rel: &Path) -> Result<(), String> {
    let first = rel
        .components()
        .next()
        .and_then(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .ok_or_else(|| "Path is not allowed.".to_string())?;

    if matches!(
        first,
        "Desktop" | "Documents" | "Downloads" | "Pictures" | "Music"
    ) {
        if loose_personal_file(path, rel) {
            return Ok(());
        }
        return personal_ok(path, rel);
    }
    if matches!(
        first,
        "Movies"
            | "Public"
            | "Applications"
            | "OrbStack"
            | ".ssh"
            | ".docker"
            | ".orbstack"
            | ".Trash"
    ) {
        return Err("That personal or runtime folder is not scanned for deletion.".into());
    }

    if first == "Library" {
        return library_ok(rel);
    }
    if first == ".cargo" {
        return cargo_ok(rel);
    }
    if first == ".gradle" {
        return gradle_ok(rel);
    }
    if first == ".m2" {
        return if rel.starts_with(".m2/repository") && rel != Path::new(".m2") {
            Ok(())
        } else {
            Err("Only the Maven repository is offered, not Maven settings.".into())
        };
    }
    if first == "go" {
        return go_ok(rel);
    }
    if matches!(first, "code" | "projects" | "src" | "dev" | "Developer") {
        return if rel.components().count() == 1 {
            Err("The projects folder itself is not a cleanup target.".into())
        } else {
            Ok(())
        };
    }
    if first == "tmp" {
        return if rel == Path::new("tmp") {
            Err("The temp folder itself is not a cleanup target.".into())
        } else {
            Ok(())
        };
    }
    if first == ".android" {
        return android_ok(rel);
    }
    if matches!(
        first,
        ".npm" | ".pub-cache" | ".cocoapods" | ".cache" | ".bundle" | ".yarn" | ".pnpm-store"
    ) {
        return Ok(());
    }
    if rel.starts_with(".local/share/pnpm") {
        return Ok(());
    }
    Err("This location is outside the cleanup list.".into())
}

fn library_ok(rel: &Path) -> Result<(), String> {
    let text = rel.to_string_lossy();
    let child = |prefix: &str| -> bool {
        text.strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty())
    };
    if child("Library/Caches/") {
        return Ok(());
    }
    if child("Library/Logs/") {
        return Ok(());
    }
    if child("Library/Developer/Xcode/DerivedData/") {
        return Ok(());
    }
    if child("Library/Developer/Xcode/Archives/") {
        return Ok(());
    }
    if text == "Library/Developer/CoreSimulator/Caches"
        || child("Library/Developer/CoreSimulator/Caches/")
    {
        return Ok(());
    }
    if child("Library/Developer/CoreSimulator/Devices/") {
        return Ok(());
    }
    if child("Library/Developer/Xcode/iOS DeviceSupport/")
        || child("Library/Developer/Xcode/watchOS DeviceSupport/")
        || child("Library/Developer/Xcode/tvOS DeviceSupport/")
    {
        return Ok(());
    }
    if cursor_target(rel) {
        return Ok(());
    }
    if rel == Path::new("Library/Mail") || rel == Path::new("Library/Messages") {
        return Ok(());
    }
    Err(
        "Only selected Library caches, logs, Xcode output, and Mail or Messages are offered."
            .into(),
    )
}

fn cursor_target(rel: &Path) -> bool {
    const DIRS: &[&str] = &[
        "Library/Application Support/Cursor/Cache",
        "Library/Application Support/Cursor/CachedData",
        "Library/Application Support/Cursor/CachedProfilesData",
        "Library/Application Support/Cursor/Code Cache",
        "Library/Application Support/Cursor/GPUCache",
        "Library/Application Support/Cursor/DawnGraphiteCache",
        "Library/Application Support/Cursor/DawnWebGPUCache",
        "Library/Application Support/Cursor/logs",
        "Library/Application Support/Cursor/AgentStores",
        "Library/Application Support/Cursor/User/globalStorage",
        "Library/Application Support/Cursor/User/workspaceStorage",
        "Library/Application Support/Cursor/User/History",
    ];
    DIRS.iter().any(|prefix| {
        let prefix = Path::new(prefix);
        rel == prefix || rel.starts_with(prefix)
    })
}

/// A path for the window. Home is written as `~` so the account name stays off the screen.
pub fn window_path(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// A project tree from `roots`. Personal libraries and `~/Library` are never one.
pub fn usable_project_root(home: &Path, path: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(home) else {
        return false;
    };
    if rel.as_os_str().is_empty() || path == home {
        return false;
    }
    let Some(first) = rel
        .components()
        .next()
        .and_then(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
    else {
        return false;
    };
    !matches!(
        first,
        "Desktop"
            | "Documents"
            | "Downloads"
            | "Movies"
            | "Music"
            | "Pictures"
            | "Public"
            | "Applications"
            | "Library"
            | "OrbStack"
            | ".ssh"
            | ".docker"
            | ".orbstack"
            | ".Trash"
            | ".android"
    )
}

fn cargo_ok(rel: &Path) -> Result<(), String> {
    if rel.starts_with(".cargo/registry") || rel.starts_with(".cargo/git") {
        Ok(())
    } else {
        Err(
            "Cargo binaries and config stay. Only the registry and git checkouts are offered."
                .into(),
        )
    }
}

fn gradle_ok(rel: &Path) -> Result<(), String> {
    if rel.starts_with(".gradle/caches")
        || rel.starts_with(".gradle/daemon")
        || rel.starts_with(".gradle/wrapper")
    {
        Ok(())
    } else {
        Err("Only Gradle caches, daemon logs, and wrapper downloads are offered.".into())
    }
}

fn personal_ok(path: &Path, rel: &Path) -> Result<(), String> {
    if rel.components().count() == 1 {
        return Err("That personal folder itself is not a cleanup target.".into());
    }
    if classify_dir(path).is_some() || personal_library_rel(rel) {
        return Ok(());
    }
    Err(
        "Only build output, dependency folders, and photo or music libraries in that folder are offered."
            .into(),
    )
}

fn loose_personal_file(path: &Path, rel: &Path) -> bool {
    let Some(first) = first_name(rel) else {
        return false;
    };
    if !matches!(
        first,
        "Desktop" | "Documents" | "Downloads" | "Pictures" | "Music"
    ) {
        return false;
    }
    if rel.components().count() != 2 {
        return false;
    }
    path.symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_file())
}

pub fn is_personal_library(path: &Path, home: &Path) -> bool {
    path.strip_prefix(home).is_ok_and(personal_library_rel)
}

fn personal_library_rel(rel: &Path) -> bool {
    if rel == Path::new("Library/Mail") || rel == Path::new("Library/Messages") {
        return true;
    }
    let Some(name) = rel.file_name().and_then(|value| value.to_str()) else {
        return false;
    };
    let Some(first) = first_name(rel) else {
        return false;
    };
    matches!(
        first,
        "Desktop" | "Documents" | "Downloads" | "Pictures" | "Music"
    ) && (name.ends_with(".photoslibrary") || name.ends_with(".musiclibrary"))
}

fn first_name(rel: &Path) -> Option<&str> {
    rel.components()
        .next()
        .and_then(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
}

fn android_ok(rel: &Path) -> Result<(), String> {
    if rel == Path::new(".android/cache") || rel.starts_with(".android/cache/") {
        return Ok(());
    }
    if rel.starts_with(".android/avd/") && rel.components().count() >= 3 {
        return Ok(());
    }
    Err("Only Android emulator images and the Android cache are offered. Keys stay.".into())
}

fn go_ok(rel: &Path) -> Result<(), String> {
    if rel.starts_with("go/pkg/mod") || rel.starts_with("go/pkg/sumdb") {
        return Ok(());
    }
    if rel.starts_with("go/src") && rel != Path::new("go/src") {
        return Ok(());
    }
    Err("Go binaries stay. Module cache and source checkouts are the cleanup targets.".into())
}

pub fn locked_dir(path: &Path, hit: LockHit, modified_ms: Option<i64>) -> Item {
    let title = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("folder")
        .to_string();
    Item::disk(
        path.display().to_string(),
        title,
        Category::Protected,
        hit.label.to_string(),
        ItemKind::Directory,
        true,
        false,
        modified_ms,
    )
}

pub fn collapse_nested_locks(items: &mut Vec<Item>) {
    let parents: Vec<PathBuf> = items
        .iter()
        .filter(|item| item.protected && matches!(item.kind, ItemKind::Directory | ItemKind::File))
        .map(|item| PathBuf::from(&item.path))
        .collect();
    items.retain(|item| {
        if !item.protected || !matches!(item.kind, ItemKind::Directory | ItemKind::File) {
            return true;
        }
        let path = Path::new(&item.path);
        !parents
            .iter()
            .any(|parent| parent != path && path.starts_with(parent))
    });
    let mut seen = std::collections::HashSet::new();
    items.retain(|item| seen.insert(item.id.clone()));
}

pub fn same_image(short_or_full: &str, other: &str) -> bool {
    let left = short_or_full.trim().trim_start_matches("sha256:");
    let right = other.trim().trim_start_matches("sha256:");
    !left.is_empty() && !right.is_empty() && (left.starts_with(right) || right.starts_with(left))
}

pub fn valid_docker_id(id: &str) -> bool {
    let hex = id.trim().trim_start_matches("sha256:");
    !hex.is_empty() && hex.len() <= 64 && hex.chars().all(|ch| ch.is_ascii_hexdigit())
}

pub fn valid_volume_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphanumeric()
        && name.len() <= 128
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/Users/me")
    }

    #[test]
    fn window_path_hides_the_account_name() {
        let home = home();
        assert_eq!(window_path(&home, &home), "~");
        assert_eq!(
            window_path(&home, &home.join("projects/app")),
            "~/projects/app"
        );
        assert_eq!(window_path(&home, Path::new("/tmp/other")), "/tmp/other");
    }

    #[test]
    fn exclusion_file_loads_tilde_paths_and_ignores_bad_entries() {
        let home = std::env::temp_dir().join(format!(
            "macspacefix-exclusions-{}-{}",
            std::process::id(),
            crate::size::now_ms()
        ));
        let dir = home.join("Library/Application Support/MacSpaceFix");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("exclusions.json"),
            r#"{
              "lock": ["~/servers/git", "../escape", "relative"],
              "names": [" Keep ", ""],
              "skip": ["~/data/private"],
              "offer": ["~/caches/build"],
              "roots": ["~/trees", "~/Pictures", "/etc"]
            }"#,
        )
        .unwrap();

        let guard = Guard::load(&home);
        assert_eq!(guard.extra, vec![home.join("servers/git")]);
        assert_eq!(guard.names, vec!["keep".to_string()]);
        assert_eq!(guard.skip, vec![home.join("data/private")]);
        assert_eq!(guard.offer, vec![home.join("caches/build")]);
        assert_eq!(guard.roots, vec![home.join("trees")]);
        assert!(guard.covers(&home.join("servers/git/data")).is_some());
        assert!(guard.skipped(&home.join("data/private/db")));
        assert!(approve_location(&home.join("caches/build"), &home, &guard).is_ok());

        std::fs::write(dir.join("exclusions.json"), "{").unwrap();
        let broken = Guard::load(&home);
        assert!(broken.extra.is_empty());
        assert!(broken.names.is_empty());

        std::fs::remove_dir_all(&home).unwrap();
        let missing = Guard::load(&home);
        assert!(missing.extra.is_empty());
    }

    #[test]
    fn name_exclusion_locks_a_matching_folder() {
        let mut guard = Guard::default();
        guard.names.push("keep".into());
        assert!(guard
            .covers(Path::new("/Users/me/servers/keep/data"))
            .is_some());
        assert!(guard.covers(Path::new("/Users/me/projects/app")).is_none());
        assert!(guard
            .covers(Path::new("/Users/me/projects/keep-data"))
            .is_none());
        assert!(guard
            .covers(Path::new("/Users/me/servers/Keep/data"))
            .is_some());
    }

    #[test]
    fn listed_path_locks_children_and_its_parent() {
        let mut guard = Guard::default();
        guard
            .extra
            .push(PathBuf::from("/Users/me/servers/git/data"));
        assert!(guard
            .covers(Path::new("/Users/me/servers/git/data/db"))
            .is_some());
        assert!(guard.seals_descendant(Path::new("/Users/me/servers/git")));
        assert!(approve_location(Path::new("/Users/me/servers/git"), &home(), &guard).is_err());
    }

    #[test]
    fn parent_of_mount_cannot_be_deleted() {
        let mut guard = Guard::default();
        guard
            .extra
            .push(PathBuf::from("/Users/me/proj/infra/keep/data"));
        assert!(guard.seals_descendant(Path::new("/Users/me/proj/infra")));
        assert!(approve_location(Path::new("/Users/me/proj/infra"), &home(), &guard).is_err());
    }

    #[test]
    fn extra_project_root_offers_build_output_only() {
        let mut guard = Guard::default();
        guard.roots.push(PathBuf::from("/Users/me/trees"));
        assert!(approve_location(
            Path::new("/Users/me/trees/app/node_modules"),
            &home(),
            &guard
        )
        .is_ok());
        assert!(approve_location(Path::new("/Users/me/trees/app/src"), &home(), &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/trees"), &home(), &guard).is_err());
        assert!(!usable_project_root(
            &home(),
            Path::new("/Users/me/Pictures")
        ));
        assert!(!usable_project_root(
            &home(),
            Path::new("/Users/me/Library")
        ));
    }

    #[test]
    fn node_modules_in_a_normal_project_is_allowed() {
        let guard = Guard::default();
        let path = Path::new("/Users/me/code/app/node_modules");
        assert!(guard.covers(path).is_none());
        assert!(approve_location(path, &home(), &guard).is_ok());
    }

    #[test]
    fn node_modules_inside_an_excluded_name_is_refused() {
        let mut guard = Guard::default();
        guard.names.push("keep".into());
        let path = Path::new("/Users/me/code/apps/infra/keep/node_modules");
        assert!(approve_location(path, &home(), &guard).is_err());
    }

    #[test]
    fn cargo_bin_ssh_and_home_are_refused() {
        let guard = Guard::default();
        let home = home();
        assert!(approve_location(&home, &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/.cargo/bin"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/.cargo/registry"), &home, &guard).is_ok());
        assert!(approve_location(Path::new("/Users/me/.ssh/id_ed25519"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/Desktop"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/Desktop/notes.txt"), &home, &guard).is_err());
        assert!(approve_location(
            Path::new("/Users/me/Desktop/app/node_modules"),
            &home,
            &guard
        )
        .is_ok());
        assert!(approve_location(
            Path::new("/Users/me/Pictures/Photos Library.photoslibrary"),
            &home,
            &guard
        )
        .is_ok());
        assert!(approve_location(Path::new("/Users/me/Library/Mail"), &home, &guard).is_ok());
        assert!(approve_location(Path::new("/Users/me/Library/Messages"), &home, &guard).is_ok());
        assert!(approve_location(Path::new("/Users/me/Movies/clip.mov"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/etc/localtime"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/Library/Caches"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/Library/Caches/pip"), &home, &guard).is_ok());
        assert!(approve_location(
            Path::new("/Users/me/Library/Application Support/Cursor/User/globalStorage"),
            &home,
            &guard
        )
        .is_ok());
        assert!(approve_location(
            Path::new("/Users/me/Library/Application Support/Cursor/User"),
            &home,
            &guard
        )
        .is_err());
        assert!(
            approve_location(Path::new("/Users/me/.android/avd/pixel.avd"), &home, &guard).is_ok()
        );
        assert!(approve_location(Path::new("/Users/me/.android"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/.android/adbkey"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/code"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/tmp"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/tmp/old-build"), &home, &guard).is_ok());
        assert!(approve_location(Path::new("/private/var/tmp"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/private/var/tmp/old-build"), &home, &guard).is_ok());
        assert!(approve_location(Path::new("/Users/me/.Trash"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Users/me/.Trash/old-build"), &home, &guard).is_ok());
        assert!(approve_location(Path::new("/Users/me/.Trash/notes"), &home, &guard).is_ok());
        let uid = crate::size::euid();
        let volume_trash = format!("/Volumes/Extra/.Trashes/{uid}/cache");
        assert!(approve_location(Path::new(&volume_trash), &home, &guard).is_ok());
        assert!(approve_location(Path::new("/Volumes/Extra"), &home, &guard).is_err());
        assert!(approve_location(Path::new("/Volumes/Extra/.Trashes"), &home, &guard).is_err());
        assert!(
            approve_location(Path::new("/Volumes/Extra/Users/me/docs"), &home, &guard).is_err()
        );
        assert!(approve_location(
            Path::new("/Volumes/Extra/.TemporaryItems/copy"),
            &home,
            &guard
        )
        .is_ok());
        assert!(
            approve_location(Path::new("/Volumes/Extra/.TemporaryItems"), &home, &guard).is_err()
        );
    }

    #[test]
    fn snapshot_dates_are_strict() {
        assert_eq!(
            snapshot_date("com.apple.TimeMachine.2026-10-24-125501.local"),
            Some("2026-10-24-125501")
        );
        assert!(snapshot_date("com.apple.TimeMachine.today.local").is_none());
        assert!(!valid_snapshot_date("2026-10-24-125501;reboot"));
    }

    #[test]
    fn localtime_mount_is_ignored_and_engine_paths_match() {
        assert!(is_ignored_mount(Path::new("/etc/localtime")));
        assert!(is_engine_path(Path::new(
            "/var/lib/docker/volumes/app_data/_data"
        )));
        assert!(!is_ignored_mount(Path::new("/Users/me/code/apps/data")));
    }

    #[test]
    fn image_ids_and_volume_names() {
        assert!(same_image(
            "d20286ca2b2e",
            "sha256:d20286ca2b2e170fdf628e7231b8a31a3220ade39ff462b55041d43d1fc757dd"
        ));
        assert!(valid_docker_id("d20286ca2b2e"));
        assert!(!valid_docker_id("app-server"));
        assert!(valid_volume_name("app_data"));
        assert!(!valid_volume_name("../var"));
        let mut guard = Guard::default();
        guard.names.push("keep".into());
        assert!(guard.name_matches("registry.example/keep:1"));
        assert!(guard.name_matches("keep"));
        assert!(!guard.name_matches("library:17"));
        assert!(!guard.name_matches("keep-data"));
        assert!(!guard.name_matches("my-keep"));
    }

    #[test]
    fn nested_lock_rows_collapse_to_the_parent() {
        let mut items = vec![
            locked_dir(
                Path::new("/Users/me/infra/keep"),
                LockHit { label: EXCLUDED },
                None,
            ),
            locked_dir(
                Path::new("/Users/me/infra/keep/data"),
                LockHit { label: EXCLUDED },
                None,
            ),
        ];
        collapse_nested_locks(&mut items);
        assert_eq!(items.len(), 1);
        assert!(items[0].path.ends_with("infra/keep"));
    }
}
