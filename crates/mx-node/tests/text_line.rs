//! Demandes du mode texte, version 1.

use std::io::{self, BufReader, Read};

use matrix::mx_core::Priority;
use mx_node::text::{
    Fault, LineNumber, LineReader, ReadRefusal, Rejection, WriteRequest, MAX_LINE_BYTES,
};
use proptest::prelude::*;
use serde_json::{json, Value};

type Outcome = Result<WriteRequest, Rejection>;

fn read_all(input: &[u8]) -> Vec<Outcome> {
    let mut reader = LineReader::new(input);
    // Borné : un lecteur qui n'avance plus échoue ici au lieu de remplir la mémoire.
    let lines = input.split(|&byte| byte == b'\n').count();
    let mut all = Vec::new();
    while let Some(outcome) = reader.read_request().expect("lecture en mémoire") {
        assert!(all.len() < lines, "plus de résultats que de lignes");
        all.push(outcome);
    }
    all
}

/// La ligne `line`, `\n` ajouté, doit donner exactement un résultat.
fn one(line: &[u8]) -> Outcome {
    let mut all = read_all(&[line, b"\n"].concat());
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

fn accepted(line: &str) -> WriteRequest {
    one(line.as_bytes()).expect(line)
}

/// `(id, fault)` d'une ligne non comprise.
fn fault(line: &[u8]) -> (Option<String>, Fault) {
    match one(line) {
        Err(Rejection::NotUnderstood { id, fault, .. }) => {
            (id.map(|id| id.as_str().to_owned()), fault)
        }
        other => panic!("{other:?}"),
    }
}

fn not_understood(line: u64, fault: Fault) -> Outcome {
    Err(Rejection::NotUnderstood {
        line: LineNumber(line),
        id: None,
        fault,
    })
}

/// Une demande valide dont les champs sont changés par `changes` (`null` retire le champ).
fn request(changes: Value) -> String {
    let mut line = json!({"v":1,"op":"write","id":"a","entity":"/t1/c1/obs/pos/a","text":"x"});
    let fields = line.as_object_mut().expect("objet");
    for (name, value) in changes.as_object().expect("objet") {
        if value.is_null() {
            fields.remove(name);
        } else {
            fields.insert(name.clone(), value.clone());
        }
    }
    line.to_string()
}

#[test]
fn contract_request_examples_are_read() {
    use Priority::{Flash, Routine};
    let cases: [(&str, &str, &str, Priority, &[u8]); 4] = [
        (
            r#"{"v":1,"op":"write","id":"p1","entity":"/t1/c1/obs/pos/a","text":"48.85,2.35"}"#,
            "p1",
            "/t1/c1/obs/pos/a",
            Routine,
            b"48.85,2.35",
        ),
        (
            r#"{"v":1,"op":"write","id":"e1","entity":"/t1/c1/state/mode/a","text":"patrouille"}"#,
            "e1",
            "/t1/c1/state/mode/a",
            Routine,
            b"patrouille",
        ),
        (
            r#"{"v":1,"op":"write","id":"f1","entity":"/t1/c1/obs/alert/a-9f3c21","priority":"flash","text":"batterie faible"}"#,
            "f1",
            "/t1/c1/obs/alert/a-9f3c21",
            Flash,
            b"batterie faible",
        ),
        (
            r#"{"v":1,"op":"write","id":"b1","entity":"/t1/c1/obs/scan/a","hex":"00ff10"}"#,
            "b1",
            "/t1/c1/obs/scan/a",
            Routine,
            &[0x00, 0xff, 0x10],
        ),
    ];
    for (line, id, entity, priority, content) in cases {
        let write = accepted(line);
        assert_eq!(
            (write.id.as_str(), write.entity.as_str(), write.priority),
            (id, entity, priority)
        );
        assert_eq!(write.content, content);
    }
}

#[test]
fn priorities() {
    for (name, priority) in [
        ("flash", Priority::Flash),
        ("immediate", Priority::Immediate),
        ("routine", Priority::Routine),
    ] {
        let write = accepted(&request(json!({ "priority": name })));
        assert_eq!(write.priority, priority);
    }
    for priority in [r#""FLASH""#, r#""high""#, "2", "null"] {
        let line = format!(
            r#"{{"v":1,"op":"write","id":"a","entity":"/t1/c1/obs/pos/a","priority":{priority},"text":""}}"#
        );
        assert_eq!(
            fault(line.as_bytes()),
            (Some("a".into()), Fault::Priority),
            "{line}"
        );
    }
}

/// Chaque ligne est fautive sur un seul champ.
#[test]
fn faults_of_one_field() {
    let cases = [
        (
            json!({ "priorty": "flash" }),
            Fault::UnknownField("priorty".into()),
        ),
        (
            json!({ "z".repeat(5_000): 1 }),
            Fault::UnknownField(format!("{}…", "z".repeat(40))),
        ),
        (json!({ "hex": "00" }), Fault::Content),
        (json!({ "text": null }), Fault::Content),
        (json!({ "text": 1 }), Fault::Content),
        (json!({ "text": null, "hex": "0" }), Fault::Hex),
        (json!({ "text": null, "hex": "0G" }), Fault::Hex),
        (json!({ "text": null, "hex": "FF" }), Fault::Hex),
        (json!({ "text": null, "hex": 12 }), Fault::Hex),
        (json!({ "op": null }), Fault::Operation),
        (json!({ "op": "read" }), Fault::Operation),
        (json!({ "entity": null }), Fault::Entity),
        (json!({ "entity": 3 }), Fault::Entity),
        (json!({ "v": null }), Fault::Version(None)),
        (json!({ "v": 0 }), Fault::Version(Some("0".into()))),
        (json!({ "v": 2 }), Fault::Version(Some("2".into()))),
        (json!({ "v": "1" }), Fault::Version(Some("\"1\"".into()))),
        (json!({ "v": 1.0 }), Fault::Version(Some("1.0".into()))),
        // La version est jugée avant les champs d'une autre version.
        (
            json!({ "v": 2, "op": "read", "since": 4 }),
            Fault::Version(Some("2".into())),
        ),
    ];
    for (changes, expected) in cases {
        let line = request(changes);
        assert_eq!(
            fault(line.as_bytes()),
            (Some("a".into()), expected),
            "{line}"
        );
    }
}

#[test]
fn id_is_required_and_1_to_64_characters() {
    for bad in [json!(null), json!(""), json!("é".repeat(65)), json!(7)] {
        let line = request(json!({ "id": bad }));
        assert_eq!(fault(line.as_bytes()), (None, Fault::Id), "{line}");
    }
    for length in [1, 64] {
        let text = "é".repeat(length);
        assert_eq!(accepted(&request(json!({ "id": text }))).id.as_str(), text);
    }
}

#[test]
fn duplicate_key_is_refused() {
    let line = r#"{"v":1,"op":"write","id":"a","entity":"/t1/c1/obs/pos/a","text":"x","text":"y"}"#;
    assert_eq!(
        fault(line.as_bytes()),
        (Some("a".into()), Fault::DuplicateKey("text".into()))
    );
    let twice_id =
        r#"{"v":1,"op":"write","id":"a","id":"b","entity":"/t1/c1/obs/pos/a","text":""}"#;
    assert_eq!(
        fault(twice_id.as_bytes()),
        (None, Fault::DuplicateKey("id".into()))
    );
}

#[test]
fn lines_that_are_not_a_readable_object() {
    for line in ["[]", "[1]", "1", "\"a\"", "null", "true"] {
        assert_eq!(fault(line.as_bytes()), (None, Fault::NotAnObject), "{line}");
    }
    let raw_control = "{\"text\":\"\u{1}\"}";
    for line in [
        "{",
        "a",
        " ",
        "{}{}",
        "{'v':1}",
        "{\"v\":1,}",
        r#"{"text":"\ud800"}"#,
        r#"{"text":"\udc00"}"#,
        raw_control,
    ] {
        let (id, found) = fault(line.as_bytes());
        assert!(matches!(found, Fault::Json { .. }), "{line} : {found:?}");
        assert_eq!(id, None);
    }
}

#[test]
fn invalid_utf8_bom_and_carriage_return() {
    assert_eq!(fault(b"{\"v\":\"\xff\"}"), (None, Fault::NotUtf8));
    let bom = format!("\u{feff}{}", request(json!({})));
    assert_eq!(fault(bom.as_bytes()).1, Fault::ByteOrderMark);
    let crlf = format!("{}\r", request(json!({})));
    assert_eq!(
        fault(crlf.as_bytes()),
        (Some("a".into()), Fault::CarriageReturn)
    );
    // Une ligne vide terminée par `\r\n`, et du JSON illisible : la fin de ligne est dite d'abord.
    for line in ["\r", "{\r"] {
        assert_eq!(fault(line.as_bytes()), (None, Fault::CarriageReturn));
    }
}

#[test]
fn text_keeps_control_characters_separators_and_surrogate_pairs() {
    let line = r#"{"v":1,"op":"write","id":"a","entity":"/t1/c1/obs/pos/a","text":"\u0000\u001f\n\u2028\ud83d\ude00"}"#;
    assert_eq!(accepted(line).content, "\0\u{1f}\n\u{2028}😀".as_bytes());
    let raw = request(json!({ "text": "a\u{2028}b" }));
    assert_eq!(accepted(&raw).content, "a\u{2028}b".as_bytes());
}

#[test]
fn very_deep_nesting_does_not_overflow() {
    for line in [
        "[".repeat(MAX_LINE_BYTES),
        format!("{{\"v\":{}", "[".repeat(MAX_LINE_BYTES - 5)),
        "{\"a\":".repeat(MAX_LINE_BYTES / 5),
    ] {
        one(line.as_bytes()).expect_err("refusée");
    }
}

#[test]
fn beyond_127_levels_the_line_is_said_too_deeply_nested() {
    // Un objet, puis des tableaux : `levels` niveaux en tout.
    let nested = |levels: usize| {
        let inner = levels - 1;
        format!("{{\"a\":{}{}}}", "[".repeat(inner), "]".repeat(inner))
    };
    let (_, shallow) = fault(nested(127).as_bytes());
    assert_eq!(shallow, Fault::Version(None));
    let (_, deep) = fault(nested(128).as_bytes());
    assert_eq!(deep, Fault::TooDeep);
    assert_eq!(deep.to_string(), "JSON trop imbriqué");
}

#[test]
fn what_the_reader_refuses_alone() {
    let refusal = |entity: &str| match one(request(json!({ "entity": entity })).as_bytes()) {
        Err(Rejection::Refused { id, cause }) => {
            assert_eq!(id.as_str(), "a");
            cause
        }
        other => panic!("{entity} : {other:?}"),
    };
    let named = |length: usize| format!("/t1/c1/obs/pos/{}", "a".repeat(length));
    for entity in ["", "t1", "/t1/c1/obs/pos", "/t1/c1/obs/pos/A", &named(26)] {
        assert!(matches!(refusal(entity), ReadRefusal::Name(_)), "{entity}");
    }
    assert_eq!(refusal("/t1/c1/order/go/a"), ReadRefusal::Class);
    for kind in ["set-a", "map-a", "mapset-a"] {
        let state = format!("/t1/c1/state/{kind}/a");
        assert_eq!(refusal(&state), ReadRefusal::Unsupported);
        // Le contenu d'une `obs` est opaque : le préfixe n'y désigne pas un ensemble.
        accepted(&request(
            json!({ "entity": format!("/t1/c1/obs/{kind}/a") }),
        ));
    }
    accepted(&request(json!({ "entity": "/t1/c1/state/setting/a" })));
    accepted(&request(json!({ "entity": named(25) })));
}

/// Une demande valide de `length` octets, `\n` non compris.
fn of_length(length: usize) -> String {
    let empty = request(json!({ "text": "" }));
    let line = request(json!({ "text": "y".repeat(length - empty.len()) }));
    assert_eq!(line.len(), length);
    line
}

#[test]
fn a_line_of_16384_bytes_is_read_and_16385_is_too_long() {
    accepted(&of_length(16_384));
    assert_eq!(
        one(of_length(16_385).as_bytes()),
        not_understood(1, Fault::TooLong)
    );
}

#[test]
fn a_too_long_line_is_skipped_to_its_end() {
    let input = format!("{}\n{}\n", of_length(40_000), request(json!({})));
    // Des morceaux courts : la fin de la ligne arrive après de nombreuses lectures.
    let mut reader = LineReader::new(BufReader::with_capacity(7, input.as_bytes()));
    assert_eq!(
        reader.read_request().expect("lecture"),
        Some(not_understood(1, Fault::TooLong))
    );
    let next = reader.read_request().expect("lecture").expect("demande");
    assert_eq!(next.expect("acceptée").id.as_str(), "a");
    assert_eq!(reader.read_request().expect("lecture"), None);
}

#[test]
fn a_last_line_without_newline_is_refused() {
    let line = request(json!({}));
    assert_eq!(
        read_all(line.as_bytes()),
        [Err(Rejection::NotUnderstood {
            line: LineNumber(1),
            id: Some("a".parse().expect("identifiant")),
            fault: Fault::Unterminated,
        })]
    );
    assert_eq!(
        read_all(of_length(20_000).as_bytes()),
        [not_understood(1, Fault::TooLong)]
    );
    assert_eq!(read_all(b""), []);
    // Une ligne de la longueur permise, coupée avant son `\n`, n'est pas trop longue.
    assert!(matches!(
        read_all(of_length(16_384).as_bytes())[..],
        [Err(Rejection::NotUnderstood {
            fault: Fault::Unterminated,
            ..
        })]
    ));
}

/// Les trois lignes `error` du contrat : rang, faute et message.
#[test]
fn empty_lines_are_counted_and_messages_are_those_of_the_contract() {
    let input = format!(
        "{}{{\"v\":1,\"op\"x}}\n{}\n\n{{\"v\":2,\"id\":\"x\"}}\n",
        "\n".repeat(16),
        "z".repeat(16_385),
    );
    let seen: Vec<(u64, String)> = read_all(input.as_bytes())
        .into_iter()
        .map(|outcome| match outcome {
            Err(Rejection::NotUnderstood { line, fault, .. }) => (line.0, fault.to_string()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        seen,
        [
            (17, "JSON illisible, colonne 12".to_owned()),
            (18, "plus de 16384 octets".to_owned()),
            (20, "version 2, attendue : 1".to_owned()),
        ]
    );
}

/// Un octet par lecture, chacune précédée d'un `Interrupted`, puis une panne d'un autre genre et
/// la suite.
struct Flaky {
    before: &'static [u8],
    failure: Option<io::ErrorKind>,
    after: &'static [u8],
    interrupt: bool,
}

impl Read for Flaky {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        self.interrupt = !self.interrupt;
        if self.interrupt {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.before.is_empty() {
            if let Some(kind) = self.failure.take() {
                return Err(kind.into());
            }
            return self.after.read(&mut out[..1]);
        }
        self.before.read(&mut out[..1])
    }
}

#[test]
fn interruptions_are_retried_and_a_line_started_before_a_failure_is_finished() {
    let mut reader = LineReader::new(BufReader::with_capacity(
        1,
        Flaky {
            before: br#"{"v":1,"op":"write","id":"a","#,
            failure: Some(io::ErrorKind::WouldBlock),
            after: b"\"entity\":\"/t1/c1/obs/pos/a\",\"text\":\"\"}\n",
            interrupt: false,
        },
    ));
    let failure = reader.read_request().expect_err("panne");
    assert_eq!(failure.kind(), io::ErrorKind::WouldBlock);
    let write = reader.read_request().expect("lecture").expect("demande");
    assert_eq!(write.expect("acceptée").id.as_str(), "a");
}

proptest! {
    #[test]
    fn no_received_bytes_make_the_reader_panic(
        input in proptest::collection::vec(any::<u8>(), 0..2_000),
    ) {
        read_all(&input);
    }

    #[test]
    fn no_mangled_request_makes_the_reader_panic(
        changes in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..6),
    ) {
        let mut line = request(json!({ "priority": "flash" })).into_bytes();
        for (at, byte) in changes {
            let at = at.index(line.len());
            line[at] = byte;
        }
        line.push(b'\n');
        read_all(&line);
    }

    #[test]
    fn a_request_reads_back(
        id in "(?s).{1,64}",
        content in proptest::collection::vec(any::<u8>(), 0..200),
        text in "(?s).{0,50}",
    ) {
        let hex: String = content.iter().map(|byte| format!("{byte:02x}")).collect();
        let write = accepted(&request(json!({ "id": id, "text": null, "hex": hex })));
        prop_assert_eq!((write.id.as_str(), write.content), (id.as_str(), content));
        prop_assert_eq!(accepted(&request(json!({ "text": text }))).content, text.as_bytes());
    }
}
