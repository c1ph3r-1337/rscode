use lsp_types::{Position, Range, TextEdit};
use serde_json::json;
use vsc_lsp::{apply_text_edits_to_str, encode_rpc_message, try_parse_rpc_frame};

#[test]
fn rpc_frame_roundtrip_handles_partial_reads() {
    let msg = json!({"jsonrpc": "2.0", "id": 7, "method": "initialize"});
    let encoded = encode_rpc_message(&msg);

    let mut partial = encoded[..encoded.len() - 3].to_vec();
    assert!(try_parse_rpc_frame(&mut partial).unwrap().is_none());

    partial.extend_from_slice(&encoded[encoded.len() - 3..]);
    let parsed = try_parse_rpc_frame(&mut partial).unwrap().unwrap();
    assert_eq!(parsed["id"], 7);
    assert!(partial.is_empty());
}

#[test]
fn apply_text_edits_handles_multibyte_and_multiple_edits() {
    let src = "fn main() {\n    let x = \"🚀\";\n    let y = 1;\n}\n";
    let edits = vec![
        TextEdit {
            range: Range::new(Position::new(1, 15), Position::new(1, 16)),
            new_text: ";".to_string(),
        },
        TextEdit {
            range: Range::new(Position::new(2, 12), Position::new(2, 13)),
            new_text: "42".to_string(),
        },
    ];
    let updated = apply_text_edits_to_str(src, &edits);
    assert!(updated.contains("let y = 42;"));
}
