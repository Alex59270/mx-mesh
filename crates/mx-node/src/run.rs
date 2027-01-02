//! La boucle du nœud : pas, avis, attente, arrêt.

use std::collections::HashMap;
use std::io::Write;
use std::mem::{discriminant, Discriminant};
use std::path::{Path, PathBuf};
use std::time::Duration;

use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::ports::{Adapter, Store, StoreError, Transport, TransportError};
use matrix::{Action, ClockFault, EngineError, HostTime, Node, NodeError, Notice};
use mx_adapter_cot::CotOutput;

use crate::cause::Cause;
use crate::headroom::Headroom;
use crate::hex::encode;
use crate::status::Status;
use crate::Assembled;

/// Attente la plus longue entre deux pas.
pub const STEP_PERIOD: Millis = Millis(20);

/// Temps le plus long des pas faits à l'arrêt pour les écritures qui attendent.
const DRAIN: Millis = Millis(5_000);

/// Intervalle le plus court entre deux lignes d'une même cause.
const REPEAT: Millis = Millis(10_000);

/// Le nœud ne nomme pas les `obs` déjà publiées : en garder la liste suivrait tout le trafic pas
/// encore validé. Aucune durée n'est dite : après une veille de la machine, ce trafic peut être
/// plus ancien que l'échéance de validation.
const OBS_UNNAMED: &str =
    "observations récemment écrites ici ou reçues : elles peuvent manquer au \
                           journal, même déjà affichées ou envoyées ; hors celles nommées par « \
                           écriture non confirmée », les autres ne sont pas nommées";

/// Ce que la boucle demande à son hôte.
pub trait Host {
    /// Les deux horloges, lues ensemble.
    fn now(&mut self) -> HostTime;
    fn stop_requested(&mut self) -> bool;
    fn wait(&mut self, duration: Duration);
}

/// Les fichiers que les messages de la boucle nomment.
#[derive(Debug, Clone, Copy)]
pub struct Paths<'a> {
    pub config: &'a Path,
    pub journal: &'a Path,
    pub rights: &'a Path,
}

/// Boucle arrêtée sur une panne.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RunError {
    #[error(
        "journal {journal:?} : écriture impossible, nœud arrêté ({error}) ; libérer de la place \
         ou réparer le disque, puis relancer mx-node"
    )]
    Storage { journal: PathBuf, error: StoreError },
    #[error(
        "fil de l'entrée ou de la sortie standard impossible à lancer : {0} ; vérifier le nombre \
         de processus permis (`ulimit -u`) et la mémoire libre, puis relancer"
    )]
    Thread(Cause),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Topic {
    Send(NodeId, Discriminant<TransportError>),
    Engine(Discriminant<EngineError>),
    Write(Discriminant<EngineError>),
    Clock(Discriminant<ClockFault>),
    UnknownPeer,
    Session,
}

