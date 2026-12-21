//! The DS-640 wire protocol, without any I/O.
//!
//! Command encoding and image-stream framing are kept separate from libusb,
//! so they can be unit-tested (and reused, e.g. with another USB stack)
//! without hardware. See `docs/PROTOCOL.md` for the full description.

use crate::jpeg;

/// Brother's USB vendor id.
pub const VENDOR_BROTHER: u16 = 0x04f9;
/// The DS-640's product id.
pub const PRODUCT_DS640: u16 = 0x0468;
/// Interface carrying the scanner command channel.
pub const INTERFACE_SCANNER: u8 = 1;
/// Bulk OUT endpoint (commands).
pub const EP_OUT: u8 = 0x04;
/// Bulk IN endpoint (replies and image stream).
pub const EP_IN: u8 = 0x83;

/// Vendor control-IN request opening a session.
pub const REQ_SESSION_OPEN: u8 = 0x01;
/// Vendor control-IN request closing a session.
pub const REQ_SESSION_CLOSE: u8 = 0x02;
/// `wValue` of the session requests.
pub const SESSION_VALUE: u16 = 0x0002;

/// Encodes a command frame: `ESC <name> LF (<key>=<value> LF)* 0x80`.
pub fn encode_command(name: &str, params: &[(&str, &str)]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(16 + params.len() * 12);
    frame.push(0x1b);
    frame.extend_from_slice(name.as_bytes());
    frame.push(b'\n');
    for (key, value) in params {
        frame.extend_from_slice(key.as_bytes());
        frame.push(b'=');
        frame.extend_from_slice(value.as_bytes());
        frame.push(b'\n');
    }
    frame.push(0x80);
    frame
}

/// `CKD` (check document): asks the paper sensor whether paper is loaded.
pub fn check_document_command() -> Vec<u8> {
    encode_command("CKD", &[("PSRC", "ADF")])
}

/// Whether a `CKD` reply reports paper in the feeder slot.
pub fn paper_present(reply: &[u8]) -> bool {
    reply.len() >= 2 && reply[0] == 0x00 && reply[1] == 0x01
}

/// A fixed page area for documents longer than 14 in ("long paper").
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LongPaper {
    /// Width of the scanned area, from the left edge of the feed path.
    pub width_mm: f32,
    /// Longest document accepted; shorter ones end where the paper ends.
    pub max_length_mm: f32,
}

impl LongPaper {
    /// The DS-640's maximum: full feeder width (215.9 mm), 1828.8 mm long.
    pub const MAX: LongPaper = LongPaper { width_mm: 215.9, max_length_mm: 1828.8 };

    /// `(width, length)` in pixels at `dpi`.
    pub fn pixels(&self, dpi: u32) -> (u32, u32) {
        let px = |mm: f32| (mm / 25.4 * dpi as f32).round() as u32;
        (px(self.width_mm), px(self.max_length_mm))
    }
}

/// A fixed page area within the normal length limit (14 in), without
/// automatic size detection and hardware deskew. Unlike the automatic mode
/// the scanner accepts resolutions above 300 DPI here (400, 600); the
/// caller crops and deskews. Shorter documents end where the paper ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedArea {
    /// Width of the scanned area, from the left edge of the feed path.
    pub width_mm: f32,
    /// Longest document accepted (≤ 355.6 mm).
    pub max_length_mm: f32,
}

impl FixedArea {
    /// Full feeder width (215.9 mm), 14 in (355.6 mm) long.
    pub const MAX: FixedArea = FixedArea { width_mm: 215.9, max_length_mm: 355.6 };

    /// `(width, length)` in pixels at `dpi`.
    pub fn pixels(&self, dpi: u32) -> (u32, u32) {
        let px = |mm: f32| (mm / 25.4 * dpi as f32).round() as u32;
        (px(self.width_mm), px(self.max_length_mm))
    }
}

