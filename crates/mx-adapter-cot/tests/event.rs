//! Lecture d'un événement complet : champs, nombres, dates et refus. Les valeurs attendues sont
//! calculées à la main.

use mx_adapter_cot::{
    Altitude, Attribute, ConnectionId, CotObservation, CotStream, CotType, EventError, Field,
    FieldError, Latitude, Longitude, Precision, Refusal, Uid,
};
use mx_core::UnixMillis;

const EVENT: [(&str, &str); 6] = [
    ("version", "2.0"),
    ("uid", "u1"),
    ("type", "a-f-G"),
    ("time", "2026-01-01T00:00:00Z"),
    ("start", "2026-01-01T00:00:00Z"),
    ("stale", "2026-01-01T00:01:00Z"),
];
const POINT: [(&str, &str); 5] = [
    ("lat", "48.8566"),
    ("lon", "-2.3522"),
    ("hae", "35"),
    ("ce", "9999999.0"),
    ("le", "2.5"),
];

fn attributes(defaults: &[(&str, &str)], changed: &[(&str, Option<&str>)]) -> String {
    defaults
        .iter()
        .filter_map(
            |&(name, value)| match changed.iter().find(|(changed, _)| *changed == name) {
                Some(&(_, value)) => value.map(|value| format!(" {name}=\"{value}\"")),
                None => Some(format!(" {name}=\"{value}\"")),
            },
        )
        .collect()
}

/// L'événement de référence, attributs remplacés (`Some`) ou retirés (`None`).
fn xml(changed: &[(&str, Option<&str>)]) -> String {
    format!(
        "<event{}><point{}/><detail/></event>",
        attributes(&EVENT, changed),
        attributes(&POINT, changed)
    )
}

fn read_bytes(bytes: &[u8]) -> Result<CotObservation, EventError> {
    let mut stream = CotStream::new(ConnectionId::new("tak").expect("connexion"));
    let mut out = stream.push(bytes);
    assert_eq!(out.len(), 1, "un seul résultat attendu : {out:?}");
    match out.remove(0) {
        Ok(observation) => Ok(observation),
        Err(Refusal::Event(error)) => Err(error),
        Err(refusal) => panic!("refus de l'événement attendu : {refusal:?}"),
    }
}

fn read(event: &str) -> Result<CotObservation, EventError> {
    read_bytes(event.as_bytes())
}

fn with(name: &str, value: &str) -> Result<CotObservation, EventError> {
    read(&xml(&[(name, Some(value))]))
}

#[test]
fn reads_every_field() {
    assert_eq!(
        read(&xml(&[])),
        Ok(CotObservation {
            uid: Uid::new("u1").expect("UID"),
            connection: ConnectionId::new("tak").expect("connexion"),
            cot_type: CotType::new("a-f-G").expect("type"),
            time: UnixMillis(1_767_225_600_000),
            stale: UnixMillis(1_767_225_660_000),
            lat: Latitude::from_e7(488_566_000).expect("latitude"),
            lon: Longitude::from_e7(-23_522_000).expect("longitude"),
            hae: Some(Altitude::from_cm(3500)),
            ce: None,
            le: Some(Precision::from_cm(250)),
        })
    );
}

#[test]
fn each_mandatory_attribute_is_required() {
    for (name, attribute) in [
        ("version", Attribute::Version),
        ("uid", Attribute::Uid),
        ("type", Attribute::CotType),
        ("time", Attribute::Time),
        ("stale", Attribute::Stale),
        ("lat", Attribute::Lat),
        ("lon", Attribute::Lon),
    ] {
        assert_eq!(
            read(&xml(&[(name, None)])),
            Err(EventError::Missing(attribute)),
            "{name}"
        );
    }
}

#[test]
fn start_and_the_three_precisions_are_optional() {
    let seen = read(&xml(&[
        ("start", None),
        ("hae", None),
        ("ce", None),
        ("le", None),
    ]))
    .expect("accepté");
    assert_eq!((seen.hae, seen.ce, seen.le), (None, None, None));
}

