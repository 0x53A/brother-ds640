//! Waits for a document, scans it and saves every page as a JPEG.
//!
//!     cargo run --example scan -- [--long-paper] [--once] [OUTPUT_DIR]
//!
//! `--long-paper` accepts documents up to 1.83 m (receipts longer than
//! 14 in); `--once` exits after the first document.

use brother_ds640::{Error, LongPaper, Page, ScanSettings, Scanner};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let long_paper = args.iter().any(|a| a == "--long-paper");
    let once = args.iter().any(|a| a == "--once");
    let out = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .map_or_else(|| PathBuf::from("."), PathBuf::from);

    if let Err(err) = run(&out, long_paper, once) {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run(out: &std::path::Path, long_paper: bool, once: bool) -> brother_ds640::Result<()> {
    let scanner = Scanner::open_first()?;
    let mut settings = ScanSettings::new();
    if long_paper {
        settings = settings.long_paper(LongPaper::MAX);
    }
    let stop = AtomicBool::new(false);
    loop {
        println!("waiting for a document (insert it against the left guide)...");
        if !scanner.wait_for_document(Duration::from_millis(500), Duration::from_secs(1), &stop)? {
            return Ok(());
        }
        match scanner.scan(&settings) {
            Ok(pages) => {
                let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                for (i, page) in pages.into_iter().enumerate() {
                    let page = repaired(page)?;
                    let path = out.join(format!("scan-{stamp}-{}.jpg", i + 1));
                    std::fs::write(&path, page.jpeg()).expect("writing the scan");
                    let (w, h) = page.declared_size().unwrap_or_default();
                    println!("saved {} ({w}x{h} px)", path.display());
                }
            }
            // Not fatal: the paper simply was not grabbed; try again.
            Err(err @ Error::NoFeed(_)) => eprintln!("{err}; reinsert the document"),
            Err(err) => return Err(err),
        }
        if once {
            return Ok(());
        }
        // Let the paper clear the feeder.
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Fixes the truncated JPEG header when the `repair` feature is enabled.
#[cfg_attr(not(feature = "repair"), allow(unused_mut))]
fn repaired(mut page: Page) -> brother_ds640::Result<Page> {
    #[cfg(feature = "repair")]
    page.repair()?;
    Ok(page)
}
