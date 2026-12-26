use alloc::collections::BTreeSet;
use alloc::vec;
use alloc::vec::Vec;

use mx_core::OpId;
use mx_ports::{
    ReconcileError, ReconcileStep, Store, StoreError, SyncDigest, SyncKey, SyncMessage, SyncRange,
};

use crate::config::{effective_budget, WorkLimits};
use crate::fingerprint::fingerprint;
use crate::frame::{Body, Entry, FpLen, Message, Pass, Role, ID_BYTES};
use crate::pos::{range_of, split_points, Pos, MAX_PARTS};

/// Octets du budget que les identifiants d'une liste ne peuvent pas occuper : l'en-tête, une
/// borne, l'en-tête de la liste et l'entrée de reste.
const ID_RESERVE: usize = 80;

/// Bissections qui resserrent la fin d'une étendue une fois son ordre de grandeur trouvé : elles
/// la placent à moins d'un seizième de l'écart entre la première clé et le plus grand HLC.
const EXTENT_REFINEMENTS: u32 = 4;

/// Sondes qui suffisent à trouver un exposant parmi les 65 qui vont de 0 à `u64::BITS`.
const EXPONENT_PROBES: u32 = 7;

/// Place qu'un découpage laisse libre dans la trame, quand il le peut, pour qu'une part assez
/// petite parte en liste au lieu de son empreinte : celle de deux identifiants.
const SPLIT_LIST_ROOM: usize = 2 * ID_BYTES;

/// Nombre d'identifiants qu'une liste d'une trame peut porter : ce qui tient dans le budget hors
/// réserve, et au moins un.
pub(crate) fn id_cap(budget: usize) -> usize {
    (budget.saturating_sub(ID_RESERVE) / ID_BYTES).max(1)
}

/// Nombre d'identifiants qu'une liste écrite porte au plus : [`id_cap`], borné par
/// `max_listed`.
fn list_cap(budget: usize, max_listed: usize) -> usize {
    id_cap(budget).min(max_listed)
}

fn count_of(digest: &SyncDigest) -> usize {
    usize::try_from(digest.count).unwrap_or(usize::MAX)
}

fn sorted_ids(keys: &[SyncKey]) -> Vec<OpId> {
    let mut ids: Vec<OpId> = keys.iter().map(|key| key.id).collect();
    mx_core::sort::sort(&mut ids);
    ids
}

/// Fenêtre d'envoi : deux listes de la capacité de la trame, que le plafond de liste ne réduit pas
/// : quelques trames d'opérations que le lien porte avant la réponse suivante, au lieu de tout ce
/// que le plafond de travail permet de lire. Les listes vides d'un message rendent à envoyer au
/// plus une fenêtre. Une liste non vide est comparée entière si le nombre d'opérations de sa plage,
/// ajouté à celles que le message rend déjà à envoyer, tient dans deux fenêtres, et si le travail
/// restant permet de les lire. Deux fenêtres bornent ce que rend tout message cadencé. Une fenêtre
/// ne compte jamais moins qu'une liste pleine, sans quoi deux pairs se renverraient indéfiniment
/// leurs listes.
#[must_use]
pub fn send_window(budget: usize) -> usize {
    id_cap(effective_budget(budget)).saturating_mul(2)
}

pub(crate) struct Work {
    remaining: usize,
}

impl Work {
    pub(crate) fn new(limits: WorkLimits) -> Self {
        Self {
            remaining: limits.max_units(),
        }
    }

    fn spend(&mut self, units: usize) {
        self.remaining = self.remaining.saturating_sub(units);
    }

    fn exhausted(&self) -> bool {
        self.remaining == 0
    }

    fn affords(&self, units: usize) -> bool {
        units <= self.remaining
    }

    fn remaining(&self) -> usize {
        self.remaining
    }
}

/// Le journal vu à travers une passe : les priorités de la passe, rien d'autre.
pub(crate) struct View<'a> {
    pub(crate) store: &'a dyn Store,
    pub(crate) pass: Pass,
}

impl View<'_> {
    fn digest(&self, range: SyncRange, work: &mut Work) -> Result<SyncDigest, StoreError> {
        let mut total = SyncDigest::EMPTY;
        for priority in self.pass.priorities() {
            total = total.combine(self.store.sync_digest(range, *priority)?);
            work.spend(1);
        }
        Ok(total)
    }

    /// Les `limit` premières clés de la passe strictement après `after`, dans l'ordre.
    pub(crate) fn keys_after(
        &self,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        let mut keys = Vec::new();
        if limit == 0 {
            return Ok(keys);
        }
        for priority in self.pass.priorities() {
            keys.extend(self.store.sync_keys_by_priority(*priority, after, limit)?);
        }
        mx_core::sort::sort(&mut keys);
        keys.truncate(limit);
        Ok(keys)
    }

    fn keys_in(
        &self,
        lower: Pos,
        limit: usize,
        work: &mut Work,
    ) -> Result<Vec<SyncKey>, StoreError> {
        let after = lower.pred().map(Pos::to_key);
        let keys = self.keys_after(after.as_ref(), limit)?;
        work.spend(keys.len());
        Ok(keys)
    }
}

fn mergeable(last: &Body, next: &Body) -> bool {
    match (last, next) {
        (Body::Skip, Body::Skip) => true,
        (Body::Ids(last), Body::Ids(next)) => last.is_empty() && next.is_empty(),
        _ => false,
    }
}

/// Assemble les entrées d'un message sans jamais dépasser le budget, en gardant toujours la
/// place de l'entrée qui clôt le message sur le reste de l'espace.
struct Builder {
    session: u32,
    budget: usize,
    entries: Vec<Entry>,
    entries_len: usize,
    covered: Pos,
    remainder_len: usize,
}

impl Builder {
    fn new(session: u32, budget: usize, fp: FpLen) -> Self {
        let remainder = Entry {
            upper: None,
            body: Body::Fingerprint(vec![0; fp.bytes()]),
        };
        Self {
            session,
            budget,
            entries: Vec::new(),
            entries_len: 0,
            covered: Pos::MIN,
            remainder_len: remainder.encoded_len(),
        }
    }

    fn push(&mut self, entry: Entry) -> bool {
        let merge = self
            .entries
            .last()
            .is_some_and(|last| mergeable(&last.body, &entry.body));
        let (count, entries_len) = if merge {
            let replaced = self.entries.last().map_or(0, Entry::encoded_len);
            (
                self.entries.len(),
                self.entries_len
                    .saturating_sub(replaced)
                    .saturating_add(entry.encoded_len()),
            )
        } else {
            (
                self.entries.len().saturating_add(1),
                self.entries_len.saturating_add(entry.encoded_len()),
            )
        };
        let (count, reserve) = if entry.upper.is_some() {
            (count.saturating_add(1), self.remainder_len)
        } else {
            (count, 0)
        };
        let total = Message::fixed_len(self.session, count)
            .saturating_add(entries_len)
            .saturating_add(reserve);
        if total > self.budget {
            return false;
        }
        self.covered = entry.upper.unwrap_or(self.covered);
        self.entries_len = entries_len;
        if merge {
            self.entries.pop();
        }
        self.entries.push(entry);
        true
    }

