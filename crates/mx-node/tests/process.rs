//! `mx-node run` : processus réels, signaux et faux serveurs TAK.

#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "../../mx-adapter-cot/tests/common/pki.rs"]
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie du banc TAK")]
mod pki;
#[path = "common/program.rs"]
mod program;
#[path = "../../mx-adapter-cot/tests/common/server.rs"]
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie du banc TAK")]
mod server;

use std::io::{self, Read, Write};
use std::net::UdpSocket;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use common::{hex, key, pem, signer, trial, write, ADMIN, NODE_A, NODE_B};
use matrix::mx_core::{Hlc, Operation, Priority, VerifiedOp};
use matrix::mx_crypto::{open, seal};
use matrix::ports::Store;
use mx_node::RESET_LOSSES;
use mx_store_redb::RedbStore;
use pki::Authority;
use program::Program;
use rustix::process::{kill_process, Pid, Signal};
use server::{Server, Session};

/// Deux ports UDP libres, relâchés avant que le programme les prenne. Ils sont pris sous la plage
/// que le système distribue, à partir du numéro du processus : une socket liée au port 0 par un
/// autre test ne peut pas passer entre les deux.
fn free_ports() -> [u16; 2] {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let first = 20_000 + u16::try_from(std::process::id() % 500).expect("sous 500") * 20;
    let mut free = std::iter::from_fn(|| Some(first + NEXT.fetch_add(1, Ordering::Relaxed)))
        .filter(|&port| UdpSocket::bind(("127.0.0.1", port)).is_ok());
    [(); 2].map(|()| free.next().expect("port"))
}

fn change(file: &Path, from: &str, to: &str) {
    let text = std::fs::read_to_string(file).expect("lecture");
    assert!(text.contains(from), "{from} absent");
    write(file, text.replace(from, to));
}

/// Un essai neuf sur des ports libres : son dossier, et les configurations de `a` et de `b`.
fn essai() -> (PathBuf, [PathBuf; 2]) {
    let dir = trial();
    let [a, b] = free_ports();
    let files = ["a", "b"].map(|node| dir.join(node).join("node.toml"));
    for (file, listen, remote) in [(&files[0], a, b), (&files[1], b, a)] {
        let defaults = if file == &files[0] {
            [7400, 7401]
        } else {
            [7401, 7400]
        };
        for (name, default, port) in [
            ("listen", defaults[0], listen),
            ("remote", defaults[1], remote),
        ] {
            change(
                file,
                &format!("{name} = \"127.0.0.1:{default}\""),
                &format!("{name} = \"127.0.0.1:{port}\""),
            );
        }
    }
    (dir, files)
}

fn stops_with_code_0(signal: Signal) {
    let (_, [a, _]) = essai();
    let mut program = Program::run(&a);
    program.wait_for("nœud lancé");
    let ended = program.stop(signal);
    assert_eq!(ended.code, Some(0), "{}", ended.said);
    assert!(ended.took < Duration::from_secs(5), "{:?}", ended.took);
    eprintln!("arrêt en {:?}", ended.took);
    assert_eq!(
        ended.said,
        format!(
            "mx-node : pas de section [tak] dans {a:?} : le nœud tourne sans serveur TAK\n\
             mx-node : nœud lancé, clé {}, 1200 o par trame\n\
             mx-node : voisin {} : rien reçu depuis le démarrage (0 s)\n\
             mx-node : arrêt demandé : client TAK puis nœud\nmx-node : arrêté\n",
            hex(&key(NODE_A).0),
            &hex(&key(NODE_B).0)[..8]
        )
    );
}

#[test]
fn the_launch_line_gives_the_budget_of_the_link_without_a_setting() {
    let (_, [file, _]) = essai();
    change(&file, "frame_bytes = 1200\n", "");
    let said = stopped(launched(&file));
    assert!(said.contains(", 1207 o par trame\n"), "{said}");
}

#[test]
fn sigint_stops_the_node_with_code_0() {
    stops_with_code_0(Signal::INT);
}

