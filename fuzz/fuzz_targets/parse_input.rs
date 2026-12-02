#![no_main]

use libfuzzer_sys::fuzz_target;
use std::collections::HashMap;

fuzz_target!(|data: &[u8]| {
    let Ok(input) = std::str::from_utf8(data) else {
        return;
    };
    let vars = HashMap::new();
    if let Ok(node) = la_console::parse::parse_input(input, &vars) {
        // Depuis la PR #30, `trusted` est permis en tête de pipe seulement.
        assert!(
            !la_console::parse::pipe_has_misplaced_trusted(&node),
            "trusted after '|' for input {input:?}"
        );
        assert!(
            !la_console::parse::pipe_has_stream_forbidden(&node),
            "stream-forbidden command (sub/sed -i after '|', path-less sed or tee outside stream position) for input {input:?}"
        );
        for cmd in la_console::parse::all_commands(&node) {
            for arg in &cmd.argv {
                assert!(
                    !arg.text.contains('`') && !arg.text.contains("$("),
                    "sub-execution marker in arg for input {input:?}"
                );
            }
        }
    }
});
