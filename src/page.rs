//! A scanned page.

use crate::jpeg;

/// One scanned page: a JPEG as produced by the scanner.
///
/// **The JPEG is truncated.** The scanner declares the maximum page height
/// in the header (4200 rows at 300 DPI in automatic mode, the long-paper
/// length otherwise) but only encodes the rows the paper covered. Decoders
/// fill the rest by repeating the last decoded line, which looks like a long
/// grey/striped area. Call [`Page::repair`] (feature `repair`, on by
/// default) to fix the header before using the image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    jpeg: Vec<u8>,
}

impl Page {
    pub(crate) fn new(jpeg: Vec<u8>) -> Self {
        Self { jpeg }
    }

    /// The JPEG bytes.
    pub fn jpeg(&self) -> &[u8] {
        &self.jpeg
    }

    pub fn into_jpeg(self) -> Vec<u8> {
        self.jpeg
    }

    /// `(width, height)` declared in the JPEG header.
    pub fn declared_size(&self) -> Option<(u32, u32)> {
        jpeg::frame_size(&self.jpeg).map(|(w, h, _)| (w, h))
    }

    /// Fixes the header of a truncated page so it declares only the rows
    /// actually encoded. Returns `Ok(true)` if the header was changed.
    ///
    /// This decodes the image once (a long-paper page can take ~170 MB
    /// while decoding).
    #[cfg(feature = "repair")]
    pub fn repair(&mut self) -> crate::Result<bool> {
        match crate::repair::repaired(&self.jpeg)? {
            Some(fixed) => {
                self.jpeg = fixed;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

impl From<Page> for Vec<u8> {
    fn from(page: Page) -> Self {
        page.jpeg
    }
}

impl AsRef<[u8]> for Page {
    fn as_ref(&self) -> &[u8] {
        &self.jpeg
    }
}
