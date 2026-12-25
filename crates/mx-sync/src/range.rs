use mx_core::NodeId;
use mx_ports::{ReconcileError, ReconcileStep, Reconciler, Store, StoreError, SyncMessage};

use crate::config::{effective_budget, RangeConfig};
use crate::core::{answer_initiator, opening, respond, Params};
use crate::frame::{FpLen, Message, Pass, Role};
use crate::sessions::Sessions;

#[derive(Debug, Clone, Copy)]
struct Session {
    pass: Pass,
    fp: FpLen,
}

/// Réconciliation par plages : le répondeur ne garde aucun état, l'initiateur retient une
/// session par pair et par numéro, en nombre borné par pair.
#[derive(Debug)]
pub struct RangeReconciler {
    config: RangeConfig,
    sessions: Sessions<Session>,
    next_session: u32,
}

impl RangeReconciler {
    #[must_use]
    pub fn new(config: RangeConfig) -> Self {
        Self {
            sessions: Sessions::new(config.max_sessions()),
            config,
            next_session: 0,
        }
    }

    /// Nombre de sessions d'initiateur encore ouvertes.
    #[must_use]
    pub fn open_sessions(&self) -> usize {
        self.sessions.len()
    }

    fn continue_session(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        message: &Message,
        budget: usize,
    ) -> Result<ReconcileStep, ReconcileError> {
        let key = (*peer, message.session);
        let Some(session) = self.sessions.get_mut(&key).copied() else {
            return Ok(ReconcileStep::default());
        };
        if session.pass != message.pass || session.fp != message.fp {
            return Ok(ReconcileStep::default());
        }
        let params = Params {
            session: message.session,
            pass: message.pass,
            fp: message.fp,
            budget,
            work: self.config.work(),
        };
        let outcome = respond(store, &message.entries, &params).map_err(ReconcileError::Store)?;
        let reply = if outcome.entries.is_empty() {
            self.next_pass(store, key, session, budget)
                .map_err(ReconcileError::Store)?
        } else {
            Some(Message {
                session: message.session,
                role: Role::Initiator,
                pass: message.pass,
                fp: message.fp,
                to_adopter: false,
                entries: outcome.entries,
            })
        };
        Ok(ReconcileStep {
            reply: reply.map(|message| SyncMessage {
                bytes: message.encode(),
            }),
            to_send: outcome.to_send,
            to_request: outcome.to_request,
        })
    }

    /// Fin d'une passe : ouvre la suivante, ou referme la session après la dernière.
    fn next_pass(
        &mut self,
        store: &dyn Store,
        key: (NodeId, u32),
        session: Session,
        budget: usize,
    ) -> Result<Option<Message>, StoreError> {
        if session.pass == Pass::Rest {
            self.sessions.remove(&key);
            return Ok(None);
        }
        let message = opening(
            store,
            Pass::Rest,
            key.1,
            session.fp,
            budget,
            self.config.work(),
        )?;
        if let Some(open) = self.sessions.get_mut(&key) {
            open.pass = Pass::Rest;
        }
        Ok(Some(message))
    }
}

impl Default for RangeReconciler {
    fn default() -> Self {
        Self::new(RangeConfig::default())
    }
}

impl Reconciler for RangeReconciler {
    fn initiate(
        &mut self,
        store: &dyn Store,
        peer: &NodeId,
        budget_bytes: usize,
    ) -> Result<SyncMessage, StoreError> {
        let budget = effective_budget(budget_bytes);
        let session = self.next_session;
        self.next_session = self.next_session.wrapping_add(1);
        let fp = if budget <= self.config.short_fingerprint_up_to() {
            FpLen::Short
        } else {
            FpLen::Long
        };
        let message = opening(store, Pass::Flash, session, fp, budget, self.config.work())?;
        self.sessions.insert(
            (*peer, session),
            Session {
                pass: Pass::Flash,
                fp,
            },
        );
        Ok(SyncMessage {
            bytes: message.encode(),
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
            Role::Initiator => answer_initiator(store, &message, budget, self.config.work()),
            Role::Responder => self.continue_session(store, peer, &message, budget),
        }
    }

    fn close_sessions(&mut self, peer: &NodeId) {
        self.sessions.remove_peer(peer);
    }
}
