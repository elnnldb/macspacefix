# MacSpaceFix plan

MacSpaceFix is a macOS storage utility. It analyzes files on this Mac, shows cleanup candidates, and deletes only what you confirm. It does not remove personal files or essential system data on its own.

Nothing is removed during a scan. Trash is used for files. Docker objects are removed only when their row is selected, and never with a bulk prune.

## Exclusions

Nothing is locked by name until you say so. The file is `~/Library/Application Support/MacSpaceFix/exclusions.json`. It is not part of the app. A missing file means the scan has no extra locks.

```json
{
  "lock": ["~/path/you/keep"],
  "names": ["server"],
  "skip": ["~/data/you/do/not/want/listed"],
  "offer": ["~/cache/you/may/remove"]
}
```

- `lock` keeps that folder and everything inside it, even when Docker is stopped. A parent of a locked path cannot be deleted.
- `names` locks a folder whose name equals the text. An image, container, or volume is locked when its name, or a `/` or `:` segment of that name, equals the text. `server` locks `server` and `registry.example/server:1`. It does not lock `server-data`.
- `skip` is not walked and is not listed.
- `offer` adds an extra Review folder.

`~/` is your home folder. Paths must be absolute after that expansion. `..` is ignored.

Docker engine files (OrbStack, `~/.docker`, `/var/lib/docker`) are never deleted as files. Docker is cleaned only through the Docker list. Bind mounts and volume names discovered from a locked container are locked for that scan.

## Flow

1. **Scan** walks project trees, known caches, temporary folders, and Docker.
2. **Review** the list. Filter by kind, search, and hide items under 1 MB.
3. **Select** one or more rows. Safe to delete rows are regenerable build output and caches. Check first rows need a closer look (dependency installs, tagged images, simulators, archives). Cannot remove rows are still used by Docker.
4. **Confirm**. The dialog lists the selection and the total size. Locked rows are not removable.
5. **Remove**. Files and folders go to Trash, one at a time. Items already in Trash are deleted permanently. Docker rows and local snapshots run up to four at a time. Failures stay in the list with the reason.

Stop keeps a partial scan. A directory read does not hold the window; the folder currently being measured can still finish. Image, volume, and build-cache queries run while the folder walk is in progress. A removal does not start the next file or folder after Stop. One file move, or a folder that contains only files, finishes. A Docker command already running is killed. A stopped scan can still be reviewed. Rows that were not reached stay in the list. The startup disk is read about twice a second during a scan or a removal. Trash still counts as used until it is emptied.

## What a scan looks for

Project trees: `~/Developer`, `~/projects`, `~/code`, `~/src`, `~/dev`, and `~/go/src` when those folders exist.

Build output, only next to a project file (`Cargo.toml`, `package.json`, `pom.xml`, `go.mod`, and the other markers in `01-scan-rules.md`): `target`, `build`, `dist`, `out`, coverage folders. Tool folders that are unambiguous on their own: `node_modules`, `.next`, `.nuxt`, `__pycache__`, `.turbo`, and the rest of that list.

Caches and reinstallable stores: npm, Cargo registry and git checkouts (not `~/.cargo/bin`), Gradle, Maven, Go modules, pub, CocoaPods, pip, Homebrew, Xcode DerivedData, Simulator caches.

Separate Review buckets: folders listed in `offer`, Xcode archives, Simulator devices, `node_modules`, Maven, Cargo registry, Go modules.

Temporary: your files in `~/tmp`, `/tmp`, `/var/tmp`, the user temp directory, and `.TemporaryItems` on a mounted volume, as Review rows.

Trash: top-level items in `~/.Trash` and in each mounted volume's `.Trashes` folder. Removing one deletes it permanently.

Disk: local Time Machine snapshots, and Xcode device-support folders. A snapshot removal frees disk space and does not delete your files. The volume itself is not a delete target.

Docker: images, stopped containers, volumes, and build cache. Dangling images and dangling volumes are Safe to delete. Tagged images, named volumes, stopped containers, and the build-cache row are Check first. Running containers are Cannot remove.

## Selection

- **Select safe to delete** selects Safe to delete rows in the current filter only.
- **Select matches** selects every removable row in the current filter, including Check first.
- Locked and in-use rows have no checkbox.
- Click, Command-click, and Shift-click work on the list.
- One row can be a file or a whole folder (`node_modules`, `target`, a cache directory).

## App layout

```
macspacefix/
  docs/           this plan and the scan rules
  src/            React UI
  src-tauri/      scan, protect, delete
```

The UI is a single window: sidebar categories, a results list, and an inspector. The scanner runs in Rust. The webview only sends item ids. Paths to delete always come from the last scan stored in the app, not from the page.

## Delete rules

A path is removed only when all of these hold:

- Its id is on the latest scan, and the scan id matches.
- The row is marked removable and is not locked.
- The path is absolute, still exists, and is not a link pointing at a locked or system location.
- It sits under your home directory, in a cache or project path MacSpaceFix is allowed to clean, under a temp root (and not the temp root itself), or inside Trash (and not the Trash folder itself). A volume is never the delete target. Only that volume's Trash and temporary items are.
- It is not your home folder, a project-tree root (`~/code`, `~/projects`, `~/src`, `~/dev`, `~/Developer`, `~/go/src`, or a folder listed in `roots`), `~/Library`, `~/.ssh`, `~/.cargo/bin`, or a parent of a locked path. Inside a `roots` folder, only build output and dependency folders are offered.
- Docker ids and volume names are checked against a strict pattern, then passed as arguments, not through a shell. `docker rmi`, `docker rm`, and `docker volume rm` are run without `--force`. Build cache uses `docker builder prune -af` only when that one row is selected.

## Out of scope

- Erasing a disk or volume
- Stopping or pruning running containers
- `docker system prune`
- Deleting folders you list under `skip`
- Scanning Movies, or offering Desktop, Documents, Downloads, Pictures, or Music themselves as one delete target
