import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { DeleteOutcome, DeleteProgress, DiskStatus, Progress, ScanReport } from "./types";

export function onProgress(handler: (progress: Progress) => void): Promise<UnlistenFn> {
  return listen<Progress>("scan-progress", (event) => handler(event.payload));
}

export function onDeleteProgress(handler: (progress: DeleteProgress) => void): Promise<UnlistenFn> {
  return listen<DeleteProgress>("delete-progress", (event) => handler(event.payload));
}

export function diskStatus(): Promise<DiskStatus> {
  return invoke<DiskStatus>("disk_status");
}

export function startScan(): Promise<ScanReport> {
  return invoke<ScanReport>("scan");
}

export function cancelScan(): Promise<void> {
  return invoke("cancel_scan");
}

export function deleteSelected(scanId: string, ids: string[]): Promise<DeleteOutcome> {
  return invoke<DeleteOutcome>("delete_selected", { scanId, ids });
}

export function reveal(id: string): Promise<void> {
  return invoke("reveal", { id });
}
