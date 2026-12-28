use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{
    BoxShadow, ClipboardItem, Context, Div, FocusHandle, Focusable, Font, FontStyle,
    HighlightStyle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, PathPromptOptions, Render, Rgba, ScrollWheelEvent,
    SharedString, StatefulInteractiveElement, Styled, StyledText, TextRun, UnderlineStyle, Window, div, point,
    prelude::FluentBuilder, px, relative, rgba,
};

use crate::config::{AppConfig, launch_terminal};
use crate::editor::{BufferManager, BufferState};
use crate::git::{GitState, discover_git_repos, file_diff_lines, scan_status_repos};
use crate::lsp::{
    CodeActionItem, CompletionItem, Diagnostic, LocationItem, LspClient, LspEvent, LspStatus,
    MOD_DEPRECATED, MOD_UNSAFE, TextEditItem, find_rust_analyzer, find_taplo_backend,
    lsp_col_to_byte,
};
use crate::syntax::{TokenKind, closing_brace_label, fallback_kind_for_span, sticky_headers_for, tokenize_line, tokenize_line_char_spans_opts, tokenize_line_opts, tokenize_string_fragment, tokenize_toml_line};
use crate::terminal::PtyTerminal;
use crate::theme::ThemePalette;
use crate::watcher::WorkspaceWatcher;

