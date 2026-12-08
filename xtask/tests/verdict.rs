//! `xtask check-review` jugé par le binaire : le verdict `code-review` doit viser la tête
//! actuelle de la PR (D-109).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const OLD: &str = "fedcba9876543210fedcba9876543210fedcba98";

fn check(name: &str, head: &str, comments: &str) -> Output {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("verdict");
    fs::create_dir_all(&dir).expect("répertoire");
    let file = dir.join(format!("{name}.json"));
    fs::write(&file, comments).expect("écriture");
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["check-review", "--head", head, "--comments"])
        .arg(&file)
        .output()
        .expect("lancement de xtask")
}

fn comment(association: &str, body: &str) -> String {
    format!(
        "{{\"author_association\":\"{association}\",\"body\":{}}}",
        serde_json::to_string(body).expect("json")
    )
}

fn code(output: &Output) -> Option<i32> {
    output.status.code()
}

fn verdict(sha: &str) -> String {
    comment(
        "OWNER",
        &format!("code-review : APPROUVÉ @{sha}\n\nDeux axes, aucun mineur."),
    )
}

#[test]
fn long_sha_verdict_on_head_passes() {
    let body = format!("code-review : APPROUVÉ @{HEAD}");
    let json = format!("[{}]", comment("OWNER", &body));
    assert_eq!(code(&check("long", HEAD, &json)), Some(0));
}

#[test]
fn short_sha_verdict_on_head_passes() {
    let json = format!("[{}]", verdict(&HEAD[..7]));
    assert_eq!(code(&check("short", HEAD, &json)), Some(0));
}

#[test]
fn verdict_on_an_older_head_is_stale() {
    for (name, sha) in [("stale-long", OLD), ("stale-short", &OLD[..7])] {
        let json = format!("[{}]", verdict(sha));
        assert_eq!(code(&check(name, HEAD, &json)), Some(1), "{name}");
    }
}

#[test]
fn any_matching_verdict_among_several_comments_passes() {
    let other = comment("OWNER", "Merci, je regarde.");
    let json = format!("[{}, {}, {other}]", verdict(OLD), verdict(&HEAD[..10]));
    assert_eq!(code(&check("several", HEAD, &json)), Some(0));
}

#[test]
fn no_comment_or_no_verdict_fails() {
    assert_eq!(code(&check("empty", HEAD, "[]")), Some(1));
    let json = format!("[{}]", comment("OWNER", "RAS"));
    assert_eq!(code(&check("none", HEAD, &json)), Some(1));
}

#[test]
fn only_trusted_associations_count() {
    let body = format!("code-review : APPROUVÉ @{HEAD}");
    for trusted in ["OWNER", "MEMBER", "COLLABORATOR"] {
        let json = format!("[{}]", comment(trusted, &body));
        assert_eq!(code(&check("trusted", HEAD, &json)), Some(0), "{trusted}");
    }
    for other in [
        "CONTRIBUTOR",
        "FIRST_TIMER",
        "FIRST_TIME_CONTRIBUTOR",
        "NONE",
        "MANNEQUIN",
    ] {
        let json = format!("[{}]", comment(other, &body));
        assert_eq!(code(&check("untrusted", HEAD, &json)), Some(1), "{other}");
    }
    let missing = format!(
        "[{{\"body\":{}}}]",
        serde_json::to_string(&body).expect("json")
    );
    assert_eq!(code(&check("missing", HEAD, &missing)), Some(1));
}

#[test]
fn the_comment_must_start_with_the_verdict() {
    let late = format!("Voir plus bas.\ncode-review : APPROUVÉ @{HEAD}");
    let json = format!("[{}]", comment("OWNER", &late));
    assert_eq!(code(&check("late", HEAD, &json)), Some(1));
}

#[test]
fn the_sha_must_be_a_hex_token_of_at_least_seven_characters() {
    for (name, sha) in [
        ("empty-sha", ""),
        ("six", &HEAD[..6]),
        ("glued", "0123456789abcdefXYZ"),
        ("punct", "0123456789abcdef."),
    ] {
        let json = format!("[{}]", verdict(sha));
        assert_eq!(code(&check(name, HEAD, &json)), Some(1), "{name}");
    }
    let json = format!("[{}]", verdict(&HEAD[..7].to_uppercase()));
    assert_eq!(code(&check("upper", HEAD, &json)), Some(0));
    let seven = format!("[{}]", verdict(&HEAD[..7]));
    assert_eq!(code(&check("seven", HEAD, &seven)), Some(0));
}

#[test]
fn a_sha_longer_than_the_head_is_not_a_prefix() {
    let json = format!("[{}]", verdict(&format!("{HEAD}0")));
    assert_eq!(code(&check("longer", HEAD, &json)), Some(1));
}

#[test]
fn paginated_pages_are_concatenated_arrays() {
    let json = format!("[{}][{}]", verdict(OLD), verdict(HEAD));
    assert_eq!(code(&check("pages", HEAD, &json)), Some(0));
}

#[test]
fn unreadable_input_is_a_usage_error() {
    assert_eq!(code(&check("garbage", HEAD, "{not json")), Some(2));
    let missing = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["check-review", "--head", HEAD, "--comments", "absent.json"])
        .output()
        .expect("lancement");
    assert_eq!(code(&missing), Some(2));
    let bad_head = check("bad-head", "pas-un-sha", "[]");
    assert_eq!(code(&bad_head), Some(2));
}
