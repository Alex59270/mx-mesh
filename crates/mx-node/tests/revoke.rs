//! La commande d'exclusion, par la bibliothèque et par le programme.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{empty_dir, hex, key, rights_text, seed, signed, signer, write, ADMIN, NODE_A};
use matrix::mx_core::{Hlc, PublicKey, UnixMillis};
use matrix::mx_registry;
use matrix::ports::AccessPolicy;
use mx_adapter_cot::{EntityArea, Uid};
use mx_node::{prepare_revocation, PreparedRevocation, RevocationRequest, RevokeError, Rights};

/// Graines des deux autres administrateurs.
const SECOND: u8 = 0xa1;
const THIRD: u8 = 0xa2;
/// 2026-12-30T12:00:00Z, l'heure du poste des essais.
const NOW: UnixMillis = UnixMillis(1_798_632_000_000);
const DATE: &str = "2026-12-20T10:00:00Z";

/// Un dossier avec les droits et les clés : `NODE_A` est enrôlée et écrit sous `c1/obs`.
struct Trial {
    dir: PathBuf,
}

impl Trial {
    fn new(admins: &[u8]) -> Self {
        Self::with(admins, &[])
    }

    fn with(admins: &[u8], more: &[String]) -> Self {
        let dir = empty_dir();
        let node = key(NODE_A);
        let mut operations = vec![
            signed(
                mx_registry::enrolment("t1", &node).expect("enrôlement"),
                &signer(admins[0]),
            ),
            signed(
                mx_registry::acl_grant("t1", &node, &"c1/obs".parse().expect("préfixe"))
                    .expect("droit"),
                &signer(admins[0]),
            ),
        ];
        operations.extend_from_slice(more);
        let anchor: Vec<PublicKey> = admins.iter().map(|&admin| key(admin)).collect();
        write(&dir.join("rights.toml"), rights_text(&anchor, &operations));
        for &admin in admins {
            secret(&dir.join(format!("{admin:02x}.key")), &seed(admin));
        }
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn prepare_at(
        &self,
        admin: u8,
        target: &PublicKey,
        date: &str,
        file: &str,
    ) -> Result<PreparedRevocation, RevokeError> {
        self.prepare_when(NOW, admin, target, date, file)
    }

    fn prepare_when(
        &self,
        now: UnixMillis,
        admin: u8,
        target: &PublicKey,
        date: &str,
        file: &str,
    ) -> Result<PreparedRevocation, RevokeError> {
        let request = RevocationRequest {
            rights: &self.path("rights.toml"),
            admin_key: &self.path(&format!("{admin:02x}.key")),
            target: &hex(&target.0),
            date,
            file: &self.path(file),
        };
        prepare_revocation(&request, now)
    }

    fn prepare(&self, admin: u8) -> Result<PreparedRevocation, RevokeError> {
        self.prepare_at(admin, &key(NODE_A), DATE, "lost.toml")
    }

    fn sign(&self, admin: u8) -> String {
        let prepared = self.prepare(admin).expect("préparation");
        prepared.sign().expect("signature").to_string()
    }

    /// Complète la copie des droits avec les lignes du fichier d'exclusion `file`.
    fn complete(&self, file: &str) -> Rights {
        let table = |name: &str| {
            let text = std::fs::read_to_string(self.path(name)).expect("lecture");
            toml::from_str::<toml::Table>(&text).expect("TOML")
        };
        let mut rights = table("rights.toml");
        let added = table(file)["operations"].as_array().expect("liste").clone();
        let operations = rights["operations"].as_array_mut().expect("liste");
        operations.extend(added);
        write(&self.path("rights.toml"), rights.to_string());
        Rights::from_file(self.path("rights.toml")).expect("droits complétés")
    }

    fn names(&self) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(&self.dir)
            .expect("dossier")
            .map(|entry| {
                let path = entry.expect("entrée").path();
                let content = std::fs::read(&path).unwrap_or_default();
                (path.display().to_string(), content)
            })
            .collect();
        files.sort();
        files
    }
}

fn secret(path: &Path, content: &[u8]) {
    write(path, content);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).expect("mode");
    }
}

const EXCLUDED: &str = "machine exclue à partir du ";
const NOT_EXCLUDED: &str = "la machine n'est PAS exclue";

