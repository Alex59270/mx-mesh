use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, NodeId, OpId, PublicKey};
use mx_ports::{
    ReconcileError, ReconcileStep, Reconciler, Store, StoreError, SyncKey, SyncMessage,
};

use crate::config::effective_budget;
use crate::core::View;
use crate::frame::{parents_len, Body, Entry, FpLen, Lineage, Message, Pass, Role, ID_BYTES};
use crate::ids::{chunk_capacity, chunk_entries};
use crate::pos::Pos;
use crate::sessions::Sessions;

const DEFAULT_MAX_SESSIONS: usize = 4;

const SCAN_PAGE: usize = 256;

/// Octets d'une demande de parents hors identifiants, au pire.
const ASK_OVERHEAD: usize = 16;

/// Entrée et borne qui précèdent le corps de la réponse de parents.
const PARENTS_ENTRY_OVERHEAD: usize = 2;

#[derive(Debug, Clone, Copy)]
struct Turn {
    session: u32,
    pass: Pass,
    to_adopter: bool,
}

impl Turn {
    fn message(self, role: Role, entries: Vec<Entry>) -> Message {
        Message {
            session: self.session,
            role,
            pass: self.pass,
            fp: FpLen::Long,
            to_adopter: self.to_adopter,
            entries,
        }
    }

    fn reply_to(message: &Message) -> Self {
        Self {
            session: message.session,
            pass: message.pass,
            to_adopter: !message.to_adopter,
        }
    }
}

#[derive(Debug)]
struct Drive {
    cursor: Option<Pos>,
    queue: Vec<OpId>,
    asked: BTreeSet<OpId>,
    inflight: Vec<OpId>,
}

#[derive(Debug)]
struct Session {
    pass: Pass,
    drive: Option<Drive>,
}

fn pull(cursor: Pos) -> Vec<Entry> {
    let mut entries = Vec::new();
    if cursor != Pos::MIN {
        entries.push(Entry {
            upper: Some(cursor),
            body: Body::Skip,
        });
    }
    entries.push(Entry {
        upper: None,
        body: Body::Ids(Vec::new()),
    });
    entries
}

fn ask_capacity(budget: usize) -> usize {
    (budget.saturating_sub(ASK_OVERHEAD) / ID_BYTES).max(1)
}

impl Drive {
    /// Un tour du pilote. Dans la passe 0, il demande d'abord les parents que son journal cite
    /// sans les détenir : ce ne sont les têtes de personne, le pair les cite.
    fn new(store: &dyn Store, pass: Pass) -> Result<Self, StoreError> {
        let mut drive = Self {
            cursor: Some(Pos::MIN),
            queue: Vec::new(),
            asked: BTreeSet::new(),
            inflight: Vec::new(),
        };
        if pass == Pass::Flash {
            for id in store.missing_parents()? {
                if drive.asked.insert(id) {
                    drive.queue.push(id);
                }
            }
        }
        Ok(drive)
    }

    /// Prochaine question du pilote : les parents en attente, sinon la tranche de têtes qui suit ;
    /// `None` quand il n'a plus rien à demander.
    fn request(&mut self, turn: Turn, budget: usize) -> Option<Message> {
        if self.queue.is_empty() {
            let cursor = self.cursor?;
            return Some(turn.message(Role::Initiator, pull(cursor)));
        }
        let take = ask_capacity(budget).min(self.queue.len());
        let mut ids: Vec<OpId> = self.queue.drain(..take).collect();
        mx_core::sort::sort(&mut ids);
        self.inflight.clone_from(&ids);
        Some(turn.message(
            Role::Initiator,
            vec![Entry {
                upper: None,
                body: Body::AskParents(ids),
            }],
        ))
    }

    fn consider(&mut self, store: &dyn Store, id: OpId) -> Result<(), ReconcileError> {
        let unknown = store.get(&id).map_err(ReconcileError::Store)?.is_none();
        if unknown && self.asked.insert(id) {
            self.queue.push(id);
        }
        Ok(())
    }