/// La ligne que dit un avis, et la cause sous laquelle la répéter au plus une fois par
/// [`REPEAT`] ; sans cause, elle est toujours dite. `None` : rien à dire.
fn notice_line(
    notice: &Notice,
    paths: &Paths<'_>,
    name: impl Fn(NodeId) -> String,
) -> Option<(Option<Topic>, String)> {
    Some(match notice {
        Notice::SendFailed { to, error } => (
            Some(Topic::Send(*to, discriminant(error))),
            match error {
                TransportError::Closed => format!(
                    "lien fermé ({error}) : plus rien ne part vers le voisin {} ; relancer mx-node",
                    name(*to)
                ),
                _ => format!(
                    "trame non envoyée au voisin {} : {error} ; vérifier `link.remote` dans {:?} \
                     et le réseau",
                    name(*to),
                    paths.config
                ),
            },
        ),
        Notice::SessionPollFailed { error } => (
            Some(Topic::Session),
            format!(
                "sessions de lien non menées : {error} ; le nœud continue et réessaie à chaque \
                 tour ; vérifier que /dev/urandom se lit"
            ),
        ),
        // Panne du stockage : l'écriture a pu être enregistrée en partie, et le nœud s'arrête.
        Notice::WriteRejected {
            write,
            error: EngineError::Store(cause),
        } => (
            None,
            format!(
                "écriture non confirmée ({}) : {cause} ; le nœud s'arrête : vérifier la place libre \
                 et les droits du dossier du journal {:?}",
                write.entity.as_str(),
                paths.journal
            ),
        ),
        Notice::WriteRejected { write, error } => (
            Some(Topic::Write(discriminant(error))),
            format!(
                "écriture refusée ({}) : {error} ; vérifier le droit de ce nœud (son fichier des \
                 droits, et une révocation ou un retrait reçu d'un voisin), le théâtre et l'heure",
                write.entity.as_str()
            ),
        ),
        Notice::Action(Action::ClockFault(fault)) => (
            Some(Topic::Clock(discriminant(fault))),
            format!(
                "horloge suspecte ({}) : corriger l'heure. Redémarrer mx-node ne suffit que si \
                 elle était en RETARD (mode d'emploi, « Heure »)",
                clock_sense(*fault)
            ),
        ),
        Notice::UnknownPeer(_) => (
            Some(Topic::UnknownPeer),
            "trame d'un émetteur non déclaré écartée".to_owned(),
        ),
        Notice::RevocationIneffective(key) => (
            None,
            format!(
                "révocation sans effet : la clé {} n'est PAS révoquée par cette opération ; la \
                 faire signer par assez de clés d'administration déclarées dans {:?}, ou le quota \
                 de révocations est dépassé",
                encode(&key.0),
                paths.rights
            ),
        ),
        Notice::PromotedKeyOpIgnored { key, .. } => (
            None,
            format!(
                "opération de registre ignorée pour la clé d'administration {}",
                encode(&key.0)
            ),
        ),
        _ => return None,
    })
}

/// En secondes entières, le sens écrit par l'écart.
fn clock_sense(fault: ClockFault) -> String {
    match fault {
        ClockFault::BelowFloor { .. } => "sous le plancher".to_owned(),
        ClockFault::Jump { deviation_ms } => format!("saut de {} s", deviation_ms / 1_000),
        ClockFault::LocalLate { offset_ms } => {
            format!("retard d'environ {} s", offset_ms / 1_000)
        }
        ClockFault::LocalEarly { offset_ms } => {
            format!("avance d'environ {} s", offset_ms / 1_000)
        }
        // L'énumération peut grandir.
        _ => "sens inconnu".to_owned(),
    }
}

/// Lignes déjà dites : instant de la dernière, et occurrences tues depuis.
#[derive(Debug, Default)]
struct Repeats(HashMap<Topic, (Millis, u64)>);

impl Repeats {
    /// Écrit `line`, au plus une fois par [`REPEAT`] pour un même `topic`, avec le nombre
    /// d'occurrences que la ligne représente s'il dépasse un. Les occurrences tues et jamais
    /// suivies d'une autre ne sont pas dites.
    fn say(&mut self, report: &mut dyn Write, topic: Topic, now: Millis, line: &str) {
        let mut times = 1;
        if let Some((said, held)) = self.0.get_mut(&topic) {
            if now.0.saturating_sub(said.0) < REPEAT.0 {
                *held = held.saturating_add(1);
                return;
            }
            times = held.saturating_add(1);
        }
        self.0.insert(topic, (now, 0));
        if times > 1 {
            say(
                report,
                &format!("{line} ({times} fois depuis la ligne précédente)"),
            );
        } else {
            say(report, line);
        }
    }
}

/// Une ligne préfixée. Une sortie fermée n'arrête pas le nœud.
pub(crate) fn say(report: &mut dyn Write, line: &str) {
    let _ = writeln!(report, "mx-node : {line}");
}

/// Ce que la boucle fait de chaque pas, selon ce qui relie le nœud à son application.
pub(crate) trait Side<S> {
    /// La ligne qui annonce l'arrêt.
    const STOPPING: &'static str;
    /// Après un pas ou l'arrêt réussi, avec ses avis.
    fn stepped(&mut self, store: &S, notices: &[Notice]);
    /// Après un pas en erreur qui n'arrête pas le nœud.
    fn step_failed(&mut self, _store: &S) {}
    /// Avec les avis de la panne du stockage.
    fn halted(&mut self, store: &S, notices: &[Notice]);
    /// Vrai tant que des écritures attendent un pas : la boucle le fait sans attendre, et à
    /// l'arrêt avant `shutdown`.
    fn has_queued(&self) -> bool {
        false
    }
    /// Dès la demande d'arrêt : plus aucune écriture neuve n'est à prendre.
    fn stop_taking(&mut self) {}
    /// Juste avant `shutdown` : ce qui attend encore ne sera pas écrit.
    fn closing(&mut self) {}
}

