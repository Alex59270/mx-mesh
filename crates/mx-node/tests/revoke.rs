//! La commande d'exclusion, par la bibliothèque et par le programme.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::path::{Path, PathBuf};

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
        let request = RevocationRequest {
            rights: &self.path("rights.toml"),
            admin_key: &self.path(&format!("{admin:02x}.key")),
            target: &hex(&target.0),
            date,
            file: &self.path(file),
        };
        prepare_revocation(&request, NOW)
    }

    fn prepare(&self, admin: u8) -> Result<PreparedRevocation, RevokeError> {
        self.prepare_at(admin, &key(NODE_A), DATE, "lost.toml")
    }

    fn sign(&self, admin: u8) -> String {
        let prepared = self.prepare(admin).expect("préparation");
        prepared.sign().expect("signature").to_string()
    }

    /// Les droits, les lignes du fichier d'exclusion ajoutées à la fin.
    fn applied(&self) -> Rights {
        let table = |name: &str| {
            let text = std::fs::read_to_string(self.path(name)).expect("lecture");
            toml::from_str::<toml::Table>(&text).expect("TOML")
        };
        let mut rights = table("rights.toml");
        let added = table("lost.toml")["operations"]
            .as_array()
            .expect("liste")
            .clone();
        let operations = rights["operations"].as_array_mut().expect("liste");
        operations.extend(added);
        write(&self.path("applied.toml"), rights.to_string());
        Rights::from_file(self.path("applied.toml")).expect("droits complétés")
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
        "puis relancer chaque nœud".to_owned(),
        "reçoit toujours".to_owned(),
        "dernier contact sûr".to_owned(),
        "hors partition simultanée".to_owned(),
        "Rien n'est écrit sans `--sign`".to_owned(),
    ] {
        assert!(said.contains(&expected), "{expected} : {said}");
    }
    assert_eq!(trial.names(), before);
}

#[test]
fn the_effect_comes_from_the_registry() {
    // Le premier administrateur est exclu par les deux autres.
    let excluded = |by: u8| {
        let content = mx_registry::revocation("t1", &key(ADMIN), Hlc::from_raw(2_000));
        signed(content.expect("révocation"), &signer(by))
    };
    let trial = Trial::with(&[ADMIN, SECOND, THIRD], &[excluded(SECOND), excluded(THIRD)]);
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
    assert!(said.contains(&format!("date demandée     : {DATE}")), "{said}");
    let from = format!("{EXCLUDED}2026-12-01T00:00:00Z");
    assert!(said.contains(&from), "{said}");
}

#[test]
fn with_three_administration_keys_the_second_signature_excludes() {
    let trial = Trial::new(&[ADMIN, SECOND, THIRD]);
    let first = trial.sign(ADMIN);
    assert!(first.contains(NOT_EXCLUDED), "{first}");
    assert!(first.contains("Il manque 1 signature(s)."), "{first}");
    let second = trial.sign(SECOND);
    assert!(second.contains(&format!("{EXCLUDED}{DATE}")), "{second}");
}

#[test]
fn the_signed_file_makes_the_rights_refuse_later_writes() {
    let trial = Trial::new(&[ADMIN]);
    let said = trial.sign(ADMIN);
    assert!(said.contains("Signature écrite dans "), "{said}");
    let rights = trial.applied();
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
