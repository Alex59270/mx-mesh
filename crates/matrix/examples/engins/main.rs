//! Deux engins et un poste : position courante, alertes et trace, à travers une coupure.
//!
//! `cargo run -p matrix --example engins` (Linux). Ce que l'exemple montre et ne garantit pas :
//! `docs/INTEGRATION.md`.
#![forbid(unsafe_code)]

mod demo;
mod fleet_node;
mod network;

// Sous Linux seulement : les clés viennent de `/dev/urandom`.
#[cfg(all(test, target_os = "linux"))]
mod bench;
#[cfg(all(test, target_os = "linux"))]
mod tests;

fn main() -> network::AppResult<()> {
    let dir = std::env::temp_dir().join(format!("mx-engins-{}", std::process::id()));
    let report = demo::run(&dir);
    // Les clés et les journaux de la démonstration ne resservent pas.
    let _ = std::fs::remove_dir_all(&dir);
    println!("{}", report?);
    Ok(())
}
