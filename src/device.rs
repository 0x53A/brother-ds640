//! The scanner, through libusb.

use crate::error::{Error, Result};
use crate::page::Page;
use crate::protocol::{self, ScanSettings};
use rusb::{DeviceHandle, Direction, GlobalContext, Recipient, RequestType, request_type};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Size of each bulk read of the image stream.
const STREAM_CHUNK: usize = 256 * 1024;

/// A DS-640 found on the USB bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub bus: u8,
    pub address: u8,
    /// Serial number, when the device can be opened to read it.
    pub serial: Option<String>,
}

/// Lists the DS-640 scanners connected to this machine.
pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    let devices = rusb::devices().map_err(Error::usb("listing USB devices"))?;
    Ok(devices
        .iter()
        .filter(|d| {
            d.device_descriptor().is_ok_and(|desc| {
                desc.vendor_id() == protocol::VENDOR_BROTHER
                    && desc.product_id() == protocol::PRODUCT_DS640
            })
        })
        .map(|d| {
            let serial = d.device_descriptor().ok().and_then(|desc| {
                d.open().ok().and_then(|h| h.read_serial_number_string_ascii(&desc).ok())
            });
            DeviceInfo { bus: d.bus_number(), address: d.address(), serial }
        })
        .collect())
}

/// Timeouts of the different exchanges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// Session control requests.
    pub control: Duration,
    /// Commands and their replies.
    pub command: Duration,
    /// Each read of the image stream (the motor feeding the paper).
    pub stream: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            control: Duration::from_secs(2),
            command: Duration::from_secs(2),
            stream: Duration::from_secs(15),
        }
    }
}

/// An opened, claimed DS-640.
///
/// Every operation runs in its own scanner session, closed again even when
/// the operation fails (a session left open can wedge the device until it
/// is power-cycled).
pub struct Scanner {
    handle: DeviceHandle<GlobalContext>,
    timeouts: Timeouts,
}

impl std::fmt::Debug for Scanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let device = self.handle.device();
        f.debug_struct("Scanner")
            .field("bus", &device.bus_number())
            .field("address", &device.address())
            .field("timeouts", &self.timeouts)
            .finish()
    }
}

impl Scanner {
    /// Opens the first DS-640 found.
    pub fn open_first() -> Result<Self> {
        let device = rusb::devices()
            .map_err(Error::usb("listing USB devices"))?
            .iter()
            .find(|d| {
                d.device_descriptor().is_ok_and(|desc| {
                    desc.vendor_id() == protocol::VENDOR_BROTHER
                        && desc.product_id() == protocol::PRODUCT_DS640
                })
            })
            .ok_or(Error::NotFound)?;
        Self::claim(device.open().map_err(Error::usb("opening the device"))?)
    }

    /// Opens a specific scanner from [`list_devices`].
    pub fn open(info: &DeviceInfo) -> Result<Self> {
        let device = rusb::devices()
            .map_err(Error::usb("listing USB devices"))?
            .iter()
            .find(|d| d.bus_number() == info.bus && d.address() == info.address)
            .ok_or(Error::NotFound)?;
        Self::claim(device.open().map_err(Error::usb("opening the device"))?)
    }

    fn claim(handle: DeviceHandle<GlobalContext>) -> Result<Self> {
        if handle.kernel_driver_active(protocol::INTERFACE_SCANNER).unwrap_or(false) {
            handle
                .detach_kernel_driver(protocol::INTERFACE_SCANNER)
                .map_err(Error::usb("detaching the kernel driver"))?;
        }
        handle
            .claim_interface(protocol::INTERFACE_SCANNER)
            .map_err(Error::usb("claiming the scanner interface"))?;
        Ok(Self { handle, timeouts: Timeouts::default() })
    }

    /// Replaces the timeouts.
    pub fn with_timeouts(mut self, timeouts: Timeouts) -> Self {
        self.timeouts = timeouts;
        self
    }

    pub fn timeouts(&self) -> Timeouts {
        self.timeouts
    }

    /// Vendor control-IN session request; returns its 5-byte reply.
    fn session_request(&self, request: u8, step: &'static str) -> Result<[u8; 5]> {
        let mut buf = [0u8; 255];
        let req_type = request_type(Direction::In, RequestType::Vendor, Recipient::Device);
        let len = self
            .handle
            .read_control(
                req_type,
                request,
                protocol::SESSION_VALUE,
                0,
                &mut buf,
                self.timeouts.control,
            )
            .map_err(Error::usb(step))?;
        if len < 5 {
            return Err(Error::Protocol(format!("{step}: short reply ({len} bytes)")));
        }
        Ok([buf[0], buf[1], buf[2], buf[3], buf[4]])
    }

