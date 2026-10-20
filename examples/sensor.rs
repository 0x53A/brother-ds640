//! Prints the paper sensor state whenever it changes (Ctrl+C to stop).
//!
//!     cargo run --example sensor

use brother_ds640::Scanner;
use std::time::Duration;

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> brother_ds640::Result<()> {
    let scanner = Scanner::open_first()?;
    println!("watching the paper sensor (insert paper against the left guide)");
    let mut last = None;
    loop {
        let loaded = scanner.is_paper_loaded()?;
        if last != Some(loaded) {
            println!("{}", if loaded { "paper loaded" } else { "no paper" });
            last = Some(loaded);
        }
        std::thread::sleep(Duration::from_millis(300));
    }
}
