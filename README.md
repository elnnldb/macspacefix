# MacSpaceFix

MacSpaceFix finds space you can reclaim on a Mac, then waits for you to choose what to remove.

A scan only builds a list. Nothing is deleted until you select rows and confirm. Files and folders go to Trash. Items that are already in Trash, local Time Machine snapshots, and Docker objects are removed directly. A disk or volume is never erased.

The sidebar shows the startup disk: used, free, and total. On APFS that is the container, not the small sealed system volume. While a scan or a removal is running, the numbers refresh about twice a second. Trash still counts as used until you empty it, so a move into Trash does not lower the free-space number. Removing a Docker volume, or permanently deleting something already in Trash, does.

Version 1.0.0. The app id is `local.macspacefix.app`.

## What you can clean

- Build output next to a project, such as `target`, `dist`, `.next`, and `__pycache__`
- Dependency folders and caches, such as `node_modules`, Python virtualenvs (`.venv`, `venv`), the Cargo registry, npm, Maven, and Go modules
- Cursor caches, logs, and local editor state, including chat history stored on this Mac
- Android emulator images and the Android SDK cache
- Temporary files you own under `/tmp`, `/var/tmp`, and on mounted volumes
- Trash on this Mac and on other volumes
- Local Time Machine snapshots and Xcode device-support folders
- Docker images, stopped containers, volumes, and build cache

The names in the sidebar are filters for that list. They are not the only places a scan looks. It also checks home caches, temporary files, Trash, local snapshots, and Docker, plus project folders when they exist: `~/Developer`, `~/projects`, `~/code`, `~/src`, `~/dev`, and `~/go/src`. Add more project folders with `roots` in the exclusions file. A `roots` folder is searched for build output and dependency folders. The folder itself is not a delete target.

The folder-by-folder rules are in [docs/01-scan-rules.md](docs/01-scan-rules.md).

These locations are not scanned for deletion: Movies, `~/Library` except known caches, logs, Xcode output, selected Cursor data, Mail, and Messages, `~/.ssh`, `~/.cargo/bin`, `~/go/bin`, and the Docker engine's own files (`~/.docker`, `~/.orbstack`, OrbStack, `/var/lib/docker`, and the Docker virtual-disk file). Desktop, Documents, Downloads, Pictures, and Music are searched for build output and dependency folders. Loose files in those folders are listed to review. A photo library or music library is one review row. The personal folder itself is not a delete target. `.git` directories are skipped. A symlink is not followed and is not deleted.

## Labels

| Label | Meaning |
| --- | --- |
| Safe to delete | Regenerable build output or cache. Included by **Select safe to delete**. |
| Check first | Possible to remove, but look at it. Dependency installs, tagged images, named volumes, stopped containers, simulators, archives, and the Docker build cache. |
| Locked | On your exclusion list, or tied to something that is. The checkbox is off. |
| Cannot remove | A container is running, restarting, or paused, or an image is still used by a container. |

**Select safe to delete** selects Safe to delete rows in the current filter. **Select matches** also selects Check first rows in that filter. Locked and Cannot remove rows stay unselected. A removal is capped at 2,000 rows. If more match, the 2,000 largest are selected, whatever the table is sorted by. Remove those, then scan again for the rest.

## How a cleanup works

1. Click **Scan Mac**. The window stays usable. **Stop** keeps what was already found. Folder sizes and the Docker image, volume, and build-cache queries run together with the folder walk. A folder read does not hold the window. The current measurement can still finish.
2. Review the list. Filter by category, label, and kind. Search by name or path. **Hide under 1 MB** is on until you turn it off. Sort by size or path. Drag a column edge to resize it. The list shows 50 rows per page.
3. Select rows. Click a row, Command-click or Control-click to add, Shift-click for a range. Right-click for **Remove** or **Show in Finder**.
4. Confirm. The dialog lists the selection and how each kind of item will be removed. Cancel closes the dialog. Files and folders are moved one at a time, so **Stop** ends a removal before the next file or folder, and between immediate children when a folder contains other folders. One file move, or a folder that contains only files, finishes. Docker rows run up to four at a time, and **Stop** kills a Docker command that is already running. Rows that were not reached stay selected.
5. Check the result. A failed row stays in the list with the reason. Scan again to refresh sizes.

One scan or one removal runs at a time. Reveal in Finder stays available during both.

## Where things go

| What you remove | What happens |
| --- | --- |
| A file or folder on disk | Moved to Trash. Empty Trash yourself if you want the space back for good. |
| An item already in Trash | Deleted permanently. It does not go back into Trash. |
| A local snapshot | `tmutil deletelocalsnapshots` for that date. Your files stay. |
| A Docker image, container, or volume | `docker rmi`, `docker rm`, or `docker volume rm`, without `--force`. |
| Docker build cache | `docker builder prune -af` for that one row. Images, containers, and volumes stay. |

There is no `docker system prune`. A running container is not stopped. The Trash folder itself, another user's Trash, a temp directory, and a volume are not delete targets.

## Exclusions

Locks are yours. They live in a file on the Mac, not in this repository:

`~/Library/Application Support/MacSpaceFix/exclusions.json`