#[derive(Clone, Debug)]
struct TreeEntry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    depth: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OverlayMode {
    None,
    CommandPalette,
    QuickOpen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SidebarTab {
    Explorer,
    Extensions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExtFilter {
    Extensions,
    Themes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BottomTab {
    Output,
    Problems,
    References,
    LspLog,
    Terminal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RunTarget {
    Terminal,
    Output,
}

#[derive(Clone, Debug)]
struct ExplorerContextMenu {
    target: Option<PathBuf>,
    is_dir: bool,
    pos_x: f32,
    pos_y: f32,
}

#[derive(Clone, Debug)]
struct EditorContextMenu {
    pos_x: f32,
    pos_y: f32,
}

#[derive(Clone, Debug)]
struct FileClipboard {
    path: PathBuf,
    is_cut: bool,
}

#[derive(Clone, Debug)]
struct ExtensionInfo {
    id: String,
    name: String,
    publisher: String,
    version: String,
    description: String,
    categories: Vec<String>,
    icon_path: Option<PathBuf>,
    dir: Option<PathBuf>,
    repo_url: Option<String>,
    is_theme: bool,
    is_builtin: bool,
    active: bool,
    preset: Option<String>,
}

type GitStatusSlot = Arc<Mutex<Arc<HashMap<PathBuf, GitState>>>>;
type GitDiffSlot = Arc<Mutex<Arc<(Option<PathBuf>, HashMap<usize, GitState>)>>>;
type GitReposCache = Arc<Mutex<Option<(PathBuf, Vec<PathBuf>)>>>;
type CrateVersionsSlot = Arc<Mutex<Arc<HashMap<String, Option<String>>>>>;

pub struct Workbench {
    pub focus_handle: FocusHandle,
    config: AppConfig,
    theme: ThemePalette,
    workspace: Option<PathBuf>,
    expanded_dirs: HashSet<PathBuf>,
    tree: Vec<TreeEntry>,
    git_status: GitStatusSlot,
    git_diff: GitDiffSlot,
    git_repos_cache: GitReposCache,
    git_refresh_inflight: Arc<AtomicBool>,
    tree_refresh_at: Option<Instant>,
    git_refresh_at: Option<Instant>,
    italic_font_family: String,
    space_advance_cache: Arc<Mutex<HashMap<(String, u32), f32>>>,
    cargo_root_cache: Arc<Mutex<HashMap<PathBuf, Option<PathBuf>>>>,
    editor: Option<BufferState>,
    overlay: OverlayMode,
    overlay_query: String,
    overlay_index: usize,
    overlay_scroll: usize,
    overlay_hovered: Option<usize>,
    lsp: Option<Arc<LspClient>>,
    lsp_starting_root: Option<PathBuf>,
    lsp_last_restart: Option<(PathBuf, Instant)>,
    lsp_status: LspStatus,
    taplo_lsp: Option<Arc<LspClient>>,
    taplo_status: LspStatus,
    taplo_backend_label: Option<&'static str>,
    diagnostics_by_uri: HashMap<String, Vec<Diagnostic>>,
    lsp_logs: VecDeque<String>,
    references: Vec<LocationItem>,
    watcher: Option<WorkspaceWatcher>,
    buffer_mgr: BufferManager,
    hover_text: Option<String>,
    hover_pos: Option<(usize, usize)>,
    hover_word_key: Option<(usize, usize, usize)>,
    hover_pending: Option<(Instant, PathBuf, usize, usize)>,
    hover_card_hovered: bool,
    hover_scroll: usize,
    hover_clear_at: Option<Instant>,
    hovered_diag_line: Option<usize>,
    completions: Vec<CompletionItem>,
    completion_index: usize,
    completion_scroll: usize,
    completion_navigated: bool,
    code_actions: Vec<CodeActionItem>,
    code_actions_open: bool,
    code_action_index: usize,
    status_toast: Option<String>,
    toast_tracked: Option<(String, Instant)>,
    extensions: Vec<ExtensionInfo>,
    header_hovered: bool,
    explorer_hovered: bool,
    bottom_open: bool,
    bottom_tab: BottomTab,
    terminal_focused: bool,
    terminal_input: String,
    terminal_cursor: usize,
    terminal_history: Vec<String>,
    terminal_hist_idx: Option<usize>,
    terminal_scroll: usize,
    terminal_lines: Arc<Mutex<Vec<String>>>,
    terminal_cwd: Option<PathBuf>,
    pty_term: Option<PtyTerminal>,
    pty_size: (usize, usize),
    output_lines: Arc<Mutex<Vec<String>>>,
    output_scroll: usize,
    output_focused: bool,
    output_input: String,
    output_cursor: usize,
    run_running: Arc<Mutex<bool>>,
    run_stdin: Arc<Mutex<Option<ChildStdin>>>,
    run_gen: Arc<Mutex<u64>>,
    run_pgid: Arc<Mutex<Option<u32>>>,
    resizing_sidebar: bool,
    resizing_bottom: bool,
    sidebar_tab: SidebarTab,
    ext_filter: ExtFilter,
    selected_ext_id: Option<String>,
    ext_detail_scroll: usize,
    ext_updates: Arc<Mutex<HashMap<String, Option<String>>>>,
    ext_sizes: Arc<Mutex<HashMap<PathBuf, String>>>,
    ext_size_inflight: Arc<Mutex<HashSet<PathBuf>>>,
    ext_checking: Arc<Mutex<bool>>,
    ext_busy_msg: Option<String>,
    crate_versions: CrateVersionsSlot,
    crate_in_flight: Arc<Mutex<HashSet<String>>>,
    ext_query: String,
    ext_search_focused: bool,
    ext_scroll: usize,
    tree_scroll: usize,
    new_item_is_dir: Option<bool>,
    new_item_parent: Option<PathBuf>,
    new_item_name: String,
    rename_target: Option<PathBuf>,
    rename_name: String,
    selected_tree_path: Option<PathBuf>,
    context_menu: Option<ExplorerContextMenu>,
    editor_ctx_menu: Option<EditorContextMenu>,
    selecting: bool,
    file_clipboard: Option<FileClipboard>,
    cursor_blink_on: bool,
    cursor_blink_at: Instant,
    last_edit_at: Option<Instant>,
    hints_refresh_at: Option<Instant>,
}

impl Workbench {
    pub fn new(initial: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        let config = AppConfig::load();
        let theme = ThemePalette::from_name(&config.theme, &config.color_overrides);
        let italic_font_family = resolve_italic_font_family(&config.font_family);
        let extensions = discover_extensions(&theme.name);
        let mut wb = Self {
            focus_handle: cx.focus_handle(),
            config,
            theme,
            workspace: None,
            expanded_dirs: HashSet::new(),
            tree: Vec::new(),
            git_status: Arc::new(Mutex::new(Arc::new(HashMap::new()))),
            git_diff: Arc::new(Mutex::new(Arc::new((None, HashMap::new())))),
            git_repos_cache: Arc::new(Mutex::new(None)),
            git_refresh_inflight: Arc::new(AtomicBool::new(false)),
            tree_refresh_at: None,
            git_refresh_at: None,
            italic_font_family,
            space_advance_cache: Arc::new(Mutex::new(HashMap::new())),
            cargo_root_cache: Arc::new(Mutex::new(HashMap::new())),
            editor: None,
            overlay: OverlayMode::None,
            overlay_query: String::new(),
            overlay_index: 0,
            overlay_scroll: 0,
            overlay_hovered: None,
            lsp: None,
            lsp_starting_root: None,
            lsp_last_restart: None,
            lsp_status: LspStatus::Idle,
            taplo_lsp: None,
            taplo_status: LspStatus::Idle,
            taplo_backend_label: find_taplo_backend().map(|b| b.label()),
            diagnostics_by_uri: HashMap::new(),
            lsp_logs: VecDeque::with_capacity(500),
            references: Vec::new(),
            watcher: None,
            buffer_mgr: BufferManager::new(),
            hover_text: None,
            hover_pos: None,
            hover_word_key: None,
            hover_pending: None,
            hover_card_hovered: false,
            hover_scroll: 0,
            hover_clear_at: None,
            hovered_diag_line: None,
            completions: Vec::new(),
            completion_index: 0,
            completion_scroll: 0,
            completion_navigated: false,
            code_actions: Vec::new(),
            code_actions_open: false,
            code_action_index: 0,
            status_toast: None,
            toast_tracked: None,
            extensions,
            header_hovered: false,
            explorer_hovered: false,
            bottom_open: false,
            bottom_tab: BottomTab::Output,
            terminal_focused: false,
            terminal_input: String::new(),
            terminal_cursor: 0,
            terminal_history: Vec::new(),
            terminal_hist_idx: None,
            terminal_scroll: 0,
            terminal_lines: Arc::new(Mutex::new(Vec::new())),
            terminal_cwd: None,
            pty_term: None,
            pty_size: (12, 100),
            output_lines: Arc::new(Mutex::new(Vec::new())),
            output_scroll: 0,
            output_focused: false,
            output_input: String::new(),
            output_cursor: 0,
            run_running: Arc::new(Mutex::new(false)),
            run_stdin: Arc::new(Mutex::new(None)),
            run_gen: Arc::new(Mutex::new(0)),
            run_pgid: Arc::new(Mutex::new(None)),
            resizing_sidebar: false,
            resizing_bottom: false,
            sidebar_tab: SidebarTab::Explorer,
            ext_filter: ExtFilter::Extensions,
            selected_ext_id: None,
            ext_detail_scroll: 0,
            ext_updates: Arc::new(Mutex::new(HashMap::new())),
            ext_sizes: Arc::new(Mutex::new(HashMap::new())),
            ext_size_inflight: Arc::new(Mutex::new(HashSet::new())),
            ext_checking: Arc::new(Mutex::new(false)),
            ext_busy_msg: None,
            crate_versions: Arc::new(Mutex::new(Arc::new(crate::crates::load_crate_disk_cache()))),
            crate_in_flight: Arc::new(Mutex::new(HashSet::new())),
            ext_query: String::new(),
            ext_search_focused: false,
            ext_scroll: 0,
            tree_scroll: 0,
            new_item_is_dir: None,
            new_item_parent: None,
            new_item_name: String::new(),
            rename_target: None,
            rename_name: String::new(),
            selected_tree_path: None,
            context_menu: None,
            editor_ctx_menu: None,
            selecting: false,
            file_clipboard: None,
            cursor_blink_on: true,
            cursor_blink_at: Instant::now(),
            last_edit_at: None,
            hints_refresh_at: None,
        };

        if let Some(target) = initial {
            if target.is_dir() {
                wb.open_folder(target, cx);
            } else if target.is_file() {
                wb.open_file(target, cx);
            }
        }

        // Adaptive fast poller: 16ms while running a command or using the embedded terminal, 120ms idle.
        cx.spawn(async move |this, cx| {
            loop {
                let is_busy = this
                    .read_with(cx, |wb, _| {
                        *wb.run_running.lock().unwrap()
                            || (wb.bottom_open && wb.bottom_tab == BottomTab::Terminal && wb.pty_term.is_some())
                    })
                    .unwrap_or(false);
                let delay = if is_busy { 16 } else { 120 };
                cx.background_executor().timer(Duration::from_millis(delay)).await;
                let keep_going = this.update(cx, |wb, cx| {
                    wb.drain_lsp_events(cx);
                    let mut should_notify = *wb.run_running.lock().unwrap();
                    if let Some(watcher) = &wb.watcher {
                        let batch = watcher.poll_batch();
                        if !batch.is_empty() {
                            if batch.cargo_cache_dirty
                                && let Ok(mut cache) = wb.cargo_root_cache.lock()
                            {
                                cache.clear();
                            }
                            if batch.git_repos_dirty
                                && let Ok(mut cache) = wb.git_repos_cache.lock()
                            {
                                *cache = None;
                            }
                            if batch.tree_dirty {
                                wb.tree_refresh_at = Some(Instant::now());
                            }
                            if batch.git_dirty {
                                wb.git_refresh_at = Some(Instant::now());
                            }
                            if !batch.lsp_changes.is_empty() {
                                if let Some(c) = &wb.lsp {
                                    c.did_change_watched_files(&batch.lsp_changes);
                                }
                                if let Some(c) = &wb.taplo_lsp {
                                    c.did_change_watched_files(&batch.lsp_changes);
                                }
                            }
                            // Reload active unmodified buffer if edited externally (e.g. from terminal).
                            if !batch.changed_files.is_empty()
                                && let Some(buf) = &mut wb.editor
                                && !buf.dirty
                                && let Some(active_p) = buf.path.clone()
                                && batch.changed_files.iter().any(|p| p == &active_p)
                                && let Ok(disk_text) = std::fs::read_to_string(&active_p)
                                && disk_text != buf.text()
                            {
                                let (cl, cc, sl) = (buf.cursor_line, buf.cursor_col, buf.scroll_line);
                                let mut reloaded = BufferState::from_text(Some(active_p.clone()), &disk_text);
                                reloaded.is_linked_rust = buf.is_linked_rust;
                                reloaded.cursor_line = cl;
                                reloaded.cursor_col = cc;
                                reloaded.scroll_line = sl;
                                reloaded.clamp_cursor();
                                *buf = reloaded;
                                wb.notify_lsp_change();
                                should_notify = true;
                            }
                        }
                    }
                    if let Some(at) = wb.tree_refresh_at
                        && at.elapsed() >= Duration::from_millis(200)
                    {
                        wb.tree_refresh_at = None;
                        wb.rebuild_tree();
                        should_notify = true;
                    }
                    if let Some(at) = wb.git_refresh_at
                        && at.elapsed() >= Duration::from_millis(300)
                        && !wb.git_refresh_inflight.load(Ordering::Acquire)
                    {
                        wb.git_refresh_at = None;
                        if let Some(root) = wb.workspace.clone() {
                            wb.refresh_git_async(root, cx);
                        }
                        if let Some(p) = wb.editor.as_ref().and_then(|e| e.path.clone()) {
                            wb.refresh_diff_async(p, cx);
                        }
                    }
                    if wb.pty_term.as_ref().is_some_and(PtyTerminal::take_dirty) {
                        should_notify = true;
                    }
                    if (wb.editor.is_some()
                        || wb.bottom_open
                        || wb.overlay != OverlayMode::None
                        || wb.new_item_is_dir.is_some()
                        || wb.rename_target.is_some()
                        || wb.ext_search_focused)
                        && wb.cursor_blink_at.elapsed() >= Duration::from_millis(530)
                    {
                        wb.cursor_blink_on = !wb.cursor_blink_on;
                        wb.cursor_blink_at = Instant::now();
                        should_notify = true;
                    }
                    if wb.overlay == OverlayMode::None
                        && let Some((at, ref path, line, col)) = wb.hover_pending
                        && at.elapsed() >= Duration::from_millis(300)
                    {
                        let p = path.clone();
                        wb.hover_pending = None;
                        if let Some(client) = &wb.lsp {
                            client.request_hover(&p, line, col);
                        }
                    }
                    if !wb.hover_card_hovered
                        && let Some(at) = wb.hover_clear_at
                        && at.elapsed() >= Duration::from_millis(320)
                    {
                        wb.clear_hover();
                        should_notify = true;
                    }
                    match wb.status_toast.clone() {
                        Some(msg) => {
                            let is_same = wb.toast_tracked.as_ref().is_some_and(|(prev, _)| prev == &msg);
                            if !is_same {
                                wb.toast_tracked = Some((msg, Instant::now()));
                                should_notify = true;
                            } else if wb.toast_tracked.as_ref().is_some_and(|(_, at)| at.elapsed() >= Duration::from_secs(4)) {
                                wb.status_toast = None;
                                wb.toast_tracked = None;
                                should_notify = true;
                            }
                        }
                        None => {
                            wb.toast_tracked = None;
                        }
                    }
                    if wb.config.auto_save
                        && let Some(at) = wb.last_edit_at
                        && at.elapsed() >= Duration::from_millis(wb.config.auto_save_delay_ms)
                    {
                        wb.last_edit_at = None;
                        if wb.try_save_editor(cx) {
                            should_notify = true;
                        }
                    }
                    if let Some(at) = wb.hints_refresh_at
                        && at.elapsed() >= Duration::from_millis(220)
                    {
                        wb.hints_refresh_at = None;
                        if let (Some(client), Some(buf)) = (&wb.lsp, &wb.editor)
                            && let Some(path) = &buf.path
                            && buf.is_rust()
                        {
                            let text = buf.text();
                            client.request_inlay_hints(path, &text);
                            client.request_semantic_tokens(path);
                        }
                    }
                    if should_notify {
                        cx.notify();
                    }
                });
                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        wb
    }

    fn s(&self, value: f32) -> f32 {
        (value * self.config.zoom_scale()).round()
    }

    fn apply_theme(&mut self, name: &str) {
        self.config.theme = name.to_owned();
        self.theme = ThemePalette::from_name(name, &self.config.color_overrides);
        self.extensions = discover_extensions(&self.theme.name);
        self.config.save();
        self.status_toast = Some(format!("Theme: {name}"));
    }

    fn zoom_by(&mut self, delta: f32) {
        self.config.zoom_level = (self.config.zoom_level + delta).clamp(-4.0, 6.0);
        self.config.save();
        self.status_toast = Some(format!("Zoom: {}%", (self.config.zoom_scale() * 100.0).round()));
    }

    fn zoom_reset(&mut self) {
        self.config.zoom_level = 0.0;
        self.config.save();
        self.status_toast = Some("Zoom: 100%".into());
    }

    fn try_save_editor(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(buf) = &mut self.editor else { return false };
        if !buf.dirty || buf.path.is_none() {
            return false;
        }
        if buf.save().is_ok() {
            let path = buf.path.clone();
            let text = buf.text();
            if let (Some(client), Some(p)) = (&self.lsp, path.clone())
                && p.extension().is_some_and(|e| e == "rs")
            {
                client.did_save(&p, &text);
            }
            if let Some(p) = path {
                if p.file_name().is_some_and(|n| n == "Cargo.toml") {
                    self.check_cargo_toml_crates(cx);
                }
                self.refresh_diff_async(p, cx);
            }
            if let Some(root) = self.workspace.clone() {
                self.refresh_git_async(root, cx);
            }
            return true;
        }
        false
    }

    fn open_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.open_folder_inner(folder, true, cx);
    }

    fn open_folder_inner(&mut self, folder: PathBuf, auto_lsp: bool, cx: &mut Context<Self>) {
        let abs = std::fs::canonicalize(&folder).unwrap_or(folder);
        self.expanded_dirs.clear();
        self.expanded_dirs.insert(abs.clone());
        self.workspace = Some(abs.clone());
        self.watcher = None;
        if let Ok(mut cache) = self.git_repos_cache.lock() {
            *cache = None;
        }
        self.tree_refresh_at = None;
        self.git_refresh_at = None;
        self.config.push_recent_folder(&abs);
        self.config.save();
        self.rebuild_tree();
        self.refresh_git_async(abs.clone(), cx);
        let watch_root = abs.clone();
        cx.spawn(async move |this, cx| {
            let watcher = cx
                .background_executor()
                .spawn({
                    let r = watch_root.clone();
                    async move { WorkspaceWatcher::start(&r).ok() }
                })
                .await;
            if let Some(w) = watcher {
                let _ = this.update(cx, |wb, _| {
                    if wb.workspace.as_ref() == Some(&watch_root) {
                        wb.watcher = Some(w);
                    }
                });
            }
        })
        .detach();
        if auto_lsp {
            self.start_lsp_for(abs, cx);
        }
    }

    fn cached_cargo_root(&self, abs: &Path) -> Option<PathBuf> {
        if let Ok(guard) = self.cargo_root_cache.lock()
            && let Some(cached) = guard.get(abs)
        {
            return cached.clone();
        }
        let found = find_cargo_workspace_root(abs).or_else(|| find_cargo_root(abs));
        if let Ok(mut guard) = self.cargo_root_cache.lock() {
            guard.insert(abs.to_path_buf(), found.clone());
        }
        found
    }

    fn open_file(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let abs = std::fs::canonicalize(&path).unwrap_or(path);
        match BufferState::from_file(abs.clone()) {
            Ok(mut buf) => {
                if let Some(prev) = &self.editor {
                    if prev.find_open {
                        buf.carry_find_from(prev);
                    }
                    if let (Some(client), Some(prev_p)) = (&self.lsp, &prev.path)
                        && prev_p != &abs
                    {
                        client.did_close(prev_p);
                    }
                }
                if self.workspace.is_none()
                    && let Some(parent) = abs.parent().map(Path::to_path_buf)
                {
                    self.open_folder_inner(parent, false, cx);
                }
                self.config.push_recent_file(&abs);
                self.config.save();
                if let Some(prev) = &self.editor
                    && let Some(p) = &prev.path
                    && p == &abs
                {
                    buf.scroll_line = prev.scroll_line;
                }
                if buf.is_rust() {
                    let cargo_root = self.cached_cargo_root(&abs);
                    buf.is_linked_rust = cargo_root.is_some();
                    if buf.is_linked_rust {
                        buf.fallback_hints.clear();
                    }
                    let lsp_root = cargo_root.or_else(|| self.workspace.clone());
                    if let Some(root) = lsp_root
                        && self.lsp.as_ref().is_none_or(|c| c.root != root || !c.is_alive())
                        && self.lsp_starting_root.as_ref() != Some(&root)
                    {
                        self.start_lsp_for(root, cx);
                    }
                    if let Some(client) = &self.lsp
                        && client.is_alive()
                    {
                        let text = buf.text();
                        client.did_open(&abs, &text);
                        client.request_inlay_hints(&abs, &text);
                        client.request_semantic_tokens(&abs);
                        self.hints_refresh_at = None;
                    }
                }
                if buf.is_toml() {
                    let root = self.workspace.clone().or_else(|| abs.parent().map(Path::to_path_buf));
                    if let Some(root) = root {
                        self.start_taplo_for(root);
                    }
                    if let Some(client) = &self.taplo_lsp {
                        client.did_open(&abs, &buf.text());
                    }
                }
                if let Some(prev) = self.editor.take() {
                    self.buffer_mgr.open_or_focus(prev);
                }
                self.buffer_mgr.open_or_focus(buf.clone());
                self.editor = Some(buf);
                self.selected_ext_id = None;
                self.selected_tree_path = Some(abs.clone());
                self.last_edit_at = None;
                self.clear_hover();
                self.hovered_diag_line = None;
                self.completions.clear();
                self.completion_index = 0;
                self.code_actions.clear();
                self.code_actions_open = false;
                self.code_action_index = 0;
                self.overlay = OverlayMode::None;
                if abs.file_name().is_some_and(|n| n == "Cargo.toml") {
                    self.check_cargo_toml_crates(cx);
                }
                self.sync_terminal_cwd_for_active();
                self.refresh_diff_async(abs, cx);
                cx.notify();
            }
            Err(err) => {
                self.status_toast = Some(format!("Open failed: {err}"));
            }
        }
    }

    fn new_untitled(&mut self) {
        self.editor = Some(BufferState::default());
        self.overlay = OverlayMode::None;
    }

    fn start_lsp_for(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.config.is_extension_disabled("rust-lang.rust-analyzer") {
            return;
        }
        if self.lsp.as_ref().is_some_and(|c| c.root == root && c.is_alive())
            || self.lsp_starting_root.as_ref() == Some(&root)
        {
            return;
        }
        // Drop any previous LSP client on a background thread so graceful shutdown never blocks UI.
        if let Some(old) = self.lsp.take() {
            std::thread::spawn(move || drop(old));
        }
        self.lsp_starting_root = Some(root.clone());
        self.lsp_status = LspStatus::Starting;
        cx.spawn(async move |this, cx| {
            let spawn_root = root.clone();
            let res = cx
                .background_executor()
                .spawn(async move { LspClient::start(&spawn_root) })
                .await;
            let _ = this.update(cx, |wb, cx| {
                if wb.lsp_starting_root.as_ref() != Some(&root) {
                    return;
                }
                wb.lsp_starting_root = None;
                match res {
                    Ok(client) => {
                        if let Some(buf) = &wb.editor
                            && let Some(path) = &buf.path
                            && buf.is_rust()
                        {
                            let text = buf.text();
                            client.did_open(path, &text);
                            client.request_inlay_hints(path, &text);
                            client.request_semantic_tokens(path);
                            wb.hints_refresh_at = Some(Instant::now());
                        }
                        wb.lsp = Some(Arc::new(client));
                    }
                    Err(err) => {
                        wb.lsp_status = LspStatus::Error(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_taplo_for(&mut self, root: PathBuf) {
        if self.config.is_extension_disabled("tamasfe.even-better-toml") {
            return;
        }
        if self.taplo_lsp.as_ref().is_some_and(|c| c.root == root) {
            return;
        }
        let Some(backend) = find_taplo_backend() else {
            self.taplo_backend_label = None;
            self.taplo_status = LspStatus::Error("taplo / node server not found".into());
            return;
        };
        self.taplo_backend_label = Some(backend.label());
        self.taplo_lsp = None;
        self.taplo_status = LspStatus::Starting;
        let (cmd, args) = backend.command_and_args();
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        match LspClient::start_command(&cmd, &arg_refs, &root) {
            Ok(client) => {
                self.taplo_lsp = Some(Arc::new(client));
            }
            Err(err) => {
                self.taplo_status = LspStatus::Error(err);
            }
        }
    }

    fn push_lsp_log(&mut self, server: &str, line: String) {
        if self.lsp_logs.len() >= 500 {
            self.lsp_logs.pop_front();
        }
        self.lsp_logs.push_back(format!("[{server}] {line}"));
    }

    fn apply_text_edits(&mut self, edits: &[TextEditItem], enc: crate::lsp::PositionEncoding) {
        let Some(buf) = &mut self.editor else { return };
        if edits.is_empty() {
            return;
        }
        let mut sorted: Vec<&TextEditItem> = edits.iter().collect();
        sorted.sort_by_key(|ed| std::cmp::Reverse((ed.line, ed.col)));
        buf.snapshot_undo();
        let active_uri = buf.path.as_deref().map(crate::lsp::file_uri);
        for ed in sorted {
            if let Some(ref u) = active_uri
                && !ed.uri.is_empty()
                && ed.uri != *u
            {
                continue;
            }
            let sl = ed.line.min(buf.lines.len().saturating_sub(1));
            let el = ed.end_line.min(buf.lines.len().saturating_sub(1));
            let sc = lsp_col_to_byte(&buf.lines[sl], ed.col, enc);
            let ec = lsp_col_to_byte(&buf.lines[el], ed.end_col, enc);
            if sl == el {
                buf.lines[sl].replace_range(sc..ec.max(sc), &ed.new_text);
            } else {
                let prefix = buf.lines[sl][..sc].to_owned();
                let suffix = buf.lines[el][ec..].to_owned();
                let combined = format!("{prefix}{}{suffix}", ed.new_text);
                let mut replacement: Vec<String> = combined.split('\n').map(str::to_owned).collect();
                if replacement.is_empty() {
                    replacement.push(String::new());
                }
                buf.lines.splice(sl..=el, replacement);
            }
        }
        buf.dirty = true;
        buf.clamp_cursor();
        buf.refresh_derived();
        self.last_edit_at = Some(Instant::now());
        self.notify_lsp_change();
    }

    fn drain_lsp_events(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let clients: Vec<(&'static str, Arc<LspClient>)> = [
            self.lsp.clone().map(|c| ("rust-analyzer", c)),
            self.taplo_lsp.clone().map(|c| ("taplo", c)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut restart_ra_root: Option<PathBuf> = None;
        for (server, client) in clients {
            let is_ra = server == "rust-analyzer";
            let events = client.poll_events();
            if events.is_empty() {
                continue;
            }
            for ev in events {
                changed = true;
                match ev {
                    LspEvent::Status(st) => {
                        let is_ready = st == LspStatus::Ready;
                        let is_err = matches!(st, LspStatus::Error(_));
                        if is_ra {
                            self.lsp_status = st.clone();
                        } else {
                            self.taplo_status = st.clone();
                        }
                        if is_err && is_ra {
                            if !client.is_alive() {
                                self.push_lsp_log(server, format!("server stopped ({}) — will attempt restart", self.lsp_status.label()));
                                let root = client.root.clone();
                                let can_restart = self
                                    .lsp_last_restart
                                    .as_ref()
                                    .is_none_or(|(prev, at)| prev != &root || at.elapsed() >= Duration::from_secs(10));
                                if self.lsp.as_ref().is_some_and(|c| Arc::ptr_eq(c, &client)) {
                                    self.lsp = None;
                                }
                                if can_restart {
                                    restart_ra_root = Some(root);
                                }
                            } else {
                                let msg = format!("rust-analyzer: {} (check LSP Log)", self.lsp_status.label());
                                if self.status_toast.as_deref() != Some(msg.as_str()) {
                                    self.status_toast = Some(msg);
                                }
                            }
                        }
                        if is_ready
                            && let Some(buf) = &self.editor
                            && let Some(path) = &buf.path
                            && ((is_ra && buf.is_rust()) || (!is_ra && buf.is_toml()))
                        {
                            let text = buf.text();
                            client.did_open(path, &text);
                            if is_ra {
                                client.request_inlay_hints(path, &text);
                                client.request_semantic_tokens(path);
                                self.hints_refresh_at = None;
                            }
                        }
                    }
                    LspEvent::RefreshHints => {
                        if is_ra {
                            self.hints_refresh_at = Some(Instant::now());
                        }
                    }
                    LspEvent::Diagnostics { uri, items } => {
                        if items.is_empty() {
                            self.diagnostics_by_uri.remove(&uri);
                        } else {
                            self.diagnostics_by_uri.insert(uri.clone(), items.clone());
                        }
                        if let Some(buf) = &mut self.editor
                            && let Some(p) = &buf.path
                            && crate::lsp::file_uri(p) == uri
                        {
                            buf.diagnostics = items;
                        }
                    }
                    LspEvent::InlayHints { uri, version, request_gen, items } => {
                        if let Some(buf) = &mut self.editor
                            && let Some(p) = &buf.path
                            && crate::lsp::file_uri(p) == uri
                            && version >= client.current_doc_version(p)
                            && request_gen >= client.latest_gen_for(&uri, "inlay")
                            && (!items.is_empty() || self.lsp_status == LspStatus::Ready || buf.inlay_hints.is_empty())
                        {
                            // Convert LSP column offsets (UTF-16 or UTF-8) into byte offsets safely.
                            let enc = client.position_encoding();
                            let converted: Vec<crate::lsp::InlayHint> = items
                                .into_iter()
                                .map(|mut h| {
                                    if let Some(line) = buf.lines.get(h.line) {
                                        h.col = lsp_col_to_byte(line, h.col, enc);
                                    }
                                    if let Some((el, ec, _)) = &mut h.text_edit
                                        && let Some(line) = buf.lines.get(*el)
                                    {
                                        *ec = lsp_col_to_byte(line, *ec, enc);
                                    }
                                    h
                                })
                                .collect();
                            buf.inlay_hints = converted;
                        }
                    }
                    LspEvent::SemanticTokens { uri, version, request_gen, items } => {
                        if let Some(buf) = &mut self.editor
                            && let Some(p) = &buf.path
                            && crate::lsp::file_uri(p) == uri
                            && version >= client.current_doc_version(p)
                            && request_gen >= client.latest_gen_for(&uri, "semantic")
                        {
                            buf.semantic_tokens = items;
                        }
                    }
                    LspEvent::Hover { uri, request_gen, text, line, col } => {
                        let cur_uri = self.editor.as_ref().and_then(|e| e.path.as_ref()).map(|p| crate::lsp::file_uri(p));
                        if self.overlay == OverlayMode::None
                            && !text.is_empty()
                            && cur_uri.as_deref() == Some(uri.as_str())
                            && request_gen >= client.latest_gen_for(&uri, "hover")
                            && self.hover_word_key.is_none_or(|(hl, _, _)| hl == line)
                        {
                            self.hover_text = Some(text);
                            self.hover_pos = Some((line, col));
                            self.hover_scroll = 0;
                            self.hover_clear_at = None;
                        }
                    }
                    LspEvent::Completions { uri, request_gen, items } => {
                        let cur_uri = self.editor.as_ref().and_then(|e| e.path.as_ref()).map(|p| crate::lsp::file_uri(p));
                        if cur_uri.as_deref() == Some(uri.as_str()) && request_gen >= client.latest_gen_for(&uri, "completion") {
                            self.completions = items;
                            self.completion_index = 0;
                            self.completion_scroll = 0;
                            self.completion_navigated = false;
                        }
                    }
                    LspEvent::Definition { uri, request_gen, path, line, col } => {
                        let cur_uri = self.editor.as_ref().and_then(|e| e.path.as_ref()).map(|p| crate::lsp::file_uri(p));
                        if cur_uri.as_deref() == Some(uri.as_str()) && request_gen >= client.latest_gen_for(&uri, "definition") {
                            self.open_file(path, cx);
                            if let Some(buf) = &mut self.editor {
                                buf.cursor_line = line;
                                buf.cursor_col = col;
                                buf.clamp_cursor();
                                buf.scroll_line = (line as f32 - 6.0).max(0.0);
                            }
                        }
                    }
                    LspEvent::References { uri, request_gen, items } => {
                        let cur_uri = self.editor.as_ref().and_then(|e| e.path.as_ref()).map(|p| crate::lsp::file_uri(p));
                        if cur_uri.as_deref() == Some(uri.as_str()) && request_gen >= client.latest_gen_for(&uri, "references") {
                            self.references = items;
                            self.bottom_open = true;
                            self.bottom_tab = BottomTab::References;
                        }
                    }
                    LspEvent::Formatting { uri, request_gen, edits } => {
                        let cur_uri = self.editor.as_ref().and_then(|e| e.path.as_ref()).map(|p| crate::lsp::file_uri(p));
                        if cur_uri.as_deref() == Some(uri.as_str()) && request_gen >= client.latest_gen_for(&uri, "formatting") {
                            if edits.is_empty() {
                                self.status_toast = Some("Already formatted".into());
                            } else {
                                let enc = client.position_encoding();
                                self.apply_text_edits(&edits, enc);
                                self.status_toast = Some("Formatted document".into());
                            }
                        }
                    }
                    LspEvent::CodeActions { uri, request_gen, items } => {
                        let cur_uri = self.editor.as_ref().and_then(|e| e.path.as_ref()).map(|p| crate::lsp::file_uri(p));
                        if cur_uri.as_deref() == Some(uri.as_str()) && request_gen >= client.latest_gen_for(&uri, "code_action") {
                            self.code_actions = items;
                            self.code_action_index = 0;
                        }
                    }
                    LspEvent::Log(line) => {
                        self.push_lsp_log(server, line);
                    }
                }
            }
        }
        if let Some(root) = restart_ra_root {
            self.lsp_last_restart = Some((root.clone(), Instant::now()));
            self.start_lsp_for(root, cx);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn refresh_git_async(&self, root: PathBuf, cx: &mut Context<Self>) {
        // Avoid spawning overlapping `git status` subprocesses during rapid edits.
        if self
            .git_refresh_inflight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let slot = self.git_status.clone();
        let repos_cache = self.git_repos_cache.clone();
        let inflight = self.git_refresh_inflight.clone();
        let bg = cx.background_executor().spawn(async move {
            let repos = {
                let cached = repos_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .and_then(|(r, list)| if r == &root { Some(list.clone()) } else { None });
                if let Some(list) = cached {
                    list
                } else {
                    let found = discover_git_repos(&root, 4);
                    *repos_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((root.clone(), found.clone()));
                    found
                }
            };
            let map = scan_status_repos(&root, &repos);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(map);
            inflight.store(false, Ordering::Release);
        });
        cx.spawn(async move |this, cx| {
            bg.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn refresh_diff_async(&self, file: PathBuf, cx: &mut Context<Self>) {
        let slot = self.git_diff.clone();
        let bg = cx.background_executor().spawn(async move {
            let map = file_diff_lines(&file);
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new((Some(file), map));
        });
        cx.spawn(async move |this, cx| {
            bg.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn rebuild_tree(&mut self) {
        self.tree.clear();
        let Some(root) = self.workspace.clone() else { return };
        self.collect_dir(&root, 0);
    }

    fn collect_dir(&mut self, dir: &Path, depth: usize) {
        if depth > 6 {
            return;
        }
        let Ok(read) = std::fs::read_dir(dir) else { return };
        let mut items: Vec<(String, PathBuf, bool)> = read
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name == "target" || name == ".git" || name == "node_modules" {
                    return None;
                }
                let p = e.path();
                let is_dir = match e.file_type() {
                    Ok(ft) if ft.is_symlink() => p.is_dir(),
                    Ok(ft) => ft.is_dir(),
                    Err(_) => p.is_dir(),
                };
                Some((name, p, is_dir))
            })
            .collect();
        items.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
        for (name, path, is_dir) in items {
            self.tree.push(TreeEntry { path: path.clone(), name, is_dir, depth });
            if is_dir && self.expanded_dirs.contains(&path) {
                self.collect_dir(&path, depth + 1);
            }
        }
    }

    fn pick_with_dialog(&mut self, is_folder: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !is_folder,
            directories: is_folder,
            multiple: false,
            prompt: Some(if is_folder { "Open Folder".into() } else { "Open File".into() }),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |wb, cx| {
                if is_folder {
                    wb.open_folder(path, cx);
                } else {
                    wb.open_file(path, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn current_cwd(&self) -> PathBuf {
        self.editor
            .as_ref()
            .and_then(|e| e.path.as_ref())
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .or_else(|| self.workspace.clone())
            .unwrap_or_else(crate::platform::home_dir)
    }

    fn crate_checker_enabled(&self) -> bool {
        let ebt_on = !self.config.is_extension_disabled("tamasfe.even-better-toml");
        let dependi_on = !self.config.is_extension_disabled("fill-labs.dependi");
        ebt_on || dependi_on
    }

    fn ensure_ext_size_cached(&self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.ext_sizes.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&dir) {
            return;
        }
        if !self.ext_size_inflight.lock().unwrap_or_else(|e| e.into_inner()).insert(dir.clone()) {
            return;
        }
        let sizes = self.ext_sizes.clone();
        let inflight = self.ext_size_inflight.clone();
        cx.spawn(async move |this, cx| {
            let dir_bg = dir.clone();
            let label = cx
                .background_executor()
                .spawn(async move { format_dir_size(dir_size_bytes(&dir_bg)) })
                .await;
            sizes.lock().unwrap_or_else(|e| e.into_inner()).insert(dir.clone(), label);
            inflight.lock().unwrap_or_else(|e| e.into_inner()).remove(&dir);
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn check_cargo_toml_crates(&mut self, cx: &mut Context<Self>) {
        if !self.crate_checker_enabled() {
            return;
        }
        let Some(buf) = &self.editor else { return };
        if buf.path.as_ref().and_then(|p| p.file_name()).is_none_or(|n| n != "Cargo.toml") {
            return;
        }
        let deps = buf.cargo_deps.values().cloned().collect::<Vec<_>>();
        let to_fetch: Vec<String> = {
            let cache = self.crate_versions.lock().unwrap_or_else(|e| e.into_inner());
            let mut inflight = self.crate_in_flight.lock().unwrap_or_else(|e| e.into_inner());
            let mut uniq = Vec::new();
            for d in deps {
                if !cache.contains_key(&d.name) && inflight.insert(d.name.clone()) {
                    uniq.push(d.name);
                }
            }
            uniq
        };
        if to_fetch.is_empty() {
            return;
        }
        let cache = self.crate_versions.clone();
        let inflight = self.crate_in_flight.clone();
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { crate::crates::fetch_crate_versions_bounded(to_fetch) })
                .await;
            {
                let mut c = cache.lock().unwrap_or_else(|e| e.into_inner());
                let mut next = (**c).clone();
                let mut inf = inflight.lock().unwrap_or_else(|e| e.into_inner());
                for (name, ver) in results {
                    inf.remove(&name);
                    next.insert(name, ver);
                }
                crate::crates::save_crate_disk_cache(&next);
                *c = Arc::new(next);
            }
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn check_extension_updates(&mut self, ids: Vec<(String, String)>, cx: &mut Context<Self>) {
        let targets: Vec<(String, String)> = ids
            .into_iter()
            .filter(|(id, _)| !id.starts_with("theme:") && id.contains('.'))
            .collect();
        if targets.is_empty() || *self.ext_checking.lock().unwrap() {
            return;
        }
        *self.ext_checking.lock().unwrap() = true;
        let updates = self.ext_updates.clone();
        let checking = self.ext_checking.clone();
        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move {
                    let mut out = Vec::new();
                    for (id, cur_ver) in targets {
                        if let Some(latest) = fetch_openvsx_latest_version(&id) {
                            let newer = crate::crates::is_newer_version(&cur_ver, &latest);
                            out.push((id, if newer { Some(latest) } else { None }));
                        } else {
                            out.push((id, None));
                        }
                    }
                    out
                })
                .await;
            let found_count = results.iter().filter(|(_, v)| v.is_some()).count();
            {
                let mut u = updates.lock().unwrap();
                for (id, ver) in results {
                    u.insert(id, ver);
                }
            }
            *checking.lock().unwrap() = false;
            let _ = this.update(cx, |wb, cx| {
                wb.status_toast = Some(if found_count > 0 {
                    format!("{found_count} extension update(s) available")
                } else {
                    "Extensions are up to date".into()
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn run_extension_cli(&mut self, action: &'static str, id: String, cx: &mut Context<Self>) {
        if !crate::security::is_valid_extension_id(&id) {
            self.status_toast = Some(format!("Invalid extension ID: {id}"));
            return;
        }
        let flag = match action {
            "install" | "update" => "--install-extension",
            "uninstall" => "--uninstall-extension",
            _ => return,
        };
        self.ext_busy_msg = Some(match action {
            "install" => format!("Installing {id}…"),
            "update" => format!("Updating {id}…"),
            _ => format!("Uninstalling {id}…"),
        });
        let updates = self.ext_updates.clone();
        let id_clone = id.clone();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let mut cmd = Command::new("code");
                    cmd.arg(flag).arg(&id_clone);
                    if action == "update" {
                        cmd.arg("--force");
                    }
                    match cmd.output() {
                        Ok(o) if o.status.success() => Ok(()),
                        Ok(o) => {
                            let err = String::from_utf8_lossy(&o.stderr).trim().to_owned();
                            let out = String::from_utf8_lossy(&o.stdout).trim().to_owned();
                            let detail = if !err.is_empty() { err } else { out };
                            Err(detail.lines().last().unwrap_or("unknown error").to_owned())
                        }
                        Err(e) => Err(e.to_string()),
                    }
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                wb.ext_busy_msg = None;
                match outcome {
                    Ok(()) => {
                        wb.extensions = discover_extensions(&wb.theme.name);
                        if action == "update" {
                            updates.lock().unwrap().insert(id.clone(), None);
                        }
                        if action == "uninstall" && wb.selected_ext_id.as_deref() == Some(id.as_str()) {
                            wb.selected_ext_id = None;
                        }
                        wb.status_toast = Some(match action {
                            "install" => format!("Installed {id}"),
                            "update" => format!("Updated {id}"),
                            _ => format!("Uninstalled {id}"),
                        });
                    }
                    Err(err) => {
                        let short: String = err.chars().take(72).collect();
                        wb.status_toast = Some(format!("Failed to {action} {id}: {short}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_hover(&mut self) {
        self.hover_text = None;
        self.hover_pos = None;
        self.hover_word_key = None;
        self.hover_pending = None;
        self.hover_card_hovered = false;
        self.hover_scroll = 0;
        self.hover_clear_at = None;
    }

    fn active_create_dir(&self) -> Option<PathBuf> {
        self.selected_tree_path
            .as_ref()
            .map(|p| {
                if p.is_dir() {
                    p.clone()
                } else {
                    p.parent().map(Path::to_path_buf).unwrap_or_else(|| p.clone())
                }
            })
            .or_else(|| {
                self.editor
                    .as_ref()
                    .and_then(|e| e.path.as_ref())
                    .and_then(|p| p.parent())
                    .map(Path::to_path_buf)
            })
            .or_else(|| self.workspace.clone())
    }

    fn clear_explorer_inline_edit(&mut self) -> bool {
        let had = self.new_item_is_dir.is_some() || self.rename_target.is_some();
        self.new_item_is_dir = None;
        self.new_item_parent = None;
        self.new_item_name.clear();
        self.rename_target = None;
        self.rename_name.clear();
        had
    }

    /// Returns `(insert_before_tree_idx, depth)` where the inline New File / New Folder row should appear.
    /// Places the row directly next to the focused file when possible, otherwise at the top of `parent`.
    fn new_item_slot(&self) -> Option<(usize, usize)> {
        let parent = self.new_item_parent.as_ref()?;
        if let Some(sel) = &self.selected_tree_path
            && !sel.is_dir()
            && sel.parent() == Some(parent.as_path())
            && let Some(idx) = self.tree.iter().position(|e| &e.path == sel)
        {
            return Some((idx + 1, self.tree[idx].depth));
        }
        if self.workspace.as_deref() == Some(parent.as_path()) {
            return Some((0, 0));
        }
        if let Some(idx) = self.tree.iter().position(|e| &e.path == parent) {
            return Some((idx + 1, self.tree[idx].depth + 1));
        }
        Some((0, 0))
    }

    fn start_new_item(&mut self, parent: PathBuf, is_dir: bool) {
        let mut anc = Some(parent.as_path());
        while let Some(d) = anc {
            self.expanded_dirs.insert(d.to_path_buf());
            if self.workspace.as_deref() == Some(d) {
                break;
            }
            anc = d.parent();
        }
        self.new_item_parent = Some(parent);
        self.new_item_is_dir = Some(is_dir);
        self.new_item_name.clear();
        self.rename_target = None;
        self.rename_name.clear();
        self.context_menu = None;
        self.cursor_blink_on = true;
        self.cursor_blink_at = Instant::now();
        self.rebuild_tree();
        if let Some((slot_idx, _)) = self.new_item_slot() {
            let max_scroll = self.tree.len().saturating_sub(18);
            if slot_idx < self.tree_scroll || slot_idx >= self.tree_scroll + 18 {
                self.tree_scroll = slot_idx.saturating_sub(4).min(max_scroll);
            }
        }
    }

    fn start_rename(&mut self, path: PathBuf) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.rename_target = Some(path);
        self.rename_name = name;
        self.new_item_is_dir = None;
        self.new_item_parent = None;
        self.new_item_name.clear();
        self.context_menu = None;
        self.cursor_blink_on = true;
        self.cursor_blink_at = Instant::now();
    }

    fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(old_path) = self.rename_target.take() else { return };
        let new_name = std::mem::take(&mut self.rename_name).trim().to_owned();
        if new_name.is_empty() || new_name.contains('/') || new_name.contains('\\') || new_name == "." || new_name == ".." {
            self.status_toast = Some("Invalid name".into());
            return;
        }
        let Some(parent) = old_path.parent() else { return };
        let new_path = parent.join(&new_name);
        if new_path == old_path {
            return;
        }
        if new_path.exists() {
            self.status_toast = Some(format!("Already exists: {new_name}"));
            return;
        }
        match std::fs::rename(&old_path, &new_path) {
            Ok(()) => {
                // Keep expanded_dirs consistent for renamed directories.
                let updated_dirs: HashSet<PathBuf> = self
                    .expanded_dirs
                    .iter()
                    .map(|p| {
                        if let Ok(rel) = p.strip_prefix(&old_path) {
                            new_path.join(rel)
                        } else {
                            p.clone()
                        }
                    })
                    .collect();
                self.expanded_dirs = updated_dirs;
                if let Some(buf) = &mut self.editor
                    && let Some(cur) = buf.path.clone()
                    && let Ok(rel) = cur.strip_prefix(&old_path)
                {
                    buf.path = Some(if rel.as_os_str().is_empty() { new_path.clone() } else { new_path.join(rel) });
                }
                self.selected_tree_path = Some(new_path);
                self.status_toast = Some(format!("Renamed to {new_name}"));
                self.rebuild_tree();
                if let Some(root) = self.workspace.clone() {
                    self.refresh_git_async(root, cx);
                }
            }
            Err(err) => {
                self.status_toast = Some(format!("Rename failed: {err}"));
            }
        }
    }

    fn delete_path(&mut self, path: &Path, permanent: bool, cx: &mut Context<Self>) {
        if let Err(msg) = crate::security::is_safe_delete_path(path, self.workspace.as_deref()) {
            self.status_toast = Some(msg);
            return;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let trashed = if !permanent {
            crate::platform::trash_path(path)
        } else {
            false
        };
        let result = if trashed {
            Ok("Moved to Trash")
        } else {
            // Never recurse into a symlinked directory (`SEC-005`).
            let rm = if !crate::security::is_symlink(path) && path.is_dir() {
                std::fs::remove_dir_all(path)
            } else {
                std::fs::remove_file(path)
            };
            match rm {
                Ok(()) => Ok("Deleted"),
                Err(e) => Err(format!("Delete failed: {e}")),
            }
        };
        match result {
            Ok(msg) => {
                if self.editor.as_ref().and_then(|e| e.path.as_ref()).is_some_and(|p| p.starts_with(path)) {
                    self.editor = None;
                }
                self.expanded_dirs.retain(|p| !p.starts_with(path));
                if self.selected_tree_path.as_ref().is_some_and(|p| p.starts_with(path)) {
                    self.selected_tree_path = None;
                }
                if self.file_clipboard.as_ref().is_some_and(|c| c.path.starts_with(path)) {
                    self.file_clipboard = None;
                }
                self.status_toast = Some(format!("{msg}: {name}"));
                self.rebuild_tree();
                if let Some(root) = self.workspace.clone() {
                    self.refresh_git_async(root, cx);
                }
            }
            Err(err) => self.status_toast = Some(err),
        }
    }

    fn paste_into(&mut self, dest_dir: &Path, cx: &mut Context<Self>) {
        let Some(clip) = self.file_clipboard.clone() else { return };
        if !clip.path.exists() {
            self.status_toast = Some("Clipboard item no longer exists".into());
            self.file_clipboard = None;
            return;
        }
        let is_dir = clip.path.is_dir();
        if is_dir && dest_dir.starts_with(&clip.path) {
            self.status_toast = Some("Cannot paste folder into itself".into());
            return;
        }
        let orig_name = clip.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let target = if clip.is_cut {
            let candidate = dest_dir.join(&orig_name);
            if candidate == clip.path {
                self.file_clipboard = None;
                return;
            }
            if candidate.exists() {
                self.status_toast = Some(format!("Already exists: {orig_name}"));
                return;
            }
            candidate
        } else {
            increment_file_name(dest_dir, &orig_name, is_dir)
        };
        let res = if clip.is_cut {
            std::fs::rename(&clip.path, &target).or_else(|_| {
                let r = if is_dir { copy_dir_all(&clip.path, &target) } else { std::fs::copy(&clip.path, &target).map(|_| ()) };
                if r.is_ok() {
                    let _ = if is_dir { std::fs::remove_dir_all(&clip.path) } else { std::fs::remove_file(&clip.path) };
                }
                r
            })
        } else if is_dir {
            copy_dir_all(&clip.path, &target)
        } else {
            std::fs::copy(&clip.path, &target).map(|_| ())
        };
        match res {
            Ok(()) => {
                if clip.is_cut {
                    if let Some(buf) = &mut self.editor
                        && let Some(cur) = buf.path.clone()
                        && let Ok(rel) = cur.strip_prefix(&clip.path)
                    {
                        buf.path = Some(if rel.as_os_str().is_empty() { target.clone() } else { target.join(rel) });
                    }
                    self.file_clipboard = None;
                }
                self.expanded_dirs.insert(dest_dir.to_path_buf());
                self.selected_tree_path = Some(target.clone());
                self.status_toast = Some(format!(
                    "{} {}",
                    if clip.is_cut { "Moved" } else { "Copied" },
                    target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                ));
                self.rebuild_tree();
                if let Some(root) = self.workspace.clone() {
                    self.refresh_git_async(root, cx);
                }
            }
            Err(err) => self.status_toast = Some(format!("Paste failed: {err}")),
        }
    }

    fn terminal_dir_for_active(&self) -> PathBuf {
        if let Some(raw) = self.editor.as_ref().and_then(|e| e.path.as_ref()) {
            let abs = absolute_path(raw);
            if let Some(root) = find_cargo_package_root(&abs).or_else(|| find_cargo_root(&abs)) {
                return root;
            }
            if let Some(parent) = abs.parent().filter(|p| !p.as_os_str().is_empty()) {
                return parent.to_path_buf();
            }
        }
        self.workspace.clone().unwrap_or_else(crate::platform::home_dir)
    }

    fn sync_terminal_cwd_for_active(&mut self) {
        let target = self.terminal_dir_for_active();
        if self.terminal_cwd.as_deref() == Some(target.as_path()) {
            return;
        }
        self.terminal_cwd = Some(target.clone());
        if let Some(pty) = &self.pty_term
            && pty.is_alive()
        {
            pty.cd_to(&target);
        }
    }

    fn ensure_pty_terminal(&mut self) {
        if self.pty_term.as_ref().is_some_and(PtyTerminal::is_alive) {
            return;
        }
        let cwd = self.terminal_cwd.clone().unwrap_or_else(|| self.terminal_dir_for_active());
        self.terminal_cwd = Some(cwd.clone());
        let (rows, cols) = self.pty_size;
        if let Ok(pty) = PtyTerminal::spawn(&cwd, rows, cols) {
            self.pty_term = Some(pty);
            self.terminal_scroll = 0;
        }
    }

    fn open_in_integrated_terminal(&mut self, path: &Path, is_dir: bool) {
        let dir = if is_dir {
            path.to_path_buf()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_else(|| self.current_cwd())
        };
        let abs = std::fs::canonicalize(&dir).unwrap_or(dir);
        self.terminal_cwd = Some(abs.clone());
        self.bottom_open = true;
        self.bottom_tab = BottomTab::Terminal;
        self.terminal_focused = true;
        if let Some(buf) = &mut self.editor {
            buf.find_focused = false;
        }
        if let Some(pty) = &self.pty_term
            && pty.is_alive()
        {
            pty.cd_to(&abs);
        } else {
            self.ensure_pty_terminal();
            if self.pty_term.is_none() {
                self.terminal_lines.lock().unwrap().push(format!("cd {}", abs.display()));
            }
        }
    }

    fn toggle_terminal_panel(&mut self) {
        if self.bottom_open && self.bottom_tab == BottomTab::Terminal {
            self.bottom_open = false;
            self.terminal_focused = false;
        } else {
            self.bottom_open = true;
            self.bottom_tab = BottomTab::Terminal;
            self.terminal_focused = true;
            if let Some(buf) = &mut self.editor {
                buf.find_focused = false;
            }
            self.ensure_pty_terminal();
        }
    }

    fn open_external_kitty(&mut self) {
        let cwd = self.terminal_dir_for_active();
        match launch_terminal(self.config.terminal.as_deref(), &cwd, None) {
            Ok(term) => self.status_toast = Some(format!("Launched {term}")),
            Err(err) => self.status_toast = Some(format!("Terminal error: {err}")),
        }
    }

    fn stop_running_process(&self) {
        *self.run_gen.lock().unwrap() += 1;
        *self.run_stdin.lock().unwrap() = None;
        if let Some(pgid) = self.run_pgid.lock().unwrap().take() {
            crate::platform::kill_process_tree(pgid);
        }
        *self.run_running.lock().unwrap() = false;
    }

    fn run_in_panel(&mut self, cmd: String, target_tab: BottomTab) {
        self.run_in_panel_cwd(cmd, target_tab, None);
    }

    fn run_in_panel_cwd(&mut self, cmd: String, target_tab: BottomTab, cwd_override: Option<PathBuf>) {
        match target_tab {
            BottomTab::Terminal => self.terminal_scroll = 0,
            BottomTab::Output => self.output_scroll = 0,
            _ => {}
        }
        let mut cwd = cwd_override.unwrap_or_else(|| match target_tab {
            BottomTab::Terminal => self.terminal_cwd.clone().unwrap_or_else(|| self.current_cwd()),
            _ => self.current_cwd(),
        });
        // Handle `cd <path>` instantaneously without spawning a subshell!
        if target_tab == BottomTab::Terminal
            && let Some(arg) = cmd.trim().strip_prefix("cd")
            && (arg.is_empty() || arg.starts_with(' '))
        {
            let target = arg.trim();
            let next = if target.is_empty() || target == "~" {
                crate::platform::home_dir()
            } else if let Some(rest) = target.strip_prefix("~/") {
                crate::platform::home_dir().join(rest)
            } else {
                let p = PathBuf::from(target);
                if p.is_absolute() { p } else { cwd.join(p) }
            };
            if next.is_dir() {
                cwd = std::fs::canonicalize(&next).unwrap_or(next);
                self.terminal_cwd = Some(cwd.clone());
                self.terminal_lines.lock().unwrap().push(format!("{} {}", cwd.display(), ""));
            } else {
                self.terminal_lines.lock().unwrap().push(format!("cd: no such directory: {target}"));
            }
            return;
        }
        // Kill any previous running process group cleanly so a new program always runs immediately!
        if *self.run_running.lock().unwrap() {
            self.stop_running_process();
        }
        let my_gen = {
            let mut g = self.run_gen.lock().unwrap();
            *g += 1;
            *g
        };
        let gen_slot = self.run_gen.clone();
        let pgid_slot = self.run_pgid.clone();
        let lines = match target_tab {
            BottomTab::Terminal => self.terminal_lines.clone(),
            _ => self.output_lines.clone(),
        };
        let running = self.run_running.clone();
        let stdin_slot = self.run_stdin.clone();
        self.bottom_open = true;
        self.bottom_tab = target_tab;
        if target_tab == BottomTab::Output {
            lines.lock().unwrap().clear();
            self.output_input.clear();
            self.output_cursor = 0;
            self.output_focused = true;
            self.terminal_focused = false;
            if let Some(buf) = &mut self.editor {
                buf.find_focused = false;
            }
        }
        *running.lock().unwrap() = true;
        let header = if target_tab == BottomTab::Output {
            format!("[{}] › {cmd}", display_short_path(&cwd))
        } else {
            format!("› {cmd}")
        };
        lines.lock().unwrap().push(header);

        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let result = crate::platform::shell_command(&cmd, &cwd).spawn();
            match result {
                Ok(mut child) => {
                    let is_current = || *gen_slot.lock().unwrap() == my_gen;
                    if is_current() {
                        *pgid_slot.lock().unwrap() = Some(child.id());
                        *stdin_slot.lock().unwrap() = child.stdin.take();
                    } else {
                        crate::platform::kill_process_tree(child.id());
                        let _ = child.wait();
                        return;
                    }
                    let out_lines = lines.clone();
                    let out_gen = gen_slot.clone();
                    let stdout_handle = child.stdout.take().map(|mut stdout| {
                        std::thread::spawn(move || {
                            // Stream chunks so prompts without trailing `\n` (e.g. `print!`) appear immediately!
                            let mut buf_bytes = [0u8; 1024];
                            let mut partial = String::new();
                            while let Ok(n) = stdout.read(&mut buf_bytes) {
                                if n == 0 || *out_gen.lock().unwrap() != my_gen {
                                    break;
                                }
                                let chunk = String::from_utf8_lossy(&buf_bytes[..n]);
                                let mut out = out_lines.lock().unwrap();
                                for ch in chunk.chars() {
                                    if ch == '\r' {
                                        continue;
                                    }
                                    if ch == '\n' {
                                        if !partial.is_empty() {
                                            if let Some(last) = out.last_mut() {
                                                last.clear();
                                                last.push_str(&partial);
                                            }
                                            partial.clear();
                                        }
                                        out.push(String::new());
                                    } else {
                                        if partial.is_empty() {
                                            out.push(String::new());
                                        }
                                        partial.push(ch);
                                        if let Some(last) = out.last_mut() {
                                            last.clear();
                                            last.push_str(&partial);
                                        }
                                    }
                                }
                                if out.len() > 400 {
                                    let drain = out.len() - 400;
                                    out.drain(0..drain);
                                }
                            }
                        })
                    });
                    let err_lines = lines.clone();
                    let err_gen = gen_slot.clone();
                    let stderr_handle = child.stderr.take().map(|stderr| {
                        std::thread::spawn(move || {
                            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                                if *err_gen.lock().unwrap() != my_gen {
                                    break;
                                }
                                let mut buf = err_lines.lock().unwrap();
                                buf.push(line);
                                if buf.len() > 400 {
                                    let drain = buf.len() - 400;
                                    buf.drain(0..drain);
                                }
                            }
                        })
                    });
                    let status = child.wait();
                    if let Some(h) = stdout_handle {
                        let _ = h.join();
                    }
                    if let Some(h) = stderr_handle {
                        let _ = h.join();
                    }
                    if !is_current() {
                        return;
                    }
                    *pgid_slot.lock().unwrap() = None;
                    *stdin_slot.lock().unwrap() = None;
                    let ms = started.elapsed().as_millis();
                    if target_tab == BottomTab::Output || !status.as_ref().is_ok_and(|s| s.success()) {
                        let summary = match status {
                            Ok(s) if s.success() => format!("Finished in {ms}ms"),
                            Ok(s) => format!("Exited {} ({ms}ms)", s.code().unwrap_or(-1)),
                            Err(e) => format!("Error: {e}"),
                        };
                        lines.lock().unwrap().push(summary);
                    }
                }
                Err(e) => {
                    if *gen_slot.lock().unwrap() != my_gen {
                        return;
                    }
                    *pgid_slot.lock().unwrap() = None;
                    *stdin_slot.lock().unwrap() = None;
                    lines.lock().unwrap().push(format!("Failed to start: {e}"));
                }
            }
            if *gen_slot.lock().unwrap() == my_gen {
                *running.lock().unwrap() = false;
            }
        });
    }

    fn active_cargo_dir(&self) -> Option<PathBuf> {
        if let Some(path) = self.editor.as_ref().and_then(|b| b.path.as_ref()) {
            let abs = absolute_path(path);
            if let Some(dir) = find_cargo_package_root(&abs).or_else(|| find_cargo_root(&abs)) {
                return Some(dir);
            }
        }
        self.workspace.clone()
    }

    fn default_run_target(&self) -> RunTarget {
        if self.config.run_in_terminal { RunTarget::Terminal } else { RunTarget::Output }
    }

    fn toggle_run_target(&mut self) {
        self.config.run_in_terminal = !self.config.run_in_terminal;
        self.config.save();
        self.status_toast = Some(
            if self.config.run_in_terminal {
                "Run Target: Terminal (F5)"
            } else {
                "Run Target: Output (F5)"
            }
            .into(),
        );
    }

    fn run_active_rust(&mut self) {
        self.run_active_rust_in(self.default_run_target());
    }

    fn run_active_rust_in(&mut self, target: RunTarget) {
        let Some(buf) = &mut self.editor else {
            self.status_toast = Some("Open a Rust file before running".into());
            return;
        };
        if buf.dirty
            && let Err(err) = buf.save()
        {
            self.status_toast = Some(format!("Save failed: {err}"));
            return;
        }
        let Some(raw_path) = buf.path.clone() else {
            self.status_toast = Some("Save file before running".into());
            return;
        };
        let path = absolute_path(&raw_path);
        let has_main = !buf.main_lines.is_empty();
        let (cmd, cwd) = match run_command_for_file(&path, has_main) {
            Ok(pair) => pair,
            Err(msg) => {
                self.status_toast = Some(msg);
                return;
            }
        };
        match target {
            RunTarget::Output => self.run_in_panel_cwd(cmd, BottomTab::Output, Some(cwd)),
            RunTarget::Terminal => self.run_cmd_in_terminal(cmd, cwd),
        }
    }

    fn run_cmd_in_terminal(&mut self, cmd: String, cwd: PathBuf) {
        let had_live_pty = self.pty_term.as_ref().is_some_and(PtyTerminal::is_alive);
        let need_cd = had_live_pty && self.terminal_cwd.as_deref() != Some(cwd.as_path());
        self.terminal_cwd = Some(cwd.clone());
        self.bottom_open = true;
        self.bottom_tab = BottomTab::Terminal;
        self.terminal_focused = true;
        self.output_focused = false;
        self.terminal_scroll = 0;
        if let Some(buf) = &mut self.editor {
            buf.find_focused = false;
        }
        self.ensure_pty_terminal();
        if let Some(pty) = &self.pty_term
            && pty.is_alive()
        {
            let line = if need_cd {
                format!("cd {} && {cmd}\r", sh_quote(&cwd.to_string_lossy()))
            } else {
                format!("{cmd}\r")
            };
            pty.write_bytes(line.as_bytes());
        } else {
            // Windows / non-PTY fallback.
            self.run_in_panel_cwd(cmd, BottomTab::Terminal, Some(cwd));
        }
    }

    fn notify_lsp_change(&mut self) {
        if let Some(buf) = &self.editor
            && let Some(path) = &buf.path
        {
            if buf.is_rust()
                && let Some(client) = &self.lsp
            {
                client.did_change(path, &buf.text());
                // Debounce inlay hints & semantic tokens so rapid typing never floods rust-analyzer with -32801 cancels.
                self.hints_refresh_at = Some(Instant::now());
            } else if buf.is_toml()
                && let Some(client) = &self.taplo_lsp
            {
                client.did_change(path, &buf.text());
            }
        }
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let ctrl = ks.modifiers.control;
        let shift = ks.modifiers.shift;
        let key = ks.key.as_str();

        // 1. Global shortcuts (always work).
        if ctrl && shift && key.eq_ignore_ascii_case("p") {
            self.clear_hover();
            self.overlay = OverlayMode::CommandPalette;
            self.overlay_query.clear();
            self.overlay_index = 0;
            self.overlay_scroll = 0;
            self.overlay_hovered = None;
            self.cursor_blink_on = true;
            self.cursor_blink_at = Instant::now();
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("p") {
            self.clear_hover();
            self.overlay = OverlayMode::QuickOpen;
            self.overlay_query.clear();
            self.overlay_index = 0;
            self.overlay_scroll = 0;
            self.overlay_hovered = None;
            self.cursor_blink_on = true;
            self.cursor_blink_at = Instant::now();
            cx.notify();
            return;
        }
        if ctrl && shift && key.eq_ignore_ascii_case("x") {
            self.config.sidebar_visible = true;
            self.sidebar_tab = if self.sidebar_tab == SidebarTab::Extensions { SidebarTab::Explorer } else { SidebarTab::Extensions };
            self.ext_search_focused = self.sidebar_tab == SidebarTab::Extensions;
            self.overlay = OverlayMode::None;
            cx.notify();
            return;
        }
        if ctrl && shift && key.eq_ignore_ascii_case("e") {
            self.config.sidebar_visible = true;
            self.sidebar_tab = SidebarTab::Explorer;
            self.ext_search_focused = false;
            self.overlay = OverlayMode::None;
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("b") {
            self.config.sidebar_visible = !self.config.sidebar_visible;
            self.config.save();
            cx.notify();
            return;
        }
        if ctrl && (key == "=" || key == "+") {
            self.zoom_by(1.0);
            cx.notify();
            return;
        }
        if ctrl && (key == "-" || key == "_") {
            self.zoom_by(-1.0);
            cx.notify();
            return;
        }
        if ctrl && key == "0" {
            self.zoom_reset();
            cx.notify();
            return;
        }
        if key == "f5" {
            if shift {
                self.run_active_rust_in(RunTarget::Output);
            } else {
                self.run_active_rust();
            }
            cx.notify();
            return;
        }
        if ctrl && (key == "`" || key == "~" || key.eq_ignore_ascii_case("j")) {
            self.toggle_terminal_panel();
            cx.notify();
            return;
        }
        if ctrl && key == "," {
            self.overlay = OverlayMode::CommandPalette;
            self.overlay_query = "Toggle".into();
            self.overlay_index = 0;
            self.overlay_scroll = 0;
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("s") {
            self.last_edit_at = None;
            if self.try_save_editor(cx) {
                self.status_toast = Some("Saved".into());
            }
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("f") {
            if let Some(buf) = &mut self.editor {
                buf.open_find();
                self.overlay = OverlayMode::None;
                self.terminal_focused = false;
                self.ext_search_focused = false;
                self.context_menu = None;
            }
            cx.notify();
            return;
        }
        if key == "f3"
            && let Some(buf) = &mut self.editor
            && buf.find_open
        {
            if shift {
                buf.find_prev();
            } else {
                buf.find_next();
            }
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("o") {
            self.pick_with_dialog(false, cx);
            cx.notify();
            return;
        }
        if ctrl && shift && key.eq_ignore_ascii_case("o") {
            self.pick_with_dialog(true, cx);
            cx.notify();
            return;
        }

        // 2. Overlay input (strictly blocks editor input!).
        if self.overlay != OverlayMode::None {
            let vis_rows = 10usize;
            match key {
                "escape" => {
                    self.overlay = OverlayMode::None;
                    self.overlay_hovered = None;
                }
                "backspace" => {
                    self.overlay_query.pop();
                    self.overlay_index = 0;
                    self.overlay_scroll = 0;
                    self.overlay_hovered = None;
                }
                "down" => {
                    let count = self.overlay_item_count();
                    if count > 0 {
                        self.overlay_index = (self.overlay_index + 1).min(count - 1);
                        if self.overlay_index >= self.overlay_scroll + vis_rows {
                            self.overlay_scroll = self.overlay_index.saturating_sub(vis_rows - 1);
                        }
                    }
                }
                "up" => {
                    self.overlay_index = self.overlay_index.saturating_sub(1);
                    if self.overlay_index < self.overlay_scroll {
                        self.overlay_scroll = self.overlay_index;
                    }
                }
                "enter" => {
                    self.execute_overlay_selection(cx);
                }
                _ if !ctrl && let Some(ch) = &ks.key_char => {
                    if self.overlay == OverlayMode::QuickOpen && self.overlay_query.is_empty() && ch == ">" {
                        self.overlay = OverlayMode::CommandPalette;
                        self.overlay_query.clear();
                    } else {
                        self.overlay_query.push_str(ch);
                    }
                    self.overlay_index = 0;
                    self.overlay_scroll = 0;
                    self.overlay_hovered = None;
                }
                _ => {}
            }
            self.cursor_blink_on = true;
            self.cursor_blink_at = Instant::now();
            cx.notify();
            return;
        }

        // Reset cursor blink so the caret stays solid while actively typing or moving.
        self.cursor_blink_on = true;
        self.cursor_blink_at = Instant::now();

        // 2a. Dismiss Explorer / Editor context menu on Escape.
        if (self.context_menu.is_some() || self.editor_ctx_menu.is_some()) && key == "escape" {
            self.context_menu = None;
            self.editor_ctx_menu = None;
            cx.notify();
            return;
        }

        // 2b. Sidebar inline New File / New Folder input.
        if let Some(is_dir) = self.new_item_is_dir {
            match key {
                "escape" => {
                    self.new_item_is_dir = None;
                    self.new_item_parent = None;
                    self.new_item_name.clear();
                }
                "backspace" => {
                    self.new_item_name.pop();
                }
                "enter" => {
                    let name = self.new_item_name.trim().to_owned();
                    let parent = self.new_item_parent.take().or_else(|| self.workspace.clone());
                    self.new_item_is_dir = None;
                    self.new_item_name.clear();
                    if !name.is_empty()
                        && let Some(base) = parent
                    {
                        let target = base.join(name);
                        if is_dir {
                            let _ = std::fs::create_dir_all(&target);
                            self.expanded_dirs.insert(base);
                            self.expanded_dirs.insert(target.clone());
                        } else {
                            if let Some(p) = target.parent() {
                                let _ = std::fs::create_dir_all(p);
                            }
                            if !target.exists() {
                                let _ = std::fs::write(&target, "");
                            }
                            self.expanded_dirs.insert(base);
                            self.open_file(target.clone(), cx);
                        }
                        self.selected_tree_path = Some(target);
                        self.rebuild_tree();
                        if let Some(root) = self.workspace.clone() {
                            self.refresh_git_async(root, cx);
                        }
                    }
                }
                _ if !ctrl && let Some(ch) = &ks.key_char => {
                    self.new_item_name.push_str(ch);
                }
                _ => {}
            }
            cx.notify();
            return;
        }

        // 2b-ii. Sidebar inline Rename input.
        if self.rename_target.is_some() {
            match key {
                "escape" => {
                    self.rename_target = None;
                    self.rename_name.clear();
                }
                "backspace" => {
                    self.rename_name.pop();
                }
                "enter" => {
                    self.commit_rename(cx);
                }
                _ if !ctrl && let Some(ch) = &ks.key_char => {
                    self.rename_name.push_str(ch);
                }
                _ => {}
            }
            cx.notify();
            return;
        }

        // 2c. Extensions sidebar search input.
        if self.config.sidebar_visible && self.sidebar_tab == SidebarTab::Extensions && self.ext_search_focused {
            match key {
                "escape" => {
                    self.ext_search_focused = false;
                }
                "backspace" => {
                    self.ext_query.pop();
                    self.ext_scroll = 0;
                }
                "enter" => {
                    let q = self.ext_query.trim().to_owned();
                    if q.contains('.') && !q.contains(' ') && !self.extensions.iter().any(|e| e.id.eq_ignore_ascii_case(&q)) {
                        self.run_extension_cli("install", q, cx);
                    }
                }
                _ if !ctrl && let Some(ch) = &ks.key_char => {
                    self.ext_query.push_str(ch);
                    self.ext_scroll = 0;
                }
                _ => {}
            }
            cx.notify();
            return;
        }

        // 3. Isolated Finder input — NEVER leaks keystrokes into the code buffer!
        if self.editor.as_ref().is_some_and(|e| e.find_focused) {
            if let Some(buf) = &mut self.editor {
                match key {
                    "escape" => buf.close_find(),
                    "backspace" if ctrl => buf.find_clear_word(),
                    "backspace" => buf.find_backspace(),
                    "delete" => buf.find_delete_forward(),
                    "left" => buf.find_move_cursor(-1),
                    "right" => buf.find_move_cursor(1),
                    "home" => buf.find_home(),
                    "end" => buf.find_end(),
                    "enter" if shift => buf.find_prev(),
                    "enter" => buf.find_next(),
                    _ if ctrl && key.eq_ignore_ascii_case("a") => buf.find_select_all(),
                    _ if !ctrl && let Some(ch) = &ks.key_char => buf.find_insert_char(ch),
                    _ => {}
                }
            }
            cx.notify();
            return;
        }

        // 3b. Integrated terminal input — live PTY (`zsh`) on Unix, line fallback on Windows.
        if self.bottom_open && self.bottom_tab == BottomTab::Terminal && self.terminal_focused {
            if let Some(pty) = &self.pty_term {
                if !pty.is_alive() {
                    if key == "enter" {
                        self.pty_term = None;
                        self.ensure_pty_terminal();
                        cx.notify();
                    }
                    return;
                }
                self.terminal_scroll = 0;
                if ctrl && shift && key.eq_ignore_ascii_case("l") {
                    pty.clear();
                    cx.notify();
                    return;
                }
                if key == "escape" && !ctrl && !shift {
                    pty.write_bytes(b"\x1b");
                } else if ctrl && key == "backspace" {
                    pty.write_bytes(b"\x17");
                } else if ctrl && key.eq_ignore_ascii_case("l") {
                    pty.clear();
                } else if ctrl && key.len() == 1 {
                    let b = key.as_bytes()[0].to_ascii_lowercase();
                    if b.is_ascii_lowercase() {
                        pty.write_bytes(&[b - b'a' + 1]);
                    }
                } else {
                    match key {
                        "enter" => pty.write_bytes(b"\r"),
                        "backspace" => pty.write_bytes(b"\x7f"),
                        "tab" if shift => pty.write_bytes(b"\x1b[Z"),
                        "tab" => pty.write_bytes(b"\t"),
                        "up" => pty.write_bytes(b"\x1b[A"),
                        "down" => pty.write_bytes(b"\x1b[B"),
                        "right" => pty.write_bytes(b"\x1b[C"),
                        "left" => pty.write_bytes(b"\x1b[D"),
                        "home" => pty.write_bytes(b"\x1b[H"),
                        "end" => pty.write_bytes(b"\x1b[F"),
                        "delete" => pty.write_bytes(b"\x1b[3~"),
                        "pageup" => pty.write_bytes(b"\x1b[5~"),
                        "pagedown" => pty.write_bytes(b"\x1b[6~"),
                        _ if !ctrl && let Some(ch) = &ks.key_char => pty.write_bytes(ch.as_bytes()),
                        _ => {}
                    }
                }
                cx.notify();
                return;
            }
            let prev_boundary = |s: &str, idx: usize| -> usize {
                let mut i = idx.saturating_sub(1);
                while i > 0 && !s.is_char_boundary(i) {
                    i -= 1;
                }
                i
            };
            let next_boundary = |s: &str, idx: usize| -> usize {
                let mut i = (idx + 1).min(s.len());
                while i < s.len() && !s.is_char_boundary(i) {
                    i += 1;
                }
                i
            };
            match key {
                "escape" => self.terminal_focused = false,
                "left" => {
                    self.terminal_cursor = prev_boundary(&self.terminal_input, self.terminal_cursor.min(self.terminal_input.len()));
                }
                "right" => {
                    self.terminal_cursor = next_boundary(&self.terminal_input, self.terminal_cursor.min(self.terminal_input.len()));
                }
                "home" => self.terminal_cursor = 0,
                "end" => self.terminal_cursor = self.terminal_input.len(),
                "up" => {
                    if !self.terminal_history.is_empty() {
                        let next_idx = match self.terminal_hist_idx {
                            None => self.terminal_history.len() - 1,
                            Some(i) => i.saturating_sub(1),
                        };
                        self.terminal_hist_idx = Some(next_idx);
                        self.terminal_input = self.terminal_history[next_idx].clone();
                        self.terminal_cursor = self.terminal_input.len();
                    }
                }
                "down" => {
                    if let Some(i) = self.terminal_hist_idx {
                        if i + 1 < self.terminal_history.len() {
                            self.terminal_hist_idx = Some(i + 1);
                            self.terminal_input = self.terminal_history[i + 1].clone();
                        } else {
                            self.terminal_hist_idx = None;
                            self.terminal_input.clear();
                        }
                        self.terminal_cursor = self.terminal_input.len();
                    }
                }
                "backspace" if ctrl => {
                    let cur = self.terminal_cursor.min(self.terminal_input.len());
                    let mut start = cur;
                    while start > 0 && self.terminal_input[..start].ends_with(' ') {
                        start = prev_boundary(&self.terminal_input, start);
                    }
                    while start > 0 && !self.terminal_input[..start].ends_with(' ') {
                        start = prev_boundary(&self.terminal_input, start);
                    }
                    self.terminal_input.drain(start..cur);
                    self.terminal_cursor = start;
                }
                "backspace" => {
                    let cur = self.terminal_cursor.min(self.terminal_input.len());
                    if cur > 0 {
                        let prev = prev_boundary(&self.terminal_input, cur);
                        self.terminal_input.drain(prev..cur);
                        self.terminal_cursor = prev;
                    }
                }
                "delete" => {
                    let cur = self.terminal_cursor.min(self.terminal_input.len());
                    if cur < self.terminal_input.len() {
                        let next = next_boundary(&self.terminal_input, cur);
                        self.terminal_input.drain(cur..next);
                    }
                }
                _ if ctrl && key.eq_ignore_ascii_case("u") => {
                    self.terminal_input.clear();
                    self.terminal_cursor = 0;
                }
                _ if ctrl && key.eq_ignore_ascii_case("l") => {
                    self.terminal_lines.lock().unwrap().clear();
                    self.terminal_scroll = 0;
                }
                _ if ctrl && key.eq_ignore_ascii_case("a") => self.terminal_cursor = 0,
                _ if ctrl && key.eq_ignore_ascii_case("e") => self.terminal_cursor = self.terminal_input.len(),
                "enter" => {
                    let cmd = std::mem::take(&mut self.terminal_input);
                    self.terminal_cursor = 0;
                    self.terminal_hist_idx = None;
                    self.terminal_scroll = 0;
                    let trimmed = cmd.trim();
                    if !trimmed.is_empty() && self.terminal_history.last().map(String::as_str) != Some(trimmed) {
                        self.terminal_history.push(trimmed.to_owned());
                    }
                    if trimmed == "clear" {
                        self.terminal_lines.lock().unwrap().clear();
                    } else if !trimmed.is_empty() {
                        self.run_in_panel(trimmed.to_owned(), BottomTab::Terminal);
                    }
                }
                _ if !ctrl && let Some(ch) = &ks.key_char => {
                    let pos = self.terminal_cursor.min(self.terminal_input.len());
                    if self.terminal_input.is_char_boundary(pos) {
                        self.terminal_input.insert_str(pos, ch);
                        self.terminal_cursor = pos + ch.len();
                    }
                }
                _ => {}
            }
            cx.notify();
            return;
        }

        // 3c. Interactive stdin for running programs in the Output tab!
        if self.bottom_open
            && self.bottom_tab == BottomTab::Output
            && self.output_focused
            && *self.run_running.lock().unwrap()
        {
            let prev_boundary = |s: &str, idx: usize| -> usize {
                let mut i = idx.saturating_sub(1);
                while i > 0 && !s.is_char_boundary(i) {
                    i -= 1;
                }
                i
            };
            let next_boundary = |s: &str, idx: usize| -> usize {
                let mut i = (idx + 1).min(s.len());
                while i < s.len() && !s.is_char_boundary(i) {
                    i += 1;
                }
                i
            };
            match key {
                "escape" => self.output_focused = false,
                "left" => self.output_cursor = prev_boundary(&self.output_input, self.output_cursor.min(self.output_input.len())),
                "right" => self.output_cursor = next_boundary(&self.output_input, self.output_cursor.min(self.output_input.len())),
                "home" => self.output_cursor = 0,
                "end" => self.output_cursor = self.output_input.len(),
                "backspace" => {
                    let cur = self.output_cursor.min(self.output_input.len());
                    if cur > 0 {
                        let prev = prev_boundary(&self.output_input, cur);
                        self.output_input.drain(prev..cur);
                        self.output_cursor = prev;
                    }
                }
                "delete" => {
                    let cur = self.output_cursor.min(self.output_input.len());
                    if cur < self.output_input.len() {
                        let next = next_boundary(&self.output_input, cur);
                        self.output_input.drain(cur..next);
                    }
                }
                _ if ctrl && key.eq_ignore_ascii_case("u") => {
                    self.output_input.clear();
                    self.output_cursor = 0;
                }
                _ if ctrl && key.eq_ignore_ascii_case("d") => {
                    // Send EOF to running process stdin.
                    *self.run_stdin.lock().unwrap() = None;
                }
                "enter" => {
                    let line = std::mem::take(&mut self.output_input);
                    self.output_cursor = 0;
                    self.output_scroll = 0;
                    self.output_lines.lock().unwrap().push(format!("› {line}"));
                    if let Some(stdin) = self.run_stdin.lock().unwrap().as_mut() {
                        let _ = stdin.write_all(line.as_bytes());
                        let _ = stdin.write_all(b"\n");
                        let _ = stdin.flush();
                    }
                }
                _ if !ctrl && let Some(ch) = &ks.key_char => {
                    let pos = self.output_cursor.min(self.output_input.len());
                    if self.output_input.is_char_boundary(pos) {
                        self.output_input.insert_str(pos, ch);
                        self.output_cursor = pos + ch.len();
                    }
                }
                _ => {}
            }
            cx.notify();
            return;
        }

        if key == "f2"
            && let Some(target) = self.selected_tree_path.clone()
        {
            self.start_rename(target);
            cx.notify();
            return;
        }

        // 4. Editor shortcuts & typing.
        let Some(buf) = &mut self.editor else { return };
        if ctrl && key == " " {
            if let (Some(client), Some(p)) = (&self.lsp, &buf.path) {
                client.request_completion(p, buf.cursor_line, buf.cursor_col);
            }
            return;
        }
        if ctrl && key == "." {
            if let (Some(client), Some(p)) = (&self.lsp, &buf.path) {
                client.request_code_actions(p, buf.cursor_line, buf.cursor_col);
            }
            return;
        }
        if ctrl && (key.eq_ignore_ascii_case("y") || (shift && key.eq_ignore_ascii_case("z"))) {
            buf.redo();
            buf.clear_selection();
            self.notify_lsp_change();
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("z") {
            buf.undo();
            buf.clear_selection();
            self.notify_lsp_change();
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("a") {
            buf.select_all();
            self.completions.clear();
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("c") {
            let text = buf
                .selected_text()
                .unwrap_or_else(|| format!("{}\n", buf.lines[buf.cursor_line]));
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.status_toast = Some("Copied".into());
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("x") {
            let text = if let Some(sel) = buf.selected_text() {
                buf.delete_selection();
                sel
            } else {
                buf.snapshot_undo();
                let line = buf.lines.remove(buf.cursor_line);
                if buf.lines.is_empty() {
                    buf.lines.push(String::new());
                }
                buf.cursor_line = buf.cursor_line.min(buf.lines.len().saturating_sub(1));
                buf.cursor_col = 0;
                buf.dirty = true;
                buf.refresh_derived();
                format!("{line}\n")
            };
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.last_edit_at = Some(Instant::now());
            self.notify_lsp_change();
            self.status_toast = Some("Cut".into());
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("v") {
            if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                buf.insert_text(&clip);
                self.last_edit_at = Some(Instant::now());
                self.notify_lsp_change();
            }
            cx.notify();
            return;
        }
        if ctrl && !shift && key == "/" {
            buf.toggle_comment_selection();
            self.last_edit_at = Some(Instant::now());
            self.notify_lsp_change();
            cx.notify();
            return;
        }
        if ctrl && !shift && key.eq_ignore_ascii_case("d") {
            buf.duplicate_selection_or_line();
            self.last_edit_at = Some(Instant::now());
            self.notify_lsp_change();
            cx.notify();
            return;
        }
        if ctrl && !shift && key == "." {
            if let (Some(client), Some(p)) = (&self.lsp, &buf.path) {
                client.request_code_actions(p, buf.cursor_line, buf.cursor_col);
                self.code_actions_open = true;
                self.code_action_index = 0;
                cx.notify();
            }
            return;
        }
        if shift && ev.keystroke.modifiers.alt && key.eq_ignore_ascii_case("f") {
            let target = if buf.is_toml() { &self.taplo_lsp } else { &self.lsp };
            if let (Some(client), Some(p)) = (target, &buf.path) {
                client.request_formatting(p);
            }
            return;
        }
        if shift && key == "f12" {
            if let (Some(client), Some(p)) = (&self.lsp, &buf.path) {
                client.request_references(p, buf.cursor_line, buf.cursor_col);
            }
            return;
        }
        if key == "f12" {
            if let (Some(client), Some(p)) = (&self.lsp, &buf.path) {
                client.request_definition(p, buf.cursor_line, buf.cursor_col);
            }
            return;
        }
        if key == "escape" {
            self.hover_text = None;
            self.completions.clear();
            self.completion_index = 0;
            self.code_actions.clear();
            self.code_actions_open = false;
            if buf.find_open {
                buf.close_find();
            }
            cx.notify();
            return;
        }
        // Compute active completion matches for current word prefix (for Up/Down cycle, Tab accept, fade).
        let (pref_start, pref_owned) = {
            let line = &buf.lines[buf.cursor_line];
            let (s, p) = word_prefix_at(line, buf.cursor_col);
            (s, p.to_owned())
        };
        let active_comp_count = filtered_completion_indices(&self.completions, &pref_owned).len();
        let mut accepted_completion = false;
        let vis_comp = 12usize;
        if active_comp_count > 0 {
            if key == "down" {
                self.completion_navigated = true;
                self.completion_index = (self.completion_index + 1) % active_comp_count;
                if self.completion_index >= self.completion_scroll + vis_comp {
                    self.completion_scroll = self.completion_index + 1 - vis_comp;
                } else if self.completion_index < self.completion_scroll {
                    self.completion_scroll = self.completion_index;
                }
                cx.notify();
                return;
            }
            if key == "up" {
                self.completion_navigated = true;
                self.completion_index = (self.completion_index + active_comp_count - 1) % active_comp_count;
                if self.completion_index < self.completion_scroll {
                    self.completion_scroll = self.completion_index;
                } else if self.completion_index >= self.completion_scroll + vis_comp {
                    self.completion_scroll = self.completion_index + 1 - vis_comp;
                }
                cx.notify();
                return;
            }
            let at_word_end = buf.cursor_col == buf.lines[buf.cursor_line].len()
                || buf.lines[buf.cursor_line][buf.cursor_col..]
                    .chars()
                    .next()
                    .is_some_and(|c| !c.is_alphanumeric() && c != '_');
            if key == "tab"
                || (key == "enter" && self.completion_navigated)
                || (key == "right" && at_word_end && !pref_owned.is_empty())
            {
                let idxs = filtered_completion_indices(&self.completions, &pref_owned);
                if let Some(&ci) = idxs.get(self.completion_index.min(idxs.len() - 1)) {
                    let insert = self.completions[ci].insert_text.clone();
                    let line = &mut buf.lines[buf.cursor_line];
                    if pref_start <= buf.cursor_col && line.is_char_boundary(pref_start) && line.is_char_boundary(buf.cursor_col) {
                        buf.snapshot_undo();
                        let line = &mut buf.lines[buf.cursor_line];
                        line.replace_range(pref_start..buf.cursor_col, &insert);
                        buf.cursor_col = pref_start + insert.len();
                        buf.dirty = true;
                        buf.refresh_derived();
                        accepted_completion = true;
                    }
                }
            }
        }
        if accepted_completion {
            self.last_edit_at = Some(Instant::now());
            self.completions.clear();
            self.completion_index = 0;
            self.completion_scroll = 0;
            self.completion_navigated = false;
            self.hover_text = None;
            self.notify_lsp_change();
            cx.notify();
            return;
        }
        let mut edited = false;
        let mut typed_trigger = false;
        let mut moved_away = false;
        match key {
            "up" => {
                if shift {
                    if buf.sel_anchor.is_none() {
                        buf.sel_anchor = Some((buf.cursor_line, buf.cursor_col));
                    }
                    buf.move_cursor(-1, 0);
                } else {
                    buf.clear_selection();
                    buf.move_cursor(-1, 0);
                }
                moved_away = true;
            }
            "down" => {
                if shift {
                    if buf.sel_anchor.is_none() {
                        buf.sel_anchor = Some((buf.cursor_line, buf.cursor_col));
                    }
                    buf.move_cursor(1, 0);
                } else {
                    buf.clear_selection();
                    buf.move_cursor(1, 0);
                }
                moved_away = true;
            }
            "left" => {
                if shift {
                    if buf.sel_anchor.is_none() {
                        buf.sel_anchor = Some((buf.cursor_line, buf.cursor_col));
                    }
                    buf.move_cursor(0, -1);
                } else if let Some(((sl, sc), _)) = buf.selection_range() {
                    buf.cursor_line = sl;
                    buf.cursor_col = sc;
                    buf.clear_selection();
                } else {
                    buf.move_cursor(0, -1);
                }
                moved_away = true;
            }
            "right" => {
                if shift {
                    if buf.sel_anchor.is_none() {
                        buf.sel_anchor = Some((buf.cursor_line, buf.cursor_col));
                    }
                    buf.move_cursor(0, 1);
                } else if let Some((_, (el, ec))) = buf.selection_range() {
                    buf.cursor_line = el;
                    buf.cursor_col = ec;
                    buf.clear_selection();
                } else {
                    buf.move_cursor(0, 1);
                }
                moved_away = true;
            }
            "home" => {
                if shift {
                    if buf.sel_anchor.is_none() {
                        buf.sel_anchor = Some((buf.cursor_line, buf.cursor_col));
                    }
                } else {
                    buf.clear_selection();
                }
                buf.cursor_col = 0;
                moved_away = true;
            }
            "end" => {
                if shift {
                    if buf.sel_anchor.is_none() {
                        buf.sel_anchor = Some((buf.cursor_line, buf.cursor_col));
                    }
                } else {
                    buf.clear_selection();
                }
                buf.cursor_col = buf.lines[buf.cursor_line].len();
                moved_away = true;
            }
            "enter" => {
                buf.insert_newline_indented();
                edited = true;
            }
            "backspace" => {
                buf.backspace();
                edited = true;
            }
            "delete" => {
                buf.delete_forward();
                edited = true;
            }
            "tab" if shift => {
                buf.indent_selection(true);
                edited = true;
            }
            "tab" if buf.selection_range().is_some() => {
                buf.indent_selection(false);
                edited = true;
            }
            "tab" => {
                buf.insert_text("    ");
                edited = true;
            }
            _ if !ctrl && let Some(ch) = &ks.key_char => {
                typed_trigger = ch.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == ':');
                buf.insert_char_smart(ch);
                edited = true;
            }
            _ => {}
        }
        if moved_away {
            self.completions.clear();
            self.completion_index = 0;
        }
        if edited {
            self.last_edit_at = Some(Instant::now());
            self.hover_text = None;
            self.hover_pos = None;
            self.hover_word_key = None;
            self.hover_pending = None;
            self.hover_card_hovered = false;
            self.hover_scroll = 0;
            self.hover_clear_at = None;
            let comp_req = if buf.is_rust() {
                let (_, np) = word_prefix_at(&buf.lines[buf.cursor_line], buf.cursor_col);
                let still_matching = filtered_completion_indices(&self.completions, np);
                let exact_done = still_matching.len() == 1
                    && self.completions[still_matching[0]].insert_text.eq_ignore_ascii_case(np);
                if exact_done || (!typed_trigger && np.is_empty()) {
                    self.completions.clear();
                    self.completion_index = 0;
                    None
                } else if typed_trigger || !np.is_empty() {
                    if self.completion_index >= still_matching.len() {
                        self.completion_index = 0;
                    }
                    buf.path.clone().map(|p| (p, buf.cursor_line, buf.cursor_col))
                } else {
                    self.completions.clear();
                    self.completion_index = 0;
                    None
                }
            } else {
                self.completions.clear();
                self.completion_index = 0;
                None
            };
            self.notify_lsp_change();
            if let (Some(client), Some((p, line, col))) = (&self.lsp, comp_req) {
                client.request_completion(&p, line, col);
            }
        }
        cx.notify();
    }

    fn execute_overlay_selection(&mut self, cx: &mut Context<Self>) {
        match self.overlay {
            OverlayMode::QuickOpen => {
                let (file_q, line_no) = parse_quick_open_query(&self.overlay_query);
                if file_q.is_empty() && let Some(target_line) = line_no {
                    if let Some(buf) = &mut self.editor {
                        buf.cursor_line = target_line.saturating_sub(1).min(buf.lines.len().saturating_sub(1));
                        buf.cursor_col = 0;
                        buf.clamp_cursor();
                        buf.scroll_line = (buf.cursor_line as f32 - 6.0).max(0.0);
                    }
                    self.overlay = OverlayMode::None;
                    return;
                }
                let matches = self.filtered_quick_open_items();
                if let Some(item) = matches.get(self.overlay_index.min(matches.len().saturating_sub(1))) {
                    let path = item.path.clone();
                    self.open_file(path, cx);
                    if let Some(target_line) = line_no
                        && let Some(buf) = &mut self.editor
                    {
                        buf.cursor_line = target_line.saturating_sub(1).min(buf.lines.len().saturating_sub(1));
                        buf.cursor_col = 0;
                        buf.clamp_cursor();
                        buf.scroll_line = (buf.cursor_line as f32 - 6.0).max(0.0);
                    }
                } else {
                    self.overlay = OverlayMode::None;
                }
            }
            OverlayMode::CommandPalette => {
                let cmds = self.filtered_commands();
                if let Some(cmd) = cmds.get(self.overlay_index.min(cmds.len().saturating_sub(1))).cloned() {
                    self.overlay = OverlayMode::None;
                    self.config.push_recent_command(&cmd.action);
                    self.config.save();
                    self.run_palette_command(&cmd.action, cx);
                }
            }
            OverlayMode::None => {}
        }
    }

    fn run_palette_command(&mut self, action: &str, cx: &mut Context<Self>) {
        if let Some(name) = action.strip_prefix("theme:") {
            self.apply_theme(name);
            return;
        }
        match action {
            "new_file" => self.new_untitled(),
            "open_file" => self.pick_with_dialog(false, cx),
            "open_folder" => self.pick_with_dialog(true, cx),
            "terminal" => self.toggle_terminal_panel(),
            "terminal_external" => self.open_external_kitty(),
            "run_rust" => self.run_active_rust(),
            "run_rust_terminal" => self.run_active_rust_in(RunTarget::Terminal),
            "run_rust_output" => self.run_active_rust_in(RunTarget::Output),
            "toggle_run_target" => self.toggle_run_target(),
            "cargo_check" => {
                let cwd = self.active_cargo_dir();
                self.run_in_panel_cwd("cargo check".into(), BottomTab::Output, cwd);
            }
            "cargo_test" => {
                let cwd = self.active_cargo_dir();
                self.run_in_panel_cwd("cargo test".into(), BottomTab::Output, cwd);
            }
            "find" => {
                if let Some(buf) = &mut self.editor {
                    buf.open_find();
                }
            }
            "zoom_in" => self.zoom_by(1.0),
            "zoom_out" => self.zoom_by(-1.0),
            "zoom_reset" => self.zoom_reset(),
            "toggle_sidebar" => {
                self.config.sidebar_visible = !self.config.sidebar_visible;
                self.config.save();
            }
            "toggle_status_bar" => {
                self.config.status_bar_visible = !self.config.status_bar_visible;
                self.config.save();
                self.status_toast = Some(if self.config.status_bar_visible { "Status Bar: Shown" } else { "Status Bar: Hidden" }.into());
            }
            "toggle_multi_tab" => {
                self.config.multi_tab = !self.config.multi_tab;
                self.config.save();
                self.status_toast = Some(if self.config.multi_tab { "Tabs: Multiple" } else { "Tabs: Single" }.into());
            }
            "toggle_auto_save" => {
                self.config.auto_save = !self.config.auto_save;
                self.config.save();
                self.status_toast = Some(if self.config.auto_save { "Auto Save: On" } else { "Auto Save: Off" }.into());
            }
            "toggle_inlay_hints" => {
                self.config.inlay_hints = !self.config.inlay_hints;
                self.config.save();
                if self.config.inlay_hints
                    && let (Some(client), Some(buf)) = (&self.lsp, &self.editor)
                    && let Some(path) = &buf.path
                    && buf.is_rust()
                    && client.is_alive()
                {
                    client.request_inlay_hints(path, &buf.text());
                }
                self.status_toast = Some(if self.config.inlay_hints { "Inlay Hints: On" } else { "Inlay Hints: Off" }.into());
            }
            "ra_reload_workspace" => {
                if let Some(c) = &self.lsp {
                    c.request_reload_workspace();
                    self.status_toast = Some("Reloading rust-analyzer workspace…".into());
                }
            }
            "ra_flycheck" => {
                if let Some(c) = &self.lsp {
                    c.request_flycheck_run();
                    self.status_toast = Some("Running cargo check…".into());
                }
            }
            "toggle_sticky" => {
                self.config.sticky_scroll = !self.config.sticky_scroll;
                self.config.save();
            }
            "extensions" => {
                self.config.sidebar_visible = true;
                self.sidebar_tab = SidebarTab::Extensions;
                self.ext_search_focused = true;
                self.overlay = OverlayMode::None;
            }
            "hover" => {
                if let (Some(client), Some(buf)) = (&self.lsp, &self.editor)
                    && let Some(p) = &buf.path
                {
                    let (ws, we) = word_bounds_at(&buf.lines[buf.cursor_line], buf.cursor_col)
                        .unwrap_or((buf.cursor_col, buf.cursor_col));
                    self.hover_word_key = Some((buf.cursor_line, ws, we));
                    self.hover_pos = Some((buf.cursor_line, buf.cursor_col));
                    client.request_hover(p, buf.cursor_line, buf.cursor_col);
                }
            }
            "goto_def" => {
                if let (Some(client), Some(buf)) = (&self.lsp, &self.editor)
                    && let Some(p) = &buf.path
                {
                    client.request_definition(p, buf.cursor_line, buf.cursor_col);
                }
            }
            _ => {}
        }
    }

    fn overlay_item_count(&self) -> usize {
        match self.overlay {
            OverlayMode::CommandPalette => self.filtered_commands().len(),
            OverlayMode::QuickOpen => self.filtered_quick_open_items().len(),
            OverlayMode::None => 0,
        }
    }

    fn relative_parent_label(&self, path: &Path) -> String {
        let parent = path.parent().unwrap_or(path);
        if let Some(ws) = &self.workspace
            && let Ok(rel) = parent.strip_prefix(ws)
        {
            let s = rel.to_string_lossy();
            return if s.is_empty() { String::new() } else { s.into_owned() };
        }
        parent.to_string_lossy().into_owned()
    }

    fn filtered_quick_open_items(&self) -> Vec<QuickOpenItem> {
        let (raw_q, line_no) = parse_quick_open_query(&self.overlay_query);
        let q = raw_q.to_lowercase();
        if q.is_empty() && line_no.is_some() {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for p in &self.config.recent_files {
            if !p.is_file() {
                continue;
            }
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let rel_dir = self.relative_parent_label(p);
            let hay = format!("{name} {rel_dir}").to_lowercase();
            if q.is_empty() || hay.contains(&q) {
                seen.insert(p.clone());
                out.push(QuickOpenItem { path: p.clone(), name, rel_dir, is_recent: true });
            }
        }
        for e in &self.tree {
            if e.is_dir || seen.contains(&e.path) {
                continue;
            }
            let rel_dir = self.relative_parent_label(&e.path);
            let hay = format!("{} {rel_dir}", e.name).to_lowercase();
            if q.is_empty() || hay.contains(&q) {
                seen.insert(e.path.clone());
                out.push(QuickOpenItem { path: e.path.clone(), name: e.name.clone(), rel_dir, is_recent: false });
            }
        }
        out
    }

    fn filtered_commands(&self) -> Vec<PaletteCmd> {
        let mut all: Vec<(&str, &str, Vec<&str>)> = vec![
            ("File: New Untitled File", "new_file", vec![]),
            ("File: Open File…", "open_file", vec![]),
            ("File: Open Folder…", "open_folder", vec![]),
            ("Terminal: Toggle Integrated Terminal", "terminal", vec!["Ctrl", "`"]),
            ("Terminal: Open External Kitty Window", "terminal_external", vec![]),
            ("Rust: Run Active File / Cargo Run", "run_rust", vec!["F5"]),
            ("Rust: Run in Terminal", "run_rust_terminal", vec!["F5"]),
            ("Rust: Run in Output Panel", "run_rust_output", vec!["Shift", "F5"]),
            ("Run: Toggle Default Target (Terminal / Output)", "toggle_run_target", vec![]),
            ("Rust: Cargo Check", "cargo_check", vec![]),
            ("Rust: Cargo Test", "cargo_test", vec![]),
            ("rust-analyzer: Hover Documentation", "hover", vec![]),
            ("rust-analyzer: Go to Definition", "goto_def", vec![]),
            ("Editor: Find in File", "find", vec!["Ctrl", "F"]),
            ("View: Toggle Sidebar", "toggle_sidebar", vec!["Ctrl", "B"]),
            ("View: Toggle Status Bar", "toggle_status_bar", vec![]),
            ("View: Toggle Multiple Tabs", "toggle_multi_tab", vec![]),
            ("File: Toggle Auto Save", "toggle_auto_save", vec![]),
            ("Editor: Toggle Inlay Hints", "toggle_inlay_hints", vec![]),
            ("rust-analyzer: Reload Workspace", "ra_reload_workspace", vec![]),
            ("rust-analyzer: Run Cargo Check (Flycheck)", "ra_flycheck", vec![]),
            ("View: Toggle Sticky Scroll", "toggle_sticky", vec![]),
            ("View: Zoom In", "zoom_in", vec!["Ctrl", "Shift", "="]),
            ("View: Zoom Out", "zoom_out", vec!["Ctrl", "Shift", "-"]),
            ("View: Reset Zoom", "zoom_reset", vec!["Ctrl", "0"]),
            ("Extensions: Browse Themes & LSP", "extensions", vec!["Ctrl", "Shift", "X"]),
        ];
        let mut cmds: Vec<PaletteCmd> = Vec::new();
        for (label, action, keys) in all.drain(..) {
            cmds.push(PaletteCmd {
                label: label.to_owned(),
                action: action.to_owned(),
                keys: keys.into_iter().map(str::to_owned).collect(),
                is_recent: self.config.recent_commands.iter().any(|r| r == action),
            });
        }
        for name in ThemePalette::preset_names() {
            let action = format!("theme:{name}");
            let is_recent = self.config.recent_commands.iter().any(|r| r == &action);
            cmds.push(PaletteCmd {
                label: format!("Theme: {name}"),
                action,
                keys: Vec::new(),
                is_recent,
            });
        }
        let q = self.overlay_query.to_lowercase();
        let mut filtered: Vec<PaletteCmd> = cmds
            .into_iter()
            .filter(|c| q.is_empty() || c.label.to_lowercase().contains(&q))
            .collect();
        filtered.sort_by_key(|c| {
            self.config
                .recent_commands
                .iter()
                .position(|r| r == &c.action)
                .unwrap_or(usize::MAX)
        });
        filtered
    }

    fn token_color(&self, kind: TokenKind) -> Rgba {
        let t = &self.theme;
        match kind {
            TokenKind::Plain => t.fg,
            TokenKind::Keyword => t.syn_number, // Match rust-analyzer & Material Ocean (#F78C6C coral-orange italic)
            TokenKind::FnKeyword => t.syn_number, // Material Theme Ocean `keyword.other` (#F78C6C coral-orange)
            TokenKind::Func => t.syn_func,
            TokenKind::String => t.syn_string,
            TokenKind::FormatPlaceholder => t.syn_punct, // `{}` placeholder inside strings (#89DDFF cyan)
            TokenKind::Comment => t.syn_comment,
            TokenKind::Type => t.syn_type,
            TokenKind::Number => t.syn_number,
            TokenKind::Macro => t.syn_macro, // `println!` / `print!` (#82AAFF blue)
            TokenKind::Brace => t.syn_type,  // `{` / `}` rainbow bracket (#FFCB6B gold)
            TokenKind::Punct => t.syn_punct,
        }
    }

    fn token_is_italic(kind: TokenKind) -> bool {
        matches!(kind, TokenKind::FnKeyword | TokenKind::Comment | TokenKind::Keyword)
    }

    fn render_window_title(&self) -> Option<Div> {
        let t = &self.theme;
        if let Some(sel_id) = &self.selected_ext_id
            && let Some(ext) = self.extensions.iter().find(|e| &e.id == sel_id)
        {
            return Some(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(self.s(36.0)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(self.s(6.0)))
                    .child(div().text_size(px(self.s(12.5))).text_color(t.accent).child(format!("Extension: {}", ext.name))),
            );
        }
        let buf = self.editor.as_ref()?;
        let gs = buf
            .path
            .as_ref()
            .and_then(|p| self.git_status.lock().unwrap_or_else(|e| e.into_inner()).get(p).copied());
        let (git_label, git_color) = match gs {
            Some(GitState::Modified) => ("M", t.git_modified),
            Some(GitState::Untracked) => ("U", t.git_untracked),
            Some(GitState::Added) => ("A", t.git_added),
            Some(GitState::Deleted) => ("D", t.git_deleted),
            None => ("", t.fg_muted),
        };
        let dirty = if buf.dirty { " •" } else { "" };
        let title = format!("{}{dirty}", buf.title());
        let parent = buf.parent_label();
        let is_rust = buf.is_rust();
        let hdr_icon = buf.path.as_ref().and_then(|p| {
            let name = p.file_name()?.to_string_lossy();
            material_icon_path(&name, false, false)
        });
        // Pinned to ROOT window so opening or resizing the sidebar NEVER shifts the filename left!
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(self.s(36.0)))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(self.s(6.0)))
                .map(|el| match hdr_icon {
                    Some(icon_path) => el.child(gpui::img(icon_path).size(px(self.s(15.0)))),
                    None => el.child(div().text_size(px(self.s(12.0))).text_color(if is_rust { rgba(0xde7a45ff) } else { t.accent }).child(if is_rust { "⚙" } else { "●" })),
                })
                .child(div().text_size(px(self.s(13.0))).text_color(t.accent).child(title))
                .when(!parent.is_empty(), |el| el.child(div().text_size(px(self.s(12.0))).text_color(t.fg_muted).child(parent)))
                .when(!git_label.is_empty(), |el| el.child(div().text_size(px(self.s(11.0))).font_weight(gpui::FontWeight::BOLD).text_color(git_color).child(git_label))),
        )
    }

    fn semantic_color(&self, token_type: &str) -> (Rgba, bool) {
        let t = &self.theme;
        match token_type {
            "function" | "method" | "macro" => (t.syn_func, false),
            "keyword" | "selfKeyword" | "boolean" | "lifetime" => (t.syn_number, true),
            "string" => (t.syn_string, false),
            "formatSpecifier" | "escapeSequence" => (t.syn_punct, false),
            "comment" => (t.syn_comment, true),
            "type" | "struct" | "enum" | "enumMember" | "interface" | "trait" | "typeAlias" | "builtinType" | "typeParameter" | "selfTypeKeyword" | "attribute" | "builtinAttribute" | "derive" | "deriveHelper" | "namespace" => (t.syn_type, false),
            "number" => (t.syn_number, false),
            "property" => (rgba(0xf07178ff), false),
            "punctuation" | "operator" => (t.syn_punct, false),
            "parameter" | "variable" => (t.fg, false),
            _ => (t.fg, false),
        }
    }

    fn bracket_color(depth: usize) -> Rgba {
        match depth % 3 {
            0 => rgba(0xffd700ff), // Gold (VS Code bracket depth 0)
            1 => rgba(0x179fffff), // Sky blue (matches Material Ocean reference depth 1)
            _ => rgba(0xda70d6ff), // Orchid (depth 2)
        }
    }

    /// Splits syntax tokens along exact find-match byte ranges so matched words/strings glow cleanly.
    fn highlight_find_matches(
        tokens: Vec<(String, Rgba, bool, bool)>,
        matches: &[(usize, usize, bool)],
        other_bg: Rgba,
        active_bg: Rgba,
    ) -> Vec<(String, Rgba, bool, bool, Option<Rgba>)> {
        if matches.is_empty() {
            return tokens.into_iter().map(|(s, c, it, ul)| (s, c, it, ul, None)).collect();
        }
        let mut out = Vec::with_capacity(tokens.len() + matches.len() * 2);
        let mut byte_pos = 0usize;
        for (text, color, italic, underline) in tokens {
            let tok_len = text.len();
            let tok_end = byte_pos + tok_len;
            let mut cur = byte_pos;
            for &(ms, me, is_active) in matches {
                if me <= cur || ms >= tok_end {
                    continue;
                }
                let ov_s = ms.max(cur);
                let ov_e = me.min(tok_end);
                if ov_s > cur {
                    let a = cur - byte_pos;
                    let b = ov_s - byte_pos;
                    if text.is_char_boundary(a) && text.is_char_boundary(b) {
                        out.push((text[a..b].to_owned(), color, italic, underline, None));
                    }
                }
                let a = ov_s - byte_pos;
                let b = ov_e - byte_pos;
                if text.is_char_boundary(a) && text.is_char_boundary(b) && b > a {
                    out.push((text[a..b].to_owned(), color, italic, underline, Some(if is_active { active_bg } else { other_bg })));
                }
                cur = ov_e;
            }
            if cur < tok_end {
                let a = cur - byte_pos;
                if text.is_char_boundary(a) {
                    out.push((text[a..].to_owned(), color, italic, underline, None));
                }
            }
            byte_pos = tok_end;
        }
        out
    }

    fn colorize_brackets(tokens: Vec<(String, Rgba, bool, bool, bool)>, depth: &mut usize) -> Vec<(String, Rgba, bool, bool)> {
        let mut out = Vec::with_capacity(tokens.len());
        for (text, color, italic, underline, allow_bracket_color) in tokens {
            let is_bracket_run = allow_bracket_color && !text.is_empty() && text.chars().all(|c| "(){}[]".contains(c));
            if is_bracket_run {
                for ch in text.chars() {
                    let c = if matches!(ch, '(' | '{' | '[') {
                        let col = Self::bracket_color(*depth);
                        *depth += 1;
                        col
                    } else {
                        *depth = depth.saturating_sub(1);
                        Self::bracket_color(*depth)
                    };
                    out.push((ch.to_string(), c, false, false));
                }
            } else {
                out.push((text, color, italic, underline));
            }
        }
        out
    }

    fn render_line_tokens(&self, line: &str, sem_spans: &[&crate::lsp::SemanticSpan], is_toml: bool) -> Vec<(String, Rgba, bool, bool, bool)> {
        let t = &self.theme;
        let enhanced_syntax = !self.config.is_extension_disabled("builtin.rust-syntax");
        if sem_spans.is_empty() {
            let toks = if is_toml {
                tokenize_toml_line(line)
            } else {
                tokenize_line_opts(line, enhanced_syntax)
            };
            return toks
                .into_iter()
                .map(|tok| {
                    let allow_br = !matches!(tok.kind, TokenKind::String | TokenKind::Comment | TokenKind::FormatPlaceholder);
                    (tok.text, self.token_color(tok.kind), Self::token_is_italic(tok.kind), false, allow_br)
                })
                .collect();
        }
        let chars: Vec<char> = line.chars().collect();
        let full_fallback = tokenize_line_char_spans_opts(line, enhanced_syntax);
        let emit_fallback_range = |out: &mut Vec<(String, Rgba, bool, bool, bool)>, from: usize, to: usize| {
            for &(fs, fe, kind) in &full_fallback {
                if fe <= from || fs >= to {
                    continue;
                }
                let os = fs.max(from);
                let oe = fe.min(to);
                if oe > os {
                    let seg: String = chars[os..oe].iter().collect();
                    let allow_br = !matches!(kind, TokenKind::String | TokenKind::Comment | TokenKind::FormatPlaceholder);
                    out.push((seg, self.token_color(kind), Self::token_is_italic(kind), false, allow_br));
                }
            }
        };
        let mut out = Vec::new();
        let mut cursor = 0usize;
        let mut sorted: Vec<&&crate::lsp::SemanticSpan> = sem_spans.iter().collect();
        sorted.sort_by_key(|s| s.start);
        for span in sorted {
            let s = span.start.min(chars.len());
            let e = span.end.min(chars.len());
            if s > cursor {
                emit_fallback_range(&mut out, cursor, s);
            }
            if e > s {
                let text: String = chars[s..e].iter().collect();
                if &*span.token_type == "string" {
                    // Always sub-highlight `{}` / `{var}` placeholders and `\n` / `\t` escapes inside strings in cyan,
                    // even when rust-analyzer splits a string across multiple spans without surrounding quotes.
                    for tok in tokenize_string_fragment(&text) {
                        let col = if matches!(tok.kind, TokenKind::FormatPlaceholder) {
                            t.syn_punct
                        } else {
                            t.syn_string
                        };
                        out.push((tok.text, col, false, false, false));
                    }
                } else if &*span.token_type == "unresolvedReference" {
                    // In unlinked scratch files, rust-analyzer emits `unresolvedReference` for `println!`, `i32`, `io::`, etc.
                    // Always inherit from FULL-LINE `tokenize_line_char_spans(line)` so surrounding `!`, `::`, `(` are never lost!
                    let kind = fallback_kind_for_span(&full_fallback, s, e);
                    let allow_br = !matches!(kind, TokenKind::String | TokenKind::Comment | TokenKind::FormatPlaceholder);
                    out.push((text, self.token_color(kind), Self::token_is_italic(kind), false, allow_br));
                } else {
                    let (color, base_italic) = self.semantic_color(&span.token_type);
                    let italic = base_italic || span.has_mod(MOD_UNSAFE);
                    let ul = span.mutable || span.has_mod(MOD_DEPRECATED);
                    // Keep `formatSpecifier` (`{}` / `{x}` inside strings) cyan instead of turning them into bracket-pair colors!
                    let allow_br = !matches!(&*span.token_type, "string" | "comment" | "formatSpecifier" | "escapeSequence");
                    out.push((text, color, italic, ul, allow_br));
                }
                cursor = e;
            }
        }
        if cursor < chars.len() {
            emit_fallback_range(&mut out, cursor, chars.len());
        }
        out
    }

    fn render_header(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = &self.theme;
        let h = self.s(36.0);
        div()
            .id("window-header")
            .relative()
            .w_full()
            .h(px(h))
            .flex_none()
            .bg(t.editor_bg)
            .flex()
            .items_center()
            .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                wb.header_hovered = *hovered;
                cx.notify();
            }))
            // Right: hover-only icon buttons matching reference screenshot (Run ▷, Close ×, More •••).
            .child(
                div()
                    .ml_auto()
                    .pr(px(self.s(10.0)))
                    .flex()
                    .items_center()
                    .gap(px(self.s(2.0)))
                    .opacity(if self.header_hovered { 1.0 } else { 0.0 })
                    .child(
                        div()
                            .id("hdr-run-target")
                            .cursor_pointer()
                            .h(px(self.s(22.0)))
                            .px(px(self.s(6.0)))
                            .rounded(px(self.s(5.0)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(self.s(10.5)))
                            .text_color(if self.config.run_in_terminal { t.accent } else { t.fg_muted })
                            .hover(|d| d.bg(t.list_hover).text_color(t.fg))
                            .child(if self.config.run_in_terminal { "Term" } else { "Out" })
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.toggle_run_target();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("hdr-run")
                            .cursor_pointer()
                            .size(px(self.s(24.0)))
                            .rounded(px(self.s(6.0)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|d| d.bg(t.list_hover))
                            .child(gpui::svg().path("play.svg").size(px(self.s(14.0))).text_color(t.fg_muted))
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.run_active_rust();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("hdr-close")
                            .cursor_pointer()
                            .size(px(self.s(24.0)))
                            .rounded(px(self.s(6.0)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|d| d.bg(t.list_hover))
                            .child(gpui::svg().path("close.svg").size(px(self.s(14.0))).text_color(t.fg_muted))
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.editor = None;
                                wb.hover_text = None;
                                wb.completions.clear();
                                wb.code_actions.clear();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("hdr-more")
                            .cursor_pointer()
                            .size(px(self.s(24.0)))
                            .rounded(px(self.s(6.0)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|d| d.bg(t.list_hover))
                            .child(gpui::svg().path("more.svg").size(px(self.s(14.0))).text_color(t.fg_muted))
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.overlay = OverlayMode::CommandPalette;
                                wb.overlay_query.clear();
                                wb.overlay_index = 0;
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_greeter(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let vp = window.viewport_size();
        let vp_h = f32::from(vp.height);
        let compact = vp_h < 720.0;
        let logo_sz = (f32::from(vp.width).min(vp_h) * if compact { 0.115 } else { 0.14 }).clamp(56.0, 140.0);
        let outer_gap = self.s(if compact { 14.0 } else { 22.0 });
        let btn_py = self.s(if compact { 7.0 } else { 9.0 });
        let card_pad = self.s(if compact { 12.0 } else { 16.0 });
        let row_py = self.s(if compact { 3.5 } else { 5.0 });
        let card_gap = self.s(if compact { 4.0 } else { 7.0 });
        let max_dirs: usize = if vp_h < 560.0 { 1 } else if compact { 2 } else { 4 };
        let max_files: usize = if vp_h < 560.0 { 2 } else if compact { 3 } else { 4 };
        let btn = |id: &'static str, label: &'static str, accent: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .px(px(self.s(18.0)))
                .py(px(btn_py))
                .rounded(px(self.s(8.0)))
                .bg(if accent { t.accent } else { t.elevated_bg })
                .text_size(px(self.s(13.0)))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if accent { t.editor_bg } else { t.fg })
                .child(label)
        };

        let recent_folders = self.config.recent_folders.clone();
        let recent_files = self.config.recent_files.clone();
        let has_workspace = self.workspace.is_some();

        let watermark = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(self.s(if compact { 6.0 } else { 10.0 })))
            .child(
                div()
                    .relative()
                    .size(px(logo_sz))
                    // 3-layer shaded ribbon tinted to the active theme (orange on Default, theme accent elsewhere).
                    .child(gpui::svg().path("logo-back.svg").absolute().inset_0().size_full().text_color(t.accent).opacity(0.45))
                    .child(gpui::svg().path("logo-front.svg").absolute().inset_0().size_full().text_color(t.accent).opacity(0.78))
                    .child(gpui::svg().path("logo-fold.svg").absolute().inset_0().size_full().text_color(t.accent))
                    .child(gpui::svg().path("logo-fold.svg").absolute().inset_0().size_full().text_color(rgba(0xffffff28))),
            )
            .child(div().text_size(px(self.s(if compact { 25.0 } else { 30.0 }))).font_weight(gpui::FontWeight::BOLD).text_color(t.accent).child("rscode"))
            .child(div().text_size(px(self.s(if compact { 12.5 } else { 13.5 }))).text_color(t.fg_muted).child(if has_workspace { "Select any file to begin" } else { "Native GPUI Code Editor • rust-analyzer" }));

        if has_workspace {
            return div()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .bg(t.editor_bg)
                .child(watermark);
        }

        div()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .px(px(self.s(16.0)))
            .py(px(self.s(12.0)))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(outer_gap))
            .bg(t.editor_bg)
            .child(watermark)
            .child(
                div()
                    .flex()
                    .gap(px(self.s(12.0)))
                    .child(btn("greet-open-folder", "Open Folder…", true).on_click(cx.listener(|wb, _, _, cx| {
                        wb.pick_with_dialog(true, cx);
                        cx.notify();
                    })))
                    .child(btn("greet-open-file", "Open File…", false).on_click(cx.listener(|wb, _, _, cx| {
                        wb.pick_with_dialog(false, cx);
                        cx.notify();
                    })))
                    .child(btn("greet-new-file", "New File", false).on_click(cx.listener(|wb, _, _, cx| {
                        wb.new_untitled();
                        cx.notify();
                    }))),
            )
            .when(!recent_folders.is_empty() || !recent_files.is_empty(), |el| {
                el.child(
                    div()
                        .w(px(self.s(460.0)))
                        .p(px(card_pad))
                        .rounded(px(self.s(10.0)))
                        .bg(t.sidebar_bg)
                        .flex()
                        .flex_col()
                        .gap(px(card_gap))
                        .child(div().text_size(px(self.s(11.0))).font_weight(gpui::FontWeight::BOLD).text_color(t.fg_muted).child("RECENT"))
                        .children(recent_folders.into_iter().take(max_dirs).enumerate().map(|(i, p)| {
                            let label = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                            let full = p.display().to_string();
                            let open = p.clone();
                            div()
                                .id(("recent-dir", i))
                                .cursor_pointer()
                                .px(px(self.s(8.0)))
                                .py(px(row_py))
                                .rounded(px(self.s(6.0)))
                                .hover(|d| d.bg(t.list_hover))
                                .flex()
                                .items_center()
                                .justify_between()
                                .on_click(cx.listener(move |wb, _, _, cx| {
                                    wb.open_folder(open.clone(), cx);
                                    cx.notify();
                                }))
                                .child(div().text_size(px(self.s(13.0))).text_color(t.accent).child(label))
                                .child(div().text_size(px(self.s(11.0))).text_color(t.fg_muted).child(full))
                        }))
                        .children(recent_files.into_iter().take(max_files).enumerate().map(|(i, p)| {
                            let label = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string());
                            let open = p.clone();
                            div()
                                .id(("recent-file", i))
                                .cursor_pointer()
                                .px(px(self.s(8.0)))
                                .py(px(row_py))
                                .rounded(px(self.s(6.0)))
                                .hover(|d| d.bg(t.list_hover))
                                .on_click(cx.listener(move |wb, _, _, cx| {
                                    wb.open_file(open.clone(), cx);
                                    cx.notify();
                                }))
                                .child(div().text_size(px(self.s(13.0))).text_color(t.fg).child(label))
                        })),
                )
            })
            .child(
                div()
                    .text_size(px(self.s(if compact { 11.0 } else { 12.0 })))
                    .text_color(t.fg_muted)
                    .child("Ctrl+Shift+P Commands  •  Ctrl+P Files  •  Ctrl+Shift+X Extensions  •  Ctrl+` Terminal  •  Ctrl+± Zoom"),
            )
    }

    fn render_editor(&self, buf: &BufferState, window: &Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = &self.theme;
        let line_h = self.s(22.0);
        let font_sz = self.s(self.config.font_size);
        let gutter_w = self.s(48.0);
        let start = buf.scroll_line.floor().max(0.0) as usize;
        let vp_h = f32::from(window.viewport_size().height);
        let bottom_h = if self.bottom_open { self.s(220.0) } else { 0.0 };
        let editor_h = (vp_h - self.s(36.0) - bottom_h).max(line_h * 4.0);
        let visible_rows = ((editor_h / line_h).ceil() as usize + 2).max(8);
        let end = (start + visible_rows).min(buf.lines.len());
        let main_lines = if self.config.code_lens && buf.is_rust() { &buf.main_lines[..] } else { &[] };
        let sticky = if self.config.sticky_scroll { sticky_headers_for(&buf.scopes, start, 3) } else { Vec::new() };

        let diag_by_line: HashMap<usize, Vec<&crate::lsp::Diagnostic>> = {
            let mut m: HashMap<usize, Vec<&crate::lsp::Diagnostic>> = HashMap::new();
            for d in &buf.diagnostics {
                if d.line >= start && d.line < end {
                    m.entry(d.line).or_default().push(d);
                }
            }
            m
        };
        let hints_by_line: HashMap<usize, Vec<&crate::lsp::InlayHint>> = {
            let mut m: HashMap<usize, Vec<&crate::lsp::InlayHint>> = HashMap::new();
            if self.config.inlay_hints {
                for h in &buf.inlay_hints {
                    if h.line >= start && h.line < end {
                        m.entry(h.line).or_default().push(h);
                    }
                }
                // Fill in obvious local `let` hints only for unlinked scratch files (cached on BufferState!).
                for h in &buf.fallback_hints {
                    if h.line >= start && h.line < end && !m.contains_key(&h.line) {
                        m.entry(h.line).or_default().push(h);
                    }
                }
            }
            m
        };
        let sem_by_line: HashMap<usize, Vec<&crate::lsp::SemanticSpan>> = {
            let mut m: HashMap<usize, Vec<&crate::lsp::SemanticSpan>> = HashMap::new();
            for s in &buf.semantic_tokens {
                if s.line >= start && s.line < end {
                    m.entry(s.line).or_default().push(s);
                }
            }
            m
        };
        let mut find_by_line: HashMap<usize, Vec<(usize, usize, bool)>> = HashMap::new();
        if buf.find_open && !buf.find_query.is_empty() {
            for (mi, m) in buf.find_matches.iter().enumerate() {
                find_by_line
                    .entry(m.line)
                    .or_default()
                    .push((m.col, m.col + m.len, mi == buf.find_active));
            }
        }
        let find_active_bg = rgba(0xea7a2288);
        let is_cargo_toml = buf.is_cargo_toml();
        let cargo_deps_by_line = &buf.cargo_deps;
        let crate_cache_snap: Arc<HashMap<String, Option<String>>> = if is_cargo_toml {
            self.crate_versions.lock().unwrap_or_else(|e| e.into_inner()).clone()
        } else {
            Arc::new(HashMap::new())
        };
        let crate_inflight_snap = if is_cargo_toml {
            self.crate_in_flight.lock().unwrap_or_else(|e| e.into_inner()).clone()
        } else {
            HashSet::new()
        };
        let diff_arc = self.git_diff.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let diff_map_ref: Option<&HashMap<usize, GitState>> =
            if diff_arc.0.as_ref() == buf.path.as_ref() && buf.path.is_some() {
                Some(&diff_arc.1)
            } else {
                None
            };

        // Cached single-pass bracket spans & depths from `BufferState` (`OPT-001` — zero per-frame rescan!).
        let bracket_spans = &buf.bracket_spans;
        let bracket_depths = &buf.bracket_depths;
        let active_span = bracket_spans
            .iter()
            .filter(|(ol, cl, _)| *ol <= buf.cursor_line && buf.cursor_line <= *cl)
            .min_by_key(|(ol, cl, _)| cl.saturating_sub(*ol))
            .copied();
        let active_guide_color = Rgba { r: t.accent.r, g: t.accent.g, b: t.accent.b, a: 0.45 };
        let inactive_guide_color = Rgba { r: t.accent.r, g: t.accent.g, b: t.accent.b, a: 0.14 };
        let space_adv = {
            let key = (self.config.font_family.clone(), (font_sz * 10.0) as u32);
            let mut cache = self.space_advance_cache.lock().unwrap_or_else(|e| e.into_inner());
            *cache.entry(key).or_insert_with(|| measure_text_x(window, &self.config.font_family, font_sz, " "))
        };

        let top_pad = if sticky.is_empty() { 4.0 } else { self.s(22.0) * sticky.len() as f32 + 4.0 };
        let mut cursor_anchor: Option<(f32, f32)> = None;
        let mut extra_codelens_y = 0.0f32;
        let mut rows = div().flex_1().flex().flex_col().overflow_hidden().pt(px(top_pad));
        for line_idx in start..end {
            let line = &buf.lines[line_idx];
            let is_cursor_line = line_idx == buf.cursor_line;
            let line_diags = diag_by_line.get(&line_idx);
            let has_error = line_diags.is_some_and(|ds| ds.iter().any(|d| d.severity == 1));
            let has_warn = !has_error && line_diags.is_some_and(|ds| ds.iter().any(|d| d.severity == 2));
            let line_find_spans = find_by_line.get(&line_idx).map(Vec::as_slice).unwrap_or(&[]);

            // CodeLens: `▶ Run | ⚙ Debug` right above `fn main()`.
            if main_lines.contains(&line_idx) {
                extra_codelens_y += self.s(18.0);
                rows = rows.child(
                    div()
                        .pl(px(gutter_w + self.s(12.0)))
                        .h(px(self.s(18.0)))
                        .flex()
                        .items_center()
                        .gap(px(self.s(8.0)))
                        .text_size(px(self.s(11.0)))
                        .text_color(t.fg_muted)
                        .child(
                            div()
                                .id(("codelens-run", line_idx))
                                .cursor_pointer()
                                .hover(|d| d.text_color(t.accent))
                                .child("▶ Run")
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.run_active_rust();
                                    cx.notify();
                                })),
                        )
                        .child("|")
                        .child(div().child("⚙ Debug")),
                );
            }

            let line_sem = sem_by_line.get(&line_idx).map(Vec::as_slice).unwrap_or(&[]);
            let mut bdepth = bracket_depths.get(line_idx).copied().unwrap_or(0);
            let tokens = Self::colorize_brackets(self.render_line_tokens(line, line_sem, buf.is_toml()), &mut bdepth);
            let mut highlighted_tokens = Self::highlight_find_matches(tokens, line_find_spans, t.find_match, find_active_bg);
            // Overlay selection highlight (`t.selection`) on top of syntax/find highlights.
            if let Some(((sl, sc), (el, ec))) = buf.selection_range()
                && line_idx >= sl
                && line_idx <= el
            {
                let sel_s = if line_idx == sl { sc } else { 0 };
                let sel_e = if line_idx == el { ec } else { line.len() };
                if sel_e > sel_s {
                    let mut out = Vec::with_capacity(highlighted_tokens.len() + 2);
                    let mut bp = 0usize;
                    for (txt, col, it, ul, bg) in highlighted_tokens {
                        let te = bp + txt.len();
                        let mut cur = bp;
                        if sel_s < te && sel_e > cur {
                            let ov_s = sel_s.max(cur);
                            let ov_e = sel_e.min(te);
                            if ov_s > cur {
                                let (a, b) = (cur - bp, ov_s - bp);
                                if txt.is_char_boundary(a) && txt.is_char_boundary(b) {
                                    out.push((txt[a..b].to_owned(), col, it, ul, bg));
                                }
                            }
                            let (a, b) = (ov_s - bp, ov_e - bp);
                            if txt.is_char_boundary(a) && txt.is_char_boundary(b) && b > a {
                                out.push((txt[a..b].to_owned(), col, it, ul, Some(t.selection)));
                            }
                            cur = ov_e;
                        }
                        if cur < te {
                            let a = cur - bp;
                            if txt.is_char_boundary(a) {
                                out.push((txt[a..].to_owned(), col, it, ul, bg));
                            }
                        }
                        bp = te;
                    }
                    highlighted_tokens = out;
                }
            }
            let mut code_row = div()
                .relative()
                .flex()
                .items_center()
                .flex_1()
                .min_w_0()
                .pl(px(self.s(12.0)))
                .text_size(px(font_sz))
                .font_family(SharedString::from(self.config.font_family.clone()));

            // Vertical bracket pair guide lines (`open_line < line_idx < close_line`).
            let mut drawn_cols: Vec<(usize, bool)> = Vec::new();
            for &(ol, cl, col_chars) in bracket_spans {
                if ol < line_idx && line_idx < cl {
                    let is_act = active_span == Some((ol, cl, col_chars));
                    if let Some(existing) = drawn_cols.iter_mut().find(|(c, _)| *c == col_chars) {
                        existing.1 |= is_act;
                    } else {
                        drawn_cols.push((col_chars, is_act));
                    }
                }
            }
            for (col_chars, is_act) in drawn_cols {
                let gx = self.s(12.0) + col_chars as f32 * space_adv;
                code_row = code_row.child(
                    div()
                        .absolute()
                        .left(px(gx))
                        .top_0()
                        .bottom_0()
                        .w(px(1.0))
                        .bg(if is_act { active_guide_color } else { inactive_guide_color }),
                );
            }

            // Build single shaped visual line (exact syntax + inline inlay hints at `hint.col` + faded ghost completion!).
            let (cur_pref_start, cur_pref) = if is_cursor_line {
                let (ps, p) = word_prefix_at(line, buf.cursor_col);
                (ps, p.to_owned())
            } else {
                (0, String::new())
            };
            let _ = cur_pref_start;
            let comp_idxs = if is_cursor_line && !self.completions.is_empty() && !buf.find_focused && self.overlay == OverlayMode::None {
                filtered_completion_indices(&self.completions, &cur_pref)
            } else {
                Vec::new()
            };
            let ghost_suffix: Option<String> = if !comp_idxs.is_empty() {
                let ci = comp_idxs[self.completion_index.min(comp_idxs.len() - 1)];
                let ins = &self.completions[ci].insert_text;
                if !cur_pref.is_empty() && ins.len() > cur_pref.len() && ins[..cur_pref.len()].eq_ignore_ascii_case(&cur_pref) {
                    Some(ins[cur_pref.len()..].to_owned())
                } else {
                    None
                }
            } else {
                None
            };
            let mut line_hints: Vec<(usize, String, String)> = hints_by_line
                .get(&line_idx)
                .map(|hs| {
                    hs.iter()
                        .map(|h| {
                            // Only hints with a `textEdits` payload (like `: i32`, `: String`) insert on double-click!
                            let meta = match &h.text_edit {
                                Some((_, c, txt)) => format!("{}\0{}", (*c).min(line.len()), txt),
                                None => String::new(),
                            };
                            (h.col.min(line.len()), h.label.clone(), meta)
                        })
                        .collect()
                })
                .unwrap_or_default();
            line_hints.sort_by_key(|(c, _, _)| *c);
            let ghost_col = if ghost_suffix.is_some() { Some(buf.cursor_col.min(line.len())) } else { None };
            let ghost_color = Rgba { r: t.fg_muted.r, g: t.fg_muted.g, b: t.fg_muted.b, a: 0.45 };
            let hint_color = Rgba { r: t.fg_muted.r, g: t.fg_muted.g, b: t.fg_muted.b, a: 0.72 };
            let hint_bg: Option<Rgba> = None;

            // Compose visual string, text runs (exact italic font + underline!), and synthetic span map.
            let italic_family = self.italic_font_family.clone();
            let mut visual_text = String::with_capacity(line.len() + 32);
            let mut text_runs: Vec<TextRun> = Vec::new();
            let mut synthetic_spans: Vec<(usize, usize)> = Vec::new(); // (visual_start, visual_end)
            let mut hint_click_spans: Vec<(usize, usize, usize, String)> = Vec::new(); // (vis_start, vis_end, src_col, insert_text)
            let font_normal = Font {
                family: SharedString::from(self.config.font_family.clone()),
                style: FontStyle::Normal,
                ..Font::default()
            };
            let font_italic = Font {
                family: SharedString::from(italic_family),
                style: FontStyle::Italic,
                ..Font::default()
            };
            let push_run = |vt: &mut String,
                            tr: &mut Vec<TextRun>,
                            s: &str,
                            color: Rgba,
                            italic: bool,
                            underline: bool,
                            bg: Option<Rgba>| {
                if s.is_empty() {
                    return;
                }
                let start = vt.len();
                vt.push_str(s);
                let end = vt.len();
                let font = if italic { font_italic.clone() } else { font_normal.clone() };
                tr.push(TextRun {
                    len: end - start,
                    font,
                    color: color.into(),
                    background_color: bg.map(Into::into),
                    underline: underline.then_some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(color.into()),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            };

            let mut src_pos = 0usize;
            let mut hint_i = 0usize;
            let mut ghost_done = false;
            let mut caret_visual_idx: Option<usize> = None;
            let target_src_col = {
                let c = buf.cursor_col.min(line.len());
                if line.is_char_boundary(c) { c } else { line.len() }
            };
            for (text, color, italic, underline, bg_hl) in highlighted_tokens {
                let mut tok_pos = 0usize;
                while tok_pos < text.len() {
                    // Flush any inlay hints or ghost completion right at `src_pos`.
                    while hint_i < line_hints.len() && line_hints[hint_i].0 <= src_pos {
                        let (_, lbl, edit_meta) = &line_hints[hint_i];
                        let s0 = visual_text.len();
                        push_run(&mut visual_text, &mut text_runs, lbl, hint_color, false, false, hint_bg);
                        let e0 = visual_text.len();
                        synthetic_spans.push((s0, e0));
                        if let Some((col_s, ins)) = edit_meta.split_once('\0')
                            && let Ok(ec) = col_s.parse::<usize>()
                        {
                            hint_click_spans.push((s0, e0, ec, ins.to_owned()));
                        }
                        hint_i += 1;
                    }
                    if !ghost_done
                        && let Some(gc) = ghost_col
                        && gc <= src_pos
                        && let Some(gs) = &ghost_suffix
                    {
                        if is_cursor_line && caret_visual_idx.is_none() {
                            caret_visual_idx = Some(visual_text.len());
                        }
                        let s0 = visual_text.len();
                        push_run(&mut visual_text, &mut text_runs, gs, ghost_color, false, false, None);
                        synthetic_spans.push((s0, visual_text.len()));
                        ghost_done = true;
                    }
                    if is_cursor_line && caret_visual_idx.is_none() && src_pos == target_src_col {
                        caret_visual_idx = Some(visual_text.len());
                    }
                    // Find next split boundary inside this token (hint, ghost, or caret).
                    let tok_rem = text.len() - tok_pos;
                    let mut next_src = src_pos + tok_rem;
                    if hint_i < line_hints.len() && line_hints[hint_i].0 < next_src && line_hints[hint_i].0 > src_pos {
                        next_src = line_hints[hint_i].0;
                    }
                    if !ghost_done
                        && let Some(gc) = ghost_col
                        && gc < next_src
                        && gc > src_pos
                    {
                        next_src = gc;
                    }
                    if is_cursor_line && caret_visual_idx.is_none() && target_src_col < next_src && target_src_col > src_pos {
                        next_src = target_src_col;
                    }
                    let slice_end = tok_pos + (next_src - src_pos);
                    if text.is_char_boundary(tok_pos) && text.is_char_boundary(slice_end) && slice_end > tok_pos {
                        let squiggle = line_diags.and_then(|ds| {
                            ds.iter().find(|d| {
                                let sc = d.col.min(line.len());
                                let ec = if d.end_line == line_idx { d.end_col.max(sc + 1) } else { line.len() };
                                src_pos < ec && next_src > sc
                            })
                        });
                        let prev_len = text_runs.len();
                        push_run(&mut visual_text, &mut text_runs, &text[tok_pos..slice_end], color, italic, underline, bg_hl);
                        if let Some(d) = squiggle
                            && text_runs.len() > prev_len
                        {
                            let sq_col = if d.severity == 1 { t.diag_error } else { t.diag_warn };
                            text_runs[prev_len].underline = Some(UnderlineStyle {
                                thickness: px(1.2),
                                color: Some(sq_col.into()),
                                wavy: true,
                            });
                        }
                    }
                    src_pos = next_src;
                    tok_pos = slice_end;
                }
            }
            // Trailing hints / ghost completion at end of line.
            while hint_i < line_hints.len() {
                let (_, lbl, edit_meta) = &line_hints[hint_i];
                let s0 = visual_text.len();
                push_run(&mut visual_text, &mut text_runs, lbl, hint_color, false, false, hint_bg);
                let e0 = visual_text.len();
                synthetic_spans.push((s0, e0));
                if let Some((col_s, ins)) = edit_meta.split_once('\0')
                    && let Ok(ec) = col_s.parse::<usize>()
                {
                    hint_click_spans.push((s0, e0, ec, ins.to_owned()));
                }
                hint_i += 1;
            }
            if is_cursor_line && caret_visual_idx.is_none() {
                caret_visual_idx = Some(visual_text.len());
            }
            if !ghost_done
                && let Some(gs) = &ghost_suffix
            {
                let s0 = visual_text.len();
                push_run(&mut visual_text, &mut text_runs, gs, ghost_color, false, false, None);
                synthetic_spans.push((s0, visual_text.len()));
            }

            let shaped_for_line = if !visual_text.is_empty() {
                Some(window.text_system().shape_line(
                    SharedString::from(visual_text.clone()),
                    px(font_sz),
                    &text_runs,
                    None,
                ))
            } else {
                None
            };

            // Track exact cursor-anchored popup coordinate for VS Code-style suggest widget.
            if is_cursor_line {
                let c_vis = caret_visual_idx.unwrap_or(0).min(visual_text.len());
                let caret_x = self.s(12.0)
                    + shaped_for_line
                        .as_ref()
                        .map(|sl| f32::from(sl.x_for_index(c_vis)))
                        .unwrap_or(0.0);
                let row_y = top_pad + extra_codelens_y + (line_idx.saturating_sub(start)) as f32 * line_h;
                let pref_w = if cur_pref.is_empty() {
                    0.0
                } else {
                    measure_text_x(window, &self.config.font_family, font_sz, &cur_pref)
                };
                cursor_anchor = Some((gutter_w + (caret_x - pref_w).max(self.s(12.0)), row_y + line_h));
            }
            // Draw crisp blinking vertical caret at EXACT GPUI shaped position (zero overlap!).
            if is_cursor_line && self.cursor_blink_on && !buf.find_focused && self.overlay == OverlayMode::None {
                let c_vis = caret_visual_idx.unwrap_or(0).min(visual_text.len());
                let caret_x = self.s(12.0)
                    + shaped_for_line
                        .as_ref()
                        .map(|sl| f32::from(sl.x_for_index(c_vis)))
                        .unwrap_or(0.0);
                code_row = code_row.child(
                    div()
                        .absolute()
                        .left(px(caret_x))
                        .top(px(self.s(2.0)))
                        .h(px(line_h - self.s(4.0)))
                        .w(px(1.5))
                        .bg(t.accent),
                );
            }

            if visual_text.is_empty() {
                code_row = code_row.child(" ");
            } else {
                code_row = code_row.child(
                    StyledText::new(SharedString::from(visual_text.clone()))
                        .with_runs(text_runs.clone()),
                );
            }
            // Cargo.toml inline crate version badge (Even Better TOML / Dependi parity!)
            if let Some(dep) = cargo_deps_by_line.get(&line_idx) {
                match crate_cache_snap.get(&dep.name) {
                    Some(Some(latest)) if crate::crates::is_newer_version(&dep.version, latest) => {
                        let new_ver = latest.clone();
                        let dep_name = dep.name.clone();
                        let vs = dep.val_start;
                        let ve = dep.val_end;
                        code_row = code_row.child(
                            div()
                                .id(("crate-upg", line_idx))
                                .cursor_pointer()
                                .ml(px(self.s(12.0)))
                                .px(px(self.s(6.0)))
                                .py(px(self.s(1.0)))
                                .rounded(px(self.s(3.0)))
                                .bg(rgba(0xffcb6b1a))
                                .text_size(px(self.s(11.0)))
                                .text_color(t.diag_warn)
                                .hover(|d| d.bg(rgba(0xffcb6b30)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |wb, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(b) = &mut wb.editor
                                        && let Some(ln) = b.lines.get(line_idx)
                                        && ve <= ln.len()
                                        && ln.is_char_boundary(vs)
                                        && ln.is_char_boundary(ve)
                                    {
                                        let updated = format!("{}{}{}", &ln[..vs], new_ver, &ln[ve..]);
                                        b.snapshot_undo();
                                        b.lines[line_idx] = updated;
                                        b.dirty = true;
                                        wb.last_edit_at = Some(Instant::now());
                                        wb.status_toast = Some(format!("Updated {dep_name} → {new_ver}"));
                                    }
                                    cx.notify();
                                }))
                                .child(format!("↑ {latest}  (click to update)")),
                        );
                    }
                    Some(Some(latest)) => {
                        code_row = code_row.child(
                            div()
                                .ml(px(self.s(12.0)))
                                .text_size(px(self.s(11.0)))
                                .text_color(t.git_added)
                                .child(format!("✓ {latest}")),
                        );
                    }
                    None if crate_inflight_snap.contains(&dep.name) => {
                        code_row = code_row.child(
                            div()
                                .ml(px(self.s(12.0)))
                                .text_size(px(self.s(11.0)))
                                .text_color(t.fg_muted)
                                .child("checking…"),
                        );
                    }
                    _ => {}
                }
            }
            // Closing-brace inlay label (`} fn main`, matching reference screenshot).
            if self.config.closing_brace_hints
                && let Some(label) = closing_brace_label(&buf.scopes, line_idx)
            {
                code_row = code_row.child(
                    div()
                        .ml(px(self.s(8.0)))
                        .px(px(self.s(5.0)))
                        .rounded(px(self.s(3.0)))
                        .bg(rgba(0xffffff12))
                        .text_size(px(self.s(11.0)))
                        .text_color(t.fg_muted)
                        .child(label.to_owned()),
                );
            }
            // Diagnostic indicator: compact dot only (full message appears on hover!).
            if let Some(ds) = line_diags
                && !ds.is_empty()
            {
                let dot_color = if has_error { t.diag_error } else { t.diag_warn };
                code_row = code_row.child(
                    div()
                        .id(("diag-dot", line_idx))
                        .ml(px(self.s(10.0)))
                        .px(px(self.s(5.0)))
                        .py(px(self.s(4.0)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_hover(cx.listener(move |wb, hovered: &bool, _, cx| {
                            if *hovered {
                                wb.hovered_diag_line = Some(line_idx);
                            } else if wb.hovered_diag_line == Some(line_idx) {
                                wb.hovered_diag_line = None;
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .size(px(self.s(7.0)))
                                .rounded_full()
                                .bg(dot_color),
                        ),
                );
            }

            let _ruler_unused = diff_map_ref.and_then(|m| m.get(&line_idx));
            let editor_origin_x = if self.config.sidebar_visible && (self.workspace.is_some() || self.editor.is_some()) && !self.config.sidebar_right {
                self.s(self.config.sidebar_width) + 6.0
            } else {
                0.0
            };
            let click_code_left = editor_origin_x + gutter_w + self.s(12.0);
            let click_visual_text = visual_text;
            let click_text_runs = text_runs;
            let click_syn_spans = synthetic_spans;
            let click_hint_spans = hint_click_spans;
            let move_visual_text = click_visual_text.clone();
            let move_text_runs = click_text_runs.clone();
            let move_syn_spans = click_syn_spans.clone();
            rows = rows.child(
                div()
                    .id(("ed-line", line_idx))
                    .relative()
                    .w_full()
                    .h(px(line_h))
                    .cursor_text()
                    .flex()
                    .items_center()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            wb.clear_hover();
                            wb.clear_explorer_inline_edit();
                            wb.context_menu = None;
                            wb.editor_ctx_menu = Some(EditorContextMenu {
                                pos_x: f32::from(ev.position.x),
                                pos_y: f32::from(ev.position.y),
                            });
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |wb, ev: &MouseMoveEvent, window, cx| {
                        let rel_x = f32::from(ev.position.x) - click_code_left;
                        if wb.selecting {
                            wb.clear_hover();
                            if let Some(b) = &mut wb.editor {
                                let vis_idx = if rel_x <= 0.0 || move_visual_text.is_empty() {
                                    0
                                } else {
                                    let sl = window.text_system().shape_line(
                                        SharedString::from(move_visual_text.clone()),
                                        px(font_sz),
                                        &move_text_runs,
                                        None,
                                    );
                                    sl.closest_index_for_x(px(rel_x)).min(move_visual_text.len())
                                };
                                let mut removed = 0usize;
                                for &(s, e) in &move_syn_spans {
                                    if vis_idx >= e {
                                        removed += e - s;
                                    } else if vis_idx > s {
                                        removed += vis_idx - s;
                                    }
                                }
                                b.cursor_line = line_idx;
                                b.cursor_col = vis_idx.saturating_sub(removed).min(b.lines[line_idx].len());
                                b.clamp_cursor();
                                cx.notify();
                            }
                            return;
                        }
                        if wb.overlay != OverlayMode::None || wb.resizing_sidebar || wb.resizing_bottom || wb.context_menu.is_some() || wb.editor_ctx_menu.is_some() || wb.hover_card_hovered {
                            return;
                        }
                        let Some((path, src_col, bounds)) = wb.editor.as_ref().and_then(|b| {
                            if !b.is_rust() || rel_x < 0.0 || move_visual_text.is_empty() {
                                return None;
                            }
                            let p = b.path.clone()?;
                            let sl = window.text_system().shape_line(
                                SharedString::from(move_visual_text.clone()),
                                px(font_sz),
                                &move_text_runs,
                                None,
                            );
                            let line_w = f32::from(sl.width);
                            if rel_x > line_w + 4.0 {
                                return None;
                            }
                            let vis_idx = sl.closest_index_for_x(px(rel_x)).min(move_visual_text.len());
                            let mut removed = 0usize;
                            for &(s, e) in &move_syn_spans {
                                if vis_idx >= e {
                                    removed += e - s;
                                } else if vis_idx > s {
                                    removed += vis_idx - s;
                                }
                            }
                            let src_col = vis_idx.saturating_sub(removed).min(b.lines[line_idx].len());
                            let bnds = word_bounds_at(&b.lines[line_idx], src_col)?;
                            Some((p, src_col, bnds))
                        }) else {
                            wb.hover_pending = None;
                            if wb.hover_text.is_some() {
                                // Grace window so moving the cursor toward the hover card doesn't kill it.
                                if wb.hover_clear_at.is_none() {
                                    wb.hover_clear_at = Some(Instant::now());
                                }
                            } else {
                                wb.hover_word_key = None;
                            }
                            return;
                        };
                        let key = (line_idx, bounds.0, bounds.1);
                        if wb.hover_word_key == Some(key) {
                            wb.hover_clear_at = None;
                        } else if wb.hover_text.is_some() && wb.hover_pos.is_some_and(|(hl, _)| hl != line_idx) {
                            // Moving across another line while a hover card is open: start grace timer instead of instantly replacing.
                            if wb.hover_clear_at.is_none() {
                                wb.hover_clear_at = Some(Instant::now());
                            }
                            wb.hover_pending = Some((Instant::now(), path, line_idx, src_col));
                        } else {
                            wb.hover_word_key = Some(key);
                            wb.hover_pos = Some((line_idx, src_col));
                            wb.hover_pending = Some((Instant::now(), path, line_idx, src_col));
                            wb.hover_clear_at = None;
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |wb, ev: &MouseDownEvent, window, cx| {
                            let rel_x = f32::from(ev.position.x) - click_code_left;
                            let mut inserted_hint = false;
                            if let Some(b) = &mut wb.editor {
                                b.find_focused = false;
                                b.cursor_line = line_idx;
                                let vis_idx = if rel_x <= 0.0 || click_visual_text.is_empty() {
                                    0
                                } else {
                                    let sl = window.text_system().shape_line(
                                        SharedString::from(click_visual_text.clone()),
                                        px(font_sz),
                                        &click_text_runs,
                                        None,
                                    );
                                    sl.closest_index_for_x(px(rel_x)).min(click_visual_text.len())
                                };
                                // Double-click directly on a gray inlay hint (`: i32`, `: u32`, etc.) to permanently insert it!
                                if ev.click_count >= 2
                                    && let Some((_, _, hcol, htext)) = click_hint_spans
                                        .iter()
                                        .find(|(s, e, _, _)| vis_idx >= *s && vis_idx <= *e)
                                {
                                    let target_col = (*hcol).min(b.lines[line_idx].len());
                                    if b.lines[line_idx].is_char_boundary(target_col) {
                                        b.snapshot_undo();
                                        b.lines[line_idx].insert_str(target_col, htext);
                                        b.cursor_col = target_col + htext.len();
                                        b.clear_selection();
                                        b.dirty = true;
                                        b.inlay_hints.retain(|ih| !(ih.line == line_idx && ih.col == *hcol));
                                        b.refresh_derived();
                                        wb.status_toast = Some(format!("Inserted \"{htext}\""));
                                        inserted_hint = true;
                                    }
                                }
                                if !inserted_hint {
                                    let mut removed = 0usize;
                                    for &(s, e) in &click_syn_spans {
                                        if vis_idx >= e {
                                            removed += e - s;
                                        } else if vis_idx > s {
                                            removed += vis_idx - s;
                                        }
                                    }
                                    let src_col = vis_idx.saturating_sub(removed).min(b.lines[line_idx].len());
                                    if ev.click_count >= 3 {
                                        b.select_line(line_idx);
                                        wb.selecting = false;
                                    } else if ev.click_count == 2 {
                                        b.cursor_col = src_col;
                                        b.clamp_cursor();
                                        b.select_word_at(line_idx, b.cursor_col);
                                        wb.selecting = false;
                                    } else if ev.modifiers.shift {
                                        if b.sel_anchor.is_none() {
                                            b.sel_anchor = Some((b.cursor_line, b.cursor_col));
                                        }
                                        b.cursor_col = src_col;
                                        b.clamp_cursor();
                                        wb.selecting = true;
                                    } else {
                                        b.cursor_col = src_col;
                                        b.clamp_cursor();
                                        b.sel_anchor = Some((line_idx, b.cursor_col));
                                        wb.selecting = true;
                                    }
                                }
                            }
                            if inserted_hint {
                                wb.last_edit_at = Some(Instant::now());
                                wb.notify_lsp_change();
                                wb.selecting = false;
                            }
                            wb.completions.clear();
                            wb.completion_index = 0;
                            wb.terminal_focused = false;
                            wb.output_focused = false;
                            wb.context_menu = None;
                            wb.editor_ctx_menu = None;
                            wb.clear_hover();
                            wb.clear_explorer_inline_edit();
                            if let Some(p) = wb.editor.as_ref().and_then(|e| e.path.clone()) {
                                wb.selected_tree_path = Some(p);
                            }
                            wb.cursor_blink_on = true;
                            wb.cursor_blink_at = Instant::now();
                            cx.notify();
                        }),
                    )
                    // Thin left-edge cursor-line indicator (no noisy full-line wash!).
                    .when(is_cursor_line, |el| el.child(div().absolute().left_0().top_0().bottom_0().w(px(2.0)).bg(t.accent)))
                    // Diagnostic left-gutter underline bar
                    .when(has_error || has_warn, |el| {
                        el.child(div().absolute().left(px(self.s(2.0))).top_0().bottom_0().w(px(2.0)).bg(if has_error { t.diag_error } else { t.diag_warn }))
                    })
                    .child(
                        div()
                            .w(px(gutter_w))
                            .pr(px(self.s(10.0)))
                            .flex()
                            .justify_end()
                            .font_family(SharedString::from(self.config.font_family.clone()))
                            .text_size(px(font_sz - 1.0))
                            .text_color(if is_cursor_line { t.accent } else { t.line_number })
                            .child((line_idx + 1).to_string()),
                    )
                    .child(code_row),
            );
        }

        // Sticky Scroll overlay pinned at top of editor after scrolling past a scope header!
        let sticky_overlay = (!sticky.is_empty()).then(|| {
            let mut box_el = div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .bg(t.editor_bg)
                .shadow(vec![BoxShadow {
                    color: rgba(0x00000050).into(),
                    offset: point(px(0.0), px(3.0)),
                    blur_radius: px(8.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .flex()
                .flex_col();
            for scope in sticky {
                let target_line = scope.header_line;
                box_el = box_el.child(
                    div()
                        .id(("sticky-scope", target_line))
                        .cursor_pointer()
                        .h(px(self.s(22.0)))
                        .flex()
                        .items_center()
                        .hover(|d| d.bg(t.list_hover))
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            if let Some(b) = &mut wb.editor {
                                b.scroll_line = target_line as f32;
                                b.cursor_line = target_line;
                            }
                            cx.notify();
                        }))
                        .child(
                            div()
                                .w(px(gutter_w))
                                .pr(px(self.s(10.0)))
                                .flex()
                                .justify_end()
                                .text_size(px(font_sz - 1.0))
                                .text_color(t.line_number)
                                .child((target_line + 1).to_string()),
                        )
                        .child(
                            div()
                                .pl(px(self.s(12.0)))
                                .flex()
                                .text_size(px(font_sz))
                                .children(tokenize_line(&scope.header_text).into_iter().map(|tok| {
                                    let kind = tok.kind;
                                    div()
                                        .whitespace_nowrap()
                                        .text_color(self.token_color(kind))
                                        .when(Self::token_is_italic(kind), |el| el.italic())
                                        .child(tok.text)
                                })),
                        ),
                );
            }
            box_el
        });

        // Isolated Finder widget (top-right inside editor) — stays open across files until closed.
        let find_bar = buf.find_open.then(|| {
            let status = buf.find_status();
            let cs = buf.find_case_sensitive;
            let q = &buf.find_query;
            let fcur = buf.find_cursor.min(q.len());
            let fcur = if q.is_char_boundary(fcur) { fcur } else { q.len() };
            let (q_before, q_after) = q.split_at(fcur);
            let q_before = q_before.to_owned();
            let q_after = q_after.to_owned();
            let q_empty = q.is_empty();
            let q_focused = buf.find_focused;
            let q_sel_all = buf.find_select_all;
            div()
                .id("finder-widget")
                .absolute()
                .top(px(self.s(8.0)))
                .right(px(self.s(14.0)))
                .px(px(self.s(10.0)))
                .py(px(self.s(6.0)))
                .rounded(px(self.s(8.0)))
                .bg(t.elevated_bg)
                .shadow(vec![BoxShadow { color: rgba(0x00000066).into(), offset: point(px(0.0), px(6.0)), blur_radius: px(16.0), spread_radius: px(0.0), inset: false }])
                .flex()
                .items_center()
                .gap(px(self.s(8.0)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|wb, _, _, cx| {
                        cx.stop_propagation();
                        wb.terminal_focused = false;
                        wb.ext_search_focused = false;
                        wb.context_menu = None;
                        wb.clear_explorer_inline_edit();
                        if let Some(b) = &mut wb.editor {
                            b.find_focused = true;
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("finder-input")
                        .min_w(px(self.s(164.0)))
                        .max_w(px(self.s(260.0)))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .cursor_text()
                        .px(px(self.s(6.0)))
                        .py(px(self.s(3.0)))
                        .rounded(px(self.s(4.0)))
                        .bg(t.input_bg)
                        .flex()
                        .items_center()
                        .text_size(px(self.s(12.0)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|wb, _, _, cx| {
                                cx.stop_propagation();
                                wb.terminal_focused = false;
                                wb.ext_search_focused = false;
                                wb.context_menu = None;
                                wb.clear_explorer_inline_edit();
                                if let Some(b) = &mut wb.editor {
                                    b.find_focused = true;
                                    b.find_select_all = false;
                                    b.find_cursor = b.find_query.len();
                                }
                                cx.notify();
                            }),
                        )
                        .child(if q_empty {
                            div()
                                .flex()
                                .items_center()
                                .text_color(t.fg_muted)
                                .when(q_focused, |el| el.child(div().w(px(1.5)).h(px(self.s(13.0))).mr(px(2.0)).bg(t.accent)))
                                .child("Find…")
                        } else if q_sel_all {
                            div()
                                .px(px(2.0))
                                .rounded(px(2.0))
                                .bg(t.selection)
                                .text_color(t.fg)
                                .child(format!("{q_before}{q_after}"))
                        } else {
                            div()
                                .flex()
                                .items_center()
                                .text_color(t.fg)
                                .when(!q_before.is_empty(), |el| el.child(div().flex_none().whitespace_nowrap().child(q_before)))
                                .when(q_focused && self.cursor_blink_on, |el| el.child(div().flex_none().w(px(1.5)).h(px(self.s(13.0))).bg(t.accent)))
                                .when(!q_after.is_empty(), |el| el.child(div().flex_none().whitespace_nowrap().child(q_after)))
                        }),
                )
                .child(div().text_size(px(self.s(11.0))).text_color(if status == "No results" { t.diag_error } else { t.fg_muted }).child(status))
                .child(
                    div()
                        .id("find-case")
                        .cursor_pointer()
                        .px(px(self.s(4.0)))
                        .rounded(px(self.s(3.0)))
                        .bg(if cs { t.accent_dim } else { rgba(0x00000000) })
                        .text_size(px(self.s(11.0)))
                        .text_color(if cs { t.accent } else { t.fg_muted })
                        .child("Aa")
                        .on_click(cx.listener(|wb, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(b) = &mut wb.editor {
                                b.toggle_find_case();
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("find-prev")
                        .cursor_pointer()
                        .text_size(px(self.s(12.0)))
                        .text_color(t.fg_muted)
                        .child("↑")
                        .on_click(cx.listener(|wb, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(b) = &mut wb.editor {
                                b.find_prev();
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("find-next")
                        .cursor_pointer()
                        .text_size(px(self.s(12.0)))
                        .text_color(t.fg_muted)
                        .child("↓")
                        .on_click(cx.listener(|wb, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(b) = &mut wb.editor {
                                b.find_next();
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("find-close")
                        .cursor_pointer()
                        .text_size(px(self.s(12.0)))
                        .text_color(t.fg_muted)
                        .child("✕")
                        .on_click(cx.listener(|wb, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(b) = &mut wb.editor {
                                b.close_find();
                            }
                            cx.notify();
                        })),
                )
        });

        // Shared dynamic editor viewport metrics so all popups stay strictly inside the window at any size.
        let vp_sz = window.viewport_size();
        let vp_w_cur = f32::from(vp_sz.width);
        let vp_h_cur = f32::from(vp_sz.height);
        let sidebar_w_cur = if self.config.sidebar_visible && (self.workspace.is_some() || self.editor.is_some()) {
            self.s(self.config.sidebar_width) + 6.0
        } else {
            0.0
        };
        let editor_w_cur = (vp_w_cur - sidebar_w_cur).max(self.s(220.0));
        let bottom_h_cur = if self.bottom_open { self.s(self.config.bottom_height) } else { 0.0 };
        let status_h_cur = if self.config.status_bar_visible { self.s(22.0) } else { 0.0 };
        let popup_left_base = (gutter_w + self.s(10.0)).min((editor_w_cur - self.s(140.0)).max(self.s(8.0)));
        let popup_max_w = (editor_w_cur - popup_left_base - self.s(16.0)).clamp(self.s(140.0), self.s(820.0));
        let popup_bottom_limit = (vp_h_cur - self.s(36.0) - status_h_cur - bottom_h_cur - self.s(8.0)).max(self.s(64.0));

        // Hover tooltip / diagnostic hover popup / completions / code actions popups.
        let diag_hover_card = self.hovered_diag_line.and_then(|dline| {
            let ds = diag_by_line.get(&dline)?;
            if ds.is_empty() {
                return None;
            }
            let codelens_above = main_lines.iter().filter(|&&ml| ml >= start && ml <= dline).count() as f32 * self.s(18.0);
            let line_top = top_pad + codelens_above + (dline.saturating_sub(start)) as f32 * line_h;
            let row_y = line_top + line_h + self.s(2.0);
            let max_w = popup_max_w.min(self.s(620.0));
            let avail_below = (popup_bottom_limit - row_y).max(0.0);
            let top = if avail_below >= self.s(84.0) || avail_below >= line_top {
                row_y.min((popup_bottom_limit - self.s(44.0)).max(self.s(8.0)))
            } else {
                (line_top - self.s(96.0)).max(self.s(8.0))
            };
            let max_h = if top >= row_y {
                avail_below.clamp(self.s(44.0), (popup_bottom_limit * 0.55).max(self.s(120.0)))
            } else {
                (line_top - self.s(8.0)).clamp(self.s(44.0), (popup_bottom_limit * 0.55).max(self.s(120.0)))
            };
            Some(
                div()
                    .absolute()
                    .top(px(top))
                    .left(px(popup_left_base))
                    .max_w(px(max_w))
                    .max_h(px(max_h))
                    .overflow_hidden()
                    .px(px(self.s(10.0)))
                    .py(px(self.s(7.0)))
                    .rounded(px(self.s(7.0)))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .bg(t.elevated_bg)
                    .shadow(vec![BoxShadow {
                        color: rgba(0x00000088).into(),
                        offset: point(px(0.0), px(8.0)),
                        blur_radius: px(22.0),
                        spread_radius: px(0.0),
                        inset: false,
                    }])
                    .flex()
                    .flex_col()
                    .gap(px(self.s(4.0)))
                    .children(ds.iter().map(|d| {
                        let is_err = d.severity == 1;
                        let msg = d.message.lines().take(3).collect::<Vec<_>>().join(" ");
                        let label = match &d.code {
                            Some(code) => format!("{msg} [{code}]"),
                            None => msg,
                        };
                        let rel = d.related.first().cloned();
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(self.s(2.0)))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_start()
                                    .gap(px(self.s(7.0)))
                                    .child(
                                        div()
                                            .flex_none()
                                            .mt(px(self.s(5.0)))
                                            .size(px(self.s(6.0)))
                                            .rounded_full()
                                            .bg(if is_err { t.diag_error } else { t.diag_warn }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(px(self.s(11.5)))
                                            .line_height(px(self.s(16.0)))
                                            .text_color(if is_err { t.diag_error } else { t.diag_warn })
                                            .child(label),
                                    ),
                            )
                            .when_some(rel, |el, r| {
                                el.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .pl(px(self.s(13.0)))
                                        .text_size(px(self.s(10.5)))
                                        .line_height(px(self.s(14.5)))
                                        .text_color(t.fg_muted)
                                        .child(r),
                                )
                            })
                    })),
            )
        });

        let code_actions_card = (self.code_actions_open && self.overlay == OverlayMode::None && !self.code_actions.is_empty()).then(|| {
            let codelens_above = main_lines.iter().filter(|&&ml| ml >= start && ml <= buf.cursor_line).count() as f32 * self.s(18.0);
            let line_top = top_pad + codelens_above + buf.cursor_line.saturating_sub(start) as f32 * line_h;
            let top = (line_top + line_h + self.s(2.0)).min((popup_bottom_limit - self.s(60.0)).max(self.s(8.0))).max(self.s(8.0));
            let ca_max_w = popup_max_w.min(self.s(520.0));
            let ca_min_w = self.s(220.0).min(ca_max_w);
            let items = self.code_actions.clone();
            let active_idx = self.code_action_index;
            div()
                .id("code-actions-popup")
                .absolute()
                .top(px(top))
                .left(px(popup_left_base))
                .min_w(px(ca_min_w))
                .max_w(px(ca_max_w))
                .max_h(px((popup_bottom_limit - top).max(self.s(60.0))))
                .overflow_hidden()
                .py(px(self.s(4.0)))
                .rounded(px(self.s(7.0)))
                .border_1()
                .border_color(rgba(0xffffff1a))
                .bg(t.elevated_bg)
                .shadow(vec![BoxShadow {
                    color: rgba(0x00000099).into(),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(items.into_iter().enumerate().map(|(idx, act)| {
                    let selected = idx == active_idx;
                    let title = act.title.clone();
                    div()
                        .id(("code-action-row", idx))
                        .w_full()
                        .min_w_0()
                        .cursor_pointer()
                        .px(px(self.s(10.0)))
                        .py(px(self.s(5.0)))
                        .bg(if selected { t.list_active } else { rgba(0x00000000) })
                        .hover(|d| d.bg(t.list_hover))
                        .flex()
                        .items_center()
                        .gap(px(self.s(8.0)))
                        .text_size(px(self.s(12.0)))
                        .text_color(t.fg)
                        .child(div().flex_none().text_color(t.accent).child("💡"))
                        .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(title))
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            wb.code_actions_open = false;
                            if !act.edits.is_empty() {
                                let enc = wb.lsp.as_ref().map(|c| c.position_encoding()).unwrap_or(crate::lsp::PositionEncoding::Utf16);
                                wb.apply_text_edits(&act.edits, enc);
                                wb.status_toast = Some(format!("Applied: {}", act.title));
                            } else if let Some(cmd) = &act.command {
                                wb.status_toast = Some(format!("Command: {cmd}"));
                            }
                            cx.notify();
                        }))
                }))
        });

        let hover_card = self.hover_text.as_ref().filter(|_| self.overlay == OverlayMode::None).map(|text| {
            let (hline, hcol) = self.hover_pos.unwrap_or((buf.cursor_line, 0));
            let codelens_above = main_lines.iter().filter(|&&ml| ml >= start && ml <= hline).count() as f32 * self.s(18.0);
            let line_top = top_pad + codelens_above + (hline.saturating_sub(start)) as f32 * line_h;
            let editor_w = editor_w_cur;
            let avail_h = (popup_bottom_limit - self.s(4.0)).max(self.s(120.0));
            let max_card_h = (avail_h * 0.68).clamp(self.s(120.0), self.s(520.0));
            let max_card_w = popup_max_w;
            // Flush against the hovered line (zero dead gap!) so the mouse enters the card smoothly.
            let space_below = (popup_bottom_limit - (line_top + line_h)).max(0.0);
            let top = if space_below >= self.s(140.0) || space_below >= line_top {
                line_top + line_h
            } else {
                (line_top - max_card_h).max(self.s(4.0))
            };
            let eff_max_h = if top >= line_top + line_h {
                space_below.clamp(self.s(80.0), max_card_h)
            } else {
                (line_top - self.s(4.0)).clamp(self.s(80.0), max_card_h)
            };
            let approx_x = popup_left_base + (hcol.min(10) as f32 * self.s(6.5));
            let left = approx_x.min((editor_w - max_card_w - self.s(16.0)).max(popup_left_base)).max(popup_left_base);

            let blocks = parse_hover_blocks(text);
            enum HoverItem {
                Header(String),
                Code(String),
                Paragraph(String),
                Divider,
            }
            let mut items: Vec<HoverItem> = Vec::new();
            let mut seen_code = false;
            for block in blocks {
                match block {
                    HoverBlock::Divider => items.push(HoverItem::Divider),
                    HoverBlock::Code(code_lines) => {
                        let is_module_header = !seen_code
                            && code_lines.len() == 1
                            && code_lines[0].contains("::")
                            && !code_lines[0].contains(' ');
                        seen_code = true;
                        for cl in code_lines {
                            if is_module_header {
                                items.push(HoverItem::Header(cl));
                            } else {
                                items.push(HoverItem::Code(cl));
                            }
                        }
                    }
                    HoverBlock::Paragraph(para) => items.push(HoverItem::Paragraph(para)),
                }
            }
            let total_items = items.len();
            let max_scroll = total_items.saturating_sub(2);
            let scroll_off = self.hover_scroll.min(max_scroll);
            let italic_family = self.italic_font_family.clone();
            let h_font_norm = Font {
                family: SharedString::from(self.config.font_family.clone()),
                style: FontStyle::Normal,
                ..Font::default()
            };
            let h_font_ital = Font {
                family: SharedString::from(italic_family),
                style: FontStyle::Italic,
                ..Font::default()
            };

            let rendered_items: Vec<gpui::AnyElement> = items
                .into_iter()
                .skip(scroll_off)
                .map(|item| match item {
                    HoverItem::Divider => div().w_full().h(px(1.0)).my(px(self.s(3.0))).bg(rgba(0xffffff1a)).into_any_element(),
                    HoverItem::Header(h) => div()
                        .w_full()
                        .min_w_0()
                        .font_family(SharedString::from(self.config.font_family.clone()))
                        .text_size(px(self.s(11.5)))
                        .text_color(t.fg_muted)
                        .child(h)
                        .into_any_element(),
                    HoverItem::Code(cl) => {
                        let toks = tokenize_line(&cl);
                        let mut vis = String::new();
                        let mut runs: Vec<TextRun> = Vec::new();
                        for tok in toks {
                            if tok.text.is_empty() {
                                continue;
                            }
                            let is_it = Self::token_is_italic(tok.kind);
                            let col = self.token_color(tok.kind);
                            vis.push_str(&tok.text);
                            runs.push(TextRun {
                                len: tok.text.len(),
                                font: if is_it { h_font_ital.clone() } else { h_font_norm.clone() },
                                color: col.into(),
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            });
                        }
                        div()
                            .w_full()
                            .min_w_0()
                            .font_family(SharedString::from(self.config.font_family.clone()))
                            .text_size(px(self.s(12.0)))
                            .line_height(px(self.s(17.0)))
                            .text_color(t.fg)
                            .child(if vis.is_empty() {
                                StyledText::new(SharedString::from(" "))
                            } else {
                                StyledText::new(SharedString::from(vis)).with_runs(runs)
                            })
                            .into_any_element()
                    }
                    HoverItem::Paragraph(para) => {
                        let (plain, hls) = render_inline_code_runs(&para, t.fg, rgba(0xffffff16));
                        div()
                            .w_full()
                            .min_w_0()
                            .font_family(SharedString::from(self.config.font_family.clone()))
                            .mt(px(self.s(2.0)))
                            .text_size(px(self.s(12.0)))
                            .line_height(px(self.s(17.5)))
                            .text_color(t.fg)
                            .child(StyledText::new(SharedString::from(plain)).with_highlights(hls))
                            .into_any_element()
                    }
                })
                .collect();

            let show_scrollbar = total_items > 4 && (scroll_off > 0 || total_items > 8);
            let thumb_top_frac = if max_scroll == 0 { 0.0 } else { scroll_off as f32 / max_scroll as f32 };
            div()
                .id("lsp-hover-card")
                .occlude()
                .absolute()
                .top(px(top))
                .left(px(left))
                .min_w(px(self.s(220.0).min(max_card_w)))
                .max_w(px(max_card_w))
                .max_h(px(eff_max_h))
                .overflow_hidden()
                .px(px(self.s(12.0)))
                .py(px(self.s(8.0)))
                .rounded(px(self.s(7.0)))
                .border_1()
                .border_color(rgba(0xffffff1a))
                .bg(t.elevated_bg)
                .shadow(vec![BoxShadow {
                    color: rgba(0x00000099).into(),
                    offset: point(px(0.0), px(10.0)),
                    blur_radius: px(28.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .flex()
                .flex_col()
                .gap(px(self.s(2.0)))
                .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                    wb.hover_card_hovered = *hovered;
                    if *hovered {
                        wb.hover_clear_at = None;
                        wb.hover_pending = None;
                    } else {
                        wb.hover_clear_at = Some(Instant::now());
                    }
                    cx.notify();
                }))
                .on_scroll_wheel(cx.listener(move |wb, ev: &ScrollWheelEvent, _, cx| {
                    cx.stop_propagation();
                    let dy = match ev.delta {
                        gpui::ScrollDelta::Lines(p) => -p.y.round() as isize,
                        gpui::ScrollDelta::Pixels(p) => -(f32::from(p.y) / 20.0).round() as isize,
                    };
                    if dy == 0 {
                        return;
                    }
                    wb.hover_scroll = (wb.hover_scroll as isize + dy).clamp(0, max_scroll as isize) as usize;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(rendered_items)
                .when(show_scrollbar, |el| {
                    let bar_h = self.s(36.0);
                    let track_h = (eff_max_h - self.s(16.0) - bar_h).max(0.0);
                    el.child(
                        div()
                            .absolute()
                            .right(px(self.s(3.0)))
                            .top(px(self.s(8.0) + thumb_top_frac * track_h))
                            .w(px(3.0))
                            .h(px(bar_h))
                            .rounded_full()
                            .bg(rgba(0xffffff28)),
                    )
                })
        });

        let (comp_pref_start, comp_pref) = {
            let line = &buf.lines[buf.cursor_line];
            let (ps, p) = word_prefix_at(line, buf.cursor_col);
            (ps, p.to_owned())
        };
        let filtered_comp_idxs = filtered_completion_indices(&self.completions, &comp_pref);
        let completion_card = (!filtered_comp_idxs.is_empty() && !buf.find_focused && self.overlay == OverlayMode::None).then(|| {
            let vis_rows = 12usize;
            let total_c = filtered_comp_idxs.len();
            let active_idx = self.completion_index.min(total_c - 1);
            let scroll_start = self.completion_scroll.min(total_c.saturating_sub(vis_rows));
            let card_w = self.s(360.0);
            let row_h_c = self.s(22.0);
            let shown_rows = total_c.min(vis_rows);
            let card_h = shown_rows as f32 * row_h_c + self.s(8.0);
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width);
            let vp_h = f32::from(vp.height);
            let side_w = if self.config.sidebar_visible { self.s(self.config.sidebar_width) + 6.0 } else { 0.0 };
            let ed_w = (vp_w - side_w).max(card_w + 16.0);
            let bottom_h = if self.bottom_open { self.s(220.0) } else { 0.0 };
            let ed_h = (vp_h - self.s(38.0) - bottom_h).max(160.0);
            let (ax, ay) = cursor_anchor.unwrap_or((gutter_w + self.s(16.0), self.s(64.0)));
            let left = ax.min((ed_w - card_w - 10.0).max(8.0)).max(8.0);
            let top = if ay + card_h <= ed_h - 6.0 {
                ay + 2.0
            } else {
                (ay - line_h - card_h - 2.0).max(6.0)
            };

            div()
                .id("suggest-widget")
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(card_w))
                .p(px(self.s(4.0)))
                .rounded(px(self.s(6.0)))
                .bg(t.elevated_bg)
                .shadow(vec![BoxShadow {
                    color: rgba(0x00000099).into(),
                    offset: point(px(0.0), px(8.0)),
                    blur_radius: px(24.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_scroll_wheel(cx.listener(move |wb, ev: &ScrollWheelEvent, _, cx| {
                    cx.stop_propagation();
                    let dy = match ev.delta {
                        gpui::ScrollDelta::Lines(p) => -p.y.round() as isize,
                        gpui::ScrollDelta::Pixels(p) => -(f32::from(p.y) / 22.0).round() as isize,
                    };
                    if dy == 0 {
                        return;
                    }
                    let max_s = total_c.saturating_sub(vis_rows);
                    wb.completion_scroll = (wb.completion_scroll as isize + dy).clamp(0, max_s as isize) as usize;
                    cx.notify();
                }))
                .children(filtered_comp_idxs.iter().enumerate().skip(scroll_start).take(vis_rows).map(|(row_i, &ci)| {
                    let item = &self.completions[ci];
                    let insert = item.insert_text.clone();
                    let is_sel = row_i == active_idx;
                    let (kind_glyph, kind_color) = completion_kind_badge(item.kind, t);
                    let match_ranges = fuzzy_match_ranges(&item.label, &comp_pref);
                    let hl: Vec<(std::ops::Range<usize>, HighlightStyle)> = match_ranges
                        .into_iter()
                        .map(|r| {
                            (
                                r,
                                HighlightStyle {
                                    color: Some(rgba(0x4fc1ffff).into()),
                                    font_weight: Some(gpui::FontWeight::SEMIBOLD),
                                    ..Default::default()
                                },
                            )
                        })
                        .collect();
                    div()
                        .id(("comp-item", row_i))
                        .cursor_pointer()
                        .h(px(row_h_c))
                        .px(px(self.s(6.0)))
                        .rounded(px(self.s(4.0)))
                        .bg(if is_sel { t.list_active } else { rgba(0x00000000) })
                        .hover(|d| d.bg(t.list_hover))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(self.s(8.0)))
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(b) = &mut wb.editor {
                                let line = &mut b.lines[b.cursor_line];
                                if comp_pref_start <= b.cursor_col && line.is_char_boundary(comp_pref_start) && line.is_char_boundary(b.cursor_col) {
                                    b.snapshot_undo();
                                    let line = &mut b.lines[b.cursor_line];
                                    line.replace_range(comp_pref_start..b.cursor_col, &insert);
                                    b.cursor_col = comp_pref_start + insert.len();
                                    b.dirty = true;
                                    b.refresh_derived();
                                }
                            }
                            wb.last_edit_at = Some(Instant::now());
                            wb.completions.clear();
                            wb.completion_index = 0;
                            wb.completion_scroll = 0;
                            wb.completion_navigated = false;
                            wb.notify_lsp_change();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(self.s(6.0)))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex_none()
                                        .w(px(self.s(14.0)))
                                        .h(px(self.s(14.0)))
                                        .rounded(px(self.s(3.0)))
                                        .bg(Rgba { r: kind_color.r, g: kind_color.g, b: kind_color.b, a: 0.18 })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(self.s(9.5)))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(kind_color)
                                        .child(kind_glyph),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px(self.s(12.0)))
                                        .text_color(if is_sel { t.fg } else { t.fg_muted })
                                        .child(StyledText::new(SharedString::from(item.label.clone())).with_highlights(hl)),
                                ),
                        )
                        .when_some(item.detail.clone(), |el, det| {
                            el.child(
                                div()
                                    .flex_none()
                                    .max_w(px(self.s(130.0)))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(self.s(10.5)))
                                    .text_color(t.fg_muted)
                                    .child(det),
                            )
                        })
                }))
        });

        let total_f = buf.lines.len().max(1) as f32;
        let max_scroll_f = buf.lines.len().saturating_sub(1).max(1) as f32;
        let ratio = if buf.lines.len() <= 1 {
            0.5
        } else if buf.scroll_line > 0.0 {
            (buf.scroll_line / max_scroll_f).clamp(0.0, 1.0)
        } else {
            (buf.cursor_line as f32 / (total_f - 1.0).max(1.0)).clamp(0.0, 1.0)
        };
        let overview_indicator = div()
            .absolute()
            .right_0()
            .top(relative(ratio * 0.94 + 0.03))
            .w(px(self.s(12.0)))
            .h(px(self.s(1.5)))
            .bg(t.git_added);

        div()
            .id("editor-container")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(t.editor_bg)
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_scroll_wheel(cx.listener(|wb, ev: &ScrollWheelEvent, _, cx| {
                // Never scroll the editor when Command Palette / Quick Open overlay is open.
                if wb.overlay != OverlayMode::None {
                    return;
                }
                wb.clear_hover();
                if let Some(b) = &mut wb.editor {
                    let dy = match ev.delta {
                        gpui::ScrollDelta::Lines(p) => -p.y * 3.0,
                        gpui::ScrollDelta::Pixels(p) => -f32::from(p.y) / 22.0,
                    };
                    let max_scroll = b.lines.len().saturating_sub(1) as f32;
                    b.scroll_line = (b.scroll_line + dy).clamp(0.0, max_scroll);
                    cx.notify();
                }
            }))
            .child(rows)
            .child(overview_indicator)
            .children(sticky_overlay)
            .children(find_bar)
            .children(diag_hover_card)
            .children(code_actions_card)
            .children(hover_card)
            .children(completion_card)
    }

    fn render_ext_icon(&self, ext: &ExtensionInfo, raw_sz: f32, raw_rad: f32) -> gpui::AnyElement {
        let sz = self.s(raw_sz);
        let rad = self.s(raw_rad);
        if let Some(ip) = ext.icon_path.clone() {
            return gpui::img(ip).size(px(sz)).rounded(px(rad)).flex_none().into_any_element();
        }
        // Built-in `Rust Syntax`: crisp multi-color `{R}` syntax-token badge matching VS Code's icon style.
        if ext.id == "builtin.rust-syntax" {
            let font_sz = self.s(raw_sz * 0.36);
            return div()
                .flex_none()
                .size(px(sz))
                .rounded(px(rad))
                .bg(rgba(0x1b2028ff))
                .border_1()
                .border_color(rgba(0xf4843044))
                .flex()
                .items_center()
                .justify_center()
                .font_family(SharedString::from(self.config.font_family.clone()))
                .text_size(px(font_sz))
                .font_weight(gpui::FontWeight::BOLD)
                .child(div().text_color(rgba(0x89ddffff)).child("{"))
                .child(div().text_color(rgba(0xf48430ff)).child("R"))
                .child(div().text_color(rgba(0xc3e88dff)).child("}"))
                .into_any_element();
        }
        // Built-in Themes: live mini editor-window swatch using each theme's real palette colors.
        if let Some(preset) = &ext.preset {
            let p = ThemePalette::from_name(preset, &self.config.color_overrides);
            let bar_h = self.s((raw_sz * 0.085).max(2.0));
            let gap = self.s((raw_sz * 0.085).max(2.0));
            let pad = self.s((raw_sz * 0.14).max(3.0));
            return div()
                .flex_none()
                .size(px(sz))
                .rounded(px(rad))
                .overflow_hidden()
                .bg(p.editor_bg)
                .border_1()
                .border_color(rgba(0xffffff22))
                .flex()
                .child(div().w(px((sz * 0.28).round())).h_full().bg(p.sidebar_bg))
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .p(px(pad))
                        .flex()
                        .flex_col()
                        .justify_center()
                        .gap(px(gap))
                        .child(div().w(relative(0.85)).h(px(bar_h)).rounded_full().bg(p.syn_number))
                        .child(div().w(relative(0.65)).h(px(bar_h)).rounded_full().bg(p.syn_func))
                        .child(div().w(relative(0.92)).h(px(bar_h)).rounded_full().bg(p.syn_string))
                        .child(div().w(relative(0.5)).h(px(bar_h)).rounded_full().bg(p.accent)),
                )
                .into_any_element();
        }
        let monogram = ext.name.chars().next().unwrap_or('E').to_uppercase().to_string();
        let t = &self.theme;
        div()
            .flex_none()
            .size(px(sz))
            .rounded(px(rad))
            .bg(t.input_bg)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(self.s(raw_sz * 0.42)))
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(if ext.active { t.accent } else { t.fg_muted })
            .child(monogram)
            .into_any_element()
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = &self.theme;
        let w = self.s(self.config.sidebar_width);

        if self.sidebar_tab == SidebarTab::Extensions {
            let q = self.ext_query.to_lowercase();
            let all_ext_count = self.extensions.iter().filter(|e| !e.is_theme).count();
            let all_theme_count = self.extensions.iter().filter(|e| e.is_theme).count();
            let want_themes = self.ext_filter == ExtFilter::Themes;
            let filtered: Vec<&ExtensionInfo> = self
                .extensions
                .iter()
                .filter(|e| e.is_theme == want_themes)
                .filter(|e| {
                    q.is_empty()
                        || e.name.to_lowercase().contains(&q)
                        || e.publisher.to_lowercase().contains(&q)
                        || e.id.to_lowercase().contains(&q)
                })
                .collect();
            let total_ext = filtered.len();
            let ext_start = self.ext_scroll.min(total_ext.saturating_sub(14));
            let updates_snap = self.ext_updates.lock().unwrap().clone();
            let is_checking = *self.ext_checking.lock().unwrap();
            let can_install_query = {
                let qt = self.ext_query.trim();
                qt.contains('.') && !qt.contains(' ') && !self.extensions.iter().any(|e| e.id.eq_ignore_ascii_case(qt))
            };
            let check_ids: Vec<(String, String)> = self
                .extensions
                .iter()
                .filter(|e| !e.is_builtin)
                .map(|e| (e.id.clone(), e.version.clone()))
                .collect();
            let ra_ok = find_rust_analyzer().is_some();
            let tab_btn = |id: &'static str, label: String, active: bool| {
                div()
                    .id(id)
                    .cursor_pointer()
                    .flex_1()
                    .py(px(self.s(5.0)))
                    .rounded(px(self.s(5.0)))
                    .bg(if active { t.list_active } else { rgba(0x00000000) })
                    .hover(|d| d.bg(t.list_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(self.s(11.0)))
                    .font_weight(if active { gpui::FontWeight::MEDIUM } else { gpui::FontWeight::NORMAL })
                    .text_color(if active { t.accent } else { t.fg_muted })
                    .child(label)
            };
            let caret = |on: bool| -> Div {
                if on {
                    div().flex_none().w(px(1.5)).h(px(self.s(12.0))).bg(t.accent)
                } else {
                    div().flex_none().w(px(1.5)).h(px(self.s(12.0)))
                }
            };
            return div()
                .id("right-explorer-panel")
                .w(px(w))
                .h_full()
                .flex_none()
                .bg(t.sidebar_bg)
                .flex()
                .flex_col()
                .child(
                    div()
                        .h(px(self.s(38.0)))
                        .px(px(self.s(14.0)))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(self.s(11.5))).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg).child("EXTENSIONS"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(self.s(2.0)))
                                .child(
                                    div()
                                        .id("ext-check-updates")
                                        .cursor_pointer()
                                        .size(px(self.s(22.0)))
                                        .rounded(px(self.s(5.0)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|d| d.bg(t.list_hover))
                                        .child(gpui::svg().path("refresh.svg").size(px(self.s(13.0))).text_color(if is_checking { t.accent } else { t.fg_muted }))
                                        .on_click(cx.listener(move |wb, _, _, cx| {
                                            wb.check_extension_updates(check_ids.clone(), cx);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("ext-back-exp")
                                        .cursor_pointer()
                                        .size(px(self.s(22.0)))
                                        .rounded(px(self.s(5.0)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .hover(|d| d.bg(t.list_hover))
                                        .child(gpui::svg().path("close.svg").size(px(self.s(12.0))).text_color(t.fg_muted))
                                        .on_click(cx.listener(|wb, _, _, cx| {
                                            wb.sidebar_tab = SidebarTab::Explorer;
                                            wb.ext_search_focused = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("ext-search-box")
                        .mx(px(self.s(12.0)))
                        .mb(px(self.s(8.0)))
                        .px(px(self.s(8.0)))
                        .h(px(self.s(28.0)))
                        .rounded(px(self.s(5.0)))
                        .bg(t.input_bg)
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .text_size(px(self.s(12.0)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|wb, _, _, cx| {
                                wb.ext_search_focused = true;
                                wb.cursor_blink_on = true;
                                wb.cursor_blink_at = Instant::now();
                                cx.notify();
                            }),
                        )
                        .map(|el| {
                            if self.ext_query.is_empty() {
                                el.when(self.ext_search_focused, |d| d.child(caret(self.cursor_blink_on)))
                                    .child(div().flex_none().whitespace_nowrap().text_color(t.fg_muted).child("Search or paste id…"))
                            } else {
                                el.child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(self.ext_query.clone()))
                                    .when(self.ext_search_focused, |d| d.child(caret(self.cursor_blink_on)))
                            }
                        }),
                )
                .child(
                    div()
                        .mx(px(self.s(12.0)))
                        .mb(px(self.s(8.0)))
                        .p(px(self.s(2.0)))
                        .rounded(px(self.s(6.0)))
                        .bg(t.input_bg)
                        .flex()
                        .gap(px(self.s(2.0)))
                        .child(
                            tab_btn("ext-tab-ext", format!("Extensions ({all_ext_count})"), self.ext_filter == ExtFilter::Extensions)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.ext_filter = ExtFilter::Extensions;
                                    wb.ext_scroll = 0;
                                    cx.notify();
                                })),
                        )
                        .child(
                            tab_btn("ext-tab-thm", format!("Themes ({all_theme_count})"), self.ext_filter == ExtFilter::Themes)
                                .on_click(cx.listener(|wb, _, _, cx| {
                                    wb.ext_filter = ExtFilter::Themes;
                                    wb.ext_scroll = 0;
                                    cx.notify();
                                })),
                        ),
                )
                .when_some(self.ext_busy_msg.clone(), |el, msg| {
                    el.child(
                        div()
                            .mx(px(self.s(12.0)))
                            .mb(px(self.s(6.0)))
                            .text_size(px(self.s(11.0)))
                            .text_color(t.accent)
                            .child(msg),
                    )
                })
                .when(can_install_query, |el| {
                    let install_id = self.ext_query.trim().to_owned();
                    let label = format!("Install {install_id}");
                    el.child(
                        div()
                            .id("ext-install-query")
                            .cursor_pointer()
                            .mx(px(self.s(12.0)))
                            .mb(px(self.s(6.0)))
                            .px(px(self.s(10.0)))
                            .py(px(self.s(5.0)))
                            .rounded(px(self.s(5.0)))
                            .bg(t.accent_dim)
                            .text_size(px(self.s(11.5)))
                            .text_color(t.accent)
                            .hover(|d| d.bg(t.list_active))
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                wb.run_extension_cli("install", install_id.clone(), cx);
                                cx.notify();
                            }))
                            .child(label),
                    )
                })
                .child(
                    div()
                        .id("ext-list-scroll")
                        .flex_1()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_scroll_wheel(cx.listener(move |wb, ev: &ScrollWheelEvent, _, cx| {
                            cx.stop_propagation();
                            let dy = match ev.delta {
                                gpui::ScrollDelta::Lines(p) => -p.y.round() as isize,
                                gpui::ScrollDelta::Pixels(p) => -(f32::from(p.y) / 28.0).round() as isize,
                            };
                            if dy == 0 {
                                return;
                            }
                            let max_scroll = total_ext.saturating_sub(14);
                            wb.ext_scroll = (wb.ext_scroll as isize + dy).clamp(0, max_scroll as isize) as usize;
                            cx.notify();
                        }))
                        .children(filtered.into_iter().enumerate().skip(ext_start).take(32).map(|(i, ext)| {
                            let ext_id = ext.id.clone();
                            let is_ra = ext.id.eq_ignore_ascii_case("rust-lang.rust-analyzer");
                            let is_sel = self.selected_ext_id.as_deref() == Some(ext.id.as_str());
                            let is_disabled = self.config.is_extension_disabled(&ext.id);
                            let upd_ver = updates_snap.get(&ext.id).and_then(|v| v.clone());
                            let icon_el = self.render_ext_icon(ext, 28.0, 5.0);
                            let subtitle = if is_ra && !is_disabled {
                                format!("{}  •  {}", ext.version, if ra_ok { self.lsp_status.label() } else { "missing in PATH".into() })
                            } else {
                                format!("{}  {}", ext.publisher, ext.version)
                            };
                            div()
                                .id(("sb-ext", i))
                                .cursor_pointer()
                                .px(px(self.s(12.0)))
                                .py(px(self.s(6.0)))
                                .bg(if is_sel { t.list_active } else { rgba(0x00000000) })
                                .hover(|d| d.bg(t.list_hover))
                                .when(is_disabled, |el| el.opacity(0.55))
                                .flex()
                                .items_center()
                                .gap(px(self.s(9.0)))
                                .on_click(cx.listener(move |wb, _, _, cx| {
                                    wb.selected_ext_id = Some(ext_id.clone());
                                    wb.ext_detail_scroll = 0;
                                    wb.ext_search_focused = false;
                                    if let Some(d) = wb.extensions.iter().find(|e| e.id == ext_id).and_then(|e| e.dir.clone()) {
                                        wb.ensure_ext_size_cached(d, cx);
                                    }
                                    cx.notify();
                                }))
                                .child(icon_el)
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(self.s(4.0)))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_size(px(self.s(12.5)))
                                                        .text_color(if ext.active { t.accent } else { t.fg })
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .child(ext.name.clone()),
                                                )
                                                .when(upd_ver.is_some(), |el| {
                                                    el.child(div().flex_none().text_size(px(self.s(10.0))).text_color(t.diag_warn).child(format!("↑ {}", upd_ver.unwrap_or_default())))
                                                })
                                                .when(is_disabled, |el| {
                                                    el.child(div().flex_none().text_size(px(self.s(9.5))).text_color(t.fg_muted).child("off"))
                                                })
                                                .when(is_ra && !is_disabled, |el| {
                                                    el.child(div().flex_none().size(px(self.s(6.0))).rounded_full().bg(if ra_ok { t.accent } else { t.diag_error }))
                                                })
                                                .when(ext.active && !is_disabled && !is_ra, |el| {
                                                    el.child(div().flex_none().size(px(self.s(6.0))).rounded_full().bg(t.accent))
                                                }),
                                        )
                                        .child(div().text_size(px(self.s(10.5))).text_color(t.fg_muted).overflow_hidden().whitespace_nowrap().text_ellipsis().child(subtitle)),
                                )
                        })),
                );
        }

        let root_name = self
            .workspace
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_uppercase())
            .unwrap_or_else(|| "FILES".into());
        let git_map = self.git_status.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let active_path = self.editor.as_ref().and_then(|e| e.path.clone());
        let icon_btn = |id: &'static str, icon: &'static str| {
            div()
                .id(id)
                .cursor_pointer()
                .size(px(self.s(22.0)))
                .rounded(px(self.s(5.0)))
                .flex()
                .items_center()
                .justify_center()
                .hover(|d| d.bg(t.list_hover))
                .child(gpui::svg().path(icon).size(px(self.s(14.0))).text_color(t.fg_muted))
        };

        div()
            .id("right-explorer-panel")
            .w(px(w))
            .h_full()
            .flex_none()
            .bg(t.sidebar_bg)
            .flex()
            .flex_col()
            .on_hover(cx.listener(|wb, hovered: &bool, _, cx| {
                wb.explorer_hovered = *hovered;
                cx.notify();
            }))
            // Single sleek top header matching reference image: folder name (no arrow) + 5 crisp outline icons.
            .child(
                div()
                    .h(px(self.s(38.0)))
                    .px(px(self.s(14.0)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(self.s(6.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(self.s(11.5)))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(t.fg)
                            .child(root_name),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(self.s(2.0)))
                            .child(icon_btn("exp-new-file", "new-file.svg").on_click(cx.listener(|wb, _, _, cx| {
                                if let Some(dir) = wb.active_create_dir() {
                                    wb.start_new_item(dir, false);
                                }
                                cx.notify();
                            })))
                            .child(icon_btn("exp-new-dir", "new-folder.svg").on_click(cx.listener(|wb, _, _, cx| {
                                if let Some(dir) = wb.active_create_dir() {
                                    wb.start_new_item(dir, true);
                                }
                                cx.notify();
                            })))
                            .child(icon_btn("exp-refresh", "refresh.svg").on_click(cx.listener(|wb, _, _, cx| {
                                wb.rebuild_tree();
                                if let Some(root) = wb.workspace.clone() {
                                    wb.refresh_git_async(root, cx);
                                }
                                cx.notify();
                            })))
                            .child(icon_btn("exp-collapse", "collapse-all.svg").on_click(cx.listener(|wb, _, _, cx| {
                                if let Some(root) = wb.workspace.clone() {
                                    wb.expanded_dirs.clear();
                                    wb.expanded_dirs.insert(root);
                                    wb.rebuild_tree();
                                }
                                cx.notify();
                            })))
                            .child(icon_btn("exp-more", "more.svg").on_click(cx.listener(|wb, _, _, cx| {
                                wb.overlay = OverlayMode::CommandPalette;
                                wb.overlay_query.clear();
                                wb.overlay_index = 0;
                                wb.overlay_scroll = 0;
                                cx.notify();
                            }))),
                    ),
            )
            .child({
                let new_slot = self.new_item_is_dir.and_then(|is_dir| self.new_item_slot().map(|(pos, depth)| (pos, depth, is_dir)));
                let build_caret = |on: bool| -> Div {
                    if on {
                        div().flex_none().w(px(1.5)).h(px(self.s(13.0))).bg(t.accent)
                    } else {
                        div().flex_none().w(px(1.5)).h(px(self.s(13.0)))
                    }
                };
                let build_new_item_row = |depth: usize, is_dir: bool| -> gpui::AnyElement {
                    let preview_name = if self.new_item_name.is_empty() {
                        if is_dir { "folder" } else { "file" }
                    } else {
                        self.new_item_name.as_str()
                    };
                    let icon_path = material_icon_path(preview_name, is_dir, false);
                    let placeholder = if is_dir { "new folder…" } else { "new file…" };
                    div()
                        .id("explorer-inline-new-item")
                        .h(px(self.s(22.0)))
                        .pl(px(self.s(14.0 + depth as f32 * 12.0)))
                        .pr(px(self.s(10.0)))
                        .flex()
                        .items_center()
                        .gap(px(self.s(6.0)))
                        .bg(t.list_active)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .map(|el| match icon_path {
                            Some(ip) => el.child(gpui::img(ip).size(px(self.s(15.0))).flex_none()),
                            None => el.child(div().text_size(px(self.s(11.0))).text_color(t.fg_muted).child(if is_dir { "▸" } else { "•" })),
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px(px(self.s(4.0)))
                                .h(px(self.s(18.0)))
                                .rounded(px(self.s(3.0)))
                                .bg(t.input_bg)
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .text_size(px(self.s(12.0)))
                                .map(|el| {
                                    if self.new_item_name.is_empty() {
                                        el.child(build_caret(self.cursor_blink_on))
                                            .child(div().flex_none().whitespace_nowrap().text_color(t.fg_muted).child(placeholder))
                                    } else {
                                        el.child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(self.new_item_name.clone()))
                                            .child(build_caret(self.cursor_blink_on))
                                    }
                                }),
                        )
                        .into_any_element()
                };

                let mut rows: Vec<gpui::AnyElement> = Vec::new();
                let start = self.tree_scroll;
                let end = self.tree.len().min(start + 48);
                if self.tree.is_empty()
                    && let Some((_, depth, is_dir)) = new_slot
                {
                    rows.push(build_new_item_row(depth, is_dir));
                }
                for (idx, entry) in self.tree.iter().enumerate().take(end).skip(start) {
                    if let Some((pos, depth, is_dir)) = new_slot
                        && pos == idx
                    {
                        rows.push(build_new_item_row(depth, is_dir));
                    }
                    let is_active = active_path.as_ref() == Some(&entry.path);
                    let is_selected = self.selected_tree_path.as_ref() == Some(&entry.path);
                    let is_ctx_target = self.context_menu.as_ref().and_then(|m| m.target.as_ref()) == Some(&entry.path);
                    let is_cut = self.file_clipboard.as_ref().is_some_and(|c| c.is_cut && c.path == entry.path);
                    let is_renaming = self.rename_target.as_ref() == Some(&entry.path);
                    let gs = git_map.get(&entry.path).copied();
                    let (dot_color, letter) = match gs {
                        Some(GitState::Modified) => (Some(t.git_modified), Some("M")),
                        Some(GitState::Untracked) => (Some(t.git_untracked), Some("U")),
                        Some(GitState::Added) => (Some(t.git_added), Some("A")),
                        Some(GitState::Deleted) => (Some(t.git_deleted), Some("D")),
                        None => (None, None),
                    };
                    let name_color = dot_color.unwrap_or(if entry.is_dir { t.fg } else { t.fg_muted });
                    let path = entry.path.clone();
                    let path_rc = entry.path.clone();
                    let path_ck = entry.path.clone();
                    let is_dir = entry.is_dir;
                    let is_expanded = is_dir && self.expanded_dirs.contains(&entry.path);
                    let icon_path = material_icon_path(&entry.name, is_dir, is_expanded);
                    let fallback_icon = if is_dir { "▸" } else { "•" };

                    rows.push(
                        div()
                            .id(("tree-row", idx))
                            .cursor_pointer()
                            .h(px(self.s(22.0)))
                            .pl(px(self.s(14.0 + entry.depth as f32 * 12.0)))
                            .pr(px(self.s(12.0)))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(self.s(6.0)))
                            .when(is_cut, |el| el.opacity(0.45))
                            .bg(if is_active || is_ctx_target || is_selected { t.list_active } else { rgba(0x00000000) })
                            .hover(|d| d.bg(t.list_hover))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |wb, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    wb.clear_explorer_inline_edit();
                                    wb.selected_tree_path = Some(path_rc.clone());
                                    wb.context_menu = Some(ExplorerContextMenu {
                                        target: Some(path_rc.clone()),
                                        is_dir,
                                        pos_x: f32::from(ev.position.x),
                                        pos_y: f32::from(ev.position.y),
                                    });
                                    cx.notify();
                                }),
                            )
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                if wb.rename_target.as_ref() == Some(&path_ck) {
                                    return;
                                }
                                wb.context_menu = None;
                                wb.selected_tree_path = Some(path.clone());
                                if is_dir {
                                    if !wb.expanded_dirs.remove(&path) {
                                        wb.expanded_dirs.insert(path.clone());
                                    }
                                    wb.rebuild_tree();
                                } else {
                                    wb.open_file(path.clone(), cx);
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_1()
                                    .items_center()
                                    .gap(px(self.s(6.0)))
                                    .min_w_0()
                                    .overflow_hidden()
                                    .map(|el| match icon_path {
                                        Some(ip) => el.child(gpui::img(ip).size(px(self.s(15.0))).flex_none()),
                                        None => el.child(div().text_size(px(self.s(11.0))).text_color(t.fg_muted).child(fallback_icon)),
                                    })
                                    .child(if is_renaming {
                                        div()
                                            .id("explorer-inline-rename")
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(self.s(4.0)))
                                            .h(px(self.s(18.0)))
                                            .rounded(px(self.s(3.0)))
                                            .bg(t.input_bg)
                                            .flex()
                                            .items_center()
                                            .overflow_hidden()
                                            .text_size(px(self.s(12.0)))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                            .child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(self.rename_name.clone()))
                                            .child(build_caret(self.cursor_blink_on))
                                            .into_any_element()
                                    } else {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(self.s(12.5)))
                                            .text_color(name_color)
                                            .child(entry.name.clone())
                                            .into_any_element()
                                    }),
                            )
                            .when_some(dot_color, |el, c| {
                                el.child(if is_dir {
                                    div().flex_none().size(px(self.s(6.0))).rounded_full().bg(c).into_any_element()
                                } else {
                                    div().flex_none().text_size(px(self.s(10.5))).font_weight(gpui::FontWeight::BOLD).text_color(c).child(letter.unwrap_or("")).into_any_element()
                                })
                            })
                            .into_any_element(),
                    );
                }
                if !self.tree.is_empty()
                    && let Some((pos, depth, is_dir)) = new_slot
                    && pos == self.tree.len()
                    && pos >= start
                    && pos <= start + 48
                {
                    rows.push(build_new_item_row(depth, is_dir));
                }

                div()
                    .id("explorer-tree-scroll")
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|wb, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            wb.clear_explorer_inline_edit();
                            wb.context_menu = Some(ExplorerContextMenu {
                                target: None,
                                is_dir: true,
                                pos_x: f32::from(ev.position.x),
                                pos_y: f32::from(ev.position.y),
                            });
                            cx.notify();
                        }),
                    )
                    .on_scroll_wheel(cx.listener(|wb, ev: &ScrollWheelEvent, _, cx| {
                        cx.stop_propagation();
                        wb.context_menu = None;
                        let dy = match ev.delta {
                            gpui::ScrollDelta::Lines(p) => -p.y.round() as isize,
                            gpui::ScrollDelta::Pixels(p) => -(f32::from(p.y) / 22.0).round() as isize,
                        };
                        if dy == 0 {
                            return;
                        }
                        let max_scroll = wb.tree.len().saturating_sub(18);
                        wb.tree_scroll = (wb.tree_scroll as isize + dy).clamp(0, max_scroll as isize) as usize;
                        cx.notify();
                    }))
                    .children(rows)
            })
    }

    fn render_extension_detail(&self, ext_id: &str, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = &self.theme;
        let Some(ext) = self.extensions.iter().find(|e| e.id == ext_id).cloned() else {
            return div().id("ext-detail-empty").flex_1().bg(t.editor_bg);
        };
        let is_disabled = self.config.is_extension_disabled(&ext.id);
        let upd_ver = self.ext_updates.lock().unwrap().get(&ext.id).and_then(|v| v.clone());
        let is_checking = *self.ext_checking.lock().unwrap();
        let readme_text = ext
            .dir
            .as_ref()
            .and_then(|d| {
                for cand in ["README.md", "readme.md", "Readme.md"] {
                    let p = d.join(cand);
                    if let Ok(s) = std::fs::read_to_string(p) {
                        return Some(s);
                    }
                }
                None
            })
            .unwrap_or_else(|| {
                if ext.description.is_empty() {
                    "No README available for this extension.".into()
                } else {
                    ext.description.clone()
                }
            });
        let blocks = parse_hover_blocks(&readme_text);
        let max_scroll = blocks.len().saturating_sub(2);
        let scroll = self.ext_detail_scroll.min(max_scroll);
        let size_label = ext
            .dir
            .as_ref()
            .map(|d| {
                self.ext_sizes
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(d)
                    .cloned()
                    .unwrap_or_else(|| "Calculating…".into())
            })
            .unwrap_or_else(|| "Built-in".into());
        let hero_icon = self.render_ext_icon(&ext, 76.0, 10.0);
        let id_toggle = ext.id.clone();
        let id_check = ext.id.clone();
        let ver_check = ext.version.clone();
        let id_upd = ext.id.clone();
        let id_uninst = ext.id.clone();
        let preset_opt = ext.preset.clone();
        let repo_opt = ext.repo_url.clone();

        let action_btn = |id: &'static str, label: String, primary: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .px(px(self.s(12.0)))
                .py(px(self.s(5.0)))
                .rounded(px(self.s(5.0)))
                .bg(if primary { t.accent } else { t.input_bg })
                .hover(|d| d.bg(if primary { t.accent } else { t.list_hover }))
                .text_size(px(self.s(12.0)))
                .font_weight(if primary { gpui::FontWeight::MEDIUM } else { gpui::FontWeight::NORMAL })
                .text_color(if primary { t.editor_bg } else { t.fg })
                .child(label)
        };

        div()
            .id("ext-detail-view")
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(t.editor_bg)
            .flex()
            .flex_col()
            .overflow_hidden()
            .px(px(self.s(36.0)))
            .py(px(self.s(24.0)))
            .gap(px(self.s(18.0)))
            .on_scroll_wheel(cx.listener(move |wb, ev: &ScrollWheelEvent, _, cx| {
                cx.stop_propagation();
                let dy = match ev.delta {
                    gpui::ScrollDelta::Lines(p) => -p.y.round() as isize,
                    gpui::ScrollDelta::Pixels(p) => -(f32::from(p.y) / 28.0).round() as isize,
                };
                if dy == 0 {
                    return;
                }
                wb.ext_detail_scroll = (wb.ext_detail_scroll as isize + dy).clamp(0, max_scroll as isize) as usize;
                cx.notify();
            }))
            // Hero header matching VS Code reference layout
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .gap(px(self.s(18.0)))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(self.s(20.0)))
                            .min_w_0()
                            .flex_1()
                            .child(hero_icon)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(self.s(6.0)))
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(self.s(10.0)))
                                            .child(div().text_size(px(self.s(22.0))).font_weight(gpui::FontWeight::BOLD).text_color(t.fg).child(ext.name.clone()))
                                            .when(is_disabled, |el| {
                                                el.child(
                                                    div()
                                                        .px(px(self.s(7.0)))
                                                        .py(px(self.s(2.0)))
                                                        .rounded(px(self.s(4.0)))
                                                        .bg(t.input_bg)
                                                        .text_size(px(self.s(10.5)))
                                                        .text_color(t.fg_muted)
                                                        .child("Disabled"),
                                                )
                                            }),
                                    )
                                    .child(div().text_size(px(self.s(12.5))).text_color(t.fg_muted).child(format!("{}  •  v{}", ext.publisher, ext.version)))
                                    .when(!ext.description.is_empty(), |el| {
                                        el.child(div().text_size(px(self.s(13.0))).text_color(t.fg).child(ext.description.clone()))
                                    })
                                    .child(
                                        div()
                                            .mt(px(self.s(4.0)))
                                            .flex()
                                            .items_center()
                                            .gap(px(self.s(8.0)))
                                            .when_some(preset_opt, |el, pname| {
                                                let lbl = if ext.active { "Active Theme".to_owned() } else { "Apply Theme".to_owned() };
                                                el.child(action_btn("ext-det-apply", lbl, !ext.active).on_click(cx.listener(move |wb, _, _, cx| {
                                                    wb.apply_theme(&pname);
                                                    cx.notify();
                                                })))
                                            })
                                            .child(
                                                action_btn(
                                                    "ext-det-toggle",
                                                    if is_disabled { "Enable".into() } else { "Disable".into() },
                                                    false,
                                                )
                                                .on_click(cx.listener(move |wb, _, _, cx| {
                                                    let now_dis = wb.config.toggle_extension_disabled(&id_toggle);
                                                    wb.config.save();
                                                    if id_toggle.eq_ignore_ascii_case("rust-lang.rust-analyzer") && now_dis {
                                                        wb.lsp = None;
                                                        wb.lsp_status = LspStatus::Idle;
                                                    }
                                                    wb.status_toast = Some(format!(
                                                        "{} {}",
                                                        if now_dis { "Disabled" } else { "Enabled" },
                                                        id_toggle
                                                    ));
                                                    cx.notify();
                                                })),
                                            )
                                            .when(!ext.is_builtin, |el| {
                                                let mut b = el;
                                                if let Some(lat) = upd_ver.clone() {
                                                    b = b.child(
                                                        action_btn("ext-det-upd", format!("Update to {lat}"), true).on_click(cx.listener(move |wb, _, _, cx| {
                                                            wb.run_extension_cli("update", id_upd.clone(), cx);
                                                            cx.notify();
                                                        })),
                                                    );
                                                } else {
                                                    b = b.child(
                                                        action_btn(
                                                            "ext-det-chk",
                                                            if is_checking { "Checking…".into() } else { "Check Update".into() },
                                                            false,
                                                        )
                                                        .on_click(cx.listener(move |wb, _, _, cx| {
                                                            wb.check_extension_updates(vec![(id_check.clone(), ver_check.clone())], cx);
                                                            cx.notify();
                                                        })),
                                                    );
                                                }
                                                b.child(
                                                    action_btn("ext-det-uninst", "Uninstall".into(), false).on_click(cx.listener(move |wb, _, _, cx| {
                                                        wb.run_extension_cli("uninstall", id_uninst.clone(), cx);
                                                        cx.notify();
                                                    })),
                                                )
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("ext-det-close")
                            .cursor_pointer()
                            .size(px(self.s(26.0)))
                            .rounded(px(self.s(5.0)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(self.s(15.0)))
                            .text_color(t.fg_muted)
                            .hover(|d| d.bg(t.list_hover).text_color(t.fg))
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.selected_ext_id = None;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            )
            .child(div().w_full().h(px(1.0)).bg(rgba(0xffffff14)))
            // Two-column details + metadata matching reference screenshot
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(self.s(28.0)))
                    .overflow_hidden()
                    // Left: README details
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(self.s(8.0)))
                            .child(div().text_size(px(self.s(11.0))).font_weight(gpui::FontWeight::MEDIUM).text_color(t.accent).child("DETAILS"))
                            .children(blocks.into_iter().skip(scroll).take(28).map(|block| match block {
                                HoverBlock::Divider => div().w_full().h(px(1.0)).my(px(self.s(4.0))).bg(rgba(0xffffff14)).into_any_element(),
                                HoverBlock::Code(lines) => div()
                                    .w_full()
                                    .p(px(self.s(10.0)))
                                    .rounded(px(self.s(6.0)))
                                    .bg(t.sidebar_bg)
                                    .flex()
                                    .flex_col()
                                    .gap(px(self.s(2.0)))
                                    .children(lines.into_iter().take(24).map(|cl| {
                                        div()
                                            .font_family(SharedString::from(self.config.font_family.clone()))
                                            .text_size(px(self.s(12.0)))
                                            .text_color(t.fg)
                                            .child(cl)
                                    }))
                                    .into_any_element(),
                                HoverBlock::Paragraph(para) => {
                                    let is_h = para.starts_with('#');
                                    let clean = para.trim_start_matches('#').trim().to_owned();
                                    div()
                                        .text_size(px(self.s(if is_h { 15.0 } else { 12.5 })))
                                        .font_weight(if is_h { gpui::FontWeight::MEDIUM } else { gpui::FontWeight::NORMAL })
                                        .line_height(px(self.s(18.5)))
                                        .text_color(t.fg)
                                        .child(clean)
                                        .into_any_element()
                                }
                            })),
                    )
                    // Right: Installation / Categories / Resources metadata
                    .child(
                        div()
                            .w(px(self.s(220.0)))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(px(self.s(14.0)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(self.s(5.0)))
                                    .child(div().text_size(px(self.s(12.0))).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg).child("Installation"))
                                    .child(div().flex().justify_between().text_size(px(self.s(11.5))).child(div().text_color(t.fg_muted).child("Identifier")).child(div().text_color(t.fg).overflow_hidden().whitespace_nowrap().text_ellipsis().child(ext.id.clone())))
                                    .child(div().flex().justify_between().text_size(px(self.s(11.5))).child(div().text_color(t.fg_muted).child("Version")).child(div().text_color(t.fg).child(ext.version.clone())))
                                    .child(div().flex().justify_between().text_size(px(self.s(11.5))).child(div().text_color(t.fg_muted).child("Status")).child(div().text_color(if is_disabled { t.fg_muted } else { t.git_added }).child(if is_disabled { "Disabled" } else { "Enabled" })))
                                    .child(div().flex().justify_between().text_size(px(self.s(11.5))).child(div().text_color(t.fg_muted).child("Size")).child(div().text_color(t.accent).child(size_label)))
                                    .when_some(upd_ver, |el, lat| {
                                        el.child(div().flex().justify_between().text_size(px(self.s(11.5))).child(div().text_color(t.fg_muted).child("Latest")).child(div().text_color(t.diag_warn).child(lat)))
                                    }),
                            )
                            .when(!ext.categories.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(self.s(6.0)))
                                        .child(div().text_size(px(self.s(12.0))).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg).child("Categories"))
                                        .child(
                                            div().flex().flex_wrap().gap(px(self.s(5.0))).children(ext.categories.iter().map(|c| {
                                                div()
                                                    .px(px(self.s(7.0)))
                                                    .py(px(self.s(2.0)))
                                                    .rounded(px(self.s(4.0)))
                                                    .bg(t.input_bg)
                                                    .text_size(px(self.s(11.0)))
                                                    .text_color(t.fg_muted)
                                                    .child(c.clone())
                                            })),
                                        ),
                                )
                            })
                            .when_some(repo_opt, |el, url| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(self.s(5.0)))
                                        .child(div().text_size(px(self.s(12.0))).font_weight(gpui::FontWeight::MEDIUM).text_color(t.fg).child("Resources"))
                                        .child(
                                            div()
                                                .id("ext-det-repo")
                                                .cursor_pointer()
                                                .text_size(px(self.s(11.5)))
                                                .text_color(t.accent)
                                                .hover(|d| d.underline())
                                                .on_click(move |_, _, _| {
                                                    if crate::security::is_safe_external_url(&url) {
                                                        crate::platform::open_external_url(&url);
                                                    }
                                                })
                                                .child("Repository ↗"),
                                        ),
                                )
                            }),
                    ),
            )
    }

    fn diagnostic_counts(&self) -> (usize, usize) {
        let mut errs = 0usize;
        let mut warns = 0usize;
        for ds in self.diagnostics_by_uri.values() {
            for d in ds {
                if d.severity == 1 {
                    errs += 1;
                } else if d.severity == 2 {
                    warns += 1;
                }
            }
        }
        (errs, warns)
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        if !self.config.multi_tab {
            return None;
        }
        let tabs = self.buffer_mgr.tab_summaries();
        if tabs.len() < 2 {
            return None;
        }
        let t = &self.theme;
        let active_path = self.editor.as_ref().and_then(|b| b.path.clone());
        Some(
            div()
                .h(px(self.s(28.0)))
                .w_full()
                .flex_none()
                .bg(t.panel_bg)
                .border_b_1()
                .border_color(rgba(0xffffff0f))
                .px(px(self.s(8.0)))
                .flex()
                .items_center()
                .gap(px(self.s(2.0)))
                .overflow_hidden()
                .children(tabs.into_iter().map(|(idx, path, name, dirty, _)| {
                    let is_active = active_path.as_ref() == Some(&path);
                    let open_p = path.clone();
                    div()
                        .id(("tab-item", idx))
                        .cursor_pointer()
                        .h(px(self.s(24.0)))
                        .px(px(self.s(10.0)))
                        .rounded(px(self.s(5.0)))
                        .bg(if is_active { t.editor_bg } else { rgba(0x00000000) })
                        .hover(|d| d.bg(t.list_hover))
                        .flex()
                        .items_center()
                        .gap(px(self.s(6.0)))
                        .text_size(px(self.s(11.5)))
                        .text_color(if is_active { t.fg } else { t.fg_muted })
                        .child(if dirty { format!("{name} •") } else { name })
                        .child(
                            div()
                                .id(("tab-close", idx))
                                .cursor_pointer()
                                .text_size(px(self.s(10.5)))
                                .text_color(t.fg_muted)
                                .hover(|d| d.text_color(t.fg))
                                .child("×")
                                .on_click(cx.listener(move |wb, _, _, cx| {
                                    cx.stop_propagation();
                                    let closed = wb.buffer_mgr.close_at(idx);
                                    if let Some(p) = closed {
                                        if let Some(c) = &wb.lsp {
                                            c.did_close(&p);
                                        }
                                        if let Some(c) = &wb.taplo_lsp {
                                            c.did_close(&p);
                                        }
                                        if wb.editor.as_ref().and_then(|e| e.path.as_ref()) == Some(&p) {
                                            wb.editor = wb.buffer_mgr.active_buf().cloned();
                                            wb.sync_terminal_cwd_for_active();
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            wb.open_file(open_p.clone(), cx);
                        }))
                })),
        )
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let (errs, warns) = self.diagnostic_counts();
        let (ln, col, lang, enc) = if let Some(b) = &self.editor {
            let l = b.language_id();
            let enc = if b.is_toml() {
                self.taplo_lsp.as_ref().map(|c| c.position_encoding())
            } else {
                self.lsp.as_ref().map(|c| c.position_encoding())
            };
            let enc_lbl = match enc {
                Some(crate::lsp::PositionEncoding::Utf8) => "UTF-8",
                Some(crate::lsp::PositionEncoding::Utf16) => "UTF-16",
                None => "UTF-8",
            };
            let lang_lbl = match l {
                "rust" => "Rust",
                "toml" => "TOML",
                _ => "Plain Text",
            };
            (b.cursor_line + 1, b.cursor_col + 1, lang_lbl, enc_lbl)
        } else {
            (0, 0, "", "UTF-8")
        };
        let is_toml = self.editor.as_ref().is_some_and(BufferState::is_toml);
        let lsp_badge = if is_toml {
            match &self.taplo_status {
                LspStatus::Idle => match self.taplo_backend_label {
                    Some(_) => "Taplo idle".to_owned(),
                    None => "TOML native".to_owned(),
                },
                LspStatus::Starting => "Taplo starting…".to_owned(),
                LspStatus::Indexing(m) => format!("Taplo: {m}"),
                LspStatus::Ready => "Taplo ready".to_owned(),
                LspStatus::Error(e) => format!("Taplo: {e}"),
            }
        } else {
            match &self.lsp_status {
                LspStatus::Idle => "RA idle".to_owned(),
                LspStatus::Starting => "RA starting…".to_owned(),
                LspStatus::Indexing(m) => format!("RA: {m}"),
                LspStatus::Ready => "rust-analyzer".to_owned(),
                LspStatus::Error(e) => format!("RA: {e}"),
            }
        };
        div()
            .h(px(self.s(22.0)))
            .w_full()
            .flex_none()
            .bg(t.panel_bg)
            .border_t_1()
            .border_color(rgba(0xffffff0f))
            .px(px(self.s(12.0)))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(self.s(10.5)))
            .text_color(t.fg_muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(self.s(14.0)))
                    .child(
                        div()
                            .id("status-lsp")
                            .cursor_pointer()
                            .hover(|d| d.text_color(t.fg))
                            .child(lsp_badge)
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.bottom_open = true;
                                wb.bottom_tab = BottomTab::LspLog;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("status-problems")
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(self.s(8.0)))
                            .hover(|d| d.text_color(t.fg))
                            .child(div().text_color(if errs > 0 { t.diag_error } else { t.fg_muted }).child(format!("⊗ {errs}")))
                            .child(div().text_color(if warns > 0 { t.diag_warn } else { t.fg_muted }).child(format!("△ {warns}")))
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.bottom_open = true;
                                wb.bottom_tab = BottomTab::Problems;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(self.s(14.0)))
                    .when(ln > 0, |el| el.child(format!("Ln {ln}, Col {col}")))
                    .child(enc)
                    .when(!lang.is_empty(), |el| el.child(lang)),
            )
    }

    fn bottom_vis_rows(&self, show_output_input: bool) -> usize {
        let row_h = self.s(20.0);
        let handle_h = self.s(6.0);
        let header_h = self.s(32.0);
        let pad_v = self.s(12.0);
        let body_h = (self.s(self.config.bottom_height) - handle_h - header_h - pad_v).max(row_h);
        let rows = (body_h / row_h).floor().max(1.0) as usize;
        if show_output_input { rows.saturating_sub(1).max(1) } else { rows }
    }

    fn sync_pty_size(&mut self, window: &Window) {
        if !(self.bottom_open && self.bottom_tab == BottomTab::Terminal && self.pty_term.is_some()) {
            return;
        }
        let vp_w = f32::from(window.viewport_size().width);
        let side_w = if self.config.sidebar_visible { self.config.sidebar_width + 6.0 } else { 0.0 };
        let usable_w = (vp_w - side_w - self.s(32.0)).max(160.0);
        let cols = (usable_w / self.s(7.2)).floor().clamp(30.0, 220.0) as usize;
        let rows = self.bottom_vis_rows(false);
        if self.pty_size != (rows, cols) {
            self.pty_size = (rows, cols);
            if let Some(pty) = &self.pty_term {
                pty.resize(rows, cols);
            }
        }
    }

    fn render_bottom_panel(&self, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let t = &self.theme;
        let tab = self.bottom_tab;
        let running = *self.run_running.lock().unwrap();
        let show_output_input = tab == BottomTab::Output && running;
        let is_term = tab == BottomTab::Terminal;
        let pty_active = is_term && self.pty_term.is_some();
        let panel_h = self.s(self.config.bottom_height);
        let vis_rows = self.bottom_vis_rows(show_output_input);
        let pty_snap = if pty_active {
            self.pty_term.as_ref().map(|p| p.snapshot(self.terminal_scroll))
        } else {
            None
        };
        let (total_errs, total_warns) = self.diagnostic_counts();
        let problems_label = if total_errs + total_warns > 0 {
            format!("Problems ({total_errs}/{total_warns})")
        } else {
            "Problems".to_owned()
        };
        let (total_lines, scroll_off, lines): (usize, usize, Vec<String>) = match tab {
            BottomTab::Output => {
                let guard = self.output_lines.lock().unwrap();
                let total = guard.len();
                let max_off = total.saturating_sub(vis_rows);
                let off = self.output_scroll.min(max_off);
                let end = total.saturating_sub(off);
                let start = end.saturating_sub(vis_rows);
                (total, off, guard[start..end].to_vec())
            }
            BottomTab::Terminal if pty_snap.is_some() => {
                let snap = pty_snap.as_ref().unwrap();
                (snap.max_scroll + vis_rows, self.terminal_scroll.min(snap.max_scroll), Vec::new())
            }
            BottomTab::Terminal => {
                let guard = self.terminal_lines.lock().unwrap();
                let total = guard.len();
                let max_off = total.saturating_sub(vis_rows);
                let off = self.terminal_scroll.min(max_off);
                let end = total.saturating_sub(off);
                let start = end.saturating_sub(vis_rows);
                (total, off, guard[start..end].to_vec())
            }
            BottomTab::LspLog => {
                let total = self.lsp_logs.len();
                let start = total.saturating_sub(vis_rows);
                (total, 0, self.lsp_logs.iter().skip(start).cloned().collect())
            }
            BottomTab::Problems => (0, 0, Vec::new()),
            BottomTab::References => (0, 0, Vec::new()),
        };
        let problem_rows: Vec<(PathBuf, usize, usize, u8, String)> = if tab == BottomTab::Problems {
            let mut out = Vec::new();
            for (uri, ds) in &self.diagnostics_by_uri {
                let Some(path) = crate::lsp::uri_to_path(uri) else { continue };
                for d in ds {
                    let first = d.message.lines().next().unwrap_or("").to_owned();
                    let code = d.code.as_deref().map(|c| format!(" [{c}]")).unwrap_or_default();
                    out.push((path.clone(), d.line, d.col, d.severity, format!("{first}{code}")));
                }
            }
            out.sort_by(|a, b| (a.3, &a.0, a.1).cmp(&(b.3, &b.0, b.1)));
            out.into_iter().take(vis_rows).collect()
        } else {
            Vec::new()
        };
        let ref_rows: Vec<LocationItem> = if tab == BottomTab::References {
            self.references.iter().take(vis_rows).cloned().collect()
        } else {
            Vec::new()
        };
        let max_scroll = total_lines.saturating_sub(vis_rows);
        let row_h = self.s(20.0);
        let term_label = match &pty_snap {
            Some(s) if s.alive => format!("Terminal · {}", s.shell_name),
            Some(s) => format!("Terminal · {} (exited)", s.shell_name),
            None => "Terminal".to_owned(),
        };
        let term_cwd_label = if is_term {
            self.terminal_cwd
                .as_deref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
        } else {
            None
        };
        let tab_btn = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .flex_none()
                .whitespace_nowrap()
                .cursor_pointer()
                .pb(px(self.s(3.0)))
                .border_b_1()
                .border_color(if active { t.accent } else { rgba(0x00000000) })
                .text_size(px(self.s(11.5)))
                .text_color(if active { t.fg } else { t.fg_muted })
                .child(label)
        };

        div()
            .id("bottom-panel")
            .w_full()
            .h(px(panel_h))
            .flex_none()
            .overflow_hidden()
            .bg(t.panel_bg)
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |wb, _, _, cx| {
                    if wb.bottom_tab == BottomTab::Terminal {
                        wb.terminal_focused = true;
                        wb.output_focused = false;
                        if let Some(b) = &mut wb.editor {
                            b.find_focused = false;
                        }
                        cx.notify();
                    } else if wb.bottom_tab == BottomTab::Output {
                        wb.output_focused = true;
                        wb.terminal_focused = false;
                        if let Some(b) = &mut wb.editor {
                            b.find_focused = false;
                        }
                        cx.notify();
                    }
                }),
            )
            .child(
                div()
                    .id("bottom-resize-handle")
                    .w_full()
                    .h(px(self.s(6.0)))
                    .flex_none()
                    .cursor_row_resize()
                    .bg(if self.resizing_bottom { t.accent_dim } else { rgba(0x00000000) })
                    .hover(|d| d.bg(t.accent_dim))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|wb, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            wb.resizing_bottom = true;
                            cx.notify();
                        }),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .h(px(self.s(32.0)))
                    .flex_none()
                    .overflow_hidden()
                    .px(px(self.s(16.0)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(self.s(12.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(self.s(14.0)))
                            .child(tab_btn("tab-output", if running { "Output •" } else { "Output" }, tab == BottomTab::Output).on_click(cx.listener(|wb, _, _, cx| {
                                wb.bottom_tab = BottomTab::Output;
                                wb.terminal_focused = false;
                                wb.output_focused = *wb.run_running.lock().unwrap();
                                cx.notify();
                            })))
                            .child(
                                div()
                                    .id("tab-problems")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .pb(px(self.s(3.0)))
                                    .border_b_1()
                                    .border_color(if tab == BottomTab::Problems { t.accent } else { rgba(0x00000000) })
                                    .text_size(px(self.s(11.5)))
                                    .text_color(if tab == BottomTab::Problems { t.fg } else { t.fg_muted })
                                    .child(problems_label)
                                    .on_click(cx.listener(|wb, _, _, cx| {
                                        wb.bottom_tab = BottomTab::Problems;
                                        wb.terminal_focused = false;
                                        wb.output_focused = false;
                                        cx.notify();
                                    })),
                            )
                            .child(tab_btn("tab-references", "References", tab == BottomTab::References).on_click(cx.listener(|wb, _, _, cx| {
                                wb.bottom_tab = BottomTab::References;
                                wb.terminal_focused = false;
                                wb.output_focused = false;
                                cx.notify();
                            })))
                            .child(tab_btn("tab-lsp-log", "LSP Log", tab == BottomTab::LspLog).on_click(cx.listener(|wb, _, _, cx| {
                                wb.bottom_tab = BottomTab::LspLog;
                                wb.terminal_focused = false;
                                wb.output_focused = false;
                                cx.notify();
                            })))
                            .child(
                                div()
                                    .id("tab-terminal")
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .pb(px(self.s(3.0)))
                                    .border_b_1()
                                    .border_color(if tab == BottomTab::Terminal { t.accent } else { rgba(0x00000000) })
                                    .text_size(px(self.s(11.5)))
                                    .text_color(if tab == BottomTab::Terminal { t.fg } else { t.fg_muted })
                                    .child(term_label)
                                    .on_click(cx.listener(|wb, _, _, cx| {
                                        wb.bottom_tab = BottomTab::Terminal;
                                        wb.terminal_focused = true;
                                        wb.output_focused = false;
                                        if let Some(b) = &mut wb.editor {
                                            b.find_focused = false;
                                        }
                                        wb.ensure_pty_terminal();
                                        cx.notify();
                                    })),
                            )
                            .when_some(term_cwd_label, |el, dir| {
                                el.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_size(px(self.s(10.5)))
                                        .text_color(t.fg_muted)
                                        .child(dir),
                                )
                            })
                            .when(scroll_off > 0, |el| {
                                el.child(div().flex_none().text_size(px(self.s(10.5))).text_color(t.fg_muted).child(format!("↑ {scroll_off}")))
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(self.s(4.0)))
                            .when(is_term, |el| {
                                el.child(
                                    div()
                                        .id("bottom-open-kitty")
                                        .cursor_pointer()
                                        .px(px(self.s(6.0)))
                                        .h(px(self.s(20.0)))
                                        .rounded(px(self.s(5.0)))
                                        .flex()
                                        .items_center()
                                        .text_size(px(self.s(10.5)))
                                        .text_color(t.fg_muted)
                                        .hover(|d| d.bg(t.list_hover).text_color(t.fg))
                                        .child("↗ kitty")
                                        .on_click(cx.listener(|wb, _, _, cx| {
                                            wb.open_external_kitty();
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                div()
                                    .id("bottom-run")
                                    .cursor_pointer()
                                    .size(px(self.s(22.0)))
                                    .rounded(px(self.s(5.0)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|d| d.bg(t.list_hover))
                                    .child(gpui::svg().path("play.svg").size(px(self.s(12.0))).text_color(t.fg_muted))
                                    .on_click(cx.listener(|wb, _, _, cx| {
                                        let target = if wb.bottom_tab == BottomTab::Output {
                                            RunTarget::Output
                                        } else {
                                            wb.default_run_target()
                                        };
                                        wb.run_active_rust_in(target);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("bottom-close")
                                    .cursor_pointer()
                                    .size(px(self.s(22.0)))
                                    .rounded(px(self.s(5.0)))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|d| d.bg(t.list_hover))
                                    .child(gpui::svg().path("close.svg").size(px(self.s(12.0))).text_color(t.fg_muted))
                                    .on_click(cx.listener(|wb, _, _, cx| {
                                        wb.stop_running_process();
                                        wb.bottom_open = false;
                                        wb.terminal_focused = false;
                                        wb.output_focused = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .id("bottom-panel-body")
                    .flex_1()
                    .min_h_0()
                    .px(px(self.s(16.0)))
                    .py(px(self.s(6.0)))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .justify_start()
                    .font_family(SharedString::from(self.config.font_family.clone()))
                    .text_size(px(self.s(12.0)))
                    .on_scroll_wheel(cx.listener(move |wb, ev: &ScrollWheelEvent, _, cx| {
                        cx.stop_propagation();
                        // Scroll up (positive y delta) increases offset from bottom to show older lines.
                        let dy = match ev.delta {
                            gpui::ScrollDelta::Lines(p) => p.y.round() as isize,
                            gpui::ScrollDelta::Pixels(p) => (f32::from(p.y) / 20.0).round() as isize,
                        };
                        if dy == 0 {
                            return;
                        }
                        let slot = match wb.bottom_tab {
                            BottomTab::Output => &mut wb.output_scroll,
                            BottomTab::Terminal => &mut wb.terminal_scroll,
                            BottomTab::Problems | BottomTab::References | BottomTab::LspLog => return,
                        };
                        *slot = (*slot as isize + dy).clamp(0, max_scroll as isize) as usize;
                        cx.notify();
                    }))
                    .children(problem_rows.into_iter().enumerate().map(|(i, (path, line, col, sev, msg))| {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let fg = if sev == 1 { t.diag_error } else { t.diag_warn };
                        div()
                            .id(("prob-row", i))
                            .cursor_pointer()
                            .h(px(row_h))
                            .flex()
                            .items_center()
                            .gap(px(self.s(10.0)))
                            .hover(|d| d.bg(t.list_hover))
                            .child(div().text_color(fg).child(if sev == 1 { "●" } else { "▲" }))
                            .child(div().text_color(t.fg_muted).child(format!("{name}:{}:{}", line + 1, col + 1)))
                            .child(div().text_color(t.fg).child(msg))
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                wb.open_file(path.clone(), cx);
                                if let Some(b) = &mut wb.editor {
                                    b.cursor_line = line;
                                    b.cursor_col = col;
                                    b.clamp_cursor();
                                    b.scroll_line = (line as f32 - 6.0).max(0.0);
                                }
                                cx.notify();
                            }))
                    }))
                    .children(ref_rows.into_iter().enumerate().map(|(i, loc)| {
                        let name = loc.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let p = loc.path.clone();
                        div()
                            .id(("ref-row", i))
                            .cursor_pointer()
                            .h(px(row_h))
                            .flex()
                            .items_center()
                            .gap(px(self.s(10.0)))
                            .hover(|d| d.bg(t.list_hover))
                            .child(div().text_color(t.accent).child("→"))
                            .child(div().text_color(t.fg_muted).child(format!("{name}:{}:{}", loc.line + 1, loc.col + 1)))
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                wb.open_file(p.clone(), cx);
                                if let Some(b) = &mut wb.editor {
                                    b.cursor_line = loc.line;
                                    b.cursor_col = loc.col;
                                    b.clamp_cursor();
                                    b.scroll_line = (loc.line as f32 - 6.0).max(0.0);
                                }
                                cx.notify();
                            }))
                    }))
                    .children(lines.into_iter().map(|line| {
                        let color = if line.starts_with("error") || line.starts_with("Exited ") || line.starts_with("Failed") {
                            t.diag_error
                        } else if line.starts_with("warning") {
                            t.diag_warn
                        } else if line.starts_with("› ") {
                            t.fg_muted
                        } else if line.starts_with("Finished ") {
                            t.accent
                        } else {
                            t.fg
                        };
                        div()
                            .flex_none()
                            .h(px(row_h))
                            .flex()
                            .items_center()
                            .overflow_hidden()
                            .child(div().w_full().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().text_color(color).child(line))
                    }))
                    .when(show_output_input, |el| {
                        let cur = self.output_cursor.min(self.output_input.len());
                        let cur = if self.output_input.is_char_boundary(cur) { cur } else { self.output_input.len() };
                        let (before, after) = self.output_input.split_at(cur);
                        let before = before.to_owned();
                        let after = after.to_owned();
                        let empty = self.output_input.is_empty();
                        el.child(
                            div()
                                .flex_none()
                                .w_full()
                                .h(px(row_h))
                                .flex()
                                .items_center()
                                .gap(px(self.s(6.0)))
                                .overflow_hidden()
                                .child(div().flex_none().text_color(t.accent).child("›"))
                                .child(if empty && !self.output_focused {
                                    div().flex_1().min_w_0().whitespace_nowrap().text_color(t.fg_muted).child("Click here to type input…")
                                } else {
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .overflow_hidden()
                                        .text_color(t.fg)
                                        .when(!before.is_empty(), |el| el.child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(before)))
                                        .when(self.output_focused && self.cursor_blink_on, |el| el.child(div().flex_none().w(px(1.5)).h(px(self.s(13.0))).bg(t.accent)))
                                        .when(!after.is_empty(), |el| el.child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(after)))
                                }),
                        )
                    })
                    .when_some(pty_snap, |el, snap| {
                        let blink = self.terminal_focused && self.cursor_blink_on;
                        let show_cursor = snap.cursor;
                        let default_fg = t.fg;
                        let accent = t.accent;
                        let muted = t.fg_muted;
                        let panel_bg = t.panel_bg;
                        let caret_w = self.s(7.0);
                        let caret_h = self.s(14.0);
                        let cursor_bg: Rgba = rgba(0xf48430aa);
                        el.children(snap.rows.into_iter().enumerate().map(move |(r_idx, spans)| {
                            let cur_col = show_cursor.and_then(|(cr, cc)| if cr == r_idx { Some(cc) } else { None });
                            let mut row = div()
                                .flex_none()
                                .h(px(row_h))
                                .flex()
                                .items_center()
                                .overflow_hidden()
                                .whitespace_nowrap();
                            if let Some(cc) = cur_col {
                                // Split spans at exact cursor column so caret lands right on `zsh` cursor!
                                let mut col = 0usize;
                                let mut placed = false;
                                for sp in spans {
                                    let fg = sp.fg.map(rgb_hex).unwrap_or(if sp.dim { muted } else { default_fg });
                                    let char_len = sp.text.chars().count();
                                    if !placed && cc >= col && cc < col + char_len {
                                        let split_c = cc - col;
                                        let mut chars = sp.text.chars();
                                        let before: String = chars.by_ref().take(split_c).collect();
                                        let at_ch = chars.next().unwrap_or(' ');
                                        let after: String = chars.collect();
                                        if !before.is_empty() {
                                            row = row.child(div().flex_none().text_color(fg).child(before));
                                        }
                                        let caret_el = if blink {
                                            div().flex_none().bg(cursor_bg).text_color(panel_bg).child(at_ch.to_string())
                                        } else {
                                            div().flex_none().text_color(fg).child(at_ch.to_string())
                                        };
                                        row = row.child(caret_el);
                                        if !after.is_empty() {
                                            row = row.child(div().flex_none().text_color(fg).child(after));
                                        }
                                        placed = true;
                                    } else {
                                        row = row.child(div().flex_none().text_color(fg).child(sp.text));
                                    }
                                    col += char_len;
                                }
                                if !placed {
                                    if cc > col {
                                        row = row.child(div().flex_none().child(" ".repeat(cc - col)));
                                    }
                                    if blink {
                                        row = row.child(div().flex_none().w(px(caret_w)).h(px(caret_h)).bg(accent));
                                    }
                                }
                            } else if spans.is_empty() {
                                row = row.child(div().child(" "));
                            } else {
                                for sp in spans {
                                    let fg = sp.fg.map(rgb_hex).unwrap_or(if sp.dim { muted } else { default_fg });
                                    row = row.child(div().flex_none().text_color(fg).child(sp.text));
                                }
                            }
                            row
                        }))
                        .when(!snap.alive, |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .h(px(row_h))
                                    .text_color(muted)
                                    .child("Shell exited — press Enter to restart"),
                            )
                        })
                    })
                    .when(tab == BottomTab::Terminal && self.pty_term.is_none(), |el| {
                        let cur = self.terminal_cursor.min(self.terminal_input.len());
                        let cur = if self.terminal_input.is_char_boundary(cur) { cur } else { self.terminal_input.len() };
                        let (before, after) = self.terminal_input.split_at(cur);
                        let before = before.to_owned();
                        let after = after.to_owned();
                        el.child(
                            div()
                                .flex_none()
                                .w_full()
                                .h(px(row_h))
                                .flex()
                                .items_center()
                                .gap(px(self.s(6.0)))
                                .overflow_hidden()
                                .child(div().flex_none().text_color(t.accent).child("❯"))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .overflow_hidden()
                                        .text_color(t.fg)
                                        .when(!before.is_empty(), |el| el.child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(before)))
                                        .when(self.terminal_focused && self.cursor_blink_on, |el| el.child(div().flex_none().w(px(1.5)).h(px(self.s(13.0))).bg(t.accent)))
                                        .when(!after.is_empty(), |el| el.child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(after))),
                                ),
                        )
                    }),
            )
    }

    fn render_overlay(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        if self.overlay == OverlayMode::None {
            return None;
        }
        let t = &self.theme;
        let vp = window.viewport_size();
        let card_w = (f32::from(vp.width) * 0.44).clamp(440.0, 740.0);
        let max_rows = ((f32::from(vp.height) * 0.48) / self.s(28.0)).floor().clamp(6.0, 12.0) as usize;
        let placeholder = match self.overlay {
            OverlayMode::CommandPalette => "Type a command…",
            OverlayMode::QuickOpen => "Search files by name (append : to go to line)",
            OverlayMode::None => "",
        };
        let caret = |on: bool| -> Div {
            if on {
                div().flex_none().w(px(1.5)).h(px(self.s(14.0))).bg(t.accent)
            } else {
                div().flex_none().w(px(1.5)).h(px(self.s(14.0)))
            }
        };

        let mut card = div()
            .id("command-palette-card")
            .w(px(card_w))
            .p(px(self.s(6.0)))
            .rounded(px(self.s(9.0)))
            .bg(t.elevated_bg)
            .shadow(vec![BoxShadow {
                color: rgba(0x00000099).into(),
                offset: point(px(0.0), px(16.0)),
                blur_radius: px(40.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .flex()
            .flex_col()
            .gap(px(self.s(2.0)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(cx.listener(move |wb, ev: &ScrollWheelEvent, _, cx| {
                cx.stop_propagation();
                let dy = match ev.delta {
                    gpui::ScrollDelta::Lines(p) => -p.y.round() as isize,
                    gpui::ScrollDelta::Pixels(p) => -(f32::from(p.y) / 28.0).round() as isize,
                };
                if dy == 0 {
                    return;
                }
                let total = wb.overlay_item_count();
                let max_scroll = total.saturating_sub(max_rows);
                wb.overlay_scroll = (wb.overlay_scroll as isize + dy).clamp(0, max_scroll as isize) as usize;
                cx.notify();
            }))
            .child(
                div()
                    .w_full()
                    .mb(px(self.s(4.0)))
                    .px(px(self.s(10.0)))
                    .h(px(self.s(32.0)))
                    .rounded(px(self.s(6.0)))
                    .bg(t.input_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(self.s(8.0)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .overflow_hidden()
                            .text_size(px(self.s(13.0)))
                            .when(self.overlay == OverlayMode::CommandPalette, |el| {
                                el.child(div().flex_none().mr(px(self.s(4.0))).text_color(t.fg_muted).child(">"))
                            })
                            .map(|el| {
                                if self.overlay_query.is_empty() {
                                    el.child(caret(self.cursor_blink_on))
                                        .child(div().flex_none().whitespace_nowrap().text_color(t.fg_muted).child(placeholder))
                                } else {
                                    el.child(div().flex_none().whitespace_nowrap().text_color(t.fg).child(self.overlay_query.clone()))
                                        .child(caret(self.cursor_blink_on))
                                }
                            }),
                    )
                    .child(
                        div()
                            .id("overlay-close-btn")
                            .cursor_pointer()
                            .flex_none()
                            .size(px(self.s(20.0)))
                            .rounded(px(self.s(4.0)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(self.s(13.0)))
                            .text_color(t.fg_muted)
                            .hover(|d| d.bg(t.list_hover).text_color(t.fg))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|wb, _, _, cx| {
                                wb.overlay = OverlayMode::None;
                                wb.overlay_hovered = None;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            );

        match self.overlay {
            OverlayMode::CommandPalette => {
                let cmds = self.filtered_commands();
                let start = self.overlay_scroll.min(cmds.len().saturating_sub(max_rows));
                card = card.children(cmds.into_iter().enumerate().skip(start).take(max_rows).map(|(i, cmd)| {
                    let selected = i == self.overlay_index;
                    let hovered = self.overlay_hovered == Some(i);
                    let action = cmd.action.clone();
                    let action_rm = cmd.action.clone();
                    let is_recent = cmd.is_recent;
                    div()
                        .id(("cmd-row", i))
                        .cursor_pointer()
                        .h(px(self.s(28.0)))
                        .px(px(self.s(10.0)))
                        .rounded(px(self.s(5.0)))
                        .bg(if selected { t.list_active } else { rgba(0x00000000) })
                        .hover(|d| d.bg(t.list_hover))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(self.s(8.0)))
                        .on_hover(cx.listener(move |wb, is_h: &bool, _, cx| {
                            if *is_h {
                                wb.overlay_hovered = Some(i);
                                cx.notify();
                            } else if wb.overlay_hovered == Some(i) {
                                wb.overlay_hovered = None;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |wb, _, _, cx| {
                            wb.overlay = OverlayMode::None;
                            wb.overlay_hovered = None;
                            wb.config.push_recent_command(&action);
                            wb.config.save();
                            wb.run_palette_command(&action, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(self.s(12.5)))
                                .text_color(if selected { t.fg } else { t.fg_muted })
                                .child(cmd.label),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .items_center()
                                .gap(px(self.s(6.0)))
                                .when(!cmd.keys.is_empty(), |el| {
                                    el.child(
                                        div().flex().items_center().gap(px(self.s(3.0))).children(cmd.keys.into_iter().map(|k| {
                                            div()
                                                .px(px(self.s(5.0)))
                                                .py(px(self.s(1.0)))
                                                .rounded(px(self.s(3.0)))
                                                .bg(rgba(0xffffff12))
                                                .text_size(px(self.s(10.0)))
                                                .text_color(t.fg_muted)
                                                .child(k)
                                        })),
                                    )
                                })
                                .when(is_recent && (selected || hovered || i == 0), |el| {
                                    el.child(div().text_size(px(self.s(10.5))).text_color(t.fg_muted).child("recently used"))
                                })
                                .when(selected || hovered, |el| {
                                    el.child(
                                        div()
                                            .id(("cmd-close", i))
                                            .cursor_pointer()
                                            .size(px(self.s(18.0)))
                                            .rounded(px(self.s(3.0)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_size(px(self.s(12.5)))
                                            .text_color(t.fg_muted)
                                            .hover(|d| d.bg(rgba(0xffffff18)).text_color(t.fg))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                            .on_click(cx.listener(move |wb, _, _, cx| {
                                                cx.stop_propagation();
                                                if is_recent {
                                                    wb.config.remove_recent_command(&action_rm);
                                                    wb.config.save();
                                                } else {
                                                    wb.overlay = OverlayMode::None;
                                                    wb.overlay_hovered = None;
                                                }
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                                }),
                        )
                }));
            }
            OverlayMode::QuickOpen => {
                let (file_q, line_no) = parse_quick_open_query(&self.overlay_query);
                if file_q.is_empty() && let Some(target_line) = line_no {
                    let cur_name = self.editor.as_ref().map(|e| e.title()).unwrap_or_default();
                    let total_lines = self.editor.as_ref().map(|e| e.lines.len()).unwrap_or(0);
                    card = card.child(
                        div()
                            .h(px(self.s(28.0)))
                            .px(px(self.s(10.0)))
                            .rounded(px(self.s(5.0)))
                            .bg(t.list_active)
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(self.s(12.5)))
                            .text_color(t.fg)
                            .child(format!("Go to line {target_line} in {cur_name}"))
                            .child(div().text_size(px(self.s(11.0))).text_color(t.fg_muted).child(format!("1–{total_lines}"))),
                    );
                } else {
                    let active_dirty_path = self.editor.as_ref().filter(|e| e.dirty).and_then(|e| e.path.clone());
                    let items = self.filtered_quick_open_items();
                    let start = self.overlay_scroll.min(items.len().saturating_sub(max_rows));
                    card = card.children(items.into_iter().enumerate().skip(start).take(max_rows).map(|(i, item)| {
                        let selected = i == self.overlay_index;
                        let hovered = self.overlay_hovered == Some(i);
                        let p = item.path.clone();
                        let p_rm = item.path.clone();
                        let is_dirty = active_dirty_path.as_ref() == Some(&item.path);
                        let icon_path = material_icon_path(&item.name, false, false);
                        div()
                            .id(("qo-row", i))
                            .cursor_pointer()
                            .h(px(self.s(28.0)))
                            .px(px(self.s(10.0)))
                            .rounded(px(self.s(5.0)))
                            .bg(if selected { t.list_active } else { rgba(0x00000000) })
                            .hover(|d| d.bg(t.list_hover))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(self.s(10.0)))
                            .on_hover(cx.listener(move |wb, is_h: &bool, _, cx| {
                                if *is_h {
                                    wb.overlay_hovered = Some(i);
                                    cx.notify();
                                } else if wb.overlay_hovered == Some(i) {
                                    wb.overlay_hovered = None;
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |wb, _, _, cx| {
                                wb.open_file(p.clone(), cx);
                                if let Some(target_line) = line_no
                                    && let Some(buf) = &mut wb.editor
                                {
                                    buf.cursor_line = target_line.saturating_sub(1).min(buf.lines.len().saturating_sub(1));
                                    buf.cursor_col = 0;
                                    buf.clamp_cursor();
                                    buf.scroll_line = (buf.cursor_line as f32 - 6.0).max(0.0);
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(self.s(7.0)))
                                    .overflow_hidden()
                                    .map(|el| match icon_path {
                                        Some(ip) => el.child(gpui::img(ip).size(px(self.s(15.0))).flex_none()),
                                        None => el.child(div().text_size(px(self.s(11.0))).text_color(t.fg_muted).child("•")),
                                    })
                                    .child(div().flex_none().whitespace_nowrap().text_size(px(self.s(12.5))).text_color(t.fg).child(item.name))
                                    .when(!item.rel_dir.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                .text_size(px(self.s(11.0)))
                                                .text_color(t.fg_muted)
                                                .child(item.rel_dir),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(px(self.s(6.0)))
                                    .when(item.is_recent && (selected || hovered || i == 0), |el| {
                                        el.child(div().text_size(px(self.s(10.5))).text_color(t.fg_muted).child("recently opened"))
                                    })
                                    .when(is_dirty, |el| {
                                        el.child(div().flex_none().size(px(self.s(6.0))).rounded_full().bg(t.fg))
                                    })
                                    .when(selected || hovered, |el| {
                                        el.child(
                                            div()
                                                .id(("qo-close", i))
                                                .cursor_pointer()
                                                .size(px(self.s(18.0)))
                                                .rounded(px(self.s(3.0)))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(self.s(12.5)))
                                                .text_color(t.fg_muted)
                                                .hover(|d| d.bg(rgba(0xffffff18)).text_color(t.fg))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                                .on_click(cx.listener(move |wb, _, _, cx| {
                                                    cx.stop_propagation();
                                                    if item.is_recent {
                                                        wb.config.remove_recent_file(&p_rm);
                                                        wb.config.save();
                                                    } else {
                                                        wb.overlay = OverlayMode::None;
                                                        wb.overlay_hovered = None;
                                                    }
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        )
                                    }),
                            )
                    }));
                }
            }
            OverlayMode::None => {}
        }

        // Blur-only style backdrop: keeps editor colors crisp and opaque (no washed-out translucent fade!).
        Some(
            div()
                .id("command-palette-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000044))
                .on_scroll_wheel(|_, _, cx| {
                    cx.stop_propagation();
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|wb, _, _, cx| {
                        wb.overlay = OverlayMode::None;
                        cx.notify();
                    }),
                )
                .child(card),
        )
    }

    fn render_context_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.context_menu.clone()?;
        let t = &self.theme;
        let has_clip = self.file_clipboard.is_some();
        let workspace = self.workspace.clone();

        #[derive(Clone)]
        enum CtxAction {
            NewFile(PathBuf),
            NewFolder(PathBuf),
            OpenFile(PathBuf),
            OpenInTerminal(PathBuf, bool),
            Reveal(PathBuf),
            Cut(PathBuf),
            Copy(PathBuf),
            Paste(PathBuf),
            CopyPath(PathBuf),
            CopyRelativePath(PathBuf),
            Rename(PathBuf),
            Delete(PathBuf, bool),
            Refresh,
            Sep,
        }

        let mut items: Vec<(&'static str, &'static str, bool, CtxAction)> = Vec::new();
        match (menu.target.clone(), menu.is_dir) {
            (Some(path), true) => {
                let target_dir = path.clone();
                items.push(("New File…", "", true, CtxAction::NewFile(target_dir.clone())));
                items.push(("New Folder…", "", true, CtxAction::NewFolder(target_dir.clone())));
                items.push(("Open in Integrated Terminal", "", true, CtxAction::OpenInTerminal(path.clone(), true)));
                items.push(("Reveal in File Manager", "", true, CtxAction::Reveal(path.clone())));
                items.push(("", "", false, CtxAction::Sep));
                items.push(("Cut", "", true, CtxAction::Cut(path.clone())));
                items.push(("Copy", "", true, CtxAction::Copy(path.clone())));
                items.push(("Paste", "", has_clip, CtxAction::Paste(target_dir)));
                items.push(("", "", false, CtxAction::Sep));
                items.push(("Copy Path", "", true, CtxAction::CopyPath(path.clone())));
                items.push(("Copy Relative Path", "", true, CtxAction::CopyRelativePath(path.clone())));
                items.push(("", "", false, CtxAction::Sep));
                items.push(("Rename…", "F2", true, CtxAction::Rename(path.clone())));
                items.push(("Delete", "", true, CtxAction::Delete(path, false)));
            }
            (Some(path), false) => {
                let parent_dir = path.parent().map(Path::to_path_buf).or_else(|| workspace.clone()).unwrap_or_else(|| path.clone());
                items.push(("Open", "", true, CtxAction::OpenFile(path.clone())));
                items.push(("Open in Integrated Terminal", "", true, CtxAction::OpenInTerminal(path.clone(), false)));
                items.push(("Reveal in File Manager", "", true, CtxAction::Reveal(path.clone())));
                items.push(("", "", false, CtxAction::Sep));
                items.push(("Cut", "", true, CtxAction::Cut(path.clone())));
                items.push(("Copy", "", true, CtxAction::Copy(path.clone())));
                items.push(("Paste", "", has_clip, CtxAction::Paste(parent_dir)));
                items.push(("", "", false, CtxAction::Sep));
                items.push(("Copy Path", "", true, CtxAction::CopyPath(path.clone())));
                items.push(("Copy Relative Path", "", true, CtxAction::CopyRelativePath(path.clone())));
                items.push(("", "", false, CtxAction::Sep));
                items.push(("Rename…", "F2", true, CtxAction::Rename(path.clone())));
                items.push(("Delete", "", true, CtxAction::Delete(path, false)));
            }
            (None, _) => {
                if let Some(root) = workspace {
                    items.push(("New File…", "", true, CtxAction::NewFile(root.clone())));
                    items.push(("New Folder…", "", true, CtxAction::NewFolder(root.clone())));
                    items.push(("Open in Integrated Terminal", "", true, CtxAction::OpenInTerminal(root.clone(), true)));
                    items.push(("Reveal in File Manager", "", true, CtxAction::Reveal(root.clone())));
                    items.push(("", "", false, CtxAction::Sep));
                    items.push(("Paste", "", has_clip, CtxAction::Paste(root)));
                    items.push(("", "", false, CtxAction::Sep));
                }
                items.push(("Refresh Explorer", "", true, CtxAction::Refresh));
            }
        }

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let menu_w = self.s(226.0);
        let est_h = items
            .iter()
            .map(|(_, _, _, a)| if matches!(a, CtxAction::Sep) { self.s(9.0) } else { self.s(26.0) })
            .sum::<f32>()
            + self.s(12.0);
        let left = menu.pos_x.min((vp_w - menu_w - 8.0).max(8.0)).max(8.0);
        let top = menu.pos_y.min((vp_h - est_h - 8.0).max(8.0)).max(8.0);

        let card = div()
            .id("explorer-ctx-card")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(menu_w))
            .p(px(self.s(5.0)))
            .rounded(px(self.s(8.0)))
            .bg(t.elevated_bg)
            .shadow(vec![BoxShadow {
                color: rgba(0x00000088).into(),
                offset: point(px(0.0), px(10.0)),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .children(items.into_iter().enumerate().map(|(i, (label, shortcut, enabled, action))| {
                if matches!(action, CtxAction::Sep) {
                    return div()
                        .id(("ctx-sep", i))
                        .my(px(self.s(4.0)))
                        .mx(px(self.s(8.0)))
                        .h(px(1.0))
                        .bg(t.list_hover)
                        .into_any_element();
                }
                let is_delete = matches!(action, CtxAction::Delete(..));
                div()
                    .id(("ctx-item", i))
                    .h(px(self.s(26.0)))
                    .px(px(self.s(10.0)))
                    .rounded(px(self.s(5.0)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(enabled, |el| el.cursor_pointer().hover(|d| d.bg(t.list_hover)))
                    .when(!enabled, |el| el.opacity(0.45))
                    .child(
                        div()
                            .text_size(px(self.s(12.0)))
                            .text_color(if !enabled {
                                t.fg_muted
                            } else if is_delete {
                                t.diag_error
                            } else {
                                t.fg
                            })
                            .child(label),
                    )
                    .when(!shortcut.is_empty(), |el| {
                        el.child(div().text_size(px(self.s(10.5))).text_color(t.fg_muted).child(shortcut))
                    })
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |wb, _, _, cx| {
                            wb.context_menu = None;
                            match action.clone() {
                                CtxAction::NewFile(dir) => wb.start_new_item(dir, false),
                                CtxAction::NewFolder(dir) => wb.start_new_item(dir, true),
                                CtxAction::OpenFile(p) => wb.open_file(p, cx),
                                CtxAction::OpenInTerminal(p, is_dir) => wb.open_in_integrated_terminal(&p, is_dir),
                                CtxAction::Reveal(p) => cx.reveal_path(&p),
                                CtxAction::Cut(p) => {
                                    wb.file_clipboard = Some(FileClipboard { path: p, is_cut: true });
                                    wb.status_toast = Some("Cut to clipboard".into());
                                }
                                CtxAction::Copy(p) => {
                                    wb.file_clipboard = Some(FileClipboard { path: p, is_cut: false });
                                    wb.status_toast = Some("Copied to clipboard".into());
                                }
                                CtxAction::Paste(dir) => wb.paste_into(&dir, cx),
                                CtxAction::CopyPath(p) => {
                                    cx.write_to_clipboard(ClipboardItem::new_string(p.display().to_string()));
                                    wb.status_toast = Some("Copied path".into());
                                }
                                CtxAction::CopyRelativePath(p) => {
                                    let rel = wb
                                        .workspace
                                        .as_ref()
                                        .and_then(|root| p.strip_prefix(root).ok())
                                        .unwrap_or(&p);
                                    cx.write_to_clipboard(ClipboardItem::new_string(rel.display().to_string()));
                                    wb.status_toast = Some("Copied relative path".into());
                                }
                                CtxAction::Rename(p) => wb.start_rename(p),
                                CtxAction::Delete(p, perm) => wb.delete_path(&p, perm, cx),
                                CtxAction::Refresh => {
                                    wb.rebuild_tree();
                                    if let Some(root) = wb.workspace.clone() {
                                        wb.refresh_git_async(root, cx);
                                    }
                                }
                                CtxAction::Sep => {}
                            }
                            cx.notify();
                        }))
                    })
                    .into_any_element()
            }));

        Some(
            div()
                .id("explorer-ctx-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|wb, _, _, cx| {
                        wb.context_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|wb, _, _, cx| {
                        wb.context_menu = None;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }

    fn render_editor_context_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let menu = self.editor_ctx_menu.clone()?;
        let t = &self.theme;
        let has_sel = self.editor.as_ref().is_some_and(|b| b.selection_range().is_some());

        #[derive(Clone, Copy)]
        enum EdAction {
            Cut,
            Copy,
            Paste,
            ToggleComment,
            Indent,
            Outdent,
            Duplicate,
            Uppercase,
            Lowercase,
            FindSel,
            DeleteSel,
            SelectAll,
            Sep,
        }

        let items: Vec<(&'static str, &'static str, bool, EdAction)> = vec![
            ("Cut", "Ctrl+X", true, EdAction::Cut),
            ("Copy", "Ctrl+C", true, EdAction::Copy),
            ("Paste", "Ctrl+V", true, EdAction::Paste),
            ("", "", false, EdAction::Sep),
            ("Toggle Line Comment", "Ctrl+/", true, EdAction::ToggleComment),
            ("Indent Lines", "Tab", true, EdAction::Indent),
            ("Outdent Lines", "Shift+Tab", true, EdAction::Outdent),
            ("Duplicate", "Ctrl+D", true, EdAction::Duplicate),
            ("", "", false, EdAction::Sep),
            ("UPPERCASE", "", has_sel, EdAction::Uppercase),
            ("lowercase", "", has_sel, EdAction::Lowercase),
            ("Find Selection", "Ctrl+F", has_sel, EdAction::FindSel),
            ("Delete Selection", "Del", has_sel, EdAction::DeleteSel),
            ("", "", false, EdAction::Sep),
            ("Select All", "Ctrl+A", true, EdAction::SelectAll),
        ];

        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let menu_w = self.s(226.0);
        let est_h = items
            .iter()
            .map(|(_, _, _, a)| if matches!(a, EdAction::Sep) { self.s(9.0) } else { self.s(26.0) })
            .sum::<f32>()
            + self.s(12.0);
        let left = menu.pos_x.min((vp_w - menu_w - 8.0).max(8.0)).max(8.0);
        let top = menu.pos_y.min((vp_h - est_h - 8.0).max(8.0)).max(8.0);

        let card = div()
            .id("editor-ctx-card")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(menu_w))
            .p(px(self.s(5.0)))
            .rounded(px(self.s(8.0)))
            .bg(t.elevated_bg)
            .shadow(vec![BoxShadow {
                color: rgba(0x00000088).into(),
                offset: point(px(0.0), px(10.0)),
                blur_radius: px(28.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .children(items.into_iter().enumerate().map(|(i, (label, shortcut, enabled, action))| {
                if matches!(action, EdAction::Sep) {
                    return div()
                        .id(("ectx-sep", i))
                        .my(px(self.s(4.0)))
                        .mx(px(self.s(8.0)))
                        .h(px(1.0))
                        .bg(t.list_hover)
                        .into_any_element();
                }
                let is_del = matches!(action, EdAction::DeleteSel);
                div()
                    .id(("ectx-item", i))
                    .h(px(self.s(26.0)))
                    .px(px(self.s(10.0)))
                    .rounded(px(self.s(5.0)))
                    .flex()
                    .items_center()
                    .justify_between()
                    .when(enabled, |el| el.cursor_pointer().hover(|d| d.bg(t.list_hover)))
                    .when(!enabled, |el| el.opacity(0.45))
                    .child(
                        div()
                            .text_size(px(self.s(12.0)))
                            .text_color(if is_del && enabled { t.diag_error } else if enabled { t.fg } else { t.fg_muted })
                            .child(label),
                    )
                    .when(!shortcut.is_empty(), |el| {
                        el.child(div().text_size(px(self.s(10.5))).text_color(t.fg_muted).child(shortcut))
                    })
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |wb, _, _, cx| {
                            wb.editor_ctx_menu = None;
                            let mut edited = false;
                            match action {
                                EdAction::Cut => {
                                    if let Some(b) = &mut wb.editor {
                                        let txt = if let Some(sel) = b.selected_text() {
                                            b.delete_selection();
                                            sel
                                        } else {
                                            b.snapshot_undo();
                                            let line = b.lines.remove(b.cursor_line);
                                            if b.lines.is_empty() {
                                                b.lines.push(String::new());
                                            }
                                            b.cursor_line = b.cursor_line.min(b.lines.len().saturating_sub(1));
                                            b.cursor_col = 0;
                                            b.dirty = true;
                                            b.refresh_derived();
                                            format!("{line}\n")
                                        };
                                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                        edited = true;
                                    }
                                }
                                EdAction::Copy => {
                                    if let Some(b) = &wb.editor {
                                        let txt = b.selected_text().unwrap_or_else(|| format!("{}\n", b.lines[b.cursor_line]));
                                        cx.write_to_clipboard(ClipboardItem::new_string(txt));
                                        wb.status_toast = Some("Copied".into());
                                    }
                                }
                                EdAction::Paste => {
                                    if let (Some(b), Some(clip)) = (&mut wb.editor, cx.read_from_clipboard().and_then(|c| c.text())) {
                                        b.insert_text(&clip);
                                        edited = true;
                                    }
                                }
                                EdAction::ToggleComment => {
                                    if let Some(b) = &mut wb.editor {
                                        b.toggle_comment_selection();
                                        edited = true;
                                    }
                                }
                                EdAction::Indent => {
                                    if let Some(b) = &mut wb.editor {
                                        b.indent_selection(false);
                                        edited = true;
                                    }
                                }
                                EdAction::Outdent => {
                                    if let Some(b) = &mut wb.editor {
                                        b.indent_selection(true);
                                        edited = true;
                                    }
                                }
                                EdAction::Duplicate => {
                                    if let Some(b) = &mut wb.editor {
                                        b.duplicate_selection_or_line();
                                        edited = true;
                                    }
                                }
                                EdAction::Uppercase => {
                                    if let Some(b) = &mut wb.editor {
                                        b.transform_selection(|s| s.to_uppercase());
                                        edited = true;
                                    }
                                }
                                EdAction::Lowercase => {
                                    if let Some(b) = &mut wb.editor {
                                        b.transform_selection(|s| s.to_lowercase());
                                        edited = true;
                                    }
                                }
                                EdAction::FindSel => {
                                    if let Some(b) = &mut wb.editor
                                        && let Some(sel) = b.selected_text()
                                    {
                                        b.find_query = sel;
                                        b.find_cursor = b.find_query.len();
                                        b.open_find();
                                    }
                                }
                                EdAction::DeleteSel => {
                                    if let Some(b) = &mut wb.editor {
                                        edited = b.delete_selection();
                                    }
                                }
                                EdAction::SelectAll => {
                                    if let Some(b) = &mut wb.editor {
                                        b.select_all();
                                    }
                                }
                                EdAction::Sep => {}
                            }
                            if edited {
                                wb.last_edit_at = Some(Instant::now());
                                wb.notify_lsp_change();
                            }
                            cx.notify();
                        }))
                    })
                    .into_any_element()
            }));

        Some(
            div()
                .id("editor-ctx-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|wb, _, _, cx| {
                        wb.editor_ctx_menu = None;
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|wb, _, _, cx| {
                        wb.editor_ctx_menu = None;
                        cx.notify();
                    }),
                )
                .child(card)
                .into_any_element(),
        )
    }
}

fn sh_quote(s: &str) -> String {
    #[cfg(windows)]
    {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
    #[cfg(not(windows))]
    {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn display_short_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    let home = crate::platform::home_dir();
    let hs = home.to_string_lossy();
    if !hs.is_empty() && s.starts_with(hs.as_ref()) {
        format!("~{}", &s[hs.len()..])
    } else {
        s.into_owned()
    }
}

fn rgb_hex(c: u32) -> Rgba {
    rgba((c << 8) | 0xff)
}

fn absolute_path(path: &Path) -> PathBuf {
    if let Ok(abs) = std::fs::canonicalize(path) {
        return abs;
    }
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
}

fn parse_cargo_bin_for_path(cargo_root: &Path, rel_norm: &str) -> Option<String> {
    let text = std::fs::read_to_string(cargo_root.join("Cargo.toml")).ok()?;
    let mut in_bin = false;
    let mut name: Option<String> = None;
    let mut bin_path: Option<String> = None;
    let flush = |n: &mut Option<String>, p: &mut Option<String>| -> Option<String> {
        let matched = p.as_deref().map(|v| v.trim_start_matches("./").replace('\\', "/")) == Some(rel_norm.to_owned());
        let out = if matched { n.clone() } else { None };
        *n = None;
        *p = None;
        out
    };
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line == "[[bin]]" {
            if let Some(hit) = flush(&mut name, &mut bin_path) {
                return Some(hit);
            }
            in_bin = true;
            continue;
        }
        if line.starts_with('[') {
            if in_bin && let Some(hit) = flush(&mut name, &mut bin_path) {
                return Some(hit);
            }
            in_bin = false;
            continue;
        }
        if !in_bin {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let val = v.trim().trim_matches('"').trim_matches('\'').to_owned();
            match k.trim() {
                "name" => name = Some(val),
                "path" => bin_path = Some(val),
                _ => {}
            }
        }
    }
    if in_bin {
        flush(&mut name, &mut bin_path)
    } else {
        None
    }
}

fn manifest_has_package(manifest: &Path) -> bool {
    std::fs::read_to_string(manifest).is_ok_and(|t| t.lines().any(|l| l.trim() == "[package]"))
}

fn find_cargo_package_root(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        let manifest = d.join("Cargo.toml");
        if manifest.is_file() && manifest_has_package(&manifest) {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

fn run_command_for_file(path: &Path, has_fn_main: bool) -> Result<(String, PathBuf), String> {
    let abs = absolute_path(path);
    let file_name = abs.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let is_rs = abs.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("rs"));
    let parent_dir = || {
        abs.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    let rustc_cmd = || {
        let p = sh_quote(&abs.to_string_lossy());
        let bin = crate::platform::temp_run_bin();
        let b = sh_quote(&bin.to_string_lossy());
        Ok((format!("rustc {p} -o {b} && {b}"), parent_dir()))
    };

    if file_name.eq_ignore_ascii_case("Cargo.toml") {
        let dir = parent_dir();
        if manifest_has_package(&abs) {
            return Ok(("cargo run".to_owned(), dir));
        }
        return Err("Virtual workspace Cargo.toml — open a crate's main.rs to run".into());
    }
    if !is_rs {
        return Err("Open a Rust file or Cargo.toml to run".into());
    }

    let Some(cargo_root) = find_cargo_package_root(&abs) else {
        return rustc_cmd();
    };
    let Ok(rel) = abs.strip_prefix(&cargo_root) else {
        return rustc_cmd();
    };
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    if rel_str == "src/main.rs" {
        return Ok(("cargo run".to_owned(), cargo_root));
    }
    if let Some(bin_name) = parse_cargo_bin_for_path(&cargo_root, &rel_str) {
        return Ok((format!("cargo run --bin {}", sh_quote(&bin_name)), cargo_root));
    }
    if let Some(rest) = rel_str.strip_prefix("src/bin/")
        && let Some(name) = rest.strip_suffix("/main.rs").or_else(|| rest.strip_suffix(".rs"))
        && !name.contains('/')
    {
        return Ok((format!("cargo run --bin {}", sh_quote(name)), cargo_root));
    }
    if let Some(rest) = rel_str.strip_prefix("examples/")
        && let Some(name) = rest.strip_suffix("/main.rs").or_else(|| rest.strip_suffix(".rs"))
        && !name.contains('/')
    {
        return Ok((format!("cargo run --example {}", sh_quote(name)), cargo_root));
    }
    if let Some(rest) = rel_str.strip_prefix("tests/")
        && let Some(name) = rest.strip_suffix("/main.rs").or_else(|| rest.strip_suffix(".rs"))
        && !name.contains('/')
    {
        return Ok((format!("cargo test --test {}", sh_quote(name)), cargo_root));
    }
    // Scratch file with its own `fn main` inside a Cargo folder: compile and run THIS file directly.
    if has_fn_main {
        return rustc_cmd();
    }
    if cargo_root.join("src/main.rs").is_file() {
        Ok(("cargo run".to_owned(), cargo_root))
    } else if cargo_root.join("src/lib.rs").is_file() {
        Ok(("cargo test --lib".to_owned(), cargo_root))
    } else {
        Ok(("cargo run".to_owned(), cargo_root))
    }
}

fn find_cargo_workspace_root(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        let manifest = d.join("Cargo.toml");
        if manifest.is_file()
            && std::fs::read_to_string(&manifest).is_ok_and(|t| t.contains("[workspace]"))
        {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

fn find_cargo_root(file: &Path) -> Option<PathBuf> {
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d.join("Cargo.toml").is_file() {
            return Some(d.to_path_buf());
        }
        dir = d.parent();
    }
    None
}

fn word_prefix_at(line: &str, col: usize) -> (usize, &str) {
    let c = col.min(line.len());
    let c = if line.is_char_boundary(c) { c } else { line.len() };
    let bytes = line.as_bytes();
    let mut start = c;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    (start, &line[start..c])
}

fn completion_kind_badge(kind: u64, t: &ThemePalette) -> (&'static str, Rgba) {
    match kind {
        2..=4 => ("f", rgba(0xb180d7ff)),   // Method / Function / Constructor (VS Code purple)
        5 | 6 | 10 => ("v", rgba(0x75beffff)),  // Field / Variable / Property (VS Code blue)
        7 | 8 | 22 | 23 => ("S", rgba(0xee9d28ff)), // Class / Interface / Struct / Type (amber)
        9 => ("M", t.fg_muted),                 // Module
        11 | 13 | 20 => ("E", rgba(0xee9d28ff)), // Unit / Enum / EnumMember
        14 => ("k", rgba(0xc792eaff)),          // Keyword
        15 => ("s", rgba(0x89ddffff)),          // Snippet / Macro
        21 => ("c", rgba(0xffcb6bff)),          // Constant
        _ => ("•", rgba(0x75beffff)),
    }
}

/// Fuzzy-scores a candidate against `prefix` (inspired by `rokartur/rscode`'s `suggest.rs`).
/// Higher score = better match; `None` = does not match.
fn fuzzy_score(target: &str, prefix: &str) -> Option<i32> {
    if prefix.is_empty() {
        return Some(0);
    }
    let t_low = target.to_lowercase();
    let p_low = prefix.to_lowercase();
    if target.starts_with(prefix) {
        return Some(1000 - (target.len() as i32).min(200));
    }
    if t_low.starts_with(&p_low) {
        return Some(900 - (target.len() as i32).min(200));
    }
    if let Some(idx) = t_low.find(&p_low) {
        return Some(700 - idx as i32 * 4 - (target.len() as i32).min(150));
    }
    // Subsequence fuzzy match with word-boundary bonus.
    let mut score = 400i32;
    let mut t_iter = t_low.char_indices().peekable();
    let mut prev_idx: Option<usize> = None;
    for pch in p_low.chars() {
        let mut found = None;
        for (bi, tch) in t_iter.by_ref() {
            if tch == pch {
                found = Some(bi);
                break;
            }
        }
        let bi = found?;
        if bi == 0 || target.as_bytes().get(bi.saturating_sub(1)).is_some_and(|b| matches!(b, b'_' | b'.' | b':' | b'-')) {
            score += 20;
        }
        if prev_idx.is_some_and(|p| bi == p + 1) {
            score += 15;
        } else {
            score -= 5;
        }
        prev_idx = Some(bi);
    }
    Some(score - (target.len() as i32).min(120))
}

/// Returns UTF-8 byte ranges in `label` matching `prefix` for cyan highlight rendering.
fn fuzzy_match_ranges(label: &str, prefix: &str) -> Vec<std::ops::Range<usize>> {
    if prefix.is_empty() {
        return Vec::new();
    }
    let l_low = label.to_lowercase();
    let p_low = prefix.to_lowercase();
    if let Some(pos) = l_low.find(&p_low) {
        let end = pos + p_low.len();
        if label.is_char_boundary(pos) && label.is_char_boundary(end) {
            return std::iter::once(pos..end).collect();
        }
    }
    let mut ranges = Vec::new();
    let mut li = label.char_indices();
    for pch in p_low.chars() {
        for (bi, lch) in li.by_ref() {
            if lch.to_lowercase().next() == Some(pch) {
                ranges.push(bi..bi + lch.len_utf8());
                break;
            }
        }
    }
    ranges
}

fn filtered_completion_indices(items: &[CompletionItem], prefix: &str) -> Vec<usize> {
    if items.is_empty() {
        return Vec::new();
    }
    if prefix.is_empty() {
        let mut idxs: Vec<usize> = (0..items.len()).collect();
        idxs.sort_by(|&a, &b| {
            items[b]
                .preselect
                .cmp(&items[a].preselect)
                .then_with(|| items[a].sort_text.cmp(&items[b].sort_text))
        });
        return idxs;
    }
    let mut scored: Vec<(i32, bool, &str, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let s = fuzzy_score(&it.filter_text, prefix).or_else(|| fuzzy_score(&it.label, prefix))?;
            Some((s, it.preselect, it.sort_text.as_str(), i))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| a.2.cmp(b.2)));
    scored.into_iter().map(|t| t.3).collect()
}

fn measure_text_x(window: &Window, font_family: &str, font_sz: f32, text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let ts = window.text_system();
    let f = gpui::font(SharedString::from(font_family.to_owned()));
    let fid = ts.resolve_font(&f);
    let mut x = 0.0f32;
    for ch in text.chars() {
        x += ts.advance(fid, px(font_sz), ch).map(|s| f32::from(s.width)).unwrap_or(font_sz * 0.56);
    }
    x
}

fn increment_file_name(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let candidate = dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = if is_dir {
        (name, "")
    } else if let Some((s, e)) = name.rsplit_once('.') {
        if s.is_empty() { (name, "") } else { (s, e) }
    } else {
        (name, "")
    };
    let dot_ext = if ext.is_empty() { String::new() } else { format!(".{ext}") };
    for n in 1..1000 {
        let next_name = if n == 1 {
            format!("{stem} copy{dot_ext}")
        } else {
            format!("{stem} copy {n}{dot_ext}")
        };
        let next = dir.join(next_name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem} copy{dot_ext}"))
}

fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst_path)?;
        } else {
            std::fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

fn material_icons_dir() -> Option<&'static PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let home = crate::platform::home_dir();
        for parent in [home.join(".rscode/extensions"), home.join(".vscode/extensions")] {
            let Ok(entries) = std::fs::read_dir(parent) else { continue };
            let mut found: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("pkief.material-icon-theme-"))
                        && p.join("icons").is_dir()
                })
                .collect();
            found.sort();
            if let Some(best) = found.pop() {
                return Some(best.join("icons"));
            }
        }
        None
    })
    .as_ref()
}

fn material_icon_path(name: &str, is_dir: bool, expanded: bool) -> Option<PathBuf> {
    let dir = material_icons_dir()?;
    let lower = name.to_lowercase();
    let icon_name = if is_dir {
        match (lower.as_str(), expanded) {
            ("src", true) => "folder-src-open",
            ("src", false) => "folder-src",
            (".vscode", true) => "folder-vscode-open",
            (".vscode", false) => "folder-vscode",
            (_, true) => {
                let custom = dir.join(format!("folder-{lower}-open.svg"));
                if custom.is_file() {
                    return Some(custom);
                }
                "folder-open"
            }
            (_, false) => {
                let custom = dir.join(format!("folder-{lower}.svg"));
                if custom.is_file() {
                    return Some(custom);
                }
                "folder"
            }
        }
    } else if lower == ".gitignore" || lower == ".gitattributes" || lower == ".gitmodules" {
        "git"
    } else if lower == "cargo.toml" {
        "toml"
    } else if lower == "cargo.lock" {
        "lock"
    } else if let Some((_, ext)) = lower.rsplit_once('.') {
        match ext {
            "rs" => "rust",
            "json" | "jsonc" => "json",
            "toml" => "toml",
            "md" | "markdown" => "markdown",
            "py" => "python",
            "js" | "mjs" | "cjs" => "javascript",
            "ts" | "mts" => "typescript",
            "c" | "h" => "c",
            "cpp" | "cc" | "cxx" | "hpp" => "cpp",
            "html" | "htm" => "html",
            "css" | "scss" => "css",
            "sh" | "bash" | "zsh" => "console",
            "yaml" | "yml" => "yaml",
            "lock" => "lock",
            "ini" | "conf" | "cfg" => "settings",
            _ => {
                let custom = dir.join(format!("{ext}.svg"));
                if custom.is_file() {
                    return Some(custom);
                }
                "file"
            }
        }
    } else {
        "file"
    };
    let path = dir.join(format!("{icon_name}.svg"));
    path.is_file().then_some(path)
}

fn fetch_openvsx_latest_version(id: &str) -> Option<String> {
    if !crate::security::is_valid_extension_id(id) {
        return None;
    }
    let (publisher, name) = id.split_once('.')?;
    let url = format!("https://open-vsx.org/api/{publisher}/{name}");
    let out = Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--tlsv1.2", "--max-time", "6", "--", &url])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    if json.get("preRelease").and_then(serde_json::Value::as_bool).unwrap_or(false) {
        return None;
    }
    json.get("version").and_then(serde_json::Value::as_str).map(str::to_owned)
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    for entry in rd.flatten() {
        let p = entry.path();
        if let Ok(md) = std::fs::symlink_metadata(&p) {
            if md.is_file() {
                total += md.len();
            } else if md.is_dir() && p.file_name().is_none_or(|n| n != "node_modules") {
                total += dir_size_bytes(&p);
            }
        }
    }
    total
}

fn format_dir_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn discover_extensions(active_theme: &str) -> Vec<ExtensionInfo> {
    let mut out = Vec::new();
    // Built-in toggleable Rust Syntax extension (enhanced native grammar rules in `src/syntax.rs`).
    out.push(ExtensionInfo {
        id: "builtin.rust-syntax".into(),
        name: "Rust Syntax".into(),
        publisher: "RSCode Built-in".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        description: "Enhanced native Rust grammar rules (lifetimes, escaped chars, byte/raw strings, Self, ALL_CAPS constants, dyn/do/try/yield). Toggle Enable/Disable anytime.".into(),
        categories: vec!["Programming Languages".into(), "Built-in".into()],
        icon_path: None,
        dir: None,
        repo_url: Some("https://github.com/c1ph3r-1337/rscode".into()),
        is_theme: false,
        is_builtin: true,
        active: false,
        preset: None,
    });
    for name in ThemePalette::preset_names() {
        out.push(ExtensionInfo {
            id: format!("theme:{name}"),
            name: (*name).to_owned(),
            publisher: "Built-in Theme".into(),
            version: "1.0.0".into(),
            description: format!("Built-in {name} color theme preset for rscode."),
            categories: vec!["Themes".into()],
            icon_path: None,
            dir: None,
            repo_url: None,
            is_theme: true,
            is_builtin: true,
            active: *name == active_theme,
            preset: Some((*name).to_owned()),
        });
    }
    // Discover ONLY extensions that genuinely work natively inside rscode (deduplicated by ID, newest version).
    // Non-native VS Code JS/TS extensions and non-built-in theme JSONs are intentionally excluded.
    let is_native_ext = |id: &str| {
        matches!(
            id.to_ascii_lowercase().as_str(),
            "rust-lang.rust-analyzer"
                | "tamasfe.even-better-toml"
                | "fill-labs.dependi"
                | "pkief.material-icon-theme"
        )
    };
    let home = crate::platform::home_dir();
    let ext_json = home.join(".vscode/extensions/extensions.json");
    let mut by_id: HashMap<String, (String, PathBuf)> = HashMap::new();
    if let Ok(text) = std::fs::read_to_string(ext_json)
        && let Ok(serde_json::Value::Array(entries)) = serde_json::from_str(&text)
    {
        for e in entries {
            let id = e["identifier"]["id"].as_str().unwrap_or_default().to_owned();
            if id.is_empty() || !is_native_ext(&id) {
                continue;
            }
            let ver = e["version"].as_str().unwrap_or("0.0.0").to_owned();
            let dir = e["location"]["path"]
                .as_str()
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".vscode/extensions").join(format!("{id}-{ver}")));
            let replace = match by_id.get(&id) {
                None => true,
                Some((old_ver, _)) => crate::crates::is_newer_version(old_ver, &ver),
            };
            if replace {
                by_id.insert(id, (ver, dir));
            }
        }
    }
    let mut installed: Vec<ExtensionInfo> = by_id
        .into_iter()
        .map(|(id, (ver, dir))| {
            let (pub_name, fallback_name) = id.split_once('.').unwrap_or(("vscode", id.as_str()));
            let pkg: serde_json::Value = std::fs::read_to_string(dir.join("package.json"))
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(serde_json::Value::Null);
            let raw_display = pkg["displayName"].as_str().unwrap_or(fallback_name);
            let name = if raw_display.starts_with('%') { fallback_name.to_owned() } else { raw_display.to_owned() };
            let raw_desc = pkg["description"].as_str().unwrap_or("");
            let description = if id.eq_ignore_ascii_case("tamasfe.even-better-toml") {
                match find_taplo_backend() {
                    Some(b) => format!("Native TOML tokenizer + Taplo LSP ({}).", b.label()),
                    None => "Native TOML tokenizer active. Install `taplo` or `node` for full LSP schema diagnostics & formatting.".into(),
                }
            } else if raw_desc.starts_with('%') {
                String::new()
            } else {
                raw_desc.to_owned()
            };
            let categories: Vec<String> = pkg["categories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect();
            let has_themes = pkg["contributes"]["themes"].as_array().is_some_and(|a| !a.is_empty());
            let is_theme = has_themes || categories.iter().any(|c| c.eq_ignore_ascii_case("Themes"));
            let icon_path = pkg["icon"].as_str().and_then(|rel| {
                let p = dir.join(rel);
                p.is_file().then_some(p)
            });
            let repo_url = pkg["repository"]["url"]
                .as_str()
                .or_else(|| pkg["repository"].as_str())
                .or_else(|| pkg["homepage"].as_str())
                .map(|u| u.trim_start_matches("git+").trim_end_matches(".git").to_owned());
            ExtensionInfo {
                id: id.clone(),
                name,
                publisher: pub_name.to_owned(),
                version: ver,
                description,
                categories,
                icon_path,
                dir: dir.is_dir().then_some(dir),
                repo_url,
                is_theme,
                is_builtin: false,
                active: false,
                preset: None,
            }
        })
        .collect();
    installed.sort_by_key(|a| a.name.to_lowercase());
    out.extend(installed);
    out
}

impl Focusable for Workbench {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn resolve_italic_font_family(family: &str) -> String {
    #[cfg(not(target_os = "linux"))]
    {
        family.to_owned()
    }
    #[cfg(target_os = "linux")]
    {
        static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(hit) = cache.lock().unwrap().get(family).cloned() {
            return hit;
        }
        let has_italic = |fam: &str| -> bool {
            Command::new("fc-match")
                .args([format!("{fam}:italic"), "--format=%{family}\n%{style}".into()])
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .is_some_and(|out| {
                    let mut lines = out.lines();
                    let matched_fam = lines.next().unwrap_or("");
                    let style = lines.next().unwrap_or("");
                    matched_fam.eq_ignore_ascii_case(fam) && (style.contains("Italic") || style.contains("Oblique"))
                })
        };
        let resolved = if has_italic(family) {
            family.to_owned()
        } else if family.eq_ignore_ascii_case("SF Pro Rounded") && has_italic("SF Pro Display") {
            "SF Pro Display".to_owned()
        } else if has_italic("Inter Display") {
            "Inter Display".to_owned()
        } else if has_italic("Noto Sans") {
            "Noto Sans".to_owned()
        } else {
            family.to_owned()
        };
        cache.lock().unwrap().insert(family.to_owned(), resolved.clone());
        resolved
    }
}

struct QuickOpenItem {
    path: PathBuf,
    name: String,
    rel_dir: String,
    is_recent: bool,
}

#[derive(Clone)]
struct PaletteCmd {
    label: String,
    action: String,
    keys: Vec<String>,
    is_recent: bool,
}

enum HoverBlock {
    Code(Vec<String>),
    Paragraph(String),
    Divider,
}

fn word_bounds_at(line: &str, col: usize) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let idx = col.min(bytes.len().saturating_sub(1));
    let is_sym = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'!';
    let anchor = if is_sym(bytes[idx]) {
        idx
    } else if col > 0 && is_sym(bytes[col - 1]) {
        col - 1
    } else {
        return None;
    };
    let mut s = anchor;
    while s > 0 && is_sym(bytes[s - 1]) {
        s -= 1;
    }
    let mut e = anchor + 1;
    while e < bytes.len() && is_sym(bytes[e]) {
        e += 1;
    }
    Some((s, e))
}

fn parse_quick_open_query(query: &str) -> (&str, Option<usize>) {
    let trimmed = query.trim();
    if let Some((f, l)) = trimmed.rsplit_once(':')
        && let Ok(n) = l.trim().parse::<usize>()
        && n > 0
    {
        return (f.trim(), Some(n));
    }
    (trimmed, None)
}

fn parse_hover_blocks(md: &str) -> Vec<HoverBlock> {
    let mut blocks = Vec::new();
    let mut in_code = false;
    let mut code_lines: Vec<String> = Vec::new();
    let mut para_lines: Vec<String> = Vec::new();
    let flush_para = |para: &mut Vec<String>, out: &mut Vec<HoverBlock>| {
        if !para.is_empty() {
            out.push(HoverBlock::Paragraph(para.join(" ")));
            para.clear();
        }
    };
    for raw in md.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") {
            if in_code {
                in_code = false;
                if !code_lines.is_empty() {
                    blocks.push(HoverBlock::Code(std::mem::take(&mut code_lines)));
                }
            } else {
                flush_para(&mut para_lines, &mut blocks);
                in_code = true;
            }
            continue;
        }
        if in_code {
            code_lines.push(raw.to_owned());
            continue;
        }
        if trimmed == "---" || trimmed == "***" {
            flush_para(&mut para_lines, &mut blocks);
            blocks.push(HoverBlock::Divider);
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para_lines, &mut blocks);
            continue;
        }
        para_lines.push(trimmed.to_owned());
    }
    if in_code && !code_lines.is_empty() {
        blocks.push(HoverBlock::Code(code_lines));
    }
    flush_para(&mut para_lines, &mut blocks);
    blocks
}

fn render_inline_code_runs(text: &str, fg: Rgba, code_bg: Rgba) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let mut plain = String::with_capacity(text.len());
    let mut hls = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '`' {
            let mut code = String::new();
            let mut closed = false;
            for c in chars.by_ref() {
                if c == '`' {
                    closed = true;
                    break;
                }
                code.push(c);
            }
            if closed && !code.is_empty() {
                let s = plain.len();
                plain.push(' ');
                plain.push_str(&code);
                plain.push(' ');
                let e = plain.len();
                hls.push((
                    s..e,
                    HighlightStyle {
                        color: Some(fg.into()),
                        background_color: Some(code_bg.into()),
                        ..Default::default()
                    },
                ));
            } else {
                plain.push('`');
                plain.push_str(&code);
            }
        } else {
            plain.push(ch);
        }
    }
    (plain, hls)
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_pty_size(window);
        let t = &self.theme;
        let show_sidebar = self.config.sidebar_visible && (self.workspace.is_some() || self.editor.is_some());
        let main_area = if let Some(ext_id) = self.selected_ext_id.clone() {
            self.render_extension_detail(&ext_id, cx).into_any_element()
        } else {
            match &self.editor {
                Some(buf) => self.render_editor(buf, window, cx).into_any_element(),
                None => self.render_greeter(window, cx).into_any_element(),
            }
        };
        let main_column = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.render_header(cx))
            .children(self.render_tab_bar(cx))
            .child(div().flex_1().min_h_0().flex().child(main_area))
            .when(self.bottom_open, |el| el.child(self.render_bottom_panel(cx)));
        let resize_handle = div()
            .id("sidebar-resize-handle")
            .w(px(6.0))
            .h_full()
            .flex_none()
            .cursor_col_resize()
            .bg(if self.resizing_sidebar { t.accent_dim } else { rgba(0x00000000) })
            .hover(|d| d.bg(t.accent_dim))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, _: &MouseDownEvent, _, cx| {
                    wb.resizing_sidebar = true;
                    cx.notify();
                }),
            );
        let root_row = if show_sidebar {
            let side = self.render_sidebar(cx);
            if self.config.sidebar_right {
                div().flex_1().min_h_0().flex().child(main_column).child(resize_handle).child(side)
            } else {
                div().flex_1().min_h_0().flex().child(side).child(resize_handle).child(main_column)
            }
        } else {
            div().flex_1().min_h_0().flex().child(main_column)
        };

        div()
            .id("rscode-workbench")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(t.editor_bg)
            .text_color(t.fg)
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|wb, _, _, cx| {
                    if wb.clear_explorer_inline_edit() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|wb, ev: &MouseMoveEvent, window, cx| {
                let mut changed = false;
                let scale = wb.config.zoom_scale();
                if wb.resizing_sidebar {
                    let vp_w = f32::from(window.viewport_size().width);
                    let px_x = f32::from(ev.position.x);
                    let raw_w = if wb.config.sidebar_right { vp_w - px_x } else { px_x };
                    wb.config.sidebar_width = (raw_w / scale).clamp(160.0, 560.0);
                    changed = true;
                }
                if wb.resizing_bottom {
                    let vp_h = f32::from(window.viewport_size().height);
                    let status_h = if wb.config.status_bar_visible { wb.s(22.0) } else { 0.0 };
                    let raw_h = vp_h - status_h - f32::from(ev.position.y);
                    let max_h = (vp_h / scale - 140.0).max(180.0);
                    wb.config.bottom_height = (raw_h / scale).clamp(120.0, max_h);
                    changed = true;
                }
                if changed {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|wb, _: &MouseUpEvent, _, cx| {
                    let mut changed = false;
                    if wb.resizing_sidebar {
                        wb.resizing_sidebar = false;
                        wb.config.save();
                        changed = true;
                    }
                    if wb.resizing_bottom {
                        wb.resizing_bottom = false;
                        wb.config.save();
                        changed = true;
                    }
                    if wb.selecting {
                        wb.selecting = false;
                        if let Some(b) = &mut wb.editor
                            && b.sel_anchor == Some((b.cursor_line, b.cursor_col))
                        {
                            b.sel_anchor = None;
                        }
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_key_down(cx.listener(Self::handle_key_down))
            .child(root_row)
            .when(self.config.status_bar_visible, |el| el.child(self.render_status_bar(cx)))
            .children(self.render_window_title())
            .children(self.render_overlay(window, cx))
            .children(self.render_context_menu(window, cx))
            .children(self.render_editor_context_menu(window, cx))
            .when_some(self.status_toast.clone(), |el, msg| {
                let status_h = if self.config.status_bar_visible { 22.0 } else { 0.0 };
                let bottom_off = self.s(if self.bottom_open { 232.0 + status_h } else { 14.0 + status_h });
                el.child(
                    div()
                        .id("status-toast")
                        .cursor_pointer()
                        .absolute()
                        .bottom(px(bottom_off))
                        .left(px(self.s(16.0)))
                        .max_w(px(self.s(460.0)))
                        .px(px(self.s(12.0)))
                        .py(px(self.s(7.0)))
                        .rounded(px(self.s(7.0)))
                        .border_1()
                        .border_color(rgba(0xffffff1a))
                        .bg(t.elevated_bg)
                        .shadow(vec![BoxShadow {
                            color: rgba(0x00000088).into(),
                            offset: point(px(0.0), px(6.0)),
                            blur_radius: px(18.0),
                            spread_radius: px(0.0),
                            inset: false,
                        }])
                        .text_size(px(self.s(12.0)))
                        .text_color(t.fg)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|wb, _, _, cx| {
                            wb.status_toast = None;
                            wb.toast_tracked = None;
                            cx.notify();
                        }))
                        .child(msg),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rscode_run_test_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn run_command_targets_exact_opened_file_and_cargo_dir() {
        let root = mk_tmp("cargo");
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[[bin]]\nname = \"tool\"\npath = \"src/custom_tool.rs\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("src/bin")).unwrap();
        std::fs::create_dir_all(root.join("examples")).unwrap();
        std::fs::create_dir_all(root.join("tests")).unwrap();
        let main_rs = root.join("src/main.rs");
        let custom_bin = root.join("src/custom_tool.rs");
        let extra_bin = root.join("src/bin/helper.rs");
        let example_rs = root.join("examples/ex1.rs");
        let test_rs = root.join("tests/it.rs");
        let scratch_rs = root.join("src/scratch.rs");
        for f in [&main_rs, &custom_bin, &extra_bin, &example_rs, &test_rs, &scratch_rs] {
            std::fs::write(f, "fn main() {}\n").unwrap();
        }
        let canon = std::fs::canonicalize(&root).unwrap();

        assert_eq!(run_command_for_file(&main_rs, true).unwrap(), ("cargo run".into(), canon.clone()));
        assert_eq!(run_command_for_file(&root.join("Cargo.toml"), false).unwrap(), ("cargo run".into(), canon.clone()));
        assert_eq!(run_command_for_file(&custom_bin, true).unwrap(), (format!("cargo run --bin {}", sh_quote("tool")), canon.clone()));
        assert_eq!(run_command_for_file(&extra_bin, true).unwrap(), (format!("cargo run --bin {}", sh_quote("helper")), canon.clone()));
        assert_eq!(run_command_for_file(&example_rs, true).unwrap(), (format!("cargo run --example {}", sh_quote("ex1")), canon.clone()));
        assert_eq!(run_command_for_file(&test_rs, false).unwrap(), (format!("cargo test --test {}", sh_quote("it")), canon.clone()));

        let (scratch_cmd, scratch_cwd) = run_command_for_file(&scratch_rs, true).unwrap();
        assert!(scratch_cmd.starts_with("rustc "));
        assert_eq!(scratch_cwd, canon.join("src"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn run_command_handles_nested_crates_inside_virtual_workspace() {
        let ws = mk_tmp("ws");
        std::fs::write(ws.join("Cargo.toml"), "[workspace]\nmembers = [\"app\"]\n").unwrap();
        let app = ws.join("app");
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::write(app.join("Cargo.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\n").unwrap();
        let main_rs = app.join("src/main.rs");
        std::fs::write(&main_rs, "fn main() {}\n").unwrap();
        let canon_app = std::fs::canonicalize(&app).unwrap();

        assert_eq!(run_command_for_file(&main_rs, true).unwrap(), ("cargo run".into(), canon_app));
        assert!(run_command_for_file(&ws.join("Cargo.toml"), false).is_err());

        let _ = std::fs::remove_dir_all(&ws);
    }
}