/// Scan parameters. Everything not exposed here is fixed to the values
/// captured from Brother's own driver: 24-bit colour JPEG (4:2:0), simplex,
/// from the feeder.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScanSettings {
    /// Resolution in DPI on both axes. Automatic size accepts 100, 150, 200
    /// and 300; 400 and 600 need [`FixedArea`]. Long paper requires ≤ 300.
    pub resolution_dpi: u32,
    /// Brightness 0-100 (50 = neutral).
    pub brightness: u8,
    /// Contrast 0-100 (50 = neutral).
    pub contrast: u8,
    /// `None`: automatic page size with hardware deskew, up to 14 in
    /// (355.6 mm). `Some`: long-paper mode, no hardware deskew.
    pub long_paper: Option<LongPaper>,
    /// `Some`: fixed area, no automatic size or deskew (allows > 300 DPI).
    /// Ignored when `long_paper` is set.
    pub fixed_area: Option<FixedArea>,
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self { resolution_dpi: 300, brightness: 50, contrast: 50, long_paper: None, fixed_area: None }
    }
}

impl ScanSettings {
    /// The default settings: 300 DPI colour, automatic size and deskew.
    pub fn new() -> Self {
        Self::default()
    }

    pub fn resolution(mut self, dpi: u32) -> Self {
        self.resolution_dpi = dpi;
        self
    }

    pub fn brightness(mut self, value: u8) -> Self {
        self.brightness = value.min(100);
        self
    }

    pub fn contrast(mut self, value: u8) -> Self {
        self.contrast = value.min(100);
        self
    }

    /// Enables long-paper mode (documents longer than 14 in).
    pub fn long_paper(mut self, area: LongPaper) -> Self {
        self.long_paper = Some(area);
        self
    }

    /// Enables fixed-area mode (no auto size/deskew; up to 600 DPI).
    pub fn fixed_area(mut self, area: FixedArea) -> Self {
        self.fixed_area = Some(area);
        self
    }

    /// The explicit scan area in pixels, if not in automatic mode.
    fn area_pixels(&self) -> Option<(u32, u32)> {
        match (self.long_paper, self.fixed_area) {
            (Some(lp), _) => Some(lp.pixels(self.resolution_dpi)),
            (None, Some(fa)) => Some(fa.pixels(self.resolution_dpi)),
            (None, None) => None,
        }
    }
}

/// `SSP` (set scan parameters).
///
/// * Automatic size: `AREA=ATDSKW` (auto size + hardware deskew), `LONG=OFF`.
/// * Long paper: `AREA=NORMAL` (explicit area, given in `XSC`), `LONG=ON`,
///   as Brother's driver does (it also disables auto deskew then).
/// * Fixed area: `AREA=NORMAL`, `LONG=OFF` (not captured from Brother's
///   driver; probed: the scanner accepts it, also at 400/600 DPI).
pub fn set_scan_parameters_command(settings: &ScanSettings) -> Vec<u8> {
    let reso = format!("{0},{0}", settings.resolution_dpi);
    let brit = settings.brightness.to_string();
    let cont = settings.contrast.to_string();
    let (area, long) = match (settings.long_paper, settings.fixed_area) {
        (Some(_), _) => ("NORMAL", "ON"),
        (None, Some(_)) => ("NORMAL", "OFF"),
        (None, None) => ("ATDSKW", "OFF"),
    };
    encode_command(
        "SSP",
        &[
            ("OS", "LNX"),
            ("PSRC", "ADF"),
            ("RESO", &reso),
            ("CLR", "C24BIT"),
            ("AREA", area),
            ("MRGN", "0,0,0,0"),
            ("DPLX", "OFF"),
            ("BRIT", &brit),
            ("CONT", &cont),
            ("COMP", "JPEG"),
            ("JSF", "420"),
            ("IPRC", "NORMAL"),
            ("PTYPE", "NORMAL"),
            ("PAGE", "0"),
            ("LONG", long),
            ("CARR", "OFF"),
            ("RMGC", "OFF"),
            ("DTDF", "OFF"),
            ("DT4V", "OFF"),
            ("DSKW", "OFF"),
            ("LSMD", "OFF"),
            ("RMBP", "OFF"),
            ("RMMR", "OFF"),
            ("GMMA", "OFF"),
            ("TONE", "ON"),
            ("QTFD", "OFF"),
            ("ATCN", "OFF"),
            ("ATCRP", "OFF"),
            ("USER", ""),
        ],
    )
}