#[test]
fn preparing_shows_everything_and_writes_nothing() {
    let trial = Trial::new(&[ADMIN]);
    let before = trial.names();
    let said = trial.prepare(ADMIN).expect("préparation").to_string();
    for expected in [
        hex(&key(NODE_A).0),
        format!("date demandée     : {DATE}"),
        "heure de ce poste : 2026-12-30T12:00:00Z".to_owned(),
        format!("signée par        : {}", hex(&key(ADMIN).0)),
        "signatures        : 1\n".to_owned(),
        format!("{EXCLUDED}{DATE}"),
        "d'un seul nœud".to_owned(),
        "\n  1. Compléter d'abord".to_owned(),
        "\n  2. Ajouter ensuite ces lignes".to_owned(),
        "reliait seule deux parties du réseau, comme au milieu d'une chaîne".to_owned(),
        "un nœud de chaque côté".to_owned(),
        "n'affiche pas les exclusions reçues".to_owned(),
        "ne l'apprend qu'à son retour".to_owned(),
        "reçoit toujours".to_owned(),
        "dernier contact sûr".to_owned(),
        "révocation garantie hors partition simultanée".to_owned(),
        "Rien n'est écrit sans `--sign`".to_owned(),
    ] {
        assert!(said.contains(&expected), "{expected} : {said}");
    }
    assert_eq!(trial.names(), before);
}

#[test]
fn the_effect_comes_from_the_registry() {
    let excluded = |by: u8| {
        let content = mx_registry::revocation("t1", &key(ADMIN), Hlc::from_raw(2_000));
        signed(content.expect("révocation"), &signer(by))
    };
    let trial = Trial::with(
        &[ADMIN, SECOND, THIRD],
        &[excluded(SECOND), excluded(THIRD)],
    );
    trial.sign(ADMIN);
    let said = trial.sign(SECOND);
    assert!(said.contains("signatures        : 2\n"), "{said}");
    assert!(said.contains(NOT_EXCLUDED), "{said}");
    assert!(!said.contains(EXCLUDED), "{said}");
    assert!(!said.contains("Il manque"), "{said}");
}

#[test]
fn a_target_already_excluded_shows_the_date_of_the_registry() {
    let earlier = mx_registry::revocation(
        "t1",
        &key(NODE_A),
        // 2026-12-01T00:00:00Z, dernière milliseconde comprise.
        Hlc::from_raw((1_796_083_200_000 << 16) | 0xffff),
    );
    let earlier = signed(earlier.expect("révocation"), &signer(ADMIN));
    let trial = Trial::with(&[ADMIN], &[earlier]);
    let said = trial.sign(ADMIN);
    assert!(
        said.contains(&format!("date demandée     : {DATE}")),
        "{said}"
    );
    let from = format!("{EXCLUDED}2026-12-01T00:00:00Z");
    assert!(said.contains(&from), "{said}");
}

#[test]
fn with_three_administration_keys_the_second_signature_excludes() {
    let trial = Trial::new(&[ADMIN, SECOND, THIRD]);
    let first = trial.sign(ADMIN);
    assert!(first.contains(NOT_EXCLUDED), "{first}");
    assert!(
        first.contains("Il manque au moins 1 signature(s)."),
        "{first}"
    );
    let second = trial.sign(SECOND);
    assert!(second.contains(&format!("{EXCLUDED}{DATE}")), "{second}");
}

#[test]
fn the_signed_file_makes_the_rights_refuse_later_writes() {
    let trial = Trial::new(&[ADMIN]);
    let said = trial.sign(ADMIN);
    assert!(said.contains("Signature écrite dans "), "{said}");
    let rights = trial.complete("lost.toml");
    let area = EntityArea::new("t1", "c1").expect("zone");
    let entity = area.entity(&Uid::new("u").expect("uid")).expect("nom");
    // 2026-12-20T10:00:00Z.
    let date: u64 = 1_797_760_800_000;
    let may = |millis: u64, counter: u64| {
        let at = Hlc::from_raw((millis << 16) | counter);
        rights.registry().can_write(&key(NODE_A), &entity, at)
    };
    assert!(may(date - 1, 0));
    assert!(may(date, 0xffff));
    assert!(!may(date + 1, 0));
}

/// La marche d'avant la mise à jour : la machine n'est plus dans les droits des nœuds, la
/// signature se fait avec une copie où elle figure encore, et les lignes suffisent à leur fichier.
#[test]
fn a_machine_absent_from_the_rights_is_revoked_with_a_copy_that_has_it() {
    let trial = Trial::new(&[ADMIN]);
    let node = key(NODE_A);
    let copy = std::fs::read(trial.path("rights.toml")).expect("copie");
    let without = rights_text(
        &[key(ADMIN)],
        &[signed(
            mx_registry::enrolment("t1", &key(0xc0)).expect("enrôlement"),
            &signer(ADMIN),
        )],
    );
    write(&trial.path("rights.toml"), &without);
    let said = refused(&trial, ADMIN, &node, DATE, "lost.toml");
    assert!(
        said.contains("n'est pas enrôlée dans les droits : rien n'est signé"),
        "{said}"
    );

    write(&trial.path("rights.toml"), copy);
    trial.sign(ADMIN);
    write(&trial.path("rights.toml"), without);
    let rights = trial.complete("lost.toml");
    assert!(rights.registry().revocation_horizon(&node).is_some());
}