#[test]
fn sigterm_stops_the_node_with_code_0() {
    stops_with_code_0(Signal::TERM);
}

/// Le tube se remplit une fois la boucle lancée : le démarrage, lui, écrit en bloquant. Jamais
/// lu, il ne retient pas l'arrêt ; relu à temps, il reçoit les dernières lignes.
#[test]
fn sigterm_ends_a_node_whose_error_pipe_is_full() {
    for read_again in [false, true] {
        let (_, [a, _]) = essai();
        let text = std::fs::read_to_string(&a).expect("configuration");
        let remote = text.lines().find_map(|line| line.strip_prefix("remote = "));
        let neighbor = UdpSocket::bind(remote.expect("remote").trim_matches('"')).expect("port");
        let patience = Some(Duration::from_secs(10));
        neighbor.set_read_timeout(patience).expect("délai");

        let (mut unread, mut writer) = io::pipe().expect("tube");
        let program = Program::with_errors_to(&a, writer.try_clone().expect("tube"));
        neighbor.recv(&mut [0; 2048]).expect("la boucle émet");
        let filler = thread::spawn(move || writer.write_all(&vec![b'x'; 1 << 20]));
        thread::sleep(Duration::from_millis(200));
        assert!(!filler.is_finished(), "tube non plein");
        let reader = thread::spawn(move || {
            let mut said = String::new();
            if read_again {
                thread::sleep(Duration::from_millis(300));
                unread.read_to_string(&mut said).expect("lecture");
            }
            (said, unread)
        });
        let ended = program.stop(Signal::TERM);
        assert_eq!(ended.code, Some(0));
        assert!(ended.took < Duration::from_secs(2), "{:?}", ended.took);
        eprintln!("tube plein, relu {read_again} : arrêt en {:?}", ended.took);
        let (said, _unread) = reader.join().expect("lecteur");
        assert_eq!(said.contains("mx-node : arrêté\n"), read_again);
    }
}

/// Un faux serveur TAK et la configuration qui le désigne.
struct Tak {
    server: Server,
    /// La clé du client, en PEM.
    client_key: String,
}

/// Ajoute à la configuration `file` un serveur, `connection`, avec une identité de client.
fn tak(file: &Path, connection: &str) -> Tak {
    let authority = Authority::new();
    let server = Server::of(&authority);
    let client = authority.client();
    let dir = file.parent().expect("dossier");
    write(&dir.join("ca.pem"), authority.cert_pem());
    write(&dir.join("client.pem"), client.cert_pem());
    write(&dir.join("client.key"), client.key_pem());
    let secret = std::fs::Permissions::from_mode(0o600);
    std::fs::set_permissions(dir.join("client.key"), secret).expect("mode");
    let text = std::fs::read_to_string(file).expect("configuration");
    write(
        file,
        format!(
            "{text}\n[tak]\nconnection = \"{connection}\"\naddress = \"{}\"\nserver_name = \
             \"{}\"\nauthorities = \"ca.pem\"\ncertificate = \"client.pem\"\nkey = \
             \"client.key\"\npresentation = \"mx-{connection}\"\npublish = true\n",
            server.address(),
            pki::SERVER_NAME
        ),
    );
    Tak {
        server,
        client_key: String::from_utf8(client.key_pem()).expect("PEM"),
    }
}

/// Envoie au client un objet `uid` valide jusqu'en 2036.
fn send(session: &mut Session, uid: &str) {
    session.send(
        format!(
            "<event version=\"2.0\" uid=\"{uid}\" type=\"a-f-G\" time=\"2026-01-01T00:00:00Z\" \
             stale=\"2036-01-01T00:00:00Z\"><point lat=\"45\" lon=\"5\" hae=\"0\" ce=\"1\" \
             le=\"1\"/></event>"
        )
        .as_bytes(),
    );
}

/// Attend l'objet `uid` au serveur.
fn receive(session: &mut Session, uid: &str) {
    let wanted = format!("uid=\"{uid}\"");
    let clear = session.receive(|clear| String::from_utf8_lossy(clear).contains(&wanted));
    assert!(String::from_utf8_lossy(&clear).contains(&wanted), "{uid}");
}

