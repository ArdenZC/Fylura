//! Decode local previews without passing untrusted vectors or source metadata to the webview.
use super::*;
use resvg::{tiny_skia, usvg};
use std::sync::LazyLock;

pub(super) fn render(
    data: &[u8],
    kind: RasterFormat,
    context: &PreviewOperationContext,
) -> Result<(Vec<u8>, bool), PreviewProviderError> {
    let bad = PreviewProviderError::CorruptSource;
    if kind == RasterFormat::Gif {
        return Ok((animation(data, context)?, false));
    }
    if kind == RasterFormat::Svg {
        return Ok((vector(data).ok_or(bad)?, true));
    }
    let info = heifer::read_info(data).map_err(|_| bad)?;
    if !matches!(
        (kind, info.kind),
        (
            RasterFormat::Heic,
            heifer::FileKind::Heic | heifer::FileKind::Heif
        ) | (RasterFormat::Avif, heifer::FileKind::Avif)
    ) {
        return Err(bad);
    }
    let mut opts = heifer::PreviewOptions::new(2560, 2560).with_max_canvas_pixels(64_000_000);
    opts.decode.max_threads = 2;
    opts.decode.max_pixels = MAX_IMAGE_SOURCE_PIXELS;
    opts.decode.max_memory_bytes = MAX_IMAGE_DECODE_BYTES;
    opts.decode.fallback_to_coded_color = true;
    let decoded = heifer::decode_preview_rgba8(data, &opts).map_err(|_| bad)?;
    context.ensure_active().map_err(map_context_error)?;
    let reduced = decoded.width != info.width || decoded.height != info.height;
    let rgba =
        image::RgbaImage::from_raw(decoded.width, decoded.height, decoded.data).ok_or(bad)?;
    Ok((
        encode_normalized_image(rgba.into(), RasterFormat::Png)?.bytes,
        reduced,
    ))
}

// Re-encode indexed frames, preserving their local palettes, timing, disposal,
// offsets and repeat count, never forwarding application/comment blocks.
fn animation(
    data: &[u8],
    context: &PreviewOperationContext,
) -> Result<Vec<u8>, PreviewProviderError> {
    let invalid = PreviewProviderError::CorruptSource;
    let mut options = gif::DecodeOptions::new();
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    options.set_memory_limit(gif::MemoryLimit::Bytes(
        std::num::NonZeroU64::new(MAX_IMAGE_OUTPUT_PIXELS).ok_or(invalid)?,
    ));
    let mut reader = options.read_info(data).map_err(|_| invalid)?;
    let (w, h) = (reader.width(), reader.height());
    let pixels = u64::from(w) * u64::from(h);
    if pixels == 0
        || pixels > MAX_IMAGE_OUTPUT_PIXELS
        || u32::from(w.max(h)) > MAX_IMAGE_OUTPUT_EDGE
    {
        return Err(invalid);
    }
    let mut writer = LimitedImageWriter::new(MAX_IMAGE_ASSET_BYTES);
    let mut out = gif::Encoder::new(
        &mut writer,
        w,
        h,
        reader.global_palette().unwrap_or_default(),
    )
    .map_err(|_| invalid)?;
    let mut count = 0u64;
    while let Some(frame) = reader.read_next_frame().map_err(|_| invalid)? {
        context.ensure_active().map_err(map_context_error)?;
        count += 1;
        if count > 600 || count * pixels > 120_000_000 {
            return Err(PreviewProviderError::Failed);
        }
        if count == 1 {
            let first = frame.clone();
            out.set_repeat(reader.repeat()).map_err(|_| invalid)?;
            out.write_frame(&first).map_err(|_| invalid)?;
        } else {
            out.write_frame(frame).map_err(|_| invalid)?;
        }
    }
    if count == 0 {
        return Err(invalid);
    }
    out.into_inner().map_err(|_| invalid)?;
    Ok(writer.into_bytes())
}

fn vector(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() > 2 * 1024 * 1024 {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    let doc = usvg::roxmltree::Document::parse_with_options(
        text,
        usvg::roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 30_000,
            ..Default::default()
        },
    )
    .ok()?;
    if doc.root_element().tag_name().name() != "svg"
        || doc
            .descendants()
            .any(|n| matches!(n.tag_name().name(), "filter" | "foreignObject" | "script"))
    {
        return None;
    }
    static FONTS: LazyLock<usvg::FontdbResolver> = LazyLock::new(|| {
        usvg::FontdbResolver::new(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db
        })
    });
    let resolvers = usvg::Resolvers {
        font: &*FONTS,
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _, _| None),
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let options = usvg::Options {
        max_depth: 64,
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &options, &resolvers).ok()?;
    let size = tree.size();
    let scale = (2048.0 / size.width().max(size.height())).min(3.0);
    let w = (size.width() * scale).round().max(1.) as u32;
    let h = (size.height() * scale).round().max(1.) as u32;
    let mut bitmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut bitmap.as_mut(),
    );
    let png = bitmap.encode_png().ok()?;
    (png.len() <= MAX_IMAGE_ASSET_BYTES).then_some(png)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_svg_is_only_rasterized() {
        let png=vector(br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/><image href="file:///outside" width="10" height="10"/></svg>"#).unwrap();
        let pixels = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(vector(b"<svg><script>bad()</script></svg>").is_none());
    }
}
