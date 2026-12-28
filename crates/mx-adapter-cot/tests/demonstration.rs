//! Démonstration de bout en bout : serveur TAK 1, nœud A, mx, nœud B, serveur TAK 2, avec de
//! faux serveurs TLS sur la boucle locale, le vrai client et de vrais nœuds reliés en mémoire.
//!
//! `cargo test -p mx-adapter-cot --test demonstration`

#[expect(dead_code, reason = "banc partagé, pris en partie")]
mod common;
#[path = "common/mesh.rs"]
#[expect(dead_code, reason = "banc de la publication, pris en partie")]
mod mesh;
#[path = "common/pki.rs"]
#[expect(dead_code, reason = "certificats partagés, pris en partie")]
mod pki;
#[path = "common/server.rs"]
#[expect(dead_code, reason = "faux serveur partagé, pris en partie")]
mod server;

use common::{node_of, COT, PEER, START};
use matrix::mx_core::UnixMillis;
use mesh::*;
use mx_adapter_cot::{
    Altitude, ConnectionId, CotObservation, CotStream, CotType, Latitude, Longitude, Precision, Uid,
};
use pki::Authority;

const POSITION: &str = "a-f-G-U-C";
const MARKER: &str = "b-m-p-s-m";

/// Les clés des nœuds A et B du banc.
const NODE_A: u8 = COT;
const NODE_B: u8 = PEER;

/// `stale` des objets : en 2099, le client le jugeant à l'heure du système.
const STALE: (&str, u64) = ("2099-01-01T00:00:00Z", 4_070_908_800_000);

