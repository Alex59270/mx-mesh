//! Outil de développement du workspace : `cargo run -p xtask -- check-deps` contrôle la
//! règle de dépendance du cœur, écrite dans `docs/DECISIONS.md`, `check-core-lints` le bloc
//! de non-panique de `docs/agents/rust.md` §2, `check-hygiene` l'hygiène du workspace, et
//! `guard-hook` les garde-fous `PreToolUse`. Il n'appartient ni au cœur ni à l'architecture
//! et n'est la dépendance d'aucun crate.
#![forbid(unsafe_code)]

mod calls;
mod core_lints;
mod guard_hook;
mod hygiene;
mod metadata;
mod rules;

use std::path::PathBuf;
use std::process::ExitCode;

use metadata::Workspace;

const USAGE: &str = "usage : cargo run -p xtask -- check-deps \
                     [--manifest-path <Cargo.toml>] [--require-core]\n       \
                     cargo run -p xtask -- check-core-lints \
                     [--manifest-path <Cargo.toml>] [--require-core]\n       \
                     cargo run -p xtask -- check-hygiene \
                     [--manifest-path <Cargo.toml>] [--require-core]\n       \
                     cargo run -p xtask -- guard-hook";

#[derive(Clone, Copy)]
enum Command {
    CheckDeps,
    CheckCoreLints,
    CheckHygiene,
    GuardHook,
}

impl Command {
    fn name(self) -> &'static str {
        match self {
            Self::CheckDeps => "check-deps",
            Self::CheckCoreLints => "check-core-lints",
            Self::CheckHygiene => "check-hygiene",
            Self::GuardHook => "guard-hook",
        }
    }
}

struct Options {
    command: Command,
    manifest: PathBuf,
    /// Exige que chaque crate du cœur soit membre : toujours vrai pour le workspace par
    /// défaut, sur demande pour un autre.
    require_core: bool,
}

fn parse(args: &[&str]) -> Option<Options> {
    let [cmd, rest @ ..] = args else {
        return None;
    };
    let command = match *cmd {
        "check-deps" => Command::CheckDeps,
        "check-core-lints" => Command::CheckCoreLints,
        "check-hygiene" => Command::CheckHygiene,
        "guard-hook" => {
            return rest.is_empty().then_some(Options {
                command: Command::GuardHook,
                manifest: PathBuf::new(),
                require_core: false,
            });
        }
        _ => return None,
    };
    let (manifest, require_core) = match rest {
        [] => (
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml"),
            true,
        ),
        ["--manifest-path", path] => (PathBuf::from(path), false),
        ["--manifest-path", path, "--require-core"] => (PathBuf::from(path), true),
        _ => return None,
    };
    Some(Options {
        command,
        manifest,
        require_core,
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(options) = parse(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    if matches!(options.command, Command::GuardHook) {
        return guard_hook::run();
    }

    let name = options.command.name();
    let checked = Workspace::load(&options.manifest).and_then(|workspace| match options.command {
        Command::CheckDeps => rules::check(&workspace, options.require_core),
        Command::CheckCoreLints => core_lints::check(&workspace, options.require_core),
        Command::CheckHygiene => hygiene::check(&workspace, options.require_core),
        Command::GuardHook => Ok(Vec::new()),
    });
    let violations = match checked {
        Ok(violations) => violations,
        Err(error) => {
            eprintln!("{name} : {error}");
            return ExitCode::from(2);
        }
    };
    if violations.is_empty() {
        println!("{name} : OK");
        return ExitCode::SUCCESS;
    }
    for violation in &violations {
        eprintln!("{violation}");
    }
    eprintln!("{name} : {} violation(s)", violations.len());
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_workspace_requires_every_core_crate() {
        for cmd in ["check-deps", "check-core-lints", "check-hygiene"] {
            assert!(parse(&[cmd]).expect("usage").require_core);
            let other = parse(&[cmd, "--manifest-path", "x/Cargo.toml"]).expect("usage");
            assert!(!other.require_core);
            let forced =
                parse(&[cmd, "--manifest-path", "x/Cargo.toml", "--require-core"]).expect("usage");
            assert!(forced.require_core);
        }
        assert!(parse(&["guard-hook"]).is_some());
        assert!(parse(&["guard-hook", "--manifest-path", "x/Cargo.toml"]).is_none());
    }
}
