//! La sortie vers TAK : ce qui part, à qui, et dans quel ordre, sans réseau.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mx_core::{EntityName, UnixMillis};

use crate::adapter::{count, too_far_ahead};
use crate::event::write;
use crate::reference::{expired, Followed};
use crate::{ConnectionId, CotObservation};

/// Compteurs de publication d'un client, depuis son démarrage. Sont jugés à chaque mise à jour
/// que le nœud publie, répétée ou non : `not_cot`, `outside_area`, `other_uid`, `other_type`,
/// `own_origin`, `too_many_uids`, `replaced` et, à la borne d'UID suivis, `expired` ; ce que
/// l'adaptateur a relu du magasin à sa construction n'y est pas. Sont jugés à l'envoi :
/// `expired`, `future`, `already_known` et `unwritable`. `published` est compté une fois
/// l'événement parti. [`CotOutput::retract`] ne compte rien.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct PublicationCounts {
    /// Événements écrits en entier sur la socket, ce qui ne dit pas que le serveur les a reçus.
    pub published: u64,
    /// Valeurs remplacées par une plus récente du même objet avant d'être envoyées.
    pub replaced: u64,
    /// Contenu qui n'est pas une observation CoT lisible.
    pub not_cot: u64,
    /// Observation CoT d'une entité hors de l'espace.
    pub outside_area: u64,
    /// Contenu ignoré : son UID ne donne pas le nom de l'entité. La dernière valeur à publier
    /// sous ce nom n'est pas retirée.
    pub other_uid: u64,
    /// Type qui n'est ni une position ni un repère.
    pub other_type: u64,
    /// Objet venu du serveur de ce client.
    pub own_origin: u64,
    /// `stale` atteint ou passé à l'envoi ; ou, à la borne d'UID suivis, objet expiré qui cède
    /// sa place alors qu'il attendait, ou qui n'en trouve pas.
    pub expired: u64,
    /// `time` à plus de 10 minutes dans le futur.
    pub future: u64,
    /// `time` déjà reçu de ce serveur ou envoyé à ce serveur, ou plus ancien.
    pub already_known: u64,
    /// UID ou type avec un caractère que XML interdit.
    pub unwritable: u64,
    /// Objet non expiré laissé de côté faute de place sous la borne d'UID suivis.
    pub too_many_uids: u64,
}

/// Sortie d'un [`crate::CotAdapter`], qui reste à l'hôte quand le nœud possède l'adaptateur :
/// la dernière valeur de chaque objet à publier, et l'état d'envoi de chaque client qui la prend
/// (voir « Publication » en tête du crate).
#[derive(Debug, Clone)]
pub struct CotOutput(Arc<Mutex<Hub>>);

#[derive(Debug)]
struct Hub {
    /// Borne des UID que chaque client retient de son serveur.
    max: usize,
    /// Ce qui peut être publié : borné par les références de l'adaptateur.
    objects: HashMap<EntityName, Arc<CotObservation>>,
    feeds: BTreeMap<u64, Feed>,
    next_id: u64,
}

/// L'état d'envoi d'un client : ce qui attend, et sa mémoire contre les boucles.
#[derive(Debug)]
struct Feed {
    connection: ConnectionId,
    /// Les noms de `pending`, chacun une fois, dans l'ordre d'envoi.
    queue: VecDeque<EntityName>,
    pending: HashMap<EntityName, Arc<CotObservation>>,
    /// Par UID, le plus grand `time` reçu de ce serveur ou envoyé à lui sur la connexion en
    /// cours, et le `stale` de cet événement.
    memory: HashMap<String, (UnixMillis, UnixMillis)>,
    counts: PublicationCounts,
}

impl Feed {
    fn offer(&mut self, entity: &EntityName, observation: &Arc<CotObservation>) {
        if observation.connection == self.connection {
            count(&mut self.counts.own_origin);
            self.withdraw(entity);
            return;
        }
        match self.pending.insert(entity.clone(), Arc::clone(observation)) {
            None => self.queue.push_back(entity.clone()),
            Some(old) if old != *observation => count(&mut self.counts.replaced),
            Some(_) => {}
        }
    }

