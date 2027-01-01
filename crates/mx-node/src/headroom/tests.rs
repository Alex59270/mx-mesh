use std::cell::RefCell;
use std::rc::Rc;

use super::*;

const MIO: u64 = 1024 * 1024;
const GIO: u64 = 1024 * MIO;

/// Ce que la machine factice répond ; `None` : la lecture échoue.
#[derive(Clone, Copy)]
struct Readings {
    disk: Option<(u64, u64)>,
    memory: Option<(u64, u64)>,
}

/// Une machine dont tout va bien : 1 Gio libre, journal de 1 Mio, 1 Gio dont la moitié libre.
const AMPLE: Readings = Readings {
    disk: Some((GIO, MIO)),
    memory: Some((GIO, 512 * MIO)),
};

#[derive(Clone)]
struct Fake(Rc<RefCell<Readings>>);

fn refused() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

impl Machine for Fake {
    fn disk(&mut self, journal: &Path) -> io::Result<Disk> {
        assert_eq!(journal, Path::new("j"));
        let (free, size) = self.0.borrow().disk.ok_or_else(refused)?;
        Ok(Disk {
            free: Bytes(free),
            journal: Bytes(size),
        })
    }

    fn memory(&mut self) -> io::Result<Memory> {
        let (total, available) = self.0.borrow().memory.ok_or_else(refused)?;
        Ok(Memory {
            total: Bytes(total),
            available: Bytes(available),
        })
    }
}

/// Une veille sur la machine factice, dont le journal est son nombre d'opérations.
struct Watch {
    readings: Rc<RefCell<Readings>>,
    headroom: Headroom<'static, usize>,
    operations: usize,
}

impl Watch {
    fn new(readings: Readings) -> Self {
        let readings = Rc::new(RefCell::new(readings));
        Self {
            headroom: Headroom::new(Fake(readings.clone()), |operations| *operations),
            readings,
            operations: 7,
        }
    }

    fn set(&self, readings: Readings) {
        *self.readings.borrow_mut() = readings;
    }

    /// Les lignes écrites à `now`.
    fn at(&mut self, now: u64) -> Vec<String> {
        let mut report = Vec::new();
        self.headroom
            .say(Millis(now), Path::new("j"), &self.operations, &mut report);
        String::from_utf8(report)
            .expect("UTF-8")
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn disk(free: u64, journal: u64) -> Readings {
    Readings {
        disk: Some((free, journal)),
        ..AMPLE
    }
}

#[test]
fn the_disk_is_said_one_byte_under_64_mio_and_not_at_it() {
    assert!(Watch::new(disk(64 * MIO, MIO)).at(0).is_empty());
    assert_eq!(
        Watch::new(disk(64 * MIO - 1, MIO)).at(0),
        [
            "mx-node : AVIS disque : 67108863 octets libres, avis sous 67108864 ; journal \"j\", \
             7 opérations ; libérer de la place sur ce disque sans toucher au journal"
        ]
    );
}

#[test]
fn a_journal_over_64_mio_is_the_disk_threshold() {
    let journal = 100 * MIO;
    assert!(Watch::new(disk(journal, journal)).at(0).is_empty());
    let said = Watch::new(disk(journal - 1, journal)).at(0);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("104857599 octets libres, avis sous 104857600 ;"),
        "{said:?}"
    );
}

fn memory(total: u64, available: u64) -> Readings {
    Readings {
        memory: Some((total, available)),
        ..AMPLE
    }
}

#[test]
fn the_memory_is_said_under_128_mio_on_a_small_machine() {
    assert!(Watch::new(memory(GIO, 128 * MIO)).at(0).is_empty());
    assert_eq!(
        Watch::new(memory(GIO, 128 * MIO - 1)).at(0),
        [
            "mx-node : AVIS mémoire : 134217727 octets disponibles sur 1073741824, avis sous \
             134217728 ; journal \"j\", 7 opérations ; arrêter d'autres programmes ou prévoir \
             une machine avec plus de mémoire"
        ]
    );
}

#[test]
fn the_memory_is_said_under_a_tenth_of_a_large_machine() {
    let tenth = 8 * GIO / 10;
    assert!(Watch::new(memory(8 * GIO, tenth)).at(0).is_empty());
    let said = Watch::new(memory(8 * GIO, tenth - 1)).at(0);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains(&format!("avis sous {tenth} ;")),
        "{said:?}"
    );
}

/// 1 500 octets par opération : la moitié de 3 000 000 d'octets en porte 1 000.
#[test]
fn a_journal_too_large_to_restart_is_said_over_half_the_memory() {
    // Toute la mémoire factice est disponible, mais reste sous le plancher de 128 Mio : seul
    // l'avis de redémarrage est regardé.
    let restart = |total, operations| {
        let mut watch = Watch::new(memory(total, total));
        watch.operations = operations;
        watch
            .at(0)
            .into_iter()
            .filter(|line| line.contains("redémarrage"))
            .collect::<Vec<_>>()
    };
    assert!(restart(3_000_000, 1_000).is_empty());
    assert_eq!(
        restart(2_999_999, 1_000),
        [
            "mx-node : AVIS redémarrage : 1500000 octets estimés pour recharger le journal, seuil \
             1499999 (la moitié des 2999999 de la machine) ; journal \"j\", 1000 opérations ; le \
             prochain démarrage risque d'échouer : ne pas arrêter le nœud sans besoin, prévoir \
             une machine avec plus de mémoire"
        ]
    );
}

