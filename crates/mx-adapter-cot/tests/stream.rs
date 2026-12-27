//! Découpe d'un flux CoT : coupures, limites, balisage trompeur, refus d'événement et de flux.

use mx_adapter_cot::{
    ConnectionId, CotObservation, CotStream, EventError, Refusal, StreamError, MAX_EVENT_LEN,
};
use proptest::prelude::*;

type Output = Vec<Result<CotObservation, Refusal>>;

fn stream() -> CotStream {
    CotStream::new(ConnectionId::new("tak").expect("connexion"))
}

fn event_with(uid: &str, detail: &str) -> String {
    format!(
        "<event version=\"2.0\" uid=\"{uid}\" type=\"a-f-G\" time=\"2026-01-01T00:00:00Z\" \
         stale=\"2026-01-01T00:01:00Z\"><point lat=\"1\" lon=\"2\"/><detail>{detail}</detail></event>"
    )
}

fn event(uid: &str) -> String {
    event_with(uid, "")
}

fn read(input: &str) -> Output {
    stream().push(input.as_bytes())
}

/// L'UID de chaque observation, le refus sinon.
fn uids(output: &[Result<CotObservation, Refusal>]) -> Vec<Result<&str, &Refusal>> {
    output
        .iter()
        .map(|item| item.as_ref().map(|seen| seen.uid.as_str()))
        .collect()
}

fn read_in_pieces(input: &[u8], cuts: &[usize]) -> Output {
    let mut stream = stream();
    let mut output = Vec::new();
    let mut from = 0;
    for &cut in cuts.iter().chain([&input.len()]) {
        output.extend(stream.push(&input[from..cut]));
        from = cut;
    }
    output
}

/// Un flux qui passe par toutes les formes de balisage.
fn rich_input() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n{}\n \t{}{}<event a='/>'/>{}",
        event_with("a", "<!-- </event> --><![CDATA[</event>]]><?p </event> ?>"),
        event_with("é", "<x y=\"/event>\" z='/>'/><event><event/></event>"),
        event_with("b", "&#1;"),
        event("c"),
    )
}

#[test]
fn rich_input_gives_every_event_in_order() {
    let output = read(&rich_input());
    assert_eq!(
        uids(&output),
        [
            Ok("a"),
            Ok("é"),
            Err(&Refusal::Event(EventError::Malformed)),
            Err(&Refusal::Event(EventError::Missing(
                mx_adapter_cot::Attribute::Version
            ))),
            Ok("c"),
        ]
    );
}

#[test]
fn an_end_tag_in_an_attribute_value_does_not_cut_the_event() {
    // XML interdit `<` dans une valeur : un seul refus, pour l'événement entier.
    let input = event_with("a", "<x y=\"</event>\" z='</event>'/>") + &event("b");
    assert_eq!(
        uids(&read(&input)),
        [Err(&Refusal::Event(EventError::Malformed)), Ok("b")]
    );
}

#[test]
fn a_cut_at_any_byte_changes_nothing() {
    let input = rich_input();
    let whole = read(&input);
    for cut in 0..=input.len() {
        assert_eq!(read_in_pieces(input.as_bytes(), &[cut]), whole, "{cut}");
    }
    let every_byte: Vec<usize> = (0..input.len()).collect();
    assert_eq!(read_in_pieces(input.as_bytes(), &every_byte), whole);
}

#[test]
fn each_observation_leaves_with_the_byte_that_ends_its_event() {
    let input = event("a");
    let mut stream = stream();
    let (body, last) = input.split_at(input.len() - 1);
    assert_eq!(stream.push(body.as_bytes()), []);
    assert_eq!(stream.buffered_len(), body.len());
    assert_eq!(uids(&stream.push(last.as_bytes())), [Ok("a")]);
    assert_eq!(stream.buffered_len(), 0);
}

/// Un événement de `len` octets.
fn padded(uid: &str, len: usize) -> String {
    let event = event_with(uid, &"x".repeat(len - event(uid).len()));
    assert_eq!(event.len(), len);
    event
}