/// Whether a bulk reply acknowledges an `SSP` command.
pub fn is_ssp_ack(reply: &[u8]) -> bool {
    reply.starts_with(b"\x00SSP")
}

/// `XSC` (execute scan): starts feeding. In long-paper and fixed-area mode
/// the area is explicit: `AREA=left,top,right,bottom` in pixels.
pub fn execute_scan_command(settings: &ScanSettings) -> Vec<u8> {
    let reso = format!("{0},{0}", settings.resolution_dpi);
    let area = match settings.area_pixels() {
        None => "ATDSKW".to_owned(),
        Some((w, h)) => format!("0,0,{w},{h}"),
    };
    encode_command("XSC", &[("RESO", &reso), ("AREA", &area), ("MODE", "NORMAL")])
}

/// One classified bulk-IN transfer of the image stream. Control packets are
/// recognised by their exact length and first two bytes; anything else is
/// JPEG payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamPacket<'a> {
    /// `00 02 01 00 … width(u32 LE)` (14 bytes). Sent at the start of a page
    /// *and* before every further 512 KiB block of the same page: it is not
    /// a page boundary.
    BlockHeader { width: u32 },
    /// `00 11 01 00 a(u32 LE) b(u32 LE)` (12 bytes): page geometry.
    PageGeometry { a: u32, b: u32 },
    /// `00 21 01 00` (4 bytes).
    PageEnd,
    /// `00 20` (2 bytes): the job is finished.
    JobEnd,
    /// JPEG bytes.
    Data(&'a [u8]),
}

fn u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Classifies one bulk transfer of the image stream.
pub fn classify_packet(packet: &[u8]) -> StreamPacket<'_> {
    match (packet.len(), packet.first(), packet.get(1)) {
        (2, Some(0x00), Some(0x20)) => StreamPacket::JobEnd,
        (4, Some(0x00), Some(0x21)) => StreamPacket::PageEnd,
        (12, Some(0x00), Some(0x11)) => {
            StreamPacket::PageGeometry { a: u32_le(&packet[4..8]), b: u32_le(&packet[8..12]) }
        }
        (14, Some(0x00), Some(0x02)) => {
            StreamPacket::BlockHeader { width: u32_le(&packet[10..14]) }
        }
        _ => StreamPacket::Data(packet),
    }
}

/// Reassembles one job's image stream into per-page JPEG files.
///
/// Pages end at the page-end or job-end marker (several sheets in the
/// feeder become several pages). Block headers inside a page are skipped.
/// If the geometry footer gives a smaller height than the JPEG header, the
/// header is corrected.
#[derive(Debug, Default)]
pub struct PageAssembler {
    current: Vec<u8>,
    pages: Vec<Vec<u8>>,
    geometry: Option<(u32, u32)>,
    finished: bool,
}

impl PageAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one bulk transfer. Returns `true` once the job-end marker has
    /// been seen.
    pub fn push(&mut self, packet: &[u8]) -> bool {
        match classify_packet(packet) {
            StreamPacket::JobEnd => {
                log::debug!("job end marker");
                self.flush_page();
                self.finished = true;
            }
            StreamPacket::PageEnd => {
                log::debug!("page end marker");
                self.flush_page();
            }
            StreamPacket::PageGeometry { a, b } => {
                log::debug!("page geometry footer: {a} x {b}");
                if self.current.is_empty() {
                    // Footer after the page end: fix up the finished page.
                    if let Some(page) = self.pages.last_mut() {
                        fix_height_from_footer(page, a, b);
                    }
                } else {
                    self.geometry = Some((a, b));
                }
            }
            StreamPacket::BlockHeader { width } => {
                log::trace!(
                    "image block header (width {width}, {} bytes so far)",
                    self.current.len()
                );
            }
            StreamPacket::Data(bytes) => self.current.extend_from_slice(bytes),
        }
        self.finished
    }

    /// Whether the job-end marker has been received.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    fn flush_page(&mut self) {
        if !self.current.is_empty() {
            let raw = std::mem::take(&mut self.current);
            let mut page = trim_to_jpeg(&raw).to_vec();
            if let Some((a, b)) = self.geometry.take() {
                fix_height_from_footer(&mut page, a, b);
            }
            self.pages.push(page);
        }
    }

    /// All pages, including a trailing page without end marker.
    pub fn into_pages(mut self) -> Vec<Vec<u8>> {
        self.flush_page();
        self.pages
    }
}

