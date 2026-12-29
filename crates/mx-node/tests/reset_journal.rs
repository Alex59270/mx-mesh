//! `mx-node reset-journal` : le programme lancé sur un essai, et ce qu'il laisse sur le disque.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::ffi::OsStr;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{key, trial, write, NODE_A, NODE_B};
use mx_node::{Config, EpochFileError, LinkError};
use mx_store_redb::RedbStore;

/// Ce que la commande et le refus au démarrage disent perdre.
const LOSSES: [&str; 3] = [
    "les données de ce nœud que ses voisins n'ont pas",
    "des révocations peuvent manquer",
    "Joindre un voisin avant d'écrire",
];

const DAMAGED: &[u8] = b"abime";

/// Code de retour, sortie et sortie d'erreur.
fn reset_journal(file: &Path, options: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_mx-node"))
        .args([OsStr::new("reset-journal"), file.as_os_str()])
        .args(options)
        .output()
        .expect("lancement");
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("UTF-8");
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

/// Le dossier du nœud `a` d'un essai neuf, sa configuration et son journal.
fn node() -> (PathBuf, PathBuf, PathBuf) {
    let dir = trial().join("a");
    let (file, journal) = (dir.join("node.toml"), dir.join("journal.redb"));
    (dir, file, journal)
}

/// Ouvre le lien puis le journal, comme un démarrage, et les referme.
fn start(file: &Path) -> Result<(), LinkError> {
    let config = Config::from_file(file).expect("configuration");
    let socket = UdpSocket::bind("127.0.0.1:0").expect("port");
    let link = config.open_link_on(socket, &mut Vec::new())?;
    drop(config.open_journal(&link).expect("journal"));
    Ok(())
}

/// Chaque fichier de `dir` et son contenu.
fn contents(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .expect("dossier")
        .map(|entry| entry.expect("entrée").path())
        .map(|path| {
            let bytes = if path.is_dir() {
                Vec::new()
            } else {
                std::fs::read(&path).expect("lecture")
            };
            (path, bytes)
        })
        .collect();
    found.sort();
    found
}

fn epoch(dir: &Path) -> u32 {
    let line = std::fs::read_to_string(dir.join("link.epoch")).expect("époque");
    let number = line.split(' ').nth(2).expect("numéro");
    number.parse().expect("nombre")
}

#[test]
fn without_the_confirmation_the_losses_are_said_and_nothing_is_touched() {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    write(&journal, DAMAGED);
    let before = contents(&dir);

    let (code, stdout, stderr) = reset_journal(&file, &[]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    for said in LOSSES.iter().chain(&["--accept-loss"]) {
        assert!(stderr.contains(said), "{said} : {stderr}");
    }
    assert_eq!(contents(&dir), before);
    assert_eq!(reset_journal(&file, &["--yes"]).0, Some(2));
    assert_eq!(contents(&dir), before);
}

#[test]
fn without_the_confirmation_the_path_is_not_repeated() {
    let (dir, file, journal) = node();
    write(&journal, DAMAGED);
    let before = contents(&dir);

    let (code, _, stderr) = reset_journal(&file, &[]);

    assert_eq!(code, Some(1), "{stderr}");
    let gesture = "Arrêter le nœud, puis relancer la même commande avec `--accept-loss`.";
    assert!(stderr.contains(gesture), "{stderr}");
    assert!(!stderr.contains("node.toml"), "{stderr}");
    assert_eq!(contents(&dir), before);
}

#[test]
fn the_old_journal_is_kept_named_and_the_epoch_only_goes_up() {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    start(&file).expect("second démarrage");
    let before = epoch(&dir);
    let epoch_file = std::fs::read(dir.join("link.epoch")).expect("époque");
    write(&journal, DAMAGED);

    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(0), "{stderr}");
    let kept = dir.join("journal.redb.damaged-1");
    assert_eq!(std::fs::read(&kept).expect("ancien"), DAMAGED);
    assert!(stdout.contains(&format!("{kept:?}")), "{stdout}");
    assert!(stdout.contains("AUCUNE opération _mx reprise"), "{stdout}");
    for said in LOSSES {
        assert!(stdout.contains(said), "{said} : {stdout}");
    }
    assert_eq!(
        std::fs::read(dir.join("link.epoch")).expect("époque"),
        epoch_file
    );
    // L'avertissement reste à confirmer : le prochain démarrage le redonne.
    let held = RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal neuf");
    assert_eq!(held.pending_reset().map(|it| &it.preserved), Some(&kept));
    drop(held);
    start(&file).expect("démarrage après la remise à zéro");
    assert!(epoch(&dir) > before, "{} puis {}", before, epoch(&dir));
}

/// Sans fichier d'époque utilisable, la remise à zéro ne fait pas repartir l'époque de 0 : le
/// journal reste là, et le démarrage refuse toujours.
fn the_epoch_file_stays_as_it_is(damaged: bool) {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    let epoch_file = dir.join("link.epoch");
    if damaged {
        write(&epoch_file, "rien");
    } else {
        std::fs::remove_file(&epoch_file).expect("retrait");
    }
    write(&journal, DAMAGED);

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(
        std::fs::read(&epoch_file).ok(),
        damaged.then(|| b"rien".to_vec())
    );
    let refused = start(&file).expect_err("refus");
    assert!(
        matches!(
            refused,
            LinkError::Epoch(EpochFileError::Missing { .. }) if !damaged
        ) || matches!(
            refused,
            LinkError::Epoch(EpochFileError::Damaged { .. }) if damaged
        ),
        "{refused}"
    );
}

#[test]
fn a_lost_epoch_file_stays_lost() {
    the_epoch_file_stays_as_it_is(false);
}

#[test]
fn a_damaged_epoch_file_stays_damaged() {
    the_epoch_file_stays_as_it_is(true);
}

#[test]
fn an_absent_journal_is_said_and_nothing_is_created() {
    let (dir, file, journal) = node();
    let before = contents(&dir);

    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(
        stderr,
        format!("mx-node : journal {journal:?} absent : rien à remettre à zéro, rien n'est créé\n")
    );
    assert_eq!(contents(&dir), before);
}

/// Un journal de `theatre` et du nœud `node_id`, non abîmé : refusé avec `said`.
fn refused_and_not_touched(theatre: &str, node_id: u8, said: &str) {
    let (dir, file, journal) = node();
    drop(RedbStore::open(&journal, theatre, key(node_id)).expect("journal"));
    let before = contents(&dir);

    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains(said), "{said} : {stderr}");
    assert!(stderr.contains("n'a pas été touché"), "{stderr}");
    assert_eq!(contents(&dir), before);
}

