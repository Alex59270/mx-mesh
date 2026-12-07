use mx_core::{
    Attestation, AuthorFingerprint, CompressedUnit, Envelope, OpId, OperationError, ParentPrefix,
    PublicKey, Resolver, VerifiedOp,
};

use crate::hash::domain_hash;
use crate::unit::{op_id, signed_message, verify_strict};

pub(crate) const AUTHOR_FINGERPRINT_CONTEXT: &str = "mx/v1/author-fp";

/// Nombre maximal de combinaisons (auteur, parents) que l'ouverture essaie : le produit des
/// nombres de candidats de chaque référence.
pub const MAX_RESOLUTION_TRIES: usize = 16;

/// Empreinte de 4 octets d'une clé d'auteur : les premiers octets de SHA-256 de
/// `"mx/v1/author-fp" ‖ clé`.
#[must_use]
pub fn author_fingerprint(key: &PublicKey) -> AuthorFingerprint {
    let digest = domain_hash(AUTHOR_FINGERPRINT_CONTEXT, &[&key.0]);
    let mut bytes = [0; 4];
    for (byte, hashed) in bytes.iter_mut().zip(digest) {
        *byte = hashed;
    }
    AuthorFingerprint(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CompressError {
    #[error("seule la forme 0 se compresse")]
    UnsupportedForm,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResolveError {
    /// Références sans candidat, dans l'ordre du fil et sans doublon : ce qu'il faut obtenir
    /// avant de rouvrir.
    #[error("références non résolues : auteur {author:?}, parents {parents:?}")]
    Unresolved {
        author: Option<AuthorFingerprint>,
        parents: Vec<ParentPrefix>,
    },
    #[error("{combinations} combinaisons à essayer, au plus {MAX_RESOLUTION_TRIES} permis")]
    TooManyCandidates { combinations: usize },
    #[error("opération reconstruite invalide : {0}")]
    Operation(#[from] OperationError),
    #[error("aucun candidat ne donne une signature valide")]
    InvalidSignature,
}

/// Compresse une enveloppe de forme 0 : chaque parent devient son préfixe, l'auteur son
/// empreinte ; la signature est reprise telle quelle.
///
/// # Errors
///
/// [`CompressError::UnsupportedForm`] pour un lot.
pub fn compress(envelope: &Envelope) -> Result<CompressedUnit, CompressError> {
    let Envelope::Unit { op, signature } = envelope else {
        return Err(CompressError::UnsupportedForm);
    };
    Ok(CompressedUnit::new(
        op,
        author_fingerprint(&op.author()),
        *signature,
    ))
}

/// Ouvre une forme compressée : demande au résolveur les candidats de l'auteur et de chaque
/// parent, reconstruit la forme canonique de chaque combinaison et garde celle dont la
/// signature est valide pour `verify_strict`. L'`OpId` et l'attestation sont ceux que
/// [`open`](crate::open) rendrait sur la forme canonique.
///
/// # Errors
///
/// [`ResolveError::Unresolved`] si une référence n'a aucun candidat ;
/// [`ResolveError::TooManyCandidates`] si le produit des nombres de candidats dépasse
/// [`MAX_RESOLUTION_TRIES`], sans rien vérifier ; [`ResolveError::InvalidSignature`] si aucune
/// combinaison ne vérifie, y compris quand une clé candidate est refusée.
#[must_use = "une forme compressée non ouverte n'est pas vérifiée"]
pub fn open_compressed(
    unit: &CompressedUnit,
    resolver: &impl Resolver,
) -> Result<VerifiedOp, ResolveError> {
    let authors = resolver.author_candidates(unit.author());
    let mut parents: Vec<(ParentPrefix, Vec<OpId>)> = Vec::new();
    for &prefix in unit.parents() {
        if !parents.iter().any(|(seen, _)| *seen == prefix) {
            parents.push((prefix, resolver.parent_candidates(prefix)));
        }
    }
    let missing_parents: Vec<ParentPrefix> = parents
        .iter()
        .filter(|(_, candidates)| candidates.is_empty())
        .map(|(prefix, _)| *prefix)
        .collect();
    if authors.is_empty() || !missing_parents.is_empty() {
        return Err(ResolveError::Unresolved {
            author: authors.is_empty().then_some(unit.author()),
            parents: missing_parents,
        });
    }
    let combinations = unit
        .parents()
        .iter()
        .filter_map(|prefix| parents.iter().find(|(seen, _)| seen == prefix))
        .fold(authors.len(), |count, (_, candidates)| {
            count.saturating_mul(candidates.len())
        });
    if combinations > MAX_RESOLUTION_TRIES {
        return Err(ResolveError::TooManyCandidates { combinations });
    }
    let choices: Vec<&[OpId]> = unit
        .parents()
        .iter()
        .filter_map(|prefix| parents.iter().find(|(seen, _)| seen == prefix))
        .map(|(_, candidates)| candidates.as_slice())
        .collect();
    for author in authors {
        for chosen in combinations_of(&choices) {
            if !chosen.is_sorted_by(|a, b| a < b) {
                continue;
            }
            let op = unit.rebuild(author, chosen)?;
            let id = op_id(&op);
            if verify_strict(author, &signed_message(&id), unit.signature()).is_ok() {
                return Ok(VerifiedOp::assume_verified(
                    id,
                    op,
                    Attestation::Unit(*unit.signature()),
                ));
            }
        }
    }
    Err(ResolveError::InvalidSignature)
}

fn combinations_of(choices: &[&[OpId]]) -> Vec<Vec<OpId>> {
    choices
        .iter()
        .fold(vec![Vec::new()], |partial, candidates| {
            partial
                .iter()
                .flat_map(|head| {
                    candidates.iter().map(move |&next| {
                        let mut grown = head.clone();
                        grown.push(next);
                        grown
                    })
                })
                .collect()
        })
}
