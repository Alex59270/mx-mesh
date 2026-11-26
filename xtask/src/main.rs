//! Outil de développement du workspace : `cargo run -p xtask -- check-deps` contrôle la
//! règle de dépendance du cœur (D-035, D-025). Il n'appartient ni au cœur ni à
//! l'architecture et n'est la dépendance d'aucun crate.
#![forbid(unsafe_code)]

mod calls;
mod metadata;
mod rules;

use std::path::PathBuf;
use std::process::ExitCode;

use metadata::Workspace;

const USAGE: &str = "usage : cargo run -p xtask -- check-deps [--manifest-path <Cargo.toml>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let manifest = match args.as_slice() {
        ["check-deps"] => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml"),
        ["check-deps", "--manifest-path", path] => PathBuf::from(path),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    let violations = match Workspace::load(&manifest).and_then(|workspace| rules::check(&workspace))
    {
        Ok(violations) => violations,
        Err(error) => {
            eprintln!("check-deps : {error}");
            return ExitCode::from(2);
        }
    };
    if violations.is_empty() {
        println!("check-deps : OK");
        return ExitCode::SUCCESS;
    }
    for violation in &violations {
        eprintln!("{violation}");
    }
    eprintln!("check-deps : {} violation(s)", violations.len());
    ExitCode::FAILURE
}