/// Refus de la préparation, après avoir vérifié qu'aucun fichier n'a changé.
fn refused(trial: &Trial, admin: u8, target: &PublicKey, date: &str, file: &str) -> String {
    let before = trial.names();
    let refused = trial
        .prepare_at(admin, target, date, file)
        .expect_err("refus");
    assert_eq!(trial.names(), before, "{refused}");
    refused.to_string()
}

#[test]
fn a_wrong_key_or_target_is_refused() {
    let trial = Trial::new(&[ADMIN, SECOND]);
    let node = key(NODE_A);
    secret(&trial.path("e0.key"), &seed(0xe0));
    let said = refused(&trial, 0xe0, &node, DATE, "lost.toml");
    assert!(
        said.contains("n'est pas une clé d'administration"),
        "{said}"
    );
    assert!(said.ends_with("rien n'est signé"), "{said}");
    for target in [key(0xe1), key(SECOND)] {
        let said = refused(&trial, ADMIN, &target, DATE, "lost.toml");
        assert!(
            said.contains("enrôlée dans les droits : rien n'est signé"),
            "{said}"
        );
    }
    for content in [&b"trop court"[..], &[7; 33]] {
        secret(&trial.path("e2.key"), content);
        let said = refused(&trial, 0xe2, &node, DATE, "lost.toml");
        assert!(said.contains("32 octets est attendue"), "{said}");
    }
    let said = refused(&trial, 0xe3, &node, DATE, "lost.toml");
    assert!(said.contains("introuvable"), "{said}");
    assert!(!said.contains("configuration"), "{said}");
    std::fs::remove_file(trial.path("rights.toml")).expect("retrait");
    let said = refused(&trial, ADMIN, &node, DATE, "lost.toml");
    assert!(said.contains("introuvable"), "{said}");
    assert!(!said.contains("configuration"), "{said}");
    for text in ["", "ab", &hex(&node.0).to_uppercase()] {
        let request = RevocationRequest {
            rights: &trial.path("rights.toml"),
            admin_key: &trial.path("a0.key"),
            target: text,
            date: DATE,
            file: &trial.path("lost.toml"),
        };
        let said = prepare_revocation(&request, NOW).expect_err("refus");
        assert_eq!(said, RevokeError::Target, "{text}");
    }
}

#[test]
fn a_second_signature_takes_the_date_of_the_file() {
    let trial = Trial::new(&[ADMIN, SECOND]);
    trial.sign(ADMIN);
    let node = key(NODE_A);
    let said = refused(&trial, SECOND, &node, "2026-12-20T10:00:01Z", "lost.toml");
    let expected = format!("à la date {DATE} : signer la même clé à la même date exactement");
    assert!(said.contains(&expected), "{said}");
    let said = refused(&trial, ADMIN, &node, DATE, "lost.toml");
    assert!(said.contains("a déjà signé"), "{said}");
    std::fs::write(trial.path("broken.toml"), "version =").expect("écriture");
    let said = refused(&trial, ADMIN, &node, DATE, "broken.toml");
    assert!(said.contains("ligne 1"), "{said}");
}

#[cfg(unix)]
#[test]
fn an_administration_key_readable_by_others_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let trial = Trial::new(&[ADMIN]);
    let path = trial.path("a0.key");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).expect("mode");
    let said = refused(&trial, ADMIN, &key(NODE_A), DATE, "lost.toml");
    assert!(said.contains("chmod 600"), "{said}");
}

#[test]
fn a_file_that_is_an_input_is_refused() {
    let trial = Trial::new(&[ADMIN]);
    let node = key(NODE_A);
    for file in ["rights.toml", "a0.key", "./rights.toml"] {
        let said = refused(&trial, ADMIN, &node, DATE, file);
        assert!(said.contains("sont le même fichier"), "{file} : {said}");
    }
    // L'écriture passe par `<fichier>.new`.
    std::fs::rename(trial.path("a0.key"), trial.path("lost.toml.new")).expect("renommage");
    let request = RevocationRequest {
        rights: &trial.path("rights.toml"),
        admin_key: &trial.path("lost.toml.new"),
        target: &hex(&node.0),
        date: DATE,
        file: &trial.path("lost.toml"),
    };
    let said = prepare_revocation(&request, NOW)
        .expect_err("refus")
        .to_string();
    assert!(said.contains("sont le même fichier"), "{said}");
}

