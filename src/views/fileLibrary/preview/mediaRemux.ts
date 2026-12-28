// Fallback only. No codecs, scripts, file paths or network sources are loaded
// from the container. Repackage compatible tracks without transcoding them.
import {
  BlobSource,
  BufferTarget,
  EncodedPacketSink,
  WEBM,
  EncodedAudioPacketSource,
  EncodedPacket,
  EncodedVideoPacketSource,
  Input,
  MATROSKA,
  MP4,
  QTFF,
  Mp4OutputFormat,
  Output
} from "mediabunny";

const invalid = () => new Error("unsupported_media_tracks");
type Chunk = { name: string; start: number; end: number };

async function avi(blob: Blob, signal: AbortSignal) {
  const data = new Uint8Array(await blob.arrayBuffer());
  signal.throwIfAborted();
  const view = new DataView(data.buffer);
  const word = (offset: number) => view.getUint32(offset, true);
  const four = (offset: number) => String.fromCharCode(...data.subarray(offset, offset + 4));
  if (four(0) !== "RIFF" || four(8) !== "AVI " || word(4) + 8 !== data.length) throw invalid();
  let budget = 60000;
  function* chunks(offset: number, limit: number): Generator<Chunk> {
    while (offset + 8 <= limit) {
      const start = offset + 8,
        end = start + word(offset + 4);
      if (end > limit || --budget < 0) throw invalid();
      const name = four(offset);
      if (name === "LIST" && end < start + 4) throw invalid();
      yield { name, start, end };
      offset = end + (end % 2);
    }
  }
  const lists = Array.from(chunks(12, data.length)).filter((c) => c.name === "LIST");
  const header = lists.find((c) => four(c.start) === "hdrl");
  const movie = lists.find((c) => four(c.start) === "movi");
  if (!header || !movie) throw invalid();
  const tracks = Array.from(chunks(header.start + 4, header.end)).filter(
    (c) => c.name === "LIST" && four(c.start) === "strl"
  );
  if (!tracks.length || tracks.length > 2) throw invalid();
  const target = new BufferTarget();
  const output = new Output({ format: new Mp4OutputFormat(), target });
  let video: EncodedVideoPacketSource | undefined;
  let audio: EncodedAudioPacketSource | undefined;
  let vi = "",
    ai = "",
    frameTime = 0,
    audioTime = 0,
    width = 0,
    height = 0,
    channels = 0,
    hz = 0;
  for (const [index, track] of tracks.entries()) {
    const entries = Array.from(chunks(track.start + 4, track.end));
    const info = entries.find((c) => c.name === "strh"),
      fmt = entries.find((c) => c.name === "strf");
    if (!info || !fmt || info.end - info.start < 48 || fmt.end - fmt.start < 16) throw invalid();
    const seconds = word(info.start + 20) / word(info.start + 24);
    if (!Number.isFinite(seconds) || seconds <= 0 || seconds > 10) throw invalid();
    if (four(info.start) === "vids" && fmt.end - fmt.start >= 40 && !video) {
      if (!/^(H264|X264|AVC1)$/i.test(four(fmt.start + 16))) throw invalid();
      width = word(fmt.start + 4);
      height = word(fmt.start + 8);
      if (!width || !height || width > 8192 || height > 8192) throw invalid();
      frameTime = seconds;
      vi = "0" + index;
      video = new EncodedVideoPacketSource("avc");
      output.addVideoTrack(video);
    } else if (four(info.start) === "auds" && !audio) {
      if (view.getUint16(fmt.start, true) !== 0x55) throw invalid();
      channels = view.getUint16(fmt.start + 2, true);
      hz = word(fmt.start + 4);
      if (!channels || channels > 8 || !hz || hz > 192000) throw invalid();
      audioTime = seconds;
      ai = "0" + index;
      audio = new EncodedAudioPacketSource("mp3");
      output.addAudioTrack(audio);
    } else throw invalid();
  }
  if (!video) throw invalid();
  await output.start();
  let frames = 0,
    samples = 0;
  try {
    for (const part of chunks(movie.start + 4, movie.end)) {
      signal.throwIfAborted();
      if (part.name === "LIST") throw invalid();
      const bytes = data.subarray(part.start, part.end);
      if (!bytes.length) continue;
      if (part.name === vi + "dc" || part.name === vi + "db") {
        const key = bytes.some(
          (v, i) => i >= 3 && (v & 31) === 5 && bytes[i - 3] === 0 && bytes[i - 2] === 0 && bytes[i - 1] === 1
        );
        if (!frames && !key) throw invalid();
        await video.add(
          new EncodedPacket(bytes, key ? "key" : "delta", frames * frameTime, frameTime),
          frames === 0
            ? {
                decoderConfig: { codec: "avc1.640028", codedWidth: width, codedHeight: height }
              }
            : undefined
        );
        frames++;
      } else if (audio && part.name === ai + "wb") {
        await audio.add(
          new EncodedPacket(bytes, "key", samples * audioTime, audioTime),
          samples === 0
            ? {
                decoderConfig: { codec: "mp3", numberOfChannels: channels, sampleRate: hz }
              }
            : undefined
        );
        samples++;
      }
      if ((frames + samples) % 128 === 0) await new Promise((resolve) => setTimeout(resolve, 0));
    }
    if (!frames || (audio && !samples)) throw invalid();
    await output.finalize();
    if (!target.buffer) throw invalid();
    return new Blob([target.buffer], { type: "video/mp4" });
  } catch (e) {
    await output.cancel().catch(() => undefined);
    throw e;
  }
}