    fn holds_only_equal_entries(&self) -> bool {
        self.entries.iter().all(|entry| entry.body == Body::Skip)
    }

    /// Vrai si toutes les `entries`, sans fusion, tiennent à la suite, avec elles l'entrée qui
    /// clôt le message quand la dernière a une borne, et `spare` octets de plus.
    fn fits_all<'a>(&self, entries: impl Iterator<Item = &'a Entry>, spare: usize) -> bool {
        let mut count = self.entries.len();
        let mut len = self.entries_len;
        let mut open = false;
        for entry in entries {
            count = count.saturating_add(1);
            len = len.saturating_add(entry.encoded_len());
            open = entry.upper.is_some();
        }
        if open {
            count = count.saturating_add(1);
            len = len.saturating_add(self.remainder_len);
        }
        Message::fixed_len(self.session, count)
            .saturating_add(len)
            .saturating_add(spare)
            <= self.budget
    }

    fn push_remainder(&mut self, fingerprint: Vec<u8>) {
        let entry = Entry {
            upper: None,
            body: Body::Fingerprint(fingerprint),
        };
        self.entries_len = self.entries_len.saturating_add(entry.encoded_len());
        self.entries.push(entry);
    }

    fn finish(mut self) -> Vec<Entry> {
        if self
            .entries
            .last()
            .is_some_and(|last| last.body == Body::Skip)
        {
            self.entries.pop();
        }
        self.entries
    }
}

enum Flow {
    Open,
    Closed,
}

pub(crate) struct Params {
    pub(crate) session: u32,
    pub(crate) pass: Pass,
    pub(crate) fp: FpLen,
    pub(crate) budget: usize,
    pub(crate) work: WorkLimits,
    /// Borne le nombre d'identifiants d'une liste, en plus du budget.
    pub(crate) max_listed: usize,
    /// Borne le nombre d'opérations qu'un message rend à envoyer : voir [`send_window`].
    pub(crate) paced: bool,
}

pub(crate) struct Outcome {
    pub(crate) entries: Vec<Entry>,
    pub(crate) to_send: Vec<OpId>,
    pub(crate) to_request: Vec<OpId>,
}

struct Responder<'a> {
    view: View<'a>,
    work: Work,
    out: Builder,
    fp: FpLen,
    id_cap: usize,
    send_limit: usize,
    send_left: usize,
    to_send: Vec<OpId>,
    to_request: Vec<OpId>,
}

/// Répond aux plages `incoming` d'un pair depuis le journal seul : aucun état d'un message
/// au suivant, un travail borné par `params.work`, un message borné par `params.budget`.
pub(crate) fn respond(
    store: &dyn Store,
    incoming: &[Entry],
    params: &Params,
) -> Result<Outcome, StoreError> {
    let mut responder = Responder {
        view: View {
            store,
            pass: params.pass,
        },
        work: Work::new(params.work),
        out: Builder::new(params.session, params.budget, params.fp),
        fp: params.fp,
        id_cap: list_cap(params.budget, params.max_listed),
        send_limit: if params.paced {
            send_window(params.budget)
        } else {
            usize::MAX
        },
        send_left: if params.paced {
            send_window(params.budget)
        } else {
            usize::MAX
        },
        to_send: Vec::new(),
        to_request: Vec::new(),
    };
    responder.run(incoming)?;
    Ok(Outcome {
        entries: responder.out.finish(),
        to_send: responder.to_send,
        to_request: responder.to_request,
    })
}

