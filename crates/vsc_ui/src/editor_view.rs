use crate::gpui_color;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, Font, FontFeatures, FontStyle, FontWeight,
    GlobalElementId, KeyBinding, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ScrollWheelEvent, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, Window, actions, div, fill, point, prelude::*,
    px, size,
};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::Instant;
use vsc_core::{Selection, SelectionSet, TextBuffer, UserSettings};
use vsc_lsp::DiagnosticItem;
use vsc_syntax::{HighlightSpan, LanguageId, SyntaxEngine, TreeSitterEngine};
use vsc_theme::Theme;

actions!(
    vsc_editor,
    [
        EditorLeft,
        EditorRight,
        EditorUp,
        EditorDown,
        EditorWordLeft,
        EditorWordRight,
        EditorSelectLeft,
        EditorSelectRight,
        EditorSelectUp,
        EditorSelectDown,
        EditorHome,
        EditorEnd,
        EditorSelectAll,
        EditorBackspace,
        EditorDelete,
        EditorEnter,
        EditorTab,
        EditorUndo,
        EditorRedo,
        EditorCopy,
        EditorCut,
        EditorPaste,
        EditorSelectNextOccurrence,
        EditorAddCursorAbove,
        EditorAddCursorBelow,
    ]
);

pub fn register_editor_keybindings(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", EditorLeft, Some("VscEditor")),
        KeyBinding::new("right", EditorRight, Some("VscEditor")),
        KeyBinding::new("up", EditorUp, Some("VscEditor")),
        KeyBinding::new("down", EditorDown, Some("VscEditor")),
        KeyBinding::new("ctrl-left", EditorWordLeft, Some("VscEditor")),
        KeyBinding::new("ctrl-right", EditorWordRight, Some("VscEditor")),
        KeyBinding::new("shift-left", EditorSelectLeft, Some("VscEditor")),
        KeyBinding::new("shift-right", EditorSelectRight, Some("VscEditor")),
        KeyBinding::new("shift-up", EditorSelectUp, Some("VscEditor")),
        KeyBinding::new("shift-down", EditorSelectDown, Some("VscEditor")),
        KeyBinding::new("home", EditorHome, Some("VscEditor")),
        KeyBinding::new("end", EditorEnd, Some("VscEditor")),
        KeyBinding::new("ctrl-a", EditorSelectAll, Some("VscEditor")),
        KeyBinding::new("backspace", EditorBackspace, Some("VscEditor")),
        KeyBinding::new("delete", EditorDelete, Some("VscEditor")),
        KeyBinding::new("enter", EditorEnter, Some("VscEditor")),
        KeyBinding::new("tab", EditorTab, Some("VscEditor")),
        KeyBinding::new("ctrl-z", EditorUndo, Some("VscEditor")),
        KeyBinding::new("ctrl-shift-z", EditorRedo, Some("VscEditor")),
        KeyBinding::new("ctrl-y", EditorRedo, Some("VscEditor")),
        KeyBinding::new("ctrl-c", EditorCopy, Some("VscEditor")),
        KeyBinding::new("ctrl-x", EditorCut, Some("VscEditor")),
        KeyBinding::new("ctrl-v", EditorPaste, Some("VscEditor")),
        KeyBinding::new("ctrl-d", EditorSelectNextOccurrence, Some("VscEditor")),
        KeyBinding::new("ctrl-alt-up", EditorAddCursorAbove, Some("VscEditor")),
        KeyBinding::new("ctrl-alt-down", EditorAddCursorBelow, Some("VscEditor")),
    ]);
}

type EditCallback = Box<dyn Fn(&TextBuffer, &mut App) + 'static>;

pub struct EditorView {
    pub focus_handle: FocusHandle,
    pub buffer: TextBuffer,
    pub selections: SelectionSet,
    syntax: TreeSitterEngine,
    pub theme: Theme,
    pub settings: UserSettings,
    pub diagnostics: Vec<DiagnosticItem>,
    pub find_open: bool,
    pub find_query: String,
    pub find_matches: Vec<Range<usize>>,
    scroll_y: f32,
    target_scroll_y: f32,
    line_height: f32,
    gutter_width: f32,
    visual_caret: Option<(f32, f32)>,
    last_anim_tick: Instant,
    blink_epoch: Instant,
    is_dragging: bool,
    last_bounds: Option<Bounds<Pixels>>,
    last_shaped_lines: Vec<(usize, ShapedLine)>,
    marked_range: Option<Range<usize>>,
    on_dirty_or_edit: Option<EditCallback>,
}

