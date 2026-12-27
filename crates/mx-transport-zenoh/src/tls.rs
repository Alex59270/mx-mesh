//! Certificats d'un lien QUIC : ce que chaque bout doit fournir, et les réglages Zenoh qui
//! les désignent.

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::{Endpoint, OpenError};

/// Fichiers PEM d'un lien QUIC, fournis par l'hôte. Le bout qui écoute prend `certificate` et
/// `private_key`, celui qui joint prend `authority` ; le reste est ignoré, comme tout en UDP et en
/// TCP.
///
/// [`crate::ZenohTransport::open`] les lit une fois pour les contrôler ; Zenoh les relit ensuite
/// lui-même, le bout qui écoute à l'ouverture, celui qui joint à chaque tentative : un fichier
/// modifié après `open` n'est plus contrôlé. Chaque ligne où figure `-----BEGIN` doit être un
/// en-tête PEM complet. Un chemin ne porte ni `;` ni `?`. `Debug` dit lesquels sont donnés, pas
/// leur chemin ; au niveau `DEBUG`, Zenoh journalise sa configuration, chemins compris.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuicCredentials {
    /// Certificat du bout qui écoute, suivi de sa chaîne. Il doit porter l'adresse jointe.
    pub certificate: Option<PathBuf>,
    /// Clé privée de ce certificat, en clair : PKCS #8, PKCS #1 ou SEC1.
    pub private_key: Option<PathBuf>,
    /// Autorité de confiance du bout qui joint. Zenoh y ajoute les autorités publiques du web.
    pub authority: Option<PathBuf>,
}

impl fmt::Debug for QuicCredentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let given = |path: &Option<PathBuf>| path.as_ref().map(|_| "..");
        f.debug_struct("QuicCredentials")
            .field("certificate", &given(&self.certificate))
            .field("private_key", &given(&self.private_key))
            .field("authority", &given(&self.authority))
            .finish()
    }
}

/// Un des fichiers de [`QuicCredentials`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Credential {
    Certificate,
    PrivateKey,
    Authority,
}

/// Étiquettes PEM d'un certificat.
const CERTIFICATES: &[&str] = &["CERTIFICATE"];

/// Étiquettes PEM des clés privées que Zenoh lit : PKCS #8, PKCS #1 et SEC1, en clair.
const PRIVATE_KEYS: &[&str] = &["PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY"];

/// Vrai si `contents` porte un bloc de l'un des `labels`, et si chacune de ses lignes où figure
/// `-----BEGIN` est un en-tête complet. Zenoh écrit dans son journal un en-tête qu'il ne comprend
/// pas, avec tout ce qui le suit sur la ligne : d'une clé aux sauts de ligne perdus, la clé.
fn has_pem_block(contents: &[u8], labels: &[&str]) -> bool {
    let mut found = false;
    // Les fins de ligne sont celles que lit Zenoh.
    for line in contents.split(|&byte| byte == b'\n' || byte == b'\r') {
        if !line.windows(10).any(|window| window == b"-----BEGIN") {
            continue;
        }
        let Some(label) = pem_label(line) else {
            return false;
        };
        found |= labels.iter().any(|expected| expected.as_bytes() == label);
    }
    found
}

/// Étiquette d'un en-tête PEM, seul sur sa ligne. Sans tiret ni minuscule, elle ne peut pas porter
/// la suite d'un fichier mis sur une seule ligne.
fn pem_label(mut line: &[u8]) -> Option<&[u8]> {
    while let Some(shorter) = line.strip_suffix(b" ") {
        line = shorter;
    }
    let label = line.strip_prefix(b"-----BEGIN ")?.strip_suffix(b"-----")?;
    label
        .iter()
        .all(|&byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b' ')
        .then_some(label)
}