impl Responder<'_> {
    fn run(&mut self, incoming: &[Entry]) -> Result<(), StoreError> {
        let mut lower = Pos::MIN;
        for entry in incoming {
            if self.work.exhausted() {
                return self.close();
            }
            if matches!(self.entry(lower, entry)?, Flow::Closed) {
                return Ok(());
            }
            match entry.upper {
                Some(upper) => lower = upper,
                None => break,
            }
        }
        Ok(())
    }

    fn entry(&mut self, lower: Pos, entry: &Entry) -> Result<Flow, StoreError> {
        let range = range_of(lower, entry.upper);
        match &entry.body {
            Body::Skip | Body::AskParents(_) | Body::Parents(_) => self.settle(entry.upper),
            Body::Fingerprint(theirs) => {
                let digest = self.view.digest(range, &mut self.work)?;
                if fingerprint(&digest).get(..theirs.len()) == Some(theirs.as_slice()) {
                    self.settle(entry.upper)
                } else {
                    self.answer(lower, entry.upper, &digest)
                }
            }
            Body::Ids(theirs) => {
                let digest = self.view.digest(range, &mut self.work)?;
                let mine = count_of(&digest);
                let ceiling = self.send_limit.saturating_mul(2);
                let left = if theirs.is_empty() {
                    self.send_left
                } else {
                    ceiling.saturating_sub(self.to_send.len())
                };
                if mine <= self.work.remaining().min(left) {
                    self.compare(lower, &digest, theirs)?;
                    self.settle(entry.upper)
                } else if theirs.is_empty() {
                    self.drain(lower, entry.upper, &digest)
                } else if mine <= ceiling && !self.to_send.is_empty() {
                    self.close()?;
                    Ok(Flow::Closed)
                } else {
                    self.answer(lower, entry.upper, &digest)
                }
            }
        }
    }

    fn settle(&mut self, upper: Option<Pos>) -> Result<Flow, StoreError> {
        self.push_or_close(Entry {
            upper,
            body: Body::Skip,
        })
    }

    fn push_or_close(&mut self, entry: Entry) -> Result<Flow, StoreError> {
        if self.out.push(entry) {
            Ok(Flow::Open)
        } else {
            self.close()?;
            Ok(Flow::Closed)
        }
    }

    fn compare(
        &mut self,
        lower: Pos,
        digest: &SyncDigest,
        theirs: &[OpId],
    ) -> Result<(), StoreError> {
        let keys = self.view.keys_in(lower, count_of(digest), &mut self.work)?;
        let theirs_set: BTreeSet<OpId> = theirs.iter().copied().collect();
        let mine: BTreeSet<OpId> = keys.iter().map(|key| key.id).collect();
        let before = self.to_send.len();
        self.to_send.extend(
            keys.iter()
                .map(|key| key.id)
                .filter(|id| !theirs_set.contains(id)),
        );
        self.send_left = self
            .send_left
            .saturating_sub(self.to_send.len().saturating_sub(before));
        self.to_request
            .extend(theirs.iter().copied().filter(|id| !mine.contains(id)));
        Ok(())
    }

    /// Plage dont le pair a envoyé une liste vide, et que le travail restant ne permet pas de
    /// lire en entier : rend à envoyer les premières clés que le travail permet, déclare la plage
    /// égale jusqu'à la clé suivante, puis répond pour le reste. Chaque message avance ainsi la
    /// borne d'au moins une clé, même quand le pair a fusionné ses listes vides sur toute la plage.
    fn drain(
        &mut self,
        lower: Pos,
        upper: Option<Pos>,
        digest: &SyncDigest,
    ) -> Result<Flow, StoreError> {
        let window = self.work.remaining().saturating_sub(1).min(self.send_left);
        if window == 0 {
            self.close()?;
            return Ok(Flow::Closed);
        }
        let mut keys = self
            .view
            .keys_in(lower, window.saturating_add(1), &mut self.work)?;
        let Some(next) = keys.pop() else {
            return self.answer(lower, upper, digest);
        };
        let bound = Pos::from_key(&next);
        if matches!(self.settle(Some(bound))?, Flow::Closed) {
            return Ok(Flow::Closed);
        }
        self.to_send.extend(keys.iter().map(|key| key.id));
        self.send_left = self.send_left.saturating_sub(keys.len());
        let rest = self.view.digest(range_of(bound, upper), &mut self.work)?;
        self.answer(bound, upper, &rest)
    }

    /// Répond à une plage où les deux côtés diffèrent, ou que l'on ne peut pas comparer.
    fn answer(
        &mut self,
        lower: Pos,
        upper: Option<Pos>,
        digest: &SyncDigest,
    ) -> Result<Flow, StoreError> {
        let count = count_of(digest);
        if self.listable(count) {
            let keys = self.view.keys_in(lower, count, &mut self.work)?;
            return self.push_list(lower, upper, &keys);
        }
        let (from, to) = match upper {
            Some(upper) => (self.first_position(lower)?, upper),
            None => self.extent(lower)?.unwrap_or((lower, Pos::MAX)),
        };
        let Some(pieces) = self.pieces(from, to, upper) else {
            self.close()?;
            return Ok(Flow::Closed);
        };
        let mut start = lower;
        for (index, piece) in pieces.iter().enumerate() {
            let end = piece.upper;
            if self.work.exhausted() {
                self.close()?;
                return Ok(Flow::Closed);
            }
            let piece = self.view.digest(range_of(start, end), &mut self.work)?;
            let count = count_of(&piece);
            let fingerprint = Entry {
                upper: end,
                body: Body::Fingerprint(self.truncated(&piece)),
            };
            let list = match self.listable(count) {
                true => {
                    let keys = self.view.keys_in(start, count, &mut self.work)?;
                    let entry = Entry {
                        upper: end,
                        body: Body::Ids(sorted_ids(&keys)),
                    };
                    self.out
                        .fits_all(
                            core::iter::once(&entry)
                                .chain(pieces.iter().skip(index.saturating_add(1))),
                            0,
                        )
                        .then_some(entry)
                }
                false => None,
            };
            if matches!(
                self.push_or_close(list.unwrap_or(fingerprint))?,
                Flow::Closed
            ) {
                return Ok(Flow::Closed);
            }
            if let Some(end) = end {
                start = end;
            }
        }
        Ok(Flow::Open)
    }

    /// Les parts d'un découpage de `[from, to)`, la dernière jusqu'à `upper`, chacune avec la
    /// place de son empreinte : le plus grand nombre de parts, [`MAX_PARTS`] au plus, qui tient
    /// dans le budget restant en laissant [`SPLIT_LIST_ROOM`].
    ///
    /// Si aucun nombre ne convient : `None` quand le message porte déjà autre chose que des
    /// « égal », la plage attend alors un message entier. Sinon il faut avancer : le plus grand
    /// nombre qui tient sans cette place, ou à défaut deux parts, dont le message n'écrit que ce
    /// qui tient avant de se clore.
    fn pieces(&self, from: Pos, to: Pos, upper: Option<Pos>) -> Option<Vec<Entry>> {
        let cut = |parts| -> Vec<Entry> {
            split_points(from, to, parts)
                .into_iter()
                .map(Some)
                .chain(core::iter::once(upper))
                .map(|upper| Entry {
                    upper,
                    body: Body::Fingerprint(vec![0; self.fp.bytes()]),
                })
                .collect()
        };
        let largest = |spare| {
            (2..=MAX_PARTS)
                .rev()
                .map(cut)
                .find(|pieces| self.out.fits_all(pieces.iter(), spare))
        };
        largest(SPLIT_LIST_ROOM).or_else(|| {
            self.out
                .holds_only_equal_entries()
                .then(|| largest(0).unwrap_or_else(|| cut(2)))
        })
    }

    /// La position de la première clé à partir de `lower`, d'où partent les coupes d'une plage
    /// bornée : des coupes faites avant elle ne sépareraient rien. `lower` s'il n'y a plus de clé.
    fn first_position(&mut self, lower: Pos) -> Result<Pos, StoreError> {
        let after = lower.pred().map(Pos::to_key);
        let first = self
            .view
            .keys_after(after.as_ref(), 1)?
            .first()
            .map(Pos::from_key);
        self.work.spend(self.view.pass.priorities().len());
        Ok(first.unwrap_or(lower))
    }

    /// Étendue des clés de `[lower, fin)` : la première, et une position qui suit le plus grand
    /// HLC, sans le serrer : elle le dépasse d'au plus un seizième de son écart au HLC de la
    /// première clé. `None` si la plage est vide ou si le plafond de travail est atteint en route.
    ///
    /// Au plus 11 empreintes par priorité de la passe, quels que soient les HLC : 7 pour trouver
    /// la puissance de deux qui dépasse l'écart, puis [`EXTENT_REFINEMENTS`] bissections.
    fn extent(&mut self, lower: Pos) -> Result<Option<(Pos, Pos)>, StoreError> {
        let after = lower.pred().map(Pos::to_key);
        let Some(first) = self.view.keys_after(after.as_ref(), 1)?.first().copied() else {
            return Ok(None);
        };
        self.work.spend(self.view.pass.priorities().len());
        let base = first.hlc.to_raw();
        // Plus petit exposant tel qu'aucune clé n'a un HLC d'au moins `base + 2^exposant`.
        let (mut low, mut high) = (0_u32, u64::BITS);
        for _ in 0..EXPONENT_PROBES {
            if low >= high {
                break;
            }
            let middle = low.midpoint(high);
            let reached = match 1_u64
                .checked_shl(middle)
                .and_then(|by| base.checked_add(by))
            {
                Some(from) => match self.holds_from(from)? {
                    Some(held) => held,
                    None => return Ok(None),
                },
                None => false,
            };
            if reached {
                low = middle.saturating_add(1);
            } else {
                high = middle;
            }
        }
        let span = |exponent: u32| 1_u64.checked_shl(exponent).unwrap_or(u64::MAX);
        let (mut known, mut limit) = match low.checked_sub(1) {
            Some(below) => (
                base.saturating_add(span(below)),
                base.saturating_add(span(low).saturating_sub(1)),
            ),
            None => (base, base),
        };
        for _ in 0..EXTENT_REFINEMENTS {
            if known == limit {
                break;
            }
            let middle = limit.saturating_sub(limit.saturating_sub(known) / 2);
            match self.holds_from(middle)? {
                Some(true) => known = middle,
                Some(false) => limit = middle.saturating_sub(1),
                None => return Ok(None),
            }
        }
        let end = limit
            .checked_add(1)
            .and_then(|hlc| Pos::from_parts(hlc, &[]))
            .unwrap_or(Pos::MAX);
        Ok(Some((Pos::from_key(&first), end)))
    }

    /// Vrai si la passe porte une clé de HLC au moins `hlc` ; `None` si le plafond de travail est
    /// atteint.
    fn holds_from(&mut self, hlc: u64) -> Result<Option<bool>, StoreError> {
        if self.work.exhausted() {
            return Ok(None);
        }
        let Some(start) = Pos::from_parts(hlc, &[]) else {
            return Ok(None);
        };
        let tail = self.view.digest(range_of(start, None), &mut self.work)?;
        Ok(Some(tail.count > 0))
    }

    fn listable(&self, count: usize) -> bool {
        count <= self.id_cap && self.work.affords(count)
    }

    /// Écrit la liste des clés de `[lower, upper)`. Si elle ne tient pas, la coupe à la dernière
    /// clé qui tient et clôt le message sur le reste.
    fn push_list(
        &mut self,
        lower: Pos,
        upper: Option<Pos>,
        keys: &[SyncKey],
    ) -> Result<Flow, StoreError> {
        let whole = Entry {
            upper,
            body: Body::Ids(sorted_ids(keys)),
        };
        if self.out.push(whole) {
            return Ok(Flow::Open);
        }
        for kept in (0..keys.len()).rev() {
            let Some(next) = keys.get(kept).map(Pos::from_key) else {
                continue;
            };
            if next <= lower {
                continue;
            }
            let head = keys.get(..kept).unwrap_or_default();
            let entry = Entry {
                upper: Some(next),
                body: Body::Ids(sorted_ids(head)),
            };
            if self.out.push(entry) {
                break;
            }
        }
        self.close()?;
        Ok(Flow::Closed)
    }

    fn truncated(&self, digest: &SyncDigest) -> Vec<u8> {
        fingerprint(digest)
            .get(..self.fp.bytes())
            .map(<[u8]>::to_vec)
            .unwrap_or_default()
    }

    /// Clôt le message par l'empreinte de tout ce qui suit la dernière borne écrite.
    fn close(&mut self) -> Result<(), StoreError> {
        let rest = range_of(self.out.covered, None);
        let mut spare = Work::new(WorkLimits::UNBOUNDED);
        let digest = self.view.digest(rest, &mut spare)?;
        let fingerprint = self.truncated(&digest);
        self.out.push_remainder(fingerprint);
        Ok(())
    }
}

