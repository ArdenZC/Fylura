import { create } from "zustand";
import { cacheWallpaper, cachedWallpaper, discardWallpaper } from "./wallpaperCache";

// Keep a bounded, re-encoded local copy. No path, metadata, or executable SVG input.
export const photoKey = "zc-wallpaper-jpeg-v1";
const maxLength = 1_200_000;
export const maxPhotoBytes = 100 * 1024 * 1024;
export const maxPhotoPixels = 64_000_000;
type Photo = { resolution: string; url: string; tint: string; busy: boolean; failed: boolean };
export const usePhoto = create<Photo>(() => ({ resolution: "", url: "", tint: "", busy: false, failed: false }));

function install(data: string) {
  if (data.length > maxLength || !/^[a-zA-Z0-9+/]+=*$/.test(data)) throw Error("Invalid image");
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  if (bytes[0] !== 255 || bytes[1] !== 216) throw Error("Invalid JPEG");
  return URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
}

function replace(url: string, tint: string, resolution = "") {
  const old = usePhoto.getState().url;
  usePhoto.setState({ url, tint, resolution, failed: false });
  if (old) URL.revokeObjectURL(old);
}

function currentKey(): string | undefined {
  try {
    const key = JSON.parse(localStorage.getItem(photoKey) ?? "null")?.key;
    return typeof key === "string" ? key : undefined;
  } catch { return undefined; }
}

export async function restorePhoto(refresh = false) {
  if (!refresh && usePhoto.getState().url) return;
  try {
    const raw = localStorage.getItem(photoKey);
    if (!raw) return replace("", "");
    const { data, tint, key, resolution } = JSON.parse(raw);
    if (!/^#[0-9a-f]{6}$/i.test(tint)) throw Error("Invalid tint");
    const size = /^\d+ × \d+$/.test(resolution) ? resolution : "";
    replace(install(data), tint, key ? "" : size);
    if (typeof key === "string") {
      try {
        const blob = await cachedWallpaper(key);
        if (currentKey() === key) replace(URL.createObjectURL(blob), tint, size);
      } catch {
        if (currentKey() === key) usePhoto.setState({ failed: true });
      }
    }
  } catch {
    replace("", "");
    usePhoto.setState({ failed: true });
  }
}

export async function removePhoto() {
  const key = currentKey();
  try {
    if (key) await discardWallpaper(key);
    if (key !== currentKey()) return false;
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

export function displaySize(width: number, height: number) {
  const scale = Math.min(1, 8192 / Math.max(width, height), Math.sqrt(36_000_000 / (width * height)));
  return { width: Math.max(1, Math.floor(width * scale)), height: Math.max(1, Math.floor(height * scale)) };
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
    const size = displaySize(width, height);
    if ((size.width < width || size.height < height) && typeof createImageBitmap === "function") {
      bitmap = await createImageBitmap(file, {
        resizeWidth: size.width, resizeHeight: size.height, resizeQuality: "high"
      }).catch(() => undefined);
    }
    if (!bitmap) await image.decode();
    canvas.width = size.width;
    canvas.height = size.height;
    ctx.fillStyle = "#dde8fa";
    ctx.fillRect(0, 0, size.width, size.height);
    ctx.drawImage(bitmap ?? image, 0, 0, size.width, size.height);
    bitmap?.close();
    bitmap = undefined;
    image.removeAttribute("src");
    const tint = sampleTint(canvas);
    const blob = await encode(canvas, .92);
    if (!tint || !blob || blob.type !== "image/jpeg") return false;
    const resolution = size.width + " × " + size.height;
    let copy = blob;
    if (blob.size > maxLength * .75) {
      // A small inline preview keeps startup and older clients functional.
      const preview = document.createElement("canvas");
      const ratio = Math.min(1, 800 / Math.max(size.width, size.height));
      preview.width = Math.max(1, Math.round(size.width * ratio));
      preview.height = Math.max(1, Math.round(size.height * ratio));
      const small = preview.getContext("2d");
      if (!small) return false;
      small.drawImage(canvas, 0, 0, preview.width, preview.height);
      const jpeg = await encode(preview, .78);
      if (!jpeg) return false;
      copy = jpeg;
    }
    canvas.width = canvas.height = 0;
    const data = await readCopy(copy);
    if (!data || data.length > maxLength) return false;
    const key = copy === blob ? undefined : await cacheWallpaper(blob);
    const oldKey = currentKey();
    try {
      localStorage.setItem(photoKey, JSON.stringify({ data, tint, key, resolution }));
    } catch {
      if (key) await discardWallpaper(key);
      return false;
    }
    replace(URL.createObjectURL(blob), tint, resolution);
    if (oldKey) await discardWallpaper(oldKey).catch(() => usePhoto.setState({ failed: true }));
    return true;
  } catch { return false; }
  finally {
    bitmap?.close();
    canvas.width = canvas.height = 0;
    if (source) URL.revokeObjectURL(source);
    usePhoto.setState({ busy: false });
  }
}
