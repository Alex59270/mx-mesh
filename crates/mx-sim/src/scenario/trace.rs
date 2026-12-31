//! Trace d'observation : le format NDJSON, version 1, qu'écrit [`Scenario::run_traced`].
//!
//! Un objet JSON par ligne, en UTF-8, chaque ligne terminée par `\n`. Même scénario et même
//! graine donnent les mêmes octets. `type` dit la nature de la ligne et vient en premier ; les
//! autres champs suivent dans l'ordre des tableaux ci-dessous.
//!
//! # Ordre
//!
//! `header`, puis les événements dans l'ordre où ils se produisent (`t_ms` ne décroît jamais),
//! puis `result`. Une trace sans `result` est tronquée. Les premiers événements sont une ligne
//! `journal` à `t_ms` 0 par nœud. Une ligne `cut`, `restore` ou `write` précède ce qu'elle
//! provoque ; les lignes `journal` suivent les lignes de l'appel au moteur qui a changé les
//! journaux.
//!
//! # Désignations et unités
//!
//! `node` est le rang (à partir de 0) du nœud dans `header.nodes`, `link` celui du lien dans
//! `header.links`. `dir` vaut `forward` pour une trame qui va du nœud `a` du lien vers son nœud
//! `b`, `backward` dans l'autre sens. `t_ms` : millisecondes virtuelles depuis le début du
//! scénario. `len` : octets de la trame. `op` et `author` : 64 chiffres hexadécimaux (identifiant
//! d'opération, clé publique). `hlc` : valeur brute de l'HLC (millisecondes Unix sur 48 bits,
//! compteur sur 16 bits), en chaîne décimale. `seed` est un entier non signé de 64 bits, qu'un
//! lecteur à flottants peut arrondir au-delà de 2^53.
//!
//! # En-tête et résultat
//!
//! | `type` | champs |
//! |---|---|
//! | `header` | `format_version` (1), `mode` (`détaillé`), `scenario`, `seed`, `duration_ms`, `nodes` (noms), `links` |
//! | `result` | `reunion_ms` ([`Outcome::reunion`](super::Outcome::reunion)), `t_converge_ms` (compté depuis `reunion_ms`, `null` sans accord), `identical_journals`, `identical_states` (tous deux en fin d'exécution) |
//!
//! Un élément de `links` : `name`, `a`, `b` (rangs de nœuds), `latency_ms`, `forward_rate_bps`,
//! `backward_rate_bps` (bits par seconde, `null` si le débit n'est pas limité).
//!
//! # Scénario et journaux
//!
//! | `type` | champs |
//! |---|---|
//! | `cut`, `restore` | `t_ms`, `link` |
//! | `write` | `t_ms`, `node`, `entity`, `priority` (`flash`, `immediate`, `routine`) |
//! | `journal` | `t_ms`, `node`, `held`, `missing` |
//!
//! Une ligne `journal` n'est écrite que si `held` ou `missing` a changé. `held` : opérations du
//! journal du nœud. `missing` : opérations présentes dans le journal d'au moins un autre nœud et
//! absentes du sien. Une `obs` plus récente chasse l'ancienne du journal : `held` peut donc
//! baisser, et l'ancienne compte comme manquante tant qu'un autre nœud la détient.
//!
//! # Trames
//!
//! | `type` | champs | la trame |
//! |---|---|---|
//! | `sent` | `t_ms`, `link`, `dir`, `len` | est acceptée par la liaison |
//! | `lost` | idem | est perdue par le canal, à l'émission |
//! | `dropped` | idem | est refusée par la file de service de la liaison |
//! | `delivered` | idem | est remise au moteur du nœud d'arrivée |
//! | `lost_asleep` | idem | arrive sur un nœud en veille |
//! | `repeated` | `t_ms`, `node`, `len` | d'un voisin est répétée par `node` sur un canal radio |
//!
//! Aucune ligne ne signale une trame encore en vol à une coupure (elle est écartée : un `sent`
//! sans `delivered`), ni une trame émise sur un lien déjà coupé.
//!
//! # Moteur
//!
//! | `type` | champs |
//! |---|---|
//! | `tick` | `t_ms`, `node` |
//! | `published` | `t_ms`, `node`, `entity`, `hlc` |
//! | `retracted` | `t_ms`, `node`, `entity` |
//! | `secured`, `unsecured` | `t_ms`, `node`, `op` |
//! | `equivocation` | `t_ms`, `node`, `author`, `entity_a`, `hlc_a`, `entity_b`, `hlc_b` |
//! | `clock_fault` | `t_ms`, `node`, `fault`, puis les champs de la faute |
//! | `ingested` | `t_ms`, `node`, `outcome`, puis les champs de l'issue |
//!
//! `fault` : `below_floor` (`wall_ms`, `floor_ms` : millisecondes Unix à l'horloge du nœud),
//! `jump` (`deviation_ms`, signé), `local_late` (`offset_ms`), `local_early` (`offset_ms`), ou
//! `unknown` (faute que cette version ne nomme pas).
//!
//! `outcome` : `inserted`, `applied_not_stored`, `already_present`, `kept_aside` (`op`) ;
//! `awaiting_parents`
//! (`op`, `missing` : liste d'identifiants) ; `awaiting_references` (`missing_names`,
//! `missing_authors`, `missing_parents` : des nombres) ; `deferred` ; `refused` (`reason`, texte
//! libre) ; ou `unknown`.

