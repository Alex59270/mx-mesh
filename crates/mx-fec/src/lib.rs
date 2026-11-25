//! Correction d'erreurs en avant (RaptorQ, RFC 6330) sous forme de décorateur du port
//! `Transport` : n'importe quel transport peut être enveloppé, sans nouveau port.
//!
//! Optionnel : n'est introduit que si les mesures de la tranche 6 le justifient (voir
//! docs/PLAN.md, proposition P-3).
//!
//! Statut : vide.
#![forbid(unsafe_code)]
