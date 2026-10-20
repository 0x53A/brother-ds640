//! JPEG frame-header helpers.
//!
//! The DS-640 writes the *maximum* page height into the JPEG frame header
//! (14 in in automatic mode, the long-paper length otherwise) but only
//! encodes the rows the paper covered. These helpers read and rewrite the
//! declared size; [`crate::Page::repair`] uses them to fix scans.

/// Finds the frame (SOF) segment and returns
/// `(width, height, offset of the 2-byte height field)`.
pub fn frame_size(jpeg: &[u8]) -> Option<(u32, u32, usize)> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut pos = 2;
    while pos + 4 <= jpeg.len() {
        if jpeg[pos] != 0xFF {
            return None;
        }
        let marker = jpeg[pos + 1];
        if marker == 0xFF {
            pos += 1; // fill byte
            continue;
        }
        let len = u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]) as usize;
        // SOF0..SOF15, except DHT (C4), JPG (C8) and DAC (CC).
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            let seg = jpeg.get(pos + 4..pos + 2 + len)?;
            let height = u16::from_be_bytes([seg[1], seg[2]]) as u32;
            let width = u16::from_be_bytes([seg[3], seg[4]]) as u32;
            return Some((width, height, pos + 5));
        }
        if marker == 0xDA {
            return None; // start of scan before any frame header
        }
        pos += 2 + len;
    }
    None
}

/// Rewrites the declared frame height. Returns `false` if the data has no
/// frame header, or `height` is 0 or does not fit the 16-bit field.
pub fn set_height(jpeg: &mut [u8], height: u32) -> bool {
    let Some((_, _, offset)) = frame_size(jpeg) else { return false };
    let Ok(height) = u16::try_from(height) else { return false };
    if height == 0 {
        return false;
    }
    jpeg[offset..offset + 2].copy_from_slice(&height.to_be_bytes());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let img =
            image::GrayImage::from_fn(width, height, |x, y| image::Luma([((x + y) % 256) as u8]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn reads_and_rewrites_height() {
        let mut data = jpeg(40, 120);
        assert_eq!(frame_size(&data).map(|(w, h, _)| (w, h)), Some((40, 120)));
        assert!(set_height(&mut data, 80));
        let img = image::load_from_memory(&data).unwrap();
        assert_eq!((img.width(), img.height()), (40, 80));
        assert!(!set_height(&mut data, 70_000));
        assert!(!set_height(&mut data, 0));
        assert!(frame_size(b"not a jpeg").is_none());
    }
}
