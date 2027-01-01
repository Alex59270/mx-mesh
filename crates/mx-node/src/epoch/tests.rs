use std::io::{BufRead, BufReader, Write};
use std::ops::Deref;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::*;

const STEPS: [&str; 4] = ["write", "sync", "rename", "syncdir"];

/// Chemin d'un fichier d'époque dans un dossier à lui, supprimé avec la valeur, échec compris.
struct Scratch(PathBuf);

impl Deref for Scratch {
    type Target = PathBuf;

    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(dir) = self.0.parent() {
            // Un échec ici ne doit pas masquer celui du test.
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Fichier d'époque d'un dossier neuf.
fn fresh() -> Scratch {
    static DIRS: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "mx-node-epoch-{}-{}",
        std::process::id(),
        DIRS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("dossier");
    Scratch(dir.join("link.epoch"))
}

fn open(path: &Path, journal_exists: bool) -> FileEpochStore {
    FileEpochStore::open(path, journal_exists).expect("magasin")
}

/// Le vrai disque, qui note chaque étape et fait échouer celle de rang `fail`.
#[derive(Debug, Clone, Default)]
struct Recording {
    log: Arc<Mutex<Vec<&'static str>>>,
    fail: Option<&'static str>,
}

impl Recording {
    fn step(&self, name: &'static str) -> io::Result<()> {
        self.log.lock().expect("journal").push(name);
        if self.fail == Some(name) {
            return Err(io::ErrorKind::Other.into());
        }
        Ok(())
    }

    fn steps(&self) -> Vec<&'static str> {
        self.log.lock().expect("journal").clone()
    }
}

impl Disk for Recording {
    fn write(&mut self, path: &Path, content: &[u8], mode: u32) -> io::Result<File> {
        self.step("write")?;
        SystemDisk.write(path, content, mode)
    }

    fn sync(&mut self, file: &File) -> io::Result<()> {
        self.step("sync")?;
        SystemDisk.sync(file)
    }

    fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        self.step("rename")?;
        SystemDisk.rename(from, to)
    }

    fn sync_parent(&mut self, path: &Path) -> io::Result<()> {
        self.step("syncdir")?;
        SystemDisk.sync_parent(path)
    }
}

#[test]
fn an_epoch_is_returned_only_after_it_is_durable() {
    let path = fresh();
    let disk = Recording::default();
    let mut store = open(&path, false).with_disk(disk.clone());
    assert_eq!(store.next_epoch(), Ok(Epoch(0)));
    assert_eq!(disk.steps(), STEPS);
    assert_eq!(store.next_epoch(), Ok(Epoch(1)));
    assert_eq!(disk.steps()[4..], STEPS);
}

#[test]
fn a_failure_at_any_step_returns_no_epoch_and_no_later_one_repeats() {
    for step in STEPS {
        let path = fresh();
        assert_eq!(open(&path, false).next_epoch(), Ok(Epoch(0)));
        let failing = Recording {
            fail: Some(step),
            ..Recording::default()
        };
        let refused = open(&path, false).with_disk(failing).next_epoch();
        assert_eq!(refused, Err(EpochError::NotWritten), "{step}");
        let after = open(&path, false).next_epoch().expect("époque");
        assert!(after > Epoch(0), "{step} : {after:?}");
    }
}

#[test]
fn the_file_is_one_checked_line() {
    let path = fresh();
    let mut store = open(&path, false);
    store.next_epoch().expect("époque");
    store.next_epoch().expect("époque");
    let text = fs::read_to_string(&path).expect("fichier");
    assert_eq!(text, "mx-epoch 1 1 92d3bc51\n");
}

/// Des contenus qui ne sont pas un fichier d'époque.
fn damaged() -> [Vec<u8>; 9] {
    let good = encode(Epoch(7));
    let mut changed = good.clone().into_bytes();
    changed[11] = b'8';
    [
        Vec::new(),
        good[..good.len() - 1].into(),
        changed,
        format!("{good}x").into(),
        format!("{good}{good}").into(),
        good.replace(" 7 ", " 07 ").into(),
        good.replace(" 1 ", " 2 ").into(),
        vec![0xff; 24],
        vec![b'1'; 4_096],
    ]
}

#[test]
fn a_damaged_file_is_refused_with_or_without_a_journal() {
    for content in damaged() {
        for journal_exists in [false, true] {
            let path = fresh();
            fs::write(&path, &content).expect("écriture");
            let refused = FileEpochStore::open(&path, journal_exists).expect_err("refus");
            assert_eq!(refused, EpochFileError::Damaged { path: path.clone() });
            assert_eq!(fs::read(&path).expect("lecture"), content);
        }
    }
}

