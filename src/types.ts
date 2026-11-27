export type DiskStatus = {
  name: string;
  totalBytes: number;
  freeBytes: number;
  usedBytes: number;
};

export type Category =
  | "build"
  | "dependencies"
  | "cache"
  | "docker"
  | "temporary"
  | "trash"
  | "disk"
  | "logs"
  | "simulator"
  | "protected";

export type ItemKind =
  | "directory"
  | "file"
  | "docker_image"
  | "docker_container"
  | "docker_volume"
  | "docker_build_cache"
  | "disk_snapshot";

export type Item = {
  id: string;
  kind: ItemKind;
  category: Category;
  title: string;
  path: string;
  reason: string;
  detail: string;
  externalId: string;
  bytes: number | null;
  modifiedMs: number | null;
  protected: boolean;
  deletable: boolean;
  caution: boolean;
  safety: string;
};

export type ScanReport = {
  scanId: string;
  home: string;
  scannedAtMs: number;
  durationMs: number;
  cancelled: boolean;
  warnings: string[];
  items: Item[];
};

export type Progress = {
  phase: string;
  path: string;
  found: number;
  sized: number;
  sizeTotal: number;
};

export type DeleteProgress = {
  removed: number;
  failed: number;
  total: number;
  files: number;
  percent: number;
  title: string;
  ids: string[];
};

export type DeleteOutcome = {
  removedIds: string[];
  failed: { id: string; title: string; message: string }[];
  cancelled: boolean;
};

export type FilterId = "all" | Category;

export const FILTERS: { id: FilterId; label: string }[] = [
  { id: "all", label: "Everything" },
  { id: "build", label: "Build output" },
  { id: "dependencies", label: "Dependencies" },
  { id: "cache", label: "Caches" },
  { id: "docker", label: "Docker" },
  { id: "temporary", label: "Temporary" },
  { id: "trash", label: "Trash" },
  { id: "disk", label: "Disk" },
  { id: "logs", label: "Logs" },
  { id: "simulator", label: "Simulators" },
  { id: "protected", label: "Locked" },
];
