export function isBrowserMockEnabled(): boolean {
  if (!import.meta.env.DEV || hasTauriRuntime()) return false;
  return new URLSearchParams(globalThis.location?.search).get("browser-mock") === "1";
}

function hasTauriRuntime(): boolean {
  const candidate = globalThis as typeof globalThis & {
    __TAURI_INTERNALS__?: { invoke?: unknown };
    __TAURI__?: unknown;
  };
  return Boolean(candidate.__TAURI__ || typeof candidate.__TAURI_INTERNALS__?.invoke === "function");
}
