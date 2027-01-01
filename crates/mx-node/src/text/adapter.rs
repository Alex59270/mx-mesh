//! L'adaptateur du mode texte : les demandes vers le nœud, ses publications et ses avis vers les
//! lignes de sortie.
//!
//! Le nœud garde [`TextAdapter`] ; la boucle de l'hôte garde une [`TextHandle`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use matrix::mx_core::{CodecError, DataClass, EntityName, Hlc, Priority, Value};
use matrix::mx_registry::RESERVED_CELL;
use matrix::ports::{Adapter, EntityUpdate, LocalWrite, ReconcileError, Store};
use matrix::{Action, EngineError, Notice};

use super::line::{Rejection, RequestId, WriteRequest};
use super::output::OutputQueue;
use super::reply::{Data, Origin, Refusal, Reply};

/// Lignes d'entrée au plus entre leur arrivée et la lecture de leur réponse.
pub const MAX_PENDING_REQUESTS: usize = 256;

/// Une ligne telle que [`LineReader`](super::LineReader) la rend.
type Line = Result<WriteRequest, Rejection>;

/// La ligne n'est pas prise : [`MAX_PENDING_REQUESTS`] attendent déjà. Elle est rendue.
#[derive(Debug)]
pub struct NoRoom(pub Box<Line>);

#[derive(Debug, Default)]
struct State {
    /// Demandes pas encore données au nœud.
    requests: VecDeque<WriteRequest>,
    /// Données au nœud, sans réponse, dans l'ordre.
    handed: Vec<(RequestId, LocalWrite)>,
    /// Publications du pas en cours, la dernière de chaque nom : leur priorité et leur auteur ne
    /// se lisent au journal qu'une fois le nœud libre.
    fresh: BTreeMap<EntityName, Data>,
    output: OutputQueue,
    /// Vrai après le premier pas réussi.
    started: bool,
}

/// L'[`Adapter`] à donner au nœud.
#[derive(Debug, Default)]
pub struct TextAdapter(Arc<Mutex<State>>);

/// Le côté de la boucle : elle y pose les lignes lues, y rend compte de chaque pas et y prend les
/// lignes à écrire.
#[derive(Debug, Clone)]
pub struct TextHandle(Arc<Mutex<State>>);

/// Aucun appel ne panique verrou tenu : un verrou empoisonné reste lisible.
fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TextAdapter {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn handle(&self) -> TextHandle {
        TextHandle(Arc::clone(&self.0))
    }
}

impl Adapter for TextAdapter {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        let mut state = lock(&self.0);
        while let Some(request) = state.requests.pop_front() {
            let payload = if request.entity.class() == DataClass::State {
                set_value(request.content)
            } else {
                Ok(request.content)
            };
            match payload {
                Ok(payload) => {
                    let write = LocalWrite {
                        entity: request.entity,
                        priority: request.priority,
                        payload,
                    };
                    state.handed.push((request.id, write.clone()));
                    return Some(write);
                }
                // Un tableau plat s'encode toujours ; la demande a tout de même sa réponse.
                Err(error) => state.output.answer(Reply::Refused {
                    id: request.id,
                    reason: Refusal::Internal,
                    message: error.to_string(),
                }),
            }
        }
        None
    }

    fn publish(&mut self, update: EntityUpdate) {
        let mut state = lock(&self.0);
        let data = Data {
            entity: update.entity.clone(),
            hlc: update.hlc,
            origin: None,
            replay: !state.started,
            content: update.value,
        };
        state.fresh.insert(update.entity, data);
    }
}

/// Le contenu d'une opération `state` à valeur simple : le tableau canonique `[0, octets]`,
/// « poser la valeur » (`docs/FORMAT.md` §9, « Contenu d'une opération `state` hors registre »).
fn set_value(bytes: Vec<u8>) -> Result<Vec<u8>, CodecError> {
    Value::Array(vec![Value::Unsigned(0), Value::Bytes(bytes)]).encode()
}

impl TextHandle {
    /// Faux tant que [`MAX_PENDING_REQUESTS`] lignes attendent que leur réponse soit retirée :
    /// l'hôte cesse alors de lire son entrée.
    #[must_use]
    pub fn has_room(&self) -> bool {
        lock(&self.0).has_room()
    }

    /// Prend une ligne lue. Une ligne sans écriture, ou un nom de la cellule réservée au registre
    /// (refusé `name`, quelle que soit sa classe), reçoit sa réponse tout de suite ; une autre
    /// demande attend que le nœud la prenne.
    ///
    /// # Errors
    ///
    /// [`NoRoom`] si [`has_room`](Self::has_room) est faux.
    pub fn accept(&self, line: Line) -> Result<(), NoRoom> {
        let mut state = lock(&self.0);
        if !state.has_room() {
            return Err(NoRoom(Box::new(line)));
        }
        match line {
            Ok(request) if request.entity.cell() == RESERVED_CELL => {
                state.output.answer(Reply::Refused {
                    id: request.id,
                    reason: Refusal::Name,
                    message: format!("la cellule `{RESERVED_CELL}` est réservée au registre"),
                });
            }
            Ok(request) => state.requests.push_back(request),
            Err(rejection) => state.output.answer(Reply::from(rejection)),
        }
        Ok(())
    }