    /// Lit la réponse à la dernière question ; rend les opérations à demander au pair.
    fn absorb(
        &mut self,
        store: &dyn Store,
        entries: &[Entry],
    ) -> Result<Vec<OpId>, ReconcileError> {
        let mut wanted = Vec::new();
        if self.inflight.is_empty() {
            let Some(Entry {
                upper,
                body: Body::Ids(heads),
            }) = entries.last()
            else {
                return Err(ReconcileError::Malformed);
            };
            let previous = self.cursor;
            self.cursor = upper.filter(|next| previous.is_some_and(|cursor| *next > cursor));
            for head in heads {
                self.consider(store, *head)?;
            }
            return Ok(wanted);
        }
        let [Entry {
            body: Body::Parents(items),
            ..
        }] = entries
        else {
            return Err(ReconcileError::Malformed);
        };
        let asked = core::mem::take(&mut self.inflight);
        let mut answered = BTreeSet::new();
        for item in items {
            let id = item.id();
            if !asked.contains(&id) || !answered.insert(id) {
                continue;
            }
            match item {
                Lineage::Absent(_) => {}
                Lineage::State { parents, .. } => {
                    wanted.push(id);
                    for parent in parents {
                        self.consider(store, *parent)?;
                    }
                }
                Lineage::Obs {
                    name, hlc, author, ..
                } => {
                    if !holds_newer(store, name, (*hlc, *author, id))? {
                        wanted.push(id);
                    }
                }
            }
        }
        if !answered.is_empty() {
            let mut retry: Vec<OpId> = asked
                .into_iter()
                .filter(|id| !answered.contains(id))
                .collect();
            retry.append(&mut self.queue);
            self.queue = retry;
        }
        Ok(wanted)
    }
}

fn holds_newer(
    store: &dyn Store,
    name: &EntityName,
    rank: (u64, PublicKey, OpId),
) -> Result<bool, ReconcileError> {
    let latest = store.latest_obs(name).map_err(ReconcileError::Store)?;
    Ok(
        latest
            .is_some_and(|mine| (mine.op().hlc().to_raw(), mine.op().author(), mine.id()) >= rank),
    )
}

/// Fin du tour d'un pilote : le message qui donne la main (ou clôt la session), et si la session
/// reste ouverte en attente du tour suivant.
fn finish(own: bool, pass: Pass, session: u32) -> (Message, bool) {
    let relay = |pass, to_adopter| {
        Turn {
            session,
            pass,
            to_adopter,
        }
        .message(Role::Initiator, Vec::new())
    };
    match (own, pass) {
        (true, pass) => (relay(pass, true), true),
        (false, Pass::Flash) => (relay(Pass::Rest, false), true),
        (false, Pass::Rest) => (
            Turn {
                session,
                pass: Pass::Rest,
                to_adopter: false,
            }
            .message(Role::Responder, Vec::new()),
            false,
        ),
    }
}

fn is_head(
    store: &dyn Store,
    cache: &mut BTreeMap<EntityName, Vec<OpId>>,
    id: &OpId,
) -> Result<bool, StoreError> {
    let Some(held) = store.get(id)? else {
        return Ok(false);
    };
    let entity = held.op().id();
    match entity.class() {
        DataClass::State => {
            if !cache.contains_key(entity) {
                cache.insert(entity.clone(), store.heads(entity)?);
            }
            Ok(cache.get(entity).is_some_and(|heads| heads.contains(id)))
        }
        DataClass::Obs => Ok(store
            .latest_obs(entity)?
            .is_some_and(|latest| latest.id() == *id)),
        DataClass::Order => Ok(false),
    }
}

