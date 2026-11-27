use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Build,
    Dependencies,
    Cache,
    Docker,
    Temporary,
    Trash,
    Disk,
    Logs,
    Simulator,
    Protected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Directory,
    File,
    DockerImage,
    DockerContainer,
    DockerVolume,
    DockerBuildCache,
    DiskSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub kind: ItemKind,
    pub category: Category,
    pub title: String,
    pub path: String,
    pub reason: String,
    pub detail: String,
    pub external_id: String,
    pub bytes: Option<u64>,
    pub modified_ms: Option<i64>,
    pub protected: bool,
    pub deletable: bool,
    pub caution: bool,
    pub safety: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub scan_id: String,
    pub home: String,
    pub scanned_at_ms: i64,
    pub duration_ms: u64,
    pub cancelled: bool,
    pub warnings: Vec<String>,
    /// Kept for delete checks. Not sent to the window, so the web view does not hold these paths twice.
    #[serde(skip_serializing)]
    pub protected_prefixes: Vec<String>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: String,
    pub path: String,
    pub found: u32,
    pub sized: u32,
    pub size_total: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProgress {
    pub removed: u32,
    pub failed: u32,
    pub total: u32,
    pub files: u64,
    pub percent: u8,
    pub title: String,
    /// Ids removed by this update. Empty for a start or failure tick.
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteFailure {
    pub id: String,
    pub title: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteOutcome {
    pub removed_ids: Vec<String>,
    pub failed: Vec<DeleteFailure>,
    pub cancelled: bool,
}

pub fn safety_label(protected: bool, deletable: bool, caution: bool) -> String {
    if protected {
        "Locked".to_string()
    } else if !deletable {
        "Cannot remove".to_string()
    } else if caution {
        "Check first".to_string()
    } else {
        "Safe to delete".to_string()
    }
}

pub fn file_id(path: &str) -> String {
    format!("file:{path}")
}

impl Item {
    pub fn disk(
        path: String,
        title: String,
        category: Category,
        reason: String,
        kind: ItemKind,
        protected: bool,
        caution: bool,
        modified_ms: Option<i64>,
    ) -> Self {
        let deletable = !protected;
        let safety = safety_label(protected, deletable, caution);
        let category = if protected {
            Category::Protected
        } else {
            category
        };
        Self {
            id: file_id(&path),
            kind,
            category,
            title,
            path,
            reason,
            detail: String::new(),
            external_id: String::new(),
            bytes: None,
            modified_ms,
            protected,
            deletable,
            caution: caution && !protected,
            safety,
        }
    }

    pub fn snapshot(date: &str, name: &str) -> Self {
        Self {
            id: format!("snapshot:{date}"),
            kind: ItemKind::DiskSnapshot,
            category: Category::Disk,
            title: format!("Snapshot {date}"),
            path: name.to_string(),
            reason: "Local Time Machine snapshot. Removing it frees disk space and does not delete your files.".into(),
            detail: String::new(),
            external_id: date.to_string(),
            bytes: None,
            modified_ms: None,
            protected: false,
            deletable: true,
            caution: true,
            safety: safety_label(false, true, true),
        }
    }
}
