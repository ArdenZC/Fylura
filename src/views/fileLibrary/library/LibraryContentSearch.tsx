import { useRef, useState } from "react";
import { FolderSearch } from "lucide-react";
import { useI18nContext, useNavigationContext } from "../../../contexts/AppContexts";
import { buttonSubtle, cn } from "../../../utils/tw";
import { SideSheet } from "../../shared/ui";
import { ContentSearchPanel } from "../../vault/components/ContentSearchPanel";
import { usePane } from "../workbench/PaneContext";
import { usePreviewExperience } from "../preview/PreviewExperienceProvider";
import { previewSourceFromEntry } from "../preview/previewSource";
import { adaptLibrarySummary } from "../presentation/adapters";
import type { useLibrarySourceOwner } from "./librarySourceOwner";

export function LibraryContentSearch({ source, scopeText }: {
  source: ReturnType<typeof useLibrarySourceOwner>;
  scopeText: string;
}) {
  const pane = usePane();
  const { t } = useI18nContext();
  const { onError } = useNavigationContext();
  const { controller: previewController } = usePreviewExperience();
  const [searchContent, setSearchContent] = useState(false);
  const searchTrigger = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={searchTrigger} className={cn(buttonSubtle, "min-h-8 px-2 text-xs")} disabled={source.snapshotRevision === null} onClick={() => setSearchContent(true)}>
        <FolderSearch size={14} />{t("contentSearchTitle")}
      </button>
      {searchContent && (pane?.visible ?? true) && source.snapshotRevision !== null ? (
        <SideSheet open title={t("contentSearchTitle")} description={scopeText} closeLabel={t("close")}
          modalId="library-content-search" restoreFocus={() => searchTrigger.current} onClose={() => setSearchContent(false)}>
          <ContentSearchPanel key={JSON.stringify([source.querySpec.scope, source.snapshotRevision])} scope={source.querySpec.scope}
            expectedLibraryRevision={source.snapshotRevision} t={t} onPreview={(file) => {
              const entry = adaptLibrarySummary({ ...file, displayDirectory: file.directory, tagCount: file.tags.length });
              const target = previewSourceFromEntry(entry, source.collection);
              if (target && previewController.open(target, searchTrigger.current)) setSearchContent(false);
              else onError(t("contentSearchFailed"));
            }} />
        </SideSheet>
      ) : null}
    </>
  );
}
