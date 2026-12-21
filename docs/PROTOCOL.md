# Brother DS-640 USB protocol (reverse-engineered)

This document describes the protocol that this crate implements. It was
reconstructed from USB captures of Brother's Linux driver (brscan5) and from
disassembling its scan library. Only the paths described here have been
observed on a device; everything else is unknown.

The I/O-free part (command encoding, stream framing) lives in
[`src/protocol.rs`](../src/protocol.rs) and the USB exchanges in
[`src/device.rs`](../src/device.rs).

## Device

| Item | Value |
|---|---|
| Vendor / product | `04f9:0468` (Brother DS-640) |
| Scanner interface | 1 (any kernel driver bound to it is detached) |
| Bulk OUT (commands) | `0x04` |
| Bulk IN (replies and image data) | `0x83` |

## Sessions

Every exchange is wrapped in a session, opened and closed with vendor
control-IN requests to the device:

| Request | `bRequest` | `wValue` | `wIndex` | Reply |
|---|---|---|---|---|
| Open session | `0x01` | `0x0002` | `0` | ≥ 5 bytes (contents not interpreted) |
| Close session | `0x02` | `0x0002` | `0` | ≥ 5 bytes |

The driver closes the session on every exit path (an RAII guard in
`device.rs`). A session left open after an error can wedge the device until
it is power-cycled.

## Command frames

```
ESC <NAME> LF  (<KEY>=<VALUE> LF)*  0x80
```

`protocol::encode_command` builds them. Unit tests compare the encoded
frames byte for byte with the captured ones.

### `CKD`: check document (paper sensor)

```
\x1bCKD\nPSRC=ADF\n\x80
```

Reply (bulk IN): byte 0 is `0x00`; byte 1 is `0x01` when paper is in the
feeder slot (`protocol::paper_present`).

### `SSP`: set scan parameters

```
\x1bSSP\n
OS=LNX\n  PSRC=ADF\n  RESO=300,300\n  CLR=C24BIT\n  AREA=ATDSKW\n  MRGN=0,0,0,0\n
DPLX=OFF\n  BRIT=50\n  CONT=50\n  COMP=JPEG\n  JSF=420\n  IPRC=NORMAL\n  PTYPE=NORMAL\n
PAGE=0\n  LONG=OFF\n  CARR=OFF\n  RMGC=OFF\n  DTDF=OFF\n  DT4V=OFF\n  DSKW=OFF\n
LSMD=OFF\n  RMBP=OFF\n  RMMR=OFF\n  GMMA=OFF\n  TONE=ON\n  QTFD=OFF\n  ATCN=OFF\n
ATCRP=OFF\n  USER=\n
\x80
```

(Shown wrapped; the real frame has no spaces.) Meaning, as far as known:

- `RESO`: resolution in DPI (`ScanSettings::resolution`).
- `CLR=C24BIT`: 24-bit colour.
- `AREA=ATDSKW`: automatic size detection with hardware deskew.
- `COMP=JPEG`, `JSF=420`: JPEG with 4:2:0 chroma subsampling.
- `BRIT` / `CONT`: brightness and contrast, 0–100, where 50 is neutral
  (`ScanSettings::brightness`, `ScanSettings::contrast`).
- `LONG`: long-paper mode (see below).

The meaning of the other keys has not been explored; the crate always sends
the captured values.

Reply: a bulk-IN acknowledgement starting with `\x00SSP` (38 bytes
observed; `protocol::is_ssp_ack`).

### `XSC`: execute scan

```
\x1bXSC\nRESO=300,300\nAREA=ATDSKW\nMODE=NORMAL\n\x80
```

The motor feeds the paper and the image stream starts on `0x83`.

## Long-paper mode

Automatic size (`AREA=ATDSKW`) caps the page at 14 in (355.6 mm, 4200 px at
300 DPI). A longer document is cut off, and the scanner reports an error.
Brother's scan library (`libLxBsScanCoreApi.so`) handles long documents as
follows; this was determined by disassembling its v2 command builders.

