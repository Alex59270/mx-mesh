//! `mx-console [--port <n>] [--scenarios <dossier>] [--exit-on-stdin-close]`.
#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;

use mx_console::Server;

const USAGE: &str =
    "usage : mx-console [--port <n>] [--scenarios <dossier>] [--exit-on-stdin-close]";
const DEFAULT_PORT: u16 = 8448;
/// Ceux du dépôt dont le binaire a été compilé.
const DEFAULT_SCENARIOS: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/mx-sim/scenarios");

struct Args {
    port: u16,
    scenarios: PathBuf,
    exit_on_stdin_close: bool,
}

fn args(mut raw: impl Iterator<Item = OsString>) -> Option<Args> {
    let mut args = Args {
        port: DEFAULT_PORT,
        scenarios: PathBuf::from(DEFAULT_SCENARIOS),
        exit_on_stdin_close: false,
    };
    while let Some(arg) = raw.next() {
        match arg.to_str()? {
            "--port" => args.port = raw.next()?.to_str()?.parse().ok()?,
            "--scenarios" => args.scenarios = PathBuf::from(raw.next()?),
            "--exit-on-stdin-close" => args.exit_on_stdin_close = true,
            _ => return None,
        }
    }
    Some(args)
}

fn run(args: &Args) -> io::Result<()> {
    let server = Server::bind(args.port, &args.scenarios)?;
    let address = server.local_addr()?;
    let mut out = io::stdout().lock();
    writeln!(out, "http://{address}/")?;
    out.flush()?;
    drop(out);
    if args.exit_on_stdin_close {
        thread::spawn(move || server.serve());
        // Sortir de `main` arrête le processus, calcul en cours compris.
        io::copy(&mut io::stdin().lock(), &mut io::sink())?;
    } else {
        server.serve();
    }
    Ok(())
}

fn main() -> ExitCode {
    let Some(args) = args(std::env::args_os().skip(1)) else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mx-console : {error}");
            ExitCode::FAILURE
        }
    }
}
