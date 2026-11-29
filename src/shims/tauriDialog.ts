/**
 * 显式浏览器演示（`FYLURA_BROWSER_DEMO=1` 且 URL 含 `?browser-mock=1`、非 Tauri WebView）
 * 专用的 `@tauri-apps/plugin-dialog` 替身。
 *
 * 安全红线：
 * 1. Tauri dev 与生产构建绝不挂载此模块；若检测到 Tauri 运行时立即拒绝执行。
 * 2. 未显式携带 `?browser-mock` 查询参数时返回空取消（fail-closed）。
 * 3. 严禁自动返回确认（`ask` / `confirm` 永远返回 `false`，绝不自动放行任何确认操作）。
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

function hasTauriRuntime(): boolean {
  const candidate = globalThis as typeof globalThis & {
    __TAURI__?: unknown;
    __TAURI_INTERNALS__?: { invoke?: unknown };
  };
  return Boolean(candidate.__TAURI__ || typeof candidate.__TAURI_INTERNALS__?.invoke === "function");
}

function assertExplicitBrowserDemo(): boolean {
  if (hasTauriRuntime()) {
    throw new Error("browser_demo_shim_forbidden_in_tauri_runtime");
  }
  const search = new URLSearchParams(globalThis.location?.search ?? "");
  return search.has("browser-mock");
}

export async function open(options?: OpenDialogOptions): Promise<string | string[] | null> {
  if (!assertExplicitBrowserDemo()) return null;
  const path = options?.directory ? MOCK_FOLDER : MOCK_FILE;
  return options?.multiple ? [path] : path;
}

export async function save(): Promise<string | null> {
  if (!assertExplicitBrowserDemo()) return null;
  return MOCK_FILE;
}

export async function message(): Promise<void> {
  assertExplicitBrowserDemo();
}

export async function ask(): Promise<boolean> {
  assertExplicitBrowserDemo();
  return false;
}

export async function confirm(): Promise<boolean> {
  assertExplicitBrowserDemo();
  return false;
}

export default { open, save, message, ask, confirm };
