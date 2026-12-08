#![forbid(unsafe_code)]
// Les tests créent et relisent leurs fichiers directement.
#![cfg_attr(test, allow(clippy::disallowed_methods))]

pub mod access;
pub mod commands;
pub mod config;
pub mod console;
pub mod container;
pub mod mask;
pub mod names;
pub mod parse;
pub mod platform;
pub mod protected;
pub mod resolve;
pub mod sink;
pub mod write;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_smoke() {
        assert_eq!(2 + 2, 4);
    }
}
