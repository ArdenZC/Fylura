import { useEffect, useLayoutEffect, useMemo, useState } from "react";
import { parseSlideAsset, parseWordAsset, type OfficePartResult } from "../../../../api/previewOfficeWire";
import type { AssetSource } from "./parts";

// Both pictures and layouts borrow the archive reader. Serialize them for a
// single preview, skipping superseded navigation before it reaches the backend.
function reader(source: AssetSource, parse: typeof parseSlideAsset) {
  const { request, ...identity } = source;
  const pages = new Map<string, OfficePartResult>();
  let tail = Promise.resolve();
  function schedule<T>(job: () => Promise<T>) {
    const result = tail.then(job);
    tail = result.then(() => undefined, () => undefined);
    return result;
  }
  // Queue the entire load so it can recheck visibility after a layout read.
  const pictures: AssetSource = { ...identity, request, schedulePicture: schedule };
  return {
    pages,
    pictures,
    read(token: string, live: () => boolean, background = false) {
      return schedule(async () => {
        if (!live()) return;
        const cached = pages.get(token);
        if (cached) return cached;
        if (!request) throw new Error("preview_asset_unavailable");
        const data = await request({ ...identity, assetToken: token });
        if (!live()) return;
        const part = parse(data.mediaType, data.bytes);
        // Measuring a document must not evict the active page from the navigation cache.
        if (background) return part;
        // Retain only a few validated parts in addition to the opening one.
        if (pages.size >= 4) pages.delete(pages.keys().next().value!);
        pages.set(token, part);
        return part;
      });
    },
  };
}

export function useOfficePart(
  format: "pptx" | "docx" | "xlsx",
  tokens: string[] | undefined,
  index: number,
  assets?: AssetSource
) {
  const { request, previewId, requestId, sourceVersion } = assets ?? {};
  const paged = !!tokens;
  const session = useMemo(
    () => paged && previewId && requestId && sourceVersion
      ? reader({ request, previewId, requestId, sourceVersion }, format === "docx" ? parseWordAsset : parseSlideAsset)
      : undefined,
    [format, paged, request, previewId, requestId, sourceVersion]
  );
  const token = index > 0 ? tokens?.[index] : undefined;
  const [attempt, setAttempt] = useState(0);
  const key = useMemo(() => ({ session, token, attempt }), [session, token, attempt]);
  const [result, setResult] = useState<{ key: typeof key; part?: OfficePartResult }>();
  const cached = token && session ? session.pages.get(token) : undefined;
  useEffect(() => {
    if (!session || !token || cached) return;
    let live = true;
    session.read(token, () => live).then(
      (part) => { if (live) setResult({ key, part }); },
      () => { if (live) setResult({ key }); }
    );
    return () => { live = false; };
  }, [key, session, token, cached]);
  const part = cached ?? (result?.key === key ? result.part : undefined);
  const pending = !!token && !part && !!session && result?.key !== key;
  const failed = !!token && !pending && !part;
  // Keep the prior page visible until the next one is ready. Hold only the last
  // committed frame from this session, never the result of an obsolete read.
  const [last, setLast] = useState<{ session: typeof session; index: number; part?: OfficePartResult }>();
  const [delayed, setDelayed] = useState(false);
  useLayoutEffect(() => {
    if (pending) {
      const timer = window.setTimeout(() => setDelayed(true), 200);
      return () => window.clearTimeout(timer);
    }
    setDelayed(false);
    setLast(session && !failed ? { session, index, part } : undefined);
  }, [session, index, part, pending, failed]);
  const held = pending && last?.session === session ? last : undefined;
  return {
    part: held ? held.part : part,
    displayed: held?.index ?? index,
    holding: !!held,
    showProgress: !!held && delayed,
    pending,
    failed,
    retry: () => setAttempt((value) => value + 1),
    assets: session?.pictures ?? assets,
    read: session?.read,
  };
}
