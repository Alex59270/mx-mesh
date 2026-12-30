//! L'[`Adapter`] : file des observations offertes, jugées une à une.

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mx_core::{Priority, UnixMillis};
use mx_ports::{Adapter, EntityUpdate, LocalWrite, Store, StoreError};

use crate::reference::{expired, Followed, References};
use crate::{CotObservation, CotOutput, EntityArea};

/// Avance maximale d'un `time` sur l'horloge de l'adaptateur : 10 minutes.
const MAX_AHEAD_MS: u64 = 10 * 60 * 1000;

/// Préfixe des types des messages de service TAK.
const SERVICE_PREFIX: &str = "t-x-";

/// Bornes mémoire d'un [`CotAdapter`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CotLimits {
    /// UID dont la référence est suivie, 1 024 par défaut. À cette borne, un nouvel UID prend la
    /// place d'une référence dont le `stale` est atteint.
    pub tracked_uids: NonZeroUsize,
    /// Observations offertes en attente de `poll_write`, 256 par défaut.
    pub queued: NonZeroUsize,
}

impl Default for CotLimits {
    fn default() -> Self {
        Self {
            tracked_uids: NonZeroUsize::MIN.saturating_add(1023),
            queued: NonZeroUsize::MIN.saturating_add(255),
        }
    }
}

/// Observations refusées et contenus ignorés par l'adaptateur depuis sa construction, par motif.
/// Les écritures que le moteur refuse n'y sont pas : le nœud les rend à son hôte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct Refusals {
    /// Message de service TAK, de type `t-x-…`.
    pub service: u64,
    /// `stale` atteint ou passé.
    pub expired: u64,
    /// `time` à plus de 10 minutes dans le futur.
    pub future: u64,
    /// `time` antérieur ou égal à la référence.
    pub not_newer: u64,
    /// Contenu sous un nom que son UID ne donne pas, ignoré : publication du nœud ou opération
    /// relue du journal, comptée à chaque fois. Ce n'est pas un événement offert.
    pub other_uid: u64,
    /// Événement dont l'UID, différent de celui de la référence, donne le même nom : collision
    /// d'empreinte.
    pub uid_collision: u64,
    /// Nouvel UID alors que la borne est atteinte sans référence expirée ; à la relecture du
    /// magasin, observations non expirées laissées de côté.
    pub too_many_uids: u64,
    /// File pleine.
    pub queue_full: u64,
}

/// La file de [`CotInput::offer`] est pleine : l'observation n'est pas gardée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("file d'observations pleine")]
pub struct QueueFull;

#[derive(Debug)]
struct Inbox {
    queue: VecDeque<CotObservation>,
    max: usize,
    refusals: Refusals,
}

/// Entrée d'un [`CotAdapter`], qui reste à l'hôte quand le nœud possède l'adaptateur.
#[derive(Debug, Clone)]
pub struct CotInput(Arc<Mutex<Inbox>>);

impl CotInput {
    /// Met une observation en file, sans bloquer au-delà d'un verrou bref. `Ok` ne dit pas
    /// qu'elle sera écrite : elle est jugée par `poll_write`, et le moteur peut la refuser.
    ///
    /// # Errors
    ///
    /// [`QueueFull`] si la file est à sa borne ; le refus est compté.
    pub fn offer(&self, observation: CotObservation) -> Result<(), QueueFull> {
        let mut inbox = self.lock();
        if inbox.queue.len() >= inbox.max {
            count(&mut inbox.refusals.queue_full);
            return Err(QueueFull);
        }
        inbox.queue.push_back(observation);
        Ok(())
    }

    #[must_use]
    pub fn refusals(&self) -> Refusals {
        self.lock().refusals
    }

    fn lock(&self) -> MutexGuard<'_, Inbox> {
        // Aucune section verrouillée n'appelle de code de l'hôte : l'état reste cohérent.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// [`Adapter`] d'un flux CoT : règles en tête du crate.
///
/// `clock` rend l'heure murale. Un appel de `poll_write` juge au plus les observations en file
/// à son début : `None` peut vouloir dire que des observations arrivées pendant l'appel
/// attendent encore.
pub struct CotAdapter<C> {
    clock: C,
    references: References,
    input: CotInput,
    output: CotOutput,
}

impl<C> core::fmt::Debug for CotAdapter<C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CotAdapter")
            .field("references", &self.references)
            .field("input", &self.input)
            .finish_non_exhaustive()
    }
}

impl<C: Fn() -> UnixMillis> CotAdapter<C> {
    /// Relit dans `store` l'observation de chaque entité de `area`, de tous les auteurs : à
    /// appeler avant de confier `store` au nœud. Parcourt tout le journal une fois.
    ///
    /// La relecture ne donne que les références de la réception : la sortie reste vide jusqu'à ce
    /// que [`Adapter::publish`] la remplisse, au premier `Node::step`.
    ///
    /// `Ok` ne dit pas que chaque entité de `area` a une référence : un contenu illisible est
    /// ignoré, et au-delà de la borne des entités sont laissées de côté (voir
    /// [`Refusals::too_many_uids`] pour celles qui sont comptées).
    ///
    /// # Errors
    ///
    /// La [`StoreError`] d'une lecture du journal.
    pub fn new(
        area: EntityArea,
        clock: C,
        limits: CotLimits,
        store: &impl Store,
    ) -> Result<Self, StoreError> {
        let output = CotOutput::new(limits.tracked_uids.get());
        let mut references = References::new(area, limits.tracked_uids.get());
        let now = clock();
        let mut refusals = Refusals::default();
        // La relecture ne consulte pas le registre : rien n'en va à la sortie.
        let left_out = references.reload(store, now, |_, done| {
            count_ignored(&done, &mut refusals);
        })?;
        refusals.too_many_uids = left_out;
        let inbox = Inbox {
            queue: VecDeque::new(),
            max: limits.queued.get(),
            refusals,
        };
        Ok(Self {
            clock,
            references,
            input: CotInput(Arc::new(Mutex::new(inbox))),
            output,
        })
    }