    fn session(&self) -> Result<Session<'_>> {
        self.session_request(protocol::REQ_SESSION_OPEN, "session open")?;
        Ok(Session { scanner: self, open: true })
    }

    fn write(&self, frame: &[u8], step: &'static str) -> Result<()> {
        let written = self
            .handle
            .write_bulk(protocol::EP_OUT, frame, self.timeouts.command)
            .map_err(Error::usb(step))?;
        if written != frame.len() {
            return Err(Error::Protocol(format!(
                "{step}: short write ({written}/{})",
                frame.len()
            )));
        }
        Ok(())
    }

    fn read(&self, buf: &mut [u8], step: &'static str) -> Result<usize> {
        self.handle.read_bulk(protocol::EP_IN, buf, self.timeouts.command).map_err(Error::usb(step))
    }

    /// Whether paper is in the feeder slot (the sensor is on the left side:
    /// documents must be inserted against the left guide).
    pub fn is_paper_loaded(&self) -> Result<bool> {
        let session = self.session()?;
        self.write(&protocol::check_document_command(), "paper sensor query")?;
        let mut reply = [0u8; 64];
        let len = self.read(&mut reply, "paper sensor reply")?;
        session.close()?;
        Ok(protocol::paper_present(&reply[..len]))
    }

    /// Waits until a document is inserted, polling the sensor every `poll`.
    ///
    /// After the sensor first sees paper, waits `settle` and checks again: a
    /// hand-fed document trips the sensor while it is still being pushed in.
    /// Returns `Ok(false)` if `stop` was set before a document arrived.
    pub fn wait_for_document(
        &self,
        poll: Duration,
        settle: Duration,
        stop: &AtomicBool,
    ) -> Result<bool> {
        while !stop.load(Ordering::Relaxed) {
            if self.is_paper_loaded()? {
                sleep_unless(settle, stop);
                if stop.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                if self.is_paper_loaded()? {
                    return Ok(true);
                }
            }
            sleep_unless(poll, stop);
        }
        Ok(false)
    }

    /// Feeds and scans what is in the feeder. Returns one page per sheet.
    ///
    /// The pages are JPEGs as the scanner sends them; see [`Page`] about
    /// their truncated headers and [`Page::repair`].
    pub fn scan(&self, settings: &ScanSettings) -> Result<Vec<Page>> {
        if settings.long_paper.is_some() && settings.resolution_dpi > 300 {
            return Err(Error::Protocol(
                "long paper requires a resolution of 300 DPI or less".into(),
            ));
        }
        let session = self.session()?;

        self.write(&protocol::set_scan_parameters_command(settings), "scan settings")?;
        let mut ack = [0u8; 256];
        let ack_len = self.read(&mut ack, "scan settings acknowledgement")?;
        if !protocol::is_ssp_ack(&ack[..ack_len]) {
            return Err(Error::Protocol(format!(
                "scan settings rejected: {:02x?}",
                &ack[..ack_len]
            )));
        }

        self.write(&protocol::execute_scan_command(settings), "start scan")?;
        log::debug!("scan started; waiting for the paper to feed");

        let mut assembler = protocol::PageAssembler::new();
        let mut chunk = vec![0u8; STREAM_CHUNK];
        let mut received = 0usize;
        while !assembler.is_finished() {
            let n = match self.handle.read_bulk(protocol::EP_IN, &mut chunk, self.timeouts.stream) {
                Ok(n) => n,
                Err(rusb::Error::Timeout) if received == 0 => {
                    return Err(Error::NoFeed(self.timeouts.stream));
                }
                Err(source) => return Err(Error::StreamStalled { bytes: received, source }),
            };
            received += n;
            assembler.push(&chunk[..n]);
        }
        log::debug!("scan complete: {received} bytes");
        session.close()?;
        Ok(assembler.into_pages().into_iter().map(Page::new).collect())
    }
}

fn sleep_unless(duration: Duration, stop: &AtomicBool) {
    let step = Duration::from_millis(50);
    let mut left = duration;
    while !left.is_zero() && !stop.load(Ordering::Relaxed) {
        let nap = left.min(step);
        std::thread::sleep(nap);
        left -= nap;
    }
}

/// RAII guard for a session. [`Session::close`] reports errors on the happy
/// path; on early returns the session is closed on drop.
struct Session<'a> {
    scanner: &'a Scanner,
    open: bool,
}

impl Session<'_> {
    fn close(mut self) -> Result<()> {
        self.open = false;
        self.scanner.session_request(protocol::REQ_SESSION_CLOSE, "session close").map(|_| ())
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        if self.open
            && let Err(err) =
                self.scanner.session_request(protocol::REQ_SESSION_CLOSE, "session close")
        {
            log::warn!("failed to close the scanner session after an error: {err}");
        }
    }
}
