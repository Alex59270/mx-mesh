//! `mx-node` : crée un essai de deux à cinq nœuds ou la clé d'une machine, affiche un fichier des
//! droits, juge une configuration, reprend une époque perdue, remet à zéro un journal abîmé,
//! lance un nœud.
#![forbid(unsafe_code)]

use std::error::Error;
use std::ffi::OsString;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use mx_node::{
    create_chain, init, prepare_revocation, system_entropy, wall_time, ChainLength, Config,
    PreparedRevocation, RevocationRequest, RevokeError, Rights, RESET_LOSSES,
};
#[cfg(target_os = "linux")]
use mx_node::{start, start_text, Report, StartError, SystemHost};

const USAGE: &str = "usage :
  mx-node create <dossier> <théâtre> <cellule> [nombre]
                                                 crée un essai de 2 à 5 nœuds en chaîne, 2 sans nombre
  mx-node init <dossier>                         crée la clé de cette machine, qui n'en sort pas
  mx-node rights <fichier des droits>            affiche les droits en clair
  mx-node check <configuration>                  juge la configuration, sans rien connecter
  mx-node check <configuration> --json           de même, comme `run --json` la jugera
  mx-node reset-epoch <configuration> --new-key  recrée le fichier d'époque perdu ou abîmé
  mx-node reset-journal <configuration> --accept-loss  remet à zéro un journal abîmé
  mx-node run <configuration>                    lance le nœud, jusqu'à Ctrl+C ou SIGTERM
  mx-node run <configuration> --json             de même, en mode texte : un objet JSON par ligne
                                                 sur l'entrée et la sortie standard, sans TAK
  mx-node revoke <droits> <clé d'administration> <clé publique visée> <date UTC> <fichier> [--sign]
                                                 montre l'exclusion d'une machine ; `--sign` l'écrit
  mx-node --version                              affiche la version et le commit du programme";

/// Ce que la reprise de l'époque demande, et que rien ne contrôle.
const NEW_KEY: &str = "la clé partagée doit être neuve sur tous les nœuds qui la partagent : \
     sous une clé déjà employée, la confidentialité est perdue. mx-node ne peut pas le vérifier.";