/// Ce qu'un serveur envoie : les secondes sont comptées après le départ du banc.
#[derive(Clone, Copy)]
struct Object {
    uid: &'static str,
    cot_type: &'static str,
    second: u32,
    lat: (&'static str, i32),
    lon: (&'static str, i32),
}

const fn object(uid: &'static str, cot_type: &'static str, second: u32) -> Object {
    Object {
        uid,
        cot_type,
        second,
        lat: ("48.8566", 488_566_000),
        lon: ("2.3522", 23_522_000),
    }
}

impl Object {
    fn xml_at(&self, time: &str, stale: &str) -> Vec<u8> {
        let Self {
            uid,
            cot_type,
            lat,
            lon,
            ..
        } = self;
        format!(
            "<event version=\"2.0\" uid=\"{uid}\" type=\"{cot_type}\" time=\"{time}\" \
             stale=\"{stale}\"><point lat=\"{}\" lon=\"{}\" hae=\"35.5\" ce=\"10\" \
             le=\"2.5\"/></event>",
            lat.0, lon.0
        )
        .into_bytes()
    }

    fn time(&self) -> String {
        format!("2023-11-14T22:13:{}Z", 20 + self.second)
    }

    fn xml(&self) -> Vec<u8> {
        self.xml_at(&self.time(), STALE.0)
    }

    /// Le contenu attendu dans mx pour cet objet venu du serveur `connection`.
    fn content(&self, connection: &str) -> CotObservation {
        CotObservation {
            uid: Uid::new(self.uid).expect("UID"),
            connection: ConnectionId::new(connection).expect("connexion"),
            cot_type: CotType::new(self.cot_type).expect("type"),
            time: UnixMillis(START + u64::from(self.second) * 1_000),
            stale: UnixMillis(STALE.1),
            lat: Latitude::from_e7(self.lat.1).expect("latitude"),
            lon: Longitude::from_e7(self.lon.1).expect("longitude"),
            hae: Some(Altitude::from_cm(3_550)),
            ce: Some(Precision::from_cm(1_000)),
            le: Some(Precision::from_cm(250)),
        }
    }
}

/// Les deux nœuds et leurs serveurs, `tak-1` pour A et `tak-2` pour B.
struct Demo {
    mesh: Mesh,
    links: [Link; 2],
    /// Événements que chaque serveur a envoyés.
    sent: [u64; 2],
}

impl Demo {
    fn new() -> Self {
        let authority = Authority::new();
        let mesh = Mesh::new(2);
        let link = |index: usize, connection| {
            let node = &mesh.nodes[index];
            Link::new(
                &authority,
                connection,
                node.input.clone(),
                node.output.clone(),
            )
        };
        let links = [link(0, "tak-1"), link(1, "tak-2")];
        Self {
            mesh,
            links,
            sent: [0; 2],
        }
    }

    /// Le serveur `from` envoie `bytes` : le client les lit, puis les nœuds s'échangent.
    fn serve(&mut self, from: usize, bytes: &[u8]) {
        self.sent[from] += 1;
        self.links[from].send(bytes, self.sent[from]);
        self.mesh.run(20);
    }

    /// Ce que chaque serveur a reçu après la présentation, et dans l'ordre.
    fn end(self) -> [Vec<(CotObservation, String)>; 2] {
        self.links.map(|link| received(&link.end_clear()))
    }
}

/// Chaque événement de `clear` après la présentation, relu, avec son texte.
fn received(clear: &[u8]) -> Vec<(CotObservation, String)> {
    let text = std::str::from_utf8(clear).expect("UTF-8");
    let mut events = text.split_inclusive("</event>");
    let presentation = events.next().expect("présentation");
    assert!(
        presentation.contains(&format!("uid=\"{PRESENTATION}\"")),
        "{presentation}"
    );
    events
        .map(|event| {
            let connection = ConnectionId::new("lu").expect("connexion");
            let read = CotStream::new(connection).push(event.as_bytes());
            let [Ok(observation)] = read.as_slice() else {
                panic!("{read:?}");
            };
            (observation.clone(), event.to_owned())
        })
        .collect()
}

/// `received` est exactement `objects`, champ à champ, avec `how` et le nom affiché.
fn assert_received(received: &[(CotObservation, String)], objects: &[Object]) {
    let read: Vec<_> = received.iter().map(|(read, _)| read.clone()).collect();
    let expected: Vec<_> = objects.iter().map(|object| object.content("lu")).collect();
    assert_eq!(read, expected);
    for (object, (_, text)) in objects.iter().zip(received) {
        assert!(text.contains("how=\"h-g-i-g-o\""), "{text}");
        let callsign = format!("<contact callsign=\"{}\"/>", object.uid);
        assert!(text.contains(&callsign), "{text}");
    }
}

#[test]
fn two_tak_servers_exchange_positions_and_markers_through_mx_without_echo() {
    let mut demo = Demo::new();
    let from_one = [object("u-pos", POSITION, 0), object("u-mark", MARKER, 1)];
    let from_two = [object("v-pos", POSITION, 2), object("v-mark", MARKER, 3)];

    // Serveur 1 vers serveur 2.
    for (count, object) in (1..).zip(&from_one) {
        demo.serve(0, &object.xml());
        demo.links[1].published(count);
    }
    for object in &from_one {
        let content = object.content("tak-1");
        // Au second nœud, l'opération est signée par la clé du premier.
        let signed = Some((node_of(NODE_A), content.clone()));
        assert_eq!(demo.mesh.nodes[1].journal.present(object.uid), signed);
        assert_eq!(demo.mesh.present(0, object.uid), Some(content));
    }

    // Serveur 2 vers serveur 1.
    for (count, object) in (1..).zip(&from_two) {
        demo.serve(1, &object.xml());
        demo.links[0].published(count);
    }
    for object in &from_two {
        let signed = Some((node_of(NODE_B), object.content("tak-2")));
        assert_eq!(demo.mesh.nodes[0].journal.present(object.uid), signed);
    }

    // Le serveur 2 renvoie à B ce qu'il en a reçu : rien n'est réécrit.
    demo.serve(1, &from_one[0].xml());
    assert_eq!(demo.mesh.nodes[1].input.refusals().not_newer, 1);
    let kept = Some((node_of(NODE_A), from_one[0].content("tak-1")));
    assert_eq!(demo.mesh.nodes[1].journal.present("u-pos"), kept);

    // Un dernier objet de chaque côté : un écho, parti avant lui, serait dans la liste.
    let last = [object("u-fin", POSITION, 4), object("v-fin", POSITION, 5)];
    demo.serve(0, &last[0].xml());
    demo.links[1].published(3);
    demo.serve(1, &last[1].xml());
    demo.links[0].published(3);

    // Chaque client a écarté les trois objets venus de son serveur.
    for link in &demo.links {
        assert_eq!(link.counts().own_origin, 3);
    }
    let [one, two] = demo.end();
    assert_received(&one, &[from_two[0], from_two[1], last[1]]);
    assert_received(&two, &[from_one[0], from_one[1], last[0]]);
}

#[test]
fn an_event_refused_for_its_times_reaches_neither_the_other_node_nor_its_server() {
    let mut demo = Demo::new();
    let first = object("u", POSITION, 10);
    demo.serve(0, &first.xml());
    demo.links[1].published(1);

    // Chaque refusé porte une autre position : accepté, il se verrait au second nœud.
    let moved = |second| Object {
        lat: ("10", 100_000_000),
        ..object("u", POSITION, second)
    };
    let newer = moved(11);
    let expired = newer.xml_at(&newer.time(), "2023-11-14T22:13:20Z");
    let older = moved(9).xml();
    let equal = moved(10).xml();
    // Plus de 10 minutes après l'heure de l'adaptateur, qui est à quelques secondes du départ.
    let ahead = newer.xml_at("2023-11-14T22:30:00Z", STALE.0);
    // Motifs attendus après chacun : expiré, futur, pas plus récent.
    for (bytes, counts) in [
        (expired, (1, 0, 0)),
        (older, (1, 0, 1)),
        (equal, (1, 0, 2)),
        (ahead, (1, 1, 2)),
    ] {
        demo.serve(0, &bytes);
        let refusals = demo.mesh.nodes[0].input.refusals();
        let counted = (refusals.expired, refusals.future, refusals.not_newer);
        assert_eq!(counted, counts);
        assert_eq!(demo.mesh.present(1, "u"), Some(first.content("tak-1")));
    }

    // Un dernier objet : un refusé parti vers le serveur 2 serait avant lui dans la liste.
    let last = object("fin", POSITION, 12);
    demo.serve(0, &last.xml());
    demo.links[1].published(2);
    let [one, two] = demo.end();
    assert_received(&one, &[]);
    assert_received(&two, &[first, last]);
}
