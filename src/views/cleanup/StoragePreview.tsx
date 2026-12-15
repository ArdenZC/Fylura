import { useEffect, useRef, useState } from "react";
import { useChromeContext } from "../../contexts/AppContexts";
import { FileWorkspaceController } from "../../fileWorkspace";
import type { StorageRankedEntry } from "../../types/domain";
import { adaptBrowseEntry, adaptBrowsePageCollection } from "../fileLibrary/presentation/adapters";
import { PreviewExperienceProvider, usePreviewExperience } from "../fileLibrary/preview/PreviewExperienceProvider";
import { previewSourceFromEntry } from "../fileLibrary/preview/previewSource";
import { ZenFloatingQuickPreview } from "../fileLibrary/preview/ZenFloatingQuickPreview";
import { ZenPinnedPreview } from "../fileLibrary/preview/ZenPinnedPreview";
import { Button } from "../shared/ui";

type Props = {
  file: StorageRankedEntry;
  trigger: HTMLElement;
  loading: string;
  cancel: string;
  onEnd: (error: boolean) => void;
};

export default function StoragePreview(props: Props) {
  const [workspace] = useState(() => new FileWorkspaceController());
  const pending = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    if (pending.current !== null) clearTimeout(pending.current);
    return () => { pending.current = setTimeout(() => void workspace.dispose(), 0); };
  }, [workspace]);
  return <PreviewExperienceProvider workspace={workspace} prepareOpen={() => undefined}>
    <ResolvePreview {...props} workspace={workspace} />
    <ZenFloatingQuickPreview />
    <ZenPinnedPreview />
  </PreviewExperienceProvider>;
}

function ResolvePreview({ file, trigger, loading, cancel, onEnd, workspace }: Props & { workspace: FileWorkspaceController }) {
  const { platform } = useChromeContext();
  const { controller, state } = usePreviewExperience();
  const end = useRef(onEnd);
  end.current = onEnd;
  const opened = useRef(false);
  useEffect(() => {
    let active = true;
    // A path from the report is only a routing hint. Re-admit the directory
    // and resolve a current backend Browse ref before creating the preview.
    async function resolve() {
      const session = await workspace.openBrowse({
        platform: platform === "darwin" ? "macos" : "windows", routingHint: file.parent
      }, () => active);
      if (!session || !active) return false;
      let page = await workspace.startEnumeration(session.rootPathRef, crypto.randomUUID(), 128, { text: file.name, entryKind: "file" });
      while (active && page) {
        const entry = page.entries.find(item => item.kind === "file" && item.name === file.name);
        if (entry) {
          if (entry.size !== undefined && entry.size !== file.bytes) return false;
          const source = previewSourceFromEntry(adaptBrowseEntry(entry), adaptBrowsePageCollection(page));
          opened.current = controller.open(source, trigger);
          return opened.current;
        }
        if (!page.nextCursor) break;
        page = await workspace.nextPage(128);
      }
      return false;
    }
    void resolve().then(ok => { if (!ok && active) end.current(true); }, () => { if (active) end.current(true); });
    return () => { active = false; };
  }, [controller, file, platform, trigger, workspace]);
  useEffect(() => {
    if (opened.current && !state.visible) end.current(false);
  }, [state.visible]);
  return state.visible ? null : <div className="flex items-center gap-2 text-xs" role="status">
    {loading}<Button variant="ghost" size="compact" onClick={() => onEnd(false)}>{cancel}</Button>
  </div>;
}
