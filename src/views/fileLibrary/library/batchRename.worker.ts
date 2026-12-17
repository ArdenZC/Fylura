import { renamePages, type RenameRule, type RenameSource } from "./batchRenameRules";

self.onmessage = ({ data }: MessageEvent<{ files: RenameSource[]; rules: RenameRule[] }>) => {
  self.postMessage(Array.from(renamePages(data.files, data.rules)).flat());
};