use std::collections::BTreeMap;
use std::io::{self, BufWriter, Write};

use mx_core::{Priority, UnixMillis};
use mx_engine::{ClockFault, Ingestion, LinkId};
use serde::Serialize;

use super::{Run, RunError, Scenario};
use crate::observe::{Mark, Placed};
use crate::{SimLinkId, Simulation, TraceEntry, START};

/// Version du format écrit par [`Scenario::run_traced`].
pub const FORMAT_VERSION: u32 = 1;

/// Trace non produite, ou produite en partie.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TraceError {
    #[error(transparent)]
    Run(#[from] RunError),
    #[error("écriture de la trace : {0}")]
    Write(#[from] io::Error),
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Line<'a> {
    Header {
        format_version: u32,
        mode: &'static str,
        scenario: &'a str,
        seed: u64,
        duration_ms: u64,
        nodes: Vec<&'a str>,
        links: Vec<Link<'a>>,
    },
    Cut {
        t_ms: u64,
        link: usize,
    },
    Restore {
        t_ms: u64,
        link: usize,
    },
    Write {
        t_ms: u64,
        node: usize,
        entity: &'a str,
        priority: &'static str,
    },
    Sent(Frame),
    Lost(Frame),
    Dropped(Frame),
    Delivered(Frame),
    LostAsleep(Frame),
    Repeated {
        t_ms: u64,
        node: usize,
        len: usize,
    },
    Tick {
        t_ms: u64,
        node: usize,
    },
    Published {
        t_ms: u64,
        node: usize,
        entity: &'a str,
        hlc: String,
    },
    Retracted {
        t_ms: u64,
        node: usize,
        entity: &'a str,
    },
    Secured {
        t_ms: u64,
        node: usize,
        op: String,
    },
    Unsecured {
        t_ms: u64,
        node: usize,
        op: String,
    },
    WriteBlocked {
        t_ms: u64,
        node: usize,
        entity: &'a str,
        op: String,
        author: String,
    },
    Equivocation {
        t_ms: u64,
        node: usize,
        author: String,
        entity_a: &'a str,
        hlc_a: String,
        entity_b: &'a str,
        hlc_b: String,
    },
    ClockFault {
        t_ms: u64,
        node: usize,
        #[serde(flatten)]
        fault: Fault,
    },
    Ingested {
        t_ms: u64,
        node: usize,
        #[serde(flatten)]
        outcome: Outcome,
    },
    Journal {
        t_ms: u64,
        node: usize,
        held: usize,
        missing: usize,
    },
    Result {
        reunion_ms: u64,
        t_converge_ms: Option<u64>,
        identical_journals: bool,
        identical_states: bool,
    },
}

#[derive(Serialize)]
struct Frame {
    t_ms: u64,
    link: usize,
    dir: &'static str,
    len: usize,
}

#[derive(Serialize)]
#[serde(tag = "fault", rename_all = "snake_case")]
enum Fault {
    BelowFloor { wall_ms: u64, floor_ms: u64 },
    Jump { deviation_ms: i64 },
    LocalLate { offset_ms: u64 },
    LocalEarly { offset_ms: u64 },
    Unknown,
}

#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum Outcome {
    Inserted {
        op: String,
    },
    AppliedNotStored {
        op: String,
    },
    AlreadyPresent {
        op: String,
    },
    KeptAside {
        op: String,
    },
    AwaitingParents {
        op: String,
        missing: Vec<String>,
    },
    AwaitingReferences {
        missing_names: usize,
        missing_authors: usize,
        missing_parents: usize,
    },
    Deferred,
    Refused {
        reason: String,
    },
    Unknown,
}

