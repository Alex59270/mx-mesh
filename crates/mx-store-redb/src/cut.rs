//! Coupures de courant et disque plein, sur un support en mémoire qui note ce que `redb` lui
//! demande. Un scénario tourne une fois ; les images laissées par les coupures se calculent
//! ensuite sur cette liste, puis chacune est ouverte comme un journal.
//!
//! Une coupure garde tout ce qui précède la dernière synchronisation. De chaque écriture
//! suivante, elle garde tout, rien, ou une partie des secteurs de 512 octets, chacun entier.
//! Un changement de taille non synchronisé peut être perdu. L'entrée du dossier, donc la
//! création et le renommage du fichier, n'est pas couverte.
//!
//! `MX_SEEDS=1000` élargit les essais à graines ; en dessous de 8, il est sans effet.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use mx_core::{Hlc, Operation, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_ports::Signer;
use redb::{BackendError, ReadableTableMetadata, StorageBackend};

use super::*;

const NODE: PublicKey = PublicKey([7; 32]);
const THEATRE: &str = "t1";
const SECTOR: usize = 512;
/// Graines essayées sans `MX_SEEDS`, et nombre de parts entre lesquelles elles se répartissent.
const SHARDS: u64 = 8;
/// Un point de coupure sur tant sert de départ aux coupures pendant la réouverture.
const RECOVERY_STRIDE: usize = 10;

#[derive(Debug, Clone)]
enum Change {
    Write(u64, Vec<u8>),
    Resize(u64),
    Sync,
}

fn resize(bytes: &mut Vec<u8>, length: u64) {
    bytes.resize(usize::try_from(length).expect("taille"), 0);
}

fn write_at(bytes: &mut Vec<u8>, offset: usize, data: &[u8]) {
    let end = offset + data.len();
    if bytes.len() < end {
        bytes.resize(end, 0);
    }
    bytes[offset..end].copy_from_slice(data);
}

fn apply(bytes: &mut Vec<u8>, change: &Change) {
    match change {
        Change::Write(offset, data) => {
            write_at(bytes, usize::try_from(*offset).expect("place"), data);
        }
        Change::Resize(length) => resize(bytes, *length),
        Change::Sync => {}
    }
}

/// SplitMix64.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// Ce que le disque porte d'une écriture que rien n'a forcée.
fn apply_unsynced(bytes: &mut Vec<u8>, change: &Change, draw: &mut Draw) {
    let kept = draw.next() % 3;
    match change {
        _ if kept == 0 => {}
        Change::Write(offset, data) if kept == 2 => {
            let mut at = usize::try_from(*offset).expect("place");
            let mut rest = data.as_slice();
            while !rest.is_empty() {
                let (sector, after) = rest.split_at(rest.len().min(SECTOR - at % SECTOR));
                if draw.next() % 2 == 0 {
                    write_at(bytes, at, sector);
                }
                at += sector.len();
                rest = after;
            }
        }
        change => apply(bytes, change),
    }
}

/// Images qu'une suite de coupures laisse, dans l'ordre des points.
struct Cuts<'a> {
    log: &'a [Change],
    durable: Vec<u8>,
    applied: usize,
}

impl<'a> Cuts<'a> {
    fn new(base: Vec<u8>, log: &'a [Change]) -> Self {
        Self {
            log,
            durable: base,
            applied: 0,
        }
    }

    /// Image d'une coupure après les `point` premiers changements. Les points vont croissant.
    fn at(&mut self, point: usize, draw: &mut Draw) -> Vec<u8> {
        let synced = self.log[..point]
            .iter()
            .rposition(|change| matches!(change, Change::Sync))
            .map_or(0, |last| last + 1);
        for change in &self.log[self.applied..synced.max(self.applied)] {
            apply(&mut self.durable, change);
        }
        self.applied = self.applied.max(synced);
        let mut image = self.durable.clone();
        for change in &self.log[self.applied..point] {
            apply_unsynced(&mut image, change, draw);
        }
        image
    }
}

#[derive(Debug)]
struct State {
    bytes: Vec<u8>,
    log: Vec<Change>,
    /// Changements encore acceptés avant que le disque soit plein.
    changes_left: usize,
    /// Longueur que le fichier ne peut pas dépasser.
    ceiling: u64,
}

