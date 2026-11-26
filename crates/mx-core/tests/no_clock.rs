//! Le cœur ne lit aucune horloge (D-002, D-022) : les sources de `mx-core` ne nomment aucun
//! des types d'horloge de la bibliothèque standard.

use std::path::Path;

#[test]
fn sources_name_no_system_clock() {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut pending = vec![sources];
    let mut read = 0;
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for clock in ["std::time", "SystemTime", "Instant", "UNIX_EPOCH"] {
                assert!(!text.contains(clock), "{} nomme `{clock}`", path.display());
            }
            read += 1;
        }
    }
    assert!(read >= 2, "sources non trouvées");
}