/// La sortie vers TAK, d'où retirer les objets qu'un [`Action::Retract`] désigne.
struct Tak<'a>(&'a CotOutput);

impl<S> Side<S> for Tak<'_> {
    const STOPPING: &'static str = "arrêt demandé : client TAK puis nœud";

    fn stepped(&mut self, _store: &S, notices: &[Notice]) {
        for notice in notices {
            if let Notice::Action(Action::Retract(entity)) = notice {
                self.0.retract(entity);
            }
        }
    }

    fn halted(&mut self, store: &S, notices: &[Notice]) {
        self.stepped(store, notices);
    }
}

/// Ce qu'il reste à attendre à `now` avant le prochain pas, `None` pour le faire tout de suite.
fn pause(deadline: Option<UnixMillis>, now: UnixMillis) -> Option<Duration> {
    let left = deadline.map_or(STEP_PERIOD.0, |deadline| {
        deadline.0.saturating_sub(now.0).min(STEP_PERIOD.0)
    });
    (left > 0).then(|| Duration::from_millis(left))
}

/// Fait tourner le nœud d'`assembled` jusqu'à ce que `host` demande l'arrêt, puis appelle
/// `stop_client` et arrête le nœud. Chaque [`Action::Retract`] rendu retire l'objet de sa sortie
/// vers TAK. Les écritures refusées ou non confirmées, les trames non envoyées ou d'un émetteur non
/// déclaré, les horloges suspectes, les opérations de registre sans effet et les erreurs du moteur
/// sont écrites dans `report`, avec les lignes de `status`. Une panne du stockage y ajoute que des
/// `obs` peuvent manquer au journal, sans nommer celles déjà publiées.
///
/// Le nœud ne doit pas être déjà arrêté : la boucle tournerait sans rien signaler.
///
/// `Ok` ne dit pas que les voisins ont reçu les dernières écritures ([`matrix::Node::shutdown`]). Les
/// autres avis du nœud sont ignorés, et un refus chez le voisin n'est pas connu ici.
///
/// # Errors
///
/// [`RunError::Storage`] si le stockage échoue, pendant un pas ou pendant l'arrêt :
/// `stop_client` a alors été appelé.
pub fn run<T: Transport, S: Store, C: Fn() -> UnixMillis>(
    assembled: &mut Assembled<T, S, C>,
    stop_client: impl FnOnce(),
    paths: &Paths<'_>,
    host: &mut impl Host,
    status: &mut Status<'_>,
    report: &mut dyn Write,
) -> Result<(), RunError> {
    run_with_headroom(assembled, stop_client, paths, host, status, None, report)
}

/// Comme [`run`], et écrit dans `report` les avis de `headroom`, s'il est donné : au démarrage puis
/// pendant la boucle, avant que le disque ou la mémoire manquent. Ils ne refusent, n'effacent et ne
/// retardent rien.
///
/// `Ok` ne dit pas que la machine avait assez de place ou de mémoire.
///
/// # Errors
///
/// Ceux de [`run`].
pub fn run_with_headroom<T: Transport, S: Store, C: Fn() -> UnixMillis>(
    assembled: &mut Assembled<T, S, C>,
    stop_client: impl FnOnce(),
    paths: &Paths<'_>,
    host: &mut impl Host,
    status: &mut Status<'_>,
    headroom: Option<&mut Headroom<'_, S>>,
    report: &mut dyn Write,
) -> Result<(), RunError> {
    let Assembled { node, output, .. } = assembled;
    drive(
        node,
        &mut Tak(output),
        stop_client,
        paths,
        host,
        status,
        headroom,
        report,
    )
}

