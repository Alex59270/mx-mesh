//! Serveur de la console d'observation : une requête `GET` par connexion, sur `127.0.0.1`.
//!
//! Au plus [`MAX_CONNECTIONS`] connexions à la fois, et un seul calcul de scénario : au-delà, la
//! réponse est 503.
#![forbid(unsafe_code)]

mod http;
mod scenarios;
mod slots;

use std::fs;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;

use mx_sim::scenario::Scenario;

use http::Reply;
use scenarios::Scenarios;
use slots::Slots;

pub const MAX_CONNECTIONS: usize = 16;

#[derive(Debug)]
pub struct Server {
    listener: TcpListener,
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    scenarios: Scenarios,
    computations: Slots,
}

impl Server {
    /// Écoute sur `127.0.0.1`, port `port` (0 : choisi par le système), et dresse la liste des
    /// scénarios de `scenarios`. Un fichier ajouté ensuite n'est pas vu.
    ///
    /// # Errors
    ///
    /// Port déjà pris, ou dossier illisible.
    pub fn bind(port: u16, scenarios: &Path) -> io::Result<Self> {
        Ok(Self {
            listener: TcpListener::bind((Ipv4Addr::LOCALHOST, port))?,
            shared: Arc::new(Shared {
                scenarios: Scenarios::scan(scenarios)?,
                computations: Slots::new(1),
            }),
        })
    }

    /// # Errors
    ///
    /// Le système ne rend pas l'adresse.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// Sert les connexions, une par fil, sans jamais rendre la main.
    pub fn serve(self) {
        let connections = Slots::new(MAX_CONNECTIONS);
        for stream in self.listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let Some(slot) = connections.take() else {
                // Sans lire la requête : ce fil ne doit attendre aucun client.
                http::send(&mut stream, &Reply::error(503, "trop de connexions"));
                continue;
            };
            let shared = Arc::clone(&self.shared);
            thread::spawn(move || {
                let _slot = slot;
                connection(stream, &shared);
            });
        }
    }
}

fn connection(mut stream: TcpStream, shared: &Shared) {
    let reply = match http::read(&mut stream) {
        Ok(request) => route(&request, shared),
        Err(refusal) => refusal,
    };
    http::write(stream, &reply);
}

fn route(request: &http::Request, shared: &Shared) -> Reply {
    match request.path.as_str() {
        "/" => Reply::new(200, "text/html; charset=utf-8", page().into_bytes()),
        "/scenarios" => Reply::new(
            200,
            "application/json",
            shared.scenarios.json().into_bytes(),
        ),
        "/trace" => trace(request, shared),
        _ => Reply::error(404, "route inconnue"),
    }
}

/// La page, son style et ses scripts en un seul document : rien d'autre n'est à charger.
fn page() -> String {
    include_str!("../web/page.html")
        .replace("/*STYLE*/", include_str!("../web/style.css"))
        .replace("/*LOGIQUE*/", include_str!("../web/logique.js"))
        .replace("/*PAGE*/", include_str!("../web/page.js"))
}

fn trace(request: &http::Request, shared: &Shared) -> Reply {
    let name = request.param("scenario").unwrap_or_default();
    let Some(file) = shared.scenarios.file(&name) else {
        return Reply::error(404, "scénario inconnu");
    };
    let text = request.param("graine").unwrap_or_default();
    let Ok(seed) = text.parse::<u64>() else {
        return Reply::error(400, &format!("graine illisible : « {text} »"));
    };
    let Some(_slot) = shared.computations.take() else {
        return Reply::error(
            503,
            "un calcul est déjà en cours : relancer quand il est fini",
        );
    };
    match compute(file, seed) {
        Ok(body) => Reply::new(200, "application/x-ndjson; charset=utf-8", body),
        Err(message) => Reply::error(500, &format!("{name} : {message}")),
    }
}

fn compute(file: &Path, seed: u64) -> Result<Vec<u8>, String> {
    let text = fs::read_to_string(file).map_err(|error| error.to_string())?;
    let scenario = Scenario::parse(&text).map_err(|error| error.to_string())?;
    let mut out = Vec::new();
    scenario
        .run_traced(seed, &mut out)
        .map_err(|error| error.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_computation_is_refused_while_one_runs() {
        let shared = Shared {
            scenarios: Scenarios::scan(Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/mx-sim/scenarios"
            )))
            .expect("dossier"),
            computations: Slots::new(1),
        };
        let held = shared.computations.take();
        let request = http::Request::get("/trace", "scenario=S1-partition-10m-1kbps&graine=1");
        assert_eq!(route(&request, &shared).status(), 503);
        drop(held);
    }
}
