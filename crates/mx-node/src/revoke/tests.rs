use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

use matrix::mx_core::{EntityName, Envelope, Operation, Priority};
use matrix::mx_crypto::{seal, Ed25519Signer};
use matrix::mx_registry;
use matrix::ports::Signer;
use proptest::prelude::*;

use super::*;
use crate::hex;

/// Graines des trois administrateurs, du nœud exclu et d'un autre nœud.
const ADMINS: [u8; 3] = [1, 2, 3];
const LOST: u8 = 4;
const OTHER: u8 = 5;

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn key(seed: u8) -> PublicKey {
    signer(seed).public_key()
}

fn envelope((entity, payload): (EntityName, Vec<u8>), author: u8) -> Envelope {
    let author = signer(author);
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(1_000),
        author.public_key(),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    seal(&op, &author).expect("scellement")
}

fn revoked(theatre: &str, target: u8, horizon: u64, author: u8) -> Envelope {
    let content = mx_registry::revocation(theatre, &key(target), Hlc::from_raw(horizon));
    envelope(content.expect("révocation"), author)
}

fn line(author: u8) -> String {
    hex::encode(&revoked("t1", LOST, 7, author).encode())
}

/// Dossier neuf, supprimé avec la valeur.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // Un échec ici ne doit pas masquer celui du test.
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Scratch {
    static DIRS: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "mx-node-revoke-{}-{}",
        std::process::id(),
        DIRS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("dossier");
    Scratch(dir)
}

/// Droits à `admins` clés d'administration, où `LOST` et `OTHER` sont enrôlés.
fn rights(dir: &Scratch, admins: usize) -> Rights {
    let anchor: Vec<String> = ADMINS[..admins]
        .iter()
        .map(|&admin| format!("\"{}\"", hex::encode(&key(admin).0)))
        .collect();
    let operations: Vec<String> = [LOST, OTHER]
        .iter()
        .map(|&node| {
            let content = mx_registry::enrolment("t1", &key(node)).expect("enrôlement");
            format!(
                "\"{}\"",
                hex::encode(&envelope(content, ADMINS[0]).encode())
            )
        })
        .collect();
    let path = dir.0.join("rights.toml");
    let text = format!(
        "version = 1\ntheatre = \"t1\"\nanchor = [{}]\noperations = [{}]\n",
        anchor.join(", "),
        operations.join(", ")
    );
    fs::write(&path, text).expect("droits");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("mode");
    }
    Rights::from_file(path).expect("droits")
}

fn file_text(lines: &[String]) -> String {
    let lines: Vec<String> = lines.iter().map(|line| format!("\"{line}\"")).collect();
    format!(
        "version = 1\ntheatre = \"t1\"\noperations = [{}]\n",
        lines.join(", ")
    )
}

/// Refus d'un fichier de contenu `content`, lu avec trois administrateurs, sans le chemin.
fn refusal(content: impl AsRef<[u8]>) -> String {
    let dir = scratch();
    let rights = rights(&dir, 3);
    let path = dir.0.join("lost.toml");
    fs::write(&path, content).expect("écriture");
    let refused = read(&path, &rights).expect_err("refus").to_string();
    refused.replace(&format!("{path:?}"), "F")
}

#[test]
fn a_file_is_read_with_its_target_date_and_signatures() {
    let dir = scratch();
    let rights = rights(&dir, 3);
    let path = dir.0.join("lost.toml");
    fs::write(&path, file_text(&[line(1), line(2)])).expect("écriture");
    let read = read(&path, &rights).expect("fichier");
    assert_eq!(read.target(), key(LOST));
    assert_eq!(read.horizon(), Hlc::from_raw(7));
    assert_eq!(read.signatures(), 2);
}

#[test]
fn a_faulty_line_refuses_the_whole_file() {
    let mut forged = revoked("t1", LOST, 7, 2).encode();
    *forged.last_mut().expect("octet") ^= 1;
    let outsider = hex::encode(&key(9).0);
    let cases = [
        (
            hex::encode(&forged),
            "signature refusée : signature invalide".to_owned(),
        ),
        (
            line(2)[..40].to_owned(),
            "enveloppe illisible : octets mal formés".to_owned(),
        ),
        (
            line(2).to_uppercase(),
            "hexadécimal en minuscules attendu".to_owned(),
        ),
        (
            hex::encode(&revoked("t2", LOST, 7, 2).encode()),
            "refusée par le registre : théâtre \"t2\" au lieu de \"t1\"".to_owned(),
        ),
        (
            line(9),
            format!(
                "la clé {outsider} n'est pas une clé d'administration de ce fichier des droits"
            ),
        ),
        (
            hex::encode(
                &envelope(
                    mx_registry::enrolment("t1", &key(LOST)).expect("enrôlement"),
                    2,
                )
                .encode(),
            ),
            "ce n'est pas une révocation".to_owned(),
        ),
        (
            hex::encode(&revoked("t1", OTHER, 7, 2).encode()),
            "elle vise une autre clé (ou une autre date) que la première".to_owned(),
        ),
        (
            hex::encode(&revoked("t1", LOST, 8, 2).encode()),
            "elle vise une autre clé (ou une autre date) que la première".to_owned(),
        ),
        (line(1), "même administrateur que l'opération 1".to_owned()),
    ];
    for (second, message) in cases {
        let refused = refusal(file_text(&[line(1), second]));
        assert_eq!(refused, format!("F : opération 2 : {message}"));
    }
}