const TOO_LARGE: Refusal = Refusal::Event(EventError::TooLarge);

#[test]
fn an_event_of_16384_bytes_is_read_and_one_more_byte_skips_it() {
    assert_eq!(MAX_EVENT_LEN, 16_384);
    let largest = padded("a", MAX_EVENT_LEN);
    // La déclaration et les blancs ne comptent pas.
    assert_eq!(
        uids(&read(&format!("<?xml ?>  {largest}{largest}"))),
        [Ok("a"), Ok("a")]
    );

    let mut stream = stream();
    let output =
        stream.push(format!("{}{}", padded("a", MAX_EVENT_LEN + 1), event("b")).as_bytes());
    assert_eq!(uids(&output), [Err(&TOO_LARGE), Ok("b")]);
    assert!(!stream.is_closed());
    assert_eq!(stream.buffered_len(), 0);
}

#[test]
fn the_refusal_leaves_with_the_byte_that_exceeds_the_limit() {
    let input = padded("a", 2 * MAX_EVENT_LEN);
    let (head, rest) = input.as_bytes().split_at(MAX_EVENT_LEN);
    let (byte, end) = rest.split_at(1);
    let mut stream = stream();
    assert_eq!(stream.push(head), []);
    assert_eq!(stream.buffered_len(), MAX_EVENT_LEN);
    assert_eq!(stream.push(byte), [Err(TOO_LARGE)]);
    assert_eq!(stream.buffered_len(), 12);
    assert_eq!(stream.push(end), []);
    assert_eq!(stream.buffered_len(), 0);
    assert_eq!(uids(&stream.push(event("b").as_bytes())), [Ok("b")]);
}

#[test]
fn each_oversized_event_gives_one_refusal() {
    let input = [
        padded("a", MAX_EVENT_LEN + 1),
        padded("a", MAX_EVENT_LEN + 2),
        event("b"),
        padded("a", 5 * MAX_EVENT_LEN),
        event("c"),
        format!("<event a='{}'/>", "x".repeat(MAX_EVENT_LEN)),
        event("d"),
    ]
    .concat();
    assert_eq!(
        uids(&read(&input)),
        [
            Err(&TOO_LARGE),
            Err(&TOO_LARGE),
            Ok("b"),
            Err(&TOO_LARGE),
            Ok("c"),
            Err(&TOO_LARGE),
            Ok("d"),
        ]
    );
}

/// Toutes les formes de balisage, avec de fausses fins d'événement.
const TRAPS: &str = "<!-- </event> --><![CDATA[</event>]]><?p </event> ?>\
    <x y=\"/></event>\" z='?></event>'/><event><event/></event >\
    <!----><!--> </event> --><!---> </event> --><![CDATA[]]><![CDATA[]] ]></event>]]><??><?x?y></event>?>\
    <? ></event> ?><!-- -> </event> -- ></event> --><w\n></w><v a='>'></v>";

/// Un événement de plus de [`MAX_EVENT_LEN`] octets dont l'octet `index` de [`TRAPS`] est le
/// premier en trop.
fn overflowing_at(index: usize) -> String {
    let before = event("a").find("</detail>").expect("detail");
    event_with("a", &("x".repeat(MAX_EVENT_LEN - before - index) + TRAPS))
}

#[test]
fn the_limit_may_fall_anywhere_in_the_markup() {
    for index in 0..TRAPS.len() {
        let input = overflowing_at(index) + &event("b");
        assert_eq!(
            uids(&read(&input)),
            [Err(&TOO_LARGE), Ok("b")],
            "{}",
            &TRAPS[..index]
        );
    }
    // Tous les pièges après la limite.
    let input = event_with("a", &("x".repeat(MAX_EVENT_LEN) + TRAPS)) + &event("b");
    assert_eq!(uids(&read(&input)), [Err(&TOO_LARGE), Ok("b")]);
}

