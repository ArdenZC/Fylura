/**
 * 浏览器演示用的 `@tauri-apps/plugin-dialog` 替身。
 *
 * 只在 `vite dev` 下通过别名生效：真机（Tauri）走原生对话框，构建也仍然
 * 指向真实包。这里不做任何系统调用，只返回 Mock 里的预设路径，好让
 * 「选择文件夹 / 扫描范围」这类入口在浏览器里能走到下一步。
 */
export type OpenDialogOptions = {
  directory?: boolean;
  multiple?: boolean;
  title?: string;
  defaultPath?: string;
  filters?: { name: string; extensions: string[] }[];
};

const MOCK_FOLDER = "/mock/home/Downloads";
const MOCK_FILE = "/mock/home/mock-file.txt";

export async function open(options?: OpenDialogOptions): Promise<string | string[] | null> {
  const path = options?.directory ? MOCK_FOLDER : MOCK_FILE;
  return options?.multiple ? [path] : path;
}

export async function save(): Promise<string | null> {
  return MOCK_FILE;
}

export async function message(): Promise<void> {
  return undefined;
}

export async function ask(): Promise<boolean> {
  return true;
}

export async function confirm(): Promise<boolean> {
  return true;
}

export default { open, save, message, ask, confirm };
