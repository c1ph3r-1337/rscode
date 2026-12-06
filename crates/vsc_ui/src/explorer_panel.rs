use crate::gpui_color;
use gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, SharedString,
    UniformListScrollHandle, Window, div, img, prelude::*, px, svg, uniform_list,
};
use std::path::PathBuf;
use vsc_core::ExplorerModel;
use vsc_git::{GitFileState, GitRepoStatus};
use vsc_theme::Theme;
use vsc_theme::icons::{resolve_file_icon, resolve_folder_icon, ui_icon_path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreateKind {
    File,
    Folder,
}

pub struct OpenFileEvent(pub PathBuf);

impl EventEmitter<OpenFileEvent> for ExplorerPanel {}

pub struct ExplorerPanel {
    pub focus_handle: FocusHandle,
    pub model: ExplorerModel,
    pub git_status: GitRepoStatus,
    pub selected_path: Option<PathBuf>,
    pub scroll_handle: UniformListScrollHandle,
    pub pending_create: Option<(CreateKind, PathBuf, String)>,
    pub error_message: Option<String>,
    pub theme: Theme,
}

impl ExplorerPanel {
    pub fn new(workspace_root: PathBuf, theme: Theme, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            model: ExplorerModel::new(workspace_root),
            git_status: GitRepoStatus::default(),
            selected_path: None,
            scroll_handle: UniformListScrollHandle::new(),
            pending_create: None,
            error_message: None,
            theme,
        }
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    pub fn set_git_status(&mut self, status: GitRepoStatus, cx: &mut Context<Self>) {
        self.git_status = status;
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.model.refresh();
        cx.notify();
    }

    pub fn set_workspace_root(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.model = ExplorerModel::new(root);
        self.git_status = GitRepoStatus::default();
        self.selected_path = None;
        self.pending_create = None;
        self.error_message = None;
        cx.notify();
    }

    fn target_dir_for_new(&self) -> PathBuf {
        if let Some(sel) = &self.selected_path {
            if sel.is_dir() {
                return sel.clone();
            }
            if let Some(p) = sel.parent() {
                return p.to_path_buf();
            }
        }
        self.model.root().to_path_buf()
    }

    pub fn start_new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = self.target_dir_for_new();
        self.pending_create = Some((CreateKind::File, parent, String::new()));
        self.error_message = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn start_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let parent = self.target_dir_for_new();
        self.pending_create = Some((CreateKind::Folder, parent, String::new()));
        self.error_message = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((kind, ref parent, ref mut name)) = self.pending_create else {
            return;
        };
        match ev.keystroke.key.as_str() {
            "escape" => {
                self.pending_create = None;
                self.error_message = None;
                cx.notify();
            }
            "backspace" => {
                name.pop();
                self.error_message = None;
                cx.notify();
            }
            "enter" => {
                let kind_c = kind;
                let parent_c = parent.clone();
                let name_c = name.clone();
                let res = match kind_c {
                    CreateKind::File => self.model.create_file(&parent_c, &name_c),
                    CreateKind::Folder => self.model.create_dir(&parent_c, &name_c),
                };
                match res {
                    Ok(created) => {
                        self.pending_create = None;
                        self.error_message = None;
                        self.selected_path = Some(created.clone());
                        if kind_c == CreateKind::File {
                            cx.emit(OpenFileEvent(created));
                        }
                    }
                    Err(e) => {
                        self.error_message = Some(e.to_string());
                    }
                }
                cx.notify();
            }
            _ => {
                if let Some(ch) = &ev.keystroke.key_char
                    && !ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.platform
                {
                    name.push_str(ch);
                    self.error_message = None;
                    cx.notify();
                }
            }
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = gpui_color(self.theme.muted_fg);
        let hover = gpui_color(self.theme.hover_bg);
        let root_name = self.model.root_name();

        div()
            .h(px(36.0))
            .w_full()
            .px_3()
            .bg(gpui_color(self.theme.sidebar_bg))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(root_name),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("explorer-new-file")
                            .p_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_new_file(window, cx);
                            }))
                            .child(
                                svg()
                                    .path(ui_icon_path("file_add"))
                                    .size(px(14.0))
                                    .text_color(muted),
                            ),
                    )
                    .child(
                        div()
                            .id("explorer-new-folder")
                            .p_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_new_folder(window, cx);
                            }))
                            .child(
                                svg()
                                    .path(ui_icon_path("folder_add"))
                                    .size(px(14.0))
                                    .text_color(muted),
                            ),
                    )
                    .child(
                        div()
                            .id("explorer-refresh")
                            .p_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh(cx);
                            }))
                            .child(
                                svg()
                                    .path(ui_icon_path("rotate_cw"))
                                    .size(px(14.0))
                                    .text_color(muted),
                            ),
                    )
                    .child(
                        div()
                            .id("explorer-collapse")
                            .p_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.model.collapse_all();
                                cx.notify();
                            }))
                            .child(
                                svg()
                                    .path(ui_icon_path("list_collapse"))
                                    .size(px(14.0))
                                    .text_color(muted),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Focusable for ExplorerPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ExplorerPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.model.visible_entries().len();
        let sidebar_bg = gpui_color(self.theme.sidebar_bg);
        let hover_bg = gpui_color(self.theme.hover_bg);
        let sel_bg = gpui_color(self.theme.selection_bg);
        let fg = gpui_color(self.theme.fg);

        div()
            .id("right-explorer-panel")
            .track_focus(&self.focus_handle)
            .w(px(270.0))
            .h_full()
            .bg(sidebar_bg)
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.render_header(cx))
            .when_some(self.pending_create.as_ref(), |this, (kind, _, name)| {
                let label = match kind {
                    CreateKind::File => "New file:",
                    CreateKind::Folder => "New folder:",
                };
                this.child(
                    div()
                        .mx_2()
                        .mb_1()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(gpui_color(self.theme.input_bg))
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .text_color(fg)
                        .child(div().text_color(gpui_color(self.theme.muted_fg)).child(label))
                        .child(if name.is_empty() {
                            "type name + Enter".to_string()
                        } else {
                            name.clone()
                        }),
                )
            })
            .when_some(self.error_message.as_ref(), |this, err| {
                this.child(
                    div()
                        .mx_2()
                        .mb_1()
                        .px_2()
                        .py_1()
                        .text_xs()
                        .text_color(gpui_color(self.theme.error))
                        .child(err.clone()),
                )
            })
            .child(
                div().flex_1().w_full().overflow_hidden().child(
                    uniform_list(
                        "explorer-tree",
                        count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            let entries = this.model.visible_entries();
                            let mut items = Vec::with_capacity(range.len());
                            for idx in range {
                                let entry = &entries[idx];
                                let path = entry.path.clone();
                                let is_dir = entry.is_dir;
                                let is_selected = this.selected_path.as_ref() == Some(&path);

                                let icon_path = if is_dir {
                                    resolve_folder_icon(&entry.name, entry.expanded)
                                } else {
                                    resolve_file_icon(&entry.path)
                                };

                                let name_color = match this.git_status.files.get(&path) {
                                    Some(GitFileState::Modified) => {
                                        gpui_color(this.theme.git_modified)
                                    }
                                    Some(GitFileState::Added | GitFileState::Untracked) => {
                                        gpui_color(this.theme.git_added)
                                    }
                                    Some(GitFileState::Deleted) => {
                                        gpui_color(this.theme.git_deleted)
                                    }
                                    None => fg,
                                };

                                // Hidden twistie arrows + zero indent guides (matching .vscode-custom-styles.css)
                                let indent_px = (entry.depth as f32) * 14.0 + 10.0;

                                items.push(
                                    div()
                                        .id(("exp-row", idx))
                                        .h(px(24.0))
                                        .w_full()
                                        .pl(px(indent_px))
                                        .pr_2()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .cursor_pointer()
                                        .when(is_selected, |d| d.bg(sel_bg))
                                        .hover(move |s| s.bg(hover_bg))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_path = Some(path.clone());
                                            if is_dir {
                                                this.model.toggle_dir(&path);
                                                cx.notify();
                                            } else {
                                                cx.emit(OpenFileEvent(path.clone()));
                                                cx.notify();
                                            }
                                        }))
                                        .child(img(SharedString::from(icon_path)).size(px(15.0)))
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(name_color)
                                                .truncate()
                                                .child(entry.name.clone()),
                                        ),
                                );
                            }
                            items
                        }),
                    )
                    .h_full()
                    .track_scroll(&self.scroll_handle),
                ),
            )
    }
}
