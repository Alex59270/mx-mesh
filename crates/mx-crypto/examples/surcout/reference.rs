use std::collections::HashMap;
use std::num::NonZeroUsize;

use mx_core::{
    AuthorFingerprint, EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey,
    Resolver, ShortNameId,
};
use mx_crypto::{author_fingerprint, op_id, Ed25519Signer, NameDictionary};
use mx_ports::Signer;

pub(crate) const SEED: [u8; 32] = [0x07; 32];

/// 2026-01-01T00:00:00Z, compteur 0.
const HLC_2026: u64 = 1_767_225_600_000 << 16;

const CONTENT_BYTE: u8 = 0x22;

pub(crate) const CONTENT_LENS: [usize; 3] = [32, 64, 256];
pub(crate) const BATCH_SIZES: [usize; 3] = [1, 10, 50];

pub(crate) const FRAME_BUDGET: usize = 200;
pub(crate) const FRAME_TAG_RESERVE: usize = 4;

const NAME_MAX_LEN: usize = 40;
const DICTIONARY_CAPACITY: usize = 64;

/// Octets d'enveloppe au plus : le budget de trame moins la réserve d'étiquette.
pub(crate) const fn threshold() -> usize {
    FRAME_BUDGET.saturating_sub(FRAME_TAG_RESERVE)
}

pub(crate) const fn tient(envelope_len: usize) -> bool {
    envelope_len <= threshold()
}

pub(crate) fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed(SEED)
}

pub(crate) fn signer_seeded(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Obs,
    State,
    /// `state` à deux parents : la fusion de deux têtes, cible de la tranche 2.
    State2,
}

impl Kind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Obs => "obs",
            Self::State => "state",
            Self::State2 => "state2",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NameLen {
    /// Le nom de référence : 22 o (`obs`) ou 24 o (`state`).
    Reference,
    /// Le plus long nom permis : 40 o.
    Max,
}

fn name_of(kind: Kind, len: NameLen) -> EntityName {
    let base = match kind {
        Kind::Obs => "/t1/c42/obs/track/7f3a",
        Kind::State | Kind::State2 => "/t1/c42/state/track/7f3a",
    };
    let text = match len {
        NameLen::Reference => base.to_owned(),
        NameLen::Max => {
            let head = base.trim_end_matches("7f3a");
            let pad = NAME_MAX_LEN.saturating_sub(head.len());
            format!("{head}{}", "a".repeat(pad))
        }
    };
    text.parse().expect("nom de référence")
}

fn external_parents(kind: Kind) -> Vec<OpId> {
    match kind {
        Kind::Obs => Vec::new(),
        Kind::State => vec![OpId([0x33; 32])],
        Kind::State2 => vec![OpId([0x33; 32]), OpId([0x44; 32])],
    }
}

fn priority(kind: Kind) -> Priority {
    match kind {
        Kind::Obs => Priority::Routine,
        Kind::State | Kind::State2 => Priority::Immediate,
    }
}

/// Opération de rang `index` : seul le compteur de l'HLC change, la taille reste celle de
/// l'opération de référence.
fn op_at(
    kind: Kind,
    name: NameLen,
    content_len: usize,
    index: u64,
    author: PublicKey,
    parents: Vec<OpId>,
) -> Operation {
    Operation::new(
        name_of(kind, name),
        parents,
        Hlc::from_raw(HLC_2026 + index),
        author,
        priority(kind),
        vec![CONTENT_BYTE; content_len],
    )
    .expect("parents conformes à la classe")
}

/// L'opération de référence, avec un nom de la longueur demandée.
pub(crate) fn unit_named(kind: Kind, name: NameLen, content_len: usize) -> Operation {
    op_at(
        kind,
        name,
        content_len,
        0,
        signer().public_key(),
        external_parents(kind),
    )
}

pub(crate) fn unit(kind: Kind, content_len: usize) -> Operation {
    unit_named(kind, NameLen::Reference, content_len)
}

