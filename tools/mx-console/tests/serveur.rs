mod commun;

use std::net::Ipv4Addr;

use commun::{get, scenarios, send, start, PETIT};
use mx_console::Server;
use mx_sim::scenario::Scenario;

#[test]
fn listens_on_the_ipv4_loopback_only() {
    assert_eq!(start().ip(), Ipv4Addr::LOCALHOST);
}

#[test]
fn lists_the_toml_files_of_the_directory_and_its_subdirectories() {
    let response = get(start(), "/scenarios");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, r#"["petit","sous/autre"]"#);
}

#[test]
fn every_response_forbids_caching_sniffing_and_external_resources() {
    let address = start();
    for target in ["/", "/scenarios", "/absent"] {
        let head = get(address, target).head;
        for line in [
            "Content-Type: ",
            "X-Content-Type-Options: nosniff",
            "Cache-Control: no-store",
            "Content-Security-Policy: default-src 'none';",
        ] {
            assert!(head.contains(line), "{target} sans {line} : {head}");
        }
        assert!(!head.contains("http:"), "{head}");
    }
}

#[test]
fn serves_the_trace_that_run_traced_writes() {
    let mut expected = Vec::new();
    Scenario::parse(PETIT)
        .expect("scénario")
        .run_traced(7, &mut expected)
        .expect("exécution");
    let response = get(start(), "/trace?scenario=sous%2Fautre&graine=7");
    assert_eq!(response.status, 200);
    assert!(response.head.contains("Content-Type: application/x-ndjson"));
    assert_eq!(response.body.as_bytes(), expected);
}

#[test]
fn an_unknown_name_or_a_path_is_not_found() {
    let address = start();
    for name in [
        "absent",
        "notes",
        "petit.toml",
        "..%2Fpetit",
        "sous%2F..%2Fpetit",
        "%2Fetc%2Fpasswd",
    ] {
        let response = get(address, &format!("/trace?scenario={name}&graine=1"));
        assert_eq!(response.status, 404, "{name}");
        assert_eq!(response.body, "scénario inconnu", "{name}");
    }
}

#[test]
fn an_unreadable_seed_is_refused() {
    let address = start();
    for seed in [
        "",
        "&graine=",
        "&graine=x",
        "&graine=-1",
        "&graine=18446744073709551616",
    ] {
        let response = get(address, &format!("/trace?scenario=petit{seed}"));
        assert_eq!(response.status, 400, "{seed}");
        assert!(response.body.starts_with("graine illisible"), "{seed}");
    }
}

#[test]
fn a_rejected_scenario_file_is_reported() {
    let dir = scenarios();
    std::fs::write(dir.join("faux.toml"), "format_version = 9").expect("fichier");
    let server = Server::bind(0, &dir).expect("écoute");
    let address = server.local_addr().expect("adresse");
    std::thread::spawn(move || server.serve());
    let response = get(address, "/trace?scenario=faux&graine=1");
    assert_eq!(response.status, 500);
    assert!(response.body.starts_with("faux : "), "{}", response.body);
}

#[test]
fn a_foreign_host_is_refused() {
    let address = start();
    for host in [
        "Host: example.com\r\n",
        "Host: localhost.example.com\r\n",
        "Host: 127.0.0.1.nip.io:80\r\n",
        "Host: localhost:x\r\n",
        "Host: localhost\r\nHost: example.com\r\n",
        "",
    ] {
        let request = format!("GET /scenarios HTTP/1.1\r\n{host}\r\n");
        assert_eq!(send(address, request.as_bytes()).status, 403, "{host:?}");
    }
    for host in ["localhost", "127.0.0.1:65535", "LOCALHOST:8448"] {
        let request = format!("GET /scenarios HTTP/1.1\r\nhost:{host}\r\n\r\n");
        assert_eq!(send(address, request.as_bytes()).status, 200, "{host}");
    }
}

#[test]
fn any_method_but_get_is_refused() {
    let address = start();
    for method in ["POST", "HEAD", "OPTIONS", "get"] {
        let request = format!("{method} /scenarios HTTP/1.1\r\nHost: localhost\r\n\r\n");
        assert_eq!(send(address, request.as_bytes()).status, 405, "{method}");
    }
}

#[test]
fn a_malformed_request_line_is_refused() {
    let address = start();
    for line in [
        "GET",
        "GET /scenarios",
        "GET /scenarios FTP/1",
        "GET scenarios HTTP/1.1",
    ] {
        let request = format!("{line}\r\nHost: localhost\r\n\r\n");
        assert_eq!(send(address, request.as_bytes()).status, 400, "{line}");
    }
}
