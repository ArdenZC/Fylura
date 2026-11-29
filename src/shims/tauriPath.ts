/**
 * 浏览器演示用的 `@tauri-apps/api/path` 替身。
 *
 * 真实实现在浏览器里会去调 `__TAURI_INTERNALS__.invoke`，没有运行时就直接抛
 * 「Cannot read properties of undefined (reading 'invoke')」。清理页的快捷
 * 范围（下载 / 桌面 / 文档 / 临时目录）正是通过它取路径的。
 *
 * 只映射演示用到的四个目录，其余入口保持与插件相同的签名，返回空字符串。
 */
const dirs: Record<string, string> = {
  download: "/mock/home/Downloads",
  desktop: "/mock/home/Desktop",
  document: "/mock/home/Documents",
  temp: "/mock/tmp",
  home: "/mock/home",
  appData: "/mock/appdata",
  appConfig: "/mock/appconfig",
  appLocalData: "/mock/applocaldata",
  appCache: "/mock/appcache"
};

export async function downloadDir(): Promise<string> { return dirs.download; }
export async function desktopDir(): Promise<string> { return dirs.desktop; }
export async function documentDir(): Promise<string> { return dirs.document; }
export async function tempDir(): Promise<string> { return dirs.temp; }
export async function homeDir(): Promise<string> { return dirs.home; }
export async function appDataDir(): Promise<string> { return dirs.appData; }
export async function appConfigDir(): Promise<string> { return dirs.appConfig; }
export async function appLocalDataDir(): Promise<string> { return dirs.appLocalData; }
export async function appCacheDir(): Promise<string> { return dirs.appCache; }

export function sep(): string { return "/"; }

export async function join(...parts: string[]): Promise<string> {
  return parts.filter(Boolean).join("/").replace(/\/{2,}/g, "/");
}

export default { downloadDir, desktopDir, documentDir, tempDir, homeDir, sep, join };
