# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/).

## [0.1.0] - 2026-10-20

First release, extracted from the driver of the KOUBA receipt scanner.

### Added

- `Scanner`: open the first or a specific DS-640, read the paper sensor,
  wait for a document, scan the feeder into JPEG pages. Every operation
  runs in its own session, closed on all exit paths.
- `ScanSettings`: resolution, brightness, contrast, and long-paper mode
  (`LongPaper`, up to 1828.8 mm) for documents longer than 14 in.
- `Page::repair` (feature `repair`, default): fixes the truncated JPEG
  headers the scanner produces.
- `protocol`: I/O-free command encoding and stream reassembly, tested
  against captured frames.
- Examples `list`, `sensor` and `scan`; a udev rule in `contrib/`.
- Feature `vendored` to build libusb from source.
