//! Player input stays local and revocable. Advertise a container only after
//! inspecting its signature. Whether the tracks decode is a runtime decision.
use super::*;
use crate::file_workspace::preview::AudioTags;
use lofty::{config::ParseOptions, prelude::*, probe::Probe};
pub(crate) const MAX_MEDIA_BYTES: u64 = 128 * 1024 * 1024 * 1024;
const MEDIA: &[(&str, &str)] = &[
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("mov", "video/quicktime"),
    ("webm", "video/webm"),
    ("mkv", "video/x-matroska"),
    ("avi", "video/x-msvideo"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("wave", "audio/wav"),
    ("flac", "audio/flac"),
    ("ogg", "audio/ogg"),
    ("oga", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("m4a", "audio/mp4"),
    ("aac", "audio/aac"),
    ("weba", "audio/webm"),
];
pub(crate) fn is_media(mime: &str) -> bool {
    MEDIA.iter().any(|(_, m)| *m == mime)
}
fn candidate(snapshot: &PreviewSourceSnapshot) -> Option<(&'static str, u64)> {
    let meta = &snapshot.metadata;
    let length = meta.size_bytes?;
    if snapshot.entry_kind != PreviewEntryKind::File
        || !snapshot.capabilities.can_playback
        || meta.read_eligibility != ContentReadEligibility::Eligible
        || !(8..=MAX_MEDIA_BYTES).contains(&length)
    {
        return None;
    }
    let ext = meta.extension.as_deref()?.trim_start_matches('.');
    let (_, mime) = MEDIA.iter().find(|(e, _)| ext.eq_ignore_ascii_case(e))?;
    if meta
        .media_type
        .as_ref()
        .is_some_and(|v| !v.eq_ignore_ascii_case(mime))
    {
        return None;
    }
    Some((mime, length))
}
fn matches_header(mime: &str, b: &[u8]) -> bool {
    let at = |offset: usize, bytes: &[u8]| b.get(offset..offset + bytes.len()) == Some(bytes);
    match mime {
        "video/mp4" | "audio/mp4" | "video/quicktime" => {
            at(4, b"ftyp")
                || (mime == "video/quicktime"
                    && (at(4, b"moov") || at(4, b"mdat") || at(4, b"wide")))
        }
        "video/webm" | "audio/webm" | "video/x-matroska" => at(0, b"\x1a\x45\xdf\xa3"),
        "video/x-msvideo" => at(0, b"RIFF") && at(8, b"AVI "),
        "audio/wav" => (at(0, b"RIFF") || at(0, b"RF64")) && at(8, b"WAVE"),
        "audio/flac" => at(0, b"fLaC"),
        "audio/ogg" => at(0, b"OggS"),
        "audio/aac" | "audio/mpeg" => {
            at(0, b"ID3") || (at(0, &[0xff]) && b.get(1).is_some_and(|v| v & 0xe0 == 0xe0))
        }
        _ => false,
    }
}
pub(super) struct MediaProvider(PreviewProviderDescriptor);
impl MediaProvider {
    pub(super) fn new() -> Self {
        Self(PreviewProviderDescriptor::new(
            "builtin.media",
            275,
            PreviewCapabilities {
                can_playback: true,
                can_open_external: true,
                can_navigate_siblings: true,
                ..Default::default()
            },
            ZEN_HOSTS.to_vec(),
            true,
        ))
    }
}
impl PreviewProvider for MediaProvider {
    fn descriptor(&self) -> &PreviewProviderDescriptor {
        &self.0
    }
    fn probe(&self, s: &PreviewSourceSnapshot, _: &PreviewOperationContext) -> ProviderProbe {
        if candidate(s).is_some() {
            ProviderProbe::Compatible
        } else {
            ProviderProbe::Unsupported
        }
    }
    fn prepare(
        &self,
        s: &PreviewSourceSnapshot,
        _: &PreviewOperationContext,
    ) -> Result<Box<dyn PreparedPreview>, PreviewProviderError> {
        let (mime, length) = candidate(s).ok_or(PreviewProviderError::Unsupported)?;
        Ok(Box::new(Media {
            source: s.source.clone(),
            version: s.source_version.clone(),
            mime,
            length,
        }))
    }
}
struct Media {
    source: PreviewSourceRef,
    version: String,
    mime: &'static str,
    length: u64,
}
impl PreparedPreview for Media {
    fn load(
        &mut self,
        context: &PreviewOperationContext,
        env: PreviewProviderEnvironment<'_>,
    ) -> Result<PreviewProviderResult, PreviewProviderError> {
        let audio = self.mime.starts_with("audio/");
        let prefix = read_source_prefix_with_limit(
            &self.source,
            &self.version,
            context,
            env.preview_read,
            if audio { 512 * 1024 } else { 64 },
        )?;
        if !matches_header(self.mime, &prefix.bytes) {
            return Err(PreviewProviderError::CorruptSource);
        }
        let tags = if audio {
            tags(&prefix.bytes, context, env).map(Box::new)
        } else {
            None
        };
        context.ensure_active().map_err(map_context_error)?;
        let asset_token = env
            .asset_publisher
            .ok_or(PreviewProviderError::Failed)?
            .publish_range_asset(context, self.mime, &self.source, &self.version, self.length)
            .map_err(map_asset_error)?;
        Ok(PreviewProviderResult {
            representation: PreviewRepresentation::Media {
                asset_token,
                media_type: self.mime.into(),
                length_bytes: self.length,
                tags,
            },
            completeness: PreviewCompleteness::Complete,
            warnings: Vec::new(),
        })
    }
    fn cleanup(&mut self) {}
}
fn tags(
    bytes: &[u8],
    context: &PreviewOperationContext,
    env: PreviewProviderEnvironment<'_>,
) -> Option<AudioTags> {
    // Tag probing is optional, never scan the full track for metadata.
    let file = Probe::new(std::io::Cursor::new(bytes))
        .guess_file_type()
        .ok()?
        .options(ParseOptions::new().read_properties(false))
        .read()
        .ok()?;
    let tag = file.primary_tag().or_else(|| file.first_tag())?;
    let clean = |s: std::borrow::Cow<'_, str>| {
        s.chars()
            .filter(|c| !c.is_control())
            .take(255)
            .collect::<String>()
    };
    let (artwork, artwork_mime) = tag
        .pictures()
        .first()
        .and_then(|picture| {
            let data = picture.data();
            let (w, h) = image::ImageReader::new(std::io::Cursor::new(data))
                .with_guessed_format()
                .ok()?
                .into_dimensions()
                .ok()?;
            if u64::from(w) * u64::from(h) > 1_048_576 {
                return None;
            }
            crate::file_workspace::preview_image::publish_embedded(data, context, env, None)
        })
        .unzip();
    Some(AudioTags {
        title: tag.title().map(clean),
        artist: tag.artist().map(clean),
        album: tag.album().map(clean),
        artwork,
        artwork_mime,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn media_headers_do_not_trust_the_extension() {
        for (_, mime) in MEDIA {
            assert!(!matches_header(mime, b"<script>no</script>"));
        }
        assert!(matches_header("audio/wav", b"RIFF1234WAVE"));
        assert!(!matches_header("video/x-msvideo", b"RIFF1234WAVE"));
    }
}
