use crate::gpui_color;
use gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, SharedString,
    Window, div, img, prelude::*, px,
};
use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::fs;
use std::path::{Path, PathBuf};
use vsc_core::FuzzyFileIndex;
use vsc_theme::Theme;
use vsc_theme::icons::{resolve_file_icon, resolve_folder_icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteMode {
    QuickOpen,
    Commands,
    BrowsePath,
}

#[derive(Clone, Debug)]
pub struct PaletteCommand {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: &'static str,
}

pub fn builtin_commands() -> Vec<PaletteCommand> {
    vec![
        PaletteCommand {
            id: "file.open",
            label: "File: Open File...",
            shortcut: "Ctrl+O",
        },
        PaletteCommand {
            id: "folder.open",
            label: "File: Open Folder...",
            shortcut: "Ctrl+Shift+O",
        },
        PaletteCommand {
            id: "path.browse",
            label: "File: Browse Path in Palette...",
            shortcut: "",
        },
        PaletteCommand {
            id: "theme.toggle",
            label: "Preferences: Switch Color Theme (Ocean Teal / Aura Spirit Dracula)",
            shortcut: "",
        },
        PaletteCommand {
            id: "sidebar.toggle",
            label: "View: Toggle Right Sidebar",
            shortcut: "Ctrl+B",
        },
        PaletteCommand {
            id: "explorer.focus",
            label: "View: Show Explorer",
            shortcut: "Ctrl+Shift+E",
        },
        PaletteCommand {
            id: "extensions.toggle",
            label: "View: Show Extensions & Language Servers",
            shortcut: "Ctrl+Shift+X",
        },
        PaletteCommand {
            id: "terminal.toggle",
            label: "View: Toggle Integrated Terminal",
            shortcut: "Ctrl+`",
        },
        PaletteCommand {
            id: "statusbar.toggle",
            label: "View: Toggle Status Bar",
            shortcut: "",
        },
        PaletteCommand {
            id: "activitybar.toggle",
            label: "View: Toggle Activity Bar",
            shortcut: "",
        },
        PaletteCommand {
            id: "tabs.toggle_mode",
            label: "View: Toggle Single Centered / Multi Tabs",
            shortcut: "",
        },
        PaletteCommand {
            id: "editor.autofix",
            label: "Source: Auto-Fix / Code Action",
            shortcut: "Ctrl+.",
        },
        PaletteCommand {
            id: "editor.run",
            label: "Run: Execute Active File in Terminal",
            shortcut: "F5",
        },
        PaletteCommand {
            id: "editor.zoom_in",
            label: "View: Increase Editor Font Size",
            shortcut: "Ctrl+=",
        },
        PaletteCommand {
            id: "editor.zoom_out",
            label: "View: Decrease Editor Font Size",
            shortcut: "Ctrl+-",
        },
        PaletteCommand {
            id: "file.save",
            label: "File: Save",
            shortcut: "Ctrl+S",
        },
    ]
}

#[derive(Clone, Debug)]
pub enum PaletteResult {
    OpenFile(PathBuf),
    OpenFolder(PathBuf),
    RunCommand(&'static str),
    Dismiss,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowseEntryKind {
    OpenCurrentDir,
    ParentDir,
    Dir,
    File,
}

#[derive(Clone, Debug)]
pub struct BrowseEntry {
    pub path: PathBuf,
    pub label: String,
    pub kind: BrowseEntryKind,
}

impl EventEmitter<PaletteResult> for CommandPalette {}

pub struct CommandPalette {
    pub focus_handle: FocusHandle,
    pub is_open: bool,
    pub mode: PaletteMode,
    pub query: String,
    pub selected_idx: usize,
    fuzzy_files: FuzzyFileIndex,
    cmd_matcher: Matcher,
    workspace_root: PathBuf,
    files: Vec<PathBuf>,
    commands: Vec<PaletteCommand>,
    pub theme: Theme,
}

impl CommandPalette {
    pub fn new(workspace_root: PathBuf, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            is_open: false,
            mode: PaletteMode::QuickOpen,
            query: String::new(),
            selected_idx: 0,
            fuzzy_files: FuzzyFileIndex::new(),
            cmd_matcher: Matcher::new(Config::DEFAULT),
            workspace_root,
            files: Vec::new(),
            commands: builtin_commands(),
            theme,
        }
    }

    pub fn open(
        &mut self,
        mode: PaletteMode,
        root: &Path,
        files: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_open = true;
        self.mode = mode;
        self.query = if mode == PaletteMode::BrowsePath {
            format!("{}/", root.display())
        } else {
            String::new()
        };
        self.selected_idx = 0;
        self.workspace_root = root.to_path_buf();
        self.files = files;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.is_open = false;
        self.query.clear();
        cx.notify();
    }

    fn effective_mode(&self) -> PaletteMode {
        if self.mode == PaletteMode::QuickOpen
            && (self.query.starts_with('/') || self.query.starts_with("~/"))
        {
            PaletteMode::BrowsePath
        } else {
            self.mode
        }
    }

    fn filtered_commands(&mut self) -> Vec<PaletteCommand> {
        let q = self.query.trim();
        if q.is_empty() {
            return self.commands.clone();
        }
        let pat = Pattern::parse(q, CaseMatching::Smart, Normalization::Smart);
        let mut buf = Vec::new();
        let mut scored: Vec<(u32, PaletteCommand)> = self
            .commands
            .iter()
            .filter_map(|cmd| {
                let hay = Utf32Str::new(cmd.label, &mut buf);
                pat.score(hay, &mut self.cmd_matcher).map(|s| (s, cmd.clone()))
            })
            .collect();
        scored.sort_by_key(|a| std::cmp::Reverse(a.0));
        scored.into_iter().map(|(_, c)| c).collect()
    }

    pub fn browse_entries_for_query(root: &Path, query: &str) -> (PathBuf, Vec<BrowseEntry>) {
        let expanded = if let Some(rest) = query.strip_prefix("~/") {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| root.to_path_buf());
            home.join(rest)
        } else if query == "~" {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| root.to_path_buf())
        } else if query.is_empty() {
            root.to_path_buf()
        } else {
            PathBuf::from(query)
        };

        let (dir, filter) = if query.ends_with('/') || expanded.is_dir() {
            (expanded, String::new())
        } else {
            let parent = expanded
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("/"));
            let name = expanded
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_lowercase();
            (parent, name)
        };

        let mut out = vec![BrowseEntry {
            path: dir.clone(),
            label: format!("Open Folder: {}", dir.display()),
            kind: BrowseEntryKind::OpenCurrentDir,
        }];
        if let Some(parent) = dir.parent() {
            out.push(BrowseEntry {
                path: parent.to_path_buf(),
                label: "..".to_string(),
                kind: BrowseEntryKind::ParentDir,
            });
        }

        if let Ok(rd) = fs::read_dir(&dir) {
            let mut dirs = Vec::new();
            let mut files = Vec::new();
            for entry in rd.flatten() {
                let p = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                    continue;
                }
                if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                    dirs.push((name, p));
                } else {
                    files.push((name, p));
                }
            }
            dirs.sort_by_key(|a| a.0.to_lowercase());
            files.sort_by_key(|a| a.0.to_lowercase());
            for (name, p) in dirs {
                out.push(BrowseEntry {
                    path: p,
                    label: name,
                    kind: BrowseEntryKind::Dir,
                });
            }
            for (name, p) in files {
                out.push(BrowseEntry {
                    path: p,
                    label: name,
                    kind: BrowseEntryKind::File,
                });
            }
        }
        out.truncate(14);
        (dir, out)
    }

    fn item_count(&mut self) -> usize {
        match self.effective_mode() {
            PaletteMode::QuickOpen => {
                self.fuzzy_files
                    .search(&self.workspace_root, &self.files, &self.query, 14)
                    .len()
            }
            PaletteMode::Commands => self.filtered_commands().len().min(14),
            PaletteMode::BrowsePath => {
                Self::browse_entries_for_query(&self.workspace_root, &self.query)
                    .1
                    .len()
            }
        }
    }

    fn handle_browse_selection(
        &mut self,
        entry: &BrowseEntry,
        open_dir_directly: bool,
        cx: &mut Context<Self>,
    ) {
        match entry.kind {
            BrowseEntryKind::OpenCurrentDir => {
                self.is_open = false;
                self.query.clear();
                cx.emit(PaletteResult::OpenFolder(entry.path.clone()));
            }
            BrowseEntryKind::ParentDir | BrowseEntryKind::Dir => {
                if open_dir_directly && entry.kind == BrowseEntryKind::Dir {
                    self.is_open = false;
                    self.query.clear();
                    cx.emit(PaletteResult::OpenFolder(entry.path.clone()));
                } else {
                    self.mode = PaletteMode::BrowsePath;
                    let mut s = entry.path.display().to_string();
                    if !s.ends_with('/') {
                        s.push('/');
                    }
                    self.query = s;
                    self.selected_idx = 0;
                }
            }
            BrowseEntryKind::File => {
                self.is_open = false;
                self.query.clear();
                cx.emit(PaletteResult::OpenFile(entry.path.clone()));
            }
        }
    }

    fn accept_selected(&mut self, open_dir_directly: bool, cx: &mut Context<Self>) {
        match self.effective_mode() {
            PaletteMode::QuickOpen => {
                let hits = self
                    .fuzzy_files
                    .search(&self.workspace_root, &self.files, &self.query, 14);
                let res = hits
                    .get(self.selected_idx)
                    .map(|h| PaletteResult::OpenFile(h.path.clone()))
                    .unwrap_or(PaletteResult::Dismiss);
                self.is_open = false;
                self.query.clear();
                cx.emit(res);
            }
            PaletteMode::Commands => {
                let cmds = self.filtered_commands();
                let res = cmds
                    .get(self.selected_idx)
                    .map(|c| PaletteResult::RunCommand(c.id))
                    .unwrap_or(PaletteResult::Dismiss);
                self.is_open = false;
                self.query.clear();
                cx.emit(res);
            }
            PaletteMode::BrowsePath => {
                let (_, entries) =
                    Self::browse_entries_for_query(&self.workspace_root, &self.query);
                if let Some(entry) = entries.get(self.selected_idx) {
                    self.handle_browse_selection(entry, open_dir_directly, cx);
                }
            }
        }
        cx.notify();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_open {
            return;
        }
        match ev.keystroke.key.as_str() {
            "escape" => {
                self.is_open = false;
                self.query.clear();
                cx.emit(PaletteResult::Dismiss);
                cx.notify();
            }
            "enter" => {
                self.accept_selected(ev.keystroke.modifiers.control, cx);
            }
            "tab" if self.effective_mode() == PaletteMode::BrowsePath => {
                self.accept_selected(false, cx);
            }
            "down" => {
                let n = self.item_count();
                if n > 0 {
                    self.selected_idx = (self.selected_idx + 1) % n;
                }
                cx.notify();
            }
            "up" => {
                let n = self.item_count();
                if n > 0 {
                    self.selected_idx = if self.selected_idx == 0 {
                        n - 1
                    } else {
                        self.selected_idx - 1
                    };
                }
                cx.notify();
            }
            "backspace" => {
                self.query.pop();
                self.selected_idx = 0;
                cx.notify();
            }
            _ => {
                if let Some(ch) = &ev.keystroke.key_char
                    && !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.platform
                {
                    self.query.push_str(ch);
                    self.selected_idx = 0;
                    cx.notify();
                }
            }
        }
    }
}

