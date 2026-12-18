import { create } from "zustand";

// Keep a bounded, re-encoded local copy. No path, metadata, or executable SVG input.
export const photoKey = "zc-wallpaper-jpeg-v1";
const maxLength = 1_200_000;
export const maxPhotoBytes = 100 * 1024 * 1024;
export const maxPhotoPixels = 64_000_000;
type Photo = { url: string; tint: string; busy: boolean; failed: boolean };
export const usePhoto = create<Photo>(() => ({ url: "", tint: "", busy: false, failed: false }));

function install(data: string) {
  if (data.length > maxLength || !/^[a-zA-Z0-9+/]+=*$/.test(data)) throw Error("Invalid image");
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  if (bytes[0] !== 255 || bytes[1] !== 216) throw Error("Invalid JPEG");
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
}

function replace(url: string, tint: string) {
  const old = usePhoto.getState().url;
  usePhoto.setState({ url, tint, failed: false });
  if (old) URL.revokeObjectURL(old);
}

export function restorePhoto(refresh = false) {
  if (!refresh && usePhoto.getState().url) return;
  try {
    const raw = localStorage.getItem(photoKey);
    if (!raw) return replace("", "");
    const { data, tint } = JSON.parse(raw);
    if (!/^#[0-9a-f]{6}$/i.test(tint)) throw Error("Invalid tint");
    replace(install(data), tint);
  } catch {
    replace("", "");
    usePhoto.setState({ failed: true });
  }
}

export function removePhoto() {
  try {
    localStorage.removeItem(photoKey);
    replace("", "");
    return true;
  } catch {
    usePhoto.setState({ failed: true });
    return false;
  }
}

/** Approximate risk from the sampled background, never a text contrast measurement. */
export function readabilityBoost(tint: string, dark: boolean) {
  if (!/^#[a-f0-9]{6}$/i.test(tint)) return 0.14;
  const channels = [1, 3, 5].map(i => parseInt(tint.slice(i, i + 2), 16) / 255);
  const brightness = channels[0] * .213 + channels[1] * .715 + channels[2] * .072;
  return .08 + .22 * (dark ? brightness : 1 - brightness);
}

export function sampleTint(image: CanvasImageSource) {
  const c = document.createElement("canvas");
  c.width = c.height = 32;
  const ctx = c.getContext("2d");
  if (!ctx) return "";
  ctx.drawImage(image, 0, 0, 32, 32);
  const pixels = ctx.getImageData(0, 0, 32, 32).data;
  return "#" + [0, 1, 2].map(channel => {
    let sum = 0;
    for (let i = channel; i < pixels.length; i += 4) sum += pixels[i];
    return Math.round(sum / 1024).toString(16).padStart(2, "0");
  }).join("");
}

function encode(canvas: HTMLCanvasElement, quality: number) {
  return new Promise<Blob | null>(resolve => canvas.toBlob(resolve, "image/jpeg", quality));
}

function readCopy(blob: Blob) {
  return new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = reader.onabort = () => reject(reader.error);
    reader.onload = () => resolve(String(reader.result).split(",")[1]);
    reader.readAsDataURL(blob);
  });
}

export function validPhotoSize(width: number, height: number) {
  return width > 0 && height > 0 && width * height <= maxPhotoPixels;
}

export async function importPhoto(file: File) {
  if (usePhoto.getState().busy || !file.size || file.size > maxPhotoBytes ||
      !/^image\/(png|jpeg|webp|avif)$/.test(file.type)) return false;
  usePhoto.setState({ busy: true, failed: false });
  const image = new Image();
  const canvas = document.createElement("canvas");
  let source = "";
  let bitmap: ImageBitmap | undefined;
  try {
    source = URL.createObjectURL(file);
    image.decoding = "async";
    // Request dimensions before explicitly decoding or allocating a pixel buffer.
    await new Promise<void>((resolve, reject) => {
      image.onload = () => resolve();
      image.onerror = () => reject(new Error("Invalid wallpaper"));
      image.src = source;
    });
    const width = image.naturalWidth, height = image.naturalHeight;
    if (!validPhotoSize(width, height)) return false;
    const ctx = canvas.getContext("2d", { alpha: false });
    if (!ctx) return false;
    const scale = Math.min(1, 3840 / Math.max(width, height));
    if (scale < 1 && typeof createImageBitmap === "function") {
      bitmap = await createImageBitmap(file, {
        resizeWidth: Math.max(1, Math.round(width * scale)),
        resizeHeight: Math.max(1, Math.round(height * scale)),
        resizeQuality: "high"
      }).catch(() => undefined);
    }
    if (!bitmap) await image.decode();
    // Only the final bounded JPEG crosses the synchronous storage boundary.
    for (const [edge, quality] of [[3840, .87], [2560, .84], [1920, .8], [1280, .76], [1024, .68]]) {
      const ratio = Math.min(1, edge / Math.max(width, height));
      canvas.width = Math.max(1, Math.round(width * ratio));
      canvas.height = Math.max(1, Math.round(height * ratio));
      ctx.fillStyle = "#dde8fa";
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.drawImage(bitmap ?? image, 0, 0, canvas.width, canvas.height);
      const blob = await encode(canvas, quality);
      if (!blob || blob.type !== "image/jpeg" || blob.size > maxLength * .75) continue;
      const data = await readCopy(blob);
      const tint = sampleTint(canvas);
      if (!tint || !data || data.length > maxLength) return false;
      const url = URL.createObjectURL(blob);
      try { localStorage.setItem(photoKey, JSON.stringify({ data, tint })); }
      catch { URL.revokeObjectURL(url); continue; }
      replace(url, tint);
      return true;
    }
    return false;
  } catch { return false; }
  finally {
    bitmap?.close();
    canvas.width = canvas.height = 0;
    if (source) URL.revokeObjectURL(source);
    usePhoto.setState({ busy: false });
  }
}
