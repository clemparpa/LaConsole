#![forbid(unsafe_code)]

pub mod commands;
pub mod config;
pub mod console;
pub mod parse;
pub mod platform;
pub mod resolve;
pub mod sink;
pub mod trusted;

#[cfg(test)]
mod tests {
    #[test]
    fn skeleton_smoke() {
        assert_eq!(2 + 2, 4);
    }
}
