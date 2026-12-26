//! Le peu de HTTP/1.1 nécessaire.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

/// En-têtes compris.
const MAX_REQUEST: usize = 8 * 1024;
/// Délai pour recevoir la requête entière, et non entre deux octets.
const READ_DEADLINE: Duration = Duration::from_secs(5);
/// Délai de chaque écriture : un client qui ne lit plus est abandonné.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// Requête `GET` acceptée : chemin et paramètres, non décodés.
pub(crate) struct Request {
    pub(crate) path: String,
    query: String,
}

impl Request {
    #[cfg(test)]
    pub(crate) fn get(path: &str, query: &str) -> Self {
        Self {
            path: path.to_owned(),
            query: query.to_owned(),
        }
    }

    /// Première valeur du paramètre `name`, les séquences `%XX` décodées.
    pub(crate) fn param(&self, name: &str) -> Option<String> {
        self.query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| decode(value))
    }
}

fn decode(value: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = value.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let hex = tail
            .get(..2)
            .filter(|_| first == b'%')
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .filter(|pair| pair.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        bytes.push(hex.unwrap_or(first));
        rest = if hex.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub(crate) struct Reply {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

impl Reply {
    pub(crate) fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            body,
        }
    }

    #[cfg(test)]
    pub(crate) fn status(&self) -> u16 {
        self.status
    }

    pub(crate) fn error(status: u16, message: &str) -> Self {
        Self::new(
            status,
            "text/plain; charset=utf-8",
            message.as_bytes().to_vec(),
        )
    }
}

pub(crate) fn read(stream: &mut TcpStream) -> Result<Request, Reply> {
    let started = Instant::now();
    let mut head = Vec::new();
    let mut chunk = [0; 1024];
    loop {
        if let Some(end) = head.windows(4).position(|four| four == b"\r\n\r\n") {
            if end + 4 <= MAX_REQUEST {
                return parse(&String::from_utf8_lossy(&head[..end]));
            }
        }
        if head.len() > MAX_REQUEST {
            return Err(Reply::error(431, "requête trop longue"));
        }
        let left = READ_DEADLINE.saturating_sub(started.elapsed());
        if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return Err(Reply::error(408, "requête trop lente"));
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(Reply::error(400, "requête incomplète")),
            Ok(n) => head.extend_from_slice(&chunk[..n]),
            // Délai écoulé : le tour suivant répond 408.
            Err(_) if started.elapsed() >= READ_DEADLINE => {}
            Err(_) => return Err(Reply::error(400, "requête incomplète")),
        }
    }
}

fn parse(head: &str) -> Result<Request, Reply> {
    let mut lines = head.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Reply::error(400, "requête illisible"));
    };
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') {
        return Err(Reply::error(400, "requête illisible"));
    }
    let mut hosts = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"));
    // Une page tierce qui fait pointer son nom sur 127.0.0.1 envoie ce nom dans `Host`.
    match (hosts.next(), hosts.next()) {
        (Some((_, value)), None) if local(value.trim()) => {}
        _ => return Err(Reply::error(403, "en-tête Host refusé")),
    }
    if method != "GET" {
        return Err(Reply::error(405, "seule la méthode GET est admise"));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Ok(Request {
        path: path.to_owned(),
        query: query.to_owned(),
    })
}

fn local(host: &str) -> bool {
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    (name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1")
        && port.is_none_or(|port| port.parse::<u16>().is_ok())
}

/// Envoie la réponse sans rien lire. Un client parti n'intéresse personne : toutes les erreurs
/// d'envoi sont ignorées.
pub(crate) fn send(stream: &mut TcpStream, reply: &Reply) {
    let head = format!(
        "HTTP/1.1 {} -\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\n\
         Content-Security-Policy: default-src 'none'; img-src data:; script-src 'unsafe-inline'; \
         style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'\r\nConnection: close\r\n\r\n",
        reply.status,
        reply.content_type,
        reply.body.len()
    );
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let _ = stream
        .write_all(head.as_bytes())
        .and_then(|()| stream.write_all(&reply.body));
}

pub(crate) fn write(mut stream: TcpStream, reply: &Reply) {
    send(&mut stream, reply);
    // Fermer avec des octets non lus fait perdre la réponse : ils sont lus, en nombre borné.
    let _ = stream.shutdown(Shutdown::Write);
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let mut rest = [0; 4096];
    for _ in 0..64 {
        if !matches!(stream.read(&mut rest), Ok(1..)) {
            break;
        }
    }
}