#[test]
fn a_healthy_journal_is_refused_and_not_touched() {
    refused_and_not_touched("t1", NODE_A, "journal sain : rien à remettre à zéro");
}

#[test]
fn the_journal_of_another_theatre_is_refused_and_not_touched() {
    refused_and_not_touched("t2", NODE_A, "journal d'un autre théâtre");
}

#[test]
fn the_journal_of_another_node_is_refused_and_not_touched() {
    refused_and_not_touched("t1", NODE_B, "journal d'un autre nœud");
}

/// Le verrou qu'un nœud en marche tient sur son journal.
#[test]
fn a_journal_held_open_is_refused() {
    let (dir, file, journal) = node();
    let held = RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal");
    let size = std::fs::metadata(&journal).expect("journal").len();

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "mx-node : journal {journal:?} déjà ouvert : arrêter le mx-node qui emploie ce \
             dossier, puis relancer la commande\n"
        )
    );
    assert!(!dir.join("journal.redb.damaged-1").exists());
    assert_eq!(std::fs::metadata(&journal).expect("journal").len(), size);
    drop(held);
}

/// Un dossier à la place du journal neuf : l'écriture échoue avant tout remplacement.
#[test]
fn a_disk_that_refuses_leaves_the_old_journal_in_place() {
    let (dir, file, journal) = node();
    write(&journal, DAMAGED);
    std::fs::create_dir(dir.join("journal.redb.new")).expect("dossier");

    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    for said in [
        "remise à zéro de ",
        "accès au fichier impossible",
        "rien n'est effacé",
        "la place libre, les droits du dossier et le disque",
    ] {
        assert!(stderr.contains(said), "{said} : {stderr}");
    }
    assert_eq!(std::fs::read(&journal).expect("journal"), DAMAGED);
}