/// Premier message d'une passe : une seule plage, tout l'espace.
pub(crate) fn opening(
    store: &dyn Store,
    pass: Pass,
    session: u32,
    fp: FpLen,
    budget: usize,
    limits: WorkLimits,
    max_listed: usize,
) -> Result<Message, StoreError> {
    let view = View { store, pass };
    let mut work = Work::new(limits);
    let digest = view.digest(SyncRange::ALL, &mut work)?;
    let count = count_of(&digest);
    let body = if count <= list_cap(budget, max_listed) {
        Body::Ids(sorted_ids(&view.keys_in(Pos::MIN, count, &mut work)?))
    } else {
        Body::Fingerprint(
            fingerprint(&digest)
                .get(..fp.bytes())
                .map(<[u8]>::to_vec)
                .unwrap_or_default(),
        )
    };
    Ok(Message {
        session,
        role: Role::Initiator,
        pass,
        fp,
        to_adopter: false,
        entries: vec![Entry { upper: None, body }],
    })
}

/// Répond à un message de l'initiateur : le répondeur sans état, commun aux deux
/// réconciliateurs.
pub(crate) fn answer_initiator(
    store: &dyn Store,
    message: &Message,
    budget: usize,
    limits: WorkLimits,
    max_listed: usize,
    paced: bool,
) -> Result<ReconcileStep, ReconcileError> {
    let params = Params {
        session: message.session,
        pass: message.pass,
        fp: message.fp,
        budget,
        work: limits,
        max_listed,
        paced,
    };
    let outcome = respond(store, &message.entries, &params).map_err(ReconcileError::Store)?;
    let reply = Message {
        session: message.session,
        role: Role::Responder,
        pass: message.pass,
        fp: message.fp,
        to_adopter: false,
        entries: outcome.entries,
    };
    Ok(ReconcileStep {
        reply: Some(SyncMessage {
            bytes: reply.encode(),
        }),
        to_send: outcome.to_send,
        to_request: outcome.to_request,
    })
}

#[cfg(test)]
mod tests {
    use mx_core::{
        Attestation, EntityName, Hlc, Operation, Priority, PublicKey, Signature, VerifiedOp,
    };
    use mx_ports::Store;
    use mx_store_mem::MemStore;

    use super::*;

    fn store_with(keys: &[(u64, u8, Priority)]) -> MemStore {
        let mut store = MemStore::new();
        let entity: EntityName = "/t1/c1/state/track/a".parse().expect("nom valide");
        for (hlc, id, priority) in keys {
            let op = Operation::new(
                entity.clone(),
                alloc::vec![],
                Hlc::from_raw(*hlc),
                PublicKey([9; 32]),
                *priority,
                alloc::vec![],
            )
            .expect("opération valide");
            let verified = VerifiedOp::assume_verified(
                OpId([*id; 32]),
                op,
                Attestation::Unit(Signature([0; 64])),
            );
            store.insert(verified).expect("insertion");
        }
        store
    }

    fn long_bound(hlc: u64) -> Pos {
        Pos::from_parts(hlc, &[1; 32]).expect("préfixe canonique")
    }

    fn params(budget: usize) -> Params {
        Params {
            session: 0,
            pass: Pass::Flash,
            fp: FpLen::Long,
            budget,
            work: WorkLimits::DEFAULT,
            max_listed: usize::MAX,
            paced: true,
        }
    }

    fn skip(upper: Pos) -> Entry {
        Entry {
            upper: Some(upper),
            body: Body::Skip,
        }
    }

    fn wrong_fingerprint(upper: Option<Pos>) -> Entry {
        Entry {
            upper,
            body: Body::Fingerprint(alloc::vec![0; 16]),
        }
    }

    #[test]
    fn a_list_holds_what_the_budget_leaves_after_the_reserve_and_at_least_one_identifier() {
        assert_eq!(id_cap(0), 1);
        assert_eq!(id_cap(80), 1);
        assert_eq!(id_cap(113), 1);
        assert_eq!(id_cap(147), 1);
        assert_eq!(id_cap(148), 2);
        assert_eq!(id_cap(160), 2);
        assert_eq!(id_cap(200), 3);
        assert_eq!(id_cap(1_200), 32);
    }

