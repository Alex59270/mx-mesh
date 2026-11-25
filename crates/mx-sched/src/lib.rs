//! Implémentation du port `Scheduler` : une file par priorité, priorité stricte
//! `Flash` > `Immediate` > `Routine`, héritage de priorité, réserve `Routine` et
//! coalescence des `obs` (D-013), sous un budget d'octets par trame.
//!
//! Statut : vide. Contenu prévu à la tranche 5.
#![forbid(unsafe_code)]
