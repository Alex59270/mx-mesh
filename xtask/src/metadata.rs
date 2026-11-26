//! Lecture du workspace par `cargo metadata`.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

/// Genre d'une dépendance déclarée.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `[dependencies]` et `[build-dependencies]` : entrent dans la construction.
    Normal,
    /// `[dev-dependencies]`.
    Test,
}

/// Dépendance directe, sous le nom réel du paquet (un renommage ne la masque pas).
pub struct Dependency {
    pub name: String,
    pub kind: Kind,
}

/// Crate membre du workspace.
pub struct Member {
    pub name: String,
    pub dependencies: Vec<Dependency>,
}

pub struct Workspace {
    pub members: Vec<Member>,
}

impl Workspace {
    pub fn load(manifest: &Path) -> Result<Self, String> {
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
        for package in array(&json["packages"])? {
            if !ids.contains(&package["id"]) {
                continue;
            }
            let mut dependencies = Vec::new();
            for dependency in array(&package["dependencies"])? {
                dependencies.push(Dependency {
                    name: string(&dependency["name"])?,
                    kind: match dependency["kind"].as_str() {
                        Some("dev") => Kind::Test,
                        _ => Kind::Normal,
                    },
                });
            }
            members.push(Member {
                name: string(&package["name"])?,
                dependencies,
            });
        }
        Ok(Self { members })
    }
}

fn array(value: &Value) -> Result<&Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| "`cargo metadata` : tableau attendu".to_owned())
}

fn string(value: &Value) -> Result<String, String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "`cargo metadata` : texte attendu".to_owned())
}