#[test]
fn a_cut_at_any_byte_changes_nothing_around_the_limit() {
    let input = event("z") + &overflowing_at(20) + &event("b");
    let whole = read(&input);
    assert_eq!(uids(&whole), [Ok("z"), Err(&TOO_LARGE), Ok("b")]);
    let limit = event("z").len() + MAX_EVENT_LEN;
    for cut in limit - 40..input.len() {
        assert_eq!(read_in_pieces(input.as_bytes(), &[cut]), whole, "{cut}");
    }
    let every_byte: Vec<usize> = (0..input.len()).collect();
    assert_eq!(read_in_pieces(input.as_bytes(), &every_byte), whole);
}

#[test]
fn the_tag_names_of_a_skipped_event_are_not_compared() {
    let detail = "x".repeat(MAX_EVENT_LEN) + "<a></b>";
    let input = event_with("a", &detail) + &event("b");
    assert_eq!(uids(&read(&input)), [Err(&TOO_LARGE), Ok("b")]);
}

#[test]
fn a_boundary_lost_while_skipping_closes_the_stream() {
    for (lost, error) in [
        ("<!DOCTYPE x>", StreamError::Dtd),
        ("<!x", StreamError::Ambiguous),
    ] {
        for padding in [
            MAX_EVENT_LEN,
            MAX_EVENT_LEN - event("a").find("</detail>").expect("detail") - 2,
        ] {
            let detail = "x".repeat(padding) + lost;
            let mut stream = stream();
            let output = stream.push((event_with("a", &detail) + &event("b")).as_bytes());
            assert_eq!(
                output,
                [Err(TOO_LARGE), Err(Refusal::Stream(error))],
                "{lost} {padding}"
            );
            assert!(stream.is_closed());
            assert_eq!(stream.buffered_len(), 0);
            assert_eq!(stream.push(event("b").as_bytes()), []);
        }
    }
}

#[test]
fn memory_stays_bounded_when_the_end_never_comes() {
    for (head, filler) in [
        ("<event ", "a"),
        ("<event a=\"", ">"),
        ("<event><!--", "x"),
        ("<event><![CDATA[", "]"),
        ("<event><?p ", "?"),
        ("<event>", "<a>"),
    ] {
        let mut stream = stream();
        let mut output = stream.push(head.as_bytes());
        for _ in 0..(4 * MAX_EVENT_LEN) {
            output.extend(stream.push(filler.as_bytes()));
            assert!(stream.buffered_len() <= MAX_EVENT_LEN, "{head}");
        }
        assert_eq!(output, [Err(TOO_LARGE)], "{head}");
        assert!(!stream.is_closed(), "{head}");
        assert_eq!(stream.buffered_len(), 12, "{head}");
        // Un événement sauté n'est pas relu : chaque octet est examiné une fois.
        let received = head.len() + filler.len() * 4 * MAX_EVENT_LEN;
        assert_eq!(
            stream.examined_bytes(),
            u64::try_from(received).expect("taille"),
            "{head}"
        );
    }
    let mut declaration = stream();
    assert_eq!(declaration.push(b"<?xml "), []);
    let mut output = Vec::new();
    for _ in 0..(2 * MAX_EVENT_LEN) {
        output.extend(declaration.push(b" "));
        assert!(declaration.buffered_len() <= MAX_EVENT_LEN);
    }
    assert_eq!(output, [Err(Refusal::Stream(StreamError::TooLarge))]);

    let mut stream = stream();
    assert_eq!(stream.push(&vec![b' '; 4 * MAX_EVENT_LEN]), []);
    assert_eq!(stream.buffered_len(), 0);
    assert!(!stream.is_closed());
}

#[test]
fn each_byte_is_examined_at_most_twice() {
    let detail = "<a b=\">\"/><!-- - --><![CDATA[]]]]>".repeat(400);
    let input = event_with("a", &detail);
    let received = u64::try_from(input.len()).expect("taille");
    let mut stream = stream();
    let mut output = Vec::new();
    for byte in input.bytes() {
        output.extend(stream.push(&[byte]));
    }
    assert_eq!(uids(&output), [Ok("a")]);
    // Une fois par la découpe, une fois par quick-xml.
    assert_eq!(stream.examined_bytes(), 2 * received);
}