    #[test]
    fn the_work_counter_affords_exactly_what_remains() {
        let mut work = Work::new(WorkLimits::new(300));
        assert!(work.affords(300));
        assert!(!work.affords(301));
        assert!(!work.exhausted());
        work.spend(299);
        assert!(work.affords(1));
        assert!(!work.affords(2));
        assert!(!work.exhausted());
        work.spend(1);
        assert!(work.exhausted());
        work.spend(5);
        assert!(work.exhausted());
        assert!(work.affords(0));
    }

    #[test]
    fn the_builder_accepts_an_entry_up_to_the_budget_less_the_closing_entry() {
        let entry = skip(long_bound(7));
        let closing = Entry {
            upper: None,
            body: Body::Fingerprint(alloc::vec![0; 16]),
        };
        let needed = Message::fixed_len(0, 1) + entry.encoded_len() + closing.encoded_len();
        assert!(Builder::new(0, needed, FpLen::Long).push(entry.clone()));
        assert!(!Builder::new(0, needed - 1, FpLen::Long).push(entry));
        let last = Entry {
            upper: None,
            body: Body::Ids(alloc::vec![]),
        };
        let exact = Message::fixed_len(0, 1) + last.encoded_len();
        assert!(Builder::new(0, exact, FpLen::Long).push(last.clone()));
        assert!(!Builder::new(0, exact - 1, FpLen::Long).push(last));
    }

    fn reply_of(session: u32, entries: Vec<Entry>) -> Message {
        Message {
            session,
            role: Role::Responder,
            pass: Pass::Flash,
            fp: FpLen::Long,
            to_adopter: false,
            entries,
        }
    }

    #[test]
    fn a_message_closed_by_the_remainder_never_exceeds_the_budget_around_23_and_24_entries() {
        for budget in 300..700 {
            let mut builder = Builder::new(0, budget, FpLen::Long);
            let refused = (1..100).any(|hlc| {
                !builder.push(Entry {
                    upper: Some(Pos::from_parts(hlc, &[]).expect("borne")),
                    body: Body::Fingerprint(alloc::vec![0; 16]),
                })
            });
            assert!(refused, "budget {budget} jamais atteint");
            builder.push_remainder(alloc::vec![0; 16]);
            let message = reply_of(0, builder.finish());
            assert!(
                message.encode().len() <= budget,
                "{} entrées, budget {budget}",
                message.entries.len()
            );
        }
    }

    #[test]
    fn the_builder_merges_equal_runs_and_nothing_else() {
        let mut builder = Builder::new(0, 1_000, FpLen::Long);
        assert!(builder.push(skip(
            Pos::MIN.pred().map_or(long_bound(1), |_| long_bound(1))
        )));
        assert!(builder.push(skip(long_bound(2))));
        assert_eq!(builder.entries, alloc::vec![skip(long_bound(2))]);
        assert_eq!(builder.covered, long_bound(2));
        let empty = |hlc| Entry {
            upper: Some(long_bound(hlc)),
            body: Body::Ids(alloc::vec![]),
        };
        assert!(builder.push(empty(3)));
        assert!(builder.push(empty(4)));
        assert_eq!(builder.entries, alloc::vec![skip(long_bound(2)), empty(4)]);
        let full = Entry {
            upper: Some(long_bound(5)),
            body: Body::Ids(alloc::vec![OpId([1; 32])]),
        };
        assert!(builder.push(full.clone()));
        assert!(builder.push(full.clone().with_upper(long_bound(6))));
        assert_eq!(builder.entries.len(), 4);
        assert!(builder.push(empty(7)));
        assert!(builder.push(skip(long_bound(8))));
        assert_eq!(builder.entries.len(), 6);
        let expected: usize = builder.entries.iter().map(Entry::encoded_len).sum();
        assert_eq!(builder.entries_len, expected);
    }

    trait WithUpper {
        fn with_upper(self, upper: Pos) -> Self;
    }

    impl WithUpper for Entry {
        fn with_upper(mut self, upper: Pos) -> Self {
            self.upper = Some(upper);
            self
        }
    }

    #[test]
    fn the_builder_drops_one_trailing_equal_entry_only() {
        let mut builder = Builder::new(0, 1_000, FpLen::Long);
        assert!(builder.push(Entry {
            upper: Some(long_bound(1)),
            body: Body::Ids(alloc::vec![]),
        }));
        assert!(builder.push(skip(long_bound(2))));
        assert_eq!(builder.finish().len(), 1);
        let mut builder = Builder::new(0, 1_000, FpLen::Long);
        assert!(builder.push(skip(long_bound(1))));
        assert!(builder.finish().is_empty());
        let mut builder = Builder::new(0, 1_000, FpLen::Long);
        assert!(builder.push(skip(long_bound(1))));
        builder.push_remainder(alloc::vec![7; 16]);
        assert_eq!(builder.finish().len(), 2);
    }

    #[test]
    fn a_list_that_does_not_fit_is_cut_at_the_last_key_that_does() {
        let store = store_with(&[(100, 0x77, Priority::Flash), (110, 0x78, Priority::Flash)]);
        let incoming = [
            skip(long_bound(10)),
            wrong_fingerprint(Some(long_bound(1_000))),
        ];
        let outcome = respond(&store, &incoming, &params(148)).expect("réponse");
        let cut = Pos::from_key(&SyncKey {
            hlc: Hlc::from_raw(110),
            id: OpId([0x78; 32]),
        });
        assert_eq!(
            outcome.entries,
            alloc::vec![
                skip(long_bound(10)),
                Entry {
                    upper: Some(cut),
                    body: Body::Ids(alloc::vec![OpId([0x77; 32])]),
                },
                Entry {
                    upper: None,
                    body: Body::Fingerprint(
                        fingerprint(
                            &store
                                .sync_digest(range_of(cut, None), Priority::Flash)
                                .expect("empreinte")
                        )
                        .to_vec()
                    ),
                },
            ]
        );
    }

    #[test]
    fn a_list_that_fits_nowhere_leaves_an_empty_list_up_to_its_first_key() {
        let store = store_with(&[(100, 0x77, Priority::Flash)]);
        let incoming = [
            skip(long_bound(10)),
            wrong_fingerprint(Some(long_bound(1_000))),
        ];
        let outcome = respond(&store, &incoming, &params(120)).expect("réponse");
        let first = Pos::from_key(&SyncKey {
            hlc: Hlc::from_raw(100),
            id: OpId([0x77; 32]),
        });
        assert_eq!(outcome.entries.len(), 3);
        assert_eq!(
            outcome.entries.get(1),
            Some(&Entry {
                upper: Some(first),
                body: Body::Ids(alloc::vec![]),
            })
        );
        assert_eq!(outcome.entries.last().map(|entry| entry.upper), Some(None));
    }

