use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};
use vsc_core::{
    ExplorerModel, FuzzyFileIndex, Selection, SelectionSet, SidebarSide, TabMode, TextBuffer,
    UserSettings,
};

fn temp_dir(name: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("vsc_core_{name}_{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn buffer_unicode_graphemes_and_undo_redo() {
    let mut buf = TextBuffer::from_str("hello 🚀\nworld");
    let mut sels = SelectionSet::single(Selection::caret("hello ".len() + "🚀".len()));
    sels.move_left(&buf, false);
    assert_eq!(sels.primary().head, "hello ".len());

    sels.move_right(&buf, false);
    assert_eq!(sels.primary().head, "hello 🚀".len());

    sels.insert_text(&mut buf, "!");
    assert_eq!(buf.text(), "hello 🚀!\nworld");
    assert!(buf.is_dirty());

    let cursor_after_undo = buf.undo().expect("undo should succeed");
    assert_eq!(buf.text(), "hello 🚀\nworld");
    assert_eq!(cursor_after_undo, "hello 🚀".len());

    let cursor_after_redo = buf.redo().expect("redo should succeed");
    assert_eq!(buf.text(), "hello 🚀!\nworld");
    assert_eq!(cursor_after_redo, "hello 🚀!".len());
}

#[test]
fn multicursor_insert_and_select_next_occurrence() {
    let mut buf = TextBuffer::from_str("foo = 1;\nfoo = 2;\nfoo = 3;");
    let mut sels = SelectionSet::single(Selection::caret(1));
    sels.select_next_occurrence(&buf); // selects first "foo"
    sels.select_next_occurrence(&buf); // selects second "foo"
    sels.select_next_occurrence(&buf); // selects third "foo"
    assert_eq!(sels.selections.len(), 3);

    sels.insert_text(&mut buf, "bar");
    assert_eq!(buf.text(), "bar = 1;\nbar = 2;\nbar = 3;");

    sels.backspace(&mut buf);
    assert_eq!(buf.text(), "ba = 1;\nba = 2;\nba = 3;");
}

#[test]
fn large_10mb_buffer_loads_and_slices_fast() {
    let line = "let value: usize = 42; // sample rust line for memory benchmark\n";
    let repeat = (10 * 1024 * 1024) / line.len();
    let big = line.repeat(repeat);
    let buf = TextBuffer::from_str(&big);
    assert!(buf.len_bytes() >= 9_500_000);
    assert_eq!(buf.line_str(0), line.trim_end());
    let mid = buf.len_lines() / 2;
    assert_eq!(buf.line_str(mid), line.trim_end());
}

#[test]
fn explorer_validates_paths_and_fuzzy_searches() {
    let root = temp_dir("explorer");
    let mut model = ExplorerModel::new(root.clone());

    assert!(model.create_file(&root, "../escape.rs").is_err());
    assert!(model.create_file(&root, "   ").is_err());

    let src_dir = model.create_dir(&root, "src").unwrap();
    let main_rs = model.create_file(&src_dir, "main.rs").unwrap();
    assert!(main_rs.exists());
    assert!(model.visible_entries().iter().any(|e| e.name == "main.rs"));

    let mut fuzzy = FuzzyFileIndex::new();
    let hits = fuzzy.search(&root, model.all_files(), "mnrs", 10);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].rel_path, "src/main.rs");

    fs::remove_dir_all(&root).ok();
}

#[test]
fn default_settings_match_user_customizations() {
    let s = UserSettings::default();
    assert_eq!(s.theme, "Ocean Teal");
    assert_eq!(s.font_family, "SF Pro Rounded");
    assert_eq!(s.font_size, 14.0);
    assert_eq!(s.sidebar_side, SidebarSide::Right);
    assert_eq!(s.tab_mode, TabMode::SingleCentered);
    assert!(!s.activity_bar_visible);
    assert!(!s.status_bar_visible);
    assert!(!s.minimap);
    assert!(!s.scrollbars);
    assert!(!s.indent_guides);
    assert!(s.smooth_caret);
    assert!(s.window_blur);
}