/// Réglages Zenoh, en JSON5, des fichiers que ce bout doit fournir ; chacun est lu une fois pour
/// refuser tout de suite celui qui manque ou que Zenoh lirait mal.
pub(crate) fn settings(
    credentials: &QuicCredentials,
    endpoint: Endpoint,
) -> Result<Vec<(&'static str, String)>, OpenError> {
    let needed: &[_] = match endpoint {
        Endpoint::Listen(_) => &[
            (
                Credential::Certificate,
                &credentials.certificate,
                CERTIFICATES,
                "transport/link/tls/listen_certificate",
            ),
            (
                Credential::PrivateKey,
                &credentials.private_key,
                PRIVATE_KEYS,
                "transport/link/tls/listen_private_key",
            ),
        ],
        Endpoint::Connect(_) => &[(
            Credential::Authority,
            &credentials.authority,
            CERTIFICATES,
            "transport/link/tls/root_ca_certificate",
        )],
    };
    needed
        .iter()
        .map(|&(element, path, labels, key)| {
            let path = path.as_ref().ok_or(OpenError::MissingCredential(element))?;
            let unreadable = |source| OpenError::UnreadableCredential { element, source };
            let refused = |kind, why| unreadable(io::Error::new(kind, why));
            let path = path
                .to_str()
                .ok_or_else(|| refused(io::ErrorKind::InvalidInput, "chemin hors UTF-8"))?;
            // Zenoh recopie le chemin dans une liste `clé=valeur` de réglages, qu'il découpe à
            // ces caractères.
            if path.contains([';', '?']) {
                return Err(refused(
                    io::ErrorKind::InvalidInput,
                    "chemin avec un caractère que Zenoh lirait comme un réglage",
                ));
            }
            let contents = std::fs::read(path).map_err(unreadable)?;
            if !has_pem_block(&contents, labels) {
                return Err(refused(
                    io::ErrorKind::InvalidData,
                    "aucun bloc PEM du type attendu, ou un en-tête PEM incomplet",
                ));
            }
            Ok((key, json_string(path)))
        })
        .collect()
}

fn json_string(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        match character {
            '"' | '\\' => quoted.extend(['\\', character]),
            // U+2028 et U+2029 ne sont pas des caractères de contrôle, mais Zenoh refuse le
            // réglage s'ils sont écrits tels quels.
            escaped if escaped.is_control() || matches!(escaped, '\u{2028}' | '\u{2029}') => {
                quoted.push_str(&format!("\\u{:04x}", u32::from(escaped)));
            }
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_private_key_that_zenoh_reads_is_accepted() {
        for label in ["PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY"] {
            let block = format!("-----BEGIN {label}-----\nQUJD\n-----END {label}-----\n");
            assert!(has_pem_block(block.as_bytes(), PRIVATE_KEYS), "{label}");
        }
        // Un bloc d'un autre type peut précéder la clé, comme les paramètres d'une clé EC.
        let preceded = b"-----BEGIN EC PARAMETERS----- \r\n-----BEGIN EC PRIVATE KEY-----\r\n";
        assert!(has_pem_block(preceded, PRIVATE_KEYS));
    }

    #[test]
    fn a_file_without_a_complete_header_of_the_expected_type_is_refused() {
        for contents in [
            "",
            "-----BEGIN ENCRYPTED PRIVATE KEY-----\n",
            "-----BEGIN CERTIFICATE-----\n",
            "-----BEGIN PRIVATE KEY\n",
            "-----BEGIN PRIVATE KEY------\n",
            " -----BEGIN PRIVATE KEY-----\n",
            "-----BEGIN PRIVATE KEY-----\t\n",
            "-----BEGIN PRIVATE KEY-----\n-----BEGIN\n",
        ] {
            assert!(
                !has_pem_block(contents.as_bytes(), PRIVATE_KEYS),
                "{contents:?}"
            );
        }
    }

    #[test]
    fn a_path_is_quoted_for_json() {
        assert_eq!(json_string("a/b c"), r#""a/b c""#);
        assert_eq!(json_string("a\"b\\c\nd"), r#""a\"b\\c\u000ad""#);
        assert_eq!(json_string("\u{2028}\u{2029}"), r#""\u2028\u2029""#);
    }
}
