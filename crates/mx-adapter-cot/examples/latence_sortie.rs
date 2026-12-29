//! Délai entre la publication par le moteur et l'arrivée de l'événement au serveur TAK (#638), et
//! coût du fil du client. Vrai client, serveur TLS local sur un port choisi par le système. Linux.
//!
//! - `latence <secondes> <graine>` : un événement à la fois, à un instant tiré au hasard après
//!   l'arrivée du précédent. Une ligne `ECH <microsecondes>` par événement.
//! - `charge <secondes> <période en ms>` : un événement par période, 64 entités à tour de rôle.
//!   Mêmes lignes, puis le coût du fil.
//! - `repos <secondes> <avec|sans>` : connecté, rien à écrire ni à lire, avec ou sans publication.
//!
//! Le chronomètre part à l'appel de `Adapter::publish`, ce que le nœud fait à chaque valeur
//! retenue, et s'arrête quand le serveur a déchiffré l'événement : il compte le chiffrement, la
//! boucle locale et le déchiffrement, pas le réseau, ni le moteur avant `publish`.

#[path = "../tests/common/pki.rs"]
#[expect(dead_code, reason = "certificats partagés, pris en partie")]
mod pki;
#[path = "../tests/common/server.rs"]
#[expect(dead_code, reason = "faux serveur partagé, pris en partie")]
mod server;

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mx_adapter_cot::{
    ConnectionId, CotAdapter, CotLimits, CotObservation, CotStream, CotType, EntityArea, Latitude,
    Longitude, Uid,
};
use mx_core::{Hlc, UnixMillis};
use mx_ports::{Adapter, EntityUpdate};
use mx_store_mem::MemStore;
use pki::Authority;
use server::*;

/// Entités de la charge : assez pour qu'aucune valeur n'en remplace une autre en attente.
const ENTITIES: u64 = 64;

fn wall() -> UnixMillis {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).expect("heure");
    UnixMillis(u64::try_from(since.as_millis()).expect("heure"))
}

/// La valeur `sequence` : son `time` la désigne à l'arrivée.
fn update(area: &EntityArea, base: u64, sequence: u64) -> EntityUpdate {
    let uid = Uid::new(&format!("u{}", sequence % ENTITIES)).expect("UID");
    let observation = CotObservation {
        uid: uid.clone(),
        connection: ConnectionId::new("ailleurs").expect("connexion"),
        cot_type: CotType::new("a-f-G-U-C").expect("type"),
        time: UnixMillis(base + sequence),
        stale: UnixMillis(4_070_908_800_000),
        lat: Latitude::from_e7(450_000_000).expect("latitude"),
        lon: Longitude::from_e7(50_000_000).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    };
    EntityUpdate {
        entity: area.entity(&uid).expect("nom"),
        hlc: Hlc::from_raw((base + sequence) << 16),
        value: observation.encode().expect("contenu"),
    }
}

/// xorshift64* : des instants rejouables.
struct Draw(u64);

impl Draw {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) % bound
    }
}

/// Temps sur le processeur en ns et mises en sommeil du fil du client.
fn client_thread() -> (u64, u64) {
    for task in std::fs::read_dir("/proc/self/task").expect("fils") {
        let task = task.expect("fil").path();
        let read = |name: &str| std::fs::read_to_string(task.join(name)).unwrap_or_default();
        if read("comm").trim() != "mx-cot-client" {
            continue;
        }
        let first = |text: &str| text.split_whitespace().next().and_then(|n| n.parse().ok());
        let cpu = first(&read("schedstat")).expect("schedstat");
        let status = read("status");
        let sleeps = status
            .lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))
            .and_then(first)
            .expect("status");
        return (cpu, sleeps);
    }
    panic!("aucun fil du client");
}

fn report(seconds: f64, before: (u64, u64), events: u64) {
    let after = client_thread();
    println!(
        "FIL secondes={seconds:.1} evenements={events} cpu_us_par_s={:.1} reveils_par_s={:.1}",
        (after.0 - before.0) as f64 / 1_000.0 / seconds,
        (after.1 - before.1) as f64 / seconds,
    );
}

