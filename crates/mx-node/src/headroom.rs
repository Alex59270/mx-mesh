//! L'avis avant que le disque ou la mémoire manquent. Il n'écrit que dans la sortie des messages :
//! rien n'est refusé, effacé ni retardé.

use std::io::{self, Write};
use std::path::Path;

use matrix::mx_core::Millis;

use crate::run::say;

/// Une taille en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bytes(pub u64);

/// Le disque qui porte le journal.
#[derive(Debug, Clone, Copy)]
pub struct Disk {
    /// Place libre pour un utilisateur ordinaire.
    pub free: Bytes,
    /// Longueur du fichier du journal.
    pub journal: Bytes,
}

/// La mémoire de la machine.
#[derive(Debug, Clone, Copy)]
pub struct Memory {
    pub total: Bytes,
    pub available: Bytes,
}

/// Les lectures de la machine.
pub trait Machine {
    /// # Errors
    ///
    /// Si le système ne donne pas la place libre ou la longueur du fichier `journal`.
    fn disk(&mut self, journal: &Path) -> io::Result<Disk>;

    /// # Errors
    ///
    /// Si le système ne donne pas la mémoire.
    fn memory(&mut self) -> io::Result<Memory>;
}

/// La machine où tourne le programme.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemMachine;

impl Machine for SystemMachine {
    fn disk(&mut self, journal: &Path) -> io::Result<Disk> {
        // Le fichier, et non son dossier : un journal qui est un lien est sur le disque visé.
        let system = rustix::fs::statvfs(journal)?;
        Ok(Disk {
            free: Bytes(system.f_bavail.saturating_mul(system.f_frsize)),
            journal: Bytes(std::fs::metadata(journal)?.len()),
        })
    }

    fn memory(&mut self) -> io::Result<Memory> {
        parse_meminfo(&std::fs::read_to_string("/proc/meminfo")?)
    }
}

/// Lit `MemTotal` et `MemAvailable`, que `/proc/meminfo` compte en Kio.
fn parse_meminfo(text: &str) -> io::Result<Memory> {
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.split_whitespace().next())
            .and_then(|value| value.parse::<u64>().ok())
            .map(|kibibytes| Bytes(kibibytes.saturating_mul(1_024)))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("/proc/meminfo sans {name}"),
                )
            })
    };
    Ok(Memory {
        total: field("MemTotal:")?,
        available: field("MemAvailable:")?,
    })
}

/// Plancher du seuil du disque.
const DISK_FLOOR: u64 = 64 * 1024 * 1024;

/// Plancher du seuil de la mémoire disponible.
const MEMORY_FLOOR: u64 = 128 * 1024 * 1024;
/// Octets par opération au pic de l'ouverture du journal, mesurés sur PC.
const OPENING_BYTES: u64 = 1_500;

/// Intervalle entre deux lectures de la machine.
const PERIOD: Millis = Millis(10_000);
/// Intervalle entre deux avis d'un manque qui dure.
const REPEAT: Millis = Millis(60_000);

/// Un avis : levé sous son seuil, fini à 10 % au-dessus.
#[derive(Debug, Default)]
struct Alarm {
    /// Le dernier avis écrit, `None` hors d'un manque.
    said: Option<Millis>,
}

impl Alarm {
    /// Vrai s'il faut écrire l'avis à `now`.
    fn speaks(&mut self, now: Millis, value: u64, threshold: u64) -> bool {
        let limit = match self.said {
            Some(_) => threshold.saturating_add(threshold / 10),
            None => threshold,
        };
        if value >= limit {
            self.said = None;
            return false;
        }
        if self
            .said
            .is_some_and(|said| now.0.saturating_sub(said.0) < REPEAT.0)
        {
            return false;
        }
        self.said = Some(now);
        true
    }
}

/// Ce qui reste avant que le disque ou la mémoire manquent au journal `S`.
pub struct Headroom<'a, S> {
    machine: Box<dyn Machine + 'a>,
    operations: fn(&S) -> usize,
    /// La dernière lecture de la machine.
    read: Option<Millis>,
    disk: Alarm,
    memory: Alarm,
    restart: Alarm,
    disk_unread: bool,
    memory_unread: bool,
}