/// Lien et côté (`true` : extrémité `a`) de chaque identifiant de lien de chaque nœud.
type Ends = BTreeMap<(usize, LinkId), (usize, bool)>;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fault(fault: ClockFault) -> Fault {
    match fault {
        ClockFault::BelowFloor { wall, floor } => Fault::BelowFloor {
            wall_ms: wall.0,
            floor_ms: floor.0,
        },
        ClockFault::Jump { deviation_ms } => Fault::Jump { deviation_ms },
        ClockFault::LocalLate { offset_ms } => Fault::LocalLate { offset_ms },
        ClockFault::LocalEarly { offset_ms } => Fault::LocalEarly { offset_ms },
        _ => Fault::Unknown,
    }
}

fn outcome(ingestion: &Ingestion) -> Outcome {
    match ingestion {
        Ingestion::Inserted(op) => Outcome::Inserted { op: hex(&op.0) },
        Ingestion::AppliedNotStored(op) => Outcome::AppliedNotStored { op: hex(&op.0) },
        Ingestion::AlreadyPresent(op) => Outcome::AlreadyPresent { op: hex(&op.0) },
        Ingestion::KeptAside(op) => Outcome::KeptAside { op: hex(&op.0) },
        Ingestion::AwaitingParents { id, missing } => Outcome::AwaitingParents {
            op: hex(&id.0),
            missing: missing.iter().map(|op| hex(&op.0)).collect(),
        },
        Ingestion::AwaitingReferences { missing, .. } => Outcome::AwaitingReferences {
            missing_names: missing.names.len(),
            missing_authors: missing.authors.len(),
            missing_parents: missing.parents.len(),
        },
        Ingestion::Deferred => Outcome::Deferred,
        Ingestion::Refused(refusal) => Outcome::Refused {
            reason: refusal.to_string(),
        },
        _ => Outcome::Unknown,
    }
}