Copy [exclusions.example.json](exclusions.example.json) there and fill it in. A missing or empty file locks nothing. `exclusions.json` is gitignored so a personal list is not committed.

```json
{
  "lock": ["~/path/you/keep"],
  "names": ["server"],
  "skip": ["~/data/you/do/not/want/listed"],
  "offer": ["~/cache/you/may/remove"],
  "roots": ["~/trees"]
}
```

| Key | Effect |
| --- | --- |
| `lock` | That folder and everything inside it stay, even when Docker is stopped. A parent of a locked path cannot be deleted. |
| `names` | A folder whose name equals the text is locked. An image, container, or volume is locked when its name, or a `/` or `:` segment of that name, equals the text. `keep` locks `keep` and `registry.example/keep:1`. It does not lock `keep-data`. |
| `skip` | Not walked and not listed. |
| `offer` | Extra Check first row for a folder the scanner would otherwise leave alone. |
| `roots` | Extra project folder to search. Build output and dependency folders inside it are listed. The folder itself, and source files inside it, are not. `~/Library`, Pictures, Music, Desktop, Documents, and Downloads are ignored here. |

`~/` is your home folder. After that expansion the path must be absolute. A path that contains `..`, or a path that is not absolute, is ignored. Scan again after you edit the file.

A locked container also locks its image id, bind mounts, and volume names for that scan. `/etc/localtime` is ignored when Docker reports it as a mount.

## Requirements

- macOS 11 or later
- Apple Silicon for `npm run release`. `npm run tauri dev` builds for the machine you are on.
- [Node.js](https://nodejs.org/) 20 or later
- [Rust](https://www.rust-lang.org/tools/install) 1.77 or later
- Xcode Command Line Tools: `xcode-select --install`

Docker is optional. Images and volumes are listed only when a Docker CLI is found on `PATH` or in a known install: OrbStack, Docker Desktop, or Homebrew. A missing CLI is a warning. The rest of the scan still runs.

## Run from source

```bash
git clone https://github.com/<you>/macspacefix.git
cd macspacefix
npm install
npm run tauri dev
```

The first launch compiles the Rust scanner. Later launches are faster. `npm run build` only builds the web UI.

## Tests

```bash
npm run build
cd src-tauri
cargo test --lib
```

`npm run build` typechecks the window. `cargo test --lib` covers exclusions, the scan walk, delete refusals, a selected folder that covers its children, parallel Docker list cancellation, and Docker size parsing. The same checks run on push from `.github/workflows/ci.yml`.

## Release build

```bash
npm run release
```

That is `tauri build --target aarch64-apple-darwin --bundles app,dmg`. There is no Intel or universal build in this script.

| Output | Path |
| --- | --- |
| App | `src-tauri/target/aarch64-apple-darwin/release/bundle/macos/MacSpaceFix.app` |
| Disk image | `src-tauri/target/aarch64-apple-darwin/release/bundle/dmg/MacSpaceFix_1.0.0_aarch64.dmg` |

The app is ad-hoc signed (`signingIdentity` is `-`). It is not notarized. The first time you open a downloaded copy, macOS may say the developer cannot be verified. Control-click the app, choose **Open**, then **Open** again.

## Privacy

Scanning and deletion stay on this Mac. There is no account and no telemetry. The window sends row ids. Paths come from the last scan held in the app, and a removal is refused when that scan id no longer matches.

An audit log is appended at `~/Library/Logs/MacSpaceFix/macspacefix.log`. The file is mode `0600`. It rotates to `macspacefix.log.1` after 2 MB. It records removals and failures, so it contains paths.

## Project layout

```
macspacefix/
  docs/                 plan and the scan rules
  exclusions.example.json
  src/                  React window
  src-tauri/src/        scan, protect, delete, Docker
```

The scanner runs in Rust. The window is a single screen: categories, the review list, and an inspector.

## Safety checks that stay in place

- A scan writes a list. It does not delete.
- **Stop** kills the `du` or Docker command in progress and keeps a partial scan. A directory read does not hold the scan. During a removal, the next file or folder is not started. One file move, or a folder that contains only files, finishes. Docker commands already running are killed.
- The page cannot name a path to delete. It can only send ids from the latest scan.
- One failed row stays in the list. The others continue.
- Docker ids are checked, then passed as arguments. There is no shell.
- A symlink is skipped by the walk and refused by Trash purge.

## Out of scope

- Erasing a disk or volume
- Stopping a running container
- `docker system prune`
- Scanning Movies
- Offering a personal folder itself as one delete target. Desktop, Documents, Downloads, Pictures, and Music are searched. Loose files and photo or music libraries in them are review rows. Mail and Messages are review rows.
- Deleting the Docker virtual-disk file. Reclaim that space by removing Docker images, containers, and volumes
- Running as root. macOS still hides those personal libraries from root
- Emptying Trash as a whole. Only the Trash items you select are removed.

## License

[MIT](LICENSE). Copyright 2026 MacSpaceFix contributors.

The application id is `local.macspacefix.app` and the DMG stays ad-hoc signed. A notarized download for other people needs a Developer ID that belongs to the maintainer, and a bundle id on a domain they control. This build does not use a company distribution certificate.
