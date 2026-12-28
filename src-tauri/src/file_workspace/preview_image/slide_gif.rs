//! A PowerPoint GIF is rendered as one still PNG. The renderer never receives
//! animated bytes, and the decoder never walks the remaining animation.
use super::{MAX_IMAGE_SOURCE_HEIGHT, MAX_IMAGE_SOURCE_WIDTH};
use image::{DynamicImage, RgbaImage};

pub(super) fn first_frame(data: &[u8], limit: u64) -> Option<DynamicImage> {
    let limit = limit.min(super::office_pixel_limit(None));
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    options.set_memory_limit(gif::MemoryLimit::Bytes((limit * 4).try_into().ok()?));
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    let mut reader = options.read_info(data).ok()?;
    let (w, h) = (u32::from(reader.width()), u32::from(reader.height()));
    if w == 0
        || h == 0
        || w > MAX_IMAGE_SOURCE_WIDTH
        || h > MAX_IMAGE_SOURCE_HEIGHT
        || u64::from(w) * u64::from(h) > limit
    {
        return None;
    }
    // Validate the frame rectangle before allocation. At most two RGBA
    // buffers (partial frame and logical screen) of four megapixels each.
    let frame = reader.next_frame_info().ok()??;
    let (left, top) = (u32::from(frame.left), u32::from(frame.top));
    let (fw, fh) = (u32::from(frame.width), u32::from(frame.height));
    if fw == 0 || fh == 0 || left + fw > w || top + fh > h {
        return None;
    }
    let mut pixels = RgbaImage::new(fw, fh);
    reader.read_into_buffer(&mut pixels).ok()?;
    let image = if (fw, fh) == (w, h) {
        pixels
    } else {
        let mut canvas = RgbaImage::new(w, h);
        image::imageops::replace(&mut canvas, &pixels, left.into(), top.into());
        canvas
    };
    Some(DynamicImage::ImageRgba8(image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_workspace::preview_image::{
        hinted_format, slide_thumbnail, tests::test_context,
    };
    use crate::scheduler::{adapters::PreviewDecoderResourceLeaseAdapter, WorkScheduler};
    use std::sync::Arc;

    // A 3x1 logical screen. The first frame starts at x=1 and contains a
    // transparent pixel then a red one. The second swaps their order.
    const OFFSET: &[u8] = b"GIF89a\x03\0\x01\0\x80\0\0\0\0\0\xff\0\0\
        \x21\xf9\x04\x01\0\0\0\0\x2c\x01\0\0\0\x02\0\x01\0\0\x02\x02\x44\x0a\0\
        \x2c\x01\0\0\0\x02\0\x01\0\0\x02\x02\x0c\x0a\0\x3b";

    #[test]
    fn office_gif_poster_preserves_offset_and_alpha_of_first_frame_as_png() {
        let ctx = test_context();
        let decoder = PreviewDecoderResourceLeaseAdapter::new(Arc::new(WorkScheduler::new(
            Default::default(),
        )));
        let bytes = slide_thumbnail(OFFSET, "image/gif", &ctx, &decoder).unwrap();
        assert_eq!(
            image::guess_format(&bytes).unwrap(),
            image::ImageFormat::Png
        );
        let image = image::load_from_memory(&bytes).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (3, 1));
        assert_eq!(image.get_pixel(0, 0)[3], 0);
        assert_eq!(image.get_pixel(1, 0)[3], 0);
        assert_eq!(image.get_pixel(2, 0).0, [255, 0, 0, 255]);
        assert_eq!(
            hinted_format(Some("gif"), Some("image/gif")),
            Some(super::super::RasterFormat::Gif)
        );
        assert!(first_frame(&bytes, 3).is_none());
    }

    #[test]
    fn office_gif_rejects_truncation_and_out_of_bounds_frames_before_allocation() {
        assert!(first_frame(&OFFSET[..39], 3).is_none());
        assert!(first_frame(OFFSET, 2).is_none());
        assert!(first_frame(OFFSET, 0).is_none());
        for (offset, value) in [(6, 0u16), (6, 8193), (28, 2), (32, 0), (34, u16::MAX)] {
            let mut invalid = OFFSET.to_vec();
            invalid[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
            assert!(first_frame(&invalid, u64::MAX).is_none());
        }
    }
}