#[test]
fn a_target_that_is_not_enrolled_is_refused() {
    for target in [9, ADMINS[1]] {
        let unknown = hex::encode(&revoked("t1", target, 7, 1).encode());
        let message = format!(
            "F : la clé {} n'est pas enrôlée dans les droits : rien n'est signé",
            hex::encode(&key(target).0)
        );
        assert_eq!(refusal(file_text(&[unknown])), message);
    }
}

#[test]
fn a_file_that_is_not_the_expected_form_is_refused() {
    let good = file_text(&[line(1)]);
    let version = good.replace("version = 1", "version = 2");
    assert_eq!(refusal(version), "F : version 2 au lieu de 1");
    let theatre = good.replace("\"t1\"", "\"t2\"");
    assert_eq!(refusal(theatre), "F : théâtre \"t2\" au lieu de \"t1\"");
    assert_eq!(refusal(file_text(&[])), "F : `operations` est vide");
    let unknown = refusal(format!("{good}anchor = []\n"));
    assert!(
        unknown.starts_with("F, ligne 4 : unknown field `anchor`"),
        "{unknown}"
    );
    let escaped = refusal(format!("{good}\"\\u202e\" = 1\n"));
    assert!(escaped.contains("\\u{202e}"), "{escaped}");
    assert!(refusal("version =").starts_with("F, ligne 1 : "));
    assert_eq!(refusal([0xff, 0xfe]), "F n'est pas un texte UTF-8");
}

#[test]
fn a_file_over_one_mebibyte_is_refused() {
    let mut content = file_text(&[line(1)]).into_bytes();
    content.resize(1 << 20, b'\n');
    let dir = scratch();
    let rights = rights(&dir, 3);
    let path = dir.0.join("lost.toml");
    fs::write(&path, &content).expect("écriture");
    assert!(read(&path, &rights).is_ok());
    content.push(b'\n');
    assert_eq!(refusal(&content), "F est trop grand");
}

/// La lecture ne contrôle pas les droits du fichier.
#[cfg(unix)]
#[test]
fn a_file_writable_by_others_is_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch();
    let rights = rights(&dir, 3);
    let path = dir.0.join("lost.toml");
    fs::write(&path, file_text(&[line(1)])).expect("écriture");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).expect("mode");
    assert!(read(&path, &rights).is_ok());
}

#[test]
fn one_signature_is_enough_below_three_administration_keys() {
    // Clés d'administration, signatures présentes, signatures manquantes.
    for (admins, signed, missing) in [
        (1, 1, 0),
        (2, 1, 0),
        (2, 2, 0),
        (3, 1, 1),
        (3, 2, 0),
        (3, 3, 0),
    ] {
        let dir = scratch();
        let rights = rights(&dir, admins);
        let path = dir.0.join("lost.toml");
        let lines: Vec<String> = ADMINS[..signed].iter().map(|&admin| line(admin)).collect();
        fs::write(&path, file_text(&lines)).expect("écriture");
        let read = read(&path, &rights).expect("fichier");
        let counted = (read.signatures(), read.missing());
        assert_eq!(
            counted,
            (signed, missing),
            "{admins} clés, {signed} signatures"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Des octets quelconques, seuls ou mis à la place d'une partie d'un bon fichier.
    #[test]
    fn no_content_makes_the_reading_panic(
        noise in proptest::collection::vec(any::<u8>(), 0..300),
        at in any::<proptest::sample::Index>(),
    ) {
        let dir = scratch();
        let rights = rights(&dir, 3);
        let path = dir.0.join("lost.toml");
        let good = file_text(&[line(1)]).into_bytes();
        let start = at.index(good.len());
        let mut spliced = good.clone();
        spliced.splice(start..(start + noise.len()).min(good.len()), noise.iter().copied());
        for content in [noise.clone(), spliced, file_text(&[hex::encode(&noise)]).into_bytes()] {
            fs::write(&path, content).expect("écriture");
            // Seule l'absence de panique est attendue : un remplacement peut être sans effet.
            let _ = read(&path, &rights);
        }
    }
}
