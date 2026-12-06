use crate::gpui_color;
use gpui::{App, Context, EventEmitter, FocusHandle, Focusable, Window, div, prelude::*, px};
use vsc_lsp::{known_servers, server_available};
use vsc_theme::{Theme, ThemeRegistry};

pub struct SelectThemeEvent(pub &'static str);

impl EventEmitter<SelectThemeEvent> for ExtensionsPanel {}

pub struct ExtensionsPanel {
    pub focus_handle: FocusHandle,
    pub theme: Theme,
    pub active_theme_name: String,
}

impl ExtensionsPanel {
    pub fn new(theme: Theme, cx: &mut Context<Self>) -> Self {
        let active_theme_name = theme.name.to_string();
        Self {
            focus_handle: cx.focus_handle(),
            theme,
            active_theme_name,
        }
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.active_theme_name = theme.name.to_string();
        self.theme = theme;
        cx.notify();
    }
}

impl Focusable for ExtensionsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ExtensionsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = gpui_color(self.theme.sidebar_bg);
        let card_bg = gpui_color(self.theme.input_bg);
        let fg = gpui_color(self.theme.fg);
        let muted = gpui_color(self.theme.muted_fg);
        let accent = gpui_color(self.theme.accent);
        let ok = gpui_color(self.theme.hint);

        let servers = known_servers().iter().map(|spec| {
            let installed = server_available(spec.binary);
            div()
                .p_2()
                .rounded_md()
                .bg(card_bg)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(div().text_sm().text_color(fg).child(spec.id))
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("LSP • {}", spec.language_id)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if installed { ok } else { muted })
                        .child(if installed { "Ready" } else { "Not in PATH" }),
                )
        });

        let themes = ThemeRegistry::all().into_iter().enumerate().map(|(i, t)| {
            let is_active = t.name.eq_ignore_ascii_case(&self.active_theme_name);
            let name = t.name;
            div()
                .id(("ext-theme", i))
                .p_2()
                .rounded_md()
                .bg(card_bg)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(SelectThemeEvent(name));
                }))
                .child(
                    div()
                        .text_sm()
                        .text_color(if is_active { accent } else { fg })
                        .child(name),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if is_active { accent } else { muted })
                        .child(if is_active { "Active" } else { "Apply" }),
                )
        });

        div()
            .id("extensions-panel")
            .track_focus(&self.focus_handle)
            .w(px(270.0))
            .h_full()
            .bg(bg)
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xs().text_color(muted).child("EXTENSIONS & CAPABILITIES"))
            .child(div().text_xs().text_color(accent).child("Built-in Themes"))
            .child(div().flex().flex_col().gap_1().children(themes))
            .child(div().text_xs().text_color(accent).child("Icon Theme"))
            .child(
                div()
                    .p_2()
                    .rounded_md()
                    .bg(card_bg)
                    .text_sm()
                    .text_color(fg)
                    .child("Material Icon Theme (Embedded)"),
            )
            .child(div().text_xs().text_color(accent).child("Language Servers"))
            .child(div().flex().flex_col().gap_1().children(servers))
    }
}