/// Trims framing bytes around a JPEG: from the first SOI (`FF D8 FF`) to the
/// last EOI (`FF D9`). Returns the input unchanged if either is missing.
pub fn trim_to_jpeg(data: &[u8]) -> &[u8] {
    let Some(start) = data.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]) else {
        return data;
    };
    match data[start..].windows(2).rposition(|w| w == [0xFF, 0xD9]) {
        Some(end) => &data[start..start + end + 2],
        None => data,
    }
}

/// Lowers the JPEG frame height to the footer's, accepting either field
/// order (whichever field equals the JPEG width marks the other as height).
fn fix_height_from_footer(page: &mut [u8], a: u32, b: u32) {
    let Some((width, height, _)) = jpeg::frame_size(page) else { return };
    let footer_height = if a == width {
        b
    } else if b == width {
        a
    } else {
        return;
    };
    if footer_height > 0 && footer_height < height {
        log::debug!("JPEG height {height} -> {footer_height} (geometry footer)");
        jpeg::set_height(page, footer_height);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Byte-exact frames captured from Brother's driver. Encoding must never
    /// drift from these.
    const CAPTURED_SSP: &[u8] = b"\x1bSSP\nOS=LNX\nPSRC=ADF\nRESO=300,300\nCLR=C24BIT\n\
AREA=ATDSKW\nMRGN=0,0,0,0\nDPLX=OFF\nBRIT=50\nCONT=50\nCOMP=JPEG\nJSF=420\nIPRC=NORMAL\n\
PTYPE=NORMAL\nPAGE=0\nLONG=OFF\nCARR=OFF\nRMGC=OFF\nDTDF=OFF\nDT4V=OFF\nDSKW=OFF\nLSMD=OFF\n\
RMBP=OFF\nRMMR=OFF\nGMMA=OFF\nTONE=ON\nQTFD=OFF\nATCN=OFF\nATCRP=OFF\nUSER=\n\x80";
    const CAPTURED_XSC: &[u8] = b"\x1bXSC\nRESO=300,300\nAREA=ATDSKW\nMODE=NORMAL\n\x80";
    const CAPTURED_CKD: &[u8] = b"\x1bCKD\nPSRC=ADF\n\x80";

    /// A small real JPEG (synthetic content).
    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let img = image::GrayImage::from_fn(width, height, |x, y| {
            image::Luma([((x * 7 + y * 13) % 251) as u8])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    }

    #[test]
    fn commands_match_captured_frames() {
        let settings = ScanSettings::new();
        assert_eq!(set_scan_parameters_command(&settings), CAPTURED_SSP);
        assert_eq!(execute_scan_command(&settings), CAPTURED_XSC);
        assert_eq!(check_document_command(), CAPTURED_CKD);
    }

    #[test]
    fn long_paper_commands() {
        let settings = ScanSettings::new().long_paper(LongPaper::MAX);
        let ssp = String::from_utf8_lossy(&set_scan_parameters_command(&settings)).into_owned();
        let auto = String::from_utf8_lossy(CAPTURED_SSP).into_owned();
        // Only AREA and LONG differ from the captured automatic-size frame.
        assert_eq!(ssp.replace("AREA=NORMAL", "AREA=ATDSKW").replace("LONG=ON", "LONG=OFF"), auto);
        assert_eq!(
            execute_scan_command(&settings),
            b"\x1bXSC\nRESO=300,300\nAREA=0,0,2550,21600\nMODE=NORMAL\n\x80"
        );
    }

    #[test]
    fn fixed_area_commands() {
        let settings = ScanSettings::new().resolution(600).fixed_area(FixedArea::MAX);
        let ssp = String::from_utf8_lossy(&set_scan_parameters_command(&settings)).into_owned();
        let auto = String::from_utf8_lossy(CAPTURED_SSP).into_owned();
        assert_eq!(ssp.replace("AREA=NORMAL", "AREA=ATDSKW").replace("RESO=600,600", "RESO=300,300"), auto);
        assert_eq!(
            execute_scan_command(&settings),
            b"\x1bXSC\nRESO=600,600\nAREA=0,0,5100,8400\nMODE=NORMAL\n\x80"
        );
    }

    #[test]
    fn settings_builder_clamps() {
        let s = ScanSettings::new().brightness(250).contrast(70).resolution(200);
        assert_eq!((s.brightness, s.contrast, s.resolution_dpi), (100, 70, 200));
    }

    #[test]
    fn paper_sensor_reply() {
        assert!(paper_present(&[0x00, 0x01]));
        assert!(!paper_present(&[0x00, 0x00]));
        assert!(!paper_present(&[0x00]));
    }

    #[test]
    fn classifies_control_packets() {
        assert_eq!(classify_packet(&[0x00, 0x20]), StreamPacket::JobEnd);
        assert_eq!(classify_packet(&[0x00, 0x21, 0x01, 0x00]), StreamPacket::PageEnd);
        let geometry = [0x00, 0x11, 0x01, 0x00, 0x68, 0x10, 0, 0, 0x86, 0x03, 0, 0];
        assert_eq!(classify_packet(&geometry), StreamPacket::PageGeometry { a: 4200, b: 902 });
        let mut header = [0u8; 14];
        header[1] = 0x02;
        header[10..14].copy_from_slice(&902u32.to_le_bytes());
        assert_eq!(classify_packet(&header), StreamPacket::BlockHeader { width: 902 });
        assert!(matches!(classify_packet(&[0xFF, 0xD8]), StreamPacket::Data(_)));
    }

    #[test]
    fn block_headers_do_not_split_a_page() {
        let page = jpeg(64, 400);
        let mut header = [0u8; 14];
        header[1] = 0x02;
        let mut assembler = PageAssembler::new();
        for block in page.chunks(1024) {
            assembler.push(&header);
            assembler.push(block);
        }
        assembler.push(&[0x00, 0x21, 0x01, 0x00]);
        assert!(assembler.push(&[0x00, 0x20]));
        assert_eq!(assembler.into_pages(), vec![page]);
    }

    #[test]
    fn splits_pages_and_trims_padding() {
        let (one, two) = (jpeg(32, 32), jpeg(48, 16));
        let mut assembler = PageAssembler::new();
        let mut padded = vec![0, 0];
        padded.extend(&one);
        padded.extend([0, 0, 0]);
        assembler.push(&padded);
        assembler.push(&[0x00, 0x21, 0x01, 0x00]);
        assembler.push(&two);
        assembler.push(&[0x00, 0x20]);
        assert_eq!(assembler.into_pages(), vec![one, two]);
    }

    #[test]
    fn footer_lowers_jpeg_height_in_either_order() {
        for footer_after_end in [false, true] {
            let mut assembler = PageAssembler::new();
            let mut footer = vec![0x00, 0x11, 0x01, 0x00];
            footer.extend(300u32.to_le_bytes());
            footer.extend(64u32.to_le_bytes());
            assembler.push(&jpeg(64, 400));
            if footer_after_end {
                assembler.push(&[0x00, 0x21, 0x01, 0x00]);
                assembler.push(&footer);
            } else {
                assembler.push(&footer);
                assembler.push(&[0x00, 0x21, 0x01, 0x00]);
            }
            let pages = assembler.into_pages();
            assert_eq!(jpeg::frame_size(&pages[0]).map(|(w, h, _)| (w, h)), Some((64, 300)));
        }
    }

    #[test]
    fn trim_keeps_unframed_data() {
        assert_eq!(trim_to_jpeg(&[1, 2, 3]), &[1, 2, 3]);
    }

    #[test]
    fn long_paper_pixels() {
        assert_eq!(LongPaper::MAX.pixels(300), (2550, 21600));
        assert_eq!(LongPaper { width_mm: 80.0, max_length_mm: 500.0 }.pixels(200), (630, 3937));
    }
}