impl Focusable for CommandPalette {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CommandPalette {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_open {
            return div().into_any_element();
        }

        let elevated = gpui_color(self.theme.elevated_bg);
        let input_bg = gpui_color(self.theme.input_bg);
        let fg = gpui_color(self.theme.fg);
        let muted = gpui_color(self.theme.muted_fg);
        let accent = gpui_color(self.theme.accent);
        let hover_bg = gpui_color(self.theme.hover_bg);
        let sel_bg = gpui_color(self.theme.selection_bg);

        let effective_mode = self.effective_mode();
        let placeholder = match effective_mode {
            PaletteMode::QuickOpen => "Search files, or type / or ~/ to browse paths...",
            PaletteMode::Commands => "> Type a command (Open File, Open Folder, Theme...)",
            PaletteMode::BrowsePath => "Enter path (/ or ~/...) — Enter opens, Ctrl+Enter opens folder",
        };

        let rows: Vec<AnyElement> = match effective_mode {
            PaletteMode::QuickOpen => {
                let hits = self
                    .fuzzy_files
                    .search(&self.workspace_root, &self.files, &self.query, 12);
                hits.into_iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let is_sel = i == self.selected_idx;
                        let icon = resolve_file_icon(&item.path);
                        let p = item.path.clone();
                        div()
                            .id(("pal-file", i))
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(is_sel, |d| d.bg(sel_bg))
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.is_open = false;
                                this.query.clear();
                                cx.emit(PaletteResult::OpenFile(p.clone()));
                                cx.notify();
                            }))
                            .child(img(SharedString::from(icon)).size(px(15.0)))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if is_sel { accent } else { fg })
                                    .child(item.rel_path),
                            )
                            .into_any_element()
                    })
                    .collect()
            }
            PaletteMode::Commands => {
                let cmds = self.filtered_commands();
                cmds.into_iter()
                    .take(12)
                    .enumerate()
                    .map(|(i, cmd)| {
                        let is_sel = i == self.selected_idx;
                        let id = cmd.id;
                        div()
                            .id(("pal-cmd", i))
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .when(is_sel, |d| d.bg(sel_bg))
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.is_open = false;
                                this.query.clear();
                                cx.emit(PaletteResult::RunCommand(id));
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(if is_sel { accent } else { fg })
                                    .child(cmd.label),
                            )
                            .when(!cmd.shortcut.is_empty(), |d| {
                                d.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(input_bg)
                                        .text_xs()
                                        .text_color(muted)
                                        .child(cmd.shortcut),
                                )
                            })
                            .into_any_element()
                    })
                    .collect()
            }
            PaletteMode::BrowsePath => {
                let (_, entries) =
                    Self::browse_entries_for_query(&self.workspace_root, &self.query);
                entries
                    .into_iter()
                    .take(12)
                    .enumerate()
                    .map(|(i, entry)| {
                        let is_sel = i == self.selected_idx;
                        let icon = match entry.kind {
                            BrowseEntryKind::OpenCurrentDir => {
                                resolve_folder_icon("root", true)
                            }
                            BrowseEntryKind::ParentDir | BrowseEntryKind::Dir => {
                                resolve_folder_icon(&entry.label, false)
                            }
                            BrowseEntryKind::File => resolve_file_icon(&entry.path),
                        };
                        let entry_click = entry.clone();
                        div()
                            .id(("pal-browse", i))
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_between()
                            .when(is_sel, |d| d.bg(sel_bg))
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.handle_browse_selection(&entry_click, false, cx);
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(img(SharedString::from(icon)).size(px(15.0)))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(if is_sel
                                                || entry.kind == BrowseEntryKind::OpenCurrentDir
                                            {
                                                accent
                                            } else {
                                                fg
                                            })
                                            .child(entry.label),
                                    ),
                            )
                            .when(entry.kind == BrowseEntryKind::Dir, |d| {
                                d.child(
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child("dir"),
                                )
                            })
                            .into_any_element()
                    })
                    .collect()
            }
        };

        div()
            .id("command-palette-backdrop")
            .track_focus(&self.focus_handle)
            .absolute()
            .inset_0()
            .bg(gpui_color(self.theme.backdrop_dim))
            .flex()
            .items_center()
            .justify_center()
            .on_key_down(cx.listener(Self::on_key_down))
            .on_click(cx.listener(|this, _, _, cx| {
                this.is_open = false;
                this.query.clear();
                cx.emit(PaletteResult::Dismiss);
                cx.notify();
            }))
            .child(
                div()
                    .id("command-palette-card")
                    .w(px(650.0))
                    .p_3()
                    .rounded(px(14.0))
                    .bg(elevated)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_click(|_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(input_bg)
                            .text_sm()
                            .text_color(if self.query.is_empty() { muted } else { fg })
                            .child(if self.query.is_empty() {
                                placeholder.to_string()
                            } else {
                                self.query.clone()
                            }),
                    )
                    .child(div().flex().flex_col().gap_0p5().children(rows)),
            )
            .into_any_element()
    }
}
