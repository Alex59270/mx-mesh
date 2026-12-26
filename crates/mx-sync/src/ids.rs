use alloc::vec::Vec;

use mx_core::{NodeId, OpId};
use mx_ports::{
    ReconcileError, ReconcileStep, Reconciler, Store, StoreError, SyncKey, SyncMessage,
};

use crate::config::{effective_budget, WorkLimits};
use crate::core::{answer_initiator, View};
use crate::frame::{Body, Entry, FpLen, Message, Pass, Role, ID_BYTES};
use crate::pos::Pos;
use crate::sessions::Sessions;

/// Octets d'une tranche hors identifiants, au pire : l'en-tête, l'entrée « égal » qui mène à
/// la tranche et l'entrée de liste.
const CHUNK_OVERHEAD: usize = 104;

const DEFAULT_MAX_SESSIONS: usize = 4;

#[derive(Debug, Clone, Copy)]
struct Session {
    pass: Pass,
    /// Début de la prochaine tranche ; `None` quand la dernière est partie.
    next: Option<Pos>,
}

/// Ligne de base : l'initiateur envoie tous ses identifiants, par tranches ordonnées qui
/// remplissent le budget, en attendant l'acquittement du répondeur entre deux tranches. Même
/// trame, mêmes passes et même budget que [`RangeReconciler`](crate::RangeReconciler) ; le
/// répondeur compare chaque tranche à son journal sans plafond de travail.
#[derive(Debug)]
pub struct NaiveIds {
    sessions: Sessions<Session>,
    next_session: u32,
}

impl NaiveIds {
    /// `max_sessions` : nombre maximal de sessions d'initiateur ouvertes par pair, au moins 1.
    #[must_use]
    pub fn new(max_sessions: usize) -> Self {
        Self {
            sessions: Sessions::new(max_sessions),
            next_session: 0,
        }
    }

    /// Nombre de sessions d'initiateur encore ouvertes.
    #[must_use]
    pub fn open_sessions(&self) -> usize {
        self.sessions.len()
    }

    fn advance(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        message: &Message,
        budget: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        let key = (*peer, message.session);
        let Some(session) = self.sessions.get_mut(&key) else {
            return Ok(ReconcileStep::default());
        };
        if session.pass != message.pass {
            return Ok(ReconcileStep::default());
        }
        let (pass, start) = match (session.next, session.pass) {
            (Some(start), pass) => (pass, start),
            (None, Pass::Flash) => (Pass::Rest, Pos::MIN),
            (None, Pass::Rest) => {
                self.sessions.remove(&key);
                return Ok(ReconcileStep::default());
            }
        };
        let (chunk, next) =
            chunk(store, pass, key.1, start, budget).map_err(ReconcileError::Store)?;
        session.pass = pass;
        session.next = next;
        Ok(ReconcileStep {
            reply: Some(SyncMessage {
                bytes: chunk.encode(),
            }),
            ..ReconcileStep::default()
        })
    }
}

impl Default for NaiveIds {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_SESSIONS)
    }
}

/// Nombre d'identifiants d'une tranche pour ce budget : au moins un.
pub(crate) fn chunk_capacity(budget: usize) -> usize {
    (budget.saturating_sub(CHUNK_OVERHEAD) / ID_BYTES).max(1)
}

/// Les entrées de la tranche qui commence à `start` et porte les `capacity` premières de `keys`
/// (qui en compte au plus une de plus), et le début de la suivante s'il y en a une.
pub(crate) fn chunk_entries(
    keys: &[SyncKey],
    capacity: usize,
    start: Pos,
) -> (Vec<Entry>, Option<Pos>) {
    let next = keys.get(capacity).map(Pos::from_key);
    let mut ids: Vec<OpId> = keys.iter().take(capacity).map(|key| key.id).collect();
    mx_core::sort::sort(&mut ids);
    let mut entries = Vec::new();
    if start != Pos::MIN {
        entries.push(Entry {
            upper: Some(start),
            body: Body::Skip,
        });
    }
    entries.push(Entry {
        upper: next,
        body: Body::Ids(ids),
    });
    (entries, next)
}

/// La tranche qui commence à `start`, et le début de la suivante s'il y en a une.
fn chunk(
    store: &dyn Store,
    pass: Pass,
    session: u32,
    start: Pos,
    budget: usize,
) -> Result<(Message, Option<Pos>), StoreError> {
    let capacity = chunk_capacity(budget);
    let after = start.pred().map(Pos::to_key);
    let keys = View { store, pass }.keys_after(after.as_ref(), capacity.saturating_add(1))?;
    let (entries, next) = chunk_entries(&keys, capacity, start);
    Ok((
        Message {
            session,
            role: Role::Initiator,
            pass,
            fp: FpLen::Long,
            to_adopter: false,
            entries,
        },
        next,
    ))
}

impl Reconciler for NaiveIds {
    fn initiate(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError> {
        let budget = effective_budget(budget_bytes);
        let session = self.next_session;
        self.next_session = self.next_session.wrapping_add(1);
        let (first, next) = chunk(store, Pass::Flash, session, Pos::MIN, budget)?;
        self.sessions.insert(
            (*peer, session),
            Session {
                pass: Pass::Flash,
                next,
            },
        );
        Ok(SyncMessage {
            bytes: first.encode(),
        })
    }

    fn handle(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        msg: &SyncMessage,
        budget_bytes: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        let message = Message::decode(&msg.bytes)?;
        if message.to_adopter {
            return Err(ReconcileError::Malformed);
        }
        let budget = effective_budget(budget_bytes);
        match message.role {
            Role::Initiator => answer_initiator(
                store,
                &message,
                budget,
                WorkLimits::UNBOUNDED,
                usize::MAX,
                false,
            ),
            Role::Responder => self.advance(store, peer, &message, budget),
        }
    }

    fn close_sessions(&mut self, peer: &NodeId) {
        self.sessions.remove_peer(peer);
    }
}