/// Support de `redb` en mémoire.
#[derive(Debug, Clone)]
struct Disk(Arc<Mutex<State>>);

impl Disk {
    fn holding(bytes: Vec<u8>) -> Self {
        Self(Arc::new(Mutex::new(State {
            bytes,
            log: Vec::new(),
            changes_left: usize::MAX,
            ceiling: u64::MAX,
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().expect("verrou")
    }

    fn bytes(&self) -> Vec<u8> {
        self.state().bytes.clone()
    }

    fn log(&self) -> Vec<Change> {
        self.state().log.clone()
    }

    fn noted(&self) -> usize {
        self.state().log.len()
    }

    fn fill_after(&self, changes: usize) {
        self.state().changes_left = changes;
    }

    fn make_room(&self) {
        let mut state = self.state();
        state.changes_left = usize::MAX;
        state.ceiling = u64::MAX;
    }

    fn accept(&self, change: Change, end: u64) -> Result<(), BackendError> {
        let mut state = self.state();
        if state.changes_left == 0 || end > state.ceiling {
            return Err(BackendError::Io(ErrorKind::StorageFull.into()));
        }
        state.changes_left -= 1;
        apply(&mut state.bytes, &change);
        state.log.push(change);
        Ok(())
    }
}

impl StorageBackend for Disk {
    fn len(&self) -> Result<u64, BackendError> {
        Ok(u64::try_from(self.state().bytes.len()).expect("taille"))
    }

    fn read(&self, offset: u64, out: &mut [u8]) -> Result<(), BackendError> {
        let state = self.state();
        let from = usize::try_from(offset).expect("place");
        let held = state
            .bytes
            .get(from..from + out.len())
            .ok_or_else(|| BackendError::Io(ErrorKind::UnexpectedEof.into()))?;
        out.copy_from_slice(held);
        Ok(())
    }

    fn set_len(&self, len: u64) -> Result<(), BackendError> {
        self.accept(Change::Resize(len), len)
    }

    fn sync_data(&self) -> Result<(), BackendError> {
        self.state().log.push(Change::Sync);
        Ok(())
    }

    fn write(&self, offset: u64, data: &[u8]) -> Result<(), BackendError> {
        let end = offset + u64::try_from(data.len()).expect("taille");
        self.accept(Change::Write(offset, data.to_vec()), end)
    }
}

/// Fichier non vide que l'ouverture exige à son chemin : le support en mémoire prend sa place.
#[derive(Debug)]
struct Stand(PathBuf);

impl Stand {
    fn new() -> Self {
        static STANDS: AtomicUsize = AtomicUsize::new(0);
        let number = STANDS.fetch_add(1, Ordering::Relaxed);
        let name = format!("mx-cut-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::write(&path, [0]).expect("fichier");
        Self(path)
    }

    fn open(&self, disk: &Disk) -> Result<RedbStore, RedbOpenError> {
        let lock = File::open(&self.0).expect("verrou");
        RedbStore::open_locked(&self.0, lock, THEATRE, NODE, &|_| {
            Gate::over(Box::new(disk.clone()))
        })
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Journal neuf tel que sa mise en place le laisse : forcé en entier sur le disque.
fn created() -> Vec<u8> {
    let disk = Disk::holding(Vec::new());
    let database = Database::builder()
        .create_with_backend(disk.clone())
        .expect("redb");
    initialise(&database, THEATRE, NODE).expect("tables");
    drop(database);
    disk.bytes()
}

fn signed(entity: &str, ms: u64, payload: Vec<u8>) -> VerifiedOp {
    let signer = Ed25519Signer::from_seed([1; 32]);
    let op = Operation::new(
        entity.parse().expect("nom"),
        Vec::new(),
        Hlc::default().local_write(UnixMillis(ms)).expect("horloge"),
        signer.public_key(),
        Priority::Routine,
        payload,
    )
    .expect("opération");
    open(seal(&op, &signer).expect("scellement")).expect("ouverture")
}

fn registry((name, payload): (EntityName, Vec<u8>), ms: u64) -> VerifiedOp {
    signed(name.as_str(), ms, payload)
}

const OBS: &str = "/t1/c1/obs/pos/a";

enum Step {
    Insert(Box<VerifiedOp>),
    RemoveObs,
}

fn insert(op: VerifiedOp) -> Step {
    Step::Insert(Box::new(op))
}

/// Lots du scénario, un par validation : enrôlement, révocation, `state`, `obs`, `obs` qui la
/// remplace, retrait de l'`obs`, puis un lot qui agrandit le fichier.
fn batches() -> Vec<Vec<Step>> {
    let member = Ed25519Signer::from_seed([2; 32]).public_key();
    let enrolment = mx_registry::enrolment(THEATRE, &member).expect("enrôlement");
    let revocation =
        mx_registry::revocation(THEATRE, &member, Hlc::from_raw(100)).expect("révocation");
    let large = (0..48_u64).map(|n| {
        let entity = format!("/t1/c1/state/track/{n}");
        insert(signed(&entity, 20 + n, vec![0xAB; 16 * 1024]))
    });
    let mut last: Vec<Step> = large.collect();
    last.push(insert(signed(OBS, 90, vec![3])));
    vec![
        vec![insert(registry(enrolment, 1))],
        vec![insert(registry(revocation, 2))],
        vec![insert(signed("/t1/c1/state/track/a", 3, vec![1]))],
        vec![insert(signed(OBS, 4, vec![1]))],
        vec![insert(signed(OBS, 5, vec![2]))],
        vec![Step::RemoveObs],
        last,
    ]
}

fn play(store: &mut impl Store, batch: &[Step]) {
    for step in batch {
        match step {
            Step::Insert(op) => {
                assert_eq!(store.insert(VerifiedOp::clone(op)), Ok(Inserted::New));
            }
            Step::RemoveObs => {
                let entity: EntityName = OBS.parse().expect("nom");
                assert_eq!(store.remove_obs(&entity), Ok(()));
            }
        }
    }
}

type Held = BTreeSet<OpId>;

fn held(store: &impl Store) -> Held {
    let keys = store.sync_keys(None, usize::MAX).expect("clés");
    keys.into_iter().map(|key| key.id).collect()
}

/// Ce que `journal` porte, une ligne par opération : une ligne en trop serait un lot mélangé que
/// la lecture cache.
fn read_back(journal: &RedbStore) -> Held {
    let read = journal.database.begin_read().expect("lecture");
    let table = read.open_table(OPERATIONS).expect("table");
    let held = held(journal);
    let rows = table.len().expect("lignes");
    assert_eq!(rows, u64::try_from(held.len()).expect("taille"), "lignes");
    held
}

/// Ce qu'on doit lire après 0, 1, … validations, calculé par le journal en mémoire.
fn states(batches: &[Vec<Step>]) -> Vec<Held> {
    let mut memory = MemStore::new();
    let mut states = vec![held(&memory)];
    for batch in batches {
        play(&mut memory, batch);
        states.push(held(&memory));
    }
    states
}

/// Le scénario tourné une fois.
struct Run {
    base: Vec<u8>,
    log: Vec<Change>,
    /// Longueur de `log` quand chaque validation a rendu `Ok`.
    committed: Vec<usize>,
    states: Vec<Held>,
}

impl Run {
    /// Image d'un processus tué après les `point` premiers changements : rien n'est perdu.
    fn image_after(&self, point: usize) -> Vec<u8> {
        let mut image = self.base.clone();
        for change in &self.log[..point] {
            apply(&mut image, change);
        }
        image
    }

    fn new(stand: &Stand) -> Self {
        let batches = batches();
        let base = created();
        let disk = Disk::holding(base.clone());
        let mut store = stand.open(&disk).expect("journal");
        let mut committed = Vec::new();
        for batch in &batches {
            play(&mut store, batch);
            assert_eq!(store.commit(), Ok(()));
            committed.push(disk.noted());
        }
        drop(store);
        let log = disk.log();
        let [.., before, after] = committed[..] else {
            panic!("moins de deux validations");
        };
        assert!(
            log[before..after]
                .iter()
                .any(|change| matches!(change, Change::Resize(_))),
            "le dernier lot n'agrandit pas le fichier"
        );
        Self {
            base,
            log,
            committed,
            states: states(&batches),
        }
    }

    /// Ce qu'une coupure au point `point` a le droit de laisser : la dernière validation rendue
    /// `Ok`, ou le lot suivant entier.
    fn allowed(&self, point: usize) -> &[Held] {
        let done = self.committed.iter().filter(|&&at| at <= point).count();
        &self.states[done..self.states.len().min(done + 2)]
    }
}

/// Dit où l'essai en était quand il a échoué, même par une panique de `redb`.
struct At {
    seed: u64,
    point: usize,
    second: Option<usize>,
}

impl Drop for At {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let Self {
                seed,
                point,
                second,
            } = self;
            match second {
                None => eprintln!("échec : graine {seed}, point {point}, niveau 1"),
                Some(second) => {
                    eprintln!(
                        "échec : graine {seed}, point {point}, puis point {second}, niveau 2"
                    );
                }
            }
        }
    }
}

fn seeds(shard: u64) -> impl Iterator<Item = u64> {
    let count = std::env::var("MX_SEEDS").map_or(SHARDS, |n| n.parse().expect("MX_SEEDS"));
    (shard..count.max(SHARDS)).step_by(usize::try_from(SHARDS).expect("parts"))
}

fn cut_at_every_point(shard: u64) {
    let stand = Stand::new();
    let run = Run::new(&stand);
    for seed in seeds(shard) {
        let mut draw = Draw(seed);
        let mut cuts = Cuts::new(run.base.clone(), &run.log);
        for point in 0..=run.log.len() {
            let _at = At {
                seed,
                point,
                second: None,
            };
            let disk = Disk::holding(cuts.at(point, &mut draw));
            let journal = stand.open(&disk).expect("le journal s'ouvre");
            let found = read_back(&journal);
            assert!(run.allowed(point).contains(&found), "{found:?}");
        }
    }
}

/// Coupe la réouverture des images d'un point sur [`RECOVERY_STRIDE`], à chacun de ses points.
/// Une fois cette réouverture réussie, ce qu'elle a rendu ne change plus.
fn cut_during_every_recovery(shard: u64) {
    let stand = Stand::new();
    let run = Run::new(&stand);
    for seed in seeds(shard) {
        let mut draw = Draw(seed);
        let mut cuts = Cuts::new(run.base.clone(), &run.log);
        let first = usize::try_from(seed).expect("graine") % RECOVERY_STRIDE;
        for point in (first..=run.log.len()).step_by(RECOVERY_STRIDE) {
            let at = At {
                seed,
                point,
                second: None,
            };
            let image = cuts.at(point, &mut draw);
            let disk = Disk::holding(image.clone());
            let journal = stand.open(&disk).expect("le journal s'ouvre");
            let opened = disk.noted();
            let returned = read_back(&journal);
            assert!(run.allowed(point).contains(&returned), "{returned:?}");
            drop(journal);
            drop(at);

            let recovery = disk.log();
            let mut again = Cuts::new(image, &recovery);
            for second in 0..=recovery.len() {
                let _at = At {
                    seed,
                    point,
                    second: Some(second),
                };
                let disk = Disk::holding(again.at(second, &mut draw));
                let journal = stand.open(&disk).expect("le journal s'ouvre");
                let found = read_back(&journal);
                if second < opened {
                    assert!(run.allowed(point).contains(&found), "{found:?}");
                } else {
                    assert_eq!(found, returned);
                }
            }
        }
    }
}

macro_rules! per_seed {
    ($name:ident, $check:ident) => {
        mod $name {
            #[test]
            fn seed_0() {
                super::$check(0);
            }
            #[test]
            fn seed_1() {
                super::$check(1);
            }
            #[test]
            fn seed_2() {
                super::$check(2);
            }
            #[test]
            fn seed_3() {
                super::$check(3);
            }
            #[test]
            fn seed_4() {
                super::$check(4);
            }
            #[test]
            fn seed_5() {
                super::$check(5);
            }
            #[test]
            fn seed_6() {
                super::$check(6);
            }
            #[test]
            fn seed_7() {
                super::$check(7);
            }
        }
    };
}

per_seed!(
    a_cut_at_any_point_leaves_the_last_commit_or_the_whole_next_one,
    cut_at_every_point
);
per_seed!(
    a_cut_during_the_recovery_of_a_cut_loses_nothing,
    cut_during_every_recovery
);

/// Journal fermé qui porte tous les lots sauf le dernier, et ce dernier lot.
fn before_the_last_batch(stand: &Stand) -> (Vec<u8>, Vec<Step>, Vec<Held>) {
    let mut batches = batches();
    let states = states(&batches);
    let last = batches.pop().expect("lot");
    let disk = Disk::holding(created());
    let mut store = stand.open(&disk).expect("journal");
    for batch in &batches {
        play(&mut store, batch);
        assert_eq!(store.commit(), Ok(()));
    }
    drop(store);
    (disk.bytes(), last, states)
}

/// Le disque de `store` refuse d'écrire : la validation échoue et reste en échec même la place
/// rendue. Le journal rouvert porte l'ancien état ou le lot entier, et accepte d'écrire.
fn check_that_it_writes_again(
    stand: &Stand,
    disk: &Disk,
    mut store: RedbStore,
    batch: &[Step],
    states: &[Held],
    case: &str,
) {
    let [.., before, after] = states else {
        panic!("moins de deux états");
    };
    let refused = store.commit();
    assert!(
        matches!(refused, Err(StoreError::Backend(_))),
        "{case} : {refused:?}"
    );
    disk.make_room();
    let refused = store.commit();
    assert!(
        matches!(refused, Err(StoreError::Backend(_))),
        "{case}, place rendue : {refused:?}"
    );
    drop(store);

    let disk = Disk::holding(disk.bytes());
    let mut store = stand.open(&disk).expect("place rendue");
    let found = read_back(&store);
    assert!(found == *before || found == *after, "{case} : {found:?}");
    if found == *before {
        play(&mut store, batch);
        assert_eq!(store.commit(), Ok(()), "{case}");
    }
    drop(store);
    let store = stand.open(&Disk::holding(disk.bytes())).expect("journal");
    assert_eq!(read_back(&store), *after, "{case}");
}

#[test]
fn a_full_disk_stops_the_journal_and_it_writes_again_once_reopened_with_room() {
    let stand = Stand::new();
    let (image, batch, states) = before_the_last_batch(&stand);
    let prepared = || {
        let disk = Disk::holding(image.clone());
        let mut store = stand.open(&disk).expect("journal");
        play(&mut store, &batch);
        (disk, store)
    };

    let (disk, mut store) = prepared();
    let start = disk.noted();
    assert_eq!(store.commit(), Ok(()));
    let changes = disk.log()[start..]
        .iter()
        .filter(|change| !matches!(change, Change::Sync))
        .count();
    drop(store);
    assert!(changes > 1, "{changes}");

    for accepted in 0..changes {
        let (disk, store) = prepared();
        disk.fill_after(accepted);
        let case = format!("plein après {accepted} changements");
        check_that_it_writes_again(&stand, &disk, store, &batch, &states, &case);
    }

    let (disk, store) = prepared();
    let length = disk.len().expect("taille");
    disk.state().ceiling = length;
    let case = "fichier qui ne peut pas grandir";
    check_that_it_writes_again(&stand, &disk, store, &batch, &states, case);
}

#[test]
fn an_opening_on_a_full_disk_is_an_access_error_and_a_later_one_succeeds() {
    let stand = Stand::new();
    let run = Run::new(&stand);
    let &last = run.committed.last().expect("validation");
    let closed = run.image_after(run.log.len());
    // Arrêt sans fermeture : l'ouverture doit réparer.
    let killed = run.image_after(last);
    let expected = run.states.last().expect("état");

    for (case, image) in [("fermé", closed), ("arrêté", killed)] {
        let opening = Disk::holding(image.clone());
        let store = stand.open(&opening).expect("journal");
        let changes = opening
            .log()
            .iter()
            .filter(|change| !matches!(change, Change::Sync))
            .count();
        drop(store);
        assert!(changes > 0, "{case} : une ouverture écrit");

        for accepted in 0..changes {
            let disk = Disk::holding(image.clone());
            disk.fill_after(accepted);
            let refused = stand.open(&disk);
            assert!(
                matches!(refused, Err(RedbOpenError::Io(ErrorKind::StorageFull))),
                "{case}, plein après {accepted} changements : {refused:?}"
            );
            drop(refused);
            disk.make_room();
            let store = stand
                .open(&Disk::holding(disk.bytes()))
                .expect("place rendue");
            assert_eq!(&read_back(&store), expected, "{case}, {accepted}");
        }
    }
}
