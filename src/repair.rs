//! Repair of truncated scans (feature `repair`).
//!
//! When a JPEG declares more rows than it encodes, decoders pad the rest by
//! repeating the last decoded line or block row. Real sensor data never has
//! dozens of byte-identical rows, so a long run of rows equal to the row 1,
//! 8 or 16 lines above them marks the padding; the header is then rewritten
//! to the real height.

use crate::{Error, Result, jpeg};
use image::GrayImage;

/// Rows of padding the decoder must have produced before we believe it.
const MIN_PADDING_ROWS: u32 = 32;

/// Number of genuine (not decoder-padded) rows of a decoded image.
pub fn real_height(img: &GrayImage) -> u32 {
    let (w, h) = img.dimensions();
    let stride = w as usize;
    let raw = img.as_raw();
    let row = |y: u32| &raw[y as usize * stride..(y as usize + 1) * stride];
    let mut padding = 0;
    for period in [1u32, 8, 16] {
        let mut run = 0;
        let mut y = h;
        while y > period && row(y - 1) == row(y - 1 - period) {
            run += 1;
            y -= 1;
        }
        padding = padding.max(run);
    }
    if padding >= MIN_PADDING_ROWS { h - padding } else { h }
}

/// A copy of `scan` with the header fixed, or `None` if it was consistent.
pub fn repaired(scan: &[u8]) -> Result<Option<Vec<u8>>> {
    let declared = jpeg::frame_size(scan).map(|(_, h, _)| h);
    let gray = image::load_from_memory(scan).map_err(Error::Decode)?.into_luma8();
    let real = real_height(&gray);
    match declared {
        Some(declared) if real < declared => {
            let mut fixed = scan.to_vec();
            if !jpeg::set_height(&mut fixed, real) {
                return Ok(None);
            }
            log::debug!("truncated scan: header said {declared} rows, {real} encoded");
            Ok(Some(fixed))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A receipt-like page with sensor noise, so no two rows are identical.
    fn page(width: u32, height: u32) -> Vec<u8> {
        let mut seed = 0x2545_f491u32;
        let img = GrayImage::from_fn(width, height, |x, y| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let ink = (y / 12) % 3 == 0 && (x / 5) % 2 == 0;
            image::Luma([if ink { 30 } else { 240 } - (seed % 9) as u8])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn repairs_a_truncated_scan() {
        // 400 rows encoded, header claims 2000 (as the scanner does).
        let mut scan = page(96, 400);
        assert!(jpeg::set_height(&mut scan, 2000));
        let fixed = repaired(&scan).unwrap().expect("header must be fixed");
        let (_, h, _) = jpeg::frame_size(&fixed).unwrap();
        // The last MCU row may be partially duplicated: within one block row.
        assert!((400..=416).contains(&h), "height {h}");
        let img = image::load_from_memory(&fixed).unwrap();
        assert_eq!(img.height(), h);
        assert!(repaired(&fixed).unwrap().is_none(), "repair is idempotent");
    }

    #[test]
    fn leaves_complete_scans_alone() {
        assert!(repaired(&page(96, 400)).unwrap().is_none());
    }

    #[test]
    fn rejects_garbage() {
        assert!(matches!(repaired(b"nope"), Err(Error::Decode(_))));
    }
}