#[test]
fn one_point_child_of_event_is_required() {
    let head = attributes(&EVENT, &[]);
    let point = format!("<point{}/>", attributes(&POINT, &[]));
    for event in [
        format!("<event{head}/>"),
        format!("<event{head}></event>"),
        format!("<event{head}><detail>{point}</detail></event>"),
    ] {
        assert_eq!(read(&event), Err(EventError::MissingPoint), "{event}");
    }
    assert_eq!(
        read(&format!("<event{head}>{point}{point}</event>")),
        Err(EventError::DuplicatePoint)
    );
    assert!(read(&format!(
        "<event{head}><point{}></point></event>",
        attributes(&POINT, &[])
    ))
    .is_ok());
}

#[test]
fn only_cot_version_2_is_read() {
    for version in ["1.0", "2", "2.1", ""] {
        assert_eq!(
            with("version", version),
            Err(EventError::Invalid(Attribute::Version)),
            "{version}"
        );
    }
}

#[test]
fn text_lengths_are_those_of_the_content() {
    for (name, field, max) in [("uid", Field::Uid, 64), ("type", Field::CotType, 32)] {
        assert!(with(name, &"x".repeat(max)).is_ok());
        for len in [0, max + 1] {
            assert_eq!(
                with(name, &"x".repeat(len)),
                Err(EventError::Field(FieldError::TextLength {
                    field,
                    len,
                    max
                }))
            );
        }
    }
}

fn lat(value: &str) -> Result<i32, EventError> {
    with("lat", value).map(|seen| seen.lat.e7())
}

fn lon(value: &str) -> Result<i32, EventError> {
    with("lon", value).map(|seen| seen.lon.e7())
}

#[test]
fn positions_round_to_the_nearest_e7_half_away_from_zero() {
    for (text, e7) in [
        ("0", 0),
        ("0.00000004999", 0),
        ("0.00000005", 1),
        ("-0.00000004999", 0),
        ("-0.00000005", -1),
        ("12.34567894999999999999", 123_456_789),
        ("12.34567895", 123_456_790),
        ("+1.5", 15_000_000),
        (".5", 5_000_000),
        ("5.", 50_000_000),
        ("1.0E-4", 1000),
        ("1.5e+1", 150_000_000),
        ("1500E-2", 150_000_000),
        ("5E-9", 0),
        ("5E-8", 1),
        ("0E999999999999999999999", 0),
        ("1E-999999999999999999999", 0),
        ("000000000000000000000000001", 10_000_000),
    ] {
        assert_eq!(lat(text), Ok(e7), "{text}");
    }
}

#[test]
fn position_bounds_are_judged_before_rounding() {
    assert_eq!(lat("90"), Ok(900_000_000));
    assert_eq!(lat("-90.000000000"), Ok(-900_000_000));
    assert_eq!(lon("180"), Ok(1_800_000_000));
    assert_eq!(lon("-180"), Ok(-1_800_000_000));
    for text in [
        "90.000000001",
        "-90.000000001",
        "91",
        "1E99999999999999999999",
    ] {
        assert_eq!(
            lat(text),
            Err(EventError::OutOfRange(Attribute::Lat)),
            "{text}"
        );
    }
    for text in ["180.000000001", "-180.000000001"] {
        assert_eq!(
            lon(text),
            Err(EventError::OutOfRange(Attribute::Lon)),
            "{text}"
        );
    }
}

#[test]
fn what_is_not_a_decimal_number_is_refused() {
    for text in [
        "", "NaN", "inf", "-inf", "INF", "Infinity", "1,5", " 1", "1 ", "0x10", "--1", "+", ".",
        "1.2.3", "1e", "e5", "1e+", "1e1.5", "١",
    ] {
        for (name, attribute) in [
            ("lat", Attribute::Lat),
            ("lon", Attribute::Lon),
            ("hae", Attribute::Hae),
            ("ce", Attribute::Ce),
            ("le", Attribute::Le),
        ] {
            assert_eq!(
                with(name, text),
                Err(EventError::Invalid(attribute)),
                "{name}={text}"
            );
        }
    }
}