/// Les `limit` premières têtes de la passe strictement après `after`, dans l'ordre des clés.
fn heads_after(
    store: &dyn Store,
    pass: Pass,
    mut after: Option<SyncKey>,
    limit: usize,
) -> Result<Vec<SyncKey>, StoreError> {
    let view = View { store, pass };
    let mut cache = BTreeMap::new();
    let mut found = Vec::new();
    loop {
        let page = view.keys_after(after.as_ref(), SCAN_PAGE)?;
        let Some(last) = page.last().copied() else {
            return Ok(found);
        };
        for key in page {
            if is_head(store, &mut cache, &key.id)? {
                found.push(key);
                if found.len() >= limit {
                    return Ok(found);
                }
            }
        }
        after = Some(last);
    }
}

fn lineage_of(store: &dyn Store, id: &OpId) -> Result<Lineage, StoreError> {
    let Some(held) = store.get(id)? else {
        return Ok(Lineage::Absent(*id));
    };
    let op = held.op();
    Ok(match op.class() {
        DataClass::Obs => Lineage::Obs {
            id: *id,
            name: op.id().clone(),
            hlc: op.hlc().to_raw(),
            author: op.author(),
        },
        DataClass::State => Lineage::State {
            id: *id,
            parents: op.parents().to_vec(),
        },
        DataClass::Order => Lineage::Absent(*id),
    })
}

/// Autant de réponses que le budget en laisse, dans l'ordre des identifiants demandés.
fn parents_reply(
    store: &dyn Store,
    ids: &[OpId],
    session: u32,
    budget: usize,
) -> Result<Vec<Entry>, StoreError> {
    let fixed = Message::fixed_len(session, 1).saturating_add(PARENTS_ENTRY_OVERHEAD);
    let mut items = Vec::new();
    for id in ids {
        items.push(lineage_of(store, id)?);
        if fixed.saturating_add(parents_len(&items)) > budget {
            items.pop();
            break;
        }
    }
    Ok(vec![Entry {
        upper: None,
        body: Body::Parents(items),
    }])
}

fn heads_reply(
    store: &dyn Store,
    pass: Pass,
    start: Pos,
    budget: usize,
) -> Result<Vec<Entry>, StoreError> {
    let capacity = chunk_capacity(budget);
    let after = start.pred().map(Pos::to_key);
    let heads = heads_after(store, pass, after, capacity.saturating_add(1))?;
    Ok(chunk_entries(&heads, capacity, start).0)
}

/// Répond à une question du pilote depuis le journal seul.
fn serve(store: &dyn Store, message: &Message, budget: usize) -> Result<Message, ReconcileError> {
    let entries = match message.entries.as_slice() {
        [Entry {
            upper: None,
            body: Body::Ids(none),
        }] if none.is_empty() => heads_reply(store, message.pass, Pos::MIN, budget),
        [Entry {
            upper: Some(start),
            body: Body::Skip,
        }, Entry {
            upper: None,
            body: Body::Ids(none),
        }] if none.is_empty() => heads_reply(store, message.pass, *start, budget),
        [Entry {
            upper: None,
            body: Body::AskParents(ids),
        }] => parents_reply(store, ids, message.session, budget),
        _ => return Err(ReconcileError::Malformed),
    }
    .map_err(ReconcileError::Store)?;
    Ok(Turn::reply_to(message).message(Role::Responder, entries))
}

fn step(reply: Message, to_request: Vec<OpId>) -> ReconcileStep {
    ReconcileStep {
        reply: Some(SyncMessage {
            bytes: reply.encode(),
        }),
        to_send: Vec::new(),
        to_request,
    }
}

/// Ligne de base : chaque pair, à son tour, lit les têtes de l'autre et remonte leurs parents
/// par des demandes, jusqu'aux opérations qu'il détient déjà. Même trame, mêmes passes et même
/// budget que [`RangeReconciler`](crate::RangeReconciler). Le pair interrogé ne garde aucun état.
/// Aucun pair ne rend d'opérations à envoyer : chacun demande les siennes pendant son tour.
#[derive(Debug)]
pub struct NaiveHeads {
    own: Sessions<Session>,
    adopted: Sessions<Session>,
    next_session: u32,
}

