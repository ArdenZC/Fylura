import "./styles.css";
import { preload } from "react-dom";
import { wallpaperName } from "./appearance/AppearanceLayer";
import { useAppearance } from "./appearance/preferences";
import { AppRuntimeProviders } from "./components/AppRuntimeProviders";
import { AppShell } from "./components/AppShell";
import { DatabaseBootstrapper } from "./components/DatabaseBootstrapper";

// Start the selected SVG alongside bootstrap so the first frame paints it
// with the shell. The search entry and user photos never use this hint.
const wallpapers = import.meta.glob<string>("./appearance/wallpapers/*.svg", {
  eager: true, query: "?no-inline", import: "default"
});
function preloadShellWallpaper() {
  const appearance = useAppearance.getState().value;
  if (appearance.style !== "liquid") return;
  const name = wallpaperName(appearance, document.documentElement.classList.contains("dark"));
  const href = wallpapers[`./appearance/wallpapers/${name}.svg`];
  if (href) preload(href, { as: "image" });
}
preloadShellWallpaper();

export function App() {
  return (
    <DatabaseBootstrapper>
      <AppRuntimeProviders>
        <AppShell />
      </AppRuntimeProviders>
    </DatabaseBootstrapper>
  );
}
