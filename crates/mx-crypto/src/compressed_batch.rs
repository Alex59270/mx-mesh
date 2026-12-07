use mx_core::{
    AuthorFingerprint, CompressedBatch, CompressedBatchProof, CompressedOp, EntityName, Envelope,
    NameRef, OpId, Operation, OperationError, ParentPrefix, PublicKey, Resolver, ShortNameId,
    VerifiedOp,
};

use crate::batch::{open_batch, open_proof};
use crate::compressed::{
    author_fingerprint, combinations_of, name_short_id, CompressError, ResolveError,
    MAX_RESOLUTION_TRIES,
};

/// Ce qui manque à une entrée d'un lot compressé pour être résolue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedEntry {
    /// Rang de l'entrée dans le lot, à partir de 0.
    pub position: u32,
    /// L'identifiant court sans nom connu.
    pub name: Option<ShortNameId>,
    /// L'empreinte sans clé enrôlée.
    pub author: Option<AuthorFingerprint>,
    /// Préfixes sans `OpId` connu, dans l'ordre du fil et sans doublon.
    pub parents: Vec<ParentPrefix>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BatchResolveError {
    /// Les entrées qui ont une référence sans candidat, toutes listées : aucune opération du
    /// lot n'est vérifiable tant que la racine n'est pas recalculée.
    #[error("{} entrées non résolues", .entries.len())]
    Unresolved { entries: Vec<UnresolvedEntry> },
    #[error("empreintes d'auteur différentes dans un lot : {first:?} et {other:?}")]
    MixedAuthors {
        first: AuthorFingerprint,
        other: AuthorFingerprint,
    },
    #[error("{combinations} combinaisons à essayer, au plus {MAX_RESOLUTION_TRIES} permis")]
    TooManyCandidates { combinations: usize },
    #[error("opération reconstruite invalide : {0}")]
    Operation(#[from] OperationError),
    #[error("aucune combinaison ne donne une signature de racine valide")]
    InvalidSignature,
}

fn compressed_ops(ops: &[Operation], short: bool) -> Vec<CompressedOp> {
    ops.iter()
        .map(|op| {
            let name = if short {
                NameRef::Short(name_short_id(op.id()))
            } else {
                NameRef::Full(op.id().clone())
            };
            CompressedOp::new(op, name, author_fingerprint(&op.author()))
        })
        .collect()
}

fn compress_batch_with(envelope: &Envelope, short: bool) -> Result<CompressedBatch, CompressError> {
    let Envelope::Batch {
        ops,
        root_signature,
    } = envelope
    else {
        return Err(CompressError::UnsupportedForm);
    };
    Ok(CompressedBatch::new(
        compressed_ops(ops, short),
        *root_signature,
    )?)
}

fn compress_proof_with(
    envelope: &Envelope,
    short: bool,
) -> Result<CompressedBatchProof, CompressError> {
    let Envelope::BatchProof {
        op,
        position,
        batch_size,
        siblings,
        root_signature,
    } = envelope
    else {
        return Err(CompressError::UnsupportedForm);
    };
    let Some(entry) = compressed_ops(std::slice::from_ref(op), short).pop() else {
        return Err(CompressError::UnsupportedForm);
    };
    Ok(CompressedBatchProof::new(
        entry,
        *position,
        *batch_size,
        siblings.clone(),
        *root_signature,
    )?)
}

/// Compresse une enveloppe de forme 1 : chaque entrée est une opération compressée comme
/// [`compress`](crate::compress) le fait, sans auteur mis en facteur. La signature de la
/// racine est reprise telle quelle : elle porte sur les `OpId` de la forme canonique.
///
/// # Errors
///
/// [`CompressError::UnsupportedForm`] si l'enveloppe n'est pas un lot entier ;
/// [`CompressError::Shape`] si le lot est vide ou trop grand.
pub fn compress_batch(envelope: &Envelope) -> Result<CompressedBatch, CompressError> {
    compress_batch_with(envelope, false)
}

/// Comme [`compress_batch`], mais chaque nom est remplacé par son identifiant court.
///
/// # Errors
///
/// Celles de [`compress_batch`].
pub fn compress_batch_short(envelope: &Envelope) -> Result<CompressedBatch, CompressError> {
    compress_batch_with(envelope, true)
}

/// Compresse une enveloppe de forme 2 : l'opération comme [`compress`](crate::compress), le
/// chemin et la signature de la racine repris tels quels.
///
/// # Errors
///
/// [`CompressError::UnsupportedForm`] si l'enveloppe n'est pas un lot avec preuve ;
/// [`CompressError::Shape`] si la position, N et le nombre de frères sont incohérents.
pub fn compress_proof(envelope: &Envelope) -> Result<CompressedBatchProof, CompressError> {
    compress_proof_with(envelope, false)
}

/// Comme [`compress_proof`], mais le nom est remplacé par son identifiant court.
///
/// # Errors
///
/// Celles de [`compress_proof`].
pub fn compress_proof_short(envelope: &Envelope) -> Result<CompressedBatchProof, CompressError> {
    compress_proof_with(envelope, true)
}

/// Candidats des références d'une entrée : les noms, puis les `OpId` de chaque préfixe
/// distinct, dans l'ordre du fil.
struct Candidates {
    names: Vec<EntityName>,
    parents: Vec<(ParentPrefix, Vec<OpId>)>,
}

impl Candidates {
    fn of(entry: &CompressedOp, resolver: &impl Resolver) -> Self {
        let names = match entry.name() {
            NameRef::Full(name) => vec![name.clone()],
            NameRef::Short(short) => resolver.name_candidates(*short),
        };
        let mut parents: Vec<(ParentPrefix, Vec<OpId>)> = Vec::new();
        for &prefix in entry.parents() {
            if !parents.iter().any(|(seen, _)| *seen == prefix) {
                parents.push((prefix, resolver.parent_candidates(prefix)));
            }
        }
        Self { names, parents }
    }

    fn candidates_of(&self, prefix: ParentPrefix) -> &[OpId] {
        self.parents
            .iter()
            .find(|(seen, _)| *seen == prefix)
            .map_or(&[], |(_, candidates)| candidates.as_slice())
    }

    /// L'identifiant court sans nom et les préfixes sans `OpId` ; l'auteur n'est pas ici.
    fn missing(&self, entry: &CompressedOp) -> (Option<ShortNameId>, Vec<ParentPrefix>) {
        let name = match entry.name() {
            NameRef::Short(short) if self.names.is_empty() => Some(*short),
            _ => None,
        };
        let parents = self
            .parents
            .iter()
            .filter(|(_, candidates)| candidates.is_empty())
            .map(|(prefix, _)| *prefix)
            .collect();
        (name, parents)
    }

    /// Nombre de combinaisons (nom, parents) de l'entrée, saturé.
    fn tries(&self, entry: &CompressedOp) -> usize {
        entry
            .parents()
            .iter()
            .fold(self.names.len(), |count, &prefix| {
                count.saturating_mul(self.candidates_of(prefix).len())
            })
    }

    /// Les opérations que l'entrée peut être pour l'auteur `author` : une par combinaison
    /// dont le nom est de la classe de l'entrée et dont les parents sont strictement
    /// croissants.
    fn operations(
        &self,
        entry: &CompressedOp,
        author: PublicKey,
    ) -> Result<Vec<Operation>, OperationError> {
        let choices: Vec<&[OpId]> = entry
            .parents()
            .iter()
            .map(|&prefix| self.candidates_of(prefix))
            .collect();
        let chosen = combinations_of(&choices);
        let mut operations = Vec::new();
        for name in self
            .names
            .iter()
            .filter(|name| name.class() == entry.class())
        {
            for parents in chosen
                .iter()
                .filter(|parents| parents.is_sorted_by(|a, b| a < b))
            {
                operations.push(entry.rebuild(name.clone(), author, parents.clone())?);
            }
        }
        Ok(operations)
    }
}

/// Ouvre un lot compressé : résout chaque entrée (nom, parents) et l'auteur commun, rebuilt
/// la forme canonique de chaque combinaison et la fait ouvrir par [`open_batch`], qui
/// recalcule les `OpId` et la racine et vérifie strictement la signature. Le résultat est
/// celui de [`open_batch`] sur la forme canonique : mêmes opérations, même ordre, mêmes
/// preuves d'inclusion.
///
/// # Errors
///
/// [`BatchResolveError::MixedAuthors`] si deux entrées n'ont pas la même empreinte ;
/// [`BatchResolveError::Unresolved`] si une référence n'a aucun candidat, avec toutes les
/// entrées concernées ; [`BatchResolveError::TooManyCandidates`] si le produit des nombres de
/// candidats de l'auteur et de toutes les entrées dépasse [`MAX_RESOLUTION_TRIES`], sans rien
/// vérifier ; [`BatchResolveError::InvalidSignature`] si aucune combinaison ne vérifie.
#[must_use = "un lot compressé non ouvert n'est pas vérifié"]
pub fn open_compressed_batch(
    batch: &CompressedBatch,
    resolver: &impl Resolver,
) -> Result<Vec<VerifiedOp>, BatchResolveError> {
    let entries = batch.entries();
    let Some((first, rest)) = entries.split_first() else {
        return Err(BatchResolveError::InvalidSignature);
    };
    let fingerprint = first.author();
    if let Some(other) = rest
        .iter()
        .map(CompressedOp::author)
        .find(|other| *other != fingerprint)
    {
        return Err(BatchResolveError::MixedAuthors {
            first: fingerprint,
            other,
        });
    }
    let authors = resolver.author_candidates(fingerprint);
    let candidates: Vec<Candidates> = entries
        .iter()
        .map(|entry| Candidates::of(entry, resolver))
        .collect();
    let unresolved: Vec<UnresolvedEntry> = entries
        .iter()
        .zip(&candidates)
        .zip(0..)
        .filter_map(|((entry, candidates), position)| {
            let (name, parents) = candidates.missing(entry);
            let author = authors.is_empty().then_some(fingerprint);
            (name.is_some() || author.is_some() || !parents.is_empty()).then_some(UnresolvedEntry {
                position,
                name,
                author,
                parents,
            })
        })
        .collect();
    if !unresolved.is_empty() {
        return Err(BatchResolveError::Unresolved {
            entries: unresolved,
        });
    }
    let combinations = entries
        .iter()
        .zip(&candidates)
        .fold(authors.len(), |count, (entry, candidates)| {
            count.saturating_mul(candidates.tries(entry))
        });
    if combinations > MAX_RESOLUTION_TRIES {
        return Err(BatchResolveError::TooManyCandidates { combinations });
    }
    for author in authors {
        let per_entry = entries
            .iter()
            .zip(&candidates)
            .map(|(entry, candidates)| candidates.operations(entry, author))
            .collect::<Result<Vec<_>, _>>()?;
        let choices: Vec<&[Operation]> = per_entry.iter().map(Vec::as_slice).collect();
        for ops in combinations_of(&choices) {
            let envelope = Envelope::Batch {
                ops,
                root_signature: *batch.root_signature(),
            };
            if let Ok(opened) = open_batch(envelope) {
                return Ok(opened);
            }
        }
    }
    Err(BatchResolveError::InvalidSignature)
}

/// Ouvre un lot avec preuve compressé : résout l'entrée comme [`open_compressed_batch`], puis
/// fait ouvrir chaque combinaison par [`open_proof`]. La preuve et la signature de la racine
/// sont celles reçues ; l'`OpId` et l'attestation sont ceux de [`open_proof`] sur la forme
/// canonique.
///
/// # Errors
///
/// [`ResolveError::Unresolved`] si une référence n'a aucun candidat ;
/// [`ResolveError::TooManyCandidates`] au-delà de [`MAX_RESOLUTION_TRIES`] combinaisons, sans
/// rien vérifier ; [`ResolveError::InvalidSignature`] si aucune combinaison ne vérifie.
#[must_use = "une preuve compressée non ouverte n'est pas vérifiée"]
pub fn open_compressed_proof(
    proof: &CompressedBatchProof,
    resolver: &impl Resolver,
) -> Result<VerifiedOp, ResolveError> {
    let entry = proof.entry();
    let authors = resolver.author_candidates(entry.author());
    let candidates = Candidates::of(entry, resolver);
    let (name, parents) = candidates.missing(entry);
    if name.is_some() || authors.is_empty() || !parents.is_empty() {
        return Err(ResolveError::Unresolved {
            name,
            author: authors.is_empty().then_some(entry.author()),
            parents,
        });
    }
    let combinations = authors.len().saturating_mul(candidates.tries(entry));
    if combinations > MAX_RESOLUTION_TRIES {
        return Err(ResolveError::TooManyCandidates { combinations });
    }
    for author in authors {
        for op in candidates.operations(entry, author)? {
            let envelope = Envelope::BatchProof {
                op,
                position: proof.position(),
                batch_size: proof.batch_size(),
                siblings: proof.siblings().to_vec(),
                root_signature: *proof.root_signature(),
            };
            if let Ok(opened) = open_proof(envelope) {
                return Ok(opened);
            }
        }
    }
    Err(ResolveError::InvalidSignature)
}