    #[must_use]
    pub fn input(&self) -> CotInput {
        self.input.clone()
    }

    /// Sortie vers TAK, à donner à `CotClientConfig::with_publication`.
    #[must_use]
    pub fn output(&self) -> CotOutput {
        self.output.clone()
    }

    /// L'écriture que donne `observation` à `now`, ou le compteur de son refus.
    fn judge(
        &self,
        observation: &CotObservation,
        now: UnixMillis,
        refusals: &mut Refusals,
    ) -> Option<LocalWrite> {
        if observation.cot_type.as_str().starts_with(SERVICE_PREFIX) {
            count(&mut refusals.service);
            return None;
        }
        if expired(observation.stale, now) {
            count(&mut refusals.expired);
            return None;
        }
        if too_far_ahead(observation.time, now) {
            count(&mut refusals.future);
            return None;
        }
        // Ni l'un ni l'autre n'échoue : voir leurs `# Errors`.
        let entity = self.references.entity(&observation.uid)?;
        let payload = observation.encode().ok()?;
        match self.references.get(&entity) {
            Some(held) if held.uid != observation.uid => {
                count(&mut refusals.uid_collision);
                return None;
            }
            // Une référence trop en avance, venue d'un voisin, bloquerait l'UID jusqu'à sa date.
            Some(held) if !too_far_ahead(held.time, now) && observation.time <= held.time => {
                count(&mut refusals.not_newer);
                return None;
            }
            None if !self.references.has_room(now) => {
                count(&mut refusals.too_many_uids);
                return None;
            }
            _ => {}
        }
        Some(LocalWrite {
            entity,
            priority: Priority::Routine,
            payload,
        })
    }
}

impl<C: Fn() -> UnixMillis> Adapter for CotAdapter<C> {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        // Un producteur qui n'arrête pas retiendrait sinon l'appelant.
        let waiting = self.input.lock().queue.len();
        for _ in 0..waiting {
            // Le verrou est rendu avant d'appeler l'horloge, qui est du code de l'hôte.
            let observation = self.input.lock().queue.pop_front()?;
            let now = (self.clock)();
            let write = self.judge(&observation, now, &mut self.input.lock().refusals);
            if write.is_some() {
                return write;
            }
        }
        None
    }

    fn publish(&mut self, update: EntityUpdate) {
        // Dans `Refusals`, une entité laissée de côté faute de place n'est comptée qu'à son
        // prochain événement ; la sortie la compte tout de suite.
        let now = (self.clock)();
        let done = self.references.follow(&update.entity, &update.value, now);
        count_ignored(&done, &mut self.input.lock().refusals);
        self.output.apply(&update.entity, done);
    }
}

fn count_ignored(done: &Followed, refusals: &mut Refusals) {
    if matches!(done, Followed::OtherUid) {
        count(&mut refusals.other_uid);
    }
}

pub(crate) fn too_far_ahead(time: UnixMillis, now: UnixMillis) -> bool {
    time.0 > now.0.saturating_add(MAX_AHEAD_MS)
}

pub(crate) fn count(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

#[cfg(test)]
mod tests {
    use mx_store_mem::MemStore;

    use super::*;
    use crate::{ConnectionId, CotType, Latitude, Longitude, Uid};

    #[test]
    fn a_uid_sharing_the_name_of_the_reference_is_refused_as_a_collision() {
        let area = EntityArea::new("t1", "c42").expect("espace");
        let mut adapter = CotAdapter::new(
            area.clone(),
            || UnixMillis(1_000),
            CotLimits::default(),
            &MemStore::new(),
        )
        .expect("adaptateur");
        let observation = CotObservation {
            uid: Uid::new("a").expect("UID"),
            connection: ConnectionId::new("tak").expect("connexion"),
            cot_type: CotType::new("a-f-G").expect("type"),
            time: UnixMillis(1_000),
            stale: UnixMillis(2_000),
            lat: Latitude::from_e7(0).expect("latitude"),
            lon: Longitude::from_e7(0).expect("longitude"),
            hae: None,
            ce: None,
            le: None,
        };
        let entity = area.entity(&observation.uid).expect("nom");
        let other = Uid::new("b").expect("UID");
        adapter.references.plant(entity, other, UnixMillis(0));
        let input = adapter.input();
        for _ in 0..2 {
            input.offer(observation.clone()).expect("file");
        }
        assert_eq!(adapter.poll_write(), None);
        let expected = Refusals {
            uid_collision: 2,
            ..Refusals::default()
        };
        assert_eq!(input.refusals(), expected);
    }
}
