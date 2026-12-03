//! `trusted` v2 : commandes du projet lancées dans un conteneur (phase 2,
//! `docs/phases/decisions/phase-2.md`). Le code v1 (`crate::trusted`) reste
//! dans le dépôt, inaccessible (D2.13).

pub mod admin;
pub mod approval;
pub mod capture;
pub mod engine;
pub mod manifest;
pub mod plan;
pub mod session;
