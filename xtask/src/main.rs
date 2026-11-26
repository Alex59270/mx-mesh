//! Outil de développement du workspace.
#![forbid(unsafe_code)]

fn main() {
    let ok = std::env::args().nth(1).as_deref() == Some("check-deps");
    std::process::exit(if ok { 0 } else { 2 });
}
