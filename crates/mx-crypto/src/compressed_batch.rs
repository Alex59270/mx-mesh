use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

use mx_core::{
    AuthorFingerprint, CodecError, CompressedBatch, CompressedBatchProof, CompressedOp, EntityName,
    Envelope, NameRef, OpId, Operation, OperationError, ParentPrefix, PublicKey, Resolver,
    ShortNameId, TryResolver, VerifiedOp,
};

use crate::batch::{open_batch, open_proof};
use crate::compressed::{
    author_fingerprint, check_parent_prefixes, combinations_of, name_short_id,
    parent_candidates_of, CompressError, ResolveError, MAX_RESOLUTION_TRIES,
};
use crate::unit::op_id;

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
    #[error("{combinations} combinaisons à essayer, plafond de résolution dépassé")]
    TooManyCandidates { combinations: usize },
    #[error("opération reconstruite invalide : {0}")]
    Operation(#[from] OperationError),
    #[error("lot incohérent : {0}")]
    Shape(#[from] CodecError),
    #[error("aucune combinaison ne donne une signature de racine valide")]
    InvalidSignature,
}

fn compressed_ops(ops: &[Operation], short: bool) -> Result<Vec<CompressedOp>, CompressError> {
    ops.iter()
        .map(|op| {
            check_parent_prefixes(op)?;
            let name = if short {
                NameRef::Short(name_short_id(op.id()))
            } else {
                NameRef::Full(op.id().clone())
            };
            Ok(CompressedOp::new(
                op,
                name,
                author_fingerprint(&op.author()),
            ))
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
        compressed_ops(ops, short)?,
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
    let Some(entry) = compressed_ops(core::slice::from_ref(op), short)?.pop() else {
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
/// [`CompressError::Shape`] si le lot est vide ou trop grand ;
/// [`CompressError::ParentPrefixCollision`] si deux parents d'une entrée partagent leur préfixe.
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
/// [`CompressError::Shape`] si la position, N et le nombre de frères sont incohérents ;
/// [`CompressError::ParentPrefixCollision`] si deux parents de l'opération partagent leur préfixe.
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

/// Candidats des références d'une entrée : les noms, puis les `OpId` de chaque préfixe, dans
/// l'ordre du fil.
struct Candidates {
    names: Vec<EntityName>,
    parents: Vec<(ParentPrefix, Vec<OpId>)>,
}

impl Candidates {
    fn of<R: TryResolver>(entry: &CompressedOp, resolver: &R) -> Result<Self, R::Error> {
        let names = match entry.name() {
            NameRef::Full(name) => vec![name.clone()],
            NameRef::Short(short) => resolver.name_candidates(*short)?,
        };
        let mut parents = Vec::with_capacity(entry.parents().len());
        for &prefix in entry.parents() {
            parents.push((prefix, parent_candidates_of(resolver, prefix)?));
        }
        Ok(Self { names, parents })
    }

    fn candidates_of(&self, prefix: ParentPrefix) -> &[OpId] {
        self.parents
            .iter()
            .find(|(seen, _)| *seen == prefix)
            .map_or(&[], |(_, candidates)| candidates.as_slice())
    }

    /// Pour chaque parent de `entry`, ses candidats : ceux du résolveur, puis les `OpId` déjà
    /// choisis pour les entrées antérieures du lot qui commencent par le préfixe.
    fn parent_choices(
        &self,
        entry: &CompressedOp,
        earlier: &BTreeMap<ParentPrefix, Vec<OpId>>,
    ) -> Vec<Vec<OpId>> {
        entry
            .parents()
            .iter()
            .map(|&prefix| {
                let mut list = self.candidates_of(prefix).to_vec();
                for id in earlier.get(&prefix).into_iter().flatten() {
                    if !list.contains(id) {
                        list.push(*id);
                    }
                }
                list
            })
            .collect()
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
    /// dont le nom est de la classe de l'entrée ([`Operation::new`] trie et dédoublonne les
    /// parents).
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
            for parents in &chosen {
                operations.push(entry.rebuild(name.clone(), author, parents.clone())?);
            }
        }
        Ok(operations)
    }
}

/// Une combinaison en cours de construction : l'auteur choisi, l'opération choisie pour chaque
/// entrée déjà traitée (`None` si l'entrée n'a pas pu être résolue) et ces `OpId` rangés par
/// préfixe, sans doublon.
#[derive(Clone)]
struct Partial {
    author: PublicKey,
    ops: Vec<Option<Operation>>,
    by_prefix: BTreeMap<ParentPrefix, Vec<OpId>>,
}

impl Partial {
    fn push(&mut self, op: Operation) {
        let id = op_id(&op);
        let ids = self.by_prefix.entry(id.prefix()).or_default();
        if !ids.contains(&id) {
            ids.push(id);
        }
        self.ops.push(Some(op));
    }
}

/// Ouvre un lot compressé : résout l'auteur commun puis chaque entrée dans l'ordre du fil,
/// fait ouvrir chaque combinaison complète reconstruite par [`open_batch`], qui recalcule les
/// `OpId` et la racine et vérifie strictement la signature. Les candidats d'un préfixe de
/// parent sont ceux du résolveur et les entrées **antérieures** du lot dont l'`OpId`, dans la
/// combinaison courante, commence par ce préfixe. Le résultat est celui de [`open_batch`] sur la
/// forme canonique : mêmes opérations, même ordre, mêmes preuves d'inclusion.
///
/// # Errors
///
/// [`BatchResolveError::Shape`] si le lot est vide ; [`BatchResolveError::MixedAuthors`] si
/// deux entrées n'ont pas la même empreinte ; [`BatchResolveError::TooManyCandidates`] si le
/// nombre de combinaisons à essayer, parents internes compris, dépasse
/// [`MAX_RESOLUTION_TRIES`] à une étape de la résolution (coupe immédiatement avant de rendre
/// [`BatchResolveError::Unresolved`] et sans rien vérifier) ;
/// [`BatchResolveError::Operation`] si une opération reconstruite viole un invariant de
/// [`Operation::new`] ; [`BatchResolveError::Unresolved`] si une référence n'a de candidat ni
/// dans le résolveur ni dans le lot, avec toutes les entrées concernées (sans clé d'auteur,
/// les parents des entrées après la première ne sont pas jugés : leurs `OpId` sont inconnus) ;
/// [`BatchResolveError::InvalidSignature`] si aucune combinaison ne vérifie.
#[must_use = "un lot compressé non ouvert n'est pas vérifié"]
pub fn open_compressed_batch(
    batch: &CompressedBatch,
    resolver: &impl Resolver,
) -> Result<Vec<VerifiedOp>, BatchResolveError> {
    match open_compressed_batch_try(batch, resolver, MAX_RESOLUTION_TRIES) {
        Ok(result) => result,
        Err(never) => match never {},
    }
}

pub(crate) fn open_compressed_batch_try<R: TryResolver>(
    batch: &CompressedBatch,
    resolver: &R,
    max_tries: usize,
) -> Result<Result<Vec<VerifiedOp>, BatchResolveError>, R::Error> {
    let entries = batch.entries();
    let Some((first, rest)) = entries.split_first() else {
        return Ok(Err(BatchResolveError::Shape(CodecError::BatchSize(0))));
    };
    let fingerprint = first.author();
    if let Some(other) = rest
        .iter()
        .map(CompressedOp::author)
        .find(|other| *other != fingerprint)
    {
        return Ok(Err(BatchResolveError::MixedAuthors {
            first: fingerprint,
            other,
        }));
    }
    let authors = resolver.author_candidates(fingerprint)?;
    let mut candidates = Vec::with_capacity(entries.len());
    for entry in entries {
        candidates.push(Candidates::of(entry, resolver)?);
    }
    if authors.is_empty() {
        let entries = entries
            .iter()
            .zip(&candidates)
            .zip(0..)
            .map(|((entry, candidates), position)| {
                let (name, parents) = candidates.missing(entry);
                UnresolvedEntry {
                    position,
                    name,
                    author: Some(fingerprint),
                    parents: if position == 0 { parents } else { Vec::new() },
                }
            })
            .collect();
        return Ok(Err(BatchResolveError::Unresolved { entries }));
    }
    if authors.len() > max_tries {
        return Ok(Err(BatchResolveError::TooManyCandidates {
            combinations: authors.len(),
        }));
    }
    let mut frontier: Vec<Partial> = authors
        .into_iter()
        .map(|author| Partial {
            author,
            ops: Vec::new(),
            by_prefix: BTreeMap::new(),
        })
        .collect();
    let mut unresolved: BTreeMap<u32, UnresolvedEntry> = BTreeMap::new();
    for ((entry, candidates), position) in entries.iter().zip(&candidates).zip(0_u32..) {
        let choices: Vec<Vec<Vec<OpId>>> = frontier
            .iter()
            .map(|partial| candidates.parent_choices(entry, &partial.by_prefix))
            .collect();
        let tries: Vec<usize> = choices
            .iter()
            .map(|lists| {
                lists
                    .iter()
                    .fold(candidates.names.len(), |count, list| {
                        count.saturating_mul(list.len())
                    })
                    .max(1)
            })
            .collect();
        let combinations = tries.iter().fold(0_usize, |sum, n| sum.saturating_add(*n));
        if combinations > max_tries {
            return Ok(Err(BatchResolveError::TooManyCandidates { combinations }));
        }
        let mut next = Vec::new();
        for (mut partial, lists) in frontier.into_iter().zip(choices) {
            let missing_name = match entry.name() {
                NameRef::Short(short) if candidates.names.is_empty() => Some(*short),
                _ => None,
            };
            let mut missing_parents: Vec<ParentPrefix> = Vec::new();
            for (&prefix, list) in entry.parents().iter().zip(&lists) {
                if list.is_empty() && !missing_parents.contains(&prefix) {
                    missing_parents.push(prefix);
                }
            }
            if missing_name.is_some() || !missing_parents.is_empty() {
                let record = unresolved.entry(position).or_insert(UnresolvedEntry {
                    position,
                    name: missing_name,
                    author: None,
                    parents: Vec::new(),
                });
                for prefix in missing_parents {
                    if !record.parents.contains(&prefix) {
                        record.parents.push(prefix);
                    }
                }
                let mut skipped = partial;
                skipped.ops.push(None);
                next.push(skipped);
                continue;
            }
            let slices: Vec<&[OpId]> = lists.iter().map(Vec::as_slice).collect();
            let mut successors = Vec::new();
            for name in candidates
                .names
                .iter()
                .filter(|name| name.class() == entry.class())
            {
                for parents in combinations_of(&slices) {
                    let rebuilt = match entry.rebuild(name.clone(), partial.author, parents) {
                        Ok(op) => op,
                        Err(error) => return Ok(Err(error.into())),
                    };
                    successors.push(rebuilt);
                }
            }
            let mut successors = successors.into_iter().peekable();
            while let Some(op) = successors.next() {
                if successors.peek().is_none() {
                    partial.push(op);
                    next.push(partial);
                    break;
                }
                let mut grown = partial.clone();
                grown.push(op);
                next.push(grown);
            }
        }
        frontier = next;
    }
    let complete: Vec<Vec<Operation>> = frontier
        .into_iter()
        .filter_map(|partial| partial.ops.into_iter().collect())
        .collect();
    if complete.is_empty() && !unresolved.is_empty() {
        return Ok(Err(BatchResolveError::Unresolved {
            entries: unresolved.into_values().collect(),
        }));
    }
    for ops in complete {
        let envelope = Envelope::Batch {
            ops,
            root_signature: *batch.root_signature(),
        };
        if let Ok(opened) = open_batch(envelope) {
            return Ok(Ok(opened));
        }
    }
    Ok(Err(BatchResolveError::InvalidSignature))
}

/// Ouvre un lot avec preuve compressé : résout l'entrée unique (nom, auteur, parents, sans
/// parents internes), écarte les noms d'une autre classe que celle du fil et reconstruit
/// chaque combinaison en passant les parents résolus à [`Operation::new`] (qui trie et
/// dédoublonne les parents), puis vérifie la preuve d'inclusion et la signature de la racine
/// via [`open_proof`]. L'`OpId` et l'attestation sont ceux de [`open_proof`] sur la forme
/// canonique.
///
/// # Errors
///
/// [`ResolveError::Unresolved`] si une référence n'a aucun candidat ;
/// [`ResolveError::TooManyCandidates`] au-delà de [`MAX_RESOLUTION_TRIES`] combinaisons, sans
/// rien vérifier ; [`ResolveError::Operation`] si une opération reconstruite viole un invariant
/// de [`Operation::new`] ; [`ResolveError::InvalidSignature`] si aucune combinaison ne vérifie.
#[must_use = "une preuve compressée non ouverte n'est pas vérifiée"]
pub fn open_compressed_proof(
    proof: &CompressedBatchProof,
    resolver: &impl Resolver,
) -> Result<VerifiedOp, ResolveError> {
    match open_compressed_proof_try(proof, resolver, MAX_RESOLUTION_TRIES) {
        Ok(result) => result,
        Err(never) => match never {},
    }
}

/// Comme [`recognise_compressed`](crate::recognise_compressed), pour une preuve de lot
/// compressée : ni signature de racine ni preuve ne sont lues.
///
/// # Errors
///
/// Celle du résolveur ou de `known`.
pub fn recognise_compressed_proof<R: TryResolver, T>(
    proof: &CompressedBatchProof,
    resolver: &R,
    max_tries: usize,
    wanted: impl Fn(&EntityName) -> bool,
    mut known: impl FnMut(OpId) -> Result<Option<T>, R::Error>,
) -> Result<Option<T>, R::Error> {
    let entry = proof.entry();
    let authors = resolver.author_candidates(entry.author())?;
    let candidates = Candidates::of(entry, resolver)?;
    if authors.len().saturating_mul(candidates.tries(entry)) > max_tries {
        return Ok(None);
    }
    for author in authors {
        let Ok(ops) = candidates.operations(entry, author) else {
            return Ok(None);
        };
        for op in ops.iter().filter(|op| wanted(op.id())) {
            if let Some(found) = known(op_id(op))? {
                return Ok(Some(found));
            }
        }
    }
    Ok(None)
}

pub(crate) fn open_compressed_proof_try<R: TryResolver>(
    proof: &CompressedBatchProof,
    resolver: &R,
    max_tries: usize,
) -> Result<Result<VerifiedOp, ResolveError>, R::Error> {
    let entry = proof.entry();
    let authors = resolver.author_candidates(entry.author())?;
    let candidates = Candidates::of(entry, resolver)?;
    let (name, parents) = candidates.missing(entry);
    if name.is_some() || authors.is_empty() || !parents.is_empty() {
        return Ok(Err(ResolveError::Unresolved {
            name,
            author: authors.is_empty().then_some(entry.author()),
            parents,
        }));
    }
    let combinations = authors.len().saturating_mul(candidates.tries(entry));
    if combinations > max_tries {
        return Ok(Err(ResolveError::TooManyCandidates { combinations }));
    }
    for author in authors {
        let ops = match candidates.operations(entry, author) {
            Ok(ops) => ops,
            Err(error) => return Ok(Err(error.into())),
        };
        for op in ops {
            let envelope = Envelope::BatchProof {
                op,
                position: proof.position(),
                batch_size: proof.batch_size(),
                siblings: proof.siblings().to_vec(),
                root_signature: *proof.root_signature(),
            };
            if let Ok(opened) = open_proof(envelope) {
                return Ok(Ok(opened));
            }
        }
    }
    Ok(Err(ResolveError::InvalidSignature))
}