impl EditorView {
    pub fn new(theme: Theme, settings: UserSettings, cx: &mut Context<Self>) -> Self {
        let now = Instant::now();
        let line_height = (settings.font_size * 1.55).round();
        Self {
            focus_handle: cx.focus_handle(),
            buffer: TextBuffer::default(),
            selections: SelectionSet::default(),
            syntax: TreeSitterEngine::new(LanguageId::PlainText),
            theme,
            settings,
            diagnostics: Vec::new(),
            find_open: false,
            find_query: String::new(),
            find_matches: Vec::new(),
            scroll_y: 0.0,
            target_scroll_y: 0.0,
            line_height,
            gutter_width: 54.0,
            visual_caret: None,
            last_anim_tick: now,
            blink_epoch: now,
            is_dragging: false,
            last_bounds: None,
            last_shaped_lines: Vec::new(),
            marked_range: None,
            on_dirty_or_edit: None,
        }
    }

    pub fn set_edit_callback(&mut self, cb: impl Fn(&TextBuffer, &mut App) + 'static) {
        self.on_dirty_or_edit = Some(Box::new(cb));
    }

    pub fn open_file(&mut self, path: &Path, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let buf = TextBuffer::open(path)?;
        let lang = LanguageId::from_path(path);
        self.syntax = TreeSitterEngine::new(lang);
        self.syntax.parse(&buf.text());
        self.buffer = buf;
        self.selections = SelectionSet::default();
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;
        self.visual_caret = None;
        self.blink_epoch = Instant::now();
        self.refresh_find_matches();
        cx.notify();
        Ok(())
    }

    pub fn set_buffer_content(&mut self, path: Option<PathBuf>, text: &str, cx: &mut Context<Self>) {
        let lang = path
            .as_deref()
            .map(LanguageId::from_path)
            .unwrap_or(LanguageId::PlainText);
        let mut buf = TextBuffer::from_str(text);
        buf.set_file_path(path);
        self.syntax = TreeSitterEngine::new(lang);
        self.syntax.parse(text);
        self.buffer = buf;
        self.selections = SelectionSet::default();
        self.scroll_y = 0.0;
        self.target_scroll_y = 0.0;
        self.visual_caret = None;
        self.blink_epoch = Instant::now();
        cx.notify();
    }

    pub fn apply_external_text(&mut self, new_text: String, cx: &mut Context<Self>) {
        let full = 0..self.buffer.len_bytes();
        self.buffer.edit(full, &new_text);
        self.selections.clamp(&self.buffer);
        self.reparse_syntax(cx);
    }

    pub fn apply_theme_and_settings(
        &mut self,
        theme: Theme,
        settings: UserSettings,
        cx: &mut Context<Self>,
    ) {
        self.theme = theme;
        self.line_height = (settings.font_size * 1.55).round();
        self.settings = settings;
        cx.notify();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.buffer.save()?;
        cx.notify();
        Ok(())
    }

    pub fn file_path(&self) -> Option<&Path> {
        self.buffer.file_path()
    }

    pub fn language(&self) -> LanguageId {
        self.syntax.language()
    }

    fn reparse_syntax(&mut self, cx: &mut Context<Self>) {
        self.syntax.parse(&self.buffer.text());
        self.refresh_find_matches();
        self.blink_epoch = Instant::now();
        if let Some(cb) = &self.on_dirty_or_edit {
            cb(&self.buffer, cx);
        }
        cx.notify();
    }

    pub fn refresh_find_matches(&mut self) {
        if self.find_open && !self.find_query.is_empty() {
            self.find_matches = self.buffer.find_all(&self.find_query, false);
        } else {
            self.find_matches.clear();
        }
    }

