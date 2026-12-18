//! Taille d'un delta (`payload_bytes`) comparée à l'état publié, sur 1 000 entités par graine.
//!
//! `payload_bytes` : taille du contenu CBOR de la mutation (`Mutation::encode`), sans enveloppe
//! ni trame. L'état publié est la valeur de `EntityState::snapshot` après la mutation. Rien ici
//! ne mesure le fil : c'est le rôle de `bytes_tx` (tranche 6).

use std::collections::BTreeMap;
use std::convert::Infallible;

use mx_core::{EntityName, Hlc, OpId, PublicKey};
use mx_crdt::{Causality, EntityState, Entry, Mutation};
use mx_transport_sim::{Random, SplitMix64};

use crate::stats::{count, line};

pub(crate) const ENTITIES: usize = 1_000;
const MAX_ELEMENTS: u64 = 32;

#[derive(Default)]
struct Dag(BTreeMap<OpId, Vec<OpId>>);

impl Causality for Dag {
    type Error = Infallible;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
        Ok(self.0.get(id).cloned())
    }
}

/// Une entité écrite par un seul auteur : chaque mutation a la précédente pour parent.
struct Entity {
    state: EntityState,
    dag: Dag,
    last: Option<OpId>,
    serial: u64,
}

impl Entity {
    fn new(name: &str) -> Self {
        let name: EntityName = name.parse().expect("nom conforme");
        Self {
            state: EntityState::new(&name).expect("classe state"),
            dag: Dag::default(),
            last: None,
            serial: 0,
        }
    }

    /// Applique la mutation, rend `(payload_bytes, taille de l'état publié)`.
    fn apply(&mut self, mutation: &Mutation) -> (usize, usize) {
        let payload = mutation.encode().expect("encodable");
        self.serial += 1;
        let mut id = [0; 32];
        id[..8].copy_from_slice(&self.serial.to_be_bytes());
        let id = OpId(id);
        let parents: Vec<OpId> = self.last.into_iter().collect();
        self.dag.0.insert(id, parents.clone());
        let entry = Entry {
            id,
            parents: &parents,
            hlc: Hlc::from_raw(self.serial),
            author: PublicKey([1; 32]),
            payload: &payload,
        };
        self.state.apply(&entry, &self.dag).expect("applicable");
        self.last = Some(id);
        let published = self.state.snapshot().map_or(0, |s| s.value.len());
        (payload.len(), published)
    }
}

fn bytes_of(rng: &mut SplitMix64, len: u64) -> Vec<u8> {
    (0..len)
        .map(|_| u8::try_from(rng.next_u64() % 256).expect("octet"))
        .collect()
}

fn fresh(rng: &mut SplitMix64, tag: u8, index: u64) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend_from_slice(&index.to_be_bytes()[4..]);
    out.extend(bytes_of(rng, 3));
    out
}

/// Un échantillon : mutation de la famille `family`, `(payload_bytes, état publié)`.
type Sample = (usize, usize);

/// Familles mesurées, dans l'ordre d'affichage.
pub(crate) const FAMILIES: [&str; 7] = [
    "lww/pose",
    "set/ajout",
    "set/retrait",
    "map/pose",
    "map/retrait-clé",
    "mapset/ajout",
    "mapset/retrait-clé",
];

fn lww(rng: &mut SplitMix64) -> Sample {
    let mut entity = Entity::new("/t1/c42/state/track/r1");
    let size = 8 + rng.next_u64() % 57;
    entity.apply(&Mutation::Set(bytes_of(rng, size)));
    entity.apply(&Mutation::Set(bytes_of(rng, size)))
}

fn set(rng: &mut SplitMix64, remove: bool) -> Sample {
    let mut entity = Entity::new("/t1/c42/state/set-crew/s1");
    let n = 1 + rng.next_u64() % MAX_ELEMENTS;
    for i in 0..n {
        entity.apply(&Mutation::Add(fresh(rng, b'e', i)));
    }
    if remove {
        entity.apply(&Mutation::Remove(fresh_of(&entity, rng, n)))
    } else {
        entity.apply(&Mutation::Add(fresh(rng, b'n', n)))
    }
}

