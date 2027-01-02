//! Du fichier de configuration au nœud qui tourne : lien, journal, avertissement de remise à
//! zéro, client TAK, boucle.

use std::cell::RefCell;
use std::io::{self, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use matrix::mx_core::{UnixMillis, VerifiedOp};
use matrix::ports::{Store, StoreError};
use mx_adapter_cot::CotClient;
use mx_store_redb::{RedbOpenError, RedbStore, ResetReport};

use crate::cause::Cause;
use crate::clock::wall_time;
use crate::headroom::{Headroom, SystemMachine};
use crate::link::link_name;
use crate::report::Report;
use crate::run::{run_with_headroom, Host, Paths, RunError};
use crate::serve::run_text;
use crate::status::{Status, Watched};
use crate::text::{Reply, TextAdapter};
use crate::{AssembleError, Config, ConfigError, Link, LinkError, LinkRank};

/// Nœud non lancé, ou arrêté sur une panne.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StartError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("impossible de capter Ctrl+C et SIGTERM ({0}), mx-node ne démarre pas")]
    Signals(Cause),
    /// `link` vaut `None` quand le nœud n'a qu'un lien.
    #[error(
        "{} : écoute sur {listen} impossible : {cause} ; vérifier {} dans {config:?} et \
         qu'aucun autre programme ne tient ce port",
        link_name(*link),
        listen_setting(*link)
    )]
    Listen {
        link: Option<LinkRank>,
        listen: SocketAddr,
        cause: Cause,
        config: PathBuf,
    },
    #[error(transparent)]
    Link(LinkError),
    #[error("journal {journal:?} déjà ouvert : arrêter l'autre mx-node qui emploie ce dossier")]
    JournalHeld { journal: PathBuf },
    #[error(
        "journal {journal:?} abîmé ({error}) : mx-node ne démarre pas et n'y a pas touché. Le \
         copier à l'abri, ne pas créer de fichier vide à sa place, puis `mx-node reset-journal \
         <configuration>`. {losses}",
        losses = crate::RESET_LOSSES
    )]
    JournalDamaged {
        journal: PathBuf,
        error: RedbOpenError,
    },
    #[error(
        "journal {journal:?} refusé : {error} ; mx-node ne démarre pas et n'y a pas touché. \
         Vérifier que ce dossier est bien celui de ce nœud (identité, théâtre), les droits du \
         fichier, la place libre et le disque"
    )]
    JournalRefused {
        journal: PathBuf,
        error: RedbOpenError,
    },
    #[error(
        "journal {journal:?} : avertissement de remise à zéro non écrit ({cause}), donc non \
         confirmé, mx-node ne démarre pas ; rétablir la sortie d'erreur puis relancer"
    )]
    ResetNotShown { journal: PathBuf, cause: Cause },
    #[error(
        "journal {journal:?} : avertissement de remise à zéro non confirmé ({error}), mx-node ne \
         démarre pas ; vérifier la place libre et les droits du disque, puis relancer : \
         l'avertissement sera redonné"
    )]
    ResetNotConfirmed { journal: PathBuf, error: StoreError },
    #[error(
        "journal {journal:?} : les droits du fichier des droits n'y sont pas écrits ({error}), \
         mx-node ne démarre pas ; vérifier la place libre et les droits du disque, puis relancer"
    )]
    RightsNotRecorded { journal: PathBuf, error: StoreError },
    #[error(transparent)]
    Assemble(#[from] AssembleError),
    #[error("client TAK impossible à lancer : {0}")]
    Client(Cause),
    #[error(
        "fil de la sortie d'erreur impossible à lancer : {0} ; vérifier le nombre de processus \
         permis (`ulimit -u`) et la mémoire libre, puis relancer"
    )]
    Report(Cause),
    #[error(transparent)]
    Run(#[from] RunError),
}

/// Le réglage à corriger.
fn listen_setting(link: Option<LinkRank>) -> String {
    link.map_or_else(
        || "`link.listen`".to_owned(),
        |rank| format!("`listen` du lien {rank} (`[[link]]`)"),
    )
}

fn refused_link(config: &Path, error: LinkError) -> StartError {
    match error {
        LinkError::Socket {
            link,
            listen,
            cause,
        } => StartError::Listen {
            link,
            listen,
            cause: Cause(cause),
            config: config.to_owned(),
        },
        error => StartError::Link(error),
    }
}

