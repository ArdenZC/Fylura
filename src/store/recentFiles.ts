import { tauriApi } from "../api/tauriApi";
import type { FileRecord } from "../types/domain";
import { cloneFileQuerySpec, defaultFileLibraryQuerySpec } from "./useFileLibraryV2Store";

export type RecentFile = Pick<FileRecord, "id" | "name" | "extension" | "path" | "size" | "modified_at" | "file_type">;

let serial = 0;
export async function loadRecentFiles(): Promise<RecentFile[]> {
  const page = await tauriApi.queryFileLibraryV2({
    version: 2, requestId: "recent-" + ++serial, pageSize: 12, cursor: null,
    query: cloneFileQuerySpec(defaultFileLibraryQuerySpec)
  });
  return page.files.filter((file) => !file.isStale && !file.isDirectory).slice(0, 5).map((file) => ({
    id: file.id, name: file.name, size: file.size, file_type: file.fileType as FileRecord["file_type"], extension: file.extension,
    // Display only. Activation resolves the id again.
    path: file.displayDirectory.replace(/[\\/]$/, "") + (file.displayDirectory.includes("\\") ? "\\" : "/") + file.name,
    modified_at: new Date(file.modifiedAt * 1000).toISOString()
  }));
}