impl<S> std::fmt::Debug for Headroom<'_, S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Headroom").finish_non_exhaustive()
    }
}

impl<'a, S> Headroom<'a, S> {
    /// `operations` rend le nombre d'opérations du journal.
    pub fn new(machine: impl Machine + 'a, operations: fn(&S) -> usize) -> Self {
        Self {
            machine: Box::new(machine),
            operations,
            read: None,
            disk: Alarm::default(),
            memory: Alarm::default(),
            restart: Alarm::default(),
            disk_unread: false,
            memory_unread: false,
        }
    }

    /// Au premier appel puis toutes les [`PERIOD`], lit la machine et écrit les avis dus. Un
    /// manque qui dure est redit toutes les [`REPEAT`] ; une lecture impossible est dite une
    /// seule fois. `now` est le temps monotone.
    pub(crate) fn say(&mut self, now: Millis, journal: &Path, store: &S, report: &mut dyn Write) {
        if self
            .read
            .is_some_and(|read| now.0.saturating_sub(read.0) < PERIOD.0)
        {
            return;
        }
        self.read = Some(now);
        let operations = (self.operations)(store);
        let at = format!("journal {journal:?}, {operations} opérations");
        match self.machine.disk(journal) {
            Ok(disk) => self.say_disk(now, disk, &at, report),
            Err(error) if !self.disk_unread => {
                self.disk_unread = true;
                say(
                    report,
                    &format!(
                        "place libre illisible pour le journal {journal:?} ({error}) : pas d'avis \
                         sur le disque tant que la lecture échoue ; le nœud continue"
                    ),
                );
            }
            Err(_) => {}
        }
        match self.machine.memory() {
            Ok(memory) => {
                self.say_memory(now, memory, &at, report);
                self.say_restart(now, memory.total, operations, &at, report);
            }
            Err(error) if !self.memory_unread => {
                self.memory_unread = true;
                say(
                    report,
                    &format!(
                        "mémoire de la machine illisible ({error}) : pas d'avis sur la mémoire ni \
                         sur le redémarrage tant que la lecture échoue ; le nœud continue"
                    ),
                );
            }
            Err(_) => {}
        }
    }

    fn say_disk(&mut self, now: Millis, disk: Disk, at: &str, report: &mut dyn Write) {
        let free = disk.free.0;
        let threshold = disk.journal.0.max(DISK_FLOOR);
        if self.disk.speaks(now, free, threshold) {
            say(
                report,
                &format!(
                    "AVIS disque : {free} octets libres, avis sous {threshold} ; {at} ; libérer \
                     de la place sur ce disque sans toucher au journal"
                ),
            );
        }
    }

    fn say_memory(&mut self, now: Millis, memory: Memory, at: &str, report: &mut dyn Write) {
        let (available, total) = (memory.available.0, memory.total.0);
        let threshold = (total / 10).max(MEMORY_FLOOR);
        if self.memory.speaks(now, available, threshold) {
            say(
                report,
                &format!(
                    "AVIS mémoire : {available} octets disponibles sur {total}, avis sous \
                     {threshold} ; {at} ; arrêter d'autres programmes ou prévoir une machine avec \
                     plus de mémoire"
                ),
            );
        }
    }

    fn say_restart(
        &mut self,
        now: Millis,
        total: Bytes,
        operations: usize,
        at: &str,
        report: &mut dyn Write,
    ) {
        let need = u64::try_from(operations)
            .unwrap_or(u64::MAX)
            .saturating_mul(OPENING_BYTES);
        let half = total.0 / 2;
        if self.restart.speaks(now, half, need) {
            say(
                report,
                &format!(
                    "AVIS redémarrage : {need} octets estimés pour recharger le journal, seuil \
                     {half} (la moitié des {} de la machine) ; {at} ; le prochain démarrage \
                     risque d'échouer : ne pas arrêter le nœud sans besoin, prévoir une machine \
                     avec plus de mémoire",
                    total.0
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests;
