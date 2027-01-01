use alloc::vec;
use alloc::vec::Vec;

use mx_core::{
    Attestation, AuthorFingerprint, CodecError, CompressedUnit, EntityName, Envelope, NameRef,
    OpId, Operation, OperationError, ParentPrefix, PublicKey, Resolver, ShortNameId, TryResolver,
    VerifiedOp,
};

use crate::hash::domain_hash;
use crate::unit::{op_id, signed_message, verify_strict};

pub(crate) const AUTHOR_FINGERPRINT_CONTEXT: &str = "mx/v1/author-fp";
pub(crate) const NAME_ID_CONTEXT: &str = "mx/v1/name-id";

/// Nombre maximal de combinaisons (nom, auteur, parents) que l'ouverture essaie : produit des
/// nombres de candidats de chaque référence en formes 3 et 5, et taille de la frontière
/// courante (parents internes compris) à chaque étape en forme 4.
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

/// Identifiant court d'un nom : les 8 premiers octets de SHA-256 de `"mx/v1/name-id" ‖ texte
/// du nom` (`/` initial compris).
#[must_use]
pub fn name_short_id(name: &EntityName) -> ShortNameId {
    let digest = domain_hash(NAME_ID_CONTEXT, &[name.as_str().as_bytes()]);
    let mut bytes = [0; 8];
    for (byte, hashed) in bytes.iter_mut().zip(digest) {
        *byte = hashed;
    }
    ShortNameId(bytes)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CompressError {
    #[error("cette enveloppe n'est pas de la forme que cette fonction compresse")]
    UnsupportedForm,
    #[error("lot ou preuve incohérent : {0}")]
    Shape(#[from] CodecError),
    /// Deux parents de l'opération partagent leur préfixe : les préfixes d'une forme compressée
    /// sont strictement croissants, cette opération n'a donc pas de forme compressée.
    #[error("deux parents partagent le préfixe {0:?}")]
    ParentPrefixCollision(ParentPrefix),
}

/// Refuse une opération dont deux parents ont le même préfixe.
pub(crate) fn check_parent_prefixes(op: &Operation) -> Result<(), CompressError> {
    let prefixes = op.parents().iter().map(OpId::prefix);
    let collision = prefixes
        .clone()
        .zip(prefixes.skip(1))
        .find_map(|(earlier, later)| (earlier == later).then_some(later));
    collision.map_or(Ok(()), |prefix| {
        Err(CompressError::ParentPrefixCollision(prefix))
    })
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ResolveError {
    /// Références sans candidat, dans l'ordre du fil et sans doublon : ce qu'il faut obtenir
    /// avant de rouvrir.
    #[error("références non résolues : nom {name:?}, auteur {author:?}, parents {parents:?}")]
    Unresolved {
        name: Option<ShortNameId>,
        author: Option<AuthorFingerprint>,
        parents: Vec<ParentPrefix>,
    },
    #[error("{combinations} combinaisons à essayer, plafond de résolution dépassé")]
    TooManyCandidates { combinations: usize },
    #[error("opération reconstruite invalide : {0}")]
    Operation(#[from] OperationError),
    #[error("aucun candidat ne donne une signature valide")]
    InvalidSignature,
}

/// Compresse une enveloppe de forme 0 : chaque parent devient son préfixe, l'auteur son
/// empreinte ; le nom reste complet et la signature est reprise telle quelle.
///
/// # Errors
///
/// [`CompressError::UnsupportedForm`] pour un lot ;
/// [`CompressError::ParentPrefixCollision`] si deux parents partagent leur préfixe.
pub fn compress(envelope: &Envelope) -> Result<CompressedUnit, CompressError> {
    let Envelope::Unit { op, signature } = envelope else {
        return Err(CompressError::UnsupportedForm);
    };
    check_parent_prefixes(op)?;
    Ok(CompressedUnit::new(
        op,
        NameRef::Full(op.id().clone()),
        author_fingerprint(&op.author()),
        *signature,
    ))
}

/// Comme [`compress`], mais le nom est remplacé par son identifiant court.
///
/// # Errors
///
/// Celles de [`compress`].
pub fn compress_short(envelope: &Envelope) -> Result<CompressedUnit, CompressError> {
    let Envelope::Unit { op, signature } = envelope else {
        return Err(CompressError::UnsupportedForm);
    };
    check_parent_prefixes(op)?;
    Ok(CompressedUnit::new(
        op,
        NameRef::Short(name_short_id(op.id())),
        author_fingerprint(&op.author()),
        *signature,
    ))
}

/// Ouvre une forme compressée : demande au résolveur les candidats du nom (s'il est court), de
/// l'auteur et de chaque parent, écarte les noms d'une autre classe que celle du fil ainsi que
/// les candidats de parent qui ne commencent pas par leur préfixe, reconstruit la forme canonique de
/// chaque combinaison restante et garde celle dont la signature est valide pour
/// `verify_strict`. L'`OpId` et l'attestation sont ceux que [`open`](crate::open) rendrait sur
/// la forme canonique.
///
/// # Errors
///
/// [`ResolveError::Unresolved`] si une référence n'a aucun candidat (vérifié avant
/// [`ResolveError::TooManyCandidates`] ; un identifiant court est inconnu quand le résolveur
/// ne donne aucun nom) ; [`ResolveError::TooManyCandidates`] si le produit des nombres de
/// candidats dépasse [`MAX_RESOLUTION_TRIES`], sans rien vérifier ;
/// [`ResolveError::Operation`] si une opération reconstruite viole un invariant de
/// [`Operation::new`](mx_core::Operation::new) ; [`ResolveError::InvalidSignature`] si aucune
/// combinaison ne vérifie, y compris quand une clé candidate est refusée.
#[must_use = "une forme compressée non ouverte n'est pas vérifiée"]
pub fn open_compressed(
    unit: &CompressedUnit,
    resolver: &impl Resolver,
) -> Result<VerifiedOp, ResolveError> {
    match open_compressed_try(unit, resolver, MAX_RESOLUTION_TRIES) {
        Ok(result) => result,
        Err(never) => match never {},
    }
}

/// Reconstruit, sans vérifier aucune signature, les opérations que `unit` peut désigner sous un
/// nom que `wanted` retient, et rend la première réponse de `known` à leur `OpId`. Ce que `known`
/// reconnaît n'est pas vérifié pour autant : la signature de `unit` n'est pas lue.
///
/// `None` si une référence manque ou si les candidats dépassent `max_tries`, comme à l'ouverture.
///
/// # Errors
///
/// Celle du résolveur ou de `known`.
pub fn recognise_compressed<R: TryResolver, T>(
    unit: &CompressedUnit,
    resolver: &R,
    max_tries: usize,
    wanted: impl Fn(&EntityName) -> bool,
    mut known: impl FnMut(OpId) -> Result<Option<T>, R::Error>,
) -> Result<Option<T>, R::Error> {
    let names = match unit.name() {
        NameRef::Full(name) => vec![name.clone()],
        NameRef::Short(short) => resolver.name_candidates(*short)?,
    };
    let authors = resolver.author_candidates(unit.author())?;
    let mut parents = Vec::with_capacity(unit.parents().len());
    for &prefix in unit.parents() {
        parents.push(parent_candidates_of(resolver, prefix)?);
    }
    let combinations = parents.iter().fold(
        authors.len().saturating_mul(names.len()),
        |count, candidates| count.saturating_mul(candidates.len()),
    );
    if combinations > max_tries {
        return Ok(None);
    }
    let choices: Vec<&[OpId]> = parents.iter().map(Vec::as_slice).collect();
    for name in names
        .iter()
        .filter(|name| name.class() == unit.class() && wanted(name))
    {
        for &author in &authors {
            for chosen in combinations_of(&choices) {
                let Ok(op) = unit.rebuild(name.clone(), author, chosen) else {
                    return Ok(None);
                };
                if let Some(found) = known(op_id(&op))? {
                    return Ok(Some(found));
                }
            }
        }
    }
    Ok(None)
}

pub(crate) fn open_compressed_try<R: TryResolver>(
    unit: &CompressedUnit,
    resolver: &R,
    max_tries: usize,
) -> Result<Result<VerifiedOp, ResolveError>, R::Error> {
    let names = match unit.name() {
        NameRef::Full(name) => vec![name.clone()],
        NameRef::Short(short) => resolver.name_candidates(*short)?,
    };
    let authors = resolver.author_candidates(unit.author())?;
    let mut parents = Vec::with_capacity(unit.parents().len());
    for &prefix in unit.parents() {
        parents.push((prefix, parent_candidates_of(resolver, prefix)?));
    }
    let missing_parents: Vec<ParentPrefix> = parents
        .iter()
        .filter(|(_, candidates)| candidates.is_empty())
        .map(|(prefix, _)| *prefix)
        .collect();
    if names.is_empty() || authors.is_empty() || !missing_parents.is_empty() {
        let name = match unit.name() {
            NameRef::Short(short) if names.is_empty() => Some(*short),
            _ => None,
        };
        return Ok(Err(ResolveError::Unresolved {
            name,
            author: authors.is_empty().then_some(unit.author()),
            parents: missing_parents,
        }));
    }
    let combinations = parents.iter().fold(
        authors.len().saturating_mul(names.len()),
        |count, (_, candidates)| count.saturating_mul(candidates.len()),
    );
    if combinations > max_tries {
        return Ok(Err(ResolveError::TooManyCandidates { combinations }));
    }
    let choices: Vec<&[OpId]> = parents
        .iter()
        .map(|(_, candidates)| candidates.as_slice())
        .collect();
    for name in names.iter().filter(|name| name.class() == unit.class()) {
        for &author in &authors {
            for chosen in combinations_of(&choices) {
                let op = match unit.rebuild(name.clone(), author, chosen) {
                    Ok(op) => op,
                    Err(error) => return Ok(Err(error.into())),
                };
                let id = op_id(&op);
                if verify_strict(author, &signed_message(&id), unit.signature()).is_ok() {
                    return Ok(Ok(VerifiedOp::assume_verified(
                        id,
                        op,
                        Attestation::Unit(*unit.signature()),
                    )));
                }
            }
        }
    }
    Ok(Err(ResolveError::InvalidSignature))
}

/// Les candidats du résolveur pour `prefix` qui commencent bien par lui : le résolveur n'est
/// jamais cru.
pub(crate) fn parent_candidates_of<R: TryResolver>(
    resolver: &R,
    prefix: ParentPrefix,
) -> Result<Vec<OpId>, R::Error> {
    let mut candidates = resolver.parent_candidates(prefix)?;
    candidates.retain(|id| id.prefix() == prefix);
    Ok(candidates)
}

pub(crate) fn combinations_of<T: Clone>(choices: &[&[T]]) -> Vec<Vec<T>> {
    choices
        .iter()
        .fold(vec![Vec::new()], |partial, candidates| {
            partial
                .iter()
                .flat_map(|head| {
                    candidates.iter().map(move |next| {
                        let mut grown = head.clone();
                        grown.push(next.clone());
                        grown
                    })
                })
                .collect()
        })
}
