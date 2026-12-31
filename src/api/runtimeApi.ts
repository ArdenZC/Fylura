import { invokeCommand } from "./core";
import type { FileRecord } from "../types/domain";

export const runtimeApi = {
  insertFile(file: Pick<FileRecord, "id" | "path" | "name" | "extension" | "size"> & { mtime: number; isDir: boolean; stateCode: number }): Promise<void> {
    return invokeCommand<void>("insert_file", { file });
  }
};

export type RuntimeApi = typeof runtimeApi;
