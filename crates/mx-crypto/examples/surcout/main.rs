//! Tableau des tailles de l'enveloppe pour les deux opérations de référence.

mod reference;
mod table;

use std::process::ExitCode;

fn main() -> ExitCode {
    match table::rows() {
        Ok(rows) => {
            print!("{}", table::render(&rows));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
