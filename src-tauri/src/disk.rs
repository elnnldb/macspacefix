use std::time::Duration;

use serde::Serialize;

/// Startup disk, using the APFS container when the sealed system volume would
/// otherwise hide how full the Mac is.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiskStatus {
    pub name: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub used_bytes: u64,
}

pub fn startup_disk() -> Result<DiskStatus, String> {
    let output = crate::size::timed_output(
        "diskutil",
        &["info", "-plist", "/"],
        Duration::from_secs(8),
        None,
    )
    .map_err(|_| "Could not read the startup disk.".to_string())?;
    if !output.status.success() {
        return Err("Could not read the startup disk.".into());
    }
    parse_diskutil_plist(&String::from_utf8_lossy(&output.stdout))
        .ok_or_else(|| "Could not read the startup disk.".into())
}

/// Keys in the plist are the same in every language. The text form of
/// `diskutil info` is translated.
pub fn parse_diskutil_plist(text: &str) -> Option<DiskStatus> {
    let (total, free) =
        if let Some(total) = plist_integer(text, "APFSContainerSize").filter(|n| *n > 0) {
            (total, plist_integer(text, "APFSContainerFree")?)
        } else {
            let total = plist_integer(text, "TotalSize")
                .filter(|n| *n > 0)
                .or_else(|| plist_integer(text, "Size").filter(|n| *n > 0))?;
            (total, plist_integer(text, "FreeSpace")?)
        };
    let free = free.min(total);
    let name = plist_string(text, "VolumeName").unwrap_or_else(|| "Startup disk".into());
    Some(DiskStatus {
        name,
        total_bytes: total,
        free_bytes: free,
        used_bytes: total - free,
    })
}

fn plist_integer(text: &str, key: &str) -> Option<u64> {
    plist_tagged(text, key, "integer")?.parse().ok()
}

fn plist_string(text: &str, key: &str) -> Option<String> {
    let value = plist_tagged(text, key, "string")?;
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn plist_tagged<'a>(text: &'a str, key: &str, tag: &str) -> Option<&'a str> {
    let marker = format!("<key>{key}</key>");
    let rest = text.split_once(&marker)?.1.trim_start();
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let rest = rest.strip_prefix(&open)?;
    rest.split_once(&close).map(|(value, _)| value.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apfs_container_is_the_startup_disk_not_the_sealed_volume() {
        let text = r#"
<key>APFSContainerFree</key>
<integer>71872237568</integer>
<key>APFSContainerSize</key>
<integer>994610155520</integer>
<key>FreeSpace</key>
<integer>0</integer>
<key>VolumeName</key>
<string>Macintosh HD</string>
"#;
        let disk = parse_diskutil_plist(text).unwrap();
        assert_eq!(disk.name, "Macintosh HD");
        assert_eq!(disk.total_bytes, 994_610_155_520);
        assert_eq!(disk.free_bytes, 71_872_237_568);
        assert_eq!(disk.used_bytes, 994_610_155_520 - 71_872_237_568);
    }

    #[test]
    fn non_apfs_disk_uses_total_size_and_free_space() {
        let text = r#"
<key>FreeSpace</key>
<integer>250000000000</integer>
<key>TotalSize</key>
<integer>1000000000000</integer>
<key>VolumeName</key>
<string>Backup</string>
"#;
        let disk = parse_diskutil_plist(text).unwrap();
        assert_eq!(disk.name, "Backup");
        assert_eq!(disk.used_bytes, 750_000_000_000);
    }

    #[test]
    fn startup_disk_on_this_mac_has_a_name_and_free_space() {
        let disk = startup_disk().unwrap();
        assert!(!disk.name.is_empty());
        assert!(disk.total_bytes > disk.free_bytes);
        assert_eq!(disk.used_bytes, disk.total_bytes - disk.free_bytes);
    }
}
