import { useState, type ReactNode } from "react";
import { Film, Image, Music } from "lucide-react";
import { useAppearance } from "../../../appearance/preferences";
import { sampleTint } from "../../../appearance/wallpaper";
import type { Translator } from "../../../types/ui";
import type { FileWorkspaceController } from "../../../fileWorkspace";
import { useOptionalFileLibraryExperience } from "../FileLibraryExperienceProvider";
import { canRequestThumbnail, useEntryThumbnail } from "../list/SharedFileGrid";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { fileKindToken } from "../presentation/fileKind";
import { usePane } from "../workbench/PaneContext";

export function InspectorArtwork({ entry, available, fallback, t }: {
  t: Translator;
  entry: BrowsePresentationEntry;
  available: boolean;
  fallback: ReactNode;
}) {
  const liquid = useAppearance(s => s.value.style === "liquid");
  const controller = useOptionalFileLibraryExperience()?.controller.workspace;
  const visible = usePane()?.visible ?? true;
  if (!liquid) return fallback;

  const kind = fileKindToken(entry, entry.entryKind === "directory");
  if (kind === "audio") return <div className="ap-audio-cover"><Music size={40} /></div>;
  if (kind === "video") return <Film size={46} />;
  if (kind !== "img") return fallback;

  if (!controller || !available || !visible || !canRequestThumbnail(entry)) return <Image size={46} />;
  const key = JSON.stringify([entry.entryRef.browseSessionId, entry.entryRef.entryId, entry.materialization]);
  return <ImageToggle key={key} controller={controller} entry={entry} t={t} />;
}

interface ImageProps {
  t: Translator;
  controller: FileWorkspaceController;
  entry: BrowsePresentationEntry;
}

// Opening the information panel alone is a metadata-only action.
function ImageToggle(props: ImageProps) {
  const [requested, setRequested] = useState(false);
  const label = props.t(requested ? "hideInspectorThumbnail" : "showInspectorThumbnail");
  return <button type="button" className="ap-image-toggle" aria-label={label} title={label}
    onClick={() => setRequested(!requested)}>
    {requested ? <ImageArtwork {...props} /> : <>
      <Image size={38} aria-hidden="true" />
      <span>{label}</span>
    </>}
  </button>;
}

function ImageArtwork({ controller, entry, t }: ImageProps) {
  const { thumbnail, setThumbnail, settledImageUrlRef } = useEntryThumbnail(controller, entry, "large");
  const auto = useAppearance(s => s.value.tint === "auto");
  const [tint, setTint] = useState("");
  if (thumbnail.kind !== "ready") return <>
    <Image size={38} aria-hidden="true" />
    <span role="status">{t(thumbnail.kind === "unavailable" ? "fileLibraryThumbnailUnavailable" : "fileLibraryThumbnailLoading")}</span>
  </>;

  return <span className="ap-image-art" style={{ backgroundColor: auto && tint ? tint : undefined }}>
    <img src={thumbnail.url} alt="" onLoad={event => {
      settledImageUrlRef.current = thumbnail.url;
      try {
        setTint(sampleTint(event.currentTarget));
      } catch {
        // Tint is optional. Keep the decoded thumbnail if canvas sampling fails.
        setTint("");
      }
    }} onError={() => {
      settledImageUrlRef.current = thumbnail.url;
      setThumbnail({ kind: "unavailable" });
    }} />
  </span>;
}
