import { open, type OpenDialogOptions } from "@tauri-apps/plugin-dialog";
import { isBrowserMockEnabled } from "./runtimeMode";

export function openFolderDialog(options: OpenDialogOptions & { directory: true; multiple?: false }) {
  if (isBrowserMockEnabled()) {
    return Promise.resolve("C:/Users/Zen/Downloads");
  }
  return open(options);
}
