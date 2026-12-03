use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{
    Context, Div, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    px,
};

use a2ui_llm::ArtifactStore as _;

use crate::app::PlaygroundApp;
use crate::fixtures::FIXTURE_FILES;

const BAR_GAP: f32 = 8.;
const BUTTON_GAP: f32 = 6.;
const TOOLBAR_PADDING: f32 = 10.;
const SURFACE_BAR_PADDING_X: f32 = 12.;
const SURFACE_BAR_PADDING_Y: f32 = 6.;
const SIDEBAR_WIDTH: f32 = 300.;
const SIDEBAR_GAP: f32 = 12.;
const SIDEBAR_PADDING: f32 = 12.;
const SIDEBAR_LIST_GAP: f32 = 4.;
const VERSION_CARD_PADDING: f32 = 6.;
const VERSION_CARD_RADIUS: f32 = 6.;
const VISIBLE_VERSIONS: usize = 6;
const VISIBLE_LOG_ENTRIES: usize = 12;
const VERSION_HASH_PREFIX_LEN: usize = 10;

impl PlaygroundApp {
    fn render_toolbar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (border, muted, fg) = (theme.border, theme.muted, theme.foreground);
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(BAR_GAP))
            .p(px(TOOLBAR_PADDING))
            .border_b_1()
            .border_color(border)
            .bg(muted)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(BUTTON_GAP))
                    .child(div().text_sm().text_color(fg).child("Atria Playground"))
                    .children(FIXTURE_FILES.iter().enumerate().map(|(ix, file)| {
                        let name = (*file).to_string();
                        let btn =
                            KitButton::new(SharedString::from(format!("pg-fix:{ix}"))).label(*file);
                        let btn = if self.active_fixture == *file {
                            btn.primary()
                        } else {
                            btn.outline()
                        };
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            this.load_fixture(&name, cx);
                            cx.notify();
                        }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(BUTTON_GAP))
                    .child(
                        KitButton::new("pg-roundtrip")
                            .outline()
                            .label("Verify Snapshot Round-Trip")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.verify_snapshot_roundtrip(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        KitButton::new("pg-theme")
                            .outline()
                            .label(if self.dark_mode {
                                "Light Mode"
                            } else {
                                "Dark Mode"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dark_mode = !this.dark_mode;
                                let mode = if this.dark_mode {
                                    ThemeMode::Dark
                                } else {
                                    ThemeMode::Light
                                };
                                Theme::change(mode, Some(window), cx);
                                cx.notify();
                            })),
                    ),
            )
    }

    fn render_surface_bar(&self, cx: &mut Context<Self>) -> Div {
        let border = cx.theme().border;
        let muted_fg = cx.theme().muted_foreground;
        let surfaces = self.runtime.read(cx).surface_ids();
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(BAR_GAP))
            .px(px(SURFACE_BAR_PADDING_X))
            .py(px(SURFACE_BAR_PADDING_Y))
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(BUTTON_GAP))
                    .child(div().text_xs().text_color(muted_fg).child("Surfaces:"))
                    .children(surfaces.iter().enumerate().map(|(ix, sid)| {
                        let target = sid.clone();
                        let b = KitButton::new(SharedString::from(format!("pg-surf:{ix}")))
                            .label(sid.clone());
                        let b = if *sid == self.active_surface {
                            b.primary()
                        } else {
                            b.ghost()
                        };
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.select_surface(&target, cx);
                            cx.notify();
                        }))
                    })),
            )
            .child(Tag::info().child(self.roundtrip_status.clone()))
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme();
        let (bg, muted, border, fg, muted_fg) = (
            theme.background,
            theme.muted,
            theme.border,
            theme.foreground,
            theme.muted_foreground,
        );
        let versions = match self.artifact_ids_by_surface.get(&self.active_surface) {
            Some(artifact_id) => self.store.list_versions(artifact_id).unwrap_or_else(|err| {
                tracing::warn!(error = %err, "artifact versions unavailable");
                Vec::new()
            }),
            None => Vec::new(),
        };

        div()
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(SIDEBAR_GAP))
            .p(px(SIDEBAR_PADDING))
            .border_l_1()
            .border_color(border)
            .bg(muted)
            .child(div().text_xs().text_color(fg).child("Artifact Versions"))
            .child(div().flex().flex_col().gap(px(SIDEBAR_LIST_GAP)).children(
                versions.into_iter().rev().take(VISIBLE_VERSIONS).map(|v| {
                    let short: String = v.hash.chars().take(VERSION_HASH_PREFIX_LEN).collect();
                    div()
                        .p(px(VERSION_CARD_PADDING))
                        .rounded(px(VERSION_CARD_RADIUS))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .text_xs()
                        .text_color(fg)
                        .child(format!("v{} · {} · #{short}", v.version, v.title))
                }),
            ))
            .child(
                div()
                    .text_xs()
                    .text_color(fg)
                    .child("Event & Validation Log"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(SIDEBAR_LIST_GAP))
                    .flex_1()
                    .overflow_hidden()
                    .children(
                        self.event_log
                            .iter()
                            .take(VISIBLE_LOG_ENTRIES)
                            .map(|entry| div().text_xs().text_color(muted_fg).child(entry.clone())),
                    ),
            )
    }
}

impl Render for PlaygroundApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = cx.theme().background;
        let fg = cx.theme().foreground;
        let toolbar = self.render_toolbar(cx);
        let surface_bar = self.render_surface_bar(cx);
        let sidebar = self.render_sidebar(cx);

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .child(toolbar)
            .child(surface_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(div().flex_1().h_full().child(self.surface_view.clone()))
                    .child(sidebar),
            )
    }
}