#[test]
fn a_file_damaged_or_removed_after_the_opening_returns_no_epoch() {
    let path = fresh();
    let mut store = open(&path, false);
    store.next_epoch().expect("époque");
    store.next_epoch().expect("époque");
    let second = fs::read(&path).expect("lecture");
    for content in [b"abime".to_vec(), encode(Epoch(0)).into_bytes()] {
        fs::write(&path, content).expect("écriture");
        assert_eq!(store.next_epoch(), Err(EpochError::NotWritten));
    }
    fs::remove_file(&path).expect("retrait");
    assert_eq!(store.next_epoch(), Err(EpochError::NotWritten));
    fs::write(&path, second).expect("écriture");
    assert_eq!(store.next_epoch(), Ok(Epoch(2)));
}

#[test]
fn a_file_removed_before_the_first_epoch_is_not_recreated() {
    let path = fresh();
    fs::write(&path, encode(Epoch(3))).expect("écriture");
    let mut store = open(&path, true);
    fs::remove_file(&path).expect("retrait");
    assert_eq!(store.next_epoch(), Err(EpochError::NotWritten));
    assert!(!path.exists());
}

#[cfg(unix)]
#[test]
fn a_parent_that_cannot_be_opened_is_not_reported_synced() {
    let path = fresh().with_file_name("absent").join("link.epoch");
    let refused = SystemDisk.sync_parent(&path).expect_err("refus");
    assert_eq!(refused.kind(), io::ErrorKind::NotFound);
}

// Linux refuse `fsync` sur `/dev/null` : un échec que le disque réel ne provoque pas à la demande.
#[cfg(target_os = "linux")]
#[test]
fn a_refused_sync_is_reported() {
    let file = File::options()
        .write(true)
        .open("/dev/null")
        .expect("/dev/null");
    let refused = SystemDisk.sync(&file).expect_err("refus");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
}

// Unix seulement : ailleurs, un chemin sous un fichier peut être rendu comme absent.
#[cfg(unix)]
#[test]
fn a_path_that_cannot_be_examined_is_not_an_absent_file() {
    let parent = fresh();
    fs::write(&parent, "fichier").expect("écriture");
    let path = parent.join("link.epoch");
    let Err(refused) = stored(&path) else {
        panic!("refus");
    };
    let kind = io::ErrorKind::NotADirectory;
    assert_eq!(refused, EpochFileError::Io { path, kind });
}

#[test]
fn an_absent_file_is_created_only_without_a_journal() {
    let path = fresh();
    let refused = FileEpochStore::open(&path, true).expect_err("refus");
    assert_eq!(refused, EpochFileError::Missing { path: path.clone() });
    assert!(refused.to_string().contains("changer de clé partagée"));
    assert!(!path.exists());
    assert_eq!(open(&path, false).next_epoch(), Ok(Epoch(0)));
    assert_eq!(open(&path, true).next_epoch(), Ok(Epoch(1)));
}

#[test]
fn the_last_epoch_is_returned_once() {
    let path = fresh();
    fs::write(&path, encode(Epoch(u32::MAX - 1))).expect("écriture");
    let mut store = open(&path, true);
    assert_eq!(store.next_epoch(), Ok(Epoch(u32::MAX)));
    for _ in 0..2 {
        assert_eq!(store.next_epoch(), Err(EpochError::Exhausted));
    }
    drop(store);
    assert_eq!(open(&path, true).next_epoch(), Err(EpochError::Exhausted));
}

#[test]
fn a_second_opening_is_refused_while_the_first_lives() {
    let path = fresh();
    let first = open(&path, false);
    let refused = FileEpochStore::open(&path, false).expect_err("refus");
    assert_eq!(refused, EpochFileError::Locked { path: path.clone() });
    assert_eq!(
        reset(&path, true),
        Err(EpochFileError::Locked { path: path.clone() })
    );
    drop(first);
    open(&path, false);
}

