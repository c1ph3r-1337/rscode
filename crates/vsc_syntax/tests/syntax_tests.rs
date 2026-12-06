use std::path::Path;
use vsc_syntax::{LanguageId, SyntaxEngine, TreeSitterEngine};
use vsc_theme::HighlightToken;

#[test]
fn rust_custom_highlights_compile_and_tokenize() {
    let mut engine = TreeSitterEngine::new(LanguageId::from_path(Path::new("main.rs")));
    let src = "use std::fmt;\npub fn main() {\n    let mut x = 42;\n    println!(\"hi\");\n}\n";
    engine.parse(src);

    let spans = engine.highlight_range(src, 0..src.len());
    assert!(!spans.is_empty());
    assert!(spans.iter().any(|s| s.token == HighlightToken::KeywordFunction));
    assert!(spans.iter().any(|s| s.token == HighlightToken::KeywordModifier));
    assert!(spans.iter().any(|s| s.token == HighlightToken::KeywordImport));
    assert!(spans.iter().any(|s| s.token == HighlightToken::String));
    assert!(spans.iter().any(|s| s.token == HighlightToken::Number));
}

#[test]
fn other_languages_initialize_queries() {
    for lang in [
        LanguageId::Python,
        LanguageId::Json,
        LanguageId::Bash,
        LanguageId::C,
        LanguageId::Css,
        LanguageId::Html,
    ] {
        let mut engine = TreeSitterEngine::new(lang);
        engine.parse("test = 1");
        let _ = engine.highlight_range("test = 1", 0..8);
    }
}
