//! Lignes de sortie du mode texte, version 1.

use matrix::mx_core::{Hlc, Priority, PublicKey};
use mx_node::text::{Data, ErrorReason, LineNumber, LineReader, Origin, Refusal, Reply, RequestId};
use proptest::prelude::*;
use serde_json::{json, Value};

/// La ligne sans son `\n`, après contrôle qu'elle ne porte aucun saut de ligne.
fn written(reply: &Reply) -> String {
    let line = reply.to_line().expect("écriture");
    let body = line.strip_suffix('\n').expect("fin de ligne");
    assert!(
        !body.contains(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}']),
        "{body:?}"
    );
    body.to_owned()
}

fn parsed(reply: &Reply) -> Value {
    serde_json::from_str(&written(reply)).expect("JSON")
}

fn id(text: &str) -> RequestId {
    text.parse().expect("identifiant")
}

/// Les lignes rendues pour les rejets de `input`.
fn replies_to(input: &str) -> Vec<String> {
    let mut reader = LineReader::new(input.as_bytes());
    // Borné : un lecteur qui n'avance plus échoue ici au lieu de remplir la mémoire.
    let mut replies = Vec::new();
    while let Some(outcome) = reader.read_request().expect("lecture en mémoire") {
        assert!(
            replies.len() < input.lines().count(),
            "plus de réponses que de lignes"
        );
        replies.push(written(&Reply::from(outcome.expect_err("rejetée"))));
    }
    replies
}

const NODE: PublicKey = PublicKey([0x4f; 32]);
const AUTHOR: PublicKey = PublicKey([0x9a; 32]);
/// `time_ms` 1 798 740 000 000, compteur 0.
const DATE: Hlc = Hlc::from_raw(1_798_740_000_000 << 16);

fn data(entity: &str, origin: Option<Origin>, replay: bool, content: &[u8]) -> Reply {
    Reply::Data(Data {
        entity: entity.parse().expect("nom"),
        hlc: DATE,
        origin,
        replay,
        content: content.to_vec(),
    })
}

