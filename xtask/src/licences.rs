//! Textes de licence de tout ce que `mx-node` lie, pour le paquet à télécharger : `cargo tree`
//! donne les paquets réellement liés sur la cible (les options d'un autre membre ou d'une
//! dépendance de test ne comptent pas), `cargo metadata` leur licence et leur dossier.
//! Les dépendances de compilation n'y sont pas ; les macros procédurales et leurs dépendances
//! y restent, bien qu'elles n'entrent pas dans le programme.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const ROOT_PACKAGE: &str = "mx-node";

/// Licences admises. En ajouter une est une décision : ses obligations vont avec le programme.
const ALLOWED: [&str; 6] = [
    "MIT",
    "Apache-2.0",
    "BSD-3-Clause",
    "ISC",
    "BlueOak-1.0.0",
    "Unicode-3.0",
];

/// Débuts des noms de fichiers qui portent un texte de licence, sans égard à la casse.
const LICENSE_FILES: [&str; 4] = ["LICENSE", "COPYING", "NOTICE", "UNLICENSE"];

/// Textes de la bibliothèque standard, liée aussi, relatifs à la racine de la chaîne.
const STD_COPYRIGHT: &str = "share/doc/rust/COPYRIGHT-library.html";

const RULE: &str =
    "================================================================================";

/// Écrit dans `out` les licences de ce que `mx-node` lie sur `target`. Rend les refus : s'il y
/// en a, rien n'est écrit.
pub(crate) fn write(manifest: &Path, target: &str, out: &Path) -> Result<Vec<String>, String> {
    let linked = linked(manifest, target)?;
    let json: Value = serde_json::from_str(&cargo(
        manifest,
        &[
            "metadata",
            "--format-version",
            "1",
            "--filter-platform",
            target,
        ],
    )?)
    .map_err(|error| format!("sortie de `cargo metadata` illisible : {error}"))?;
    let root = PathBuf::from(json["workspace_root"].as_str().unwrap_or_default());

    let members = json["workspace_members"]
        .as_array()
        .ok_or("`cargo metadata` sans membres")?;
    let mut packages = HashMap::new();
    for package in json["packages"]
        .as_array()
        .ok_or("`cargo metadata` sans paquets")?
    {
        let key = (
            package["name"].as_str().unwrap_or_default().to_owned(),
            package["version"].as_str().unwrap_or_default().to_owned(),
        );
        let external = !members.contains(&package["id"]);
        if packages.insert(key.clone(), (package, external)).is_some() && linked.contains(&key) {
            return Err(format!("{} {} : deux sources", key.0, key.1));
        }
    }

    let mut refused = Vec::new();
    let mut body = String::new();
    for key in &linked {
        let (name, version) = key;
        let &(package, external) = packages
            .get(key)
            .ok_or_else(|| format!("{name} {version} absent de `cargo metadata`"))?;
        if !external {
            continue;
        }
        let manifest_path = Path::new(package["manifest_path"].as_str().unwrap_or_default());
        let directory = manifest_path.parent().unwrap_or(Path::new(""));
        match entry(name, version, package["license"].as_str(), directory)? {
            Ok(text) => body.push_str(&text),
            Err(reason) => refused.push(format!("{name} {version} : {reason}")),
        }
    }
    if !refused.is_empty() {
        return Ok(refused);
    }

    let text = format!(
        "Licences de ce que `{ROOT_PACKAGE}` lie sur {target}.\n\
         {own}{body}{std}",
        own = section(
            "Le programme lui-même : LICENSE",
            &read(&root.join("LICENSE"))?
        ),
        std = section(
            "Bibliothèque standard de Rust : COPYRIGHT-library.html",
            &read(&sysroot(&root)?.join(STD_COPYRIGHT))?
        ),
    );
    fs::write(out, text).map_err(|error| format!("écriture de {} : {error}", out.display()))?;
    Ok(Vec::new())
}

/// Nom et version de chaque paquet que `mx-node` lie sur `target`, membres compris.
fn linked(manifest: &Path, target: &str) -> Result<BTreeSet<(String, String)>, String> {
    let tree = cargo(
        manifest,
        &[
            "tree",
            "--package",
            ROOT_PACKAGE,
            "--target",
            target,
            "--edges",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
    )?;
    tree.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next();
            let version = words.next().and_then(|word| word.strip_prefix('v'));
            name.zip(version)
                .map(|(name, version)| (name.to_owned(), version.to_owned()))
                .ok_or_else(|| format!("ligne de `cargo tree` illisible : {line}"))
        })
        .collect()
}

