//! `trusted` v2 : commandes du projet lancées dans un conteneur (phase 2,
//! `docs/phases/decisions/phase-2.md`). Le code v1 a été retiré en phase 3
//! (D3.8).

pub mod admin;
pub mod approval;
pub mod arguments;
pub mod capture;
pub mod engine;
pub mod inputs;
pub mod lockfiles;
pub mod manifest;
pub mod plan;
pub mod session;
pub mod writable;