    fn withdraw(&mut self, entity: &EntityName) -> bool {
        let waiting = self.pending.remove(entity).is_some();
        if waiting {
            self.queue.retain(|queued| queued != entity);
        }
        waiting
    }

    fn remember(&mut self, observation: &CotObservation, max: usize) {
        let uid = observation.uid.as_str();
        let seen = (observation.time, observation.stale);
        if let Some(held) = self.memory.get_mut(uid) {
            if seen.0 > held.0 {
                *held = seen;
            }
            return;
        }
        if self.memory.len() >= max {
            // Le `stale` le plus ancien : les expirés d'abord.
            let oldest = self
                .memory
                .iter()
                .min_by_key(|(uid, (_, stale))| (*stale, *uid))
                .map(|(uid, _)| uid.clone());
            if let Some(oldest) = oldest {
                self.memory.remove(&oldest);
            }
        }
        self.memory.insert(uid.to_owned(), seen);
    }

    fn next(&mut self, now: UnixMillis, max: usize) -> Option<String> {
        while let Some(entity) = self.queue.pop_front() {
            let Some(observation) = self.pending.remove(&entity) else {
                continue;
            };
            let known = self
                .memory
                .get(observation.uid.as_str())
                .is_some_and(|(time, _)| observation.time <= *time);
            if expired(observation.stale, now) {
                count(&mut self.counts.expired);
            } else if too_far_ahead(observation.time, now) {
                count(&mut self.counts.future);
            } else if known {
                count(&mut self.counts.already_known);
            } else if let Some(event) = write(&observation) {
                self.remember(&observation, max);
                return Some(event);
            } else {
                count(&mut self.counts.unwritable);
            }
        }
        None
    }
}

/// Positions et repères : `a-…`, `b-m-p` et `b-m-p-…`.
fn publishable(cot_type: &str) -> bool {
    cot_type.starts_with("a-") || cot_type == "b-m-p" || cot_type.starts_with("b-m-p-")
}

impl CotOutput {
    pub(crate) fn new(max: usize) -> Self {
        Self(Arc::new(Mutex::new(Hub {
            max,
            objects: HashMap::new(),
            feeds: BTreeMap::new(),
            next_id: 0,
        })))
    }

    /// Prend ce que les références ont fait d'un contenu de `entity`.
    pub(crate) fn apply(&self, entity: &EntityName, done: Followed) {
        let mut hub = self.lock();
        match done {
            Followed::Held { observation, freed } => {
                if let Some(freed) = freed {
                    hub.objects.remove(&freed);
                    for feed in hub.feeds.values_mut() {
                        if feed.withdraw(&freed) {
                            count(&mut feed.counts.expired);
                        }
                    }
                }
                if !publishable(observation.cot_type.as_str()) {
                    hub.refuse(entity, |counts| &mut counts.other_type);
                } else {
                    let observation = Arc::new(observation);
                    for feed in hub.feeds.values_mut() {
                        feed.offer(entity, &observation);
                    }
                    hub.objects.insert(entity.clone(), observation);
                }
            }
            Followed::NotCot => hub.refuse(entity, |counts| &mut counts.not_cot),
            Followed::OutsideArea => hub.refuse(entity, |counts| &mut counts.outside_area),
            Followed::Expired => hub.refuse(entity, |counts| &mut counts.expired),
            Followed::LeftOut => hub.refuse(entity, |counts| &mut counts.too_many_uids),
            // Ignoré : ce qui est à publier sous ce nom le reste.
            Followed::OtherUid => {
                for feed in hub.feeds.values_mut() {
                    count(&mut feed.counts.other_uid);
                }
            }
        }
    }

    /// `entity` n'a plus de valeur : elle quitte les objets à publier et ce qui attend chez chaque
    /// client. L'hôte l'appelle à chaque `Action::Retract` que le nœud lui rend (voir
    /// « Publication » en tête du crate). Sans effet pour un nom inconnu ; une valeur publiée
    /// ensuite repart normalement. La mémoire contre les boucles ne change pas.
    ///
    /// Ne rappelle rien : un événement déjà en cours d'écriture peut finir de partir sur la
    /// connexion en cours, et le serveur garde un objet reçu jusqu'à son `stale`. L'appel retire la
    /// dernière valeur publiée : fait après un `Node::step` de plus, il retire aussi celle que ce
    /// pas a publiée.
    pub fn retract(&self, entity: &EntityName) {
        let mut hub = self.lock();
        hub.objects.remove(entity);
        for feed in hub.feeds.values_mut() {
            feed.withdraw(entity);
        }
    }

