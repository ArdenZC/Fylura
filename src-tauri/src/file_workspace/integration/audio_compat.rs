//! Opt-in compatibility playback for compact sources whose audio the webview
//! cannot decode. Source reads still go through the active ranged asset gate.
use super::FileWorkspaceRuntime;
use crate::file_workspace::{
    preview::BoundedContentReadRequest,
    preview_asset::{PreviewAssetRequest, MAX_PREVIEW_ASSET_BYTES},
};
use crate::scheduler::adapters::PreviewDecoderResourceLeaseAdapter;
use std::{io::Cursor, sync::Arc};
use symphonia::core::{audio::SampleBuffer, errors::Error, io::MediaSourceStream, probe::Hint};

impl FileWorkspaceRuntime {
    pub(super) fn compatible_audio(&self, request: &PreviewAssetRequest) -> Option<Arc<Vec<u8>>> {
        let session = self
            .inner
            .preview_sessions
            .lock()
            .ok()?
            .get(&request.session_id)?
            .clone();
        let (ctx, len, mime) = session.audio_asset_request(request)?;
        let read = |offset_bytes, max_bytes| {
            ctx.ensure_active().ok()?;
            let asset = self
                .inner
                .preview_assets
                .read_range(
                    request,
                    BoundedContentReadRequest {
                        offset_bytes,
                        max_bytes,
                    },
                )
                .ok()?;
            (asset.media_type == mime && asset.bytes.len() == max_bytes as usize)
                .then_some(asset.bytes)
        };
        read(0, 1)?;
        if let Some(cached) = self.inner.preview_assets.pcm(request, None) {
            return Some(cached);
        }
        let admission = PreviewDecoderResourceLeaseAdapter::new(Arc::clone(&self.inner.scheduler));
        let _lease = admission
            .try_acquire(
                ctx.request_id(),
                ctx.session_id(),
                ctx.scheduler_cancellation(),
            )
            .ok()?;
        let mut input = Vec::with_capacity(len as usize);
        while (input.len() as u64) < len {
            let offset = input.len() as u64;
            input.extend(read(offset, (len - offset).min(1024 * 1024) as u32)?);
        }
        let bytes = decode(input, &mime, || ctx.ensure_active().is_ok())?;
        // Check both source identity and publication after decoding.
        read(0, 1)?;
        ctx.ensure_active().ok()?;
        self.inner.preview_assets.pcm(request, Some(bytes))
    }
}

fn decode(data: Vec<u8>, mime: &str, active: impl Fn() -> bool) -> Option<Vec<u8>> {
    let stream = MediaSourceStream::new(Box::new(Cursor::new(data)), Default::default());
    let mut hint = Hint::new();
    hint.mime_type(mime);
    let mut reader = symphonia::default::get_probe()
        .format(&hint, stream, &Default::default(), &Default::default())
        .ok()?
        .format;
    let (id, mut decoder) = reader
        .tracks()
        .iter()
        .filter(|track| {
            track
                .codec_params
                .sample_rate
                .is_none_or(|r| (8000..=192000).contains(&r))
                && track.codec_params.channels.is_none_or(|c| c.count() <= 8)
                && track
                    .codec_params
                    .max_frames_per_packet
                    .is_none_or(|n| n <= 262144)
        })
        .find_map(|track| {
            symphonia::default::get_codecs()
                .make(&track.codec_params, &Default::default())
                .ok()
                .map(|dec| (track.id, dec))
        })?;
    let mut result = vec![0; 44];
    let mut shape = None;
    loop {
        if !active() {
            return None;
        }
        let packet = match reader.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return None,
        };
        if packet.track_id() != id {
            continue;
        }
        let audio = decoder.decode(&packet).ok()?;
        let spec = *audio.spec();
        let rate = spec.rate;
        let channels = spec.channels.count();
        if !(8000..=192000).contains(&rate)
            || !(1..=8).contains(&channels)
            || audio.capacity() > 262144
        {
            return None;
        }
        if shape
            .replace((rate, channels))
            .is_some_and(|s| s != (rate, channels))
        {
            return None;
        }
        let mut samples = SampleBuffer::<i16>::new(audio.capacity() as u64, spec);
        samples.copy_interleaved_ref(audio);
        if result.len() + samples.len() * 2 > MAX_PREVIEW_ASSET_BYTES {
            return None;
        }
        result.extend(samples.samples().iter().flat_map(|v| v.to_le_bytes()));
    }
    let (rate, ch) = shape?;
    let channels = ch as u16;
    let len = u32::try_from(result.len()).ok()?;
    if len <= 44 {
        return None;
    }
    result[..4].copy_from_slice(b"RIFF");
    result[4..8].copy_from_slice(&(len - 8).to_le_bytes());
    result[8..16].copy_from_slice(b"WAVEfmt ");
    result[16..20].copy_from_slice(&16u32.to_le_bytes());
    result[20..22].copy_from_slice(&1u16.to_le_bytes());
    result[22..24].copy_from_slice(&channels.to_le_bytes());
    result[24..28].copy_from_slice(&rate.to_le_bytes());
    result[28..32].copy_from_slice(&(2 * rate * channels as u32).to_le_bytes());
    result[32..34].copy_from_slice(&(2 * channels).to_le_bytes());
    result[34..36].copy_from_slice(&16u16.to_le_bytes());
    result[36..40].copy_from_slice(b"data");
    result[40..44].copy_from_slice(&(len - 44).to_le_bytes());
    Some(result)
}
#[test]
fn invalid_or_cancelled_media_never_yields_a_partial_wave() {
    assert!(decode(b"fLaC".to_vec(), "audio/flac", || true).is_none());
    assert!(decode(vec![0; 64], "audio/wav", || false).is_none());
}
