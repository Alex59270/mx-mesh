//! La boucle du nœud : pas, avis, attente, arrêt.

use std::collections::HashMap;
use std::io::Write;
use std::mem::{discriminant, Discriminant};
use std::path::{Path, PathBuf};
use std::time::Duration;

use matrix::mx_core::{Millis, UnixMillis};
use matrix::ports::{Adapter, Store, StoreError, Transport, TransportError};
use matrix::{Action, EngineError, HostTime, Node, NodeError, Notice};
use mx_adapter_cot::CotOutput;

use crate::status::Status;

/// Attente la plus longue entre deux pas.
pub const STEP_PERIOD: Millis = Millis(20);

/// Intervalle le plus court entre deux lignes d'une même cause.
const REPEAT: Millis = Millis(10_000);

/// Ce que la boucle demande à son hôte.
pub trait Host {
    /// Les deux horloges, lues ensemble.
    fn now(&mut self) -> HostTime;
    fn stop_requested(&mut self) -> bool;
    fn wait(&mut self, duration: Duration);
}

/// Les deux fichiers que les messages de la boucle nomment.
#[derive(Debug, Clone, Copy)]
pub struct Paths<'a> {
    pub config: &'a Path,
    pub journal: &'a Path,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Cause {
    Send(Discriminant<TransportError>),
    Engine(Discriminant<EngineError>),
}

/// Lignes déjà dites : instant de la dernière, et occurrences tues depuis.
#[derive(Debug, Default)]
struct Repeats(HashMap<Cause, (Millis, u64)>);

impl Repeats {
    /// Écrit `line`, au plus une fois par [`REPEAT`] pour une même `cause`, avec le nombre
    /// d'occurrences que la ligne représente s'il dépasse un. Les occurrences tues et jamais
    /// suivies d'une autre ne sont pas dites.
    fn say(&mut self, report: &mut dyn Write, cause: Cause, now: Millis, line: &str) {
        let mut times = 1;
        if let Some((said, held)) = self.0.get_mut(&cause) {
            if now.0.saturating_sub(said.0) < REPEAT.0 {
                *held = held.saturating_add(1);
                return;
            }
            times = held.saturating_add(1);
        }
        self.0.insert(cause, (now, 0));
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

/// Ce qu'il reste à attendre à `now` avant le prochain pas, `None` pour le faire tout de suite.
fn pause(deadline: Option<UnixMillis>, now: UnixMillis) -> Option<Duration> {
    let left = deadline.map_or(STEP_PERIOD.0, |deadline| {
        deadline.0.saturating_sub(now.0).min(STEP_PERIOD.0)
    });
    (left > 0).then(|| Duration::from_millis(left))
}

/// Fait tourner `node` jusqu'à ce que `host` demande l'arrêt, puis appelle `stop_client` et
/// arrête le nœud. Chaque [`Action::Retract`] rendu retire l'objet de `output`. Les trames non
/// envoyées et les erreurs du moteur sont écrites dans `report`, avec les lignes de `status`.
///
/// `Ok` ne dit pas que les voisins ont reçu les dernières écritures ([`Node::shutdown`]). Les
/// autres avis du nœud, dont les écritures refusées, sont ignorés.
///
/// # Errors
///
/// [`RunError::Storage`] si le stockage échoue, pendant un pas ou pendant l'arrêt :
/// `stop_client` a alors été appelé.
pub fn run<A: Adapter, T: Transport, S: Store>(
    node: &mut Node<A, T, S>,
    output: &CotOutput,
    stop_client: impl FnOnce(),
    paths: &Paths<'_>,
    host: &mut impl Host,
    status: &mut Status<'_>,
    report: &mut dyn Write,
) -> Result<(), RunError> {
    let mut repeats = Repeats::default();
    let apply =
        |notices: Vec<Notice>, now: Millis, repeats: &mut Repeats, report: &mut dyn Write| {
            for notice in notices {
                match notice {
                    Notice::Action(Action::Retract(entity)) => output.retract(&entity),
                    Notice::SendFailed { error, .. } => {
                        let line = format!(
                            "trame non envoyée au voisin : {error} ; vérifier `link.remote` \
                             dans {:?} et le réseau",
                            paths.config
                        );
                        repeats.say(report, Cause::Send(discriminant(&error)), now, &line);
                    }
                    _ => {}
                }
            }
        };
    let failed = |error| RunError::Storage {
        journal: paths.journal.to_owned(),
        error,
    };
    status.say(host.now().monotonic, report);
    while !host.stop_requested() {
        let now = host.now();
        let pause = match node.step(now) {
            Ok(notices) => {
                apply(notices, now.monotonic, &mut repeats, report);
                pause(node.next_deadline(), host.now().unix)
            }
            Err(NodeError::Storage { error, notices }) => {
                apply(notices, now.monotonic, &mut repeats, report);
                stop_client();
                return Err(failed(error));
            }
            // Sans attente, une erreur qui revient à chaque pas ferait tourner à vide.
            Err(error) => {
                if let NodeError::Engine(cause) = &error {
                    let line = format!("erreur du moteur, le nœud continue : {cause}");
                    repeats.say(
                        report,
                        Cause::Engine(discriminant(cause)),
                        now.monotonic,
                        &line,
                    );
                }
                Some(Duration::from_millis(STEP_PERIOD.0))
            }
        };
        status.say(now.monotonic, report);
        if let Some(duration) = pause {
            host.wait(duration);
        }
    }
    status.flush(host.now().monotonic, report);
    say(report, "arrêt demandé : client TAK puis nœud");
    stop_client();
    let now = host.now();
    match node.shutdown(now) {
        Err(NodeError::Storage { error, notices }) => {
            apply(notices, now.monotonic, &mut repeats, report);
            return Err(failed(error));
        }
        // Aucune autre erreur ici : le nœud n'a pas déjà été arrêté.
        other => apply(
            other.unwrap_or_default(),
            now.monotonic,
            &mut repeats,
            report,
        ),
    }
    say(report, "arrêté");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_repeated_cause_is_said_once_in_10_s_with_its_count() {
        let mut repeats = Repeats::default();
        let mut report = Vec::new();
        let send = Cause::Send(discriminant(&TransportError::Closed));
        let other = Cause::Send(discriminant(&TransportError::Unreachable));
        for (cause, at) in [
            (send, 0),
            (send, 1),
            (other, 2),
            (send, 9_999),
            (send, 10_000),
            (send, 20_000),
        ] {
            repeats.say(&mut report, cause, Millis(at), "perdue");
        }
        assert_eq!(
            String::from_utf8(report).expect("UTF-8"),
            "mx-node : perdue\nmx-node : perdue\n\
             mx-node : perdue (3 fois depuis la ligne précédente)\nmx-node : perdue\n"
        );
    }
}
