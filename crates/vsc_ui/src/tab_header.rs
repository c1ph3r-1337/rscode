use crate::{
    CloseTab, RunActiveFile, ToggleTerminal, TriggerAutoFix, gpui_color,
};
use gpui::{AnyElement, Context, SharedString, div, img, prelude::*, px, svg};
use std::path::PathBuf;
use vsc_core::TabMode;
use vsc_theme::Theme;
use vsc_theme::icons::{resolve_file_icon, ui_icon_path};

pub struct TabItem {
    pub path: Option<PathBuf>,
    pub title: String,
    pub dirty: bool,
}

pub fn render_tab_header<V: 'static>(
    tabs: &[TabItem],
    active_idx: usize,
    tab_mode: TabMode,
    theme: &Theme,
    cx: &mut Context<V>,
    on_select_tab: impl Fn(&mut V, usize, &mut gpui::Window, &mut Context<V>) + 'static + Clone,
    on_close_tab: impl Fn(&mut V, usize, &mut gpui::Window, &mut Context<V>) + 'static + Clone,
) -> AnyElement {
    let active_tab = tabs.get(active_idx);
    let bg = gpui_color(theme.tab_bar_bg);
    let accent = gpui_color(theme.active_tab_fg);
    let muted = gpui_color(theme.muted_fg);

    // Hover-revealed action buttons on the far right (matching .vscode-custom-styles.css & zed custom)
    let action_buttons = div()
        .flex()
        .items_center()
        .gap_1()
        .opacity(0.0)
        .group_hover("tab-header", |s| s.opacity(1.0))
        .child(
            div()
                .id("hdr-run-btn")
                .p_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(gpui_color(theme.hover_bg)))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(RunActiveFile), cx);
                })
                .child(
                    svg()
                        .path(ui_icon_path("play_filled"))
                        .size(px(14.0))
                        .text_color(accent),
                ),
        )
        .child(
            div()
                .id("hdr-autofix-btn")
                .p_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(gpui_color(theme.hover_bg)))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(TriggerAutoFix), cx);
                })
                .child(
                    svg()
                        .path(ui_icon_path("sparkle"))
                        .size(px(14.0))
                        .text_color(muted),
                ),
        )
        .child(
            div()
                .id("hdr-terminal-btn")
                .p_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(gpui_color(theme.hover_bg)))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(ToggleTerminal), cx);
                })
                .child(
                    svg()
                        .path(ui_icon_path("terminal"))
                        .size(px(14.0))
                        .text_color(muted),
                ),
        )
        .child(
            div()
                .id("hdr-close-btn")
                .p_1()
                .rounded_sm()
                .cursor_pointer()
                .hover(|s| s.bg(gpui_color(theme.hover_bg)))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(CloseTab), cx);
                })
                .child(
                    svg()
                        .path(ui_icon_path("close"))
                        .size(px(14.0))
                        .text_color(muted),
                ),
        );

    if tab_mode == TabMode::SingleCentered || tabs.len() <= 1 {
        let center_content = if let Some(tab) = active_tab {
            let icon_path = tab
                .path
                .as_deref()
                .map(resolve_file_icon)
                .unwrap_or("material_icons/file.svg");
            div()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .child(img(SharedString::from(icon_path)).size(px(16.0)))
                .child(
                    div()
                        .text_sm()
                        .text_color(accent)
                        .child(tab.title.clone()),
                )
                .when(tab.dirty, |d| {
                    d.child(
                        div()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(accent),
                    )
                })
                .into_any_element()
        } else {
            div()
                .text_sm()
                .text_color(muted)
                .child("vscode-rs")
                .into_any_element()
        };

        return div()
            .id("tab-header-bar")
            .group("tab-header")
            .h(px(36.0))
            .w_full()
            .px_3()
            .bg(bg)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .child(center_content)
            .child(div().absolute().right_2().child(action_buttons))
            .into_any_element();
    }

    // Multi-tab mode (still opaque matching bg, Material icons, and hover-only actions)
    let mut tab_strip = div()
        .flex()
        .items_center()
        .flex_1()
        .overflow_hidden()
        .gap_1();

    for (idx, tab) in tabs.iter().enumerate() {
        let is_active = idx == active_idx;
        let icon_path = tab
            .path
            .as_deref()
            .map(resolve_file_icon)
            .unwrap_or("material_icons/file.svg");
        let select_cb = on_select_tab.clone();
        let close_cb = on_close_tab.clone();
        let fg = if is_active {
            accent
        } else {
            gpui_color(theme.inactive_tab_fg)
        };

        tab_strip = tab_strip.child(
            div()
                .id(("tab-item", idx))
                .px_3()
                .py_1()
                .bg(bg)
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2()
                .on_click(cx.listener(move |this, _, window, cx| {
                    select_cb(this, idx, window, cx);
                }))
                .child(img(SharedString::from(icon_path)).size(px(15.0)))
                .child(div().text_sm().text_color(fg).child(tab.title.clone()))
                .when(tab.dirty, |d| d.child(div().size(px(5.0)).rounded_full().bg(accent)))
                .child(
                    div()
                        .id(("tab-x", idx))
                        .ml_1()
                        .opacity(0.0)
                        .group_hover("tab-header", |s| s.opacity(0.8))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            close_cb(this, idx, window, cx);
                        }))
                        .child(
                            svg()
                                .path(ui_icon_path("close"))
                                .size(px(12.0))
                                .text_color(muted),
                        ),
                ),
        );
    }

    div()
        .id("tab-header-bar")
        .group("tab-header")
        .h(px(36.0))
        .w_full()
        .px_2()
        .bg(bg)
        .flex()
        .items_center()
        .justify_between()
        .child(tab_strip)
        .child(action_buttons)
        .into_any_element()
}
