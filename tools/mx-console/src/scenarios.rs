//! Scénarios offerts : ceux trouvés dans le dossier au démarrage.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Nom (chemin relatif sans `.toml`, séparé par `/`) vers fichier.
#[derive(Debug)]
pub(crate) struct Scenarios(BTreeMap<String, PathBuf>);

impl Scenarios {
    /// Les liens symboliques sont ignorés.
    pub(crate) fn scan(root: &Path) -> io::Result<Self> {
        let mut found = BTreeMap::new();
        let mut folders = vec![(root.to_path_buf(), String::new())];
        while let Some((folder, prefix)) = folders.pop() {
            for entry in fs::read_dir(folder)? {
                let entry = entry?;
                let path = entry.path();
                let kind = entry.file_type()?;
                let file = entry.file_name().to_string_lossy().into_owned();
                if kind.is_dir() {
                    folders.push((path, format!("{prefix}{file}/")));
                } else if let Some(stem) = file.strip_suffix(".toml").filter(|_| kind.is_file()) {
                    found.insert(format!("{prefix}{stem}"), path);
                }
            }
        }
        Ok(Self(found))
    }

    pub(crate) fn file(&self, name: &str) -> Option<&Path> {
        self.0.get(name).map(PathBuf::as_path)
    }

    pub(crate) fn json(&self) -> String {
        serde_json::Value::from_iter(self.0.keys().map(String::as_str)).to_string()
    }
}
