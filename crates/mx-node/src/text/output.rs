//! Lignes en attente d'écriture : les réponses, puis la dernière valeur de chaque nom, bornée en
//! mémoire. Sans fil ni horloge.

use std::collections::{BTreeMap, VecDeque};

use matrix::mx_core::{DataClass, EntityName, Priority, PublicKey};

use super::reply::{Data, Reply};

/// Octets des valeurs en attente, au plus.
pub const MAX_PENDING_BYTES: usize = 16 * 1024 * 1024;

/// Mémoire d'une entrée hors son nom et son contenu, comptée large : ses deux places dans les
/// tables, dont les nœuds peuvent n'être qu'à moitié pleins, et ce que l'allocateur ajoute.
const ENTRY_BYTES: usize = 640;

/// Un nom a au plus une valeur en attente, et au plus un avis d'écriture bloquée (`true`).
type Key = (EntityName, bool);

/// Qui cède sa place d'abord.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rank {
    /// Les `obs` non `Flash`, ou dont le journal n'a pas donné la priorité.
    YieldsFirst,
    Kept,
}

#[derive(Debug)]
struct Waiting {
    key: Key,
    line: Reply,
    cost: usize,
}

/// Les réponses aux demandes ne se perdent jamais et sortent avant tout le reste. Les autres
/// lignes sortent dans l'ordre où leur nom a pris sa place ; une valeur neuve reprend celle de
/// l'ancienne. Au-delà de la borne, les plus anciennes des `obs` non `Flash` s'en vont d'abord,
/// puis les plus anciennes des autres, et une ligne `lost` les compte.
///
/// La borne ne compte pas les réponses : c'est à l'appelant de limiter les demandes en cours.
#[derive(Debug)]
pub struct OutputQueue {
    capacity: usize,
    replies: VecDeque<Reply>,
    places: BTreeMap<Key, (Rank, u64)>,
    yields_first: BTreeMap<u64, Waiting>,
    kept: BTreeMap<u64, Waiting>,
    bytes: usize,
    lost: u64,
    next: u64,
}

impl Default for OutputQueue {
    fn default() -> Self {
        Self::with_capacity(MAX_PENDING_BYTES)
    }
}

impl OutputQueue {
    /// File dont les valeurs en attente tiennent en `bytes` octets.
    #[must_use]
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            capacity: bytes,
            replies: VecDeque::new(),
            places: BTreeMap::new(),
            yields_first: BTreeMap::new(),
            kept: BTreeMap::new(),
            bytes: 0,
            lost: 0,
            next: 0,
        }
    }

    /// Ajoute la réponse à une demande.
    pub fn answer(&mut self, reply: Reply) {
        self.replies.push_back(reply);
    }

    /// Réponses pas encore retirées.
    #[must_use]
    pub fn replies_waiting(&self) -> usize {
        self.replies.len()
    }

    /// Ce que coûtent les valeurs en attente (calculé, pas mesuré).
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.bytes
    }

    pub fn publish(&mut self, mut data: Data) {
        data.content.shrink_to_fit();
        let flash = data
            .origin
            .is_some_and(|origin| origin.priority == Priority::Flash);
        let rank = if data.entity.class() == DataClass::Obs && !flash {
            Rank::YieldsFirst
        } else {
            Rank::Kept
        };
        let key = (data.entity.clone(), false);
        let content = data.content.len();
        self.put(key, rank, Reply::Data(data), content);
    }

    /// Le retrait prend la place de la valeur en attente.
    pub fn retract(&mut self, entity: EntityName) {
        let line = Reply::Retracted {
            entity: entity.clone(),
        };
        self.put((entity, false), Rank::Kept, line, 0);
    }

    pub fn block(&mut self, entity: EntityName, author: PublicKey) {
        let line = Reply::Blocked {
            entity: entity.clone(),
            author,
        };
        self.put((entity, true), Rank::Kept, line, 0);
    }

    /// La prochaine ligne à écrire, qui quitte la file.
    pub fn next_line(&mut self) -> Option<Reply> {
        if let Some(reply) = self.replies.pop_front() {
            return Some(reply);
        }
        if self.lost > 0 {
            return Some(Reply::Lost {
                count: std::mem::take(&mut self.lost),
            });
        }
        // Les places sont uniques entre les deux tables.
        let first = self.yields_first.keys().next().into_iter();
        let place = *first.chain(self.kept.keys().next()).min()?;
        let waiting = self
            .yields_first
            .remove(&place)
            .or_else(|| self.kept.remove(&place))?;
        Some(self.left(waiting))
    }

    fn left(&mut self, waiting: Waiting) -> Reply {
        self.places.remove(&waiting.key);
        self.bytes = self.bytes.saturating_sub(waiting.cost);
        waiting.line
    }

    fn of_rank(&mut self, rank: Rank) -> &mut BTreeMap<u64, Waiting> {
        match rank {
            Rank::YieldsFirst => &mut self.yields_first,
            Rank::Kept => &mut self.kept,
        }
    }

    fn put(&mut self, key: Key, rank: Rank, line: Reply, content: usize) {
        let place = match self.places.remove(&key) {
            Some((old_rank, place)) => {
                if let Some(old) = self.of_rank(old_rank).remove(&place) {
                    self.bytes = self.bytes.saturating_sub(old.cost);
                }
                place
            }
            None => {
                self.next = self.next.saturating_add(1);
                self.next
            }
        };
        let cost = cost(&key.0, content);
        self.bytes = self.bytes.saturating_add(cost);
        self.places.insert(key.clone(), (rank, place));
        self.of_rank(rank)
            .insert(place, Waiting { key, line, cost });
        while self.bytes > self.capacity {
            let oldest = self
                .yields_first
                .pop_first()
                .or_else(|| self.kept.pop_first());
            let Some((_, waiting)) = oldest else {
                break;
            };
            self.left(waiting);
            self.lost = self.lost.saturating_add(1);
        }
    }
}

/// Ce que coûte une entrée : son nom y est copié trois fois.
fn cost(entity: &EntityName, content: usize) -> usize {
    ENTRY_BYTES + 3 * entity.as_str().len() + content
}

#[cfg(test)]
mod tests {
    use std::mem::size_of;

    use super::*;

    #[test]
    fn the_fixed_cost_of_an_entry_covers_its_places_in_the_tables() {
        let places = size_of::<(Key, (Rank, u64))>() + size_of::<(u64, Waiting)>();
        // Quatre zones allouées par entrée : trois noms et un contenu, 16 octets d'en-tête chacune.
        assert!(2 * places + 4 * 16 <= ENTRY_BYTES, "{places}");
    }
}