/// Ce que le serveur reçoit, événement par événement, avec l'instant d'arrivée.
struct Arrivals {
    session: Session,
    stream: CotStream,
}

impl Arrivals {
    fn next(&mut self) -> (Instant, Vec<CotObservation>) {
        loop {
            let clear = self.session.receive(|clear| !clear.is_empty());
            let now = Instant::now();
            assert!(!clear.is_empty(), "session close");
            let events: Vec<_> = self
                .stream
                .push(&clear)
                .into_iter()
                .map(|event| event.expect("événement"))
                .collect();
            if !events.is_empty() {
                return (now, events);
            }
        }
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [mode, seconds, last] = arguments.as_slice() else {
        panic!("latence <s> <graine> | charge <s> <période ms> | repos <s> <avec|sans>");
    };
    let duration = Duration::from_secs(seconds.parse().expect("secondes"));

    let area = EntityArea::new("t1", "c42").expect("espace");
    let clock: fn() -> UnixMillis = wall;
    let mut adapter = CotAdapter::new(area.clone(), clock, CotLimits::default(), &MemStore::new())
        .expect("adaptateur");
    let authority = Authority::new();
    let server = Server::of(&authority);
    let mut config = client_config(&server.address(), &authority, None)
        .with_presentation("banc")
        .expect("nom");
    let publishing = !(mode == "repos" && last == "sans");
    if publishing {
        config = config
            .with_publication(adapter.output())
            .expect("publication");
    }
    let client = start(config, adapter.input());
    let mut arrivals = Arrivals {
        session: server.accept().expect("négociation"),
        stream: CotStream::new(ConnectionId::new("serveur").expect("connexion")),
    };
    // La présentation.
    arrivals.next();
    thread::sleep(Duration::from_secs(1));
    let base = wall().0;
    let started = Instant::now();
    let before = client_thread();

    match mode.as_str() {
        "latence" => {
            let mut draw = Draw(last.parse::<u64>().expect("graine") | 1);
            let mut sequence = 0;
            while started.elapsed() < duration {
                // Plus large que la plus longue attente du fil : la phase est quelconque.
                thread::sleep(Duration::from_micros(20_000 + draw.below(250_000)));
                let value = update(&area, base, sequence);
                let published = Instant::now();
                adapter.publish(value);
                let (arrived, events) = arrivals.next();
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].time.0, base + sequence, "perte ou désordre");
                println!("ECH {}", (arrived - published).as_micros());
                sequence += 1;
            }
            report(started.elapsed().as_secs_f64(), before, sequence);
        }
        "charge" => {
            let period = Duration::from_millis(last.parse().expect("période"));
            let count = u64::try_from(duration.as_millis() / period.as_millis()).expect("nombre");
            let (sender, instants) = mpsc::channel();
            let publisher = thread::spawn(move || {
                for sequence in 0..count {
                    let due = started + period * u32::try_from(sequence).expect("rang");
                    thread::sleep(due.saturating_duration_since(Instant::now()));
                    let value = update(&area, base, sequence);
                    sender.send(Instant::now()).expect("serveur");
                    adapter.publish(value);
                }
                adapter
            });
            let mut sequence = 0;
            let mut delays = Vec::new();
            while sequence < count {
                let (arrived, events) = arrivals.next();
                for event in events {
                    assert_eq!(event.time.0, base + sequence, "perte ou désordre");
                    let published: Instant = instants.recv().expect("émetteur");
                    delays.push((arrived - published).as_micros());
                    sequence += 1;
                }
            }
            report(started.elapsed().as_secs_f64(), before, sequence);
            for delay in delays {
                println!("ECH {delay}");
            }
            drop(publisher.join().expect("émetteur"));
        }
        "repos" => {
            thread::sleep(duration);
            report(started.elapsed().as_secs_f64(), before, 0);
        }
        _ => panic!("mode inconnu"),
    }
    let status = client.status();
    assert_eq!(status.failures, 0);
    assert_eq!(status.publication.replaced, 0);
    println!("ARRET us={}", client.stop().as_micros());
    drop(arrivals);
}
