use crate::{ToggleTerminal, gpui_color};
use gpui::{
    App, Context, FocusHandle, Focusable, KeyDownEvent, MouseButton, Window, div, prelude::*, px,
    svg,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use vsc_terminal::TerminalSession;
use vsc_theme::Theme;
use vsc_theme::icons::ui_icon_path;

pub struct TerminalPanel {
    pub focus_handle: FocusHandle,
    pub cwd: std::path::PathBuf,
    pub session: Option<TerminalSession>,
    pub theme: Theme,
    pub font_family: String,
    pub font_size: f32,
    pub headless_no_pty: bool,
}

impl TerminalPanel {
    pub fn new(
        cwd: &Path,
        theme: Theme,
        font_family: String,
        font_size: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            cwd: cwd.to_path_buf(),
            session: None,
            theme,
            font_family,
            font_size,
            headless_no_pty: false,
        }
    }

    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        if self.session.is_some() || self.headless_no_pty {
            return;
        }
        let session = TerminalSession::spawn(&self.cwd, None, 110, 14).ok();
        if let Some(ref sess) = session {
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
            sess.set_wake_callback(Arc::new(move || {
                let _ = tx.send(());
            }));
            cx.spawn(async move |entity, cx| {
                while rx.recv().await.is_some() {
                    while rx.try_recv().is_ok() {}
                    let updated = entity.update(cx, |_, cx| cx.notify()).is_ok();
                    if !updated {
                        break;
                    }
                }
            })
            .detach();
        }
        self.session = session;
    }

    pub fn run_command(&mut self, cmd: &str, cx: &mut Context<Self>) {
        self.ensure_started(cx);
        if let Some(ref s) = self.session {
            let _ = s.run_command(cmd);
        }
    }

    pub fn set_cwd(&mut self, cwd: PathBuf, cx: &mut Context<Self>) {
        self.cwd = cwd.clone();
        if let Some(ref s) = self.session {
            let quoted = format!("'{}'", cwd.display().to_string().replace('\'', "'\\''"));
            let _ = s.run_command(&format!("cd {quoted}"));
        }
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: Theme, font_size: f32, cx: &mut Context<Self>) {
        self.theme = theme;
        self.font_size = font_size;
        cx.notify();
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, _: &mut Window, _: &mut Context<Self>) {
        let Some(ref sess) = self.session else {
            return;
        };
        if ev.keystroke.modifiers.control {
            if ev.keystroke.key == "c" {
                let _ = sess.write_bytes(&[0x03]);
                return;
            }
            if ev.keystroke.key == "d" {
                let _ = sess.write_bytes(&[0x04]);
                return;
            }
            if ev.keystroke.key == "l" {
                let _ = sess.write_bytes(&[0x0c]);
                return;
            }
        }
        match ev.keystroke.key.as_str() {
            "enter" => {
                let _ = sess.write_bytes(b"\r");
            }
            "backspace" => {
                let _ = sess.write_bytes(&[0x7f]);
            }
            "tab" => {
                let _ = sess.write_bytes(b"\t");
            }
            "up" => {
                let _ = sess.write_bytes(b"\x1b[A");
            }
            "down" => {
                let _ = sess.write_bytes(b"\x1b[B");
            }
            "right" => {
                let _ = sess.write_bytes(b"\x1b[C");
            }
            "left" => {
                let _ = sess.write_bytes(b"\x1b[D");
            }
            _ => {
                if let Some(ch) = &ev.keystroke.key_char {
                    let _ = sess.write_bytes(ch.as_bytes());
                }
            }
        }
    }
}

impl Focusable for TerminalPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TerminalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = gpui_color(self.theme.panel_bg);
        let fg = gpui_color(self.theme.fg);
        let muted = gpui_color(self.theme.muted_fg);
        let accent = gpui_color(self.theme.accent);
        let focused = self.focus_handle.is_focused(window);

        let lines = self
            .session
            .as_ref()
            .map(|s| s.snapshot(self.theme.fg, self.theme.panel_bg).lines)
            .unwrap_or_else(|| vec!["Failed to start shell session.".to_string()]);

        div()
            .id("vsc-terminal-panel")
            .track_focus(&self.focus_handle)
            .h(px(220.0))
            .w_full()
            .bg(bg)
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .h(px(28.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .text_color(if focused { accent } else { muted })
                            .child("TERMINAL"),
                    )
                    .child(
                        div()
                            .id("term-close")
                            .p_1()
                            .cursor_pointer()
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ToggleTerminal), cx);
                            })
                            .child(
                                svg()
                                    .path(ui_icon_path("close"))
                                    .size(px(13.0))
                                    .text_color(muted),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .px_3()
                    .pb_2()
                    .overflow_hidden()
                    .font_family(self.font_family.clone())
                    .text_size(px(self.font_size.max(12.0) - 1.0))
                    .text_color(fg)
                    .flex()
                    .flex_col()
                    .children(lines.into_iter().map(|line| {
                        div()
                            .h(px(17.0))
                            .whitespace_nowrap()
                            .child(line)
                    })),
            )
    }
}