/// La partie du fichier d'un paquet tiers, ou la raison de son refus.
fn entry(
    name: &str,
    version: &str,
    license: Option<&str>,
    directory: &Path,
) -> Result<Result<String, String>, String> {
    let Some(expression) = license else {
        return Ok(Err("pas de champ `license`".to_owned()));
    };
    match admitted(expression) {
        None => return Ok(Err(format!("licence illisible : `{expression}`"))),
        Some(false) => return Ok(Err(format!("licence non admise : `{expression}`"))),
        Some(true) => {}
    }
    let listing = |error| format!("lecture de {} : {error}", directory.display());
    let mut files: Vec<(OsString, PathBuf)> = Vec::new();
    for found in fs::read_dir(directory).map_err(listing)? {
        let found = found.map_err(listing)?;
        let upper = found.file_name().to_string_lossy().to_uppercase();
        if LICENSE_FILES.iter().any(|start| upper.starts_with(start)) && found.path().is_file() {
            files.push((found.file_name(), found.path()));
        }
    }
    if files.is_empty() {
        return Ok(Err("aucun fichier de licence dans ses sources".to_owned()));
    }
    files.sort();
    let mut text = format!("\n{RULE}\n{name} {version}\nLicence déclarée : {expression}\n");
    for (file, path) in files {
        text.push_str(&section(
            &format!("{name} {version} : {}", file.to_string_lossy()),
            &read(&path)?,
        ));
    }
    Ok(Ok(text))
}

fn section(title: &str, content: &str) -> String {
    let end = if content.ends_with('\n') { "" } else { "\n" };
    format!("\n---- {title} ----\n\n{content}{end}")
}

/// Un texte qui n'est pas en UTF-8 arrête la commande : il n'est pas recopié abîmé.
fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("lecture de {} : {error}", path.display()))
}

/// La chaîne que `rust-toolchain.toml` désigne depuis `directory`.
fn sysroot(directory: &Path) -> Result<PathBuf, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let printed = run(Command::new(rustc)
        .args(["--print", "sysroot"])
        .current_dir(directory))?;
    Ok(PathBuf::from(printed.trim_end()))
}

fn cargo(manifest: &Path, args: &[&str]) -> Result<String, String> {
    // `cargo run` fournit le cargo de la chaîne en cours dans `CARGO`.
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    run(Command::new(cargo)
        .args(args)
        .arg("--locked")
        .arg("--manifest-path")
        .arg(manifest))
}

fn run(command: &mut Command) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|error| format!("lancement de {command:?} : {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{command:?} a échoué :\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    String::from_utf8(output.stdout).map_err(|error| format!("{command:?} : {error}"))
}

/// L'expression SPDX est-elle satisfaite par la liste ? `None` : illisible. `AND` lie plus
/// fort que `OR` ; `/`, ancienne écriture de Cargo, vaut `OR` ; aucune exception `WITH`
/// n'est admise.
fn admitted(expression: &str) -> Option<bool> {
    let spaced = expression
        .replace('(', " ( ")
        .replace(')', " ) ")
        .replace('/', " OR ");
    let mut words = spaced.split_whitespace().peekable();
    let verdict = any_of(&mut words)?;
    words.next().is_none().then_some(verdict)
}

type Words<'a> = std::iter::Peekable<std::str::SplitWhitespace<'a>>;

fn any_of(words: &mut Words) -> Option<bool> {
    let mut verdict = all_of(words)?;
    while words.next_if_eq(&"OR").is_some() {
        // Pas de court-circuit : la suite doit se lire.
        verdict |= all_of(words)?;
    }
    Some(verdict)
}

fn all_of(words: &mut Words) -> Option<bool> {
    let mut verdict = term(words)?;
    while words.next_if_eq(&"AND").is_some() {
        verdict &= term(words)?;
    }
    Some(verdict)
}

fn term(words: &mut Words) -> Option<bool> {
    let word = words.next()?;
    if word == "(" {
        let verdict = any_of(words)?;
        words.next_if_eq(&")")?;
        return Some(verdict);
    }
    let license = identifier(word)?;
    if words.next_if_eq(&"WITH").is_some() {
        identifier(words.next()?)?;
        return Some(false);
    }
    Some(ALLOWED.contains(&license))
}

/// Refuse un opérateur ou une parenthèse là où un nom est attendu.
fn identifier(word: &str) -> Option<&str> {
    let reserved = matches!(word, "(" | ")") || {
        let upper = word.to_ascii_uppercase();
        matches!(upper.as_str(), "AND" | "OR" | "WITH")
    };
    (!reserved).then_some(word)
}
