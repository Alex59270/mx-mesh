use alloc::vec;
use alloc::vec::Vec;

use mx_core::{
    AuthorFingerprint, Envelope, ParentPrefix, ShortNameId, TryResolver, VerifiedOp, WireEnvelope,
};

use crate::batch::{open_batch, open_proof};
use crate::compressed::{open_compressed_try, ResolveError, MAX_RESOLUTION_TRIES};
use crate::compressed_batch::{
    open_compressed_batch_try, open_compressed_proof_try, BatchResolveError,
};
use crate::unit::{open, OpenError};

/// Références d'une forme compressée que le résolveur n'a pas su résoudre, dans l'ordre du
/// fil et sans doublon.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissingRefs {
    pub names: Vec<ShortNameId>,
    pub authors: Vec<AuthorFingerprint>,
    pub parents: Vec<ParentPrefix>,
}

impl MissingRefs {
    fn push_unique<T: PartialEq>(into: &mut Vec<T>, items: impl IntoIterator<Item = T>) {
        for item in items {
            if !into.contains(&item) {
                into.push(item);
            }
        }
    }
}

/// Motif de refus d'une enveloppe sur le fil par [`open_wire`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WireOpenError {
    #[error("enveloppe canonique refusée : {0}")]
    Canonical(#[from] OpenError),
    #[error("forme compressée refusée : {0}")]
    Compressed(#[from] ResolveError),
    #[error("lot compressé refusé : {0}")]
    CompressedBatch(#[from] BatchResolveError),
}

/// Issue de l'ouverture d'une [`WireEnvelope`] par [`open_wire`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireOpened {
    /// Opérations vérifiées, dans l'ordre du fil.
    Verified(Vec<VerifiedOp>),
    /// Références sans candidat dans le résolveur, dans l'ordre du fil et sans doublon.
    Unresolved(MissingRefs),
    /// Enveloppe refusée (signature, clé, forme ou limite de candidats).
    Refused(WireOpenError),
}

/// Ouvre par valeur toute enveloppe sur le fil (formes 0 à 5), sans cloner les enveloppes
/// canoniques et en propageant toute erreur typée du [`TryResolver`].
///
/// # Errors
///
/// Erreur renvoyée par `resolver` lors de la recherche de candidats sur les formes compressées.
#[must_use = "une enveloppe non ouverte n'est pas vérifiée"]
pub fn open_wire<R: TryResolver>(
    envelope: WireEnvelope,
    resolver: &R,
) -> Result<WireOpened, R::Error> {
    open_wire_limited(envelope, resolver, MAX_RESOLUTION_TRIES)
}

/// Comme [`open_wire`], avec un plafond local de `max_tries` combinaisons à essayer pour une
/// forme compressée, au lieu de [`MAX_RESOLUTION_TRIES`]. Un plafond supérieur à
/// [`MAX_RESOLUTION_TRIES`] est ramené à celui-ci.
///
/// # Errors
///
/// Erreur renvoyée par `resolver` lors de la recherche de candidats sur les formes compressées.
#[must_use = "une enveloppe non ouverte n'est pas vérifiée"]
pub fn open_wire_limited<R: TryResolver>(
    envelope: WireEnvelope,
    resolver: &R,
    max_tries: usize,
) -> Result<WireOpened, R::Error> {
    let max_tries = max_tries.min(MAX_RESOLUTION_TRIES);
    match envelope {
        WireEnvelope::Canonical(envelope @ Envelope::Unit { .. }) => Ok(match open(envelope) {
            Ok(verified) => WireOpened::Verified(vec![verified]),
            Err(error) => WireOpened::Refused(WireOpenError::Canonical(error)),
        }),
        WireEnvelope::Canonical(batch @ Envelope::Batch { .. }) => Ok(match open_batch(batch) {
            Ok(ops) => WireOpened::Verified(ops),
            Err(error) => WireOpened::Refused(WireOpenError::Canonical(error)),
        }),
        WireEnvelope::Canonical(proof @ Envelope::BatchProof { .. }) => {
            Ok(match open_proof(proof) {
                Ok(verified) => WireOpened::Verified(vec![verified]),
                Err(error) => WireOpened::Refused(WireOpenError::Canonical(error)),
            })
        }
        WireEnvelope::CompressedUnit(unit) => {
            Ok(single(open_compressed_try(&unit, resolver, max_tries)?))
        }
        WireEnvelope::CompressedBatch(batch) => Ok(batch_outcome(open_compressed_batch_try(
            &batch, resolver, max_tries,
        )?)),
        WireEnvelope::CompressedProof(proof) => Ok(single(open_compressed_proof_try(
            &proof, resolver, max_tries,
        )?)),
    }
}

fn single(result: Result<VerifiedOp, ResolveError>) -> WireOpened {
    match result {
        Ok(verified) => WireOpened::Verified(vec![verified]),
        Err(ResolveError::Unresolved {
            name,
            author,
            parents,
        }) => WireOpened::Unresolved(MissingRefs {
            names: name.into_iter().collect(),
            authors: author.into_iter().collect(),
            parents,
        }),
        Err(other) => WireOpened::Refused(WireOpenError::Compressed(other)),
    }
}

fn batch_outcome(result: Result<Vec<VerifiedOp>, BatchResolveError>) -> WireOpened {
    match result {
        Ok(ops) => WireOpened::Verified(ops),
        Err(BatchResolveError::Unresolved { entries }) => {
            let mut missing = MissingRefs::default();
            for entry in entries {
                MissingRefs::push_unique(&mut missing.names, entry.name);
                MissingRefs::push_unique(&mut missing.authors, entry.author);
                MissingRefs::push_unique(&mut missing.parents, entry.parents);
            }
            WireOpened::Unresolved(missing)
        }
        Err(other) => WireOpened::Refused(WireOpenError::CompressedBatch(other)),
    }
}
