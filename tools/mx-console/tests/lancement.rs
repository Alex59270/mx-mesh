mod commun;

use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use commun::{connect, get, scenarios};

/// Tue le processus qu'il a lancé, et lui seul.
struct Console(Child);

impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn launch(args: &[&str]) -> (Console, SocketAddr) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mx-console"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("lancement");
    let stdout = child.stdout.take().expect("sortie");
    // Gardé d'abord : une assertion qui échoue ensuite arrête le processus.
    let console = Console(child);
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = sender.send(line);
    });
    let line = receiver
        .recv_timeout(Duration::from_secs(30))
        .expect("adresse annoncée sous 30 s");
    let address = line
        .trim()
        .strip_prefix("http://")
        .and_then(|rest| rest.strip_suffix('/'))
        .and_then(|rest| rest.parse().ok())
        .unwrap_or_else(|| panic!("ligne inattendue : {line:?}"));
    (console, address)
}

fn exits_within(console: &mut Console, limit: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if console.0.try_wait().expect("état").is_some() {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn takes_its_port_and_scenario_folder_from_the_command_line() {
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("port")
        .port();
    let dir = scenarios();
    let (_console, address) = launch(&[
        "--port",
        &free.to_string(),
        "--scenarios",
        dir.to_str().expect("UTF-8"),
    ]);
    assert_eq!(address.port(), free);
    assert_eq!(get(address, "/scenarios").body, r#"["petit","sous/autre"]"#);
}

#[test]
fn offers_the_repository_scenarios_by_default() {
    let (_console, address) = launch(&["--port", "0"]);
    let list = get(address, "/scenarios").body;
    assert!(list.contains("\"S1-partition-10m-1kbps\""), "{list}");
    assert!(
        list.contains("\"revue-externe/3-loop-star-5nodes\""),
        "{list}"
    );
}

#[test]
fn stops_during_a_computation_when_stdin_closes() {
    let (mut console, address) = launch(&["--port", "0", "--exit-on-stdin-close"]);
    let mut stream = connect(address);
    stream
        .write_all(
            b"GET /trace?scenario=L24-chaine-state-2000&graine=1 HTTP/1.1\r\nHost: localhost\r\n\r\n",
        )
        .expect("envoi");
    thread::sleep(Duration::from_millis(500));
    assert!(console.0.try_wait().expect("état").is_none());
    drop(console.0.stdin.take());
    assert!(exits_within(&mut console, Duration::from_secs(5)));
    let mut answer = String::new();
    let _ = std::io::Read::read_to_string(&mut stream, &mut answer);
    assert!(
        answer.is_empty(),
        "le calcul était déjà fini : le test ne dit rien"
    );
}

#[test]
fn keeps_running_when_stdin_closes_without_the_option() {
    let (mut console, address) = launch(&["--port", "0"]);
    drop(console.0.stdin.take());
    assert!(!exits_within(&mut console, Duration::from_secs(1)));
    assert_eq!(get(address, "/scenarios").status, 200);
}

#[test]
fn refuses_any_other_argument() {
    for args in [
        ["--adresse", "0.0.0.0"],
        ["--host", "0.0.0.0"],
        ["--port", "65536"],
        ["--port", "0.0.0.0:80"],
    ] {
        let mut console = Console(
            Command::new(env!("CARGO_BIN_EXE_mx-console"))
                .args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
                .expect("lancement"),
        );
        assert!(
            exits_within(&mut console, Duration::from_secs(10)),
            "{args:?}"
        );
        assert!(!console.0.wait().expect("état").success(), "{args:?}");
        let mut printed = String::new();
        std::io::Read::read_to_string(&mut console.0.stdout.take().expect("sortie"), &mut printed)
            .expect("sortie");
        assert_eq!(printed, "", "{args:?}");
    }
}