#[cfg(unix)]
#[test]
fn a_link_to_an_input_is_refused() {
    let trial = Trial::new(&[ADMIN]);
    let node = key(NODE_A);
    for (number, input) in ["rights.toml", "a0.key"].into_iter().enumerate() {
        let soft = format!("soft-{number}");
        std::os::unix::fs::symlink(trial.path(input), trial.path(&soft)).expect("lien");
        let hard = format!("hard-{number}");
        std::fs::hard_link(trial.path(input), trial.path(&hard)).expect("lien");
        for file in [soft, hard] {
            let said = refused(&trial, ADMIN, &node, DATE, &file);
            assert!(said.contains("sont le même fichier"), "{file} : {said}");
        }
    }
}

#[test]
fn only_a_utc_date_to_the_second_and_not_ahead_is_accepted() {
    let trial = Trial::new(&[ADMIN]);
    let node = key(NODE_A);
    for date in [
        "",
        "2026-12-20T10:00:00+02:00",
        "2026-12-20T10:00:00.5Z",
        "2026-12-20T10:00:00",
        "2026-12-20T10:00:00z",
        "2026-12-20 10:00:00Z",
        "2026-02-30T10:00:00Z",
        "1969-12-31T23:59:59Z",
    ] {
        let said = refused(&trial, ADMIN, &node, date, "lost.toml");
        assert!(said.starts_with("date refusée"), "{date} : {said}");
    }
    let said = refused(&trial, ADMIN, &node, "2026-12-30T12:05:01Z", "lost.toml");
    assert!(said.contains("5 minutes dans le futur"), "{said}");
    assert!(said.ends_with("2026-12-30T12:00:00Z"), "{said}");
    for date in [
        "1970-01-01T00:00:00Z",
        "2026-12-30T12:04:00Z",
        "2026-12-30T12:05:00Z",
    ] {
        let prepared = trial.prepare_at(ADMIN, &node, date, "lost.toml");
        assert!(prepared.is_ok(), "{date} : {prepared:?}");
    }
}

fn program(trial: &Trial, more: &[&str]) -> Output {
    let node = hex(&key(NODE_A).0);
    Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .arg("revoke")
        .arg(trial.path("rights.toml"))
        .arg(trial.path("a0.key"))
        .args([node.as_str(), "2026-01-01T00:00:00Z"])
        .arg(trial.path("lost.toml"))
        .args(more)
        .output()
        .expect("lancement")
}

#[test]
fn the_program_writes_only_with_sign_and_never_shows_the_seed() {
    let trial = Trial::new(&[ADMIN]);
    let before = trial.names();
    let shown = program(&trial, &[]);
    assert_eq!(shown.status.code(), Some(1));
    assert!(shown.stdout.is_empty());
    let shown = String::from_utf8(shown.stderr).expect("UTF-8");
    assert!(shown.contains(EXCLUDED), "{shown}");
    assert!(
        shown.contains("relancer la même commande avec `--sign`"),
        "{shown}"
    );
    assert_eq!(trial.names(), before);

    assert_eq!(program(&trial, &["--force"]).status.code(), Some(2));
    let other = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .args(["autre", "a", "b", "c", "d", "e"])
        .output()
        .expect("lancement");
    assert_eq!(other.status.code(), Some(2));
    assert_eq!(trial.names(), before);

    let signed = program(&trial, &["--sign"]);
    assert_eq!(signed.status.code(), Some(0));
    let said = String::from_utf8(signed.stdout).expect("UTF-8");
    assert!(said.contains("Signature écrite dans "), "{said}");
    let again = program(&trial, &["--sign"]);
    assert_eq!(again.status.code(), Some(1));
    let refused = String::from_utf8(again.stderr).expect("UTF-8");
    assert!(refused.contains("a déjà signé"), "{refused}");

    let written = std::fs::read(trial.path("lost.toml")).expect("fichier");
    let seed = seed(ADMIN);
    for text in [
        shown.as_bytes(),
        said.as_bytes(),
        refused.as_bytes(),
        &written,
    ] {
        for secret in [seed.to_vec(), hex(&seed).into_bytes()] {
            assert!(!text.windows(secret.len()).any(|part| part == secret));
        }
    }
}

const DISTRIBUTE: &str = "d'un seul nœud";

