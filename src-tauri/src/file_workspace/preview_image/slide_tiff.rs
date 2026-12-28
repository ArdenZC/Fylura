//! PowerPoint sometimes stores icons as uncompressed classic TIFF. Accept
//! one top-left, chunky 8-bit RGB(A) image. No codecs, embedded profiles,
//! secondary directories, or application-defined metadata are executed.
use super::{MAX_IMAGE_SOURCE_HEIGHT, MAX_IMAGE_SOURCE_WIDTH};
use image::{DynamicImage, RgbaImage};
use std::collections::BTreeMap;

pub(super) fn read(data: &[u8], pixel_limit: u64) -> Option<DynamicImage> {
    let big = match data.get(..4)? {
        b"MM\0*" => true,
        b"II*\0" => false,
        _ => return None,
    };
    let short = |b: &[u8]| {
        let pair = b.get(..2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(pair)
        } else {
            u16::from_le_bytes(pair)
        } as usize)
    };
    let long = |b: &[u8]| {
        let word = b.get(..4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(word)
        } else {
            u32::from_le_bytes(word)
        } as usize)
    };
    let start = long(data.get(4..)?)?;
    let dir = data.get(start..)?;
    let count = short(dir)?;
    let end = 2 + count * 12;
    if start & 1 != 0 || count > 24 || long(dir.get(end..)?)? != 0 {
        return None;
    }
    let mut ranges = vec![(0, 8), (start, start + end + 4)];
    let mut fields = BTreeMap::new();
    let mut previous = 0;
    for entry in dir.get(2..end)?.chunks_exact(12) {
        let tag = short(entry)?;
        let kind = short(&entry[2..])?;
        let n = long(&entry[4..])?;
        if tag <= previous {
            return None;
        }
        previous = tag;
        // Validate each tag's type and count before using lengths or offsets.
        let bytes = match (tag, kind, n) {
            (256 | 257 | 278, 3 | 4, 1) | (273 | 279, 3 | 4, 1..=256) => {
                if kind == 3 {
                    2 * n
                } else {
                    4 * n
                }
            }
            (259 | 262 | 266 | 274 | 277 | 284 | 296 | 317 | 338, 3, 1) => 2,
            (258 | 339, 3, 3 | 4) => 2 * n,
            (282 | 283, 5, 1) => 8,
            (34675, 7, 128..=65536) => n,
            _ => return None,
        };
        let raw = if bytes <= 4 {
            &entry[8..8 + bytes]
        } else {
            let at = long(&entry[8..])?;
            if at & 1 != 0 {
                return None;
            }
            let stop = at.checked_add(bytes)?;
            ranges.push((at, stop));
            data.get(at..stop)?
        };
        // Neither DPI nor ICC bytes are passed to the webview.
        if kind == 5 {
            if long(&raw[4..])? == 0 {
                return None;
            }
            continue;
        }
        if kind == 7 {
            if u32::from_be_bytes(raw[..4].try_into().ok()?) as usize != n
                || &raw[16..20] != b"RGB "
                || &raw[36..40] != b"acsp"
            {
                return None;
            }
            continue;
        }
        let values = raw
            .chunks_exact(bytes / n)
            .map(|part| if kind == 3 { short(part) } else { long(part) })
            .collect::<Option<Vec<_>>>()?;
        fields.insert(tag, values);
    }
    let get = |tag: usize| fields.get(&tag)?.first().copied();
    let (w, h, channels, rows) = (get(256)?, get(257)?, get(277)?, get(278)?);
    if !(1..=MAX_IMAGE_SOURCE_WIDTH as usize).contains(&w)
        || !(1..=MAX_IMAGE_SOURCE_HEIGHT as usize).contains(&h)
        || (w * h) as u64 > pixel_limit
        || !matches!(channels, 3 | 4)
        || rows == 0
        || get(259)? != 1
        || get(262)? != 2
        || [266, 274, 284, 317]
            .iter()
            .any(|&tag| get(tag).unwrap_or(1) != 1)
        || !matches!(get(296), None | Some(1..=3))
        || fields.get(&258)?.as_slice() != &[8; 4][..channels]
        || fields
            .get(&339)
            .is_some_and(|s| s.as_slice() != &[1; 4][..channels])
    {
        return None;
    }
    let associated = match (channels, get(338)) {
        (4, Some(1)) => true,
        (3, None) | (4, Some(2)) => false,
        _ => return None,
    };
    let offsets = fields.get(&273)?;
    let sizes = fields.get(&279)?;
    if offsets.len() != h.div_ceil(rows) || offsets.len() != sizes.len() {
        return None;
    }
    let mut strips = Vec::new();
    for (index, (&at, &size)) in offsets.iter().zip(sizes).enumerate() {
        if size != w * channels * rows.min(h - index * rows) {
            return None;
        }
        let stop = at.checked_add(size)?;
        ranges.push((at, stop));
        strips.push(data.get(at..stop)?);
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return None;
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for strip in strips {
        for source in strip.chunks_exact(channels) {
            let alpha = source.get(3).copied().unwrap_or(255);
            let mut pixel = [source[0], source[1], source[2], alpha];
            if associated && alpha != 255 {
                for value in &mut pixel[..3] {
                    if *value > alpha {
                        return None;
                    }
                    if alpha != 0 {
                        let a = u16::from(alpha);
                        *value = ((u16::from(*value) * 255 + a / 2) / a) as u8;
                    }
                }
            }
            out.extend_from_slice(&pixel);
        }
    }
    RgbaImage::from_raw(w as u32, h as u32, out).map(DynamicImage::ImageRgba8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_workspace::preview_image::{
        hinted_format, slide_thumbnail, tests::test_context,
    };
    use crate::scheduler::{adapters::PreviewDecoderResourceLeaseAdapter, WorkScheduler};
    use std::sync::Arc;

    // Big-endian RGBA with two strips stored in reverse order, matching
    // the associated-alpha convention of icons in Mac-authored decks.
    fn icon() -> Vec<u8> {
        let mut data = b"MM\0*\0\0\0\x30".to_vec();
        data.extend([0, 0, 0, 0, 1, 2, 3, 255, 64, 128, 0, 128, 7, 8, 9, 255]);
        data.extend([0, 8, 0, 8, 0, 8, 0, 8]);
        for value in [16u32, 8, 8, 8] {
            data.extend(value.to_be_bytes());
        }
        let entries = [
            (256u16, 3u16, 1u32, 2u32 << 16),
            (257, 3, 1, 2 << 16),
            (258, 3, 4, 24),
            (259, 3, 1, 1 << 16),
            (262, 3, 1, 2 << 16),
            (273, 4, 2, 32),
            (277, 3, 1, 4 << 16),
            (278, 3, 1, 1 << 16),
            (279, 4, 2, 40),
            (338, 3, 1, 1 << 16),
        ];
        data.extend((entries.len() as u16).to_be_bytes());
        for (tag, kind, n, value) in entries {
            data.extend(tag.to_be_bytes());
            data.extend(kind.to_be_bytes());
            data.extend(n.to_be_bytes());
            data.extend(value.to_be_bytes());
        }
        data.extend([0; 4]);
        data
    }

    #[test]
    fn office_tiff_reorders_strips_and_unpremultiplies_alpha_in_png() {
        let decoder = PreviewDecoderResourceLeaseAdapter::new(Arc::new(WorkScheduler::new(
            Default::default(),
        )));
        let input = icon();
        let bytes = slide_thumbnail(&input, "image/tiff", &test_context(), &decoder).unwrap();
        assert_eq!(
            image::guess_format(&bytes).unwrap(),
            image::ImageFormat::Png
        );
        let image = image::load_from_memory(&bytes).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (2, 2));
        assert_eq!(image.get_pixel(0, 0).0, [128, 255, 0, 128]);
        assert_eq!(image.get_pixel(0, 1).0, [0; 4]);
        assert_eq!(image.get_pixel(1, 1).0, [1, 2, 3, 255]);
        assert!(slide_thumbnail(&input, "image/gif", &test_context(), &decoder).is_none());
        assert_eq!(
            hinted_format(Some("tiff"), Some("image/tiff")),
            Some(super::super::RasterFormat::Tiff)
        );
    }

    #[test]
    fn office_tiff_rejects_aliases_truncation_oversized_or_non_raw_sources() {
        let input = icon();
        assert!(read(&input, 3).is_none());
        for len in 0..input.len() {
            assert!(read(&input[..len], 4).is_none());
        }
        for (at, value) in [
            (8, 255),   // invalid associated alpha
            (25, 16),   // non-eight-bit samples
            (35, 8),    // overlapping strips
            (39, 24),   // metadata overlap
            (43, 7),    // incomplete strip
            (58, 255),  // oversized width
            (95, 5),    // compressed pixels
            (117, 255), // oversized offsets array
            (143, 0),   // zero rows per strip
            (159, 255), // unknown tag
            (173, 48),  // second directory
        ] {
            let mut bad = input.clone();
            bad[at] = value;
            assert!(read(&bad, 4).is_none(), "byte {at}");
        }
    }
}