    #[test]
    fn a_lists_bound_must_stay_after_the_start_of_its_range() {
        let store = store_with(&[(100, 0x77, Priority::Flash)]);
        let first = Pos::from_key(&SyncKey {
            hlc: Hlc::from_raw(100),
            id: OpId([0x77; 32]),
        });
        let incoming = [skip(first), wrong_fingerprint(Some(long_bound(1_000)))];
        let outcome = respond(&store, &incoming, &params(100)).expect("réponse");
        let mut previous = Pos::MIN;
        for entry in &outcome.entries {
            if let Some(upper) = entry.upper {
                assert!(upper > previous);
                previous = upper;
            }
        }
    }

    #[test]
    fn the_extent_of_a_range_runs_from_its_first_key_to_a_sixteenth_past_its_last_hlc() {
        let store = store_with(&[
            (100, 1, Priority::Flash),
            (4_000_000_000_000, 2, Priority::Flash),
            (4_000_000_000_000, 3, Priority::Flash),
            (u64::MAX - 1, 4, Priority::Immediate),
        ]);
        let mut responder = Responder {
            view: View {
                store: &store,
                pass: Pass::Flash,
            },
            work: Work::new(WorkLimits::DEFAULT),
            out: Builder::new(0, 1_000, FpLen::Long),
            fp: FpLen::Long,
            id_cap: 1,
            send_limit: 8,
            send_left: 8,
            to_send: alloc::vec![],
            to_request: alloc::vec![],
        };
        let first = Pos::from_key(&SyncKey {
            hlc: Hlc::from_raw(100),
            id: OpId([1; 32]),
        });
        let last = 4_000_000_000_000_u64;
        let ends_after_last = |found: (Pos, Pos), from: Pos, from_hlc: u64| {
            let (start, end) = found;
            assert_eq!(start, from);
            assert!(end.hlc() > last, "{end:?}");
            assert!(end.hlc() - 1 <= last + (last - from_hlc) / 16, "{end:?}");
        };
        ends_after_last(
            responder
                .extent(Pos::MIN)
                .expect("lecture")
                .expect("étendue"),
            first,
            100,
        );
        let after_first = Pos::from_key(&SyncKey {
            hlc: Hlc::from_raw(101),
            id: OpId([0; 32]),
        });
        let second = Pos::from_key(&SyncKey {
            hlc: Hlc::from_raw(last),
            id: OpId([2; 32]),
        });
        // Une seule valeur d'HLC après la première clé : la fin est exacte.
        let end = Pos::from_parts(last + 1, &[]).expect("borne");
        assert_eq!(responder.extent(after_first), Ok(Some((second, end))));
        let beyond = Pos::from_parts(4_000_000_000_001, &[]).expect("borne");
        assert_eq!(responder.extent(beyond), Ok(None));
        responder.work = Work::new(WorkLimits::new(256));
        responder.work.spend(256);
        assert_eq!(responder.extent(Pos::MIN), Ok(None));
    }

    #[test]
    fn the_extent_of_the_last_possible_hlc_ends_at_the_end_of_the_space() {
        let store = store_with(&[(u64::MAX, 1, Priority::Flash)]);
        let mut responder = Responder {
            view: View {
                store: &store,
                pass: Pass::Flash,
            },
            work: Work::new(WorkLimits::DEFAULT),
            out: Builder::new(0, 1_000, FpLen::Long),
            fp: FpLen::Long,
            id_cap: 1,
            send_limit: 8,
            send_left: 8,
            to_send: alloc::vec![],
            to_request: alloc::vec![],
        };
        let Ok(Some((_, end))) = responder.extent(Pos::MIN) else {
            panic!("une étendue");
        };
        assert_eq!(end, Pos::MAX);
    }

    /// Un HLC courant, que CBOR écrit sur 9 octets.
    const NOW: u64 = 1_700_000_000_000;