#[test]
fn an_external_link_has_no_epoch_and_the_journal_is_still_reset() {
    let (dir, file, journal) = node();
    let text = std::fs::read_to_string(&file)
        .expect("configuration")
        .replace(
            "mode = \"aead_psk\"",
            "mode = \"external\"\nreason = \"VPN\"",
        )
        .replace("key_file = \"link.key\"\n", "")
        .replace("key_id = 0\n", "")
        .replace("epoch_file = \"link.epoch\"\n", "");
    write(&file, text);
    write(&journal, DAMAGED);

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(0), "{stderr}");
    assert!(dir.join("journal.redb.damaged-1").exists());
    assert!(!dir.join("link.epoch").exists());
    start(&file).expect("démarrage");
}

#[cfg(unix)]
#[test]
fn the_new_and_the_old_journal_are_for_their_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, file, journal) = node();
    // Créé par mx, donc privé, puis abîmé sans changer ses droits.
    drop(RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal"));
    std::fs::write(&journal, DAMAGED).expect("écriture");

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(0), "{stderr}");
    for name in ["journal.redb", "journal.redb.damaged-1"] {
        let mode = std::fs::metadata(dir.join(name))
            .expect("fichier")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{name} : {mode:o}");
    }
}

/// Ce que la commande dit d'un journal sain, `kept` étant l'ancien fichier qu'elle nomme.
fn healthy(journal: &Path, kept: Option<&Path>) -> String {
    let kept = kept.map_or_else(String::new, |kept| {
        format!(
            ". Ancien journal conservé le plus récent : {kept:?} ; il peut venir d'une remise à \
             zéro plus ancienne"
        )
    });
    format!(
        "mx-node : journal {journal:?} : journal sain : rien à remettre à zéro ; il n'a pas été \
         touché. Si une remise à zéro vient d'être interrompue, le prochain démarrage affichera \
         ATTENTION{kept}\n"
    )
}

