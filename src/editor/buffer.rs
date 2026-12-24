use std::collections::HashMap;
use std::path::PathBuf;

use crate::crates::{CargoDep, parse_cargo_deps};
use crate::lsp::{Diagnostic, InlayHint, SemanticSpan};
use crate::syntax::{Scope, analyze_scopes, infer_local_let_hints, main_fn_lines};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindMatch {
    pub line: usize,
    pub col: usize,
    pub len: usize,
}

#[derive(Clone, Debug)]
pub struct BufferState {
    pub path: Option<PathBuf>,
    pub lines: Vec<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    /// Optional selection anchor `(line, byte_col)`. When `Some(a)` and `a != (cursor_line, cursor_col)`, text is selected.
    pub sel_anchor: Option<(usize, usize)>,
    pub scroll_line: f32,
    pub dirty: bool,
    pub revision: u64,
    pub is_linked_rust: bool,
    pub undo: Vec<(Vec<String>, usize, usize)>,
    pub redo: Vec<(Vec<String>, usize, usize)>,
    pub scopes: Vec<Scope>,
    pub bracket_spans: Vec<(usize, usize, usize)>,
    pub bracket_depths: Vec<usize>,
    pub main_lines: Vec<usize>,
    pub fallback_hints: Vec<InlayHint>,
    pub cargo_deps: HashMap<usize, CargoDep>,
    pub diagnostics: Vec<Diagnostic>,
    pub inlay_hints: Vec<InlayHint>,
    pub semantic_tokens: Vec<SemanticSpan>,
    // Isolated Finder state — when `find_focused` is true, editor never receives text keys.
    pub find_open: bool,
    pub find_focused: bool,
    pub find_query: String,
    pub find_cursor: usize,
    pub find_select_all: bool,
    pub find_case_sensitive: bool,
    pub find_matches: Vec<FindMatch>,
    pub find_active: usize,
}

impl Default for BufferState {
    fn default() -> Self {
        Self {
            path: None,
            lines: vec![String::new()],
            cursor_line: 0,
            cursor_col: 0,
            sel_anchor: None,
            scroll_line: 0.0,
            dirty: false,
            revision: 0,
            is_linked_rust: false,
            undo: Vec::new(),
            redo: Vec::new(),
            scopes: Vec::new(),
            bracket_spans: Vec::new(),
            bracket_depths: Vec::new(),
            main_lines: Vec::new(),
            fallback_hints: Vec::new(),
            cargo_deps: HashMap::new(),
            diagnostics: Vec::new(),
            inlay_hints: Vec::new(),
            semantic_tokens: Vec::new(),
            find_open: false,
            find_focused: false,
            find_query: String::new(),
            find_cursor: 0,
            find_select_all: false,
            find_case_sensitive: false,
            find_matches: Vec::new(),
            find_active: 0,
        }
    }
}

