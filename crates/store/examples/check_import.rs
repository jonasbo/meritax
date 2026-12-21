//! Dry run of the import: `cargo run --example check_import -- <transacties.json>`.
//! Works in memory and prints counts only, never amounts or names.

use meritax_store::{Store, import_transacties};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("give the file to check")?;
    let mut store = Store::open_in_memory()?;
    let report = import_transacties(&mut store, path.as_ref())?;
    let ok = report.positions.iter().filter(|p| p.ok).count();
    println!(
        "{ok} of {} positions match, {} trades need an exchange rate",
        report.positions.len(),
        report.needs_review.len()
    );
    Ok(())
}