/// Affiche l'avertissement d'une remise à zéro puis, s'il a été écrit, le confirme.
fn announce_reset(
    journal: &Path,
    pending: &ResetReport,
    acknowledge: impl FnOnce() -> Result<(), StoreError>,
    report: &mut dyn Write,
) -> Result<(), StartError> {
    writeln!(report, "ATTENTION mx-node : {journal:?} : {pending}")
        .and_then(|()| report.flush())
        .map_err(|error| StartError::ResetNotShown {
            journal: journal.to_owned(),
            cause: Cause(error.kind()),
        })?;
    acknowledge().map_err(|error| StartError::ResetNotConfirmed {
        journal: journal.to_owned(),
        error,
    })
}

/// Lance le nœud que décrit le fichier `config` et le fait tourner jusqu'à l'arrêt que demande
/// `host`. Les avertissements et le déroulement sont écrits dans `report`, en bloquant jusqu'à
/// « nœud lancé » exclu ; à partir de cette ligne, `report` est détaché
/// ([`Report::detach`]) et des lignes peuvent être perdues.
///
/// `Ok` ne dit pas que le serveur TAK a été joint, ni qu'un voisin a reçu quoi que ce soit.
///
/// # Errors
///
/// Une variante de [`StartError`]. Sauf [`StartError::Run`], le nœud n'a alors pas tourné ; une
/// époque a pu être prise et le journal créé.
pub fn start(config: &Path, host: &mut impl Host, report: &mut Report) -> Result<(), StartError> {
    let settings = Config::from_file(config)?;
    let journal = settings.journal().to_owned();
    let neighbors = settings.neighbors();
    let key = settings.public_key_text();
    let frame = settings.frame_bytes;
    let has_tak = settings.has_tak();
    let rights_file = settings.rights_file.clone();

    let (link, store) = open_node(&settings, config, report)?;
    let (link, sight) = Watched::new(link);
    let clock = wall_time as fn() -> UnixMillis;
    let mut assembled = if settings.runs_sessions() {
        settings.assemble_session(link, store, neighbors.clone(), clock)?
    } else {
        settings.assemble(link, store, neighbors.clone(), clock)?
    };
    let client = assembled
        .tak
        .take()
        .map(|tak| CotClient::start(tak, assembled.input.clone()))
        .transpose()
        .map_err(|error| StartError::Client(Cause(error.kind())))?;
    // Lu par les lignes d'état pendant la boucle, puis retiré par l'arrêt.
    let client = RefCell::new(client);
    let input = assembled.input.clone();
    // Au moins un voisin : un fichier sans lien est refusé à la lecture.
    let status = Status::new(neighbors[0], sight, || {
        client
            .borrow()
            .as_ref()
            .map(|client| (client.status(), input.refusals()))
    });
    let others = neighbors.iter().skip(1).copied();
    let mut status = others.fold(status, Status::with_neighbor);

    // Une sortie fermée n'arrête pas le nœud.
    if !has_tak {
        let _ = writeln!(
            report,
            "mx-node : pas de section [tak] dans {config:?} : le nœud tourne sans serveur TAK"
        );
    }
    report
        .detach()
        .map_err(|error| StartError::Report(Cause(error.kind())))?;
    let _ = writeln!(
        report,
        "mx-node : nœud lancé, clé {key}, {frame} o par trame"
    );
    let paths = Paths {
        config,
        journal: &journal,
        rights: &rights_file,
    };
    let stop_client = || {
        if let Some(client) = client.borrow_mut().take() {
            client.stop();
        }
    };
    let mut headroom = Headroom::new(SystemMachine, RedbStore::len);
    run_with_headroom(
        &mut assembled,
        stop_client,
        &paths,
        host,
        &mut status,
        Some(&mut headroom),
        report,
    )?;
    Ok(())
}