fn launched(file: &Path) -> Program {
    let mut program = Program::run(file);
    program.wait_for("nœud lancé");
    program
}

/// Arrête `program` et rend ce qu'il a dit.
fn stopped(program: Program) -> String {
    let ended = program.stop(Signal::TERM);
    assert_eq!(ended.code, Some(0), "{}", ended.said);
    ended.said
}

/// Les deux nœuds, chacun devant son serveur : un objet passe dans chaque sens. Rend tout ce qui
/// a été dit.
fn exchange(files: &[PathBuf; 2], taks: &[Tak; 2]) -> String {
    let programs = files.each_ref().map(|file| launched(file));
    let [mut a, mut b] = taks
        .each_ref()
        .map(|tak| tak.server.accept().expect("client"));
    send(&mut a, "de-a");
    receive(&mut b, "de-a");
    send(&mut b, "de-b");
    receive(&mut a, "de-b");
    programs.map(stopped).concat()
}

#[test]
fn two_processes_and_two_fake_servers_exchange_both_ways() {
    let (_, files) = essai();
    let taks = [tak(&files[0], "tak-a"), tak(&files[1], "tak-b")];
    let said = exchange(&files, &taks);
    assert!(!said.contains("pas de section [tak]"), "{said}");
    assert!(
        said.contains("mx-node : serveur TAK : connecté ; reçus "),
        "{said}"
    );
    assert!(said.contains(" : reçu il y a "), "{said}");
}

/// Ni les graines, ni la clé partagée, ni la clé d'un client TAK ne sortent : en hexadécimal, en
/// base64, en PEM ou en liste d'octets.
#[test]
fn no_secret_is_printed() {
    let (dir, files) = essai();
    let taks = [tak(&files[0], "tak-a"), tak(&files[1], "tak-b")];
    let said = exchange(&files, &taks);
    let body = |pem: &str| -> Vec<String> {
        pem.lines()
            .filter(|line| !line.starts_with("-----"))
            .map(str::to_owned)
            .collect()
    };
    let mut secrets: Vec<String> = taks.iter().flat_map(|tak| body(&tak.client_key)).collect();
    for file in [
        "a/identity.key",
        "b/identity.key",
        "admin/anchor.key",
        "a/link.key",
    ] {
        let bytes = std::fs::read(dir.join(file)).expect("clé");
        secrets.push(hex(&bytes));
        secrets.extend(body(&pem("X", &bytes)));
        secrets.push(format!("{:?}", &bytes[..8]).replace(['[', ']'], ""));
    }
    // Les lignes d'état sont dans ce qui est relu.
    for line in ["mx-node : voisin ", "mx-node : serveur TAK : connecté"] {
        assert!(said.contains(line), "{said}");
    }
    for secret in secrets {
        assert!(!said.contains(&secret), "{secret} dans : {said}");
    }
}

fn epoch(file: &Path) -> u32 {
    let line = std::fs::read_to_string(file.with_file_name("link.epoch")).expect("époque");
    let number = line.split(' ').nth(2).expect("numéro");
    number.parse().expect("nombre")
}

/// Relancé seul, `a` redonne à son serveur l'objet que son journal tient ; l'autre relancé à son
/// tour, un objet neuf passe.
#[test]
fn a_restarted_node_finds_its_journal_and_takes_up_its_links() {
    let (_, files) = essai();
    let taks = [tak(&files[0], "tak-a"), tak(&files[1], "tak-b")];
    exchange(&files, &taks);
    let before = epoch(&files[0]);

    let a = launched(&files[0]);
    let mut at_a = taks[0].server.accept().expect("client");
    receive(&mut at_a, "de-b");
    assert_eq!(epoch(&files[0]), before + 1);
    let b = launched(&files[1]);
    let mut at_b = taks[1].server.accept().expect("client");
    send(&mut at_b, "apres");
    receive(&mut at_a, "apres");
    stopped(a);
    stopped(b);
}

