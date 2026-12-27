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
/// Zenoh relit ces fichiers lui-même : le bout qui écoute à l'ouverture, celui qui joint à chaque
/// tentative. `Debug` dit lesquels sont donnés, pas leur chemin.
#[derive(Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuicCredentials {
    /// Certificat du bout qui écoute, suivi de sa chaîne. Il doit porter l'adresse jointe.
    pub certificate: Option<PathBuf>,
    /// Clé privée de ce certificat.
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

/// Réglages Zenoh, en JSON5, des fichiers que ce bout doit fournir ; chacun est lu une fois pour
/// refuser tout de suite celui qui manque.
pub(crate) fn settings(
    credentials: &QuicCredentials,
    endpoint: Endpoint,
) -> Result<Vec<(&'static str, String)>, OpenError> {
    let needed: &[_] = match endpoint {
        Endpoint::Listen(_) => &[
            (
                Credential::Certificate,
                &credentials.certificate,
                "transport/link/tls/listen_certificate",
            ),
            (
                Credential::PrivateKey,
                &credentials.private_key,
                "transport/link/tls/listen_private_key",
            ),
        ],
        Endpoint::Connect(_) => &[(
            Credential::Authority,
            &credentials.authority,
            "transport/link/tls/root_ca_certificate",
        )],
    };
    needed
        .iter()
        .map(|&(element, path, key)| {
            let path = path.as_ref().ok_or(OpenError::MissingCredential(element))?;
            let unreadable = |source| OpenError::UnreadableCredential { element, source };
            let contents = std::fs::read(path).map_err(unreadable)?;
            if !contents.windows(11).any(|window| window == b"-----BEGIN ") {
                return Err(unreadable(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "aucun bloc PEM",
                )));
            }
            let path = path.to_str().ok_or_else(|| {
                unreadable(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "chemin hors UTF-8",
                ))
            })?;
            Ok((key, json_string(path)))
        })
        .collect()
}

fn json_string(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        match character {
            '"' | '\\' => quoted.extend(['\\', character]),
            control if control.is_control() => {
                quoted.push_str(&format!("\\u{:04x}", u32::from(control)));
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
    fn a_path_is_quoted_for_json() {
        assert_eq!(json_string("a/b c"), r#""a/b c""#);
        assert_eq!(json_string("a\"b\\c\nd"), r#""a\"b\\c\u000ad""#);
    }
}
