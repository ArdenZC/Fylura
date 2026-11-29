import { realpathSync } from "node:fs";
import { configDefaults, defineConfig } from "vitest/config";
import { searchForWorkspaceRoot } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const workspaceRoot = searchForWorkspaceRoot(process.cwd());
const dependencyRoot = realpathSync("node_modules");

export default defineConfig(({ command }) => {
  /* 仅在显式设置 FYLURA_BROWSER_DEMO=1 时为纯浏览器演示挂载替身；
     Tauri dev（beforeDevCommand: vite --host 127.0.0.1）、测试与生产构建均走真实 @tauri-apps/* 原生包。 */
  const explicitBrowserDemo =
    command === "serve"
    && !process.env.VITEST
    && !process.env.TAURI_ENV_PLATFORM
    && process.env.FYLURA_BROWSER_DEMO === "1";

  return {
    base: "./",
    resolve: explicitBrowserDemo
      ? {
        alias: [
          {
            find: /^@tauri-apps\/plugin-dialog$/,
            replacement: new URL("./src/shims/tauriDialog.ts", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1")
          },
          {
            find: /^@tauri-apps\/api\/path$/,
            replacement: new URL("./src/shims/tauriPath.ts", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1")
          }
        ]
      }
      : undefined,
  define: {
    __BUNDLED_DEV__: "false",
    __SERVER_FORWARD_CONSOLE__: "false"
  },
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    strictPort: true,
    fs: {
      allow: [workspaceRoot, dependencyRoot]
    }
  },
  test: {
    exclude: [
      ...configDefaults.exclude,
      "**/.tmp-tests/**",
      "**/.tmp-performance-fixtures/**",
      "**/.performance-artifacts/**",
      "**/.performance-cache/**",
      "**/.performance-temp/**"
    ]
  }
  };
});