#[test]
fn a_pending_reset_is_shown_then_acknowledged_before_the_node_gets_the_journal() {
    let (_, [file, _]) = essai();
    stopped(launched(&file));
    let journal = file.with_file_name("journal.redb");
    std::fs::write(&journal, b"abime").expect("écriture");
    let (store, report) = RedbStore::reset(&journal, "t1", key(NODE_A)).expect("remise à zéro");
    drop(store);

    let said = stopped(launched(&file));
    let warning = format!("ATTENTION mx-node : {journal:?} : {report}\n");
    assert_eq!(said.matches("ATTENTION").count(), 1, "{said}");
    let shown = said.find(&warning).expect("avertissement");
    assert!(
        shown < said.find("nœud lancé").expect("lancement"),
        "{said}"
    );
    let said = stopped(launched(&file));
    assert!(!said.contains("ATTENTION"), "{said}");
}

/// Le nœud `a`, son dossier renommé `name`, redémarré après une remise à zéro : l'avertissement
/// tient sur une ligne, sans caractère de contrôle, le nom écrit `escaped`.
fn the_reset_warning_stays_one_line(name: &str, escaped: &str) {
    let (dir, _) = essai();
    let renamed = dir.join(name);
    std::fs::rename(dir.join("a"), &renamed).expect("renommage");
    let file = renamed.join("node.toml");
    stopped(launched(&file));
    let journal = renamed.join("journal.redb");
    std::fs::write(&journal, b"abime").expect("écriture");
    let (store, report) = RedbStore::reset(&journal, "t1", key(NODE_A)).expect("remise à zéro");
    drop(store);

    let said = stopped(launched(&file));

    let warning = said
        .split('\n')
        .find(|line| line.starts_with("ATTENTION"))
        .expect("avertissement");
    let kept = format!("Ancien fichier conservé : {:?}", report.preserved);
    assert!(warning.ends_with(&kept), "{said:?}");
    assert!(warning.contains(escaped), "{said:?}");
    assert!(
        !said
            .chars()
            .any(|it| it != '\n' && (it.is_control() || it == '\u{202e}')),
        "{said:?}"
    );
}

#[test]
fn a_line_feed_does_not_split_the_reset_warning() {
    the_reset_warning_stays_one_line("a\nb", r"a\nb");
}

#[test]
fn a_carriage_return_is_escaped_in_the_reset_warning() {
    the_reset_warning_stays_one_line("a\rb", r"a\rb");
}

#[test]
fn a_terminal_escape_is_escaped_in_the_reset_warning() {
    the_reset_warning_stays_one_line("a\u{1b}b", r"a\u{1b}b");
}

#[test]
fn a_direction_override_is_escaped_in_the_reset_warning() {
    the_reset_warning_stays_one_line("a\u{202e}b", r"a\u{202e}b");
}

#[test]
fn a_journal_gone_while_the_epoch_file_stays_is_said_at_the_start() {
    let (_, [file, _]) = essai();
    let journal = file.with_file_name("journal.redb");
    let warning = format!(
        "ATTENTION mx-node : {journal:?} absent alors que le fichier d'époque existe : un journal \
         neuf est créé ; si ce nœud a déjà tourné, ses objets et les révocations qu'il tenait \
         sont oubliés\n"
    );
    let said = stopped(launched(&file));
    assert!(!said.contains("ATTENTION"), "{said}");
    std::fs::remove_file(&journal).expect("retrait");
    let said = stopped(launched(&file));
    assert!(said.starts_with(&warning), "{said}");
    let said = stopped(launched(&file));
    assert!(!said.contains("ATTENTION"), "{said}");
}

