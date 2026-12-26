mod commun;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

use commun::{connect, get, read, send, start};

#[test]
fn a_request_beyond_8_kib_is_refused() {
    let address = start();
    for (padding, status) in [(8_000, 200), (8_200, 431), (40_000, 431)] {
        let request = format!(
            "GET /scenarios HTTP/1.1\r\nHost: localhost\r\nX: {}\r\n\r\n",
            "x".repeat(padding)
        );
        assert_eq!(
            send(address, request.as_bytes()).status,
            status,
            "{padding}"
        );
    }
}

#[test]
fn a_request_closed_before_its_end_is_refused() {
    let address = start();
    let mut stream = connect(address);
    stream
        .write_all(b"GET /scenarios HTTP/1.1\r\n")
        .expect("envoi");
    stream.shutdown(Shutdown::Write).expect("fermeture");
    assert_eq!(read(stream).status, 400);
}

#[test]
fn a_dribbling_client_is_cut_off_and_blocks_nobody() {
    let address = start();
    let slow = connect(address);
    let mut sender = slow.try_clone().expect("copie");
    // Un octet par seconde : un délai par lecture ne l'arrêterait jamais.
    thread::spawn(move || {
        for byte in b"GET /scenarios HTTP/1.1\r\n" {
            if sender.write_all(&[*byte]).is_err() {
                break;
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
    let started = Instant::now();
    assert_eq!(get(address, "/scenarios").status, 200);
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(read(slow).status, 408);
    assert!(started.elapsed() < Duration::from_secs(9));
}

#[test]
fn a_seventeenth_connection_is_turned_away_until_one_closes() {
    let address = start();
    let held: Vec<TcpStream> = (0..16).map(|_| connect(address)).collect();
    let mut extra = connect(address);
    extra
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("délai");
    let mut answer = String::new();
    extra.read_to_string(&mut answer).expect("réponse");
    assert!(answer.starts_with("HTTP/1.1 503 "), "{answer}");
    assert!(
        answer.contains("X-Content-Type-Options: nosniff"),
        "{answer}"
    );
    drop(held);
    let freed = (0..100).any(|_| {
        thread::sleep(Duration::from_millis(50));
        let mut stream = connect(address);
        let request = b"GET /scenarios HTTP/1.1\r\nHost: localhost\r\n\r\n";
        let mut answer = String::new();
        stream.write_all(request).is_ok()
            && stream.read_to_string(&mut answer).is_ok()
            && answer.starts_with("HTTP/1.1 200 ")
    });
    assert!(freed);
}
