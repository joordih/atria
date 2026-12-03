#[cfg(feature = "syntax")]
use std::collections::hash_map::DefaultHasher;
#[cfg(feature = "syntax")]
use std::hash::{Hash, Hasher};
use std::ops::Range;

use a2ui_core::ResolvedNode;
#[cfg(feature = "syntax")]
use gpui_kit::AppContext as _;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::tag::Tag;
use gpui_kit::{
    AnyElement, ClipboardItem, HighlightStyle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, StyledText, div,
};

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
#[cfg(feature = "syntax")]
use crate::state_cache::HighlightCacheState;
use crate::tokens::{GAP_LG, GAP_MD, GAP_SM, PADDING_COMPACT, RADIUS_PANEL};

const PLAIN_TEXT_LANGUAGE: &str = "text";

pub struct CodeBlockComponent;

impl RenderComponent for CodeBlockComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let code = node.prop_str("code").unwrap_or_default();
        let language = node
            .prop_str("language")
            .unwrap_or_else(|| PLAIN_TEXT_LANGUAGE.to_string());
        let title = node.prop_str("title");
        let show_line_numbers = node.prop_bool("showLineNumbers").unwrap_or(true);
        let copyable = node.prop_bool("copyable").unwrap_or(true);
        let max_lines = node.prop_f64("maxLines").map(|m| m.max(1.0) as usize);

        let displayed_code = if let Some(limit) = max_lines {
            code.lines().take(limit).collect::<Vec<_>>().join("\n")
        } else {
            code.clone()
        };

        let is_dark = ctx.theme().is_dark();
        let highlights = lookup_or_spawn_highlights(&displayed_code, &language, is_dark, ctx);

        let theme = ctx.theme();
        let bg = theme.muted;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let header_bg = theme.background;
        let mono_font = theme.mono_font_family.clone();

        let mut card = div()
            .id(SharedString::from(format!(
                "a2ui-codeblock:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .rounded(RADIUS_PANEL)
            .border_1()
            .border_color(border)
            .bg(bg)
            .overflow_hidden()
            .w_full();

        let code_for_copy = code;
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(PADDING_COMPACT)
            .py(GAP_SM)
            .bg(header_bg)
            .border_b_1()
            .border_color(border);

        let mut left = div().flex().flex_row().items_center().gap(GAP_MD);
        if let Some(t) = title {
            left = left.child(div().text_xs().text_color(fg).child(t));
        }
        left = left.child(Tag::secondary().child(language));
        header = header.child(left);

        if copyable {
            header = header.child(
                KitButton::new(SharedString::from(format!(
                    "a2ui-code-copy:{}",
                    node.instance_id
                )))
                .ghost()
                .label("Copy")
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code_for_copy.clone()));
                }),
            );
        }
        card = card.child(header);

        let styled_code = if highlights.is_empty() {
            StyledText::new(displayed_code.clone())
        } else {
            StyledText::new(displayed_code.clone()).with_highlights(highlights)
        };

        let mut body = div()
            .flex()
            .flex_row()
            .gap(GAP_LG)
            .p(PADDING_COMPACT)
            .font_family(mono_font)
            .text_xs()
            .text_color(fg);

        if show_line_numbers {
            let line_count = displayed_code.lines().count().max(1);
            let nums = (1..=line_count)
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join("\n");
            body = body.child(div().text_color(muted).flex_shrink_0().child(nums));
        }
        body = body.child(div().flex_1().child(styled_code));

        card = card.child(body);
        if node.weight.is_some() {
            card = card.flex_1();
        }
        card.into_any_element()
    }
}

#[cfg(feature = "syntax")]
fn highlight_cache_key(code: &str, language: &str, is_dark: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    code.hash(&mut hasher);
    language.hash(&mut hasher);
    is_dark.hash(&mut hasher);
    hasher.finish()
}

#[cfg(feature = "syntax")]
fn lookup_or_spawn_highlights(
    code: &str,
    language: &str,
    is_dark: bool,
    ctx: &mut RenderContext<'_, '_>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let key = highlight_cache_key(code, language, is_dark);
    let existing = ctx.with_cache(|cache, _, _| cache.code_highlights.get(&key).cloned());
    if let Some(entry) = existing {
        return match entry {
            HighlightCacheState::Pending => Vec::new(),
            HighlightCacheState::Ready(runs) => runs,
        };
    }

    ctx.with_cache(|cache, _, _| {
        cache
            .code_highlights
            .insert(key, HighlightCacheState::Pending);
    });

    let code_owned = code.to_string();
    let lang_owned = language.to_string();
    let runtime_weak = ctx.runtime.downgrade();

    let off_ui_thread_highlighting = ctx.app.background_spawn(async move {
        compute_syntect_highlights(&code_owned, &lang_owned, is_dark)
    });
    ctx.app
        .spawn(async move |cx| {
            let runs = off_ui_thread_highlighting.await;
            if let Some(entity) = runtime_weak.upgrade() {
                entity.update(cx, |rt, cx| {
                    rt.cache_mut()
                        .code_highlights
                        .insert(key, HighlightCacheState::Ready(runs));
                    cx.notify();
                });
            }
        })
        .detach();

    Vec::new()
}

#[cfg(not(feature = "syntax"))]
fn lookup_or_spawn_highlights(
    _code: &str,
    _language: &str,
    _is_dark: bool,
    _ctx: &mut RenderContext<'_, '_>,
) -> Vec<(Range<usize>, HighlightStyle)> {
    Vec::new()
}

#[cfg(feature = "syntax")]
fn compute_syntect_highlights(
    code: &str,
    language: &str,
    is_dark: bool,
) -> Vec<(Range<usize>, HighlightStyle)> {
    use std::sync::LazyLock;
    use syntect::easy::HighlightLines;
    use syntect::parsing::SyntaxSet;
    use syntect::util::LinesWithEndings;
    use two_face::theme::EmbeddedThemeName;

    static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

    let syntax = SYNTAXES
        .find_syntax_by_token(language)
        .unwrap_or_else(|| SYNTAXES.find_syntax_plain_text());
    let themes = two_face::theme::extra();
    let theme = if is_dark {
        themes.get(EmbeddedThemeName::Base16OceanDark)
    } else {
        themes.get(EmbeddedThemeName::Base16OceanLight)
    };

    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut runs = Vec::new();
    let mut offset = 0usize;

    for line in LinesWithEndings::from(code) {
        let ranges = match highlighter.highlight_line(line, &SYNTAXES) {
            Ok(ranges) => ranges,
            Err(err) => {
                tracing::debug!(language, error = %err, "line left unhighlighted");
                offset += line.len();
                continue;
            }
        };
        for (style, slice) in ranges {
            let end = offset + slice.len();
            if end > offset {
                let color = gpui_kit::rgba(u32::from_be_bytes([
                    style.foreground.r,
                    style.foreground.g,
                    style.foreground.b,
                    style.foreground.a,
                ]));
                runs.push((
                    offset..end,
                    HighlightStyle {
                        color: Some(color.into()),
                        ..Default::default()
                    },
                ));
            }
            offset = end;
        }
    }
    runs
}
