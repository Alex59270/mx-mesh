//! Passage d'un essai créé en mode `noise`.

#[cfg(unix)]
use std::path::Path;

#[cfg(unix)]
use crate::common::write;

/// Les lignes de chiffrement d'un fichier créé, et celles du mode `noise`.
pub(crate) const AEAD_LINES: &str = "mode = \"aead_psk\"\nkey_file = \"link.key\"\nkey_id = 0\n\
                                     epoch_file = \"link.epoch\"\n";
pub(crate) const NOISE_LINES: &str = "mode = \"noise\"\n";

/// Passe la configuration `file` en mode `noise`.
#[cfg(unix)]
pub(crate) fn to_noise(file: &Path) {
    let text = std::fs::read_to_string(file).expect("configuration");
    assert!(text.contains(AEAD_LINES), "{text}");
    write(file, text.replace(AEAD_LINES, NOISE_LINES));
}