fn stream_refusal(input: &str) -> StreamError {
    let mut stream = stream();
    let mut output = stream.push(format!("{}{input}", event("a")).as_bytes());
    assert!(stream.is_closed(), "{input:?} : {output:?}");
    assert_eq!(stream.buffered_len(), 0);
    assert_eq!(stream.push(event("b").as_bytes()), [], "{input:?}");
    assert_eq!(output.len(), 2, "{input:?} : {output:?}");
    match output.pop() {
        Some(Err(Refusal::Stream(error))) => error,
        other => panic!("{input:?} : refus du flux attendu, {other:?}"),
    }
}

#[test]
fn any_xml_blank_may_follow_the_names_that_open() {
    for blank in [" ", "\t", "\r", "\n"] {
        let input = format!(
            "<?xml{blank}version=\"1.0\"?>{blank}{}",
            event("a").replacen("<event ", &format!("<event{blank}"), 1)
        );
        assert_eq!(uids(&read(&input)), [Ok("a")], "{blank:?}");
    }
}

#[test]
fn a_declaration_is_bounded_like_an_event() {
    let declaration = |len: usize| format!("<?xml{}?>", " ".repeat(len - 7));
    let mut stream = stream();
    let input = declaration(MAX_EVENT_LEN);
    assert_eq!(stream.push(input.as_bytes()), []);
    assert_eq!(stream.examined_bytes(), 32_768);
    assert!(!stream.is_closed());
    assert_eq!(
        stream.push(declaration(MAX_EVENT_LEN + 1).as_bytes()),
        [Err(Refusal::Stream(StreamError::TooLarge))]
    );
}

#[test]
fn a_dtd_closes_the_stream() {
    for input in [
        "<!DOCTYPE event [<!ENTITY x SYSTEM \"file:///x\">]>",
        "<!doctype event>",
        "<event><!DOCTYPE x>",
        "<event><detail><!d",
    ] {
        assert_eq!(stream_refusal(input), StreamError::Dtd, "{input}");
    }
}

#[test]
fn anything_else_outside_an_event_closes_the_stream() {
    for input in [
        "x",
        "\u{feff}<event/>",
        "\0",
        "</event>",
        "<events>",
        "<evenx>",
        "<Event>",
        "< event>",
        "<!-- a -->",
        "<![CDATA[a]]>",
        "<?xml-stylesheet ?>",
        "<?p ?>",
        "<detail/>",
    ] {
        assert_eq!(
            stream_refusal(input),
            StreamError::OutsideEvent,
            "{input:?}"
        );
    }
}

#[test]
fn an_end_that_cannot_be_trusted_closes_the_stream() {
    for input in [
        "<event></evenement>",
        "<event><a></b></event>",
        "<event></ event>",
        "<event><a></a/></event>",
        "<event><!x",
        "<event><!-x",
        "<event><![CDATa",
    ] {
        assert_eq!(stream_refusal(input), StreamError::Ambiguous, "{input}");
    }
}

#[test]
fn a_comment_ends_only_after_its_opening() {
    // `<!-->` et `<!--->` n'ont pas encore fini.
    for comment in ["<!---->", "<!--> </event> -->", "<!---> </event> -->"] {
        let output = read(&event_with("a", comment));
        assert_eq!(uids(&output), [Ok("a")], "{comment}");
    }
}

