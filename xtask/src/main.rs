//! Outil de développement du workspace : `cargo run -p xtask -- check-deps` contrôle la
//! règle de dépendance du cœur, écrite dans `docs/DECISIONS.md`, `check-core-lints` le bloc
//! de non-panique de `docs/agents/rust.md` §2, `check-hygiene` l'hygiène du workspace,
//! `check-docs` la cohérence de la documentation, `guard-hook` les garde-fous `PreToolUse`, `session-check` l'avertissement `SessionStart` (worktree sale ou partagé),
//! `status` et `set-tier` le niveau de risque de la
//! branche, `stamp-ci`, `stamp-review` et `review-pack` les tampons et le paquet de relecture,
//! et `claim` la prise d'issue via `gh`, et `mutated-packages [--diff]` la liste des crates mutés
//! (avec `--diff`, sur le diff d'une PR), et `licences --target <cible> --out <fichier>` les textes
//! de licence de ce que `mx-node` lie. Il n'appartient ni au cœur ni à l'architecture
//! et n'est la dépendance d'aucun crate.
#![forbid(unsafe_code)]

mod calls;
mod claim;
mod compare_sessions;
mod core_lints;
mod docs;
mod gate;
mod guard_hook;
mod hygiene;
mod licences;
mod metadata;
mod project_status;
mod review;
mod risk;
mod rules;
mod session_check;
mod stamps;

use std::path::PathBuf;
use std::process::ExitCode;

use metadata::Workspace;
use risk::Tier;

const USAGE: &str = "usage : cargo run -p xtask -- check-deps \
                     [--manifest-path <Cargo.toml>] [--require-core]\n       \
                     cargo run -p xtask -- check-core-lints \
                     [--manifest-path <Cargo.toml>] [--require-core]\n       \
                     cargo run -p xtask -- check-hygiene \
                     [--manifest-path <Cargo.toml>] [--require-core]\n       \
                     cargo run -p xtask -- check-docs [--root <répertoire>]\n       \
                     cargo run -p xtask -- licences --target <cible> --out <fichier> \
                     [--manifest-path <Cargo.toml>]\n       \
                     cargo run -p xtask -- guard-hook\n       \
                     cargo run -p xtask -- status\n       \
                     cargo run -p xtask -- set-tier <low|med|high>\n       \
                     cargo run -p xtask -- stamp-ci\n       \
                     cargo run -p xtask -- stamp-review --author <modèle> \
                     --reviewer <modèle> --tier <low|med|high>\n       \
                     cargo run -p xtask -- review-pack\n       \
                     cargo run -p xtask -- check-review --head <sha> --comments <fichier>\n       \
                     cargo run -p xtask -- project-status [--input <fichier>]\n       \
                     cargo run -p xtask -- claim <n>\n       \
                     cargo run -p xtask -- mutated-packages [--diff]\n       \
                     cargo run -p xtask -- compare-sessions <séance> <séance>...";

#[derive(Clone, Copy)]
enum Command {
    CheckDeps,
    CheckCoreLints,
    CheckHygiene,
    CheckDocs,
    Licences,
    GuardHook,
    Status,
    SetTier(Tier),
    StampCi,
    StampReview,
    ReviewPack,
    CheckReview,
    ProjectStatus,
    Claim(u64),
    CompareSessions,
    SessionCheck,
    MutatedPackages { diff: bool },
}

impl Command {
    fn name(self) -> &'static str {
        match self {
            Self::CheckDeps => "check-deps",
            Self::CheckCoreLints => "check-core-lints",
            Self::CheckHygiene => "check-hygiene",
            Self::CheckDocs => "check-docs",
            Self::Licences => "licences",
            Self::GuardHook => "guard-hook",
            Self::Status => "status",
            Self::SetTier(_) => "set-tier",
            Self::StampCi => "stamp-ci",
            Self::StampReview => "stamp-review",
            Self::ReviewPack => "review-pack",
            Self::CheckReview => "check-review",
            Self::ProjectStatus => "project-status",
            Self::Claim(_) => "claim",
            Self::CompareSessions => "compare-sessions",
            Self::SessionCheck => "session-check",
            Self::MutatedPackages { .. } => "mutated-packages",
        }
    }
}

