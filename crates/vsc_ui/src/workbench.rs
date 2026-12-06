use crate::command_palette::{CommandPalette, PaletteMode, PaletteResult};
use crate::editor_view::EditorView;
use crate::explorer_panel::{ExplorerPanel, OpenFileEvent};
use crate::extensions_panel::{ExtensionsPanel, SelectThemeEvent};
use crate::tab_header::{TabItem, render_tab_header};
use crate::terminal_panel::TerminalPanel;
use crate::{
    CloseTab, DismissModal, FocusExplorer, OpenCommandPalette, OpenFileDialog, OpenFolderDialog,
    OpenQuickOpen, QuitApp, RunActiveFile, SaveFile, ToggleActivityBar, ToggleExtensions,
    ToggleFind, ToggleRightSidebar, ToggleStatusBar, ToggleTabMode, ToggleTerminal, ToggleTheme,
    TriggerAutoFix, ZoomIn, ZoomOut, gpui_color,
};
use gpui::{
    App, Context, Entity, FocusHandle, Focusable, PathPromptOptions, Subscription, Window, div,
    prelude::*, px, svg,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vsc_core::{SidebarSide, TabMode, TextBuffer, UserSettings};
use vsc_git::inspect_repo_status;
use vsc_lsp::{LspClient, apply_text_edits_to_str, known_servers, server_available};
use vsc_syntax::LanguageId;
use vsc_terminal::build_run_command;
use vsc_theme::icons::ui_icon_path;
use vsc_theme::{Theme, ThemeRegistry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarMode {
    Explorer,
    Extensions,
}

#[derive(Clone)]
struct StoredTab {
    path: Option<PathBuf>,
    title: String,
    content: String,
    dirty: bool,
}

pub struct WorkbenchOptions {
    pub workspace_root: PathBuf,
    pub headless_test: bool,
}

pub struct WorkbenchView {
    pub focus_handle: FocusHandle,
    pub workspace_root: PathBuf,
    pub settings: UserSettings,
    pub theme: Theme,
    pub sidebar_mode: SidebarMode,
    pub terminal_open: bool,
    tabs: Vec<StoredTab>,
    active_tab: usize,
    pub editor: Entity<EditorView>,
    pub explorer: Entity<ExplorerPanel>,
    pub extensions: Entity<ExtensionsPanel>,
    pub palette: Entity<CommandPalette>,
    pub terminal: Entity<TerminalPanel>,
    lsp_clients: HashMap<&'static str, Arc<LspClient>>,
    settings_path: Option<PathBuf>,
    headless_test: bool,
    toast: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl WorkbenchView {
    pub fn new(workspace_root: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new_with_options(
            WorkbenchOptions {
                workspace_root,
                headless_test: false,
            },
            window,
            cx,
        )
    }

    pub fn new_with_options(
        opts: WorkbenchOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace_root = opts.workspace_root;
        let headless_test = opts.headless_test;
        let settings_path = if headless_test {
            None
        } else {
            Some(UserSettings::default_config_path())
        };
        let settings = settings_path
            .as_deref()
            .map(UserSettings::load_or_default)
            .unwrap_or_default();
        let theme = ThemeRegistry::by_name(&settings.theme);

        let editor = cx.new(|cx| EditorView::new(theme.clone(), settings.clone(), cx));
        let wb_weak = cx.entity().downgrade();

        editor.update(cx, |ed, _| {
            let wb = wb_weak.clone();
            ed.set_edit_callback(move |buf, cx| {
                if let Some(view) = wb.upgrade() {
                    let dirty = buf.is_dirty();
                    let text = buf.text();
                    let path = buf.file_path().map(Path::to_path_buf);
                    let ver = buf.version() as i32;
                    view.update(cx, |this, cx| {
                        if let Some(t) = this.tabs.get_mut(this.active_tab) {
                            t.dirty = dirty;
                            t.content = text.clone();
                        }
                        if let Some(ref p) = path {
                            this.notify_lsp_change(p, ver, &text);
                        }
                        cx.notify();
                    });
                }
            });
        });

        let explorer = cx.new(|cx| ExplorerPanel::new(workspace_root.clone(), theme.clone(), cx));
        let extensions = cx.new(|cx| ExtensionsPanel::new(theme.clone(), cx));
        let palette = cx.new(|cx| CommandPalette::new(workspace_root.clone(), theme.clone(), cx));

        let subscriptions = vec![
            cx.subscribe_in(&explorer, window, |this, _, ev: &OpenFileEvent, window, cx| {
                this.open_file(&ev.0, window, cx);
            }),
            cx.subscribe(&extensions, |this, _, ev: &SelectThemeEvent, cx| {
                this.apply_theme_by_name(ev.0, cx);
            }),
            cx.subscribe_in(&palette, window, |this, _, ev: &PaletteResult, window, cx| {
                this.handle_palette_result(ev.clone(), window, cx);
            }),
        ];

        let terminal = cx.new(|cx| {
            let mut panel = TerminalPanel::new(
                &workspace_root,
                theme.clone(),
                settings.font_family.clone(),
                settings.font_size,
                cx,
            );
            panel.headless_no_pty = headless_test;
            panel
        });

        let mut this = Self {
            focus_handle: cx.focus_handle(),
            workspace_root: workspace_root.clone(),
            settings,
            theme,
            sidebar_mode: SidebarMode::Explorer,
            terminal_open: false,
            tabs: Vec::new(),
            active_tab: 0,
            editor,
            explorer,
            extensions,
            palette,
            terminal,
            lsp_clients: HashMap::new(),
            settings_path,
            headless_test,
            toast: None,
            _subscriptions: subscriptions,
        };

        this.spawn_initial_background_tasks(cx);
        this.open_initial_file(window, cx);
        this
    }

    fn spawn_initial_background_tasks(&mut self, cx: &mut Context<Self>) {
        if self.headless_test {
            return;
        }
        let root = self.workspace_root.clone();
        let explorer = self.explorer.downgrade();
        cx.spawn(async move |_, cx| {
            let status = cx
                .background_spawn(async move { inspect_repo_status(&root) })
                .await;
            if let Some(explorer) = explorer.upgrade() {
                explorer.update(cx, |exp, cx| {
                    exp.set_git_status(status, cx);
                });
            }
        })
        .detach();
    }

    fn open_initial_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let candidate = ["Cargo.toml", "src/main.rs", "README.md"]
            .into_iter()
            .map(|p| self.workspace_root.join(p))
            .find(|p| p.is_file());

        if let Some(path) = candidate {
            self.open_file(&path, window, cx);
        } else {
            let welcome = concat!(
                "// Welcome to vscode-rust (Pure Rust + GPUI 120fps)\n",
                "// Shortcuts:\n",
                "//   Ctrl+P        Quick Open (Centered + Blur)\n",
                "//   Ctrl+Shift+P  Command Palette\n",
                "//   Ctrl+Shift+E  Right Explorer\n",
                "//   Ctrl+Shift+X  Extensions & LSPs\n",
                "//   Ctrl+B        Toggle Right Sidebar\n",
                "//   Ctrl+`        Toggle Integrated Terminal\n",
                "//   F5            Run Active File\n",
            );
            self.tabs.push(StoredTab {
                path: None,
                title: "welcome.rs".to_string(),
                content: welcome.to_string(),
                dirty: false,
            });
            self.active_tab = 0;
            self.editor.update(cx, |ed, cx| {
                ed.set_buffer_content(Some(PathBuf::from("welcome.rs")), welcome, cx);
                window.focus(&ed.focus_handle, cx);
            });
        }
    }

    pub fn open_file(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        // Persist current tab state before switching
        self.sync_active_tab_from_editor(cx);

        if let Some(idx) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(path))
        {
            self.switch_to_tab(idx, window, cx);
            return;
        }

        match TextBuffer::open(path) {
            Ok(buf) => {
                let title = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("untitled")
                    .to_string();
                let content = buf.text();
                self.tabs.push(StoredTab {
                    path: Some(path.to_path_buf()),
                    title,
                    content: content.clone(),
                    dirty: false,
                });
                self.active_tab = self.tabs.len() - 1;
                self.editor.update(cx, |ed, cx| {
                    let _ = ed.open_file(path, cx);
                    window.focus(&ed.focus_handle, cx);
                });
                self.ensure_lsp_for_file(path, &content, cx);
                cx.notify();
            }
            Err(e) => {
                self.toast = Some(format!("Open failed: {e}"));
                cx.notify();
            }
        }
    }

    fn sync_active_tab_from_editor(&mut self, cx: &App) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let ed = self.editor.read(cx);
            tab.content = ed.buffer.text();
            tab.dirty = ed.buffer.is_dirty();
        }
    }

    fn switch_to_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        self.sync_active_tab_from_editor(cx);
        self.active_tab = idx;
        let tab = self.tabs[idx].clone();
        self.editor.update(cx, |ed, cx| {
            ed.set_buffer_content(tab.path.clone(), &tab.content, cx);
            window.focus(&ed.focus_handle, cx);
        });
        cx.notify();
    }

    fn close_tab_at(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() || idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.active_tab = 0;
            self.editor.update(cx, |ed, cx| {
                ed.set_buffer_content(None, "", cx);
            });
        } else {
            let next = idx.min(self.tabs.len() - 1);
            self.active_tab = next;
            let tab = self.tabs[next].clone();
            self.editor.update(cx, |ed, cx| {
                ed.set_buffer_content(tab.path.clone(), &tab.content, cx);
                window.focus(&ed.focus_handle, cx);
            });
        }
        cx.notify();
    }

    fn ensure_lsp_for_file(&mut self, path: &Path, text: &str, cx: &mut Context<Self>) {
        if self.headless_test {
            return;
        }
        let lang_id = LanguageId::from_path(path);
        let lsp_lang = match lang_id {
            LanguageId::Rust => "rust",
            LanguageId::Python => "python",
            LanguageId::C => "c",
            LanguageId::Bash => "bash",
            _ => return,
        };
        if let Some(client) = self.lsp_clients.get(lsp_lang) {
            let _ = client.did_open(path, lsp_lang, text);
            return;
        }
        let Some(spec) = known_servers().iter().find(|s| s.language_id == lsp_lang) else {
            return;
        };
        if !server_available(spec.binary) {
            return;
        }
        let spec_clone = spec.clone();
        let root = self.workspace_root.clone();
        let file_path = path.to_path_buf();
        let text_owned = text.to_string();
        let wb_weak = cx.entity().downgrade();

        cx.spawn(async move |_, cx| {
            let (diag_tx, mut diag_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
            let on_diag = Arc::new(move || {
                let _ = diag_tx.send(());
            });

            if let Ok(Ok(client)) = gpui_tokio::Tokio::spawn(cx, async move {
                LspClient::spawn(&spec_clone, &root, on_diag).await
            })
            .await
            {
                let _ = client.did_open(&file_path, lsp_lang, &text_owned);
                if let Some(view) = wb_weak.upgrade() {
                    view.update(cx, |this, cx| {
                        this.lsp_clients.insert(lsp_lang, client);
                        this.sync_diagnostics(cx);
                    });
                }
                while diag_rx.recv().await.is_some() {
                    while diag_rx.try_recv().is_ok() {}
                    let Some(view) = wb_weak.upgrade() else {
                        break;
                    };
                    view.update(cx, |this, cx| this.sync_diagnostics(cx));
                }
            }
        })
        .detach();
    }

    fn notify_lsp_change(&self, path: &Path, version: i32, text: &str) {
        let lsp_lang = match LanguageId::from_path(path) {
            LanguageId::Rust => "rust",
            LanguageId::Python => "python",
            LanguageId::C => "c",
            LanguageId::Bash => "bash",
            _ => return,
        };
        if let Some(client) = self.lsp_clients.get(lsp_lang) {
            let _ = client.did_change(path, version, text);
        }
    }

    fn sync_diagnostics(&mut self, cx: &mut Context<Self>) {
        let active_path = self.editor.read(cx).file_path().map(Path::to_path_buf);
        let Some(path) = active_path else { return };
        let mut collected = Vec::new();
        for client in self.lsp_clients.values() {
            if let Some(list) = client.diagnostics.lock().get(&path) {
                collected.extend(list.clone());
            }
        }
        self.editor.update(cx, |ed, cx| {
            ed.diagnostics = collected;
            cx.notify();
        });
    }

    pub fn disable_settings_persistence(&mut self, cx: &mut Context<Self>) {
        self.settings_path = None;
        self.terminal.update(cx, |t, _| t.headless_no_pty = true);
    }

    fn save_settings_if_enabled(&self) {
        if let Some(ref p) = self.settings_path {
            let _ = self.settings.save(p);
        }
    }

    fn apply_theme_by_name(&mut self, name: &str, cx: &mut Context<Self>) {
        self.settings.theme = name.to_string();
        self.theme = ThemeRegistry::by_name(name);
        self.save_settings_if_enabled();
        self.propagate_theme_and_settings(cx);
    }

    fn propagate_theme_and_settings(&mut self, cx: &mut Context<Self>) {
        let theme = self.theme.clone();
        let settings = self.settings.clone();
        self.editor.update(cx, |ed, cx| {
            ed.apply_theme_and_settings(theme.clone(), settings.clone(), cx);
        });
        self.explorer.update(cx, |exp, cx| exp.set_theme(theme.clone(), cx));
        self.extensions.update(cx, |ext, cx| ext.set_theme(theme.clone(), cx));
        self.palette.update(cx, |pal, cx| {
            pal.theme = theme.clone();
            cx.notify();
        });
        self.terminal.update(cx, |term, cx| {
            term.set_theme(theme, settings.font_size, cx);
        });
        cx.notify();
    }

    pub fn open_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !folder.is_dir() {
            return;
        }
        self.workspace_root = folder.clone();
        self.lsp_clients.clear();
        self.explorer.update(cx, |exp, cx| {
            exp.set_workspace_root(folder.clone(), cx);
        });
        self.terminal.update(cx, |term, cx| {
            term.set_cwd(folder.clone(), cx);
        });
        self.spawn_initial_background_tasks(cx);
        self.open_initial_file(window, cx);
        cx.notify();
    }

    fn handle_palette_result(
        &mut self,
        result: PaletteResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut defer_focus_restore = true;
        match result {
            PaletteResult::OpenFile(path) => {
                self.open_file(&path, window, cx);
            }
            PaletteResult::OpenFolder(folder) => {
                self.open_folder(folder, window, cx);
            }
            PaletteResult::RunCommand(id) => match id {
                "file.open" => self.on_open_file_dialog(&OpenFileDialog, window, cx),
                "folder.open" => self.on_open_folder_dialog(&OpenFolderDialog, window, cx),
                "path.browse" => {
                    defer_focus_restore = false;
                    let files = self.explorer.read(cx).model.all_files().to_vec();
                    let root = self.workspace_root.clone();
                    self.palette.update(cx, |pal, cx| {
                        pal.open(PaletteMode::BrowsePath, &root, files, window, cx);
                    });
                }
                "theme.toggle" => self.on_toggle_theme(&ToggleTheme, window, cx),
                "sidebar.toggle" => self.on_toggle_sidebar(&ToggleRightSidebar, window, cx),
                "explorer.focus" => self.on_focus_explorer(&FocusExplorer, window, cx),
                "extensions.toggle" => self.on_toggle_extensions(&ToggleExtensions, window, cx),
                "terminal.toggle" => self.on_toggle_terminal(&ToggleTerminal, window, cx),
                "statusbar.toggle" => self.on_toggle_status_bar(&ToggleStatusBar, window, cx),
                "activitybar.toggle" => self.on_toggle_activity_bar(&ToggleActivityBar, window, cx),
                "tabs.toggle_mode" => self.on_toggle_tab_mode(&ToggleTabMode, window, cx),
                "editor.autofix" => self.on_autofix(&TriggerAutoFix, window, cx),
                "editor.run" => self.on_run_active(&RunActiveFile, window, cx),
                "editor.zoom_in" => self.on_zoom_in(&ZoomIn, window, cx),
                "editor.zoom_out" => self.on_zoom_out(&ZoomOut, window, cx),
                "file.save" => self.on_save(&SaveFile, window, cx),
                _ => {}
            },
            PaletteResult::Dismiss => {}
        }
        if defer_focus_restore {
            self.editor.update(cx, |ed, cx| window.focus(&ed.focus_handle, cx));
        }
        cx.notify();
    }

    fn on_open_file_dialog(&mut self, _: &OpenFileDialog, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open File".into()),
        });
        cx.spawn_in(window, async move |wb, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = wb.update_in(cx, |this, window, cx| {
                    this.open_file(&path, window, cx);
                });
            }
        })
        .detach();
    }

    fn on_open_folder_dialog(
        &mut self,
        _: &OpenFolderDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open Folder".into()),
        });
        cx.spawn_in(window, async move |wb, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(folder) = paths.into_iter().next()
            {
                let _ = wb.update_in(cx, |this, window, cx| {
                    this.open_folder(folder, window, cx);
                });
            }
        })
        .detach();
    }

    fn on_toggle_sidebar(&mut self, _: &ToggleRightSidebar, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.sidebar_visible = !self.settings.sidebar_visible;
        if !self.settings.sidebar_visible {
            self.editor.update(cx, |ed, cx| window.focus(&ed.focus_handle, cx));
        }
        cx.notify();
    }

    fn on_focus_explorer(&mut self, _: &FocusExplorer, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.sidebar_visible = true;
        self.sidebar_mode = SidebarMode::Explorer;
        self.explorer.update(cx, |exp, cx| window.focus(&exp.focus_handle, cx));
        cx.notify();
    }

    fn on_toggle_extensions(&mut self, _: &ToggleExtensions, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.sidebar_visible && self.sidebar_mode == SidebarMode::Extensions {
            self.settings.sidebar_visible = false;
            self.editor.update(cx, |ed, cx| window.focus(&ed.focus_handle, cx));
        } else {
            self.settings.sidebar_visible = true;
            self.sidebar_mode = SidebarMode::Extensions;
            self.extensions.update(cx, |ext, cx| window.focus(&ext.focus_handle, cx));
        }
        cx.notify();
    }

    fn on_open_palette(&mut self, _: &OpenCommandPalette, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.explorer.read(cx).model.all_files().to_vec();
        let root = self.workspace_root.clone();
        self.palette.update(cx, |pal, cx| {
            pal.open(PaletteMode::Commands, &root, files, window, cx);
        });
        cx.notify();
    }

    fn on_open_quick_open(&mut self, _: &OpenQuickOpen, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.explorer.read(cx).model.all_files().to_vec();
        let root = self.workspace_root.clone();
        self.palette.update(cx, |pal, cx| {
            pal.open(PaletteMode::QuickOpen, &root, files, window, cx);
        });
        cx.notify();
    }

    fn on_toggle_terminal(&mut self, _: &ToggleTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.terminal_open = !self.terminal_open;
        if self.terminal_open {
            self.terminal.update(cx, |t, cx| {
                t.ensure_started(cx);
                window.focus(&t.focus_handle, cx);
            });
        } else {
            self.editor.update(cx, |ed, cx| window.focus(&ed.focus_handle, cx));
        }
        cx.notify();
    }

    fn on_save(&mut self, _: &SaveFile, _: &mut Window, cx: &mut Context<Self>) {
        let saved_path = self.editor.update(cx, |ed, cx| {
            let _ = ed.save(cx);
            ed.file_path().map(Path::to_path_buf)
        });
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.dirty = false;
        }
        if let Some(path) = saved_path {
            for client in self.lsp_clients.values() {
                let _ = client.did_save(&path);
            }
            self.spawn_initial_background_tasks(cx);
        }
        cx.notify();
    }

    fn on_close_tab(&mut self, _: &CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        let idx = self.active_tab;
        self.close_tab_at(idx, window, cx);
    }

    fn on_toggle_find(&mut self, _: &ToggleFind, _: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |ed, cx| {
            ed.find_open = !ed.find_open;
            ed.refresh_find_matches();
            cx.notify();
        });
    }

    fn on_autofix(&mut self, _: &TriggerAutoFix, _: &mut Window, cx: &mut Context<Self>) {
        let (path, line, col) = {
            let ed = self.editor.read(cx);
            let Some(p) = ed.file_path() else { return };
            let (l, c) = ed.buffer.byte_to_line_col_byte(ed.selections.primary().head);
            (p.to_path_buf(), l as u32, c as u32)
        };
        let lsp_lang = match LanguageId::from_path(&path) {
            LanguageId::Rust => "rust",
            LanguageId::Python => "python",
            LanguageId::C => "c",
            _ => return,
        };
        let Some(client) = self.lsp_clients.get(lsp_lang).cloned() else {
            self.toast = Some("No active LSP for Auto-Fix".to_string());
            cx.notify();
            return;
        };
        let editor = self.editor.downgrade();
        let file_for_edit = path.clone();
        cx.spawn(async move |_, cx| {
            let edit_opt = gpui_tokio::Tokio::spawn(cx, async move {
                client.request_autofix(&path, line, col).await.ok().flatten()
            })
            .await
            .ok()
            .flatten();

            if let Some(ws_edit) = edit_opt
                && let Some(changes) = ws_edit.changes
                && let Some((_, edits)) = changes
                    .into_iter()
                    .find(|(uri, _)| uri.as_str().ends_with(&*file_for_edit.to_string_lossy()))
                && let Some(editor) = editor.upgrade()
            {
                editor.update(cx, |ed, cx| {
                    let updated = apply_text_edits_to_str(&ed.buffer.text(), &edits);
                    ed.apply_external_text(updated, cx);
                });
            }
        })
        .detach();
    }

    fn on_zoom_in(&mut self, _: &ZoomIn, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.zoom_in();
        self.save_settings_if_enabled();
        self.propagate_theme_and_settings(cx);
    }

    fn on_zoom_out(&mut self, _: &ZoomOut, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.zoom_out();
        self.save_settings_if_enabled();
        self.propagate_theme_and_settings(cx);
    }

    fn on_run_active(&mut self, _: &RunActiveFile, window: &mut Window, cx: &mut Context<Self>) {
        self.on_save(&SaveFile, window, cx);
        let path = self.editor.read(cx).file_path().map(Path::to_path_buf);
        if let Some(p) = path
            && let Some(cmd) = build_run_command(&p, &self.workspace_root)
        {
            self.terminal_open = true;
            self.terminal.update(cx, |term, cx| {
                term.run_command(&cmd, cx);
                window.focus(&term.focus_handle, cx);
                cx.notify();
            });
            cx.notify();
        }
    }

    fn on_dismiss_modal(&mut self, _: &DismissModal, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.read(cx).is_open {
            self.palette.update(cx, |p, cx| p.close(cx));
            self.editor.update(cx, |ed, cx| window.focus(&ed.focus_handle, cx));
        }
    }

    fn on_toggle_theme(&mut self, _: &ToggleTheme, _: &mut Window, cx: &mut Context<Self>) {
        let next = if self.theme.name == "Ocean Teal" {
            "Aura Spirit Dracula"
        } else {
            "Ocean Teal"
        };
        self.apply_theme_by_name(next, cx);
    }

    fn on_toggle_status_bar(&mut self, _: &ToggleStatusBar, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.status_bar_visible = !self.settings.status_bar_visible;
        cx.notify();
    }

    fn on_toggle_activity_bar(&mut self, _: &ToggleActivityBar, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.activity_bar_visible = !self.settings.activity_bar_visible;
        cx.notify();
    }

    fn on_toggle_tab_mode(&mut self, _: &ToggleTabMode, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.tab_mode = match self.settings.tab_mode {
            TabMode::SingleCentered => TabMode::Multi,
            TabMode::Multi => TabMode::SingleCentered,
        };
        cx.notify();
    }

    fn on_quit(&mut self, _: &QuitApp, _: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }
}

