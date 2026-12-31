import { ContextPanelPresentationProvider } from "../src/views/fileLibrary/context/contextPanelPresentation";
import { ZenFloatingQuickPreview } from "../src/views/fileLibrary/preview/ZenFloatingQuickPreview";
import { useEffect, useMemo, useState } from "react";
import { FileLibraryCommandBarSurfaceProvider, type FileLibraryCommandBarSurface } from "../src/views/fileLibrary/fileLibraryCommandBarSurface";
import { SettingsProvider, type SettingsContextValue } from "../src/contexts/AppContexts";
import { FileLibraryExperienceProvider, useFileLibraryExperience } from "../src/views/fileLibrary/FileLibraryExperienceProvider";
import { PreviewExperienceProvider } from "../src/views/fileLibrary/preview/PreviewExperienceProvider";
import { LibraryMode } from "../src/views/fileLibrary/library/LibraryMode";

function WithPreview() {
  const { controller } = useFileLibraryExperience();
  useEffect(() => { controller.setContextOpen(true); }, [controller]);
  const [bar, setBar] = useState<FileLibraryCommandBarSurface | null>(null);
  const value = useMemo(() => ({ registerSurface: setBar, clearSurface: () => setBar(null) }), []);
  return <FileLibraryCommandBarSurfaceProvider value={value}>
    {bar?.search}{bar?.actions}
    <PreviewExperienceProvider workspace={controller.workspace} prepareOpen={() => {}}><ContextPanelPresentationProvider layout="large"><LibraryMode /></ContextPanelPresentationProvider><ZenFloatingQuickPreview /></PreviewExperienceProvider>
  </FileLibraryCommandBarSurfaceProvider>;
}

export function ManagedLibraryFixture() {
  return <SettingsProvider value={{ settings: {} } as SettingsContextValue}><FileLibraryExperienceProvider active><WithPreview /></FileLibraryExperienceProvider></SettingsProvider>;
}