/// `None` pour une trame sur un identifiant de lien absent de `ends`.
fn entry_line<'a>(entry: &'a TraceEntry, ends: &Ends) -> Option<Line<'a>> {
    let frame = |at: UnixMillis, node: usize, link: LinkId, len: usize, sender: bool| {
        let &(rank, is_a) = ends.get(&(node, link))?;
        Some(Frame {
            t_ms: elapsed(at),
            link: rank,
            dir: if is_a == sender {
                "forward"
            } else {
                "backward"
            },
            len,
        })
    };
    Some(match entry {
        &TraceEntry::Sent {
            at,
            node,
            link,
            len,
        } => Line::Sent(frame(at, node, link, len, true)?),
        &TraceEntry::Lost {
            at,
            node,
            link,
            len,
        } => Line::Lost(frame(at, node, link, len, true)?),
        &TraceEntry::Dropped {
            at,
            node,
            link,
            len,
        } => Line::Dropped(frame(at, node, link, len, true)?),
        &TraceEntry::Delivered {
            at,
            node,
            link,
            len,
        } => Line::Delivered(frame(at, node, link, len, false)?),
        &TraceEntry::LostAsleep {
            at,
            node,
            link,
            len,
        } => Line::LostAsleep(frame(at, node, link, len, false)?),
        &TraceEntry::Repeated { at, node, len } => Line::Repeated {
            t_ms: elapsed(at),
            node,
            len,
        },
        &TraceEntry::Ticked { at, node } => Line::Tick {
            t_ms: elapsed(at),
            node,
        },
        TraceEntry::Published {
            at,
            node,
            entity,
            hlc,
        } => Line::Published {
            t_ms: elapsed(*at),
            node: *node,
            entity: entity.as_str(),
            hlc: hlc.to_raw().to_string(),
        },
        TraceEntry::Retracted { at, node, entity } => Line::Retracted {
            t_ms: elapsed(*at),
            node: *node,
            entity: entity.as_str(),
        },
        TraceEntry::Secured { at, node, op } => Line::Secured {
            t_ms: elapsed(*at),
            node: *node,
            op: hex(&op.0),
        },
        TraceEntry::Unsecured { at, node, op } => Line::Unsecured {
            t_ms: elapsed(*at),
            node: *node,
            op: hex(&op.0),
        },
        TraceEntry::WriteBlocked {
            at,
            node,
            entity,
            op,
            author,
        } => Line::WriteBlocked {
            t_ms: elapsed(*at),
            node: *node,
            entity: entity.as_str(),
            op: hex(&op.0),
            author: hex(&author.0),
        },
        TraceEntry::Equivocation { at, node, proof } => Line::Equivocation {
            t_ms: elapsed(*at),
            node: *node,
            author: hex(&proof.op_a().author().0),
            entity_a: proof.op_a().id().as_str(),
            hlc_a: proof.op_a().hlc().to_raw().to_string(),
            entity_b: proof.op_b().id().as_str(),
            hlc_b: proof.op_b().hlc().to_raw().to_string(),
        },
        &TraceEntry::ClockFault {
            at,
            node,
            fault: clock,
        } => Line::ClockFault {
            t_ms: elapsed(at),
            node,
            fault: fault(clock),
        },
        TraceEntry::Ingested {
            at,
            node,
            ingestion,
        } => Line::Ingested {
            t_ms: elapsed(*at),
            node: *node,
            outcome: outcome(ingestion),
        },
    })
}

#[derive(Serialize)]
struct Link<'a> {
    name: &'a str,
    a: usize,
    b: usize,
    latency_ms: u64,
    forward_rate_bps: Option<u64>,
    backward_rate_bps: Option<u64>,
}

fn elapsed(at: UnixMillis) -> u64 {
    at.0.saturating_sub(START.0)
}

fn priority_name(priority: Priority) -> &'static str {
    match priority {
        Priority::Flash => "flash",
        Priority::Immediate => "immediate",
        Priority::Routine => "routine",
    }
}

fn marked(placed: &Placed) -> Line<'_> {
    let t_ms = elapsed(placed.at);
    match &placed.mark {
        Mark::Cut { link } => Line::Cut { t_ms, link: *link },
        Mark::Restore { link } => Line::Restore { t_ms, link: *link },
        Mark::Write {
            node,
            entity,
            priority,
        } => Line::Write {
            t_ms,
            node: *node,
            entity: entity.as_str(),
            priority: priority_name(*priority),
        },
        Mark::Journal {
            node,
            held,
            missing,
        } => Line::Journal {
            t_ms,
            node: *node,
            held: *held,
            missing: *missing,
        },
    }
}