/// Le lien et le journal de `settings`, l'avertissement d'une remise à zéro donné et les
/// opérations du fichier des droits au journal.
fn open_node(
    settings: &Config,
    config: &Path,
    report: &mut Report,
) -> Result<(Link, RedbStore), StartError> {
    let journal = settings.journal().to_owned();
    // Jugé avant le lien, qui crée le fichier d'époque d'un premier démarrage.
    let journal_lost = settings.lacks_its_journal();

    let link = settings
        .open_link(report)
        .map_err(|error| refused_link(config, error))?;
    if journal_lost {
        // Une sortie fermée n'arrête pas le nœud.
        let _ = writeln!(
            report,
            "ATTENTION mx-node : {journal:?} absent alors que le fichier d'époque existe : un \
             journal neuf est créé ; si ce nœud a déjà tourné, ses objets et les révocations qu'il \
             tenait sont oubliés"
        );
    }
    let mut store = settings
        .open_journal(&link)
        .map_err(|error| refused_journal(&journal, error))?;
    if let Some(pending) = store.pending_reset().cloned() {
        announce_reset(&journal, &pending, || store.acknowledge_reset(), report)?;
    }
    record_rights(&mut store, settings.rights().operations())
        .map_err(|error| rights_not_recorded(&journal, error))?;
    Ok((link, store))
}

/// Range au journal les opérations de `operations` qu'il n'a pas. `insert` ne modifie rien pour
/// une opération déjà là, et `commit` n'écrit alors rien.
fn record_rights<S: Store>(store: &mut S, operations: &[VerifiedOp]) -> Result<(), StoreError> {
    for op in operations {
        store.insert(op.clone())?;
    }
    store.commit()
}

/// Comme [`start`], en mode texte : les demandes sont lues de l'entrée standard et les lignes
/// écrites sur la sortie standard ([`run_text`]). La fin de l'entrée arrête aussi le nœud.
///
/// # Errors
///
/// Ceux de [`start`]. Une section `[tak]` est refusée.
pub fn start_text(
    config: &Path,
    host: &mut impl Host,
    report: &mut Report,
) -> Result<(), StartError> {
    let settings = Config::for_text(config)?;
    let journal = settings.journal().to_owned();
    let neighbors = settings.neighbors();
    let key = settings.public_key_text();
    let frame = settings.frame_bytes;
    let rights_file = settings.rights_file.clone();
    let ready = Reply::Ready {
        node: settings.public_key(),
        theatre: settings.rights().theatre().to_owned(),
        cell: settings.cell.clone(),
    };
    let (link, store) = open_node(&settings, config, report)?;
    let (link, sight) = Watched::new(link);
    let adapter = TextAdapter::new();
    let text = adapter.handle();
    let mut node = if settings.runs_sessions() {
        settings.assemble_session_over(adapter, link, store, neighbors.clone())?
    } else {
        settings.assemble_over(adapter, link, store, neighbors.clone())?
    };
    let status = Status::new(neighbors[0], sight, || None);
    let others = neighbors.iter().skip(1).copied();
    let mut status = others.fold(status, Status::with_neighbor);
    report
        .detach()
        .map_err(|error| StartError::Report(Cause(error.kind())))?;
    let _ = writeln!(
        report,
        "mx-node : nœud lancé, clé {key}, {frame} o par trame"
    );
    let paths = Paths {
        config,
        journal: &journal,
        rights: &rights_file,
    };
    let mut headroom = Headroom::new(SystemMachine, RedbStore::len);
    run_text(
        &mut node,
        &text,
        ready,
        io::stdin(),
        io::stdout(),
        &paths,
        host,
        &mut status,
        Some(&mut headroom),
        report,
    )?;
    Ok(())
}

fn rights_not_recorded(journal: &Path, error: StoreError) -> StartError {
    StartError::RightsNotRecorded {
        journal: journal.to_owned(),
        error,
    }
}

fn refused_journal(journal: &Path, error: RedbOpenError) -> StartError {
    let journal = journal.to_owned();
    match error {
        RedbOpenError::AlreadyOpen => StartError::JournalHeld { journal },
        error if error.is_damaged() => StartError::JournalDamaged { journal, error },
        error => StartError::JournalRefused { journal, error },
    }
}

#[cfg(test)]
mod tests {
    use matrix::mx_core::{EntityName, OpId, PublicKey};
    use matrix::ports::{Inserted, SyncKey};
    use mx_store_mem::MemStore;

    use super::*;