/// Les exemples du contrat, clés et `hlc` abrégés remplacés par des valeurs entières.
#[test]
fn contract_output_examples_are_written() {
    let node = "4f".repeat(32);
    let author = "9a".repeat(32);
    let cases = [
        (
            Reply::Ready {
                node: NODE,
                theatre: "t1".into(),
                cell: "c1".into(),
            },
            format!(r#"{{"v":1,"type":"ready","node":"{node}","theatre":"t1","cell":"c1"}}"#),
        ),
        (
            Reply::Written {
                id: id("e1"),
                durable: true,
            },
            r#"{"v":1,"type":"written","id":"e1","durable":true}"#.into(),
        ),
        (
            Reply::Written {
                id: id("p1"),
                durable: false,
            },
            r#"{"v":1,"type":"written","id":"p1","durable":false}"#.into(),
        ),
        (
            data(
                "/t1/c1/obs/alert/b-77aa01",
                Some(Origin {
                    priority: Priority::Flash,
                    author: AUTHOR,
                }),
                false,
                b"obstacle",
            ),
            format!(
                r#"{{"v":1,"type":"data","entity":"/t1/c1/obs/alert/b-77aa01","hlc":"117882224640000000","time_ms":1798740000000,"priority":"flash","author":"{author}","text":"obstacle"}}"#
            ),
        ),
        (
            data("/t1/c1/state/mode/b", None, true, b"retour"),
            r#"{"v":1,"type":"data","entity":"/t1/c1/state/mode/b","hlc":"117882224640000000","time_ms":1798740000000,"replay":true,"text":"retour"}"#.into(),
        ),
        (
            Reply::Retracted {
                entity: "/t1/c1/obs/pos/c".parse().expect("nom"),
            },
            r#"{"v":1,"type":"retracted","entity":"/t1/c1/obs/pos/c"}"#.into(),
        ),
        (
            Reply::Blocked {
                entity: "/t1/c1/state/mode/a".parse().expect("nom"),
                author: NODE,
            },
            format!(
                r#"{{"v":1,"type":"blocked","entity":"/t1/c1/state/mode/a","author":"{node}"}}"#
            ),
        ),
        (
            Reply::Lost { count: 12 },
            r#"{"v":1,"type":"lost","count":12}"#.into(),
        ),
        (
            Reply::Refused {
                id: id("e1"),
                reason: Refusal::Access,
                message: "pas le droit d'écrire ce nom".into(),
            },
            r#"{"v":1,"type":"refused","id":"e1","reason":"access","message":"pas le droit d'écrire ce nom"}"#.into(),
        ),
    ];
    for (reply, expected) in cases {
        assert_eq!(written(&reply), expected);
    }
}

/// Les trois lignes `error` du contrat, telles que la lecture les produit.
#[test]
fn contract_error_examples_come_out_of_the_reader() {
    let input = format!(
        "{}{{\"v\":1,\"op\"x}}\n{}\n{{\"v\":2,\"id\":\"x\"}}\n",
        "\n".repeat(16),
        "z".repeat(16_385),
    );
    assert_eq!(
        replies_to(&input),
        [
            r#"{"v":1,"type":"error","line":17,"id":null,"reason":"malformed","message":"JSON illisible, colonne 12"}"#,
            r#"{"v":1,"type":"error","line":18,"id":null,"reason":"too_long","message":"plus de 16384 octets"}"#,
            r#"{"v":1,"type":"error","line":19,"id":"x","reason":"version","message":"version 2, attendue : 1"}"#,
        ]
    );
}

#[test]
fn a_read_refusal_becomes_a_refused_line() {
    for (entity, word) in [
        ("x", "name"),
        ("/t1/c1/order/go/a", "class"),
        ("/t1/c1/state/set-a/a", "unsupported"),
    ] {
        let input = format!(
            "{}\n",
            json!({"v":1,"op":"write","id":"a","entity":entity,"text":""})
        );
        let replies = replies_to(&input);
        let reply: Value = serde_json::from_str(&replies[0]).expect("JSON");
        assert_eq!(
            (&reply["type"], &reply["id"], &reply["reason"]),
            (&json!("refused"), &json!("a"), &json!(word))
        );
        assert!(!reply["message"].as_str().expect("message").is_empty());
    }
}

/// Les mots des exemples (`access`, `malformed`, `too_long`, `version`) sont vus plus haut ; ceux
/// que seul le moteur donnera ne le sont qu'ici.
#[test]
fn every_refusal_has_its_word() {
    for (reason, word) in [
        (Refusal::Name, "name"),
        (Refusal::Class, "class"),
        (Refusal::Access, "access"),
        (Refusal::TooLarge, "too_large"),
        (Refusal::Unsupported, "unsupported"),
        (Refusal::Clock, "clock"),
        (Refusal::Storage, "storage"),
        (Refusal::Stopping, "stopping"),
        (Refusal::Internal, "internal"),
    ] {
        let reply = Reply::Refused {
            id: id("a"),
            reason,
            message: String::new(),
        };
        assert_eq!(parsed(&reply)["reason"], word);
    }
    let unnamed = Reply::Error {
        line: LineNumber(1),
        id: None,
        reason: ErrorReason::Malformed,
        message: "a\nb".into(),
    };
    assert_eq!(parsed(&unnamed)["message"], "a\nb");
}

#[test]
fn every_priority_is_written_and_bytes_that_are_not_utf8_come_out_as_hex() {
    for (priority, word) in [
        (Priority::Flash, "flash"),
        (Priority::Immediate, "immediate"),
        (Priority::Routine, "routine"),
    ] {
        let origin = Some(Origin {
            priority,
            author: AUTHOR,
        });
        let line = parsed(&data(
            "/t1/c1/obs/pos/a",
            origin,
            false,
            &[0x00, 0xff, 0x10],
        ));
        assert_eq!(line["priority"], word);
        assert_eq!(line["hex"], "00ff10");
        assert_eq!((line.get("text"), line.get("replay")), (None, None));
    }
}

#[test]
fn line_separators_are_escaped() {
    let text = "a\n\r\u{85}\u{2028}\u{2029}b";
    // `written` vérifie qu'aucun de ces caractères ne sort en clair.
    let line = parsed(&data("/t1/c1/obs/pos/a", None, false, text.as_bytes()));
    assert_eq!(line["text"], text);
}

fn content_of(line: &Value) -> Vec<u8> {
    match (line["text"].as_str(), line["hex"].as_str()) {
        (Some(text), None) => text.as_bytes().to_vec(),
        (None, Some(hex)) => (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex"))
            .collect(),
        other => panic!("{other:?}"),
    }
}

proptest! {
    #[test]
    fn written_content_reads_back(
        bytes in proptest::collection::vec(any::<u8>(), 0..200),
        text in "(?s).{0,50}",
    ) {
        for content in [bytes, text.into_bytes()] {
            let line = parsed(&data("/t1/c1/obs/pos/a", None, false, &content));
            prop_assert_eq!(content_of(&line), content);
        }
    }
}