/// Vrai pour chaque instant de `times` où un avis est écrit, les lectures restant les mêmes.
fn said_at(watch: &mut Watch, times: &[u64]) -> Vec<u64> {
    times
        .iter()
        .copied()
        .filter(|now| !watch.at(*now).is_empty())
        .collect()
}

#[test]
fn the_machine_is_read_at_the_start_then_every_10_s() {
    let mut watch = Watch::new(AMPLE);
    assert!(watch.at(500).is_empty());
    watch.set(disk(0, MIO));
    assert!(watch.at(10_499).is_empty(), "lu avant 10 s");
    assert_eq!(watch.at(10_500).len(), 1);
}

#[test]
fn a_lasting_shortage_is_said_again_every_60_s() {
    let mut watch = Watch::new(disk(0, MIO));
    let every_10_s: Vec<u64> = (0..=13).map(|step| step * 10_000).collect();
    assert_eq!(said_at(&mut watch, &every_10_s), [0, 60_000, 120_000]);
}

/// Seuil de 64 Mio, levé à 10 % au-dessus, soit 73 819 750 octets.
#[test]
fn a_shortage_ends_10_percent_above_the_threshold_and_comes_back() {
    let ended = 64 * MIO + 64 * MIO / 10;
    let mut watch = Watch::new(disk(0, MIO));
    assert_eq!(watch.at(0).len(), 1);
    // Entre le seuil et la marge, l'avis dure.
    watch.set(disk(ended - 1, MIO));
    assert_eq!(said_at(&mut watch, &[10_000, 60_000]), [60_000]);
    watch.set(disk(ended, MIO));
    assert_eq!(said_at(&mut watch, &[120_000, 180_000]), [] as [u64; 0]);
    // Une fois levé, la bande de la marge ne le relance pas.
    watch.set(disk(64 * MIO, MIO));
    assert!(watch.at(190_000).is_empty());
    watch.set(disk(64 * MIO - 1, MIO));
    assert_eq!(watch.at(200_000).len(), 1);
}

/// Un avis levé puis retrouvé est dit sans attendre les 60 s.
#[test]
fn a_shortage_that_comes_back_is_said_at_once() {
    let mut watch = Watch::new(disk(0, MIO));
    assert_eq!(watch.at(0).len(), 1);
    watch.set(AMPLE);
    assert!(watch.at(10_000).is_empty());
    watch.set(disk(0, MIO));
    assert_eq!(watch.at(20_000).len(), 1);
}

#[test]
fn memory_and_restart_shortages_are_repeated_and_ended_like_the_disk() {
    let mut watch = Watch::new(memory(3_000_000, 0));
    watch.operations = 1_100;
    let both = watch.at(0);
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(watch.at(10_000).is_empty());
    assert_eq!(watch.at(60_000), both);
    // 1 500 000 octets à porter : levé quand la moitié de la mémoire en vaut 1 650 000.
    watch.operations = 1_000;
    watch.set(memory(3_299_998, GIO));
    let said = watch.at(120_000);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("redémarrage"), "{said:?}");
    watch.set(memory(3_300_000, GIO));
    assert!(watch.at(180_000).is_empty());
}

#[test]
fn an_unreadable_disk_or_memory_is_said_once() {
    let mut watch = Watch::new(Readings {
        disk: None,
        memory: None,
    });
    let error = refused();
    assert_eq!(
        watch.at(0),
        [
            format!(
                "mx-node : place libre illisible pour le journal \"j\" ({error}) : pas d'avis sur \
                 le disque tant que la lecture échoue ; le nœud continue"
            ),
            format!(
                "mx-node : mémoire de la machine illisible ({error}) : pas d'avis sur la mémoire \
                 ni sur le redémarrage tant que la lecture échoue ; le nœud continue"
            ),
        ]
    );
    for now in [10_000, 60_000, 120_000] {
        assert!(watch.at(now).is_empty());
    }
    // La lecture revenue, l'avis aussi ; une panne suivante n'est pas redite.
    watch.set(disk(0, MIO));
    assert_eq!(watch.at(130_000).len(), 1);
    watch.set(Readings {
        disk: None,
        ..AMPLE
    });
    assert!(watch.at(140_000).is_empty());
}

#[test]
fn this_machine_gives_real_values() {
    let journal = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let disk = SystemMachine.disk(&journal).expect("disque");
    assert!(disk.free.0 > MIO, "{disk:?}");
    let length = std::fs::metadata(&journal).expect("fichier").len();
    assert_eq!(disk.journal, Bytes(length));
    let memory = SystemMachine.memory().expect("mémoire");
    assert!(memory.available.0 > MIO, "{memory:?}");
    assert!(memory.total.0 >= memory.available.0, "{memory:?}");
}

#[test]
fn meminfo_is_read_in_kibibytes() {
    let memory = parse_meminfo(
        "MemTotal:        1000 kB\nMemFree:          10 kB\nMemAvailable:     300 kB\n",
    )
    .expect("lu");
    assert_eq!(memory.total, Bytes(1_024_000));
    assert_eq!(memory.available, Bytes(307_200));
    for missing in [
        "MemTotal: 1000 kB\n",
        "MemAvailable: 300 kB\n",
        "MemTotal: x kB\nMemAvailable: 300 kB\n",
    ] {
        let error = parse_meminfo(missing).expect_err(missing);
        assert_eq!(error.kind(), io::ErrorKind::InvalidData, "{missing}");
    }
}

#[test]
fn a_headroom_is_named_when_debugged() {
    let watch = Watch::new(AMPLE);
    assert_eq!(format!("{:?}", watch.headroom), "Headroom { .. }");
}