/// La commande confirmée et refusée : code 1, `said` seul, et rien ne change.
fn refused_with(dir: &Path, file: &Path, said: &str) {
    let before = contents(dir);
    let (code, stdout, stderr) = reset_journal(file, &["--accept-loss"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(stderr, said);
    assert_eq!(contents(dir), before);
}

/// L'état que laisse une coupure juste après la mise en place du neuf : la commande relancée ne
/// confirme pas l'avertissement.
#[test]
fn run_again_after_a_reset_it_names_the_kept_journal_and_confirms_nothing() {
    let (dir, file, journal) = node();
    write(&journal, DAMAGED);
    let (store, report) = RedbStore::reset(&journal, "t1", key(NODE_A)).expect("remise à zéro");
    drop(store);

    refused_with(&dir, &file, &healthy(&journal, Some(&report.preserved)));

    let held = RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal neuf");
    assert_eq!(held.pending_reset(), Some(&report));
}

#[test]
fn a_healthy_journal_names_the_kept_file_of_the_greatest_number_if_any() {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    refused_with(&dir, &file, &healthy(&journal, None));
    for name in [
        "journal.redb.damaged-9",
        "journal.redb.damaged-10",
        "journal.redb.damaged-",
        "journal.redb.damaged-+11",
        "journal.redb.damaged-12.bak",
        "autre.redb.damaged-13",
    ] {
        write(&dir.join(name), DAMAGED);
    }
    let kept = dir.join("journal.redb.damaged-10");
    refused_with(&dir, &file, &healthy(&journal, Some(&kept)));
}

/// Sous root, les droits ne retiennent rien : l'essai ne prouverait rien.
#[cfg(unix)]
fn rights_are_enforced(path: &Path) -> bool {
    let enforced = std::fs::File::open(path).is_err();
    if !enforced {
        eprintln!("essai sauté : les droits d'accès ne retiennent pas ce compte");
    }
    enforced
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("droits");
}

#[cfg(unix)]
#[test]
fn a_journal_out_of_reach_is_never_called_healthy_until_it_is_read() {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    set_mode(&journal, 0o000);
    if !rights_are_enforced(&journal) {
        return;
    }

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("remise à zéro de "), "{stderr}");
    assert!(!stderr.contains("journal sain"), "{stderr}");
    set_mode(&journal, 0o600);
    refused_with(&dir, &file, &healthy(&journal, None));
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_listed_changes_neither_the_answer_nor_the_code() {
    let (dir, file, journal) = node();
    start(&file).expect("premier démarrage");
    write(&dir.join("journal.redb.damaged-1"), DAMAGED);
    set_mode(&dir, 0o300);
    let listable = std::fs::read_dir(&dir).is_ok();

    let (code, _, stderr) = reset_journal(&file, &["--accept-loss"]);

    set_mode(&dir, 0o700);
    if listable {
        eprintln!("essai sauté : les droits d'accès ne retiennent pas ce compte");
        return;
    }
    assert_eq!(code, Some(1), "{stderr}");
    assert_eq!(stderr, healthy(&journal, None));
}

/// Remplace l'ancien journal gardé par un lien vers `/`, au compte root : il tient lieu d'ancien
/// journal d'un autre propriétaire, et son nom dit toujours à côté de quel journal il est.
#[cfg(unix)]
fn kept_journal_of_root(preserved: &Path) {
    std::fs::remove_file(preserved).expect("retrait");
    std::os::unix::fs::symlink("/", preserved).expect("lien");
}

/// Ce que dit `owner_warning` de `files`, qui ne sont pas au compte root.
#[cfg(unix)]
fn not_of_root(files: &[&Path]) -> String {
    let files: Vec<_> = files.iter().map(|file| format!("{file:?}")).collect();
    format!(
        "Propriétaire différent de celui de l'ancien journal (uid 0) : {}. Le nœud risque de ne \
         pas démarrer. Nœud arrêté, vérifier que ce sont des fichiers ordinaires à un seul nom, \
         puis les rendre à ce compte.",
        files.join(" et ")
    )
}

#[cfg(unix)]
#[test]
fn the_owner_of_the_new_journal_and_lock_is_compared_with_the_old_one() {
    let (_, file, journal) = node();
    write(&journal, DAMAGED);
    let config = Config::from_file(&file).expect("configuration");
    let report = config.reset_journal().expect("remise à zéro");
    assert_eq!(config.owner_warning(&report), None);
    kept_journal_of_root(&report.preserved);
    if rights_are_enforced(Path::new("/etc/shadow")) {
        let lock = journal.with_file_name("journal.redb.lock");
        assert_eq!(
            config.owner_warning(&report),
            Some(not_of_root(&[&journal, &lock]))
        );
    }
}

/// Le compte du nœud écrit dans ce dossier : ce qu'il y pose après la remise à zéro ne doit pas
/// faire rendre à ce compte un fichier d'ailleurs. `swapped` devient un lien, ou prend un second
/// nom (`linked` faux) ; l'avertissement ne nomme que `other`.
#[cfg(unix)]
fn never_named(swapped: &str, other: &str, linked: bool) {
    if !rights_are_enforced(Path::new("/etc/shadow")) {
        return;
    }
    let (dir, file, journal) = node();
    write(&journal, DAMAGED);
    let config = Config::from_file(&file).expect("configuration");
    let report = config.reset_journal().expect("remise à zéro");
    kept_journal_of_root(&report.preserved);
    let swapped = dir.join(swapped);
    if linked {
        write(&dir.join("ailleurs"), DAMAGED);
        std::fs::remove_file(&swapped).expect("retrait");
        std::os::unix::fs::symlink("ailleurs", &swapped).expect("lien");
    } else {
        std::fs::hard_link(&swapped, dir.join("ailleurs")).expect("second nom");
    }

    assert_eq!(
        config.owner_warning(&report),
        Some(not_of_root(&[&dir.join(other)]))
    );
}

#[cfg(unix)]
#[test]
fn a_lock_turned_into_a_link_is_never_named() {
    never_named("journal.redb.lock", "journal.redb", true);
}

#[cfg(unix)]
#[test]
fn a_lock_with_a_second_name_is_never_named() {
    never_named("journal.redb.lock", "journal.redb", false);
}

#[cfg(unix)]
#[test]
fn a_journal_turned_into_a_link_is_never_named() {
    never_named("journal.redb", "journal.redb.lock", true);
}

#[cfg(unix)]
#[test]
fn a_journal_with_a_second_name_is_never_named() {
    never_named("journal.redb", "journal.redb.lock", false);
}

/// Le nœud `a` d'un essai neuf, son dossier renommé `name`, son journal abîmé.
#[cfg(unix)]
fn damaged_node_in(name: &str) -> (PathBuf, PathBuf) {
    let (dir, ..) = node();
    let renamed = dir.with_file_name(name);
    std::fs::rename(&dir, &renamed).expect("renommage");
    let (file, journal) = (renamed.join("node.toml"), renamed.join("journal.redb"));
    write(&journal, DAMAGED);
    (file, journal)
}

/// Tout ce que `reset-journal` écrit dans le dossier `name` : sans confirmation, confirmée, puis
/// relancée ; ensuite l'avertissement de propriétaire, que seule la bibliothèque donne sans être
/// root.
#[cfg(unix)]
fn everything_said_in(name: &str) -> String {
    let (file, journal) = damaged_node_in(name);
    let mut said = String::new();
    for (options, code) in [
        (&[][..], 1),
        (&["--accept-loss"][..], 0),
        (&["--accept-loss"][..], 1),
    ] {
        let (found, stdout, stderr) = reset_journal(&file, options);
        assert_eq!(found, Some(code), "{stderr}");
        said.push_str(&stdout);
        said.push_str(&stderr);
    }
    if rights_are_enforced(Path::new("/etc/shadow")) {
        write(&journal, DAMAGED);
        let config = Config::from_file(&file).expect("configuration");
        let report = config.reset_journal().expect("remise à zéro");
        kept_journal_of_root(&report.preserved);
        said.push_str(&config.owner_warning(&report).expect("avis"));
        said.push('\n');
    }
    said
}

/// Autant de lignes que sous un nom ordinaire, aucun caractère de contrôle, et le nom écrit
/// `escaped`.
#[cfg(unix)]
fn written_escaped(name: &str, escaped: &str) {
    let said = everything_said_in(name);
    let ordinary = everything_said_in("ordinaire");
    assert_eq!(said.lines().count(), ordinary.lines().count(), "{said:?}");
    assert!(
        !said
            .chars()
            .any(|it| it != '\n' && (it.is_control() || it == '\u{202e}')),
        "{said:?}"
    );
    assert!(said.contains(escaped), "{said:?}");
}

#[cfg(unix)]
#[test]
fn a_line_feed_in_a_path_is_written_escaped() {
    written_escaped("a\nb", r"a\nb");
}

#[cfg(unix)]
#[test]
fn a_carriage_return_in_a_path_is_written_escaped() {
    written_escaped("a\rb", r"a\rb");
}

#[cfg(unix)]
#[test]
fn a_terminal_escape_in_a_path_is_written_escaped() {
    written_escaped("a\u{1b}b", r"a\u{1b}b");
}

#[cfg(unix)]
#[test]
fn a_direction_override_in_a_path_is_written_escaped() {
    written_escaped("a\u{202e}b", r"a\u{202e}b");
}

#[cfg(unix)]
#[test]
fn accents_and_spaces_stay_readable_in_a_path() {
    let said = everything_said_in("relais d'été");
    assert!(said.contains("relais d'été"), "{said}");
}

/// La remise à zéro garde l'ancien fichier à côté de la cible du lien.
#[cfg(unix)]
#[test]
fn a_journal_behind_a_link_has_its_kept_file_beside_the_target() {
    let (dir, file, journal) = node();
    let target = dir.join("support").join("reel.redb");
    std::fs::create_dir(dir.join("support")).expect("dossier");
    write(&target, DAMAGED);
    std::os::unix::fs::symlink("support/reel.redb", &journal).expect("lien");
    let (code, stdout, stderr) = reset_journal(&file, &["--accept-loss"]);
    assert_eq!(code, Some(0), "{stderr}");
    let kept = dir.join("support").join("reel.redb.damaged-1");
    assert!(stdout.contains(&kept.display().to_string()), "{stdout}");

    refused_with(&dir, &file, &healthy(&journal, Some(&kept)));
}

/// Hors d'Unix, ce verrou rend une erreur d'accès.
#[cfg(unix)]
#[test]
fn a_lock_that_is_not_a_file_is_named_and_the_journal_is_not_touched() {
    let (dir, file, journal) = node();
    write(&journal, DAMAGED);
    let lock = dir.join("journal.redb.lock");
    std::fs::create_dir(&lock).expect("dossier");

    let said = format!(
        "mx-node : verrou {lock:?} : ce n'est pas un fichier ordinaire, et le journal \
         {journal:?} n'a pas été touché. Arrêter le nœud, mettre cet objet de côté, puis \
         relancer la commande\n"
    );
    refused_with(&dir, &file, &said);
}
