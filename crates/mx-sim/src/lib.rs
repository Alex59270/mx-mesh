//! Simulation déterministe : format des scénarios (`scenarios/*.toml`), exécuteur à
//! temps virtuel et graine unique, collecte des mesures. Même scénario et même graine donnent
//! la même trace.
//!
//! Hors cœur ; non réexporté par la façade `matrix`.
#![forbid(unsafe_code)]
