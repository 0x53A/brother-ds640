//! Userspace USB driver for the **Brother DS-640** mobile document scanner.
//!
//! An unofficial driver, written from USB captures of Brother's Linux
//! driver; not affiliated with or endorsed by Brother Industries. It talks
//! to the scanner directly through libusb: no kernel module, no SANE, no
//! vendor software.
//!
//! ```no_run
//! use brother_ds640::{LongPaper, ScanSettings, Scanner};
//! use std::sync::atomic::AtomicBool;
//! use std::time::Duration;
//!
//! # fn main() -> brother_ds640::Result<()> {
//! let scanner = Scanner::open_first()?;
//! let stop = AtomicBool::new(false);
//! if scanner.wait_for_document(Duration::from_millis(500), Duration::from_secs(1), &stop)? {
//!     // Receipts can be longer than 14 in: allow up to 1.83 m.
//!     let settings = ScanSettings::new().long_paper(LongPaper::MAX);
//!     # #[allow(unused_mut)]
//!     for (i, mut page) in scanner.scan(&settings)?.into_iter().enumerate() {
//!         #[cfg(feature = "repair")]
//!         page.repair()?; // fix the truncated JPEG header
//!         std::fs::write(format!("page-{i}.jpg"), page.jpeg()).unwrap();
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! | Item | |
//! |---|---|
//! | [`Scanner`], [`list_devices`] | opening the device, paper sensor, scanning |
//! | [`ScanSettings`], [`LongPaper`], [`FixedArea`] | scan parameters |
//! | [`Page`] | a scanned page (JPEG) and its repair |
//! | [`protocol`] | the wire protocol without I/O (commands, stream framing) |
//! | [`jpeg`] | JPEG frame-header helpers |
//!
//! Features: `repair` (default) decodes pages to fix their headers;
//! `vendored` builds libusb from source.
//!
//! See `docs/PROTOCOL.md` for the protocol and `contrib/` for a udev rule
//! that lets non-root users open the scanner.

mod device;
mod error;
pub mod jpeg;
mod page;
pub mod protocol;
#[cfg(feature = "repair")]
pub mod repair;

pub use device::{DeviceInfo, Scanner, Timeouts, list_devices};
pub use error::{Error, Result};
pub use page::Page;
pub use protocol::{FixedArea, LongPaper, ScanSettings};