impl Focusable for WorkbenchView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for WorkbenchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab_items: Vec<TabItem> = self
            .tabs
            .iter()
            .map(|t| TabItem {
                path: t.path.clone(),
                title: t.title.clone(),
                dirty: t.dirty,
            })
            .collect();

        let header = render_tab_header(
            &tab_items,
            self.active_tab,
            self.settings.tab_mode,
            &self.theme,
            cx,
            |this, idx, window, cx| this.switch_to_tab(idx, window, cx),
            |this, idx, window, cx| this.close_tab_at(idx, window, cx),
        );

        let sidebar_visible = self.settings.sidebar_visible;
        let sidebar_on_right = self.settings.sidebar_side == SidebarSide::Right;
        let activity_visible = self.settings.activity_bar_visible;
        let status_visible = self.settings.status_bar_visible;
        let muted = gpui_color(self.theme.muted_fg);
        let accent = gpui_color(self.theme.accent);
        let sidebar_bg = gpui_color(self.theme.sidebar_bg);

        let mut sidebar_el = if sidebar_visible {
            Some(match self.sidebar_mode {
                SidebarMode::Explorer => self.explorer.clone().into_any_element(),
                SidebarMode::Extensions => self.extensions.clone().into_any_element(),
            })
        } else {
            None
        };

        let activity_bar = div()
            .w(px(44.0))
            .h_full()
            .bg(sidebar_bg)
            .py_3()
            .flex()
            .flex_col()
            .items_center()
            .gap_4()
            .child(
                div()
                    .id("act-explorer")
                    .cursor_pointer()
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(FocusExplorer), cx);
                    })
                    .child(
                        svg()
                            .path(ui_icon_path("file_add"))
                            .size(px(18.0))
                            .text_color(if self.sidebar_mode == SidebarMode::Explorer {
                                accent
                            } else {
                                muted
                            }),
                    ),
            )
            .child(
                div()
                    .id("act-ext")
                    .cursor_pointer()
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(ToggleExtensions), cx);
                    })
                    .child(
                        svg()
                            .path(ui_icon_path("blocks"))
                            .size(px(18.0))
                            .text_color(if self.sidebar_mode == SidebarMode::Extensions {
                                accent
                            } else {
                                muted
                            }),
                    ),
            );

        let editor_column = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(div().flex_1().w_full().overflow_hidden().child(self.editor.clone()))
            .when(self.terminal_open, |col| col.child(self.terminal.clone()));

        let status_bar = {
            let ed = self.editor.read(cx);
            let (line, col) = ed.buffer.byte_to_line_col_byte(ed.selections.primary().head);
            let branch = self
                .explorer
                .read(cx)
                .git_status
                .branch
                .clone()
                .unwrap_or_else(|| "no-git".to_string());
            let lang = ed.language().display_name();
            div()
                .h(px(22.0))
                .w_full()
                .px_3()
                .bg(sidebar_bg)
                .flex()
                .items_center()
                .justify_between()
                .text_xs()
                .text_color(muted)
                .child(format!("branch: {branch}  •  {}", self.theme.name))
                .child(format!("Ln {}, Col {}  •  {lang}", line + 1, col + 1))
        };

        let palette_open = self.palette.read(cx).is_open;
        let root_bg = if palette_open {
            // Semi-transparent backdrop lets Hyprland compositor blur show through behind palette
            gpui_color((self.theme.editor_bg & 0xffffff00) | 0x55)
        } else {
            gpui_color(self.theme.editor_bg)
        };

        div()
            .id("vsc-workbench")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(root_bg)
            .on_action(cx.listener(Self::on_toggle_sidebar))
            .on_action(cx.listener(Self::on_focus_explorer))
            .on_action(cx.listener(Self::on_toggle_extensions))
            .on_action(cx.listener(Self::on_open_palette))
            .on_action(cx.listener(Self::on_open_quick_open))
            .on_action(cx.listener(Self::on_open_file_dialog))
            .on_action(cx.listener(Self::on_open_folder_dialog))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_save))
            .on_action(cx.listener(Self::on_close_tab))
            .on_action(cx.listener(Self::on_toggle_find))
            .on_action(cx.listener(Self::on_autofix))
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_run_active))
            .on_action(cx.listener(Self::on_dismiss_modal))
            .on_action(cx.listener(Self::on_toggle_theme))
            .on_action(cx.listener(Self::on_toggle_status_bar))
            .on_action(cx.listener(Self::on_toggle_activity_bar))
            .on_action(cx.listener(Self::on_toggle_tab_mode))
            .on_action(cx.listener(Self::on_quit))
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .when(palette_open, |content| content.opacity(0.22))
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .flex()
                            .flex_row()
                            .overflow_hidden()
                            .when(activity_visible, |row| row.child(activity_bar))
                            .when(sidebar_visible && !sidebar_on_right, |row| {
                                if let Some(el) = sidebar_el.take() {
                                    row.child(el)
                                } else {
                                    row
                                }
                            })
                            .child(editor_column)
                            .when(sidebar_visible && sidebar_on_right, |row| {
                                if let Some(el) = sidebar_el.take() {
                                    row.child(el)
                                } else {
                                    row
                                }
                            }),
                    )
                    .when(status_visible, |root| root.child(status_bar)),
            )
            .child(self.palette.clone())
    }
}
