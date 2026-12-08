//! Tableaux des tailles de l'enveloppe : formes de la tranche 1 (canoniques), puis formes
//! compressées de la tranche 2 avec leurs leviers et le verdict de la cible.
//!
//! `cargo run -p mx-crypto --example surcout`

mod compressed;
#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
mod reference;
mod table;

use std::process::ExitCode;

fn run() -> Result<String, String> {
    let canonical = table::rows().map_err(|error| error.to_string())?;
    let mut out = table::render(&canonical);
    out.push_str("\nFormes compressées (tranche 2)\n");
    let rows = compressed::rows()?;
    out.push_str(&compressed::render(&rows));
    out.push_str(&compressed::render_levers(&rows, &compressed::levers()?));
    out.push_str(&compressed::render_verdict(&rows));
    Ok(out)
}

fn main() -> ExitCode {
    match run() {
        Ok(out) => {
            print!("{out}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
