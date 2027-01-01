//! Textes de licence de tout ce que `mx-node` lie, pour le paquet à télécharger : `cargo tree`
//! donne les paquets réellement liés sur la cible (les options d'un autre membre ou d'une
//! dépendance de test ne comptent pas), `cargo metadata` leur licence et leur dossier.
//! Les dépendances de compilation n'y sont pas ; les macros procédurales et leurs dépendances
//! y restent, bien qu'elles n'entrent pas dans le programme.
//!
//! Pour chaque paquet : ses fichiers de licence, à la racine et dans les sous-dossiers, et
//! les avis en tête de ses sources. Tout le paquet est parcouru, même ce qui n'est pas
//! compilé : en garder trop est permis, en perdre un ne l'est pas.

use std::collections::{BTreeSet, HashMap};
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
const LICENSE_FILES: [&str; 6] = [
    "LICENSE",
    "COPYING",
    "NOTICE",
    "UNLICENSE",
    "COPYRIGHT",
    // `curve25519-dalek` n'écrit que là l'avis du code repris de Go.
    "ACKNOWLEDGEMENTS",
];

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
    let mut found = Vec::new();
    files(directory, "", &mut found)?;
    found.sort();
    if !found
        .iter()
        .any(|(path, _)| !path.contains('/') && is_license_file(path))
    {
        return Ok(Err("aucun fichier de licence dans ses sources".to_owned()));
    }

    // Les fichiers de licence d'abord, puis les avis en tête des sources ; un même texte
    // n'est écrit qu'une fois, sous tous ses chemins.
    let mut texts: Vec<(String, Vec<&str>)> = Vec::new();
    let mut seen = HashMap::new();
    for license_files in [true, false] {
        for (path, full) in &found {
            let file = path.rsplit('/').next().unwrap_or(path);
            if is_license_file(file) != license_files {
                continue;
            }
            let content = if license_files {
                read(full)?
            } else if let Some(head) = notice(full)? {
                head
            } else {
                continue;
            };
            let index = *seen.entry(content.clone()).or_insert_with(|| {
                texts.push((content, Vec::new()));
                texts.len() - 1
            });
            if let Some((_, paths)) = texts.get_mut(index) {
                paths.push(path);
            }
        }
    }
    let mut text = format!("\n{RULE}\n{name} {version}\nLicence déclarée : {expression}\n");
    for (content, paths) in texts {
        text.push_str(&section(
            &format!("{name} {version} : {}", paths.join(", ")),
            &content,
        ));
    }
    Ok(Ok(text))
}

/// Ajoute à `found` chaque fichier sous `directory` : son chemin relatif, écrit avec `/` sur
/// toute machine, et son chemin complet.
fn files(directory: &Path, prefix: &str, found: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let listing = |error| format!("lecture de {} : {error}", directory.display());
    for child in fs::read_dir(directory).map_err(listing)? {
        let child = child.map_err(listing)?;
        let path = format!("{prefix}{}", child.file_name().to_string_lossy());
        let full = child.path();
        if full.is_dir() {
            files(&full, &format!("{path}/"), found)?;
        } else if full.is_file() {
            found.push((path, full));
        }
    }
    Ok(())
}

fn is_license_file(name: &str) -> bool {
    let upper = name.to_uppercase();
    LICENSE_FILES.iter().any(|start| upper.starts_with(start))
}

/// Le commentaire de tête d'un fichier source, tel quel, s'il parle de droits d'auteur.
fn notice(path: &Path) -> Result<Option<String>, String> {
    // Les marques de commentaire de fin de ligne, et si `/* */` en est une.
    let (lines, blocks): (&[&str], bool) = match path.extension().and_then(|ext| ext.to_str()) {
        Some("rs" | "c" | "h" | "inl") => (&["//"], true),
        Some("S") => (&["//", "#", ";", "@"], true),
        Some("asm") => (&[";"], false),
        Some("pl") => (&["#"], false),
        _ => return Ok(None),
    };
    let bytes =
        fs::read(path).map_err(|error| format!("lecture de {} : {error}", path.display()))?;
    let source = String::from_utf8_lossy(&bytes);
    let head = head(&source, lines, blocks);
    if !head.to_lowercase().contains("copyright") {
        return Ok(None);
    }
    if head.contains('\u{FFFD}') {
        return Err(format!("{} : avis qui n'est pas en UTF-8", path.display()));
    }
    Ok(Some(head.to_owned()))
}

/// Les commentaires et lignes vides qui précèdent la première ligne de code. Un `/*` jamais
/// fermé court jusqu'à la fin du fichier.
fn head<'a>(source: &'a str, lines: &[&str], blocks: bool) -> &'a str {
    let source = source.trim_start_matches('\u{FEFF}');
    let mut rest = source.trim_start();
    let mut end = 0;
    loop {
        let after = if let Some(inside) = rest.strip_prefix("/*").filter(|_| blocks) {
            inside
                .find("*/")
                .and_then(|close| inside.get(close + 2..))
                .unwrap_or("")
        } else if lines.iter().any(|mark| rest.starts_with(mark)) {
            rest.find('\n').and_then(|at| rest.get(at..)).unwrap_or("")
        } else {
            break;
        };
        end = source.len() - after.len();
        rest = after.trim_start();
    }
    source
        .get(..end)
        .unwrap_or(source)
        .trim_start_matches(['\r', '\n'])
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
    Some(
        ALLOWED
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(license)),
    )
}

/// Refuse un opérateur ou une parenthèse là où un nom est attendu.
fn identifier(word: &str) -> Option<&str> {
    let reserved = matches!(word, "(" | ")") || {
        let upper = word.to_ascii_uppercase();
        matches!(upper.as_str(), "AND" | "OR" | "WITH")
    };
    (!reserved).then_some(word)
}