impl NaiveHeads {
    /// `max_sessions` : nombre maximal de sessions ouvertes par pair et par table (celles
    /// ouvertes par ce pair, celles reprises à un pair), au moins 1.
    #[must_use]
    pub fn new(max_sessions: usize) -> Self {
        Self {
            own: Sessions::new(max_sessions),
            adopted: Sessions::new(max_sessions),
            next_session: 0,
        }
    }

    /// Nombre de sessions encore ouvertes, ouvertes par ce pair ou reprises à un pair.
    #[must_use]
    pub fn open_sessions(&self) -> usize {
        self.own.len().saturating_add(self.adopted.len())
    }

    fn table(&mut self, to_adopter: bool) -> &mut Sessions<Session> {
        if to_adopter {
            &mut self.adopted
        } else {
            &mut self.own
        }
    }

    /// Un relais : le pair donne la main pour la passe du message.
    fn take_turn(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        message: &Message,
        budget: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        let key = (*peer, message.session);
        let table = self.table(message.to_adopter);
        if message.to_adopter && table.get_mut(&key).is_none() {
            table.insert(
                key,
                Session {
                    pass: message.pass,
                    drive: None,
                },
            );
        }
        let Some(session) = table.get_mut(&key) else {
            return Ok(ReconcileStep::default());
        };
        if session.drive.is_some() {
            return Ok(ReconcileStep::default());
        }
        let mut drive = Drive::new(store, message.pass).map_err(ReconcileError::Store)?;
        let first = drive.request(Turn::reply_to(message), budget);
        session.pass = message.pass;
        session.drive = Some(drive);
        Ok(first.map_or_else(ReconcileStep::default, |first| step(first, Vec::new())))
    }

    /// Une réponse du pair interrogé, ou la clôture de la session.
    fn continue_turn(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        message: &Message,
        budget: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        let key = (*peer, message.session);
        let own = !message.to_adopter;
        let table = self.table(message.to_adopter);
        let Some(session) = table.get_mut(&key) else {
            return Ok(ReconcileStep::default());
        };
        if session.pass != message.pass {
            return Ok(ReconcileStep::default());
        }
        let Some(drive) = session.drive.as_mut() else {
            if message.entries.is_empty() {
                table.remove(&key);
            }
            return Ok(ReconcileStep::default());
        };
        let to_request = drive.absorb(store, &message.entries)?;
        if let Some(next) = drive.request(Turn::reply_to(message), budget) {
            return Ok(step(next, to_request));
        }
        let (reply, keep) = finish(own, message.pass, message.session);
        if keep {
            session.drive = None;
        } else {
            table.remove(&key);
        }
        Ok(step(reply, to_request))
    }
}

impl Default for NaiveHeads {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_SESSIONS)
    }
}

impl Reconciler for NaiveHeads {
    fn initiate(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError> {
        let session = self.next_session;
        self.next_session = self.next_session.wrapping_add(1);
        let turn = Turn {
            session,
            pass: Pass::Flash,
            to_adopter: true,
        };
        let mut drive = Drive::new(store, Pass::Flash)?;
        let first = drive
            .request(turn, effective_budget(budget_bytes))
            .unwrap_or_else(|| turn.message(Role::Initiator, pull(Pos::MIN)));
        self.own.insert(
            (*peer, session),
            Session {
                pass: Pass::Flash,
                drive: Some(drive),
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
        let budget = effective_budget(budget_bytes);
        match (message.role, message.entries.is_empty()) {
            (Role::Initiator, true) => self.take_turn(store, peer, &message, budget),
            (Role::Initiator, false) => Ok(step(serve(store, &message, budget)?, Vec::new())),
            (Role::Responder, _) => self.continue_turn(store, peer, &message, budget),
        }
    }

    fn close_sessions(&mut self, peer: &NodeId) {
        self.own.remove_peer(peer);
        self.adopted.remove_peer(peer);
    }
}
