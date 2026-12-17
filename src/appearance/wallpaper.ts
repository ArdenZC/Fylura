import { create } from "zustand";

// Keep a bounded, re-encoded local copy. No path, metadata, or executable SVG input.
export const photoKey = "zc-wallpaper-jpeg-v1";
const maxLength = 1_200_000;
type Photo = { url: string; tint: string; busy: boolean; failed: boolean };
export const usePhoto = create<Photo>(() => ({ url: "", tint: "", busy: false, failed: false }));

function install(data: string) {
  if (data.length > maxLength || !/^[a-zA-Z0-9+/]+=*$/.test(data)) throw Error("Invalid image");
  const bytes = Uint8Array.from(atob(data), c => c.charCodeAt(0));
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

export async function importPhoto(file: File) {
  if (usePhoto.getState().busy) return false;
  usePhoto.setState({ busy: true, failed: false });
  let source = "";
  try {
    if (!/^image\/(png|jpeg|webp|avif)$/.test(file.type) || file.size > 24 * 1024 * 1024) return false;
    source = URL.createObjectURL(file);
    const image = new Image();
    image.src = source;
    await image.decode();
    const width = image.naturalWidth, height = image.naturalHeight;
    if (!width || !height || width * height > 48_000_000) return false;
    const canvas = document.createElement("canvas");
    const ctx = canvas.getContext("2d");
    if (!ctx) return false;
    for (const edge of [2560, 1920, 1280]) {
      const scale = Math.min(1, edge / Math.max(width, height));
      canvas.width = Math.max(1, Math.round(width * scale));
      canvas.height = Math.max(1, Math.round(height * scale));
      ctx.fillStyle = "#dde8fa";
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
      const data = canvas.toDataURL("image/jpeg", 0.85).split(",")[1];
      if (data.length > maxLength) continue;
      const tint = sampleTint(canvas);
      const url = install(data);
      try { localStorage.setItem(photoKey, JSON.stringify({ data, tint })); }
      catch { URL.revokeObjectURL(url); return false; }
      replace(url, tint);
      return true;
    }
    return false;
  } catch { return false; }
  finally {
    if (source) URL.revokeObjectURL(source);
    usePhoto.setState({ busy: false });
  }
}