/// Crée l'essai et dit à qui donner chaque dossier, avec la clé publique de chaque nœud.
fn created(
    directory: &Path,
    theatre: &OsString,
    cell: &OsString,
    length: ChainLength,
) -> Result<String, Box<dyn Error>> {
    let name = |argument: &OsString| {
        argument
            .to_str()
            .map(str::to_owned)
            .ok_or("théâtre ou cellule qui n'est pas en UTF-8")
    };
    let names = create_chain(
        directory,
        &name(theatre)?,
        &name(cell)?,
        length,
        system_entropy,
    )?;
    let keys = names
        .iter()
        .map(|node| {
            let file = directory.join(node).join("node.toml");
            Config::from_file(file).map(|config| format!("{node} : {}", config.public_key_text()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let given = match names {
        ["a", "b"] => {
            "donner `a` et `b` chacun à une machine, garder `admin` hors des deux.".to_owned()
        }
        _ => format!(
            "donner chacun de {} à une machine, garder `admin` hors de toutes. Les nœuds sont en \
             chaîne : chacun n'est relié qu'à ses voisins dans cet ordre.",
            names
                .iter()
                .map(|node| format!("`{node}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    Ok(format!(
        "Essai créé sous {directory:?} : {given}\nClés publiques :\n{}",
        keys.join("\n")
    ))
}

/// Crée la clé de la machine et dit quel fichier copier.
fn initialized(directory: &Path) -> Result<String, Box<dyn Error>> {
    let public: String = init(directory, system_entropy)?
        .0
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(format!(
        "Clé de cette machine créée sous {directory:?}.\nClé publique : {public}\nCopier \
         `identity.pub`, jamais `identity.key`, qui ne quitte pas cette machine, puis comparer sur \
         les deux écrans la clé entière."
    ))
}

/// Ce que `check` dit d'une configuration acceptée.
fn accepted(config: &Config) -> String {
    format!(
        "Configuration acceptée. Clé publique : {}. Journal : {:?}, non ouvert. Serveur TAK : \
         {}. Lien : {}, non ouvert.",
        config.public_key_text(),
        config.journal(),
        if config.has_tak() {
            "configuré"
        } else {
            "aucun"
        },
        config.encryption(),
    )
}

fn revocation(arguments: [&OsString; 5]) -> Result<PreparedRevocation, RevokeError> {
    let [rights, admin_key, target, date, file] = arguments;
    // Hors UTF-8, le texte vide est refusé comme toute autre clé ou date fausse.
    let request = RevocationRequest {
        rights: Path::new(rights),
        admin_key: Path::new(admin_key),
        target: target.to_str().unwrap_or_default(),
        date: date.to_str().unwrap_or_default(),
        file: Path::new(file),
    };
    prepare_revocation(&request, wall_time())
}

/// Un commit vide ou non hexadécimal compte comme absent.
fn version_line(version: &str, commit: Option<&str>) -> String {
    let commit =
        commit.filter(|it| !it.is_empty() && it.bytes().all(|byte| byte.is_ascii_hexdigit()));
    match commit {
        Some(commit) => format!("mx-node {version} (commit {commit:.12})"),
        None => format!("mx-node {version} (commit inconnu : compilé à la main)"),
    }
}

/// Fait la commande et rend ce qu'il faut afficher, `None` pour une commande inconnue.
fn run(arguments: &[OsString]) -> Result<Option<String>, Box<dyn Error>> {
    Ok(match arguments {
        [command] if command == "--version" => Some(version_line(
            env!("CARGO_PKG_VERSION"),
            option_env!("MX_COMMIT"),
        )),
        [command, directory, theatre, cell] if command == "create" => Some(created(
            Path::new(directory),
            theatre,
            cell,
            ChainLength::default(),
        )?),
        [command, directory, theatre, cell, number] if command == "create" => {
            let length = number
                .to_str()
                .and_then(|number| number.parse::<usize>().ok())
                .and_then(|number| ChainLength::try_from(number).ok())
                .ok_or("nombre de nœuds : un entier de 2 à 5 est attendu")?;
            Some(created(Path::new(directory), theatre, cell, length)?)
        }
        [command, directory] if command == "init" => Some(initialized(Path::new(directory))?),
        [command, file] if command == "rights" => Some(Rights::from_file(file)?.to_string()),
        [command, file] if command == "check" => Some(accepted(&Config::from_file(file)?)),
        [command, file, flag] if command == "check" && flag == "--json" => {
            Some(accepted(&Config::for_text(file)?))
        }
        [command, _] if command == "reset-epoch" => {
            return Err(format!(
                "rien n'est fait sans `--new-key` : {NEW_KEY} Après avoir changé de clé, \
                 relancer la même commande avec `--new-key`."
            )
            .into());
        }
        [command, file, confirmation]
            if command == "reset-epoch" && confirmation == "--new-key" =>
        {
            Config::for_repair(file)?.reset_epoch()?;
            Some(format!("Fichier d'époque recréé. Rappel : {NEW_KEY}"))
        }
        [command, _] if command == "reset-journal" => {
            return Err(format!(
                "rien n'est fait sans `--accept-loss`. {RESET_LOSSES} L'ancien journal est gardé \
                 à côté, rien n'est effacé. Arrêter le nœud, puis relancer la même commande avec \
                 `--accept-loss`."
            )
            .into());
        }
        [command, file, confirmation]
            if command == "reset-journal" && confirmation == "--accept-loss" =>
        {
            let config = Config::for_repair(file)?;
            let report = config.reset_journal()?;
            let owner = config
                .owner_warning(&report)
                .map_or_else(String::new, |warning| format!("\n{warning}"));
            Some(format!("{report}\n{RESET_LOSSES}{owner}"))
        }
        [command, rights, key, target, date, file] if command == "revoke" => {
            let prepared = revocation([rights, key, target, date, file])?;
            return Err(prepared.to_string().into());
        }
        [command, rights, key, target, date, file, confirmation]
            if command == "revoke" && confirmation == "--sign" =>
        {
            let prepared = revocation([rights, key, target, date, file])?;
            Some(prepared.sign()?.to_string())
        }
        _ => None,
    })
}

/// Les refus et le déroulement vont sur la sortie d'erreur.
#[cfg(target_os = "linux")]
fn launched(
    config: &Path,
    start: fn(&Path, &mut SystemHost, &mut Report) -> Result<(), StartError>,
) -> ExitCode {
    let mut report = Report::new(std::io::stderr());
    let started = SystemHost::new().and_then(|mut host| start(config, &mut host, &mut report));
    let code = match started {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // Par `report` : après le lancement, le fil peut tenir la sortie d'erreur.
            let _ = writeln!(report, "mx-node : {error}");
            ExitCode::FAILURE
        }
    };
    report.finish();
    code
}

#[cfg(target_os = "linux")]
fn launch(config: &Path) -> ExitCode {
    launched(config, start)
}

/// `run --json`.
#[cfg(target_os = "linux")]
fn launch_text(config: &Path) -> ExitCode {
    launched(config, start_text)
}

#[cfg(not(target_os = "linux"))]
fn launch(_config: &Path) -> ExitCode {
    let _ = writeln!(
        std::io::stderr(),
        "mx-node : `run` ne fonctionne que sous Linux"
    );
    ExitCode::FAILURE
}

#[cfg(not(target_os = "linux"))]
use launch as launch_text;

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let [command, config] = arguments.as_slice() {
        if command == "run" {
            return launch(Path::new(config));
        }
    }
    if let [command, config, flag] = arguments.as_slice() {
        if command == "run" && flag == "--json" {
            return launch_text(Path::new(config));
        }
    }
    // Un tube fermé n'est pas une panique : l'écriture est seulement perdue.
    match run(&arguments) {
        Ok(Some(text)) => match writeln!(std::io::stdout(), "{}", text.trim_end()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        Ok(None) => {
            let _ = writeln!(std::io::stderr(), "{USAGE}");
            ExitCode::from(2)
        }
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "mx-node : {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::version_line;

    #[test]
    fn a_known_commit_is_shown_by_its_first_twelve_characters() {
        let commit = "0a18481403ef62076d6523b7a1dc97592761a58a";
        assert_eq!(
            version_line("1.2.3", Some(commit)),
            "mx-node 1.2.3 (commit 0a18481403ef)"
        );
    }

    #[test]
    fn a_missing_empty_or_non_hexadecimal_commit_is_said_unknown() {
        for commit in [None, Some(""), Some("main"), Some("0a18481403ef-dirty")] {
            assert_eq!(
                version_line("1.2.3", commit),
                "mx-node 1.2.3 (commit inconnu : compilé à la main)",
                "{commit:?}"
            );
        }
    }
}
