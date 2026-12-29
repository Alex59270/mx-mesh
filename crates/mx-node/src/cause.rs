//! La cause d'une erreur du système, dite à l'opérateur.

use std::io;

/// La cause d'une erreur du système, en français.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cause(pub io::ErrorKind);

impl core::fmt::Display for Cause {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.0 {
            io::ErrorKind::NotFound => f.write_str("fichier ou dossier introuvable"),
            io::ErrorKind::PermissionDenied => f.write_str("accès refusé"),
            io::ErrorKind::IsADirectory => f.write_str("est un dossier"),
            io::ErrorKind::NotADirectory => f.write_str("n'est pas un dossier"),
            io::ErrorKind::StorageFull => f.write_str("disque plein"),
            io::ErrorKind::WouldBlock => f.write_str("ressource momentanément indisponible"),
            io::ErrorKind::AddrInUse => f.write_str("adresse déjà employée"),
            io::ErrorKind::AddrNotAvailable => {
                f.write_str("adresse indisponible sur cette machine")
            }
            kind => write!(f, "erreur système ({kind})"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_cause_is_said_in_french() {
        for (kind, said) in [
            (io::ErrorKind::NotFound, "fichier ou dossier introuvable"),
            (io::ErrorKind::PermissionDenied, "accès refusé"),
            (io::ErrorKind::IsADirectory, "est un dossier"),
            (io::ErrorKind::NotADirectory, "n'est pas un dossier"),
            (io::ErrorKind::StorageFull, "disque plein"),
            (
                io::ErrorKind::WouldBlock,
                "ressource momentanément indisponible",
            ),
            (io::ErrorKind::AddrInUse, "adresse déjà employée"),
            (
                io::ErrorKind::AddrNotAvailable,
                "adresse indisponible sur cette machine",
            ),
            (io::ErrorKind::TimedOut, "erreur système (timed out)"),
        ] {
            assert_eq!(Cause(kind).to_string(), said);
        }
    }
}