#[test]
fn an_asked_date_that_is_not_retained_is_said_and_nothing_is_to_be_distributed() {
    // 2026-12-20T10:00:00Z, déjà retenue par les droits.
    let held = mx_registry::revocation(
        "t1",
        &key(NODE_A),
        Hlc::from_raw((1_797_760_800_000 << 16) | 0xffff),
    );
    let held = held.expect("révocation");
    let trial = Trial::with(
        &[ADMIN, SECOND, THIRD],
        &[
            signed(held.clone(), &signer(ADMIN)),
            signed(held, &signer(SECOND)),
        ],
    );
    let asked = "2026-12-01T00:00:00Z";
    let prepare = |admin| {
        trial
            .prepare_at(admin, &key(NODE_A), asked, "lost.toml")
            .expect("préparation")
    };
    let first = prepare(ADMIN).sign().expect("signature").to_string();
    for expected in [
        format!("date demandée {asked} n'est PAS atteinte"),
        format!("retient le {DATE}"),
        "Il manque au moins 1 signature(s).".to_owned(),
        "par un autre administrateur".to_owned(),
    ] {
        assert!(first.contains(&expected), "{expected} : {first}");
    }
    assert!(!first.contains(DISTRIBUTE), "{first}");
    let second = prepare(SECOND).sign().expect("signature").to_string();
    assert!(second.contains(&format!("{EXCLUDED}{asked}")), "{second}");
    assert!(second.contains(DISTRIBUTE), "{second}");
}

#[test]
fn a_fourth_exclusion_in_a_row_sees_the_three_before() {
    let machines = [NODE_A, 0xc0, 0xe0, 0xe1];
    let enrolled: Vec<String> = machines[1..]
        .iter()
        .map(|&machine| {
            let content = mx_registry::enrolment("t1", &key(machine)).expect("enrôlement");
            signed(content, &signer(ADMIN))
        })
        .collect();
    let trial = Trial::with(&[ADMIN, SECOND, THIRD], &enrolled);
    let said: Vec<String> = (0..)
        .zip(machines)
        .map(|(minute, machine)| {
            let now = UnixMillis(NOW.0 + minute * 60_000);
            let file = format!("lost-{minute}.toml");
            let prepared = trial
                .prepare_when(now, ADMIN, &key(machine), "2026-12-30T11:00:00Z", &file)
                .expect("préparation");
            let said = prepared.sign().expect("signature").to_string();
            trial.complete(&file);
            said
        })
        .collect();
    let completed = "lancer toute exclusion suivante avec cette copie complétée";
    for earlier in &said[..3] {
        assert!(earlier.contains(EXCLUDED), "{earlier}");
        assert!(earlier.contains(completed), "{earlier}");
        let first = earlier
            .find("Compléter d'abord")
            .expect("Compléter d'abord");
        let then = earlier.find("Ajouter ensuite ces lignes").expect("ajout");
        assert!(first < then, "{earlier}");
    }
    assert!(said[3].contains(NOT_EXCLUDED), "{}", said[3]);
}

/// Sous une umask de 0777, le fichier écrit ne se relit pas.
#[cfg(unix)]
#[test]
fn a_signature_that_cannot_be_read_back_is_said_maybe_written() {
    let trial = Trial::new(&[ADMIN]);
    let probe = trial.path("probe");
    write(&probe, "");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o000)).expect("mode");
    }
    // Un administrateur du système lit quand même : l'essai ne dirait rien.
    if std::fs::read(&probe).is_ok() {
        return;
    }
    let node = hex(&key(NODE_A).0);
    let output = Command::new("sh")
        .args(["-c", "umask 0777 && exec \"$0\" \"$@\""])
        .arg(env!("CARGO_BIN_EXE_mx-node"))
        .arg("revoke")
        .arg(trial.path("rights.toml"))
        .arg(trial.path("a0.key"))
        .args([node.as_str(), "2026-01-01T00:00:00Z"])
        .arg(trial.path("lost.toml"))
        .arg("--sign")
        .output()
        .expect("lancement");
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8(output.stderr).expect("UTF-8");
    assert!(said.contains("peut-être déjà écrite"), "{said}");
    assert!(
        said.contains(
            "rétablir l'accès à ce fichier, puis relancer la même commande sans `--sign`"
        ),
        "{said}"
    );
    assert!(
        said.contains("la réponse « a déjà signé » confirme alors l'écriture"),
        "{said}"
    );
    let written = trial.path("lost.toml");
    // Faire ce que le message dit : le fichier, relu, porte la signature.
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&written, std::fs::Permissions::from_mode(0o600)).expect("mode");
    }
    let again = program(&trial, &[]);
    let again = String::from_utf8(again.stderr).expect("UTF-8");
    assert!(again.contains("a déjà signé"), "{again}");
}