/// `/dev/full` refuse toute écriture : le démarrage écrit en direct et le sait.
#[test]
fn a_reset_that_the_program_cannot_show_is_not_acknowledged() {
    let (_, [file, _]) = essai();
    stopped(launched(&file));
    let journal = file.with_file_name("journal.redb");
    std::fs::write(&journal, b"abime").expect("écriture");
    drop(RedbStore::reset(&journal, "t1", key(NODE_A)).expect("remise à zéro"));

    let full = std::fs::File::options().write(true).open("/dev/full");
    let ended = Program::with_errors_to(&file, full.expect("/dev/full")).end();
    assert_eq!(ended.code, Some(1));
    let said = stopped(launched(&file));
    assert!(said.contains("ATTENTION"), "{said}");
}

/// Le programme refuse de démarrer avec `message`, seul, et le code 1.
fn refused(file: &Path, message: &str) {
    let ended = Program::run(file).end();
    assert_eq!(ended.code, Some(1), "{}", ended.said);
    assert_eq!(ended.said, format!("mx-node : {message}\n"));
}

#[test]
fn each_start_refusal_names_the_file_and_the_gesture() {
    let (_, [file, _]) = essai();
    stopped(launched(&file));
    let journal = file.with_file_name("journal.redb");

    // Port tenu par un autre.
    let holder = UdpSocket::bind("127.0.0.1:0").expect("port");
    let listen = holder.local_addr().expect("adresse");
    let text = std::fs::read_to_string(&file).expect("configuration");
    let line = text
        .lines()
        .find(|line| line.starts_with("listen"))
        .expect("listen");
    write(&file, text.replace(line, &format!("listen = \"{listen}\"")));
    refused(
        &file,
        &format!(
            "lien : écoute sur {listen} impossible : adresse déjà employée ; vérifier \
             `link.listen` dans {file:?} et qu'aucun autre programme ne tient ce port"
        ),
    );
    write(&file, text);

    // Un refus du lien qui n'est pas l'écoute garde son propre message.
    let epoch_file = file.with_file_name("link.epoch");
    let saved = std::fs::read(&epoch_file).expect("époque");
    std::fs::remove_file(&epoch_file).expect("retrait");
    refused(
        &file,
        &format!(
            "fichier d'époque {epoch_file:?} absent alors que le journal existe : changer de clé \
             partagée, puis `mx-node reset-epoch <configuration> --new-key`"
        ),
    );
    write(&epoch_file, saved);

    let held = RedbStore::open(&journal, "t1", key(NODE_A)).expect("journal");
    refused(
        &file,
        &format!(
            "journal {journal:?} déjà ouvert : arrêter l'autre mx-node qui emploie ce dossier"
        ),
    );
    drop(held);

    std::fs::write(&journal, b"abime").expect("écriture");
    refused(
        &file,
        &format!(
            "journal {journal:?} abîmé (le fichier n'est pas un fichier redb) : mx-node ne \
             démarre pas et n'y a pas touché. Le copier à l'abri, ne pas créer de fichier vide à \
             sa place, puis `mx-node reset-journal <configuration>`. {RESET_LOSSES}"
        ),
    );
    assert_eq!(std::fs::read(&journal).expect("journal"), b"abime");

    // Le journal d'un autre nœud.
    std::fs::remove_file(&journal).expect("retrait");
    drop(RedbStore::open(&journal, "t1", key(NODE_B)).expect("journal"));
    let before = std::fs::read(&journal).expect("journal");
    refused(
        &file,
        &format!(
            "journal {journal:?} refusé : journal d'un autre nœud : {:?} ; mx-node ne démarre pas \
             et n'y a pas touché. Vérifier que ce dossier est bien celui de ce nœud (identité, \
             théâtre), les droits du fichier, la place libre et le disque",
            key(NODE_B)
        ),
    );
    assert_eq!(std::fs::read(&journal).expect("journal"), before);
}