    fn many_flash_keys() -> MemStore {
        store_with(
            &(1..=200)
                .map(|index| (NOW + u64::from(index) * 10, index, Priority::Flash))
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn a_split_without_the_spare_room_still_takes_all_the_parts_that_fit() {
        let incoming = [skip(long_bound(NOW)), wrong_fingerprint(None)];
        let outcome = respond(&many_flash_keys(), &incoming, &params(160)).expect("réponse");
        // l'entrée égale, puis quatre parts : avec la place en plus, pas même deux n'y tiendraient
        assert_eq!(outcome.entries.len(), 5);
        assert_eq!(outcome.entries.last().map(|entry| entry.upper), Some(None));
    }

    #[test]
    fn a_split_that_does_not_fit_at_all_still_advances_by_what_fits() {
        let incoming = [
            skip(long_bound(NOW)),
            wrong_fingerprint(Some(long_bound(NOW + 5_000))),
        ];
        let outcome = respond(&many_flash_keys(), &incoming, &params(160)).expect("réponse");
        assert_eq!(outcome.entries.len(), 3, "{:?}", outcome.entries);
        assert!(
            outcome
                .entries
                .get(1)
                .is_some_and(|part| part.upper > Some(long_bound(NOW))
                    && part.upper < Some(long_bound(NOW + 5_000))),
            "{:?}",
            outcome.entries
        );
    }

    #[test]
    fn a_split_short_of_room_waits_when_the_message_already_asks_something() {
        let incoming = [
            wrong_fingerprint(Some(long_bound(NOW))),
            wrong_fingerprint(None),
        ];
        let outcome = respond(&many_flash_keys(), &incoming, &params(160)).expect("réponse");
        // la première plage, vide ici, reçoit sa liste ; la seconde attend le message suivant
        assert_eq!(outcome.entries.len(), 2, "{:?}", outcome.entries);
        assert_eq!(
            outcome.entries.first().map(|entry| &entry.body),
            Some(&Body::Ids(alloc::vec![]))
        );
        assert_eq!(outcome.entries.last().map(|entry| entry.upper), Some(None));
    }

    #[test]
    fn a_bounded_range_is_cut_from_its_first_key_not_from_its_lower_bound() {
        let keys: Vec<(u64, u8, Priority)> = (1..=40)
            .map(|index| (NOW + u64::from(index), index, Priority::Flash))
            .collect();
        let store = store_with(&keys);
        let incoming = [wrong_fingerprint(Some(long_bound(NOW + 1_000)))];
        let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
        let first_cut = outcome
            .entries
            .first()
            .and_then(|entry| entry.upper)
            .map(|upper| upper.hlc());
        // quatre parts de [première clé, borne haute) : la première coupe suit les clés, au lieu
        // de tomber au quart de l'espace qui précède la première
        assert!(
            first_cut.is_some_and(|hlc| (NOW..NOW + 1_000).contains(&hlc)),
            "{first_cut:?}"
        );
    }

    #[test]
    fn finding_the_extent_costs_at_most_the_stated_work_however_far_the_last_clock_is() {
        for far in [1_001, 1_000_000, 1_700_000_000_000, u64::MAX - 1, u64::MAX] {
            let store = store_with(&[(1_000, 1, Priority::Immediate), (far, 2, Priority::Routine)]);
            let mut responder = Responder {
                view: View {
                    store: &store,
                    pass: Pass::Rest,
                },
                work: Work::new(WorkLimits::DEFAULT),
                out: Builder::new(0, 1_000, FpLen::Long),
                fp: FpLen::Long,
                id_cap: 1,
                send_limit: 8,
                send_left: 8,
                to_send: alloc::vec![],
                to_request: alloc::vec![],
            };
            let (_, end) = responder
                .extent(Pos::MIN)
                .expect("lecture")
                .expect("une étendue");
            let spent = WorkLimits::DEFAULT.max_units() - responder.work.remaining();
            // une recherche de la première clé et au plus 11 empreintes, sur deux priorités
            assert!(spent <= 24, "{far} : {spent} unités");
            assert!(end == Pos::MAX || end.hlc() > far, "{far} : {end:?}");
            assert!(
                end.hlc() - 1 <= far.saturating_add((far - 1_000) / 16),
                "{far} : {end:?}"
            );
        }
    }

    #[test]
    fn a_wide_unbounded_range_is_cut_where_the_keys_are() {
        let keys: Vec<(u64, u8, Priority)> = (1..=40)
            .map(|index| (1_000 + u64::from(index) * 10, index, Priority::Flash))
            .collect();
        let store = store_with(&keys);
        let incoming = [wrong_fingerprint(None)];
        let outcome = respond(&store, &incoming, &params(1_200)).expect("réponse");
        let uppers: Vec<u64> = outcome
            .entries
            .iter()
            .filter_map(|entry| entry.upper.map(|upper| upper.hlc()))
            .collect();
        assert_eq!(uppers.get(..3), Some(&[1_035, 1_060, 1_085][..]));
        assert!(
            uppers.windows(2).all(|pair| pair[0] < pair[1]),
            "{uppers:?}"
        );
        assert!(
            uppers.iter().all(|hlc| (1_010..=1_425).contains(hlc)),
            "{uppers:?}"
        );
        assert!(outcome.to_send.is_empty() && outcome.to_request.is_empty());
        let counts: usize = outcome
            .entries
            .iter()
            .map(|entry| match &entry.body {
                Body::Ids(ids) => ids.len(),
                _ => 0,
            })
            .sum();
        assert!(counts > 0);
    }

    #[test]
    fn a_list_the_responder_cannot_afford_to_compare_is_answered_by_splitting() {
        let keys: Vec<(u64, u8, Priority)> = (1..=40)
            .map(|index| (1_000 + u64::from(index) * 10, index, Priority::Flash))
            .collect();
        let store = store_with(&keys);
        let mut work = Work::new(WorkLimits::new(256));
        work.spend(250);
        let mut responder = Responder {
            view: View {
                store: &store,
                pass: Pass::Flash,
            },
            work,
            out: Builder::new(0, 1_200, FpLen::Long),
            fp: FpLen::Long,
            id_cap: 32,
            send_limit: 32,
            send_left: 32,
            to_send: alloc::vec![],
            to_request: alloc::vec![],
        };
        let entry = Entry {
            upper: None,
            body: Body::Ids(alloc::vec![OpId([200; 32])]),
        };
        let flow = responder.entry(Pos::MIN, &entry).expect("réponse");
        assert!(matches!(flow, Flow::Closed));
        assert!(responder.to_send.is_empty());
        assert!(responder.to_request.is_empty());
    }

    fn flash_keys(count: u8) -> MemStore {
        store_with(
            &(0..count)
                .map(|i| (10 + u64::from(i), i + 1, Priority::Flash))
                .collect::<Vec<_>>(),
        )
    }

    fn id_run(from: u8, to: u8) -> Vec<OpId> {
        (from..=to).map(|byte| OpId([byte; 32])).collect()
    }

    #[test]
    fn a_message_hands_back_at_most_two_full_lists_to_send() {
        assert_eq!(send_window(0), 4);
        assert_eq!(send_window(160), 4);
        assert_eq!(send_window(200), 6);
        assert_eq!(send_window(1_200), 64);
    }

    #[test]
    fn an_empty_list_over_a_range_too_large_to_send_hands_back_the_first_keys_and_settles_them() {
        let store = flash_keys(100);
        let incoming = [Entry {
            upper: None,
            body: Body::Ids(alloc::vec![]),
        }];
        let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
        assert_eq!(outcome.to_send, id_run(1, 6));
        assert!(outcome.to_request.is_empty());
        let bound = Pos::from_parts(16, &[7; 32]).expect("borne");
        assert_eq!(outcome.entries.first(), Some(&skip(bound)));
        assert!(outcome.entries.len() > 1, "puis la réponse pour le reste");
    }

    #[test]
    fn an_empty_list_over_a_small_range_is_compared_whole() {
        let store = flash_keys(6);
        let incoming = [Entry {
            upper: None,
            body: Body::Ids(alloc::vec![]),
        }];
        let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
        assert_eq!(outcome.to_send, id_run(1, 6));
        assert!(outcome.entries.is_empty());
    }

    fn non_empty_list(upper: Option<u64>) -> Entry {
        Entry {
            upper: upper.map(|hlc| Pos::from_parts(hlc, &[]).expect("borne")),
            body: Body::Ids(alloc::vec![OpId([250; 32])]),
        }
    }

    #[test]
    fn a_non_empty_list_is_compared_whole_up_to_two_windows() {
        for count in 7..=12 {
            let store = flash_keys(count);
            let outcome = respond(&store, &[non_empty_list(None)], &params(200)).expect("réponse");
            assert_eq!(outcome.to_send, id_run(1, count));
            assert_eq!(outcome.to_request, alloc::vec![OpId([250; 32])]);
            assert!(outcome.entries.is_empty());
        }
    }

    #[test]
    fn a_non_empty_list_above_two_windows_is_answered_without_sending() {
        let store = flash_keys(13);
        let outcome = respond(&store, &[non_empty_list(None)], &params(200)).expect("réponse");
        assert!(outcome.to_send.is_empty());
        assert!(outcome.to_request.is_empty());
        assert!(outcome.entries.len() > 1);
    }

    #[test]
    fn the_lists_of_one_message_never_hand_back_more_than_two_windows_together() {
        let store = flash_keys(24);
        let incoming = [
            non_empty_list(Some(16)),
            non_empty_list(Some(22)),
            non_empty_list(Some(28)),
            non_empty_list(None),
        ];
        let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
        assert_eq!(outcome.to_send, id_run(1, 12));
        assert!(matches!(
            outcome.entries.last(),
            Some(Entry {
                upper: None,
                body: Body::Fingerprint(_),
            })
        ));
        assert_eq!(outcome.entries.len(), 2);
    }

    #[test]
    fn an_empty_list_after_more_than_one_window_of_sends_closes_the_message() {
        let store = flash_keys(16);
        let incoming = [
            non_empty_list(Some(20)),
            Entry {
                upper: None,
                body: Body::Ids(alloc::vec![]),
            },
        ];
        let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
        assert_eq!(outcome.to_send, id_run(1, 10));
        assert_eq!(outcome.entries.len(), 2);
    }

    #[test]
    fn a_list_fitting_a_fresh_message_but_not_this_one_closes_it() {
        for count in [13, 14] {
            let store = flash_keys(count);
            let incoming = [
                Entry {
                    upper: Some(Pos::from_parts(12, &[]).expect("borne")),
                    body: Body::Ids(alloc::vec![]),
                },
                non_empty_list(None),
            ];
            let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
            assert_eq!(outcome.to_send, id_run(1, 2));
            assert!(outcome.to_request.is_empty());
            assert_eq!(outcome.entries.len(), 2);
        }
    }

    #[test]
    fn a_list_above_two_windows_is_answered_even_after_some_sends() {
        let store = flash_keys(15);
        let incoming = [
            Entry {
                upper: Some(Pos::from_parts(12, &[]).expect("borne")),
                body: Body::Ids(alloc::vec![]),
            },
            non_empty_list(None),
        ];
        let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
        assert_eq!(outcome.to_send, id_run(1, 2));
        assert!(outcome.entries.len() > 2);
    }

    #[test]
    fn an_unpaced_non_empty_list_is_still_compared_whole() {
        let store = flash_keys(100);
        let incoming = [Entry {
            upper: None,
            body: Body::Ids(alloc::vec![OpId([250; 32])]),
        }];
        let unpaced = Params {
            paced: false,
            ..params(200)
        };
        let outcome = respond(&store, &incoming, &unpaced).expect("réponse");
        assert_eq!(outcome.to_send, id_run(1, 100));
        assert_eq!(outcome.to_request, alloc::vec![OpId([250; 32])]);
    }

    #[test]
    fn what_a_comparison_hands_back_is_taken_from_the_window_of_the_message() {
        let store = flash_keys(20);
        let incoming = [
            Entry {
                upper: Some(Pos::from_parts(13, &[]).expect("borne")),
                body: Body::Ids(alloc::vec![OpId([250; 32])]),
            },
            Entry {
                upper: None,
                body: Body::Ids(alloc::vec![]),
            },
        ];
        let outcome = respond(&store, &incoming, &params(200)).expect("réponse");
        assert_eq!(
            outcome.to_send.len(),
            6,
            "trois par la comparaison, trois par le reste"
        );
        assert_eq!(outcome.to_send, id_run(1, 6));
    }

    #[test]
    fn a_non_empty_list_within_fresh_window_but_above_remaining_work_answers_instead_of_closing() {
        let store = flash_keys(40);
        let mut work = Work::new(WorkLimits::new(256));
        work.spend(256 - 35);
        let mut responder = Responder {
            view: View {
                store: &store,
                pass: Pass::Flash,
            },
            work,
            out: Builder::new(0, 1_200, FpLen::Long),
            fp: FpLen::Long,
            id_cap: 0,
            send_limit: 64,
            send_left: 64,
            to_send: alloc::vec![],
            to_request: alloc::vec![],
        };
        let entry = Entry {
            upper: Some(Pos::from_parts(100, &[]).expect("borne")),
            body: Body::Ids(alloc::vec![OpId([250; 32])]),
        };
        let flow = responder.entry(Pos::MIN, &entry).expect("réponse");
        assert!(matches!(flow, Flow::Open));
        assert!(responder.to_send.is_empty());
        let entries = responder.out.finish();
        assert!(
            entries.len() >= 2,
            "repli answer attendu (découpage en plages/empreintes), obtenu {entries:?}"
        );
    }

    #[test]
    fn an_entry_that_finds_no_work_left_for_its_window_closes_the_message() {
        let store = flash_keys(100);
        let mut work = Work::new(WorkLimits::new(256));
        work.spend(255);
        let mut responder = Responder {
            view: View {
                store: &store,
                pass: Pass::Flash,
            },
            work,
            out: Builder::new(0, 1_200, FpLen::Long),
            fp: FpLen::Long,
            id_cap: 32,
            send_limit: 64,
            send_left: 64,
            to_send: alloc::vec![],
            to_request: alloc::vec![],
        };
        let entry = Entry {
            upper: None,
            body: Body::Ids(alloc::vec![]),
        };
        let flow = responder.entry(Pos::MIN, &entry).expect("réponse");
        assert!(matches!(flow, Flow::Closed));
        assert!(responder.to_send.is_empty());
    }

    #[test]
    fn comparing_two_lists_yields_what_each_side_lacks() {
        let store = store_with(&[
            (10, 1, Priority::Flash),
            (20, 2, Priority::Flash),
            (30, 3, Priority::Flash),
        ]);
        let incoming = [Entry {
            upper: None,
            body: Body::Ids(alloc::vec![OpId([2; 32]), OpId([9; 32])]),
        }];
        let outcome = respond(&store, &incoming, &params(1_200)).expect("réponse");
        assert_eq!(outcome.to_send, alloc::vec![OpId([1; 32]), OpId([3; 32])]);
        assert_eq!(outcome.to_request, alloc::vec![OpId([9; 32])]);
        assert!(outcome.entries.is_empty());
    }

    #[test]
    fn a_range_is_compared_only_inside_its_bounds() {
        let store = store_with(&[
            (10, 1, Priority::Flash),
            (20, 2, Priority::Flash),
            (30, 3, Priority::Flash),
        ]);
        let incoming = [
            skip(Pos::from_parts(20, &[]).expect("borne")),
            Entry {
                upper: Some(Pos::from_parts(30, &[]).expect("borne")),
                body: Body::Ids(alloc::vec![]),
            },
        ];
        let outcome = respond(&store, &incoming, &params(1_200)).expect("réponse");
        assert_eq!(outcome.to_send, alloc::vec![OpId([2; 32])]);
    }

    /// Les questions alternent « égal » et liste vide : les réponses ne fusionnent pas, et à
    /// mesure que le budget croît le message passe les seuils CBOR de 23/24 et 255/256 entrées.
    #[test]
    fn a_reply_never_exceeds_its_budget_whatever_its_length_and_session() {
        let store = store_with(&[]);
        let equal = Body::Fingerprint(fingerprint(&SyncDigest::EMPTY).to_vec());
        let incoming: Vec<Entry> = (1..=264)
            .map(|hlc| Entry {
                upper: Some(Pos::from_parts(hlc, &[]).expect("borne")),
                body: if hlc % 2 == 0 {
                    equal.clone()
                } else {
                    Body::Fingerprint(alloc::vec![0xff; 16])
                },
            })
            .collect();
        for session in [0_u32, 23, 24, 255, 256, 65_535, 65_536] {
            for budget in (160..300).chain(1_400..1_700) {
                let params = Params {
                    session,
                    ..params(budget)
                };
                let outcome = respond(&store, &incoming, &params).expect("réponse");
                let reply = reply_of(session, outcome.entries);
                assert!(
                    reply.encode().len() <= budget,
                    "{} entrées, session {session}, budget {budget}",
                    reply.entries.len()
                );
            }
        }
    }
}
