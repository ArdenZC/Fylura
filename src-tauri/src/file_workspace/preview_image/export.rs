use super::*;
use crate::file_workspace::{
    integration::FileWorkspaceRuntime, preview::operation_context, PreviewPublicationToken,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::ImageEncoder;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RasterEdit {
    turns: u8,
    crop: [u32; 4],
    marks: Option<String>,
}
const INVALID: &str = "image_copy_invalid";
const STALE: &str = "image_source_changed";
fn edit_context(
    rt: &FileWorkspaceRuntime,
    token: &PreviewPublicationToken,
) -> Result<PreviewOperationContext, String> {
    let map = rt.inner.preview_sessions.lock().map_err(|_| STALE)?;
    let host = map.get(token.session_id()).ok_or(STALE)?.host().kind;
    if !ZEN_HOSTS.contains(&host) || !token.is_current() {
        return Err(STALE.into());
    }
    Ok(operation_context(
        token,
        host,
        token.source_version(),
        std::time::Duration::from_secs(30),
    ))
}
pub(crate) fn read_original(
    rt: &FileWorkspaceRuntime,
    token: &PreviewPublicationToken,
    source: &PreviewSourceRef,
) -> Result<Vec<u8>, String> {
    let context = edit_context(rt, token)?;
    let raw = read_source_bounded(
        source,
        token.source_version().ok_or(STALE)?,
        &context,
        rt.inner.preview_read.as_ref(),
    )
    .map_err(|_| STALE)?;
    if !raw.complete || !token.is_current() {
        return Err(STALE.into());
    }
    Ok(raw.bytes)
}
impl RasterEdit {
    pub(crate) fn validate(&self, [w, h]: [u32; 2]) -> Result<(), String> {
        let [x, y, width, height] = self.crop;
        let (mw, mh) = if self.turns % 2 == 1 { (h, w) } else { (w, h) };
        if self.turns > 3
            || width == 0
            || height == 0
            || x.checked_add(width).is_none_or(|n| n > mw)
            || y.checked_add(height).is_none_or(|n| n > mh)
            || self
                .marks
                .as_ref()
                .is_some_and(|m| m.is_empty() || m.len() > 4 * 1024 * 1024)
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub(crate) fn encode(
        &self,
        rt: &FileWorkspaceRuntime,
        token: &PreviewPublicationToken,
        bytes: &[u8],
        size: [u32; 2],
    ) -> Result<Vec<u8>, String> {
        self.validate(size)?;
        let context = edit_context(rt, token)?;
        let fmt = match image::guess_format(bytes).map_err(|_| INVALID)? {
            ImageFormat::Png => {
                let png =
                    image::codecs::png::PngDecoder::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
                if png.is_apng().map_err(|_| INVALID)? {
                    return Err("image_copy_animation".into());
                }
                RasterFormat::Png
            }
            ImageFormat::Jpeg => RasterFormat::Jpeg,
            _ => return Err(INVALID.into()),
        };
        let admission = PreviewDecoderResourceLeaseAdapter::new(rt.inner.scheduler.clone());
        let (image, _lease) =
            decode_normalized_image(bytes, fmt, &context, &admission).map_err(|_| INVALID)?;
        if [image.width(), image.height()] != size {
            return Err(STALE.into());
        }
        let output = self.render(image)?;
        context.ensure_active().map_err(|_| STALE)?;
        Ok(output)
    }

    fn render(&self, image: image::DynamicImage) -> Result<Vec<u8>, String> {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let [left, top, w, h] = self.crop;
        let (width, height) = image.dimensions();
        self.validate([width, height])?;
        // Map the final rectangle back before rotation. Never rotate a full
        // 24 MP photograph just to retain a small region.
        let (x, y, cw, ch) = match self.turns {
            1 => (top, height - left - w, h, w),
            2 => (width - left - w, height - top - h, w, h),
            3 => (width - top - h, left, h, w),
            _ => (left, top, w, h),
        };
        let mut cropped = if (cw, ch) == (width, height) {
            image
        } else {
            image.crop_imm(x, y, cw, ch)
        };
        cropped.apply_orientation(match self.turns {
            1 => image::metadata::Orientation::Rotate90,
            2 => image::metadata::Orientation::Rotate180,
            3 => image::metadata::Orientation::Rotate270,
            _ => image::metadata::Orientation::NoTransforms,
        });
        let mut out = cropped.into_rgba8();
        if let Some(marks) = &self.marks {
            let bytes = STANDARD.decode(marks).map_err(|_| INVALID)?;
            let mut decoder =
                image::codecs::png::PngDecoder::new(Cursor::new(bytes)).map_err(|_| INVALID)?;
            if decoder.dimensions() != (w, h)
                || decoder.total_bytes() > MAX_IMAGE_DECODE_BYTES
                || decoder.color_type() != image::ColorType::Rgba8
                || decoder.is_apng().map_err(|_| INVALID)?
            {
                return Err(INVALID.into());
            }
            let mut limits = Limits::default();
            limits.max_alloc = Some(MAX_IMAGE_DECODE_BYTES);
            decoder.set_limits(limits).map_err(|_| INVALID)?;
            let overlay = image::DynamicImage::from_decoder(decoder)
                .map_err(|_| INVALID)?
                .into_rgba8();
            image::imageops::overlay(&mut out, &overlay, 0, 0);
        }
        let mut encoded = LimitedImageWriter::new(MAX_IMAGE_DECODE_BYTES as usize + 1024 * 1024);
        PngEncoder::new_with_quality(&mut encoded, CompressionType::Fast, FilterType::Sub)
            .write_image(&out, w, h, image::ExtendedColorType::Rgba8)
            .map_err(|_| "image_copy_encoding")?;
        Ok(encoded.into_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, Rgba, RgbaImage};
    #[test]
    fn image_copy_composes_original_pixels_with_marks_after_crop_and_rotation() {
        let src = RgbaImage::from_fn(7, 5, |x, y| Rgba([x as u8, y as u8, 4, 255]));
        for turns in 0..4 {
            let mut overlay = RgbaImage::new(3, 2);
            overlay.put_pixel(1, 1, Rgba([33, 55, 77, 255]));
            let mut buffer = Cursor::new(Vec::new());
            overlay.write_to(&mut buffer, ImageFormat::Png).unwrap();
            let edit = RasterEdit {
                turns,
                crop: [1, 2, 3, 2],
                marks: Some(STANDARD.encode(buffer.into_inner())),
            };
            let output = edit.render(DynamicImage::ImageRgba8(src.clone())).unwrap();
            let decoded = image::load_from_memory(&output).unwrap().into_rgba8();
            let mut expected = src.clone();
            for _ in 0..turns {
                expected = image::imageops::rotate90(&expected);
            }
            let mut expected = image::imageops::crop_imm(&expected, 1, 2, 3, 2).to_image();
            expected.put_pixel(1, 1, Rgba([33, 55, 77, 255]));
            assert_eq!(decoded, expected);
        }
    }
    #[test]
    fn image_copy_rejects_invalid_crop_and_annotation_payload() {
        let mut edit = RasterEdit {
            turns: 0,
            crop: [u32::MAX, 2, 3, 2],
            marks: None,
        };
        assert!(edit.validate([120, 80]).is_err());
        edit.crop = [0, 0, 2, 2];
        edit.marks = Some("invalid".into());
        assert!(edit.render(image::DynamicImage::new_rgba8(2, 2)).is_err());
        edit.turns = 4;
        assert!(edit.validate([120, 80]).is_err());
    }
}