fn hae(value: &str) -> Result<Option<i32>, EventError> {
    with("hae", value).map(|seen| seen.hae.map(Altitude::cm))
}

fn ce(value: &str) -> Result<Option<u32>, EventError> {
    with("ce", value).map(|seen| seen.ce.map(Precision::cm))
}

fn le(value: &str) -> Result<Option<u32>, EventError> {
    with("le", value).map(|seen| seen.le.map(Precision::cm))
}

#[test]
fn altitude_and_precisions_round_to_the_nearest_centimetre() {
    assert_eq!(hae("0.00499"), Ok(Some(0)));
    assert_eq!(hae("0.005"), Ok(Some(1)));
    assert_eq!(hae("-0.00499"), Ok(Some(0)));
    assert_eq!(hae("-0.005"), Ok(Some(-1)));
    assert_eq!(ce("1.23499"), Ok(Some(123)));
    assert_eq!(ce("1.235"), Ok(Some(124)));
    assert_eq!(le("-0.0"), Ok(Some(0)));
}

#[test]
fn unknown_value_9999999_is_absent_however_written() {
    for text in [
        "9999999",
        "9999999.0",
        "9999999.000",
        "+9999999",
        "9.999999E6",
    ] {
        assert_eq!(hae(text), Ok(None), "{text}");
        assert_eq!(ce(text), Ok(None), "{text}");
        assert_eq!(le(text), Ok(None), "{text}");
    }
}

#[test]
fn neighbours_of_the_unknown_value_are_real_values() {
    for (text, cm) in [
        ("9999998.99", 999_999_899),
        ("9999999.000001", 999_999_900),
        ("9999999.01", 999_999_901),
        ("9999.99", 999_999),
        ("999999", 99_999_900),
    ] {
        assert_eq!(hae(text), Ok(Some(cm)), "{text}");
        assert_eq!(ce(text), Ok(u32::try_from(cm).ok()), "{text}");
        assert_eq!(le(text), Ok(u32::try_from(cm).ok()), "{text}");
    }
    assert_eq!(hae("-9999999"), Ok(Some(-999_999_900)));
}

#[test]
fn precisions_are_never_negative() {
    for text in ["-1", "-0.001", "-9999999"] {
        assert_eq!(
            ce(text),
            Err(EventError::OutOfRange(Attribute::Ce)),
            "{text}"
        );
        assert_eq!(
            le(text),
            Err(EventError::OutOfRange(Attribute::Le)),
            "{text}"
        );
    }
}

#[test]
fn values_that_do_not_fit_the_content_are_refused() {
    assert_eq!(hae("21474836.47"), Ok(Some(i32::MAX)));
    assert_eq!(hae("-21474836.48"), Ok(Some(i32::MIN)));
    for text in ["21474836.475", "-21474836.485", "1E30"] {
        assert_eq!(
            hae(text),
            Err(EventError::OutOfRange(Attribute::Hae)),
            "{text}"
        );
    }
    assert_eq!(ce("42949672.95"), Ok(Some(u32::MAX)));
    for text in ["42949672.955", "1E30"] {
        assert_eq!(
            ce(text),
            Err(EventError::OutOfRange(Attribute::Ce)),
            "{text}"
        );
    }
}

fn time(value: &str) -> Result<u64, EventError> {
    with("time", value).map(|seen| seen.time.0)
}