pub(crate) fn obs(content_len: usize) -> Operation {
    unit(Kind::Obs, content_len)
}

pub(crate) fn state(content_len: usize) -> Operation {
    unit(Kind::State, content_len)
}

/// Un `state` de référence à `parents` parents (0 à 3) : sert à isoler le coût d'un parent.
pub(crate) fn state_with_parents(content_len: usize, parents: u8) -> Operation {
    op_at(
        Kind::State,
        NameLen::Reference,
        content_len,
        0,
        signer().public_key(),
        (0..parents).map(|rank| OpId([0x33 + rank; 32])).collect(),
    )
}

/// `n` opérations d'`OpId` distincts, la première étant l'opération de référence.
pub(crate) fn batch(kind: Kind, content_len: usize, n: usize) -> Vec<Operation> {
    batch_by(kind, content_len, n, signer().public_key())
}

pub(crate) fn batch_by(
    kind: Kind,
    content_len: usize,
    n: usize,
    author: PublicKey,
) -> Vec<Operation> {
    (0u64..)
        .take(n)
        .map(|index| {
            op_at(
                kind,
                NameLen::Reference,
                content_len,
                index,
                author,
                external_parents(kind),
            )
        })
        .collect()
}

/// `n` opérations d'un même auteur où chacune a pour parent l'`OpId` de la précédente (et,
/// pour `State2`, un parent extérieur au lot) : la chaîne qu'un nœud écrit avant de la
/// regrouper. Une `obs` n'a pas de parent : la chaîne est alors un lot ordinaire.
pub(crate) fn chain(kind: Kind, content_len: usize, n: usize, author: PublicKey) -> Vec<Operation> {
    let mut ops: Vec<Operation> = Vec::with_capacity(n);
    for index in (0u64..).take(n) {
        let parents = match (kind, ops.last()) {
            (Kind::Obs, _) => Vec::new(),
            (Kind::State, Some(previous)) => vec![op_id(previous)],
            (Kind::State2, Some(previous)) => vec![OpId([0x33; 32]), op_id(previous)],
            (Kind::State | Kind::State2, None) => external_parents(kind),
        };
        ops.push(op_at(
            kind,
            NameLen::Reference,
            content_len,
            index,
            author,
            parents,
        ));
    }
    ops
}

/// Résolveur en régime établi : l'auteur est enrôlé, le dictionnaire connaît les noms, le
/// journal connaît les parents extérieurs. Les recherches sont des tables de hachage : le
/// coût mesuré est celui de `mx-crypto`, pas celui d'un journal.
pub(crate) struct Steady {
    authors: HashMap<AuthorFingerprint, Vec<PublicKey>>,
    names: NameDictionary,
    parents: HashMap<ParentPrefix, Vec<OpId>>,
}

impl Steady {
    pub(crate) fn new(author: PublicKey, ops: &[Operation]) -> Self {
        let capacity = NonZeroUsize::new(DICTIONARY_CAPACITY).unwrap_or(NonZeroUsize::MIN);
        let mut names = NameDictionary::new(capacity);
        for op in ops {
            names.learn(op.id());
        }
        let mut parents: HashMap<ParentPrefix, Vec<OpId>> = HashMap::new();
        for parent in [OpId([0x33; 32]), OpId([0x44; 32])] {
            parents.entry(parent.prefix()).or_default().push(parent);
        }
        let mut authors: HashMap<AuthorFingerprint, Vec<PublicKey>> = HashMap::new();
        authors
            .entry(author_fingerprint(&author))
            .or_default()
            .push(author);
        Self {
            authors,
            names,
            parents,
        }
    }
}

impl Resolver for Steady {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        self.authors.get(&fingerprint).cloned().unwrap_or_default()
    }

    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        self.names.name_candidates(short)
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        self.parents.get(&prefix).cloned().unwrap_or_default()
    }
}