/// Le programme `mx-node reset-journal`, lancé sur `file`.
fn reset_journal(file: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mx-node"));
    command
        .arg("reset-journal")
        .arg(file)
        .arg("--accept-loss")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Un processus tué et attendu quand la garde tombe, test échoué compris : gelé, il ne finirait
/// jamais.
struct Frozen(Child);

impl Drop for Frozen {
    fn drop(&mut self) {
        // Sans vérifier : paniquer pendant l'échec d'un test arrêterait le processus.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Lance la remise à zéro et la gèle pendant qu'elle écrit le journal neuf, avant de le mettre
/// en place.
fn frozen_reset(file: &Path) -> Frozen {
    let new = file.with_file_name("journal.redb.new");
    let journal = file.with_file_name("journal.redb");
    // Une remise à zéro finie avant d'être gelée se refait sur un journal abîmé de nouveau.
    for _ in 0..50 {
        std::fs::write(&journal, b"abime").expect("écriture");
        let mut frozen = Frozen(reset_journal(file).spawn().expect("lancement"));
        let child = &mut frozen.0;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut ended = false;
        while !new.exists() && !ended {
            assert!(Instant::now() < deadline, "ni journal neuf ni fin");
            ended = child.try_wait().expect("état").is_some();
        }
        if ended {
            continue;
        }
        kill_process(Pid::from_child(child), Signal::STOP).expect("gel");
        thread::sleep(Duration::from_millis(20));
        if new.exists() && std::fs::read(&journal).expect("journal") == b"abime" {
            return frozen;
        }
        kill_process(Pid::from_child(child), Signal::CONT).expect("dégel");
        child.wait().expect("fin");
    }
    panic!("jamais gelée avant la mise en place");
}

/// Gelée au milieu, la remise à zéro tient le verrou : un nœud ne démarre pas. Tuée là (`cut`),
/// elle laisse le journal à sa place et l'époque intacte, et se refait.
fn frozen_reset_holds_the_node_back(cut: bool) {
    let (_, [file, _]) = essai();
    stopped(launched(&file));
    let journal = file.with_file_name("journal.redb");
    let mut reset = frozen_reset(&file);

    refused(
        &file,
        &format!(
            "journal {journal:?} déjà ouvert : arrêter l'autre mx-node qui emploie ce dossier"
        ),
    );
    let before = epoch(&file);
    if cut {
        reset.0.kill().expect("coupure");
        reset.0.wait().expect("fin");
        assert_eq!(std::fs::read(&journal).expect("journal"), b"abime");
        assert!(reset_journal(&file).status().expect("reprise").success());
    } else {
        kill_process(Pid::from_child(&reset.0), Signal::CONT).expect("dégel");
        assert!(reset.0.wait().expect("fin").success());
    }
    assert_eq!(epoch(&file), before, "coupé {cut}");
    let said = stopped(launched(&file));
    assert_eq!(said.matches("ATTENTION").count(), 1, "{said}");
    assert!(epoch(&file) > before);
}

#[test]
fn a_node_cannot_start_during_a_reset() {
    frozen_reset_holds_the_node_back(false);
}

#[test]
fn a_cut_reset_loses_nothing_and_can_be_run_again() {
    frozen_reset_holds_the_node_back(true);
}

/// Relancée après la mise en place du neuf, avant ou après le démarrage qui confirme : la même
/// réponse, le journal à l'octet près, et l'avertissement ni confirmé ni rallumé.
#[test]
fn run_again_on_a_new_journal_it_neither_confirms_nor_brings_back_the_warning() {
    let (_, [file, _]) = essai();
    stopped(launched(&file));
    let journal = file.with_file_name("journal.redb");
    std::fs::write(&journal, b"abime").expect("écriture");
    drop(RedbStore::reset(&journal, "t1", key(NODE_A)).expect("remise à zéro"));
    let kept = file.with_file_name("journal.redb.damaged-1");
    let again = || {
        let before = std::fs::read(&journal).expect("journal");
        let output = reset_journal(&file)
            .stderr(Stdio::piped())
            .output()
            .expect("remise à zéro");
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(std::fs::read(&journal).expect("journal"), before);
        let said = String::from_utf8(output.stderr).expect("UTF-8");
        assert!(said.contains("journal sain"), "{said}");
        assert!(said.contains(&format!("{kept:?}")), "{said}");
        said
    };

    let first = again();
    let said = stopped(launched(&file));
    assert_eq!(said.matches("ATTENTION").count(), 1, "{said}");
    assert_eq!(again(), first);
    let said = stopped(launched(&file));
    assert!(!said.contains("ATTENTION"), "{said}");
}

/// La révocation d'une troisième clé, signée par l'administrateur.
fn revocation() -> VerifiedOp {
    let horizon = Hlc::from_raw(1_000 << 16);
    let (entity, payload) =
        matrix::mx_registry::revocation("t1", &key(0x10), horizon).expect("révocation");
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(2_000 << 16),
        key(ADMIN),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    open(seal(&op, &signer(ADMIN)).expect("scellement")).expect("ouverture")
}

/// Le journal arrêté de `file` porte-t-il `op` ?
fn holds(file: &Path, node: u8, op: &VerifiedOp) -> bool {
    let journal = file.with_file_name("journal.redb");
    let store = RedbStore::open(journal, "t1", key(node)).expect("journal");
    store.get(&op.id()).expect("lecture").is_some()
}

#[test]
fn after_a_reset_a_node_takes_back_from_its_neighbor_revocation_included() {
    let (_, files) = essai();
    let taks = [tak(&files[0], "tak-a"), tak(&files[1], "tak-b")];
    exchange(&files, &taks);
    let revoked = revocation();
    let journal_b = files[1].with_file_name("journal.redb");
    let mut at_b = RedbStore::open(journal_b, "t1", key(NODE_B)).expect("journal");
    at_b.insert(revoked.clone()).expect("insertion");
    at_b.commit().expect("validation");
    drop(at_b);
    // `a` la reçoit de `b` : ainsi elle est dans son journal avant le dégât.
    let received = (0..5).any(|turn| {
        let programs = files.each_ref().map(|file| launched(file));
        let [mut a, mut b] = taks
            .each_ref()
            .map(|tak| tak.server.accept().expect("client"));
        send(&mut b, &format!("tour-{turn}"));
        receive(&mut a, &format!("tour-{turn}"));
        for program in programs {
            stopped(program);
        }
        holds(&files[0], NODE_A, &revoked)
    });
    assert!(received, "révocation jamais reçue");
    let journal = files[0].with_file_name("journal.redb");
    std::fs::write(&journal, b"abime").expect("écriture");

    let ended = Program::run(&files[0]).end();
    assert_eq!(ended.code, Some(1), "{}", ended.said);
    assert!(
        ended.said.contains("mx-node reset-journal"),
        "{}",
        ended.said
    );
    let before = epoch(&files[0]);
    assert!(reset_journal(&files[0])
        .status()
        .expect("remise à zéro")
        .success());
    assert_eq!(epoch(&files[0]), before);

    let b = launched(&files[1]);
    let a = launched(&files[0]);
    let mut at_a = taks[0].server.accept().expect("client");
    receive(&mut at_a, "de-b");
    let mut at_b = taks[1].server.accept().expect("client");
    send(&mut at_b, "apres");
    receive(&mut at_a, "apres");
    let said = stopped(a);
    stopped(b);
    assert_eq!(said.matches("ATTENTION").count(), 1, "{said}");
    assert!(said.contains("journal remis à zéro"), "{said}");
    assert!(epoch(&files[0]) > before);
    assert!(holds(&files[0], NODE_A, &revoked));
    assert!(!stopped(launched(&files[0])).contains("ATTENTION"));
}

#[test]
fn a_reset_is_refused_while_the_node_runs() {
    let (_, [file, _]) = essai();
    let program = launched(&file);
    let journal = file.with_file_name("journal.redb");
    let before = epoch(&file);
    let output = reset_journal(&file)
        .stderr(Stdio::piped())
        .output()
        .expect("remise à zéro");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(output.stderr).expect("UTF-8"),
        format!(
            "mx-node : journal {journal:?} déjà ouvert : arrêter le mx-node qui emploie ce \
             dossier, puis relancer la commande\n"
        )
    );
    assert!(!file.with_file_name("journal.redb.damaged-1").exists());
    assert_eq!(epoch(&file), before);
    stopped(program);
}