/// La boucle de [`run_with_headroom`], quel que soit l'adaptateur du nœud.
#[expect(
    clippy::too_many_arguments,
    reason = "ceux de run_with_headroom, plus `side`"
)]
pub(crate) fn drive<A: Adapter, T: Transport, S: Store>(
    node: &mut Node<A, T, S>,
    side: &mut impl Side<S>,
    stop_client: impl FnOnce(),
    paths: &Paths<'_>,
    host: &mut impl Host,
    status: &mut Status<'_>,
    mut headroom: Option<&mut Headroom<'_, S>>,
    report: &mut dyn Write,
) -> Result<(), RunError> {
    let mut repeats = Repeats::default();
    let mut stop_client = Some(stop_client);
    let mut stop_client = move || {
        if let Some(stop) = stop_client.take() {
            stop();
        }
    };
    let apply = |notices: &[Notice],
                 now: Millis,
                 status: &Status<'_>,
                 repeats: &mut Repeats,
                 report: &mut dyn Write| {
        for notice in notices {
            match notice_line(notice, paths, |neighbor| status.name(neighbor)) {
                Some((Some(topic), line)) => repeats.say(report, topic, now, &line),
                Some((None, line)) => say(report, &line),
                None => {}
            }
        }
    };
    let failed = |error, report: &mut dyn Write| {
        say(report, OBS_UNNAMED);
        RunError::Storage {
            journal: paths.journal.to_owned(),
            error,
        }
    };
    let mut watch = |now, store: &S, report: &mut dyn Write| {
        if let Some(headroom) = headroom.as_deref_mut() {
            headroom.say(now, paths.journal, store, report);
        }
    };
    let now = host.now().monotonic;
    status.say(now, report);
    watch(now, node.store(), report);
    // L'instant de la demande d'arrêt.
    let mut stopping: Option<Millis> = None;
    loop {
        if stopping.is_none() && host.stop_requested() {
            status.flush(host.now().monotonic, report);
            say(report, side_line(side));
            side.stop_taking();
            stop_client();
            stopping = Some(host.now().monotonic);
        }
        if let Some(since) = stopping {
            if !side.has_queued() || host.now().monotonic.0.saturating_sub(since.0) >= DRAIN.0 {
                break;
            }
        }
        let now = host.now();
        let pause = match node.step(now) {
            Ok(notices) => {
                apply(&notices, now.monotonic, status, &mut repeats, report);
                side.stepped(node.store(), &notices);
                if side.has_queued() {
                    None
                } else {
                    pause(node.next_deadline(), host.now().unix)
                }
            }
            Err(NodeError::Storage { error, notices }) => {
                apply(&notices, now.monotonic, status, &mut repeats, report);
                side.halted(node.store(), &notices);
                stop_client();
                return Err(failed(error, report));
            }
            // Sans attente, une erreur qui revient à chaque pas ferait tourner à vide.
            Err(error) => {
                if let NodeError::Engine(cause) = &error {
                    let line = format!("erreur du moteur, le nœud continue : {cause}");
                    repeats.say(
                        report,
                        Topic::Engine(discriminant(cause)),
                        now.monotonic,
                        &line,
                    );
                }
                side.step_failed(node.store());
                Some(Duration::from_millis(STEP_PERIOD.0))
            }
        };
        status.say(now.monotonic, report);
        watch(now.monotonic, node.store(), report);
        if let Some(duration) = pause {
            host.wait(duration);
        }
    }
    side.closing();
    let now = host.now();
    match node.shutdown(now) {
        Err(NodeError::Storage { error, notices }) => {
            apply(&notices, now.monotonic, status, &mut repeats, report);
            side.halted(node.store(), &notices);
            return Err(failed(error, report));
        }
        // Aucune autre erreur ici : le nœud n'a pas déjà été arrêté.
        other => {
            let notices = other.unwrap_or_default();
            apply(&notices, now.monotonic, status, &mut repeats, report);
            side.stepped(node.store(), &notices);
        }
    }
    say(report, "arrêté");
    Ok(())
}

fn side_line<S, D: Side<S>>(_side: &D) -> &'static str {
    D::STOPPING
}

/// Transport en mémoire des essais, partagé avec ceux du dossier `tests`.
#[cfg(test)]
#[path = "../tests/common/wire.rs"]
mod wire;

#[cfg(test)]
mod tests {
    use matrix::mx_core::{OpId, PublicKey};

    use super::*;

    /// Une horloge qui avance à chaque lecture et un arrêt demandé d'emblée.
    struct Stopping(u64);

