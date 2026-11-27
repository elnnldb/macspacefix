import type { Item } from "./types";

export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** Disk Utility units. 1 GB is 1,000,000,000 bytes, matching the Mac storage display. */
export function formatDiskBytes(bytes: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let index = 0;
  while (value >= 1000 && index < units.length - 1) {
    value /= 1000;
    index += 1;
  }
  const digits = index >= 3 ? 1 : index === 0 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[index]}`;
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index += 1;
  }
  const digits = index === 0 || value >= 100 ? 0 : value >= 10 ? 1 : 2;
  return `${value.toFixed(digits)} ${units[index]}`;
}

export function formatWhen(ms: number | null): string {
  if (ms == null) return "—";
  return new Intl.DateTimeFormat(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(new Date(ms));
}

export function formatDuration(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  return `${minutes}m ${seconds % 60}s`;
}

export function displayPath(path: string, home: string): string {
  if (home && path.startsWith(home)) return `~${path.slice(home.length)}`;
  return path;
}

export function shorten(path: string, max = 88): string {
  if (path.length <= max) return path;
  const tail = Math.floor(max * 0.64);
  const head = max - tail - 1;
  return `${path.slice(0, head)}…${path.slice(-tail)}`;
}

export function isDocker(item: Item): boolean {
  return item.kind.startsWith("docker");
}

export function inFinder(item: Item): boolean {
  return item.kind === "file" || item.kind === "directory";
}

export function sumBytes(items: Item[]): { known: number; unknown: number } {
  let known = 0;
  let unknown = 0;
  for (const item of items) {
    if (item.bytes == null) unknown += 1;
    else known += item.bytes;
  }
  return { known, unknown };
}

export function formatSum(items: Item[]): string {
  const { known, unknown } = sumBytes(items);
  if (known === 0 && unknown > 0) return "Size not measured";
  if (unknown > 0) return `${formatBytes(known)} + unmeasured`;
  return formatBytes(known);
}

const KIND_LABEL: Record<Item["kind"], string> = {
  directory: "Folder",
  file: "File",
  docker_image: "Image",
  docker_container: "Container",
  docker_volume: "Volume",
  docker_build_cache: "Build cache",
  disk_snapshot: "Snapshot",
};

export function kindLabel(item: Item): string {
  return KIND_LABEL[item.kind];
}

export function goesToTrash(item: Item): boolean {
  return inFinder(item) && item.category !== "trash";
}

export function removalPhrase(items: Item[]): string {
  const docker = items.some(isDocker);
  const permanent = items.some((item) => item.category === "trash" || item.kind === "disk_snapshot");
  const files = items.some(goesToTrash);
  const kinds = [docker, permanent, files].filter(Boolean).length;
  if (kinds > 1) return "Remove selected";
  if (docker) return "Remove from Docker";
  if (permanent) return "Delete permanently";
  return "Move to Trash";
}

export function disposalNote(items: Item[]): string {
  const parts: string[] = [];
  if (items.some(goesToTrash)) parts.push("Files and folders move to Trash.");
  if (items.some((item) => item.category === "trash")) {
    parts.push("Rows already in Trash are deleted permanently.");
  }
  if (items.some((item) => item.kind === "disk_snapshot")) {
    parts.push("Local snapshots are deleted permanently. Your files stay.");
  }
  if (items.some(isDocker)) {
    parts.push(
      "Docker images, containers, volumes, and build cache are removed directly and cannot be restored from Trash.",
    );
  }
  return parts.join(" ");
}