/// Retire un élément qui existe : le premier ajouté, recalculé depuis le même tirage serait
/// fragile ; on relit donc un élément du snapshot.
fn fresh_of(entity: &Entity, rng: &mut SplitMix64, n: u64) -> Vec<u8> {
    let held = entity.state.snapshot().expect("état").value;
    let mut items = match mx_core::Value::decode(&held).expect("cbor") {
        mx_core::Value::Array(items) => items,
        other => panic!("tableau attendu, reçu {other:?}"),
    };
    let pick = usize::try_from(rng.next_u64() % n).expect("petit");
    match items.swap_remove(pick) {
        mx_core::Value::Bytes(bytes) => bytes,
        other => panic!("octets attendus, reçu {other:?}"),
    }
}

fn map(rng: &mut SplitMix64, remove: bool) -> Sample {
    let mut entity = Entity::new("/t1/c42/state/map-tags/m1");
    let n = 1 + rng.next_u64() % MAX_ELEMENTS;
    for i in 0..n {
        let size = 8 + rng.next_u64() % 25;
        entity.apply(&Mutation::Put {
            key: fresh(rng, b'k', i),
            value: bytes_of(rng, size),
        });
    }
    if remove {
        let key = {
            let held = entity.state.snapshot().expect("état").value;
            match mx_core::Value::decode(&held).expect("cbor") {
                mx_core::Value::Array(items) => match items.first() {
                    Some(mx_core::Value::Array(pair)) => match pair.first() {
                        Some(mx_core::Value::Bytes(key)) => key.clone(),
                        other => panic!("clé attendue, reçu {other:?}"),
                    },
                    other => panic!("paire attendue, reçu {other:?}"),
                },
                other => panic!("tableau attendu, reçu {other:?}"),
            }
        };
        entity.apply(&Mutation::RemoveKey { key })
    } else {
        let size = 8 + rng.next_u64() % 25;
        entity.apply(&Mutation::Put {
            key: fresh(rng, b'n', n),
            value: bytes_of(rng, size),
        })
    }
}

fn mapset(rng: &mut SplitMix64, remove: bool) -> Sample {
    let mut entity = Entity::new("/t1/c42/state/mapset-tags/ms1");
    let keys = 1 + rng.next_u64() % (MAX_ELEMENTS / 4);
    let mut first = Vec::new();
    for k in 0..keys {
        let key = fresh(rng, b'k', k);
        if k == 0 {
            first.clone_from(&key);
        }
        for e in 0..4 {
            entity.apply(&Mutation::AddTo {
                key: key.clone(),
                element: fresh(rng, b'e', e),
            });
        }
    }
    if remove {
        entity.apply(&Mutation::RemoveKey { key: first })
    } else {
        entity.apply(&Mutation::AddTo {
            key: first,
            element: fresh(rng, b'n', 99),
        })
    }
}

fn sample(family: usize, rng: &mut SplitMix64) -> Sample {
    match family {
        0 => lww(rng),
        1 => set(rng, false),
        2 => set(rng, true),
        3 => map(rng, false),
        4 => map(rng, true),
        5 => mapset(rng, false),
        _ => mapset(rng, true),
    }
}

pub(crate) fn report(seeds: u64) {
    println!("## Taille d'un delta (payload_bytes) vs état publié, {ENTITIES} entités x {seeds} graines\n");
    for (family, name) in FAMILIES.iter().enumerate() {
        let mut deltas = Vec::new();
        let mut states = Vec::new();
        let mut ratios = Vec::new();
        let mut aggregates = Vec::new();
        for seed in 1..=seeds {
            let mut rng =
                SplitMix64::new(seed.wrapping_mul(0x9E37) ^ u64::try_from(family).unwrap_or(0));
            let (mut sum_delta, mut sum_state) = (0.0, 0.0);
            for _ in 0..ENTITIES {
                let (delta, state) = sample(family, &mut rng);
                let (delta, state) = (count(delta), count(state));
                deltas.push(delta);
                states.push(state);
                if state > 0.0 {
                    ratios.push(delta / state);
                }
                sum_delta += delta;
                sum_state += state;
            }
            aggregates.push(sum_delta / sum_state);
        }
        line(&format!("delta {name} payload_bytes"), "o", &deltas);
        line(&format!("delta {name} état publié"), "o", &states);
        line(&format!("delta {name} rapport delta/état"), "x", &ratios);
        line(
            &format!("delta {name} rapport agrégé {ENTITIES} entités"),
            "x",
            &aggregates,
        );
    }
}
