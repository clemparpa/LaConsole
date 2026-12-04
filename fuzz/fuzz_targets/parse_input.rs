#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(input) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(node) = la_console::parse::parse_input(input) {
        // Depuis la PR #30, `trusted` est permis en tête de pipe seulement.
        assert!(
            !la_console::parse::pipe_has_misplaced_trusted(&node),
            "trusted after '|' for input {input:?}"
        );
        assert!(
            !la_console::parse::pipe_has_stream_forbidden(&node),
            "stream-forbidden command (sub/sed -i after '|', path-less sed or tee outside stream position) for input {input:?}"
        );
        // D5.1 : sans quote ni `\`, aucun `$` ni backtick n'est accepté.
        assert!(
            input.contains(['\'', '"', '\\']) || !input.contains(['$', '`']),
            "unquoted '$' or backtick accepted for input {input:?}"
        );
    }
});