/// Un processus lancé entre-temps partage le verrou tant qu'il n'a pas fini de démarrer : un
/// descripteur dupliqué en tient lieu.
#[cfg(unix)]
#[test]
fn the_lock_is_released_even_while_its_file_stays_open_elsewhere() {
    let path = fresh();
    let store = open(&path, false);
    let shared = store._lock.0.try_clone().expect("duplication");
    drop(store);
    open(&path, false);
    drop(shared);
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_is_refused_and_its_target_kept() {
    let path = fresh();
    let target = path.with_file_name("cible");
    fs::write(&target, encode(Epoch(3))).expect("écriture");
    std::os::unix::fs::symlink(&target, &path).expect("lien");
    let expected = EpochFileError::Symlink { path: path.clone() };
    assert_eq!(
        FileEpochStore::open(&path, true).expect_err("refus"),
        expected
    );
    assert_eq!(reset(&path, true), Err(expected));
    assert_eq!(
        fs::read_to_string(&target).expect("cible"),
        encode(Epoch(3))
    );
}

#[cfg(unix)]
#[test]
fn the_files_written_are_for_their_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let path = fresh();
    // Un reste d'écriture interrompue, lisible par tous, est remplacé et non réemployé.
    let leftover = path.with_file_name("link.epoch.new");
    fs::write(&leftover, "reste").expect("écriture");
    fs::set_permissions(&leftover, fs::Permissions::from_mode(0o666)).expect("mode");
    open(&path, false).next_epoch().expect("époque");
    for name in ["link.epoch", "link.epoch.lock"] {
        let mode = fs::metadata(path.with_file_name(name))
            .expect("fichier")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_reset_file_is_for_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let path = fresh();
    reset(&path, true).expect("reprise");
    let mode = fs::metadata(&path).expect("fichier").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn what_cannot_be_read_or_written_is_an_error_and_never_an_absent_file() {
    let path = fresh();
    fs::create_dir(&path).expect("dossier");
    let refused = FileEpochStore::open(&path, false).expect_err("refus");
    assert!(matches!(refused, EpochFileError::Io { .. }), "{refused:?}");

    // Sans dossier parent, le verrou ne se crée pas.
    let orphan = fresh().with_file_name("absent").join("link.epoch");
    let refused = FileEpochStore::open(&orphan, false).expect_err("refus");
    let kind = io::ErrorKind::NotFound;
    assert_eq!(refused, EpochFileError::Io { path: orphan, kind });

    let path = fresh();
    fs::create_dir_all(path.with_file_name("link.epoch.new").join("plein")).expect("dossier");
    let refused = reset(&path, true);
    assert!(
        matches!(refused, Err(EpochFileError::Io { .. })),
        "{refused:?}"
    );
    assert!(!path.exists());
}

#[test]
fn a_reset_recreates_only_a_missing_or_damaged_file() {
    let path = fresh();
    let nothing = EpochFileError::NothingToRecover { path: path.clone() };
    assert_eq!(reset(&path, false), Err(nothing));
    assert!(!path.exists());
    for (content, journal_exists) in [(None, true), (Some("abime"), true), (Some("abime"), false)] {
        let path = fresh();
        if let Some(content) = content {
            fs::write(&path, content).expect("écriture");
        }
        reset(&path, journal_exists).expect("reprise");
        assert_eq!(open(&path, true).next_epoch(), Ok(Epoch(1)));
        let healthy = EpochFileError::Healthy { path: path.clone() };
        assert_eq!(reset(&path, true), Err(healthy));
        assert_eq!(open(&path, true).next_epoch(), Ok(Epoch(2)));
    }
}

const CHILD: &str = "MX_NODE_EPOCH_CHILD";

/// Le processus que `a_killed_process_never_leads_to_a_repeated_epoch` lance et tue.
#[test]
#[ignore = "processus fils d'un autre test"]
fn child_takes_epochs() {
    let Some(path) = std::env::var_os(CHILD) else {
        return;
    };
    let path = PathBuf::from(path);
    let mut store = open(&path, path.with_file_name("journal").exists());
    let mut out = io::stdout();
    for _ in 0..10_000 {
        let epoch = store.next_epoch().expect("époque");
        writeln!(out, "\nepoch {}", epoch.0).expect("sortie");
        out.flush().expect("sortie");
    }
}

#[test]
fn a_killed_process_never_leads_to_a_repeated_epoch() {
    let path = fresh();
    let mut seen: Vec<u32> = Vec::new();
    for round in 0..40 {
        let mut child = Command::new(std::env::current_exe().expect("binaire de test"))
            .args(["--exact", "epoch::tests::child_takes_epochs"])
            .args(["--ignored", "--nocapture"])
            .env(CHILD, path.as_os_str())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("fils");
        let lines = BufReader::new(child.stdout.take().expect("sortie")).lines();
        let mut epochs = lines
            .map_while(Result::ok)
            .filter_map(|line| line.strip_prefix("epoch ")?.parse::<u32>().ok());
        // Au moins une époque, puis un nombre qui change : la mort tombe à des instants variés.
        let taken: Vec<u32> = epochs.by_ref().take(1 + round % 7).collect();
        child.kill().expect("arrêt");
        seen.extend(taken.iter().copied().chain(epochs));
        // Attendu avant l'assertion : le dossier n'est supprimé qu'une fois le fils fini.
        child.wait().expect("fin");
        assert!(
            !taken.is_empty(),
            "tour {round} : le fils n'a rien pris après {seen:?}"
        );
        // Le journal existe à partir du deuxième tour : un fichier perdu ne se recrée pas.
        fs::write(path.with_file_name("journal"), b"j").expect("journal");
    }
    assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
}