#[test]
fn dates_are_read_with_z_or_an_offset_and_truncated_to_the_millisecond() {
    for (text, ms) in [
        ("1970-01-01T00:00:00Z", 0),
        ("1970-01-01T00:00:00.0009Z", 0),
        ("1970-01-01T00:00:00.001Z", 1),
        ("1970-01-01T00:00:00.5Z", 500),
        ("1970-01-01T00:00:00.05Z", 50),
        ("1970-01-01T00:00:00.9999999999Z", 999),
        ("1970-01-02T01:01:01Z", 90_061_000),
        ("1970-02-01T00:00:00Z", 2_678_400_000),
        ("2000-02-29T00:00:00Z", 951_782_400_000),
        ("2024-02-29T12:00:00Z", 1_709_208_000_000),
        ("2024-03-01T00:00:00Z", 1_709_251_200_000),
        ("2026-12-31T23:59:59Z", 1_798_761_599_000),
        ("2026-01-01T01:30:00+01:30", 1_767_225_600_000),
        ("2025-12-31T22:45:00-01:15", 1_767_225_600_000),
        ("2026-01-01T14:00:00+14:00", 1_767_225_600_000),
        ("1969-12-31T23:00:00-01:00", 0),
        ("9999-12-31T23:59:59.999Z", 253_402_300_799_999),
        ("2026-01-31T00:00:00Z", 1_769_817_600_000),
        ("2026-04-30T00:00:00Z", 1_777_507_200_000),
        ("2026-07-31T00:00:00Z", 1_785_456_000_000),
        ("2026-11-30T00:00:00Z", 1_795_996_800_000),
        ("2026-02-28T00:00:00Z", 1_772_236_800_000),
        ("2100-03-01T00:00:00Z", 4_107_542_400_000),
        ("2026-01-01T01:59:00+01:59", 1_767_225_600_000),
        ("2025-12-31T10:00:00-14:00", 1_767_225_600_000),
    ] {
        assert_eq!(time(text), Ok(ms), "{text}");
    }
    assert_eq!(
        with("stale", "1970-01-01T00:00:01Z").map(|seen| seen.stale),
        Ok(UnixMillis(1000))
    );
}

#[test]
fn invalid_dates_are_refused() {
    for text in [
        "",
        "2026-02-29T00:00:00Z",
        "1900-02-29T00:00:00Z",
        "2026-04-31T00:00:00Z",
        "2026-06-31T00:00:00Z",
        "2026-09-31T00:00:00Z",
        "2026-11-31T00:00:00Z",
        "2100-02-29T00:00:00Z",
        "2026-01-01T00:00:00-14:01",
        "2026-00-01T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-01-00T00:00:00Z",
        "2026-01-32T00:00:00Z",
        "2026-01-01T24:00:00Z",
        "2026-01-01T00:60:00Z",
        "2026-01-01T00:00:60Z",
        "1969-12-31T23:59:59.9999Z",
        "1970-01-01T00:00:00+00:01",
        "2026-01-01T00:00:00",
        "2026-01-01 00:00:00Z",
        "2026-01-01t00:00:00z",
        "2026-01-01T00:00:00.Z",
        "2026-01-01T00:00:00.1aZ",
        "2026-01-01T00:00:00+0100",
        "2026-01-01T00:00:00+14:01",
        "2026-01-01T00:00:00+15:00",
        "2026-01-01T00:00:00+01:60",
        "2026-01-01T00:00:00Zx",
        "26-01-01T00:00:00Z",
        "+026-01-01T00:00:00Z",
        "2026-1-01T00:00:00Z",
        "2026-01-01T0:00:00Z",
        "２026-01-01T00:00:00Z",
    ] {
        assert_eq!(
            time(text),
            Err(EventError::Invalid(Attribute::Time)),
            "{text}"
        );
        assert_eq!(
            with("stale", text).map(|seen| seen.stale),
            Err(EventError::Invalid(Attribute::Stale)),
            "{text}"
        );
    }
}

#[test]
fn the_five_xml_entities_and_character_references_are_read() {
    let seen = with("uid", "&amp;&lt;&gt;&apos;&quot;&#65;&#x42;").expect("accepté");
    assert_eq!(seen.uid.as_str(), "&<>'\"AB");
}