    impl Host for Stopping {
        fn now(&mut self) -> HostTime {
            self.0 += 1;
            assert!(self.0 < 100_000, "l'arrêt ne finit pas");
            HostTime::new(UnixMillis(1_700_000_000_000 + self.0), Millis(self.0))
        }

        fn stop_requested(&mut self) -> bool {
            true
        }

        fn wait(&mut self, _duration: Duration) {}
    }

    /// Des écritures attendent toujours.
    #[derive(Default)]
    struct Stuck {
        steps: u64,
        closed: bool,
    }

    impl<S> Side<S> for Stuck {
        const STOPPING: &'static str = "arrêt";

        fn stepped(&mut self, _store: &S, _notices: &[Notice]) {
            self.steps += 1;
        }

        fn halted(&mut self, _store: &S, _notices: &[Notice]) {}

        fn has_queued(&self) -> bool {
            true
        }

        fn closing(&mut self) {
            self.closed = true;
        }
    }

    #[test]
    fn writes_that_never_drain_do_not_hold_the_stop_beyond_its_bound() {
        let directory = std::env::temp_dir().join(format!("mx-node-{}-drain", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let mut seed = 0u8;
        crate::create(&directory, "t1", "c1", || {
            seed += 1;
            Ok(std::array::from_fn(|at| {
                u8::try_from(at)
                    .expect("sous 32")
                    .wrapping_mul(7)
                    .wrapping_add(seed)
            }))
        })
        .expect("essai");
        let config = crate::Config::from_file(directory.join("a/node.toml")).expect("config");
        let neighbors = config.neighbors();
        let wire = wire::Wire {
            me: NodeId(config.public_key().0),
            inbox: Default::default(),
            outbox: Default::default(),
        };
        let store = mx_store_mem::MemStore::new();
        let adapter = crate::text::TextAdapter::new();
        let mut node = config
            .assemble_over(adapter, wire, store, neighbors)
            .expect("assemblage");
        let paths = Paths {
            config: Path::new("c"),
            journal: Path::new("j"),
            rights: Path::new("r"),
        };
        let mut status = Status::new(NodeId([1; 32]), Default::default(), || None);
        let mut host = Stopping(0);
        let mut side = Stuck::default();
        drive(
            &mut node,
            &mut side,
            || {},
            &paths,
            &mut host,
            &mut status,
            None,
            &mut Vec::new(),
        )
        .expect("arrêt");
        std::fs::remove_dir_all(&directory).expect("retrait");
        assert!(side.closed);
        // Un pas lit l'horloge deux fois au moins : 5 s virtuelles en font moins de 2 500.
        assert!((1_000..=2_501).contains(&side.steps), "{}", side.steps);
        assert!((5_000..5_100).contains(&host.0), "{}", host.0);
    }

    #[test]
    fn the_pause_is_the_time_left_to_the_deadline_and_at_most_20_ms() {
        let pause_at = |deadline| pause(deadline, UnixMillis(1_000));
        let millis = |ms| Some(Duration::from_millis(ms));
        assert_eq!(pause_at(None), millis(20));
        for due in [0, 999, 1_000] {
            assert_eq!(pause_at(Some(UnixMillis(due))), None, "{due}");
        }
        for (deadline, left) in [(1_001, 1), (1_019, 19), (1_020, 20), (1_021, 20)] {
            assert_eq!(pause_at(Some(UnixMillis(deadline))), millis(left));
        }
    }

    fn start_of_key(neighbor: NodeId) -> String {
        crate::hex::short(&neighbor.0)
    }

    fn key(byte: u8) -> PublicKey {
        PublicKey([byte; 32])
    }

    #[test]
    fn each_notice_of_the_node_has_its_line() {
        let paths = Paths {
            config: Path::new("c"),
            journal: Path::new("j"),
            rights: Path::new("r"),
        };
        let line = |notice| notice_line(&notice, &paths, start_of_key).map(|(_, line)| line);
        assert_eq!(
            line(Notice::RevocationIneffective(key(0xab))).as_deref(),
            Some(
                format!(
                    "révocation sans effet : la clé {} n'est PAS révoquée par cette opération ; la \
                     faire signer par assez de clés d'administration déclarées dans \"r\", ou le \
                     quota de révocations est dépassé",
                    "ab".repeat(32)
                )
                .as_str()
            )
        );
        let ignored = Notice::PromotedKeyOpIgnored {
            key: key(0xcd),
            op: OpId([1; 32]),
        };
        assert_eq!(
            line(ignored),
            Some(format!(
                "opération de registre ignorée pour la clé d'administration {}",
                "cd".repeat(32)
            ))
        );
        let closed = Notice::SendFailed {
            to: NodeId([9; 32]),
            error: TransportError::Closed,
        };
        assert_eq!(
            line(closed),
            Some(format!(
                "lien fermé ({}) : plus rien ne part vers le voisin 09090909 ; relancer mx-node",
                TransportError::Closed
            ))
        );
        assert_eq!(
            line(Notice::SessionPollFailed {
                error: "aléa indisponible".to_owned()
            })
            .as_deref(),
            Some(
                "sessions de lien non menées : aléa indisponible ; le nœud continue et réessaie à \
                 chaque tour ; vérifier que /dev/urandom se lit"
            )
        );
        assert_eq!(
            line(Notice::UnknownPeer(NodeId([9; 32]))).as_deref(),
            Some("trame d'un émetteur non déclaré écartée")
        );
        assert_eq!(
            line(Notice::Action(Action::ClockFault(ClockFault::Jump {
                deviation_ms: -600_500
            })))
            .as_deref(),
            Some(
                "horloge suspecte (saut de -600 s) : corriger l'heure. Redémarrer mx-node ne \
                 suffit que si elle était en RETARD (mode d'emploi, « Heure »)"
            )
        );
        assert_eq!(
            line(Notice::Action(Action::NoLinkFits(OpId([1; 32])))),
            None
        );
    }

    #[test]
    fn each_clock_fault_says_its_direction() {
        for (fault, sense) in [
            (
                ClockFault::BelowFloor {
                    wall: UnixMillis(0),
                    floor: UnixMillis(1),
                },
                "sous le plancher",
            ),
            (
                ClockFault::Jump {
                    deviation_ms: 2_000,
                },
                "saut de 2 s",
            ),
            (
                ClockFault::LocalLate { offset_ms: 3_999 },
                "retard d'environ 3 s",
            ),
            (
                ClockFault::LocalEarly { offset_ms: 4_000 },
                "avance d'environ 4 s",
            ),
        ] {
            assert_eq!(clock_sense(fault), sense);
        }
    }

    /// Deux voisins en échec sont dits tous les deux ; le même n'est pas répété avant 10 s.
    #[test]
    fn a_send_failure_towards_one_neighbor_does_not_hide_another() {
        let paths = Paths {
            config: Path::new("c"),
            journal: Path::new("j"),
            rights: Path::new("r"),
        };
        let mut repeats = Repeats::default();
        let mut report = Vec::new();
        for neighbor in [1, 2, 1] {
            let failed = Notice::SendFailed {
                to: NodeId([neighbor; 32]),
                error: TransportError::Unreachable,
            };
            let (topic, line) = notice_line(&failed, &paths, start_of_key).expect("ligne");
            repeats.say(&mut report, topic.expect("cause"), Millis(0), &line);
        }
        let line = |key| {
            format!(
                "mx-node : trame non envoyée au voisin {key} : {} ; vérifier `link.remote` dans \
                 \"c\" et le réseau\n",
                TransportError::Unreachable
            )
        };
        assert_eq!(
            String::from_utf8(report).expect("UTF-8"),
            line("01010101") + &line("02020202")
        );
    }

    #[test]
    fn a_repeated_cause_is_said_once_in_10_s_with_its_count() {
        let mut repeats = Repeats::default();
        let mut report = Vec::new();
        let send = Topic::Send(NodeId([1; 32]), discriminant(&TransportError::Closed));
        let other = Topic::Send(NodeId([1; 32]), discriminant(&TransportError::Unreachable));
        for (topic, at) in [
            (send, 0),
            (send, 1),
            (other, 2),
            (send, 9_999),
            (send, 10_000),
            (send, 20_000),
        ] {
            repeats.say(&mut report, topic, Millis(at), "perdue");
        }
        assert_eq!(
            String::from_utf8(report).expect("UTF-8"),
            "mx-node : perdue\nmx-node : perdue\n\
             mx-node : perdue (3 fois depuis la ligne précédente)\nmx-node : perdue\n"
        );
    }
}