struct Options {
    command: Command,
    manifest: PathBuf,
    docs_root: PathBuf,
    /// Exige que chaque crate du cœur soit membre : toujours vrai pour le workspace par
    /// défaut, sur demande pour un autre.
    require_core: bool,
    review: Option<ReviewArgs>,
    verdict: Option<VerdictArgs>,
    project_input: Option<String>,
    sessions: Vec<String>,
    licences: Option<LicencesArgs>,
}

struct LicencesArgs {
    target: String,
    out: PathBuf,
}

struct VerdictArgs {
    head: String,
    comments: String,
}

struct ReviewArgs {
    author: String,
    reviewer: String,
    tier: Tier,
}

fn review_args(rest: &[&str]) -> Option<ReviewArgs> {
    let (mut author, mut reviewer, mut tier) = (None, None, None);
    let mut pairs = rest.chunks(2);
    for pair in &mut pairs {
        let [flag, value] = pair else {
            return None;
        };
        let slot = match *flag {
            "--author" => &mut author,
            "--reviewer" => &mut reviewer,
            "--tier" => &mut tier,
            _ => return None,
        };
        if slot.replace(*value).is_some() {
            return None;
        }
    }
    Some(ReviewArgs {
        author: author?.to_owned(),
        reviewer: reviewer?.to_owned(),
        tier: Tier::parse(tier?)?,
    })
}

fn standalone(command: Command, valid: bool) -> Option<Options> {
    valid.then_some(Options {
        command,
        manifest: PathBuf::new(),
        docs_root: PathBuf::new(),
        require_core: false,
        review: None,
        verdict: None,
        project_input: None,
        sessions: Vec::new(),
        licences: None,
    })
}