#[test]
fn only_utf8_is_accepted() {
    for declaration in [
        "<?xml version=\"1.0\"?>",
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
        "<?xml encoding='UTF-8' standalone=\"yes\" ?>",
    ] {
        assert_eq!(
            uids(&read(&format!("{declaration}{}", event("a")))),
            [Ok("a")],
            "{declaration}"
        );
    }
    for declaration in [
        "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>",
        "<?xml encoding=\"UTF-16\"?>",
        "<?xml encoding=\"\"?>",
        "<?xml encoding=UTF-8?>",
    ] {
        assert_eq!(
            stream_refusal(declaration),
            StreamError::Encoding,
            "{declaration}"
        );
    }
    let mut utf16 = vec![0xff, 0xfe];
    utf16.extend(event("a").encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(
        stream().push(&utf16),
        [Err(Refusal::Stream(StreamError::OutsideEvent))]
    );
}

#[test]
fn after_an_event_refusal_the_next_event_is_read() {
    let input = format!(
        "<event/>{}<event a=\"1\" a=\"2\"></event>{}",
        event("a"),
        event("b")
    );
    let output = read(&input);
    assert_eq!(output.len(), 4);
    assert_eq!(uids(&output)[1], Ok("a"));
    assert_eq!(uids(&output)[3], Ok("b"));
    assert!(matches!(output[0], Err(Refusal::Event(_))));
    assert_eq!(
        output[2],
        Err(Refusal::Event(EventError::DuplicateAttribute))
    );
}

#[test]
fn a_declaration_may_precede_every_event() {
    for declaration in [
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<?xml version='1.0' encoding='UTF-8' standalone='yes'?>",
        "<?xml version=\"1.0\"?>",
    ] {
        let input = ["a", "b", "c"]
            .map(|uid| format!("{declaration}{}", event(uid)))
            .concat();
        assert_eq!(
            uids(&read(&input)),
            [Ok("a"), Ok("b"), Ok("c")],
            "{declaration}"
        );
    }
}

#[test]
fn detail_never_reaches_the_observation() {
    let detail = "<contact callsign=\"secret\"/><point lat=\"5\"/><uid>secret</uid>\
                  <event uid=\"secret\" time=\"x\"/>";
    assert_eq!(read(&event_with("a", detail)), read(&event("a")));
}

fn fragment() -> impl Strategy<Value = String> {
    let pieces = prop::sample::select(vec![
        "<",
        ">",
        "/",
        "!",
        "?",
        "-",
        "[",
        "]",
        "\"",
        "'",
        "=",
        " ",
        "&",
        ";",
        "a",
        "é",
        "<event",
        "</event>",
        "<?xml ",
        "?>",
        "<!--",
        "-->",
        "<![CDATA[",
        "]]>",
        "<!D",
    ]);
    prop::collection::vec(pieces, 0..24).prop_map(|pieces| pieces.concat())
}

fn input() -> impl Strategy<Value = String> {
    let part = prop_oneof![
        fragment(),
        fragment().prop_map(|detail| event_with("a", &detail)),
        Just(event("b")),
    ];
    prop::collection::vec(part, 0..4).prop_map(|parts| parts.concat())
}

proptest! {
    #[test]
    fn any_split_gives_what_one_block_gives(
        input in input(),
        cuts in prop::collection::vec(any::<prop::sample::Index>(), 0..8),
    ) {
        let bytes = input.as_bytes();
        let mut cuts: Vec<usize> = cuts.iter().map(|cut| cut.index(bytes.len() + 1)).collect();
        cuts.sort_unstable();
        prop_assert_eq!(read_in_pieces(bytes, &cuts), stream().push(bytes));
    }
}

/// Un événement trop grand, la limite tombant près du fragment.
fn oversized() -> impl Strategy<Value = String> {
    (0..200_usize, fragment()).prop_map(|(short, fragment)| {
        let padding = "x".repeat(MAX_EVENT_LEN - short);
        event_with("a", &(padding + &fragment + TRAPS))
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_split_of_an_oversized_event_gives_what_one_block_gives(
        event in oversized(),
        after in input(),
        cuts in prop::collection::vec(any::<prop::sample::Index>(), 0..8),
        near in prop::collection::vec(0..400_usize, 0..8),
    ) {
        let input = event + &after;
        let bytes = input.as_bytes();
        let mut cuts: Vec<usize> = cuts
            .iter()
            .map(|cut| cut.index(bytes.len() + 1))
            .chain(near.iter().map(|near| (MAX_EVENT_LEN - 200 + near).min(bytes.len())))
            .collect();
        cuts.sort_unstable();
        prop_assert_eq!(read_in_pieces(bytes, &cuts), stream().push(bytes));
    }
}
