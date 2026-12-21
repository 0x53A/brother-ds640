# brother-ds640

A userspace USB driver, written in Rust, for the **Brother DS-640** mobile document scanner.

It talks to the scanner directly through libusb, with no kernel module, SANE
backend or vendor software. You can use it to build your own scanning tools
on Linux, including headless machines such as a Raspberry Pi.

> **Unofficial.** This project is not affiliated with or endorsed by Brother
> Industries. The protocol was reverse-engineered from USB captures of
> Brother's Linux driver. See [docs/PROTOCOL.md](docs/PROTOCOL.md).

## Features

- Opening the scanner, reading the paper sensor, and waiting for a document.
- Scanning in 24-bit colour JPEG, one page per sheet.
- Automatic page size with hardware deskew (up to 14 in), or **long-paper
  mode** for documents up to 1828.8 mm (long receipts).
- Brightness, contrast and resolution settings.
- Repair of the **truncated JPEGs** the scanner produces (see below).
- An I/O-free `protocol` module, so you can build other transports or tools
  on top of it.

## Quick start

```toml
[dependencies]
brother-ds640 = { git = "http://192.168.0.100:3000/edu/brother-ds640.git" }
```

```rust,no_run
use brother_ds640::{LongPaper, ScanSettings, Scanner};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn main() -> brother_ds640::Result<()> {
    let scanner = Scanner::open_first()?;
    let stop = AtomicBool::new(false); // set it from another thread to stop waiting

    // Poll the sensor every 500 ms; once it sees paper, wait 1 s for the
    // hand-fed sheet to settle.
    if scanner.wait_for_document(Duration::from_millis(500), Duration::from_secs(1), &stop)? {
        let settings = ScanSettings::new().long_paper(LongPaper::MAX);
        for (i, mut page) in scanner.scan(&settings)?.into_iter().enumerate() {
            page.repair()?; // fix the truncated JPEG header
            std::fs::write(format!("page-{i}.jpg"), page.jpeg()).expect("write page");
        }
    }
    Ok(())
}
```

### Examples

```sh
cargo run --example list                    # connected scanners and their serials
cargo run --example sensor                  # print paper-sensor changes
cargo run --example scan -- --long-paper ./scans   # scan every inserted document
cargo run --example scan -- --once          # scan one document and exit
```

To see the driver's logs (it uses the [`log`](https://crates.io/crates/log)
facade), plug in a logger such as `env_logger` in your application.

## Requirements and setup

- Linux with libusb 1.0 (`sudo apt install libusb-1.0-0-dev pkg-config`),
  or enable the `vendored` feature to build libusb from source, which is handy
  when cross-compiling.
- Rust 1.88 or newer.

### Permissions

By default only root can open USB devices. Install the udev rule from
[contrib/](contrib/60-brother-ds640.rules). It grants access to the
logged-in desktop user and to the `scanner` group, and turns off USB
autosuspend for the scanner:

```sh
sudo cp contrib/60-brother-ds640.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
sudo usermod -aG scanner "$USER"   # for headless/service users; log in again
```

Then unplug and replug the scanner.

## Things to know

- **Insert paper against the left guide.** The paper sensor is on the
  left side of the feed slot. A sheet inserted elsewhere is not detected and
  is not fed.
- **The scanner produces truncated JPEGs.** The header declares the maximum
  page height (4200 rows in automatic mode, 22200 in long-paper mode), but
  only the rows the paper covered are encoded. Decoders pad the rest with a
  grey/striped area. `Page::repair` (feature `repair`, on by default) decodes
  the page once and rewrites the header to the real height. Without that
  feature, the raw bytes are left for you to handle.
- **Long-paper mode** is limited to 300 DPI and has no hardware deskew;
  `Scanner::scan` rejects higher resolutions in this mode. Shorter documents
  end where the paper ends.
- **One program at a time.** If another process (SANE, Brother's driver,
  another app) has the device open, you get `Error::Busy`.
- **`Error::NoFeed`** means the sensor saw paper but the motor didn't take
  it, usually because the sheet wasn't pushed in far enough. Your app can
  retry. `Error::is_disconnect()` tells you when the device went away.
- **Verified modes.** Colour simplex at 300 DPI (automatic size) and 600 DPI
  (`FixedArea`) have been tested on a device. Automatic size accepts only
  100/150/200/300 DPI; 400 and 600 need `FixedArea` (no hardware deskew, the
  caller crops). Other combinations are sent as-is.

## Cargo features

| Feature | Default | Effect |
|---|---|---|
| `repair` | yes | `Page::repair` and the `repair` module (pulls in `image` with only the JPEG codec) |
| `vendored` | no | builds libusb from source (`rusb/vendored`) |

## Crate layout

| Module | Contents |
|---|---|
| `Scanner`, `list_devices` | opening the device, paper sensor, scanning (`src/device.rs`) |
| `ScanSettings`, `LongPaper` | scan parameters |
| `Page` | a scanned page and its repair |
| `protocol` | wire protocol without I/O: commands, stream classification, `PageAssembler` |
| `jpeg` | JPEG frame-header helpers (`frame_size`, `set_height`) |
| `repair` | truncation detection on decoded images |

The tests (`cargo test`, plus `cargo test --no-default-features`) check the
protocol encoding byte for byte against captured frames, and check the
repair against synthetic pages. They need no hardware.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution you intentionally
submit for inclusion in this work, as defined in the Apache-2.0 license, is
dual licensed as above, without any additional terms or conditions.
