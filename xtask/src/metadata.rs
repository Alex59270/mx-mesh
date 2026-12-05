//! Lecture du workspace par `cargo metadata`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// Genre d'une dépendance déclarée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `[dependencies]`.
    Normal,
    /// `[build-dependencies]` : jugées sur la même liste blanche que les normales.
    Build,
    /// `[dev-dependencies]`.
    Test,
}

/// Dépendance directe, sous le nom réel du paquet (un renommage ne la masque pas).
pub(crate) struct Dependency {
    pub name: String,
    pub kind: Kind,
    /// Nom sous lequel le crate la désigne : celui du renommage, s'il y en a un.
    pub alias: String,
    pub features: Vec<String>,
    pub default_features: bool,
}

/// Crate membre du workspace.
pub(crate) struct Member {
    id: String,
    pub name: String,
    /// Répertoire du `Cargo.toml` du crate.
    pub root: PathBuf,
    /// Sources racines des cibles hors tests et bancs d'essai (`targets[].src_path`).
    pub sources: Vec<PathBuf>,
    /// Sources racines des cibles bibliothèque et binaire (`lib`, `bin`, etc.).
    pub crate_roots: Vec<PathBuf>,
    pub dependencies: Vec<Dependency>,
    /// Valeurs de la section `[features]`, toutes features confondues.
    pub enables: Vec<String>,
}

pub(crate) struct Workspace {
    pub members: Vec<Member>,
    /// Nom de chaque paquet résolu, par identifiant.
    names: HashMap<String, String>,
    /// Arêtes résolues qui entrent dans la construction (normales et de build).
    edges: HashMap<String, Vec<String>>,
}

impl Workspace {
    pub(crate) fn load(manifest: &Path) -> Result<Self, String> {
        // `cargo run` fournit le cargo de la chaîne en cours dans `CARGO`.
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .args(["metadata", "--format-version", "1", "--all-features"])
            .arg("--manifest-path")
            .arg(manifest)
            .output()
            .map_err(|error| format!("lancement de `cargo metadata` : {error}"))?;
        if !output.status.success() {
            return Err(format!(
                "`cargo metadata` a échoué :\n{}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let json: Value = serde_json::from_slice(&output.stdout)
            .map_err(|error| format!("sortie de `cargo metadata` illisible : {error}"))?;

        let ids = array(&json["workspace_members"])?;
        let mut members = Vec::new();
        let mut names = HashMap::new();
        for package in array(&json["packages"])? {
            names.insert(string(&package["id"])?, string(&package["name"])?);
            if !ids.contains(&package["id"]) {
                continue;
            }
            let mut dependencies = Vec::new();
            for dependency in array(&package["dependencies"])? {
                let name = string(&dependency["name"])?;
                dependencies.push(Dependency {
                    alias: dependency["rename"].as_str().unwrap_or(&name).to_owned(),
                    features: strings(&dependency["features"])?,
                    default_features: dependency["uses_default_features"] != Value::Bool(false),
                    name,
                    kind: match dependency["kind"].as_str() {
                        Some("dev") => Kind::Test,
                        Some("build") => Kind::Build,
                        _ => Kind::Normal,
                    },
                });
            }
            let mut enables = Vec::new();
            for values in package["features"].as_object().into_iter().flatten() {
                enables.extend(strings(values.1)?);
            }
            let mut sources = Vec::new();
            let mut crate_roots = Vec::new();
            for target in array(&package["targets"])? {
                let kinds = strings(&target["kind"])?;
                let src_path = PathBuf::from(string(&target["src_path"])?);
                if !kinds.iter().any(|kind| kind == "test" || kind == "bench") {
                    sources.push(src_path.clone());
                }
                if kinds.iter().any(|kind| {
                    matches!(
                        kind.as_str(),
                        "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro" | "bin"
                    )
                }) {
                    crate_roots.push(src_path);
                }
            }
            let manifest = PathBuf::from(string(&package["manifest_path"])?);
            members.push(Member {
                root: manifest.parent().unwrap_or(Path::new("")).to_path_buf(),
                id: string(&package["id"])?,
                name: string(&package["name"])?,
                sources,
                crate_roots,
                dependencies,
                enables,
            });
        }
        let mut edges = HashMap::new();
        for node in array(&json["resolve"]["nodes"])? {
            let mut built = Vec::new();
            for dependency in array(&node["deps"])? {
                // `kind` vaut `null` (normale), `"build"` ou `"dev"`.
                if array(&dependency["dep_kinds"])?
                    .iter()
                    .any(|kind| kind["kind"].as_str() != Some("dev"))
                {
                    built.push(string(&dependency["pkg"])?);
                }
            }
            edges.insert(string(&node["id"])?, built);
        }
        Ok(Self {
            members,
            names,
            edges,
        })
    }

    /// Arbre de construction complet d'un membre : pour chaque paquet atteint, son nom et
    /// la chaîne de noms qui y mène depuis le membre (parcours en largeur : la plus courte).
    pub(crate) fn tree<'a>(&'a self, member: &'a Member) -> Vec<(&'a str, Vec<&'a str>)> {
        let mut seen = HashSet::from([member.id.as_str()]);
        let mut queue = VecDeque::from([(member.id.as_str(), vec![member.name.as_str()])]);
        let mut tree = Vec::new();
        while let Some((id, path)) = queue.pop_front() {
            for next in self.edges.get(id).into_iter().flatten() {
                if seen.insert(next) {
                    let mut path = path.clone();
                    let name = self.names.get(next).map_or("?", String::as_str);
                    path.push(name);
                    tree.push((name, path.clone()));
                    queue.push_back((next, path));
                }
            }
        }
        tree
    }
}

fn array(value: &Value) -> Result<&Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| "`cargo metadata` : tableau attendu".to_owned())
}

fn strings(value: &Value) -> Result<Vec<String>, String> {
    array(value)?.iter().map(string).collect()
}

fn string(value: &Value) -> Result<String, String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "`cargo metadata` : texte attendu".to_owned())
}