fn line(out: &mut impl Write, line: &Line<'_>) -> io::Result<()> {
    serde_json::to_writer(&mut *out, line)?;
    out.write_all(b"\n")
}

impl Scenario {
    /// Les liens sont connectés dans l'ordre du scénario : le rang d'un lien est son
    /// identifiant.
    fn ends(&self, sim: &Simulation) -> Ends {
        let mut ends = Ends::new();
        for (rank, link) in self.links.iter().enumerate() {
            for (node, is_a) in [(link.a, true), (link.b, false)] {
                if let Some(id) = sim.link_of(SimLinkId(rank), node) {
                    ends.insert((node, id), (rank, is_a));
                }
            }
        }
        ends
    }

    fn header(&self, seed: u64) -> Line<'_> {
        Line::Header {
            format_version: FORMAT_VERSION,
            mode: "détaillé",
            scenario: self.name(),
            seed,
            duration_ms: self.duration.0,
            nodes: self.nodes.iter().map(|node| node.name.as_str()).collect(),
            links: self
                .links
                .iter()
                .map(|link| Link {
                    name: link.name.as_str(),
                    a: link.a,
                    b: link.b,
                    latency_ms: link.params.latency.0,
                    forward_rate_bps: link.forward.rate_bps,
                    backward_rate_bps: link.backward.rate_bps,
                })
                .collect(),
        }
    }

    /// Exécute le scénario comme [`Scenario::run`] et écrit sa trace d'observation, au format
    /// décrit par ce module. Rien n'est écrit avant la fin de l'exécution. L'écriture est
    /// tamponnée et vidée avant le retour.
    ///
    /// Comme pour [`Scenario::run`], `Ok` ne dit pas que les nœuds ont convergé.
    ///
    /// # Errors
    ///
    /// [`TraceError::Run`] si l'exécution échoue : rien n'est alors écrit.
    /// [`TraceError::Write`] si `out` refuse une écriture : la trace peut être tronquée.
    pub fn run_traced(&self, seed: u64, out: impl Write) -> Result<Run, TraceError> {
        let mut run = self.execute(seed, true)?;
        let marks = run.simulation.take_marks();
        let mut out = BufWriter::new(out);
        line(&mut out, &self.header(seed))?;
        let ends = self.ends(&run.simulation);
        let entries = run.simulation.trace();
        let mut written = 0;
        for placed in &marks {
            for entry in entries.get(written..placed.after).unwrap_or_default() {
                if let Some(entry) = entry_line(entry, &ends) {
                    line(&mut out, &entry)?;
                }
            }
            written = placed.after;
            line(&mut out, &marked(placed))?;
        }
        for entry in entries.get(written..).unwrap_or_default() {
            if let Some(entry) = entry_line(entry, &ends) {
                line(&mut out, &entry)?;
            }
        }
        let outcome = &run.outcome;
        line(
            &mut out,
            &Line::Result {
                reunion_ms: outcome.reunion.0,
                t_converge_ms: outcome.t_converge.map(|t| t.0),
                identical_journals: outcome.identical_journals,
                identical_states: outcome.identical_states,
            },
        )?;
        out.flush()?;
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use mx_core::{EntityName, EquivocationProof, Hlc, OpId, Operation, UnixMillis};
    use mx_crypto::{envelope_digest, seal_verified, Ed25519Signer};
    use mx_engine::{ClockFault, Ingestion, LinkId, MissingData, Refusal};
    use mx_ports::Signer;
    use proptest::prelude::*;
    use serde_json::{json, Value};

    use super::*;
    use crate::{Direction, SimLinkId, TraceEntry};

    /// Nœud 0 en `a` du lien 4, nœud 1 en `b`.
    fn ends() -> Ends {
        BTreeMap::from([((0, LinkId(2)), (4, true)), ((1, LinkId(3)), (4, false))])
    }

    fn written(entry: &TraceEntry) -> Value {
        let line = entry_line(entry, &ends()).expect("lien connu");
        serde_json::to_value(line).expect("JSON")
    }

    fn at() -> UnixMillis {
        UnixMillis(START.0 + 7)
    }

    #[test]
    fn a_frame_names_its_link_and_the_direction_it_travels() {
        type Build = fn(usize, LinkId) -> TraceEntry;
        let cases: [(&str, bool, Build); 5] = [
            ("sent", true, |node, link| TraceEntry::Sent {
                at: at(),
                node,
                link,
                len: 9,
            }),
            ("lost", true, |node, link| TraceEntry::Lost {
                at: at(),
                node,
                link,
                len: 9,
            }),
            ("dropped", true, |node, link| TraceEntry::Dropped {
                at: at(),
                node,
                link,
                len: 9,
            }),
            ("delivered", false, |node, link| TraceEntry::Delivered {
                at: at(),
                node,
                link,
                len: 9,
            }),
            ("lost_asleep", false, |node, link| TraceEntry::LostAsleep {
                at: at(),
                node,
                link,
                len: 9,
            }),
        ];
        for (kind, by_sender, build) in cases {
            for (node, link, of_a) in [(0, LinkId(2), true), (1, LinkId(3), false)] {
                let dir = if of_a == by_sender {
                    "forward"
                } else {
                    "backward"
                };
                assert_eq!(
                    written(&build(node, link)),
                    json!({"type": kind, "t_ms": 7, "link": 4, "dir": dir, "len": 9})
                );
            }
        }
    }

    fn hex_of(byte: u8) -> String {
        format!("{byte:02x}").repeat(32)
    }

    #[test]
    fn each_engine_event_is_written_with_what_it_carries() {
        let entity: EntityName = "/t1/c42/state/track/r1".parse().expect("nom");
        let op = OpId([0xab; 32]);
        let signer = Ed25519Signer::from_seed([1; 32]);
        let author = signer.public_key();
        let operation = |hlc| {
            Operation::new(
                entity.clone(),
                Vec::<OpId>::new(),
                Hlc::from_raw(hlc),
                author,
                Priority::Routine,
                vec![0],
            )
            .expect("opération")
        };
        let (first, second) = (operation(5), operation(6));
        let attestation = seal_verified(first.clone(), &signer)
            .expect("scellée")
            .1
            .attestation()
            .clone();
        let proof = EquivocationProof::new(first, attestation.clone(), second, attestation);
        let name = "/t1/c42/state/track/r1";
        let cases = [
            (
                TraceEntry::Published {
                    at: at(),
                    node: 1,
                    entity: entity.clone(),
                    hlc: Hlc::from_raw(u64::MAX),
                },
                json!({"type": "published", "t_ms": 7, "node": 1, "entity": name, "hlc": "18446744073709551615"}),
            ),
            (
                TraceEntry::Retracted {
                    at: at(),
                    node: 1,
                    entity: entity.clone(),
                },
                json!({"type": "retracted", "t_ms": 7, "node": 1, "entity": name}),
            ),
            (
                TraceEntry::Secured {
                    at: at(),
                    node: 1,
                    op,
                },
                json!({"type": "secured", "t_ms": 7, "node": 1, "op": hex_of(0xab)}),
            ),
            (
                TraceEntry::Unsecured {
                    at: at(),
                    node: 1,
                    op,
                },
                json!({"type": "unsecured", "t_ms": 7, "node": 1, "op": hex_of(0xab)}),
            ),
            (
                TraceEntry::WriteBlocked {
                    at: at(),
                    node: 1,
                    entity: entity.clone(),
                    op,
                    author,
                },
                json!({"type": "write_blocked", "t_ms": 7, "node": 1, "entity": name,
                       "op": hex_of(0xab),
                       "author": author.0.iter().map(|b| format!("{b:02x}")).collect::<String>()}),
            ),
            (
                TraceEntry::Equivocation {
                    at: at(),
                    node: 1,
                    proof,
                },
                json!({"type": "equivocation", "t_ms": 7, "node": 1,
                       "author": author.0.iter().map(|b| format!("{b:02x}")).collect::<String>(),
                       "entity_a": name, "hlc_a": "5", "entity_b": name, "hlc_b": "6"}),
            ),
            (
                TraceEntry::Ticked { at: at(), node: 1 },
                json!({"type": "tick", "t_ms": 7, "node": 1}),
            ),
            (
                TraceEntry::Repeated {
                    at: at(),
                    node: 1,
                    len: 9,
                },
                json!({"type": "repeated", "t_ms": 7, "node": 1, "len": 9}),
            ),
        ];
        for (entry, expected) in cases {
            assert_eq!(written(&entry), expected);
        }
    }

    #[test]
    fn each_clock_fault_is_written_with_its_values() {
        let cases = [
            (
                ClockFault::BelowFloor {
                    wall: UnixMillis(3),
                    floor: UnixMillis(4),
                },
                json!({"fault": "below_floor", "wall_ms": 3, "floor_ms": 4}),
            ),
            (
                ClockFault::Jump { deviation_ms: -5 },
                json!({"fault": "jump", "deviation_ms": -5}),
            ),
            (
                ClockFault::LocalLate { offset_ms: 6 },
                json!({"fault": "local_late", "offset_ms": 6}),
            ),
            (
                ClockFault::LocalEarly { offset_ms: 8 },
                json!({"fault": "local_early", "offset_ms": 8}),
            ),
        ];
        for (fault, mut expected) in cases {
            for (key, value) in [
                ("type", json!("clock_fault")),
                ("t_ms", json!(7)),
                ("node", json!(1)),
            ] {
                expected[key] = value;
            }
            assert_eq!(
                written(&TraceEntry::ClockFault {
                    at: at(),
                    node: 1,
                    fault
                }),
                expected
            );
        }
    }

    #[test]
    fn each_ingestion_is_written_with_its_outcome() {
        let op = OpId([0x0f; 32]);
        let mut missing = MissingData::default();
        missing.parents.push(mx_core::ParentPrefix([0; 16]));
        let refusal = Refusal::UnsupportedClass(mx_core::DataClass::Order);
        let reason = refusal.to_string();
        let cases = [
            (
                Ingestion::Inserted(op),
                json!({"outcome": "inserted", "op": hex_of(0x0f)}),
            ),
            (
                Ingestion::AppliedNotStored(op),
                json!({"outcome": "applied_not_stored", "op": hex_of(0x0f)}),
            ),
            (
                Ingestion::AlreadyPresent(op),
                json!({"outcome": "already_present", "op": hex_of(0x0f)}),
            ),
            (
                Ingestion::KeptAside(op),
                json!({"outcome": "kept_aside", "op": hex_of(0x0f)}),
            ),
            (
                Ingestion::AwaitingParents {
                    id: op,
                    missing: vec![OpId([1; 32])],
                },
                json!({"outcome": "awaiting_parents", "op": hex_of(0x0f), "missing": [hex_of(1)]}),
            ),
            (
                Ingestion::AwaitingReferences {
                    digest: envelope_digest(b"x"),
                    missing,
                },
                json!({"outcome": "awaiting_references",
                       "missing_names": 0, "missing_authors": 0, "missing_parents": 1}),
            ),
            (Ingestion::Deferred, json!({"outcome": "deferred"})),
            (
                Ingestion::Refused(refusal),
                json!({"outcome": "refused", "reason": reason}),
            ),
        ];
        for (ingestion, mut expected) in cases {
            for (key, value) in [
                ("type", json!("ingested")),
                ("t_ms", json!(7)),
                ("node", json!(1)),
            ] {
                expected[key] = value;
            }
            assert_eq!(
                written(&TraceEntry::Ingested {
                    at: at(),
                    node: 1,
                    ingestion
                }),
                expected
            );
        }
    }

    #[test]
    fn a_failed_run_writes_nothing() {
        let text = include_str!("../../scenarios/reference-3-noeuds.toml")
            .replace("sync_period_ms = 30_000", "frame_budget_o = 20");
        let mut bytes = Vec::new();
        let result = Scenario::parse(&text)
            .expect("lu")
            .run_traced(1, &mut bytes);
        assert!(matches!(result, Err(TraceError::Run(_))));
        assert!(bytes.is_empty());
    }

    #[test]
    fn a_write_error_is_reported() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from(io::ErrorKind::StorageFull))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let scenario =
            Scenario::parse(include_str!("../../scenarios/reference-3-noeuds.toml")).expect("lu");
        assert!(matches!(
            scenario.run_traced(1, Full),
            Err(TraceError::Write(error)) if error.kind() == io::ErrorKind::StorageFull
        ));
    }

    /// Trames et octets de la trace par lien et par sens, comparés aux compteurs du simulateur.
    /// Rend le nombre de trames envoyées, perdues et refusées.
    fn check_frame_sums(text: &str, seed: u64) -> [u64; 3] {
        let scenario = Scenario::parse(text).expect("lu");
        let mut bytes = Vec::new();
        let run = scenario.run_traced(seed, &mut bytes).expect("trace");
        let mut sums: BTreeMap<(u64, String, String), (u64, u64)> = BTreeMap::new();
        for text in std::str::from_utf8(&bytes).expect("UTF-8").lines() {
            let line: Value = serde_json::from_str(text).expect("JSON");
            let kind = line["type"].as_str().expect("type").to_owned();
            if let (Some(link), Some(dir)) = (line["link"].as_u64(), line["dir"].as_str()) {
                let sum = sums.entry((link, dir.to_owned(), kind)).or_default();
                sum.0 += 1;
                sum.1 += line["len"].as_u64().expect("len");
            }
        }
        let mut totals = [0; 3];
        for link in 0..scenario.links.len() {
            for (direction, dir) in [
                (Direction::Forward, "forward"),
                (Direction::Backward, "backward"),
            ] {
                let counts = run
                    .simulation
                    .link_counts(SimLinkId(link), direction)
                    .expect("lien");
                let flows = [
                    ("sent", counts.queued),
                    ("lost", counts.lost),
                    ("dropped", counts.dropped),
                    ("delivered", counts.delivered),
                    ("lost_asleep", counts.lost_asleep),
                ];
                for (index, (kind, flow)) in flows.into_iter().enumerate() {
                    let key = (link as u64, dir.to_owned(), kind.to_owned());
                    let traced = sums.get(&key).copied().unwrap_or_default();
                    assert_eq!(traced, (flow.frames, flow.bytes), "{key:?}");
                    if let Some(total) = totals.get_mut(index) {
                        *total += flow.frames;
                    }
                }
            }
        }
        totals
    }

    #[test]
    fn the_frames_of_each_link_add_up_to_the_link_counts() {
        let [sent, lost, _] =
            check_frame_sums(include_str!("../../scenarios/S2-perte-30pct-burst.toml"), 1);
        assert!(sent > 0 && lost > 0);
        let narrow = include_str!("../../scenarios/S2-perte-30pct-burst.toml")
            .replace("queue_o = 4_096", "queue_o = 250");
        let [_, _, dropped] = check_frame_sums(&narrow, 1);
        assert!(dropped > 0);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(12))]

        #[test]
        fn the_frame_sums_hold_whatever_the_seed_and_the_queue(seed: u64, queue in 200u64..2_000) {
            let text = include_str!("../../scenarios/reference-3-noeuds.toml");
            let text = text.replace("latency_ms = ", &format!(
                "forward = {{ rate_bps = 1000, queue_o = {queue} }}\nlatency_ms = "
            ));
            check_frame_sums(&text, seed);
        }
    }
}
