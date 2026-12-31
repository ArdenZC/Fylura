import {
  createContext,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type {
  OfficeLayout,
  OfficeNode as N,
  PreviewAssetArtifact,
  PreviewAssetRequest,
} from "../../../../types/fileWorkspace";
import { GraphicText } from "./graphicText";
import { VectorPicture } from "./VectorPicture";
import { SlidePictures } from "./slidePictures";
const SlideAssets = createContext<{ slides?: SlidePictures; paused?: boolean }>({});
export type AssetSource = Omit<PreviewAssetRequest, "assetToken"> & {
  request?: (request: PreviewAssetRequest) => Promise<PreviewAssetArtifact>;
  schedulePicture?: (load: () => Promise<void>) => Promise<void>;
};
const Assets = createContext<ReadonlyMap<string, string | null>>(new Map());

// Ordinary byte assets expire in 30 seconds. Slide selectors instead
// resolve through the live document, including after a long reading pause.
export function OfficeAssets({
  value,
  layout,
  pauseSlides,
  children,
}: {
  value?: AssetSource;
  layout?: OfficeLayout;
  pauseSlides?: boolean;
  children: ReactNode;
}) {
  const { request, previewId, requestId, sourceVersion, schedulePicture } = value ?? {};
  const slides = useMemo(
    () =>
      request && previewId && requestId && sourceVersion
        ? new SlidePictures({ request, previewId, requestId, sourceVersion, schedulePicture })
        : undefined,
    [request, previewId, requestId, sourceVersion, schedulePicture]
  );
  const slideAssets = useMemo(() => ({ slides, paused: pauseSlides }), [slides, pauseSlides]);
  useEffect(() => () => slides?.clear(), [slides]);
  const assets = useMemo(() => {
    const assets = new Map<string, string>();
    // Validated paged replies use only slide selectors and inline vectors.
    // Their visible Picture components subscribe individually below.
    if (!layout || layout.slideTokens || layout.wordTokens || schedulePicture) return assets;
    for (const page of [...layout.pages, ...layout.styles]) {
      for (const { a } of all(page, "blip")) {
        if (
          a?.token &&
          !a.token.startsWith("preview-asset-slide-") &&
          (a.mime === "image/png" || a.mime === "image/jpeg")
        )
          assets.set(a.token, a.mime);
      }
    }
    return assets;
  }, [layout, schedulePicture]);
  const images = useDocumentPictures(value, assets);
  return (
    <SlideAssets.Provider value={slideAssets}>
      <Assets.Provider value={images}>{children}</Assets.Provider>
    </SlideAssets.Provider>
  );
}
export function child(n: N | undefined, k: string) {
  return n?.c?.find((v) => v.k === k);
}
export function all(n: N | undefined, k: string): N[] {
  // Office trees are depth-bounded at the wire. Accumulate into one array
  // instead of allocating an empty array for every leaf of every slide.
  const result: N[] = [];
  function visit(node: N) {
    if (!node.c) return;
    for (const item of node.c) {
      if (item.k === k) result.push(item);
      else visit(item);
    }
  }
  if (n) visit(n);
  return result;
}
export function first(n: N | undefined, k: string): N | undefined {
  if (!n?.c) return;
  for (const item of n.c) {
    const match = item.k === k ? item : first(item, k);
    if (match) return match;
  }
}
export function num(s: string | undefined, fallback = 0, min = 0, max = 1e9) {
  return s && Number.isFinite(+s) ? Math.min(max, Math.max(min, +s)) : fallback;
}
export function ink(s?: string) {
  return s && /^(?:[a-f\d]{2})?[a-f\d]{6}$/i.test(s) ? "#" + s.slice(-6) : undefined;
}
export function hasPicture(node?: N) {
  const blip = child(node, "blip");
  return !!(blip?.a?.token || child(blip, "vector"));
}

export function Picture({ node }: { node: N }) {
  const assets = useContext(Assets);
  const unavailable = useContext(GraphicText)("previewOfficePictureUnavailable");
  const blip = node.k === "blip" ? node : first(node, "blip");
  const token = blip?.a;
  const vector = child(blip, "vector");
  const opacity = num(child(blip, "alphaModFix")?.a?.amt, 100000, 0, 100000) / 100000;
  const { slides, paused } = useContext(SlideAssets);
  const selector = token?.token?.startsWith("preview-asset-slide-") ? token.token : undefined;
  const [loaded, setLoaded] = useState<{ selector: string; source: SlidePictures; url: string | null }>();
  const url = selector
    ? loaded?.selector === selector && loaded.source === slides
      ? loaded.url
      : undefined
    : token?.token
      ? assets.get(token.token)
      : null;
  const [failed, setFailed] = useState<string>();
  const ref = useRef<HTMLSpanElement>(null);
  const [near, setNear] = useState(false);
  useEffect(() => {
    if (!ref.current || typeof IntersectionObserver === "undefined") {
      setNear(true);
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          setNear(true);
          observer.disconnect();
        }
      },
      { rootMargin: "480px" }
    );
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, []);
  // A held slide keeps its painted URLs but releases interest in pending reads
  // at commit time. Returning to that slide restores its subscriptions.
  useLayoutEffect(() => {
    if (paused || !near || !selector || !token?.mime || !slides) return;
    return slides.watch(selector, token.mime, (url) => setLoaded({ selector, source: slides, url }));
  }, [paused, near, selector, token?.mime, slides]);
  const crop = first(node, "srcRect")?.a;
  const offset = (key: string) => num(crop?.[key], 0, -1000000, 99000) / 1000;
  const w = Math.max(1, 100 - offset("l") - offset("r")),
    h = Math.max(1, 100 - offset("t") - offset("b"));
  const placement = {
    opacity,
    width: 10000 / w + "%",
    height: 10000 / h + "%",
    left: (-100 * offset("l")) / w + "%",
    top: (-100 * offset("t")) / h + "%",
  };
  return (
    <span ref={ref} className="zc-office-picture">
      {vector?.a ? (
        near && <VectorPicture vector={vector} style={placement} />
      ) : url === null || (url && failed === url) ? (
        <span role="img" aria-label={unavailable} title={unavailable}>▧</span>
      ) : (
        near &&
        url && <img draggable={false} alt="" onError={() => setFailed(url)} src={url} style={placement} />
      )}
    </span>
  );
}