    fn ensure_caret_visible(&mut self) {
        let (line, _) = self
            .buffer
            .byte_to_line_col_byte(self.selections.primary().head);
        let caret_y = line as f32 * self.line_height;
        let viewport_h = self
            .last_bounds
            .map(|b| f32::from(b.size.height))
            .unwrap_or(600.0);
        if caret_y < self.target_scroll_y + self.line_height {
            self.target_scroll_y = (caret_y - self.line_height).max(0.0);
        } else if caret_y + self.line_height * 2.0 > self.target_scroll_y + viewport_h {
            self.target_scroll_y =
                (caret_y + self.line_height * 2.0 - viewport_h).max(0.0);
        }
        self.blink_epoch = Instant::now();
    }

    fn move_left(&mut self, _: &EditorLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_left(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn move_right(&mut self, _: &EditorRight, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_right(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn move_up(&mut self, _: &EditorUp, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_up(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn move_down(&mut self, _: &EditorDown, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_down(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn word_left(&mut self, _: &EditorWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_word_left(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn word_right(&mut self, _: &EditorWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_word_right(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn select_left(&mut self, _: &EditorSelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_left(&self.buffer, true);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn select_right(&mut self, _: &EditorSelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_right(&self.buffer, true);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn select_up(&mut self, _: &EditorSelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_up(&self.buffer, true);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn select_down(&mut self, _: &EditorSelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_down(&self.buffer, true);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn home(&mut self, _: &EditorHome, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_home(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn end(&mut self, _: &EditorEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.move_end(&self.buffer, false);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn select_all(&mut self, _: &EditorSelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.select_all(&self.buffer);
        cx.notify();
    }

    fn backspace(&mut self, _: &EditorBackspace, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.backspace(&mut self.buffer);
        self.ensure_caret_visible();
        self.reparse_syntax(cx);
    }

    fn delete(&mut self, _: &EditorDelete, _: &mut Window, cx: &mut Context<Self>) {
        self.selections.delete(&mut self.buffer);
        self.ensure_caret_visible();
        self.reparse_syntax(cx);
    }

    fn enter(&mut self, _: &EditorEnter, _: &mut Window, cx: &mut Context<Self>) {
        // Preserve current line leading whitespace for crisp coding ergonomics.
        let (line, _) = self
            .buffer
            .byte_to_line_col_byte(self.selections.primary().head);
        let indent: String = self
            .buffer
            .line_str(line)
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let insert = format!("\n{indent}");
        self.selections.insert_text(&mut self.buffer, &insert);
        self.ensure_caret_visible();
        self.reparse_syntax(cx);
    }

    fn tab(&mut self, _: &EditorTab, _: &mut Window, cx: &mut Context<Self>) {
        let spaces = " ".repeat(self.settings.tab_size.max(1));
        self.selections.insert_text(&mut self.buffer, &spaces);
        self.ensure_caret_visible();
        self.reparse_syntax(cx);
    }

    fn undo(&mut self, _: &EditorUndo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(pos) = self.buffer.undo() {
            self.selections.set_single(Selection::caret(pos));
            self.ensure_caret_visible();
            self.reparse_syntax(cx);
        }
    }

    fn redo(&mut self, _: &EditorRedo, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(pos) = self.buffer.redo() {
            self.selections.set_single(Selection::caret(pos));
            self.ensure_caret_visible();
            self.reparse_syntax(cx);
        }
    }

    fn copy(&mut self, _: &EditorCopy, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selections.primary();
        if !sel.is_empty() {
            let text = self.buffer.slice_bytes(sel.range());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, _: &EditorCut, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.selections.primary();
        if !sel.is_empty() {
            let text = self.buffer.slice_bytes(sel.range());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.selections.backspace(&mut self.buffer);
            self.reparse_syntax(cx);
        }
    }

    fn paste(&mut self, _: &EditorPaste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.selections.insert_text(&mut self.buffer, &text);
            self.ensure_caret_visible();
            self.reparse_syntax(cx);
        }
    }

    fn select_next_occurrence(
        &mut self,
        _: &EditorSelectNextOccurrence,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selections.select_next_occurrence(&self.buffer);
        self.ensure_caret_visible();
        cx.notify();
    }

    fn add_cursor_above(
        &mut self,
        _: &EditorAddCursorAbove,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selections.add_cursor_above(&self.buffer);
        cx.notify();
    }

    fn add_cursor_below(
        &mut self,
        _: &EditorAddCursorBelow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selections.add_cursor_below(&self.buffer);
        cx.notify();
    }

    fn byte_offset_for_point(&self, position: Point<Pixels>) -> usize {
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        let rel_y = f32::from(position.y - bounds.origin.y) + self.scroll_y;
        let target_line = ((rel_y / self.line_height).floor().max(0.0) as usize)
            .min(self.buffer.len_lines().saturating_sub(1));
        let rel_x = (f32::from(position.x - bounds.origin.x) - self.gutter_width - 12.0).max(0.0);

        if let Some((_, shaped)) = self
            .last_shaped_lines
            .iter()
            .find(|(idx, _)| *idx == target_line)
        {
            let col = shaped.closest_index_for_x(px(rel_x));
            return self.buffer.line_col_byte_to_byte(target_line, col);
        }
        self.buffer.line_content_byte_range(target_line).start
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        let offset = self.byte_offset_for_point(ev.position);
        self.is_dragging = true;
        if ev.modifiers.shift {
            let anchor = self.selections.primary().anchor;
            self.selections.set_single(Selection {
                anchor,
                head: offset,
                preferred_col: None,
            });
        } else {
            self.selections.set_single(Selection::caret(offset));
        }
        self.blink_epoch = Instant::now();
        cx.notify();
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.is_dragging {
            return;
        }
        let offset = self.byte_offset_for_point(ev.position);
        let anchor = self.selections.primary().anchor;
        self.selections.set_single(Selection {
            anchor,
            head: offset,
            preferred_col: None,
        });
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_dragging = false;
    }

    fn on_scroll(&mut self, ev: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta_y = match ev.delta {
            gpui::ScrollDelta::Lines(p) => -p.y * self.line_height * 2.5,
            gpui::ScrollDelta::Pixels(p) => -f32::from(p.y),
        };
        let max_scroll =
            ((self.buffer.len_lines() as f32 * self.line_height) - 200.0).max(0.0);
        self.target_scroll_y = (self.target_scroll_y + delta_y).clamp(0.0, max_scroll);
        cx.notify();
    }

    fn on_find_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.find_open {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => {
                self.find_open = false;
                self.refresh_find_matches();
                cx.notify();
            }
            "backspace" => {
                self.find_query.pop();
                self.refresh_find_matches();
                cx.notify();
            }
            "enter" => {
                if let Some(next) = self
                    .find_matches
                    .iter()
                    .find(|m| m.start > self.selections.primary().head)
                    .or_else(|| self.find_matches.first())
                    .cloned()
                {
                    self.selections.set_single(Selection {
                        anchor: next.start,
                        head: next.end,
                        preferred_col: None,
                    });
                    self.ensure_caret_visible();
                }
                cx.notify();
            }
            _ => {
                if let Some(ch) = &ev.keystroke.key_char
                    && !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.platform
                {
                    self.find_query.push_str(ch);
                    self.refresh_find_matches();
                    cx.notify();
                }
            }
        }
    }

    fn editor_font(&self, italic: bool, bold: bool) -> Font {
        Font {
            family: SharedString::from(self.settings.font_family.clone()),
            features: FontFeatures::default(),
            fallbacks: None,
            weight: if bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            },
            style: if italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
        }
    }

    fn build_line_runs(
        &self,
        line_text: &str,
        line_byte_start: usize,
        spans: &[HighlightSpan],
    ) -> Vec<TextRun> {
        let len = line_text.len();
        if len == 0 {
            return vec![TextRun {
                len: 0,
                font: self.editor_font(false, false),
                color: gpui_color(self.theme.fg).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            }];
        }

        // Paint each byte with its highest-priority syntax token (O(line_len), tiny lines).
        let mut tokens = vec![vsc_theme::HighlightToken::Normal; len];
        for span in spans {
            let rel_s = span.range.start.saturating_sub(line_byte_start).min(len);
            let rel_e = span.range.end.saturating_sub(line_byte_start).min(len);
            for slot in &mut tokens[rel_s..rel_e] {
                *slot = span.token;
            }
        }

        let mut runs = Vec::new();
        let mut cur_start = 0;
        let mut cur_tok = tokens[0];
        let mut i = 1;
        while i <= len {
            let boundary = line_text.is_char_boundary(i);
            if i == len || (boundary && tokens[i] != cur_tok) {
                let style = self.theme.syntax_style(cur_tok);
                runs.push(TextRun {
                    len: i - cur_start,
                    font: self.editor_font(style.italic, style.bold),
                    color: gpui_color(style.color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
                cur_start = i;
                if i < len {
                    cur_tok = tokens[i];
                }
            }
            i += 1;
        }
        runs
    }
}

impl EntityInputHandler for EditorView {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.buffer.text();
        let start = utf16_to_utf8(&text, range_utf16.start);
        let end = utf16_to_utf8(&text, range_utf16.end);
        *actual_range = Some(utf8_to_utf16(&text, start)..utf8_to_utf16(&text, end));
        Some(text[start..end].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let sel = self.selections.primary();
        let text = self.buffer.text();
        let r = sel.range();
        Some(UTF16Selection {
            range: utf8_to_utf16(&text, r.start)..utf8_to_utf16(&text, r.end),
            reversed: sel.head < sel.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range.clone()
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find_open {
            return;
        }
        if let Some(r16) = range_utf16 {
            let text = self.buffer.text();
            let s = utf16_to_utf8(&text, r16.start);
            let e = utf16_to_utf8(&text, r16.end);
            self.selections.set_single(Selection {
                anchor: s,
                head: e,
                preferred_col: None,
            });
        }
        self.selections.insert_text(&mut self.buffer, new_text);
        self.ensure_caret_visible();
        self.reparse_syntax(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let b = self.byte_offset_for_point(point);
        Some(utf8_to_utf16(&self.buffer.text(), b))
    }
}

impl Focusable for EditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

struct EditorCanvasElement {
    editor: Entity<EditorView>,
}

struct EditorPrepaintState {
    visible_lines: Vec<(usize, ShapedLine, ShapedLine)>,
    selection_quads: Vec<PaintQuad>,
    caret_quads: Vec<PaintQuad>,
    diag_quads: Vec<PaintQuad>,
}

impl IntoElement for EditorCanvasElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EditorCanvasElement {
    type RequestLayoutState = ();
    type PrepaintState = EditorPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mut state = EditorPrepaintState {
            visible_lines: Vec::new(),
            selection_quads: Vec::new(),
            caret_quads: Vec::new(),
            diag_quads: Vec::new(),
        };

        let mut need_anim_frame = false;
        let mut shaped_cache = Vec::new();

        self.editor.update(cx, |ed, cx| {
            ed.last_bounds = Some(bounds);

            let now = Instant::now();
            let dt = (now - ed.last_anim_tick).as_secs_f32().clamp(0.001, 0.05);
            ed.last_anim_tick = now;

            // Smooth 120fps scroll interpolation
            let scroll_diff = ed.target_scroll_y - ed.scroll_y;
            if scroll_diff.abs() > 0.35 {
                ed.scroll_y += scroll_diff * (1.0 - (-22.0 * dt).exp());
                need_anim_frame = true;
            } else {
                ed.scroll_y = ed.target_scroll_y;
            }

            let total_lines = ed.buffer.len_lines();
            let view_h = f32::from(bounds.size.height);
            let first_line = (ed.scroll_y / ed.line_height).floor().max(0.0) as usize;
            let visible_count = ((view_h / ed.line_height).ceil() as usize + 2).max(1);
            let last_line = (first_line + visible_count).min(total_lines);

            let viewport_byte_start = ed.buffer.line_content_byte_range(first_line).start;
            let viewport_byte_end = ed
                .buffer
                .line_content_byte_range(last_line.saturating_sub(1))
                .end;
            let full_text = ed.buffer.text();
            let spans = ed
                .syntax
                .highlight_range(&full_text, viewport_byte_start..viewport_byte_end);

            let (active_line, _) = ed
                .buffer
                .byte_to_line_col_byte(ed.selections.primary().head);

            let font_size = px(ed.settings.font_size);
            let gutter_font = ed.editor_font(false, false);

            for line_idx in first_line..last_line {
                let line_text = ed.buffer.line_str(line_idx);
                let line_range = ed.buffer.line_content_byte_range(line_idx);
                let runs = ed.build_line_runs(&line_text, line_range.start, &spans);
                let shaped = window.text_system().shape_line(
                    SharedString::from(line_text.into_owned()),
                    font_size,
                    &runs,
                    None,
                );

                let num_str = format!("{:>4}", line_idx + 1);
                let num_color = if line_idx == active_line {
                    ed.theme.active_line_number
                } else {
                    ed.theme.line_number
                };
                let num_run = TextRun {
                    len: num_str.len(),
                    font: gutter_font.clone(),
                    color: gpui_color(num_color).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let shaped_num = window.text_system().shape_line(
                    SharedString::from(num_str),
                    font_size,
                    &[num_run],
                    None,
                );

                let y = bounds.origin.y + px(line_idx as f32 * ed.line_height - ed.scroll_y);
                let code_x = bounds.origin.x + px(ed.gutter_width + 12.0);

                // Find match highlights on this line
                for m in &ed.find_matches {
                    if m.end > line_range.start && m.start < line_range.end {
                        let s_col = m.start.saturating_sub(line_range.start);
                        let e_col = (m.end - line_range.start).min(line_range.len());
                        let x0 = code_x + shaped.x_for_index(s_col);
                        let x1 = code_x + shaped.x_for_index(e_col);
                        state.selection_quads.push(fill(
                            Bounds::new(point(x0, y), size((x1 - x0).max(px(4.0)), px(ed.line_height))),
                            gpui_color(ed.theme.find_match_bg),
                        ));
                    }
                }

                // Selection highlights on this line
                for sel in &ed.selections.selections {
                    let sr = sel.range();
                    if !sr.is_empty() && sr.end >= line_range.start && sr.start <= line_range.end {
                        let s_col = sr.start.saturating_sub(line_range.start);
                        let e_col = sr
                            .end
                            .saturating_sub(line_range.start)
                            .min(line_range.len());
                        let x0 = code_x + shaped.x_for_index(s_col);
                        let x1 = code_x + shaped.x_for_index(e_col);
                        let w = (x1 - x0).max(px(6.0));
                        state.selection_quads.push(fill(
                            Bounds::new(point(x0, y), size(w, px(ed.line_height))),
                            gpui_color(ed.theme.editor_selection_bg),
                        ));
                    }
                }

                // Diagnostics underline on this line
                for diag in &ed.diagnostics {
                    if diag.line as usize == line_idx {
                        let x0 = code_x + shaped.x_for_index((diag.col as usize).min(line_range.len()));
                        let x1 = code_x
                            + shaped.x_for_index((diag.end_col as usize).min(line_range.len()));
                        let w = (x1 - x0).max(px(8.0));
                        let diag_color = if diag.is_error {
                            ed.theme.error
                        } else {
                            ed.theme.warning
                        };
                        state.diag_quads.push(fill(
                            Bounds::new(
                                point(x0, y + px(ed.line_height - 2.5)),
                                size(w, px(2.0)),
                            ),
                            gpui_color(diag_color),
                        ));
                    }
                }

                shaped_cache.push((line_idx, shaped.clone()));
                state.visible_lines.push((line_idx, shaped_num, shaped));
            }

            // Smooth animated caret(s)
            let is_focused = ed.focus_handle.is_focused(window);
            if is_focused {
                let blink_elapsed = (now - ed.blink_epoch).as_secs_f32();
                // Smooth sine-wave pulse after 0.5s idle
                let blink_alpha = if blink_elapsed < 0.45 {
                    1.0
                } else {
                    0.5 + 0.5 * ((blink_elapsed - 0.45) * 4.5).cos()
                };
                need_anim_frame = true;

                let primary_head = ed.selections.primary().head;
                for sel in &ed.selections.selections {
                    let (c_line, c_col) = ed.buffer.byte_to_line_col_byte(sel.head);
                    if c_line < first_line || c_line >= last_line {
                        continue;
                    }
                    let target_x = f32::from(bounds.origin.x)
                        + ed.gutter_width
                        + 12.0
                        + shaped_cache
                            .iter()
                            .find(|(idx, _)| *idx == c_line)
                            .map(|(_, s)| f32::from(s.x_for_index(c_col)))
                            .unwrap_or(0.0);
                    let target_y = f32::from(bounds.origin.y)
                        + (c_line as f32 * ed.line_height - ed.scroll_y);

                    let (draw_x, draw_y) = if ed.settings.smooth_caret && sel.head == primary_head {
                        let (vx, vy) = ed.visual_caret.unwrap_or((target_x, target_y));
                        let alpha = 1.0 - (-28.0 * dt).exp();
                        let nx = vx + (target_x - vx) * alpha;
                        let ny = vy + (target_y - vy) * alpha;
                        ed.visual_caret = Some((nx, ny));
                        (nx, ny)
                    } else {
                        (target_x, target_y)
                    };

                    let base = gpui_color(ed.theme.cursor_color);
                    let caret_color = gpui::Hsla {
                        a: base.a * blink_alpha,
                        ..base.into()
                    };
                    state.caret_quads.push(fill(
                        Bounds::new(
                            point(px(draw_x), px(draw_y + 2.0)),
                            size(px(2.0), px(ed.line_height - 4.0)),
                        ),
                        caret_color,
                    ));
                }
            }

            ed.last_shaped_lines = shaped_cache;
            if need_anim_frame {
                window.request_animation_frame();
            }
            let _ = cx;
        });

        state
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, scroll_y, line_height, gutter_width) = {
            let ed = self.editor.read(cx);
            (
                ed.focus_handle.clone(),
                ed.scroll_y,
                ed.line_height,
                ed.gutter_width,
            )
        };

        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );

        for quad in prepaint.selection_quads.drain(..) {
            window.paint_quad(quad);
        }
        for quad in prepaint.diag_quads.drain(..) {
            window.paint_quad(quad);
        }

        for (line_idx, shaped_num, shaped_line) in &prepaint.visible_lines {
            let y = bounds.origin.y + px(*line_idx as f32 * line_height - scroll_y);
            let _ = shaped_num.paint(
                point(bounds.origin.x + px(8.0), y),
                px(line_height),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            let _ = shaped_line.paint(
                point(bounds.origin.x + px(gutter_width + 12.0), y),
                px(line_height),
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        for quad in prepaint.caret_quads.drain(..) {
            window.paint_quad(quad);
        }
    }
}

impl Render for EditorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = gpui_color(self.theme.editor_bg);
        let find_open = self.find_open;
        let find_query = self.find_query.clone();
        let match_count = self.find_matches.len();

        div()
            .id("vsc-editor")
            .key_context("VscEditor")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .size_full()
            .relative()
            .bg(bg)
            .on_action(cx.listener(Self::move_left))
            .on_action(cx.listener(Self::move_right))
            .on_action(cx.listener(Self::move_up))
            .on_action(cx.listener(Self::move_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::select_next_occurrence))
            .on_action(cx.listener(Self::add_cursor_above))
            .on_action(cx.listener(Self::add_cursor_below))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .on_key_down(cx.listener(Self::on_find_key))
            .child(EditorCanvasElement {
                editor: cx.entity().clone(),
            })
            .when(find_open, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_2()
                        .right_4()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(gpui_color(self.theme.elevated_bg))
                        .shadow_md()
                        .flex()
                        .items_center()
                        .gap_3()
                        .text_sm()
                        .text_color(gpui_color(self.theme.fg))
                        .child(format!(
                            "Find: {}",
                            if find_query.is_empty() {
                                "type to search..."
                            } else {
                                &find_query
                            }
                        ))
                        .child(
                            div()
                                .text_xs()
                                .text_color(gpui_color(self.theme.muted_fg))
                                .child(format!("{match_count} matches")),
                        ),
                )
            })
    }
}

fn utf8_to_utf16(text: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(text.len());
    text[..clamped].encode_utf16().count()
}

fn utf16_to_utf8(text: &str, utf16_idx: usize) -> usize {
    let mut count = 0;
    for (byte_idx, ch) in text.char_indices() {
        if count >= utf16_idx {
            return byte_idx;
        }
        count += ch.len_utf16();
    }
    text.len()
}
