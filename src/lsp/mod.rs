pub mod client;
pub mod encoding;
pub mod manager;
pub mod rust_analyzer;
pub mod taplo;
pub mod transport;
pub mod types;

pub use client::{LspClient, parse_code_actions};
pub use encoding::{PositionEncoding, byte_to_lsp_col, clamp_char_boundary, file_uri, lsp_col_to_byte, uri_to_path};
pub use manager::LspManager;
pub use rust_analyzer::{default_configuration_for_section, find_rust_analyzer, strip_snippet_placeholders};
pub use taplo::{TaploBackend, find_taplo_backend};
pub use transport::{MAX_LSP_MESSAGE_BYTES, MAX_STDERR_LINES, read_lsp_message, read_lsp_message_reuse, write_lsp_message};
pub use types::{
    CodeActionItem, CompletionItem, Diagnostic, InlayHint, LocationItem, LspEvent, LspStatus,
    MOD_ASYNC, MOD_DEFAULT_LIBRARY, MOD_DEPRECATED, MOD_MUTABLE, MOD_STATIC, MOD_UNSAFE,
    SemanticSpan, TextEditItem,
};
