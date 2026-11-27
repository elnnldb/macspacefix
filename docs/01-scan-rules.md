# Scan rules

**Safe to delete** rows are included by **Select safe to delete**. **Check first** rows are removable only when you select them. **Locked** rows are never removable. **Cannot remove** means a container is running, or an image is still used by a container.

## Locked

Locks come from `~/Library/Application Support/MacSpaceFix/exclusions.json`. See `exclusions.example.json`.

| Match | Effect |
| --- | --- |
| `lock` path | That folder and everything inside it stay, even when Docker is stopped |
| `names` equal to a folder name, or a whole image, container, or volume name segment | Locked |
| Image id used by a locked container | Locked |
| Bind mounts and volume names from a locked container | Locked for that scan |
| Parent of a locked path | Refused at delete time |
| `skip` path | Not walked and not listed |
| `offer` path | Extra Review row |
| `roots` path | That project tree is walked for build output and dependency folders. The tree itself is not offered. `~/Library` and personal libraries are ignored |

`/etc/localtime` is ignored when Docker reports it as a mount. It is not shown and cannot be deleted.

These trees are never offered, whether or not they are in the exclusion file:

- `~/.orbstack`, `~/OrbStack`, `~/.docker`

`.git` directories are skipped.

## Project build output

Reported when the folder sits next to a project marker, or one directory above a marker. Markers include `Cargo.toml`, `package.json`, `pom.xml`, `build.gradle`, `pyproject.toml`, `go.mod`, `Package.swift`, `pubspec.yaml`, `composer.json`, `CMakeLists.txt`, `Makefile`, `Gemfile`, and an `.xcodeproj` / `.xcworkspace`.

| Folder | Category | Selection |
| --- | --- | --- |
| `target` next to `Cargo.toml` or `pom.xml` | Build | Safe |
| `build`, `dist`, `out`, `coverage` | Build | Safe |
| `.build` next to `Package.swift` | Build | Safe |

Unambiguous folders (no marker required):

| Folder | Category | Selection |
| --- | --- | --- |
| `node_modules` | Dependencies | Review |
| `.venv`, `venv` | Dependencies | Review |
| `Pods` next to a `Podfile` | Dependencies | Review |
| `vendor` next to `composer.json` or `go.mod` | Dependencies | Review |
| `.next`, `.nuxt`, `.output`, `.turbo`, `.parcel-cache` | Build | Safe |
| `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.tox`, `htmlcov` | Build | Safe |
| `.dart_tool`, `.vite`, project `.gradle` | Build or cache | Safe |

The walker records the folder as one row and does not go inside it.

## Home caches

| Path | Category | Selection |
| --- | --- | --- |
| `~/.npm` | Cache | Safe |
| `~/.cargo/registry`, `~/.cargo/git` | Dependencies | Review |
| `~/.cargo/bin` and the rest of `~/.cargo` | — | Not offered |
| `~/.gradle/caches` | Cache | Safe |
| `~/.gradle/daemon` | Logs | Review |
| `~/.gradle/wrapper` | Dependencies | Review |
| `~/.m2/repository` | Dependencies | Review |
| `~/.pub-cache`, `~/.cocoapods`, `~/.bundle/cache` | Dependencies | Review |
| `~/go/pkg/mod`, `~/go/pkg/sumdb` | Dependencies | Review |
| `~/go/bin` | — | Not offered |
| `~/Library/Application Support/Cursor/Cache`, `CachedData`, `Code Cache`, `GPUCache`, and the other Cursor caches | Cache | Safe |
| `~/Library/Application Support/Cursor/logs` | Logs | Review |
| `~/Library/Application Support/Cursor/User/globalStorage` | Disk | Review. Local editor state and chat history. Quit Cursor first |
| `~/Library/Application Support/Cursor/AgentStores`, `User/workspaceStorage`, `User/History` | Disk | Review |
| `~/Library/Application Support/Cursor` itself, and `User/settings.json` | — | Not offered |
| `~/.android/avd/<emulator>` | Simulator | Review |
| `~/.android/cache` | Cache | Safe |
| `~/.android` itself, including keys | — | Not offered |
| `~/Library/Caches/<child>` except `com.apple.*` | Cache | Safe |
| `~/Library/Caches/com.apple.*` | Cache | Review |
| `~/Library/Logs/<child>` | Logs | Review |
| Xcode `DerivedData/<project>` | Build | Safe |
| Xcode `Archives/<item>` | Build | Review |
| `CoreSimulator/Caches` | Cache | Safe |
| `CoreSimulator/Devices/<device>` | Simulator | Review |
| A folder listed in `offer` | Build | Review |

Each `~/Library/Caches` child is its own row so Apple caches can be left unchecked.

## Temporary files

Top-level entries you own in `~/tmp`, `/tmp`, `/private/tmp`, `/var/tmp`, `/private/var/tmp`, the user temp directory, and `.TemporaryItems` on a mounted volume.

- Listed as Temporary, Review
- The temp directory itself is not offered
- Links, sockets, and names that start with `.` are skipped

## Trash

Top-level entries you own in `~/.Trash`, and in `/Volumes/<disk>/.Trashes/<your user id>` on each mounted volume.

- Listed as Trash, Review
- Removing a Trash row deletes it permanently. It does not go back into Trash
- The Trash folder itself, another user's Trash, and the volume itself are not offered
- A Trash item that matches your exclusion list stays locked

## Disk

| Path or object | Selection |
| --- | --- |
| Local Time Machine snapshot | Review. `tmutil deletelocalsnapshots` for that date only. Your files stay |
| Xcode iOS, watchOS, and tvOS DeviceSupport child | Review. Xcode copies it again when the device connects |
| Docker volume | See Docker. A volume is not removed by deleting files under `/var/lib/docker` |

Mounted volumes are not erased. Only that volume's Trash and temporary items are listed.

## Docker

| Object | Selection |
| --- | --- |
| Image repository `<none>` | Safe |
| Tagged image | Review, or Locked when it matches an exclusion |
| Image used by a running container | Cannot remove |
| Running, restarting, or paused container | Cannot remove |
| Stopped container | Review, or Locked when it matches an exclusion |
| Dangling volume | Safe, or Locked when it matches an exclusion |
| Named volume | Review, or Locked when it matches an exclusion |
| Build cache (one row) | Check first. Images, containers, and volumes stay |

Removal commands:

- `docker rmi <id>`
- `docker rm <id>`
- `docker volume rm <name>`
- `docker builder prune -af` for the build-cache row only

## Personal folders

Desktop, Documents, Downloads, Pictures, and Music are walked for the same build output and dependency folders as a project tree. The folder itself is not a row.

| What | Category | Selection |
| --- | --- | --- |
| A loose file directly inside one of those folders | Disk | Review |
| A `.photoslibrary` or `.musiclibrary` bundle | Disk | Review |
| `~/Library/Mail` | Disk | Review |
| `~/Library/Messages` | Disk | Review |
| A nested document, song, or photo that is not one of the rows above | — | Not offered |
| Movies | — | Not scanned |

Mail and Messages are one row each. Removing one moves that library to Trash. If macOS blocks the folder, the scan reports that Full Disk Access is required. Root does not open it.

## After deletion

Files are in Trash. Put them back from Trash if a row was wrong. Docker removals do not go to Trash. Scan again to refresh sizes.
