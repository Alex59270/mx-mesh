//! Taille du moteur dans un ELF du firmware : Flash totale moins le corpus pré-signé.

use crate::elf::{contient_un_symbole, parse_elf32_sizes, ElfError};

/// Routine de signature Ed25519 ; la vérification ne l'appelle pas.
const SYMBOLE_SIGNATURE: &str = "raw_sign";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TailleError {
    #[error(transparent)]
    Elf(#[from] ElfError),
    #[error("corpus vide")]
    CorpusVide,
    #[error("corpus absent de l'ELF")]
    CorpusAbsent,
    #[error("signature Ed25519 absente de l'ELF (feature `signature` ?)")]
    SignatureAbsente,
    #[error("Flash plus petite que le corpus")]
    FlashPlusPetiteQueLeCorpus,
}

/// Octets de Flash hors corpus. `Ok` prouve que la routine de signature est liée, pas qu'un
/// chemin du firmware l'appelle.
///
/// # Errors
///
/// Rend [`TailleError`] si l'ELF est illisible, si `corpus` est vide, absent de l'ELF ou plus
/// grand que la Flash chargée, ou si la signature Ed25519 n'est pas liée.
pub fn taille_moteur(elf: &[u8], corpus: &[u8]) -> Result<u64, TailleError> {
    // La RAM ne change pas la Flash : aucune plage à fournir.
    let flash = parse_elf32_sizes(elf, 0, 0)?.flash_bytes;
    if corpus.is_empty() {
        return Err(TailleError::CorpusVide);
    }
    if !elf.windows(corpus.len()).any(|fenetre| fenetre == corpus) {
        return Err(TailleError::CorpusAbsent);
    }
    if !contient_un_symbole(elf, SYMBOLE_SIGNATURE)? {
        return Err(TailleError::SignatureAbsente);
    }
    u64::try_from(corpus.len())
        .ok()
        .and_then(|octets| flash.checked_sub(octets))
        .ok_or(TailleError::FlashPlusPetiteQueLeCorpus)
}

/// Lignes affichées en CI. Au-dessus du plafond, la seconde est une annotation GitHub ; la mesure
/// reste réussie.
#[must_use]
pub fn compte_rendu(moteur: u64, plafond: u64) -> String {
    let ecart = i128::from(moteur) - i128::from(plafond);
    let mut texte = format!(
        "taille moteur classe 0 : {moteur} o ; plafond {plafond} o ; marge {} o ; écart {ecart:+} o\n",
        -ecart
    );
    if ecart > 0 {
        texte.push_str(&format!(
            "::warning::taille du moteur en classe 0 au-dessus du plafond de {ecart} o\n"
        ));
    }
    texte
}