fn parse(args: &[&str]) -> Option<Options> {
    let [cmd, rest @ ..] = args else {
        return None;
    };
    let command = match *cmd {
        "check-deps" => Command::CheckDeps,
        "check-core-lints" => Command::CheckCoreLints,
        "check-hygiene" => Command::CheckHygiene,
        "check-docs" => {
            let docs_root = match rest {
                [] => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".."),
                ["--root", path] => PathBuf::from(path),
                _ => return None,
            };
            return Some(Options {
                docs_root,
                ..standalone(Command::CheckDocs, true)?
            });
        }
        "licences" => {
            let ["--target", target, "--out", out, tail @ ..] = rest else {
                return None;
            };
            let manifest = match tail {
                [] => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml"),
                ["--manifest-path", path] => PathBuf::from(path),
                _ => return None,
            };
            return Some(Options {
                manifest,
                licences: Some(LicencesArgs {
                    target: (*target).to_owned(),
                    out: PathBuf::from(out),
                }),
                ..standalone(Command::Licences, true)?
            });
        }
        "guard-hook" => return standalone(Command::GuardHook, rest.is_empty()),
        "status" => return standalone(Command::Status, rest.is_empty()),
        "session-check" => return standalone(Command::SessionCheck, rest.is_empty()),
        "mutated-packages" => {
            let diff = match rest {
                [] => false,
                ["--diff"] => true,
                _ => return None,
            };
            return standalone(Command::MutatedPackages { diff }, true);
        }
        "stamp-ci" => return standalone(Command::StampCi, rest.is_empty()),
        "review-pack" => return standalone(Command::ReviewPack, rest.is_empty()),
        "check-review" => {
            let ["--head", head, "--comments", file] = rest else {
                return None;
            };
            return Some(Options {
                verdict: Some(VerdictArgs {
                    head: (*head).to_owned(),
                    comments: (*file).to_owned(),
                }),
                ..standalone(Command::CheckReview, true)?
            });
        }
        "project-status" => {
            let project_input = match rest {
                [] => None,
                ["--input", file] => Some((*file).to_owned()),
                _ => return None,
            };
            return Some(Options {
                project_input,
                ..standalone(Command::ProjectStatus, true)?
            });
        }
        "stamp-review" => {
            let review = review_args(rest)?;
            return Some(Options {
                review: Some(review),
                ..standalone(Command::StampReview, true)?
            });
        }
        "set-tier" => {
            let [level] = rest else {
                return None;
            };
            return standalone(Command::SetTier(Tier::parse(level)?), true);
        }
        "compare-sessions" => {
            if rest.len() < 2 {
                return None;
            }
            return Some(Options {
                sessions: rest.iter().map(|file| (*file).to_owned()).collect(),
                ..standalone(Command::CompareSessions, true)?
            });
        }
        "claim" => {
            let [raw] = rest else {
                return None;
            };
            let number = raw.parse::<u64>().ok().filter(|&number| number > 0)?;
            return standalone(Command::Claim(number), true);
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
        docs_root: PathBuf::new(),
        require_core,
        review: None,
        verdict: None,
        project_input: None,
        sessions: Vec::new(),
        licences: None,
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(options) = parse(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };

    match options.command {
        Command::GuardHook => return guard_hook::run(),
        Command::Status => return risk::status(),
        Command::SetTier(level) => return risk::set_tier(level),
        Command::StampCi => return stamps::stamp_ci(),
        Command::ReviewPack => return stamps::review_pack(),
        Command::CheckReview => {
            return match &options.verdict {
                Some(verdict) => review::check_review(&verdict.head, &verdict.comments),
                None => {
                    eprintln!("{USAGE}");
                    ExitCode::from(2)
                }
            };
        }
        Command::ProjectStatus => {
            return project_status::run(options.project_input.as_deref());
        }
        Command::Claim(issue) => return claim::run(issue),
        Command::SessionCheck => return session_check::run(),
        Command::MutatedPackages { diff } => {
            let names: Vec<&str> = if diff {
                rules::mutated_on_diff().collect()
            } else {
                rules::mutated().collect()
            };
            for name in names {
                println!("{name}");
            }
            return ExitCode::SUCCESS;
        }
        Command::CompareSessions => {
            let files: Vec<&str> = options.sessions.iter().map(String::as_str).collect();
            return compare_sessions::run(&files);
        }
        Command::StampReview => {
            if let Some(review) = &options.review {
                return stamps::stamp_review(&review.author, &review.reviewer, review.tier);
            }
        }
        _ => {}
    }

    let name = options.command.name();
    let checked = match options.command {
        Command::CheckDocs => docs::check(&options.docs_root),
        Command::Licences => match &options.licences {
            Some(args) => licences::write(&options.manifest, &args.target, &args.out),
            None => Err(USAGE.to_owned()),
        },
        _ => Workspace::load(&options.manifest).and_then(|workspace| match options.command {
            Command::CheckDeps => rules::check(&workspace, options.require_core),
            Command::CheckCoreLints => core_lints::check(&workspace, options.require_core),
            Command::CheckHygiene => hygiene::check(&workspace, options.require_core),
            Command::CheckDocs
            | Command::Licences
            | Command::GuardHook
            | Command::Status
            | Command::SetTier(_)
            | Command::StampCi
            | Command::StampReview
            | Command::ReviewPack
            | Command::CheckReview
            | Command::ProjectStatus
            | Command::CompareSessions
            | Command::SessionCheck
            | Command::MutatedPackages { .. }
            | Command::Claim(_) => Ok(Vec::new()),
        }),
    };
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
    fn mutated_packages_accepts_diff() {
        assert!(parse(&["mutated-packages", "--diff"]).is_some());
    }

    #[test]
    fn mutated_packages_refuses_an_argument_after_diff() {
        assert!(parse(&["mutated-packages", "--diff", "x"]).is_none());
    }

    #[test]
    fn mutated_packages_refuses_an_unknown_option() {
        assert!(parse(&["mutated-packages", "--bad"]).is_none());
    }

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
        assert!(parse(&["session-check"]).is_some());
        assert!(parse(&["session-check", "x"]).is_none());
        assert!(parse(&["mutated-packages"]).is_some());
        assert!(parse(&["mutated-packages", "x"]).is_none());
        assert!(parse(&["check-docs"]).is_some());
        assert_eq!(
            parse(&["check-docs", "--root", "tmp/repo"]).map(|opts| opts.docs_root),
            Some(PathBuf::from("tmp/repo"))
        );
        assert!(parse(&["check-docs", "--root"]).is_none());
        assert!(parse(&["check-docs", "--bad"]).is_none());
        assert!(parse(&["project-status"]).is_some());
        assert_eq!(
            parse(&["project-status", "--input", "in.json"])
                .and_then(|opts| opts.project_input)
                .as_deref(),
            Some("in.json")
        );
        assert!(parse(&["project-status", "--input"]).is_none());
        assert!(parse(&["project-status", "--bad"]).is_none());
        assert!(matches!(
            parse(&["claim", "146"]).map(|opts| opts.command),
            Some(Command::Claim(146))
        ));
        assert!(parse(&["claim"]).is_none());
        assert!(parse(&["claim", "0"]).is_none());
        assert!(parse(&["claim", "#146"]).is_none());
    }
}
