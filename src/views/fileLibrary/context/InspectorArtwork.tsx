import { useState, type ReactNode } from "react";
import { Film, Image, Music } from "lucide-react";
import { useAppearance } from "../../../appearance/preferences";
import { sampleTint } from "../../../appearance/wallpaper";
import type { FileWorkspaceController } from "../../../fileWorkspace";
import { useOptionalFileLibraryExperience } from "../FileLibraryExperienceProvider";
import { useEntryThumbnail } from "../list/SharedFileGrid";
import type { BrowsePresentationEntry } from "../presentation/contracts";
import { fileKindToken } from "../presentation/fileKind";
import { usePane } from "../workbench/PaneContext";

export function InspectorArtwork({ entry, available, fallback }: {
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

  if (!controller || !available || !visible || entry.entryKind !== "file") return <Image size={46} />;
  const key = JSON.stringify([entry.entryRef.browseSessionId, entry.entryRef.entryId, entry.materialization]);
  return <ImageArtwork key={key} controller={controller} entry={entry} />;
}

function ImageArtwork({ controller, entry }: {
  controller: FileWorkspaceController;
  entry: BrowsePresentationEntry;
}) {
  const { thumbnail, setThumbnail, settledImageUrlRef } = useEntryThumbnail(controller, entry, "large");
  const auto = useAppearance(s => s.value.tint === "auto");
  const [tint, setTint] = useState("");
  if (thumbnail.kind !== "ready") return <Image size={46} />;

  return <div className="ap-image-art" style={{ backgroundColor: auto && tint ? tint : undefined }}>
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
  </div>;
}
