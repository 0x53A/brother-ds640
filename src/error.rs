//! Error type of the driver.

use std::time::Duration;

/// Everything that can go wrong talking to the scanner.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No DS-640 on the USB bus (or not the requested one).
    #[error("Brother DS-640 not found on the USB bus")]
    NotFound,
    /// The device exists but another program (or a kernel driver that could
    /// not be detached) holds its interface.
    #[error("the scanner is in use by another program")]
    Busy,
    /// The current user may not open the device: see the udev rule in
    /// `contrib/`.
    #[error(
        "no permission to open the scanner (install the udev rule, or check the user's groups)"
    )]
    Access,
    /// A libusb call failed at a protocol step.
    #[error("USB error during {step}: {source}")]
    Usb {
        step: &'static str,
        #[source]
        source: rusb::Error,
    },
    /// The scanner replied something unexpected.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The scan started but no image data arrived: the paper was not fed
    /// (not inserted far enough, or not against the left guide).
    #[error("the scanner did not feed the paper (no image data within {0:?})")]
    NoFeed(Duration),
    /// The image stream stopped after some data (jam, unplugged mid-scan).
    #[error("image stream stopped after {bytes} bytes: {source}")]
    StreamStalled {
        bytes: usize,
        #[source]
        source: rusb::Error,
    },
    /// The scan could not be decoded (when repairing a page).
    #[cfg(feature = "repair")]
    #[error("cannot decode the scanned image: {0}")]
    Decode(#[source] image::ImageError),
}

impl Error {
    /// True when the device is gone: re-open it (or wait for it) to go on.
    pub fn is_disconnect(&self) -> bool {
        let gone = |e: &rusb::Error| matches!(e, rusb::Error::NoDevice | rusb::Error::Io);
        match self {
            Self::NotFound => true,
            Self::Usb { source, .. } | Self::StreamStalled { source, .. } => gone(source),
            _ => false,
        }
    }

    /// Maps a libusb error at `step`, recognising "busy" and "access".
    pub(crate) fn usb(step: &'static str) -> impl FnOnce(rusb::Error) -> Error {
        move |source| match source {
            rusb::Error::Busy => Error::Busy,
            rusb::Error::Access => Error::Access,
            source => Error::Usb { step, source },
        }
    }
}

/// Result type of the driver.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_usb_errors() {
        assert!(matches!(Error::usb("x")(rusb::Error::Busy), Error::Busy));
        assert!(matches!(Error::usb("x")(rusb::Error::Access), Error::Access));
        let gone = Error::usb("read")(rusb::Error::NoDevice);
        assert!(gone.is_disconnect());
        assert!(!Error::usb("read")(rusb::Error::Timeout).is_disconnect());
        assert!(Error::NotFound.is_disconnect());
        assert!(!Error::NoFeed(Duration::from_secs(15)).is_disconnect());
    }
}