    /// Un client de plus, pour le serveur que désigne `connection`.
    pub(crate) fn subscribe(&self, connection: ConnectionId) -> Subscription {
        let mut hub = self.lock();
        let id = hub.next_id;
        hub.next_id = id.saturating_add(1);
        let feed = Feed {
            connection,
            queue: VecDeque::new(),
            pending: HashMap::new(),
            memory: HashMap::new(),
            counts: PublicationCounts::default(),
        };
        hub.feeds.insert(id, feed);
        Subscription {
            output: self.clone(),
            id,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Hub> {
        // Aucune section verrouillée n'appelle de code de l'hôte : l'état reste cohérent.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    fn subscribers(&self) -> usize {
        self.lock().feeds.len()
    }
}

impl Hub {
    /// L'objet présent sous `entity` ne se publie pas : il n'attend plus chez personne.
    fn refuse(
        &mut self,
        entity: &EntityName,
        counter: impl Fn(&mut PublicationCounts) -> &mut u64,
    ) {
        self.objects.remove(entity);
        for feed in self.feeds.values_mut() {
            feed.withdraw(entity);
            count(counter(&mut feed.counts));
        }
    }
}

/// La part d'un client dans une [`CotOutput`], rendue quand elle est lâchée.
#[derive(Debug)]
pub(crate) struct Subscription {
    output: CotOutput,
    id: u64,
}

impl Subscription {
    fn with<T>(&self, run: impl FnOnce(&mut Feed, &Shelf<'_>) -> T) -> Option<T> {
        let mut hub = self.output.lock();
        let Hub {
            objects,
            feeds,
            max,
            ..
        } = &mut *hub;
        let shared = Shelf { objects, max: *max };
        feeds.get_mut(&self.id).map(|feed| run(feed, &shared))
    }

    /// Une connexion commence : la mémoire du serveur repart de zéro, et la dernière valeur de
    /// chaque objet non expiré qui ne vient pas de lui attend, dans l'ordre des noms.
    pub(crate) fn connected(&self, now: UnixMillis) {
        self.with(|feed, shared| {
            feed.memory.clear();
            feed.queue.clear();
            feed.pending.clear();
            let mut objects: Vec<_> = shared
                .objects
                .iter()
                .filter(|(_, object)| {
                    object.connection != feed.connection && !expired(object.stale, now)
                })
                .collect();
            objects.sort_by_key(|(entity, _)| *entity);
            for (entity, object) in objects {
                feed.offer(entity, object);
            }
        });
    }

    /// Le serveur a envoyé `observation`. Un `time` trop en avance bloquerait l'objet jusqu'à sa
    /// date : il n'est pas retenu.
    pub(crate) fn received(&self, observation: &CotObservation, now: UnixMillis) {
        if too_far_ahead(observation.time, now) {
            return;
        }
        self.with(|feed, shared| feed.remember(observation, shared.max));
    }

    /// Le prochain événement à écrire, jugé à `now`.
    pub(crate) fn next(&self, now: UnixMillis) -> Option<String> {
        self.with(|feed, shared| feed.next(now, shared.max))
            .flatten()
    }

    /// Le dernier événement rendu par [`Subscription::next`] est parti sur la socket.
    pub(crate) fn sent(&self) {
        self.with(|feed, _| count(&mut feed.counts.published));
    }

    pub(crate) fn counts(&self) -> PublicationCounts {
        self.with(|feed, _| feed.counts).unwrap_or_default()
    }
}

/// Ce qu'un client lit de la sortie pendant qu'il change son état.
struct Shelf<'a> {
    objects: &'a HashMap<EntityName, Arc<CotObservation>>,
    max: usize,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.output.lock().feeds.remove(&self.id);
    }
}

#[cfg(test)]
mod tests;
