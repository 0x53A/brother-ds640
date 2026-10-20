//! Lists the DS-640 scanners connected to this machine.
//!
//!     cargo run --example list

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> brother_ds640::Result<()> {
    let devices = brother_ds640::list_devices()?;
    if devices.is_empty() {
        println!("no Brother DS-640 found");
    }
    for d in devices {
        let serial = d.serial.as_deref().unwrap_or("(serial not readable: check permissions)");
        println!("bus {:03} device {:03}  serial {serial}", d.bus, d.address);
    }
    Ok(())
}