impl BufferState {
    pub fn from_file(path: PathBuf) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(&path)?;
        Ok(Self::from_text(Some(path), &text))
    }

    pub fn from_text(path: Option<PathBuf>, text: &str) -> Self {
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        if text.ends_with('\n') || lines.is_empty() {
            lines.push(String::new());
        }
        let mut buf = Self { path, lines, ..Self::default() };
        buf.refresh_derived();
        buf
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".into())
    }

    pub fn parent_label(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.parent())
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn is_rust(&self) -> bool {
        self.path.as_ref().and_then(|p| p.extension()).is_some_and(|e| e == "rs")
    }

    pub fn is_toml(&self) -> bool {
        self.path.as_ref().and_then(|p| p.extension()).is_some_and(|e| e == "toml")
    }

    pub fn is_cargo_toml(&self) -> bool {
        self.path.as_ref().and_then(|p| p.file_name()).is_some_and(|n| n == "Cargo.toml")
    }

    pub fn language_id(&self) -> &'static str {
        if self.is_rust() {
            "rust"
        } else if self.is_toml() {
            "toml"
        } else {
            "plaintext"
        }
    }

    pub fn snapshot_undo(&mut self) {
        self.redo.clear();
        let unchanged = self
            .undo
            .last()
            .is_some_and(|(prev_lines, _, _)| prev_lines == &self.lines);
        if unchanged {
            return;
        }
        self.undo.push((self.lines.clone(), self.cursor_line, self.cursor_col));
        if self.undo.len() > 100 {
            self.undo.remove(0);
        }
    }

    pub fn undo(&mut self) {
        if let Some((lines, line, col)) = self.undo.pop() {
            self.redo.push((std::mem::replace(&mut self.lines, lines), self.cursor_line, self.cursor_col));
            if self.redo.len() > 100 {
                self.redo.remove(0);
            }
            self.cursor_line = line.min(self.lines.len().saturating_sub(1));
            self.cursor_col = col.min(self.lines[self.cursor_line].len());
            self.dirty = true;
            self.refresh_derived();
        }
    }

    pub fn redo(&mut self) {
        if let Some((lines, line, col)) = self.redo.pop() {
            self.undo.push((std::mem::replace(&mut self.lines, lines), self.cursor_line, self.cursor_col));
            self.cursor_line = line.min(self.lines.len().saturating_sub(1));
            self.cursor_col = col.min(self.lines[self.cursor_line].len());
            self.dirty = true;
            self.refresh_derived();
        }
    }

    pub fn refresh_derived(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.scopes = analyze_scopes(&self.lines);
        let (spans, depths) = compute_bracket_cache(&self.lines);
        self.bracket_spans = spans;
        self.bracket_depths = depths;
        if self.is_rust() {
            self.main_lines = main_fn_lines(&self.lines);
            self.fallback_hints = if self.is_linked_rust {
                Vec::new()
            } else {
                infer_local_let_hints(&self.lines)
            };
            self.cargo_deps.clear();
        } else if self.is_cargo_toml() {
            self.main_lines.clear();
            self.fallback_hints.clear();
            let joined = self.lines.join("\n");
            self.cargo_deps = parse_cargo_deps(&joined).into_iter().map(|d| (d.line, d)).collect();
        } else {
            self.main_lines.clear();
            self.fallback_hints.clear();
            self.cargo_deps.clear();
        }
        self.recompute_find_matches();
    }

    /// Returns normalized `((start_line, start_col), (end_line, end_col))` when a non-empty selection is active.
    pub fn selection_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.sel_anchor?;
        let b = (self.cursor_line, self.cursor_col);
        if a == b {
            None
        } else if a < b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let ((sl, sc), (el, ec)) = self.selection_range()?;
        if sl >= self.lines.len() || el >= self.lines.len() {
            return None;
        }
        if sl == el {
            let line = &self.lines[sl];
            let a = sc.min(line.len());
            let b = ec.min(line.len());
            if line.is_char_boundary(a) && line.is_char_boundary(b) && b > a {
                return Some(line[a..b].to_owned());
            }
            return None;
        }
        let mut out = String::new();
        let first = &self.lines[sl];
        let fa = sc.min(first.len());
        if first.is_char_boundary(fa) {
            out.push_str(&first[fa..]);
        }
        for line in self.lines.iter().take(el).skip(sl + 1) {
            out.push('\n');
            out.push_str(line);
        }
        out.push('\n');
        let last = &self.lines[el];
        let eb = ec.min(last.len());
        if last.is_char_boundary(eb) {
            out.push_str(&last[..eb]);
        }
        Some(out)
    }

    pub fn clear_selection(&mut self) {
        self.sel_anchor = None;
    }

    pub fn select_all(&mut self) {
        self.sel_anchor = Some((0, 0));
        self.cursor_line = self.lines.len().saturating_sub(1);
        self.cursor_col = self.lines[self.cursor_line].len();
    }

    pub fn select_word_at(&mut self, line_idx: usize, col: usize) {
        if line_idx >= self.lines.len() {
            return;
        }
        let line = &self.lines[line_idx];
        let c = col.min(line.len());
        let bytes = line.as_bytes();
        let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let mut start = c;
        let mut end = c;
        while start > 0 && is_word(bytes[start - 1]) {
            start -= 1;
        }
        while end < bytes.len() && is_word(bytes[end]) {
            end += 1;
        }
        if end > start {
            self.sel_anchor = Some((line_idx, start));
            self.cursor_line = line_idx;
            self.cursor_col = end;
        }
    }

    pub fn select_line(&mut self, line_idx: usize) {
        if line_idx >= self.lines.len() {
            return;
        }
        self.sel_anchor = Some((line_idx, 0));
        if line_idx + 1 < self.lines.len() {
            self.cursor_line = line_idx + 1;
            self.cursor_col = 0;
        } else {
            self.cursor_line = line_idx;
            self.cursor_col = self.lines[line_idx].len();
        }
    }

    /// Deletes the active selection without pushing a second undo entry. Returns true if anything was deleted.
    fn delete_selection_raw(&mut self) -> bool {
        let Some(((sl, sc), (el, ec))) = self.selection_range() else {
            self.sel_anchor = None;
            return false;
        };
        if sl == el {
            let line = &mut self.lines[sl];
            let a = sc.min(line.len());
            let b = ec.min(line.len());
            if line.is_char_boundary(a) && line.is_char_boundary(b) {
                line.replace_range(a..b, "");
            }
        } else {
            let last_tail = {
                let last = &self.lines[el];
                let eb = ec.min(last.len());
                if last.is_char_boundary(eb) { last[eb..].to_owned() } else { String::new() }
            };
            self.lines.drain((sl + 1)..=el);
            let first = &mut self.lines[sl];
            let fa = sc.min(first.len());
            if first.is_char_boundary(fa) {
                first.truncate(fa);
            }
            first.push_str(&last_tail);
        }
        self.cursor_line = sl;
        self.cursor_col = sc;
        self.sel_anchor = None;
        self.clamp_cursor();
        true
    }

    pub fn delete_selection(&mut self) -> bool {
        if self.selection_range().is_none() {
            return false;
        }
        self.snapshot_undo();
        let deleted = self.delete_selection_raw();
        if deleted {
            self.dirty = true;
            self.refresh_derived();
        }
        deleted
    }

    fn selected_line_span(&self) -> (usize, usize) {
        if let Some(((sl, _), (mut el, ec))) = self.selection_range() {
            if el > sl && ec == 0 {
                el -= 1;
            }
            (sl, el.min(self.lines.len().saturating_sub(1)))
        } else {
            (self.cursor_line, self.cursor_line)
        }
    }

    /// Toggles `// ` comment prefix on every selected line (or the current line).
    pub fn toggle_comment_selection(&mut self) {
        if self.find_focused {
            return;
        }
        self.snapshot_undo();
        let (sl, el) = self.selected_line_span();
        let all_commented = (sl..=el).all(|li| {
            let t = self.lines[li].trim_start();
            t.is_empty() || t.starts_with("//")
        }) && (sl..=el).any(|li| self.lines[li].trim_start().starts_with("//"));
        if all_commented {
            for line in self.lines.iter_mut().take(el + 1).skip(sl) {
                let indent = line.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
                if line[indent..].starts_with("// ") {
                    line.replace_range(indent..indent + 3, "");
                } else if line[indent..].starts_with("//") {
                    line.replace_range(indent..indent + 2, "");
                }
            }
        } else {
            let min_indent = (sl..=el)
                .filter(|&li| !self.lines[li].trim().is_empty())
                .map(|li| self.lines[li].bytes().take_while(|b| *b == b' ' || *b == b'\t').count())
                .min()
                .unwrap_or(0);
            for line in self.lines.iter_mut().take(el + 1).skip(sl) {
                if !line.trim().is_empty() && min_indent <= line.len() && line.is_char_boundary(min_indent) {
                    line.insert_str(min_indent, "// ");
                }
            }
        }
        self.dirty = true;
        self.clamp_cursor();
        self.refresh_derived();
    }

    /// Indents (`outdent = false`) or outdents (`outdent = true`) selected lines by 4 spaces.
    pub fn indent_selection(&mut self, outdent: bool) {
        if self.find_focused {
            return;
        }
        self.snapshot_undo();
        let (sl, el) = self.selected_line_span();
        for line in self.lines.iter_mut().take(el + 1).skip(sl) {
            if outdent {
                let spaces = line.bytes().take(4).take_while(|b| *b == b' ').count();
                if spaces > 0 {
                    line.replace_range(0..spaces, "");
                } else if line.starts_with('\t') {
                    line.remove(0);
                }
            } else {
                line.insert_str(0, "    ");
            }
        }
        self.dirty = true;
        self.clamp_cursor();
        self.refresh_derived();
    }

    /// Duplicates the selected text inline, or duplicates the current line below.
    pub fn duplicate_selection_or_line(&mut self) {
        if self.find_focused {
            return;
        }
        if let Some(sel) = self.selected_text() {
            let Some((_, (el, ec))) = self.selection_range() else { return };
            self.snapshot_undo();
            self.cursor_line = el;
            self.cursor_col = ec;
            self.sel_anchor = None;
            self.insert_text(&sel);
        } else {
            self.snapshot_undo();
            let copy = self.lines[self.cursor_line].clone();
            self.lines.insert(self.cursor_line + 1, copy);
            self.cursor_line += 1;
            self.dirty = true;
            self.refresh_derived();
        }
    }

    /// Transforms selected text in place (e.g. UPPERCASE / lowercase).
    pub fn transform_selection<F: FnOnce(&str) -> String>(&mut self, f: F) {
        let Some(sel) = self.selected_text() else { return };
        let Some(((sl, sc), _)) = self.selection_range() else { return };
        let next = f(&sel);
        self.snapshot_undo();
        self.delete_selection_raw();
        self.insert_text_raw(&next);
        self.sel_anchor = Some((sl, sc));
        self.dirty = true;
        self.refresh_derived();
    }

    fn insert_text_raw(&mut self, text: &str) {
        self.clamp_cursor();
        let line = &mut self.lines[self.cursor_line];
        let tail = line.split_off(self.cursor_col);
        let mut parts = text.split('\n');
        if let Some(first) = parts.next() {
            line.push_str(first);
        }
        let rest: Vec<&str> = parts.collect();
        if rest.is_empty() {
            self.cursor_col = line.len();
            line.push_str(&tail);
        } else {
            let mut insert_at = self.cursor_line + 1;
            let last_idx = rest.len() - 1;
            for (i, part) in rest.into_iter().enumerate() {
                if i == last_idx {
                    let new_col = part.len();
                    self.lines.insert(insert_at, format!("{part}{tail}"));
                    self.cursor_line = insert_at;
                    self.cursor_col = new_col;
                } else {
                    self.lines.insert(insert_at, part.to_owned());
                    insert_at += 1;
                }
            }
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        if self.find_focused {
            return;
        }
        self.snapshot_undo();
        self.delete_selection_raw();
        self.insert_text_raw(text);
        self.dirty = true;
        self.refresh_derived();
    }

    /// VS Code-style smart character insert: surrounds selection, auto-closes brackets/quotes & skips over existing closers.
    pub fn insert_char_smart(&mut self, text: &str) {
        if self.find_focused {
            return;
        }
        let mut chars = text.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            self.insert_text(text);
            return;
        };
        // Surround selected text with matching brackets/quotes (just like VS Code!).
        if let Some(sel) = self.selected_text() {
            let close = match ch {
                '(' => Some(')'),
                '[' => Some(']'),
                '{' => Some('}'),
                '"' => Some('"'),
                '\'' => Some('\''),
                _ => None,
            };
            if let Some(close) = close {
                let Some(((sl, sc), _)) = self.selection_range() else { return };
                self.snapshot_undo();
                self.delete_selection_raw();
                let wrapped = format!("{ch}{sel}{close}");
                self.insert_text_raw(&wrapped);
                // Keep inner selection highlighted just like VS Code.
                self.sel_anchor = Some((sl, sc + ch.len_utf8()));
                self.cursor_col = self.cursor_col.saturating_sub(close.len_utf8());
                self.dirty = true;
                self.refresh_derived();
                return;
            }
        }
        self.clamp_cursor();
        let line = &self.lines[self.cursor_line];
        let next_ch = line[self.cursor_col..].chars().next();
        let prev_ch = if self.cursor_col > 0 { line[..self.cursor_col].chars().last() } else { None };

        // Skip over closing bracket/quote if already right under cursor (only when no selection).
        if self.selection_range().is_none() && matches!(ch, ')' | ']' | '}' | '"' | '\'') && next_ch == Some(ch) {
            self.cursor_col += ch.len_utf8();
            return;
        }

        // Auto-close matching pairs.
        let closer = match ch {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            '"' if prev_ch != Some('\\') => Some('"'),
            '\'' if matches!(prev_ch, None | Some(' ' | '\t' | '(' | '[' | '{' | ',' | '=' | ':' | ';')) => Some('\''),
            _ => None,
        };
        if let Some(close) = closer {
            self.snapshot_undo();
            self.delete_selection_raw();
            let line = &mut self.lines[self.cursor_line];
            let pair = format!("{ch}{close}");
            line.insert_str(self.cursor_col, &pair);
            self.cursor_col += ch.len_utf8();
            self.dirty = true;
            self.refresh_derived();
            return;
        }

        self.insert_text(text);
    }

    pub fn insert_newline_indented(&mut self) {
        if self.find_focused {
            return;
        }
        self.clamp_cursor();
        let cur = &self.lines[self.cursor_line];
        let indent_len = cur.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
        let base_indent = cur[..indent_len].to_owned();
        let prev_ch = cur[..self.cursor_col].trim_end().chars().last();
        let next_ch = cur[self.cursor_col..].trim_start().chars().next();
        let between_pair = matches!((prev_ch, next_ch), (Some('{'), Some('}')) | (Some('['), Some(']')) | (Some('('), Some(')')));
        if between_pair {
            let inner = format!("{base_indent}    ");
            self.snapshot_undo();
            let line = &mut self.lines[self.cursor_line];
            let tail = line.split_off(self.cursor_col);
            self.lines.insert(self.cursor_line + 1, inner.clone());
            self.lines.insert(self.cursor_line + 2, format!("{base_indent}{tail}"));
            self.cursor_line += 1;
            self.cursor_col = inner.len();
            self.dirty = true;
            self.refresh_derived();
            return;
        }
        let mut indent = base_indent;
        if cur[..self.cursor_col].trim_end().ends_with('{') {
            indent.push_str("    ");
        }
        self.insert_text(&format!("\n{indent}"));
    }

    pub fn backspace(&mut self) {
        if self.find_focused {
            return;
        }
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        self.snapshot_undo();
        self.clamp_cursor();
        if self.cursor_col > 0 {
            let line = &mut self.lines[self.cursor_line];
            let prev = prev_char_boundary(line, self.cursor_col);
            let prev_ch = line[prev..self.cursor_col].chars().next();
            let next_ch = line[self.cursor_col..].chars().next();
            let is_empty_pair = matches!(
                (prev_ch, next_ch),
                (Some('('), Some(')'))
                    | (Some('['), Some(']'))
                    | (Some('{'), Some('}'))
                    | (Some('"'), Some('"'))
                    | (Some('\''), Some('\''))
            );
            let del_end = if is_empty_pair {
                next_char_boundary(line, self.cursor_col)
            } else {
                self.cursor_col
            };
            line.replace_range(prev..del_end, "");
            self.cursor_col = prev;
            self.dirty = true;
            self.refresh_derived();
        } else if self.cursor_line > 0 {
            let cur = self.lines.remove(self.cursor_line);
            self.cursor_line -= 1;
            self.cursor_col = self.lines[self.cursor_line].len();
            self.lines[self.cursor_line].push_str(&cur);
            self.dirty = true;
            self.refresh_derived();
        }
    }

    pub fn delete_forward(&mut self) {
        if self.find_focused {
            return;
        }
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        self.snapshot_undo();
        self.clamp_cursor();
        let len = self.lines[self.cursor_line].len();
        if self.cursor_col < len {
            let next = next_char_boundary(&self.lines[self.cursor_line], self.cursor_col);
            self.lines[self.cursor_line].replace_range(self.cursor_col..next, "");
            self.dirty = true;
            self.refresh_derived();
        } else if self.cursor_line + 1 < self.lines.len() {
            let next = self.lines.remove(self.cursor_line + 1);
            self.lines[self.cursor_line].push_str(&next);
            self.dirty = true;
            self.refresh_derived();
        }
    }

    pub fn move_cursor(&mut self, d_line: isize, d_col: isize) {
        let new_line = (self.cursor_line as isize + d_line).clamp(0, self.lines.len().saturating_sub(1) as isize) as usize;
        self.cursor_line = new_line;
        if d_col < 0 {
            for _ in 0..(-d_col) {
                if self.cursor_col > 0 {
                    self.cursor_col = prev_char_boundary(&self.lines[self.cursor_line], self.cursor_col);
                } else if self.cursor_line > 0 {
                    self.cursor_line -= 1;
                    self.cursor_col = self.lines[self.cursor_line].len();
                }
            }
        } else if d_col > 0 {
            for _ in 0..d_col {
                let len = self.lines[self.cursor_line].len();
                if self.cursor_col < len {
                    self.cursor_col = next_char_boundary(&self.lines[self.cursor_line], self.cursor_col);
                } else if self.cursor_line + 1 < self.lines.len() {
                    self.cursor_line += 1;
                    self.cursor_col = 0;
                }
            }
        }
        self.clamp_cursor();
    }

    pub fn clamp_cursor(&mut self) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.cursor_line = self.cursor_line.min(self.lines.len() - 1);
        let len = self.lines[self.cursor_line].len();
        self.cursor_col = self.cursor_col.min(len);
        while self.cursor_col > 0 && !self.lines[self.cursor_line].is_char_boundary(self.cursor_col) {
            self.cursor_col -= 1;
        }
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        if let Some(path) = &self.path {
            std::fs::write(path, self.text())?;
            self.dirty = false;
        }
        Ok(())
    }

    pub fn open_find(&mut self) {
        self.find_open = true;
        self.find_focused = true;
        self.find_cursor = self.find_query.len();
        self.find_select_all = false;
        self.recompute_find_matches();
    }

    pub fn close_find(&mut self) {
        self.find_open = false;
        self.find_focused = false;
        self.find_select_all = false;
    }

    /// Carries an open Finder across file switches until the user explicitly closes it.
    pub fn carry_find_from(&mut self, prev: &BufferState) {
        self.find_open = prev.find_open;
        self.find_focused = false;
        self.find_query = prev.find_query.clone();
        self.find_cursor = self.find_query.len();
        self.find_select_all = false;
        self.find_case_sensitive = prev.find_case_sensitive;
        self.find_active = 0;
        self.recompute_find_matches();
    }

    /// Strict key handler for the Finder so keystrokes never leak into the code buffer.
    pub fn find_insert_char(&mut self, ch: &str) {
        if !self.find_focused {
            return;
        }
        if self.find_select_all {
            self.find_query.clear();
            self.find_cursor = 0;
            self.find_select_all = false;
        }
        let pos = self.find_cursor.min(self.find_query.len());
        self.find_query.insert_str(pos, ch);
        self.find_cursor = pos + ch.len();
        self.find_active = 0;
        self.recompute_find_matches();
        self.jump_to_active_match();
    }

    pub fn find_backspace(&mut self) {
        if !self.find_focused {
            return;
        }
        if self.find_select_all {
            self.find_query.clear();
            self.find_cursor = 0;
            self.find_select_all = false;
        } else if self.find_cursor > 0 {
            let cur = self.find_cursor.min(self.find_query.len());
            let prev = prev_char_boundary(&self.find_query, cur);
            self.find_query.drain(prev..cur);
            self.find_cursor = prev;
        }
        self.find_active = 0;
        self.recompute_find_matches();
        self.jump_to_active_match();
    }

    pub fn find_delete_forward(&mut self) {
        if !self.find_focused {
            return;
        }
        if self.find_select_all {
            self.find_query.clear();
            self.find_cursor = 0;
            self.find_select_all = false;
        } else if self.find_cursor < self.find_query.len() {
            let cur = self.find_cursor;
            let next = next_char_boundary(&self.find_query, cur);
            self.find_query.drain(cur..next);
        }
        self.find_active = 0;
        self.recompute_find_matches();
        self.jump_to_active_match();
    }

    pub fn find_clear_word(&mut self) {
        if !self.find_focused {
            return;
        }
        if self.find_select_all {
            self.find_query.clear();
            self.find_cursor = 0;
            self.find_select_all = false;
        } else {
            let cur = self.find_cursor.min(self.find_query.len());
            let mut start = cur;
            while start > 0 && self.find_query[..start].ends_with(' ') {
                start = prev_char_boundary(&self.find_query, start);
            }
            while start > 0 && !self.find_query[..start].ends_with(' ') {
                start = prev_char_boundary(&self.find_query, start);
            }
            self.find_query.drain(start..cur);
            self.find_cursor = start;
        }
        self.find_active = 0;
        self.recompute_find_matches();
        self.jump_to_active_match();
    }

    pub fn find_move_cursor(&mut self, dir: isize) {
        self.find_select_all = false;
        if dir < 0 {
            self.find_cursor = prev_char_boundary(&self.find_query, self.find_cursor.min(self.find_query.len()));
        } else if dir > 0 {
            self.find_cursor = next_char_boundary(&self.find_query, self.find_cursor.min(self.find_query.len()));
        }
    }

    pub fn find_home(&mut self) {
        self.find_select_all = false;
        self.find_cursor = 0;
    }

    pub fn find_end(&mut self) {
        self.find_select_all = false;
        self.find_cursor = self.find_query.len();
    }

    pub fn find_select_all(&mut self) {
        if !self.find_query.is_empty() {
            self.find_select_all = true;
            self.find_cursor = self.find_query.len();
        }
    }

    pub fn find_next(&mut self) {
        if self.find_matches.is_empty() {
            return;
        }
        self.find_active = (self.find_active + 1) % self.find_matches.len();
        self.jump_to_active_match();
    }

    pub fn find_prev(&mut self) {
        if self.find_matches.is_empty() {
            return;
        }
        self.find_active = (self.find_active + self.find_matches.len() - 1) % self.find_matches.len();
        self.jump_to_active_match();
    }

    pub fn toggle_find_case(&mut self) {
        self.find_case_sensitive = !self.find_case_sensitive;
        self.find_active = 0;
        self.recompute_find_matches();
    }

    pub fn recompute_find_matches(&mut self) {
        self.find_matches.clear();
        if self.find_query.is_empty() {
            self.find_active = 0;
            return;
        }
        let needle_chars: Vec<char> = if self.find_case_sensitive {
            self.find_query.chars().collect()
        } else {
            self.find_query.chars().flat_map(char::to_lowercase).collect()
        };
        if needle_chars.is_empty() {
            self.find_active = 0;
            return;
        }
        for (line_idx, line) in self.lines.iter().enumerate() {
            if self.find_case_sensitive {
                let mut start = 0;
                while let Some(pos) = line[start..].find(&self.find_query) {
                    let col = start + pos;
                    self.find_matches.push(FindMatch { line: line_idx, col, len: self.find_query.len() });
                    start = col + self.find_query.len().max(1);
                }
            } else {
                // Exact byte-offset mapping even if Unicode lowercasing changes char widths.
                let mut folded: Vec<char> = Vec::with_capacity(line.len());
                let mut byte_starts: Vec<usize> = Vec::with_capacity(line.len());
                let mut byte_ends: Vec<usize> = Vec::with_capacity(line.len());
                for (bidx, ch) in line.char_indices() {
                    let bend = bidx + ch.len_utf8();
                    for lch in ch.to_lowercase() {
                        folded.push(lch);
                        byte_starts.push(bidx);
                        byte_ends.push(bend);
                    }
                }
                let nlen = needle_chars.len();
                let mut i = 0;
                while i + nlen <= folded.len() {
                    if folded[i..i + nlen] == needle_chars[..] {
                        let col = byte_starts[i];
                        let end = byte_ends[i + nlen - 1];
                        self.find_matches.push(FindMatch { line: line_idx, col, len: end - col });
                        i += nlen;
                    } else {
                        i += 1;
                    }
                }
            }
        }
        if self.find_active >= self.find_matches.len() {
            self.find_active = 0;
        }
    }

    fn jump_to_active_match(&mut self) {
        if let Some(m) = self.find_matches.get(self.find_active) {
            self.cursor_line = m.line;
            self.cursor_col = m.col;
            if (m.line as f32) < self.scroll_line || (m.line as f32) > self.scroll_line + 18.0 {
                self.scroll_line = (m.line as f32 - 6.0).max(0.0);
            }
        }
    }

    pub fn find_status(&self) -> String {
        if self.find_query.is_empty() {
            return String::new();
        }
        if self.find_matches.is_empty() {
            "No results".into()
        } else {
            format!("{} of {}", self.find_active + 1, self.find_matches.len())
        }
    }
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.saturating_sub(1);
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = (idx + 1).min(s.len());
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// Single-pass bracket span & depth computation cached on `BufferState` (`OPT-001`).
pub fn compute_bracket_cache(lines: &[String]) -> (Vec<(usize, usize, usize)>, Vec<usize>) {
    let mut bracket_spans: Vec<(usize, usize, usize)> = Vec::new();
    let mut bracket_stack: Vec<(usize, usize)> = Vec::new();
    let mut bracket_depths = vec![0usize; lines.len()];
    let mut running_depth = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        bracket_depths[idx] = running_depth;
        if line.trim().starts_with("//") {
            continue;
        }
        let indent_col: usize = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        let mut in_str = false;
        let mut esc = false;
        for ch in line.chars() {
            if esc {
                esc = false;
                continue;
            }
            if ch == '\\' && in_str {
                esc = true;
                continue;
            }
            if ch == '"' {
                in_str = !in_str;
                continue;
            }
            if in_str {
                continue;
            }
            if matches!(ch, '(' | '{' | '[') {
                bracket_stack.push((idx, indent_col));
                running_depth += 1;
            } else if matches!(ch, ')' | '}' | ']') {
                running_depth = running_depth.saturating_sub(1);
                if let Some((open_line, open_col)) = bracket_stack.pop()
                    && idx > open_line
                {
                    bracket_spans.push((open_line, idx, open_col));
                }
            }
        }
    }
    let last_line = lines.len();
    for (open_line, open_col) in bracket_stack {
        if last_line > open_line {
            bracket_spans.push((open_line, last_line, open_col));
        }
    }
    (bracket_spans, bracket_depths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_focus_blocks_text_from_leaking_into_editor() {
        let mut buf = BufferState::from_text(None, "fn main() {\n    println!(\"hi\");\n}\n");
        let original = buf.text();
        buf.open_find();
        buf.find_insert_char("main");
        // Attempt accidental editor edits while finder is focused:
        buf.insert_text("LEAK");
        buf.backspace();
        buf.delete_forward();
        assert_eq!(buf.text(), original, "no keystrokes may leak into editor while finder is focused");
        assert_eq!(buf.find_status(), "1 of 1");
        buf.close_find();
        assert!(!buf.find_focused);
    }

    #[test]
    fn finder_cycles_matches_and_respects_case() {
        let mut buf = BufferState::from_text(None, "Hello hello HELLO");
        buf.open_find();
        buf.find_insert_char("hello");
        assert_eq!(buf.find_matches.len(), 3);
        assert_eq!(buf.find_status(), "1 of 3");
        buf.find_next();
        assert_eq!(buf.find_status(), "2 of 3");
        buf.find_prev();
        assert_eq!(buf.find_status(), "1 of 3");
        buf.toggle_find_case();
        assert_eq!(buf.find_matches.len(), 1);
        assert_eq!(buf.find_status(), "1 of 1");
    }

    #[test]
    fn finder_carries_across_files_and_supports_editing() {
        let mut a = BufferState::from_text(None, "fn alpha() {}\nfn beta() {}");
        a.open_find();
        a.find_insert_char("bet");
        assert_eq!(a.find_matches.len(), 1);
        // Edit cursor in the middle, backspace, retype, select-all replace
        a.find_move_cursor(-1);
        a.find_insert_char("a");
        assert_eq!(a.find_query, "beat");
        a.find_backspace();
        assert_eq!(a.find_query, "bet");
        a.find_end();
        a.find_insert_char("a");
        assert_eq!(a.find_query, "beta");

        // Switch to another file while Finder is open — query persists and matches recompute!
        let mut b = BufferState::from_text(None, "let beta = 1;\nlet BETA = 2;");
        b.carry_find_from(&a);
        assert!(b.find_open);
        assert_eq!(b.find_query, "beta");
        assert_eq!(b.find_matches.len(), 2);
        // Re-focusing lets user edit the query again cleanly
        b.open_find();
        b.find_select_all();
        b.find_insert_char("let");
        assert_eq!(b.find_query, "let");
        assert_eq!(b.find_matches.len(), 2);
        b.close_find();
        assert!(!b.find_open);
    }

    #[test]
    fn smart_brackets_quotes_enter_and_backspace_work() {
        let mut b = BufferState::from_text(None, "");
        b.insert_char_smart("(");
        assert_eq!(b.text(), "()");
        assert_eq!(b.cursor_col, 1);
        b.insert_char_smart(")");
        assert_eq!(b.text(), "()");
        assert_eq!(b.cursor_col, 2);
        b.move_cursor(0, -1);
        b.backspace();
        assert_eq!(b.text(), "");

        b.insert_char_smart("{");
        assert_eq!(b.text(), "{}");
        b.insert_newline_indented();
        assert_eq!(b.text(), "{\n    \n}");
        assert_eq!(b.cursor_line, 1);
        assert_eq!(b.cursor_col, 4);

        b.insert_char_smart("\"");
        assert_eq!(b.lines[1], "    \"\"");
    }

    #[test]
    fn selection_and_operations_work() {
        let mut b = BufferState::from_text(None, "let hello = 1;\nlet world = 2;");
        b.select_word_at(0, 6);
        assert_eq!(b.selected_text().as_deref(), Some("hello"));
        // Surround with quotes
        b.insert_char_smart("\"");
        assert_eq!(b.lines[0], "let \"hello\" = 1;");
        // Uppercase inner selection
        b.transform_selection(|s| s.to_uppercase());
        assert_eq!(b.lines[0], "let \"HELLO\" = 1;");
        // Comment both lines
        b.select_all();
        b.toggle_comment_selection();
        assert_eq!(b.lines[0], "// let \"HELLO\" = 1;");
        assert_eq!(b.lines[1], "// let world = 2;");
        b.toggle_comment_selection();
        assert_eq!(b.lines[0], "let \"HELLO\" = 1;");
        // Delete selection
        b.select_word_at(0, 6);
        assert!(b.delete_selection());
        assert_eq!(b.lines[0], "let \"\" = 1;");
    }

    #[test]
    fn undo_redo_and_revision_cache_work() {
        let mut b = BufferState::from_text(Some(PathBuf::from("/tmp/t.rs")), "fn main() {\n    let x = 1;\n}");
        let rev0 = b.revision;
        assert!(!b.bracket_spans.is_empty());
        assert_eq!(b.main_lines, vec![0]);
        assert_eq!(b.language_id(), "rust");
        b.snapshot_undo();
        b.lines[1] = "    let x = 2;".into();
        b.refresh_derived();
        assert!(b.revision > rev0);
        b.undo();
        assert_eq!(b.lines[1], "    let x = 1;");
        b.redo();
        assert_eq!(b.lines[1], "    let x = 2;");
        assert_eq!(BufferState::from_text(Some(PathBuf::from("/tmp/Cargo.toml")), "[dependencies]\nrand = \"0.8\"").cargo_deps.len(), 1);
    }
}