export function Paper({ width, height, children }: { width: number; height?: number; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  // A slide has fixed dimensions. Measure the empty frame first so its
  // shapes and text are laid out at the target zoom on their first paint.
  // Word flows must be available immediately for pagination.
  const [scale, setScale] = useState(height && typeof window !== "undefined" ? null : 1);
  useLayoutEffect(() => {
    const parent = box.current?.closest<HTMLElement>(".zc-office-page");
    if (!parent) {
      setScale(1);
      return;
    }
    const resize = () =>
      setScale(
        Math.max(
          0.08,
          Math.min(
            height ? 3 : 1,
            (parent.clientWidth - 10) / width,
            height ? (parent.clientHeight - 10) / height : 1
          )
        )
      );
    resize();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(resize);
    observer.observe(parent);
    return () => observer.disconnect();
  }, [width, height]);
  return (
    <div ref={box} className="zc-paper-fit" style={{ width, zoom: scale ?? 1 }}>
      {scale !== null && children}
    </div>
  );
}

export function useDocumentPictures(value: AssetSource | undefined, assets: ReadonlyMap<string, string>) {
  const { request, previewId, requestId, sourceVersion } = value ?? {};
  const [images, setImages] = useState<ReadonlyMap<string, string | null>>(() => new Map());
  useEffect(() => {
    if (!request || !previewId || !requestId || !sourceVersion) return;
    if (!assets.size) return;
    const urls = new Map<string, string | null>();
    const pending = assets.entries();
    let live = true;
    const consume = async () => {
      for (const [assetToken, mime] of pending) {
        if (!live) return;
        try {
          const asset = await request({ previewId, requestId, sourceVersion, assetToken });
          if (!live) return;
          if (asset.mediaType !== mime) throw new Error("preview_office_media_mismatch");
          urls.set(assetToken, URL.createObjectURL(new Blob([Uint8Array.from(asset.bytes)], { type: mime })));
        } catch {
          if (!live) return;
          urls.set(assetToken, null);
        }
        setImages(new Map(urls));
      }
    };
    // Limit concurrent binary responses while prioritizing the opening page.
    void consume();
    void consume();
    return () => {
      live = false;
      for (const url of urls.values()) if (url) URL.revokeObjectURL(url);
    };
  }, [assets, request, previewId, requestId, sourceVersion]);
  return images;
}