#[test]
fn line_breaks_follow_xml_attribute_normalisation() {
    // Un blanc littéral devient une espace (XML 1.0 §3.3.3) ; `&#10;` reste un saut de ligne.
    let uid = |text: &str| with("uid", text).map(|seen| seen.uid.as_str().to_owned());
    assert_eq!(uid("a\nb\tc\r\nd"), Ok("a b c d".to_owned()));
    assert_eq!(uid("a&#10;b"), Ok("a\nb".to_owned()));
}

#[test]
fn uids_are_kept_without_unicode_normalisation() {
    let uid = |text: &str| with("uid", text).map(|seen| seen.uid.as_str().to_owned());
    assert_eq!(uid("a\u{202e}b"), Ok("a\u{202e}b".to_owned()));
    let composed = uid("\u{e9}").expect("composée");
    let decomposed = uid("e\u{301}").expect("décomposée");
    assert_eq!((composed.len(), decomposed.len()), (2, 3));
    assert_ne!(composed, decomposed);
}

#[test]
fn characters_that_xml_forbids_are_refused() {
    for text in [
        "a\0b",
        "a\u{1}b",
        "a\u{fffe}b",
        "a\u{ffff}b",
        "a&#0;b",
        "a&#1;b",
        "a&#xFFFE;b",
    ] {
        assert_eq!(with("uid", text), Err(EventError::Malformed), "{text:?}");
    }
    let head = attributes(&EVENT, &[]);
    let point = attributes(&POINT, &[]);
    for detail in ["\0", "&#1;", "<a b=\"&#1;\"/>", "<!--\u{1}-->"] {
        let event = format!("<event{head}><point{point}/><detail>{detail}</detail></event>");
        assert_eq!(read(&event), Err(EventError::Malformed), "{detail:?}");
    }
}

#[test]
fn an_attribute_given_twice_is_refused_wherever_it_is() {
    let head = attributes(&EVENT, &[]);
    let point = attributes(&POINT, &[]);
    for event in [
        format!("<event{head} uid=\"u2\"><point{point}/></event>"),
        format!("<event{head}><point{point} lat=\"1\"/></event>"),
        format!("<event{head}><point{point}/><detail><a b=\"1\" b=\"2\"/></detail></event>"),
    ] {
        assert_eq!(read(&event), Err(EventError::DuplicateAttribute), "{event}");
    }
}

#[test]
fn malformed_xml_inside_an_event_is_refused() {
    let head = attributes(&EVENT, &[]);
    let point = attributes(&POINT, &[]);
    for detail in [
        "<a b=1/>",
        "<a b/>",
        "<a b=\"<\"/>",
        "<a b=\"1\"c=\"2\"/>",
        "<a b=\"&x;\"/>",
        "<a b=\"&amp\"/>",
        "&x;",
        "a & b",
        "]]>",
        "<1a/>",
        "<-a/>",
        "<a$/>",
        "< a/>",
        "<a 1b=\"1\"/>",
        "<!-- a -- b -->",
        "<?xml version=\"1.0\"?>",
    ] {
        let event = format!("<event{head}><point{point}/><detail>{detail}</detail></event>");
        assert_eq!(read(&event), Err(EventError::Malformed), "{detail}");
    }
}

#[test]
fn any_well_formed_detail_is_ignored() {
    let head = attributes(&EVENT, &[]);
    let point = attributes(&POINT, &[]);
    let detail = "<a:b-c.d _e='>' f = \"/\">t &amp; &#233; ]] <![CDATA[<x]]><!-- <y> --><?z w?>\
                  <é/></a:b-c.d >";
    let event = format!("<event{head}><point{point}/><detail>{detail}</detail></event>");
    assert_eq!(read(&event), read(&xml(&[])));
}

#[test]
fn bytes_that_are_not_utf8_refuse_the_event() {
    let mut bytes = xml(&[]).into_bytes();
    let uid = bytes.windows(2).position(|w| w == b"u1").expect("UID");
    bytes[uid] = 0xff;
    assert_eq!(read_bytes(&bytes), Err(EventError::NotUtf8));
}
