/**
 * 显式浏览器演示（`FYLURA_BROWSER_DEMO=1` 且 URL 含 `?browser-mock=1`、非 Tauri WebView）
 * 专用的 `@tauri-apps/api/path` 替身。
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

function requireExplicitBrowserDemo(key: keyof typeof dirs): string {
  const candidate = globalThis as typeof globalThis & {
    __TAURI__?: unknown;
    __TAURI_INTERNALS__?: { invoke?: unknown };
  };
  if (candidate.__TAURI__ || typeof candidate.__TAURI_INTERNALS__?.invoke === "function") {
    throw new Error("browser_demo_shim_forbidden_in_tauri_runtime");
  }
  const search = new URLSearchParams(globalThis.location?.search ?? "");
  if (!search.has("browser-mock")) {
    throw new Error("tauri_path_requires_native_runtime_or_explicit_browser_mock");
  }
  return dirs[key];
}

export async function downloadDir(): Promise<string> { return requireExplicitBrowserDemo("download"); }
export async function desktopDir(): Promise<string> { return requireExplicitBrowserDemo("desktop"); }
export async function documentDir(): Promise<string> { return requireExplicitBrowserDemo("document"); }
export async function tempDir(): Promise<string> { return requireExplicitBrowserDemo("temp"); }
export async function homeDir(): Promise<string> { return requireExplicitBrowserDemo("home"); }
export async function appDataDir(): Promise<string> { return requireExplicitBrowserDemo("appData"); }
export async function appConfigDir(): Promise<string> { return requireExplicitBrowserDemo("appConfig"); }
export async function appLocalDataDir(): Promise<string> { return requireExplicitBrowserDemo("appLocalData"); }
export async function appCacheDir(): Promise<string> { return requireExplicitBrowserDemo("appCache"); }

export function sep(): string { return "/"; }

export async function join(...parts: string[]): Promise<string> {
  return parts.filter(Boolean).join("/").replace(/\/{2,}/g, "/");
}

export default { downloadDir, desktopDir, documentDir, tempDir, homeDir, appDataDir, appConfigDir, appLocalDataDir, appCacheDir, sep, join };