// Direct packet transfer avoids depending on WebCodecs encoder support on
// WKWebView. A Vorbis track may use a session-validated PCM replacement.
export async function remux(blob: Blob, signal: AbortSignal, audioFallback?: () => Promise<Uint8Array>) {
  if (blob.size > 16 * 1024 * 1024) throw invalid();
  if (blob.type === "video/x-msvideo") return avi(blob, signal);
  if (!["video/x-matroska", "video/quicktime", "video/webm"].includes(blob.type)) throw invalid();
  const formats = blob.type === "video/quicktime" ? [QTFF, MP4] : [MATROSKA, WEBM];
  const input = new Input({ source: new BlobSource(blob), formats });
  const target = new BufferTarget();
  const output = new Output({ format: new Mp4OutputFormat(), target });
  let started = false;
  try {
    const track = await input.getPrimaryVideoTrack();
    const codec = await track?.getCodec();
    if (!track || !codec || !["avc", "hevc", "vp9", "av1"].includes(codec)) throw invalid();
    const config = await track.getDecoderConfig();
    if (!config || (config.codedWidth ?? 0) > 8192 || (config.codedHeight ?? 0) > 8192) throw invalid();
    const video = new EncodedVideoPacketSource(codec);
    output.addVideoTrack(video, { rotation: await track.getRotation() });
    const sound = await input.getPrimaryAudioTrack();
    let count = 0;
    const check = async () => {
      signal.throwIfAborted();
      if (++count > 60000) throw invalid();
      if (count % 128 === 0) await new Promise((resolve) => setTimeout(resolve, 0));
    };
    let copySound: undefined | (() => Promise<void>);
    if (sound) {
      const type = await sound.getCodec();
      if (!type) throw invalid();
      const pcm = type === "vorbis" || type === "flac";
      const audio = new EncodedAudioPacketSource(pcm ? "pcm-s16" : type);
      output.addAudioTrack(audio);
      if (pcm) {
        const data = await audioFallback?.();
        if (!data) throw invalid();
        const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
        const channels = view.getUint16(22, true),
          rate = view.getUint32(24, true),
          stride = channels * 2;
        if (!channels || channels > 8 || !rate || rate > 192000 || (data.length - 44) % stride !== 0)
          throw invalid();
        copySound = async () => {
          for (let start = 44; start < data.length; start += stride * 2048) {
            await check();
            const bytes = data.subarray(start, start + stride * 2048);
            await audio.add(
              new EncodedPacket(bytes, "key", (start - 44) / stride / rate, bytes.length / stride / rate),
              start === 44
                ? {
                    decoderConfig: { codec: "pcm-s16", sampleRate: rate, numberOfChannels: channels }
                  }
                : undefined
            );
          }
          audio.close();
        };
      } else {
        const config = await sound.getDecoderConfig();
        if (!config) throw invalid();
        copySound = async () => {
          let first = true;
          for await (const packet of new EncodedPacketSink(sound).packets()) {
            await check();
            await audio.add(packet, first ? { decoderConfig: config } : undefined);
            first = false;
          }
          audio.close();
        };
      }
    }
    signal.throwIfAborted();
    await output.start();
    started = true;
    const copyVideo = async () => {
      let first = true;
      for await (const packet of new EncodedPacketSink(track).packets()) {
        await check();
        await video.add(packet, first ? { decoderConfig: config } : undefined);
        first = false;
      }
      if (first) throw invalid();
      video.close();
    };
    await Promise.all([copyVideo(), copySound?.()]);
    signal.throwIfAborted();
    await output.finalize();
    started = false;
    if (!target.buffer) throw invalid();
    return new Blob([target.buffer], { type: "video/mp4" });
  } catch (e) {
    if (started) await output.cancel().catch(() => undefined);
    throw e;
  } finally {
    input.dispose();
  }
}