| Function | Finding |
|---|---|
| `CCmdString_v2::MakeLongPaperModeString(bool)` | emits `LONG=ON` / `LONG=OFF` |
| `CCmdString_v2::MakeScanAreaString` (SSP) | `AREA=` is `FULL`, `OVER`, `AUTO`, `ATDSKW` or `NORMAL` (types 1–4, else) |
| `CCmdString_v2::MakeLastScanAreaString` (XSC) | keyword as above, or `left,top,right,bottom` in pixels for a fixed area |
| `CScanParam::ConvertParameter_ScanArea` | auto size → `ATDSKW`/`AUTO`; fixed paper types (long paper = 0x17/0x18) → `NORMAL` |
| `CAdjustScanSetting::ConvertUserSetting_LongPaper` | long paper turns auto deskew and other auto features off |
| `CScanArea::GetLongPaperSizePixel` | default 863.00 mm, overridden by the device's reported maximum (DS-640: 1828.8 mm) |

Resulting commands (`ScanSettings::new().long_paper(LongPaper::MAX)`):

```
SSP: … AREA=NORMAL … LONG=ON …          (all other keys unchanged)
XSC: RESO=300,300  AREA=0,0,2550,21600  MODE=NORMAL     (215.9 mm × 1828.8 mm)
```

Brother documents long paper as ≤ 300 DPI and simplex only;
`Scanner::scan` rejects higher resolutions in this mode. A shorter document
simply ends where the paper ends. The JPEG header always declares the fixed
length; see [Truncated JPEGs](#observed-output-truncated-jpegs).

## Fixed area (above 300 DPI)

Automatic size (`AREA=ATDSKW`) accepts only 100, 150, 200 and 300 DPI: the
`SSP` acknowledgement rejects anything else (probed). With `AREA=NORMAL` the
scanner also accepts 400 and 600 DPI. `FixedArea` sends the long-paper
frames with `LONG=OFF` and an area of at most 14 in
(`ScanSettings::new().resolution(600).fixed_area(FixedArea::MAX)`):

```
SSP: … RESO=600,600 … AREA=NORMAL … LONG=OFF …
XSC: RESO=600,600  AREA=0,0,5100,8400  MODE=NORMAL      (215.9 mm × 355.6 mm)
```

This combination was not captured from Brother's driver; it was probed and
verified with paper at 600 DPI. There is no hardware deskew and the page is
the full feeder width, so the caller crops. As in long-paper mode, the JPEG
header declares the full area length.

Probed with `SSP` only: colour and greyscale accept only `COMP=JPEG`;
`JSF=444` is acknowledged but the output stays 4:2:0.

## Paper feeding

The paper sensor sits on the **left** of the feed slot. Documents must be
aligned against the left guide, or the sensor doesn't detect them and the
motor doesn't feed.

## Image stream

The stream is read in bulk transfers of up to 256 KiB, each with a 15 s
timeout by default (feeding takes time; `Timeouts::stream`). Control packets
are recognised by their exact transfer length and their first two bytes
(`protocol::classify_packet`). Everything else is JPEG payload.

| Length | Prefix | Meaning | Payload |
|---|---|---|---|
| 14 | `00 02` | Block header | bytes 10..14: width (u32 LE) |
| 12 | `00 11` | Page geometry | two u32 LE at bytes 4..8 and 8..12 |
| 4 | `00 21` | Page end | — |
| 2 | `00 20` | Job end | — |
| other | — | JPEG data | appended to the current page |

The block header is sent at the start of a page **and before every further
512 KiB of the same page**: it is not a page boundary. Treating it as one
splits long pages into broken fragments.

`protocol::PageAssembler` splits the stream into pages at the page-end and
job-end markers. It then trims each page to the range from the first
`FF D8 FF` (SOI) to the last `FF D9` (EOI), which removes framing padding.
With several sheets in the feeder, each sheet becomes a separate page.

## Observed output: truncated JPEGs

The scanner writes the **maximum page height** into the JPEG frame header,
then encodes only the rows the paper actually covered:

- automatic size: 4200 rows (14 in at 300 DPI);
- long paper: 22200 rows.

For example, one test receipt declared 902×4200 but encoded 902×3785;
another, in long-paper mode, declared 2550×22200 but encoded 2550×4994.

Decoders pad the missing rows by repeating the last decoded line. That looks
like a striped grey area below the document, which is easy to mistake for
the scanner's backing. The geometry footer has not been observed to carry
the real height reliably (the assembler uses it only when it is smaller than
the header), so the crate offers a decode-based repair instead:
`Page::repair` (feature `repair`) decodes the page, finds the padding (at
least 32 rows byte-identical to the row 1, 8 or 16 lines above them, which
real sensor data never produces), and rewrites the frame height
(`jpeg::set_height`). Repairing early also bounds memory for later
processing: a padded long-paper page decodes to about 170 MB.