    /// Le rapport d'une remise à zéro faite sur un journal abîmé exprès.
    fn pending_reset(name: &str) -> ResetReport {
        let journal = std::env::temp_dir().join(format!("mx-node-{}-{name}", std::process::id()));
        std::fs::write(&journal, b"abime").expect("écriture");
        let (store, report) =
            RedbStore::reset(&journal, "t1", PublicKey([1; 32])).expect("remise à zéro");
        drop(store);
        for path in [&journal, &report.preserved] {
            std::fs::remove_file(path).expect("retrait");
        }
        report
    }

    struct Closed;

    impl Write for Closed {
        fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Le refus de démarrage d'une socket au lien `link`, avec `lien` et `setting`.
    fn a_taken_port_is_said(link: Option<LinkRank>, lien: &str, setting: &str) {
        let error = LinkError::Socket {
            link,
            listen: "10.0.0.1:7402".parse().expect("adresse"),
            cause: io::ErrorKind::AddrInUse,
        };
        assert_eq!(
            refused_link(Path::new("c"), error).to_string(),
            format!(
                "{lien} : écoute sur 10.0.0.1:7402 impossible : adresse déjà employée ; vérifier \
                 {setting} dans \"c\" et qu'aucun autre programme ne tient ce port"
            )
        );
    }

    #[test]
    fn a_taken_port_of_the_only_link_names_its_setting() {
        a_taken_port_is_said(None, "lien", "`link.listen`");
    }

    #[test]
    fn a_taken_port_of_one_link_of_several_names_the_link() {
        a_taken_port_is_said(
            Some(LinkRank(2)),
            "lien 2",
            "`listen` du lien 2 (`[[link]]`)",
        );
    }

    #[test]
    fn a_thread_refused_by_the_system_says_what_to_check() {
        let refused = StartError::Report(Cause(io::ErrorKind::WouldBlock));
        assert_eq!(
            refused.to_string(),
            "fil de la sortie d'erreur impossible à lancer : ressource momentanément indisponible ; \
             vérifier le nombre de processus permis (`ulimit -u`) et la mémoire libre, puis relancer"
        );
    }

    /// Les opérations du fichier des droits d'un essai neuf.
    fn operations(name: &str) -> Vec<VerifiedOp> {
        let dir = std::env::temp_dir().join(format!("mx-node-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut seed = 0;
        crate::create(&dir, "t1", "c1", || {
            seed += 1;
            Ok([seed; 32])
        })
        .expect("essai");
        let rights = crate::Rights::from_file(dir.join("a/rights.toml")).expect("droits");
        std::fs::remove_dir_all(&dir).expect("retrait");
        rights.operations().to_vec()
    }

    /// Journal dont `insert` ou `commit` échoue sur demande ; [`Double::restart`] rend ce qu'un
    /// arrêt en garde.
    #[derive(Default)]
    struct Double {
        seen: MemStore,
        durable: Vec<VerifiedOp>,
        pending: Vec<VerifiedOp>,
        /// Insertions d'une opération neuve.
        inserts: usize,
        /// Validations qui avaient quelque chose à écrire.
        commits: usize,
        fail_insert: Option<usize>,
        fail_commit: bool,
    }

    impl Double {
        fn restart(self) -> Self {
            let mut next = Self::default();
            for op in self.durable {
                next.seen.insert(op.clone()).expect("insertion");
                next.durable.push(op);
            }
            next
        }
    }

    impl Store for Double {
        fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
            if self.fail_insert == Some(self.inserts) {
                return Err(StoreError::Backend("plein".to_owned()));
            }
            let inserted = self.seen.insert(op.clone())?;
            if inserted == Inserted::New {
                self.inserts += 1;
                self.pending.push(op);
            }
            Ok(inserted)
        }

        fn commit(&mut self) -> Result<(), StoreError> {
            if self.fail_commit {
                return Err(StoreError::Backend("plein".to_owned()));
            }
            if !self.pending.is_empty() {
                self.commits += 1;
            }
            self.durable.append(&mut self.pending);
            Ok(())
        }

        fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
            self.seen.get(id)
        }

        fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
            self.seen.heads(entity)
        }

        fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
            self.seen.latest_obs(entity)
        }

        fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
            self.seen.remove_obs(entity)
        }

        fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
            self.seen.missing_parents()
        }

        fn sync_keys(
            &self,
            after: Option<&SyncKey>,
            limit: usize,
        ) -> Result<Vec<SyncKey>, StoreError> {
            self.seen.sync_keys(after, limit)
        }
    }

    fn holds_all(store: &Double, operations: &[VerifiedOp]) -> bool {
        operations
            .iter()
            .all(|op| store.durable.iter().any(|kept| kept.id() == op.id()))
    }

    #[test]
    fn a_second_start_inserts_and_commits_nothing() {
        let operations = operations("second");
        let mut store = Double::default();
        record_rights(&mut store, &operations).expect("premier");
        assert_eq!((store.inserts, store.commits), (operations.len(), 1));
        assert!(holds_all(&store, &operations));
        let mut store = store.restart();
        record_rights(&mut store, &operations).expect("second");
        assert_eq!((store.inserts, store.commits), (0, 0));
    }

    #[test]
    fn a_second_start_leaves_the_journal_file_as_it_was() {
        let operations = operations("fichier");
        let path = std::env::temp_dir().join(format!("mx-node-{}-journal", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut store = RedbStore::open(&path, "t1", PublicKey([1; 32])).expect("journal");
        record_rights(&mut store, &operations).expect("premier");
        let written = std::fs::read(&path).expect("journal");
        record_rights(&mut store, &operations).expect("second");
        assert!(std::fs::read(&path).expect("journal") == written);
        drop(store);
        std::fs::remove_file(&path).expect("retrait");
    }

    #[test]
    fn only_the_missing_operations_are_inserted() {
        let operations = operations("manquantes");
        let mut store = Double::default();
        record_rights(&mut store, &operations[..2]).expect("début");
        record_rights(&mut store, &operations).expect("suite");
        assert_eq!((store.inserts, store.commits), (operations.len(), 2));
    }

    /// La panne arrête le démarrage, le dit, et le suivant réussit.
    fn a_fault_is_said_and_the_next_start_succeeds(name: &str, mut store: Double) {
        let operations = operations(name);
        let error = record_rights(&mut store, &operations).expect_err("panne");
        let said = rights_not_recorded(Path::new("j"), error).to_string();
        assert_eq!(
            said,
            "journal \"j\" : les droits du fichier des droits n'y sont pas écrits (erreur du \
             moteur de stockage : plein), mx-node ne démarre pas ; vérifier la place libre et les \
             droits du disque, puis relancer"
        );
        let mut store = store.restart();
        assert!(!holds_all(&store, &operations));
        record_rights(&mut store, &operations).expect("relance");
        assert!(holds_all(&store, &operations));
    }

    #[test]
    fn a_failed_insert_stops_the_start() {
        let store = Double {
            fail_insert: Some(2),
            ..Double::default()
        };
        a_fault_is_said_and_the_next_start_succeeds("insert", store);
    }

    #[test]
    fn a_failed_commit_stops_the_start() {
        let store = Double {
            fail_commit: true,
            ..Double::default()
        };
        a_fault_is_said_and_the_next_start_succeeds("commit", store);
    }

    #[test]
    fn a_reset_that_cannot_be_shown_is_not_confirmed() {
        let mut confirmed = false;
        let refused = announce_reset(
            Path::new("j"),
            &pending_reset("montre"),
            || {
                confirmed = true;
                Ok(())
            },
            &mut Closed,
        )
        .expect_err("refus");
        assert!(!confirmed);
        assert!(
            refused
                .to_string()
                .starts_with("journal \"j\" : avertissement de remise à zéro non écrit"),
            "{refused}"
        );
    }

    #[test]
    fn a_reset_that_cannot_be_confirmed_stops_the_start() {
        let pending = pending_reset("confirme");
        let mut report = Vec::new();
        let refused = announce_reset(
            Path::new("j"),
            &pending,
            || Err(StoreError::Backend("plein".to_owned())),
            &mut report,
        )
        .expect_err("refus");
        assert_eq!(
            String::from_utf8(report).expect("UTF-8"),
            format!("ATTENTION mx-node : \"j\" : {pending}\n")
        );
        assert_eq!(
            refused.to_string(),
            "journal \"j\" : avertissement de remise à zéro non confirmé (erreur du moteur de \
             stockage : plein), mx-node ne démarre pas ; vérifier la place libre et les droits du \
             disque, puis relancer : l'avertissement sera redonné"
        );
    }
}