    /// À appeler après un `step` ou un `shutdown` réussi, avec ses avis : répond à chaque demande
    /// que le nœud a prise. `origin` donne la priorité et l'auteur d'une `obs` publiée
    /// ([`journal_origin`]).
    ///
    /// `written` ne dit pas qu'un voisin a reçu l'écriture.
    pub fn stepped(
        &self,
        notices: &[Notice],
        origin: impl FnMut(&EntityName, Hlc) -> Option<Origin>,
    ) {
        let mut state = lock(&self.0);
        state.settle(notices, origin);
        let handed = std::mem::take(&mut state.handed);
        let mut refused = vec![None; handed.len()];
        // Un avis ne porte pas de numéro. Entre demandes identiques d'un même pas, ce qui change
        // le sort est leur HLC, qui croît : les refus vont aux dernières.
        for notice in notices.iter().rev() {
            let Notice::WriteRejected { write, error } = notice else {
                continue;
            };
            let found = handed
                .iter()
                .zip(&mut refused)
                .rev()
                .find(|((_, given), slot)| slot.is_none() && given == write);
            if let Some((_, slot)) = found {
                *slot = Some(error);
            }
        }
        for ((id, write), error) in handed.into_iter().zip(refused) {
            let reply = match error {
                Some(error) => refused_by_engine(id, error),
                None => Reply::Written {
                    id,
                    // Ce que le nœud valide à la fin du pas ; une autre `obs` attend jusqu'à 30 s.
                    durable: write.entity.class() == DataClass::State
                        || write.priority == Priority::Flash,
                },
            };
            state.output.answer(reply);
        }
        state.started = true;
    }

    /// À appeler après un `step` en erreur qui n'arrête pas le nœud : ce qu'il a publié sort, les
    /// réponses attendent le prochain pas réussi.
    pub fn step_failed(&self, origin: impl FnMut(&EntityName, Hlc) -> Option<Origin>) {
        lock(&self.0).settle(&[], origin);
    }

    /// À appeler avec les avis de `NodeError::Storage` : toute demande sans réponse est refusée
    /// `storage`, y compris une écriture que le nœud a pu garder en partie.
    pub fn halted(
        &self,
        notices: &[Notice],
        origin: impl FnMut(&EntityName, Hlc) -> Option<Origin>,
    ) {
        let mut state = lock(&self.0);
        state.settle(notices, origin);
        let handed = std::mem::take(&mut state.handed);
        let queued = std::mem::take(&mut state.requests);
        let ids = handed
            .into_iter()
            .map(|(id, _)| id)
            .chain(queued.into_iter().map(|request| request.id));
        for id in ids {
            state.output.answer(Reply::Refused {
                id,
                reason: Refusal::Storage,
                message: "stockage en échec, nœud arrêté".to_owned(),
            });
        }
    }

    /// La prochaine ligne à écrire : les réponses d'abord.
    #[must_use]
    pub fn next_line(&self) -> Option<Reply> {
        lock(&self.0).output.next_line()
    }
}

impl State {
    fn has_room(&self) -> bool {
        self.requests.len() + self.handed.len() + self.output.replies_waiting()
            < MAX_PENDING_REQUESTS
    }

    /// Met en file les publications du pas, puis les retraits et les blocages de ses avis.
    fn settle(
        &mut self,
        notices: &[Notice],
        mut origin: impl FnMut(&EntityName, Hlc) -> Option<Origin>,
    ) {
        for (entity, mut data) in std::mem::take(&mut self.fresh) {
            if entity.class() == DataClass::Obs {
                data.origin = origin(&entity, data.hlc);
            }
            self.output.publish(data);
        }
        for notice in notices {
            match notice {
                Notice::Action(Action::Retract(entity)) => self.output.retract(entity.clone()),
                Notice::Action(Action::WriteBlocked { entity, author, .. }) => {
                    self.output.block(entity.clone(), *author);
                }
                _ => {}
            }
        }
    }
}

/// La ligne `refused` d'une écriture que le moteur n'a pas faite.
fn refused_by_engine(id: RequestId, error: &EngineError) -> Reply {
    let reason = match error {
        EngineError::AccessDenied { .. } => Refusal::Access,
        // Une écriture locale ne rend que `TooLarge`.
        EngineError::Frame(_) => Refusal::TooLarge,
        EngineError::UnsupportedClass(_) => Refusal::Class,
        EngineError::Clock(_) => Refusal::Clock,
        EngineError::Store(_) | EngineError::Reconcile(ReconcileError::Store(_)) => {
            Refusal::Storage
        }
        // Des fautes de mx, pas du programme : `Operation`, `Seal`, `Open`, `Journal`,
        // `Mutation`, `Merge`, `Registry`, les autres `Reconcile`, et toute variante ajoutée au moteur.
        _ => Refusal::Internal,
    };
    let message = match reason {
        Refusal::Access => "pas le droit d'écrire ce nom".to_owned(),
        _ => error.to_string(),
    };
    Reply::Refused {
        id,
        reason,
        message,
    }
}

/// La priorité et l'auteur de l'`obs` de `entity` datée `hlc`, lus au journal d'un nœud entre
/// deux pas (`Node::store`).
///
/// `None` si le journal ne la tient plus, parce qu'une plus récente l'a remplacée (elle sera
/// publiée à son tour) ou qu'il ne l'a pas gardée, et aussi s'il ne se lit pas.
pub fn journal_origin<S: Store>(store: &S, entity: &EntityName, hlc: Hlc) -> Option<Origin> {
    let latest = store.latest_obs(entity).ok()??;
    let op = latest.op();
    (op.hlc() == hlc).then(|| Origin {
        priority: op.priority(),
        author: op.author(),
    })
}
