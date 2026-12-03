mod parse;

use std::collections::BTreeSet;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    AnyElement, App, FontWeight, HighlightStyle, Hsla, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, StyledText, Window, div, px, relative,
};

pub use parse::parse_restricted_markdown;

use crate::tokens::{GAP_SM, GAP_XS};

const H1_BOTTOM_PADDING: f32 = 2.;
const LIST_ITEM_INDENT: f32 = 6.;
const LIST_BULLET: &str = "•";
const HIGHEST_RENDERED_HEADING: u8 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TextVariant {
    H1,
    H2,
    H3,
    H4,
    H5,
    Caption,
    #[default]
    Body,
}

impl From<&str> for TextVariant {
    fn from(name: &str) -> Self {
        match name {
            "h1" => Self::H1,
            "h2" => Self::H2,
            "h3" => Self::H3,
            "h4" => Self::H4,
            "h5" => Self::H5,
            "caption" => Self::Caption,
            _ => Self::Body,
        }
    }
}

impl TextVariant {
    fn heading(level: u8) -> Self {
        match level.clamp(1, HIGHEST_RENDERED_HEADING) {
            1 => Self::H1,
            2 => Self::H2,
            3 => Self::H3,
            4 => Self::H4,
            _ => Self::H5,
        }
    }

    fn is_muted(self) -> bool {
        matches!(self, Self::Caption | Self::H5)
    }

    fn size_px_weight_and_leading(self) -> (f32, FontWeight, f32) {
        match self {
            Self::H1 => (28., FontWeight::BOLD, 1.2),
            Self::H2 => (22., FontWeight::SEMIBOLD, 1.25),
            Self::H3 => (18., FontWeight::SEMIBOLD, 1.3),
            Self::H4 => (16., FontWeight::SEMIBOLD, 1.35),
            Self::H5 => (13., FontWeight::SEMIBOLD, 1.4),
            Self::Caption => (12., FontWeight::NORMAL, 1.45),
            Self::Body => (14., FontWeight::NORMAL, 1.6),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineSpan {
    Plain(String),
    Emphasis(String),
    Strong(String),
    Code(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkdownBlock {
    Heading { level: u8, spans: Vec<InlineSpan> },
    ListItem { spans: Vec<InlineSpan> },
    Paragraph { spans: Vec<InlineSpan> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMarkdown {
    pub blocks: Vec<MarkdownBlock>,
}

impl ParsedMarkdown {
    #[must_use]
    pub fn visible_text(&self) -> String {
        let mut parts = Vec::with_capacity(self.blocks.len());
        for block in &self.blocks {
            let spans = match block {
                MarkdownBlock::Heading { spans, .. }
                | MarkdownBlock::ListItem { spans }
                | MarkdownBlock::Paragraph { spans } => spans,
            };
            let mut s = String::new();
            for span in spans {
                match span {
                    InlineSpan::Plain(t)
                    | InlineSpan::Emphasis(t)
                    | InlineSpan::Strong(t)
                    | InlineSpan::Code(t) => s.push_str(t),
                }
            }
            if !s.is_empty() {
                parts.push(s);
            }
        }
        parts.join(" ")
    }

    #[must_use]
    pub fn present_tags(&self) -> BTreeSet<String> {
        let mut tags = BTreeSet::new();
        for block in &self.blocks {
            let spans = match block {
                MarkdownBlock::Heading { spans, .. } => {
                    tags.insert("heading".to_string());
                    spans
                }
                MarkdownBlock::ListItem { spans } => {
                    tags.insert("list_item".to_string());
                    spans
                }
                MarkdownBlock::Paragraph { spans } => spans,
            };
            for span in spans {
                match span {
                    InlineSpan::Plain(_) => {}
                    InlineSpan::Emphasis(_) => {
                        tags.insert("emphasis".to_string());
                    }
                    InlineSpan::Strong(_) => {
                        tags.insert("strong".to_string());
                    }
                    InlineSpan::Code(_) => {
                        tags.insert("code".to_string());
                    }
                }
            }
        }
        tags
    }

    #[must_use]
    pub fn has_tag(&self, tag: &str) -> bool {
        self.present_tags().contains(tag)
    }

    pub fn render(&self, variant: &str, _window: &mut Window, cx: &mut App) -> AnyElement {
        self.render_variant(TextVariant::from(variant), cx)
    }

    pub(crate) fn render_variant(&self, variant: TextVariant, cx: &App) -> AnyElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let code_bg = cx.theme().muted;

        let base_color = if variant.is_muted() { muted_fg } else { fg };
        let (size, weight, leading) = variant.size_px_weight_and_leading();
        let container = div()
            .flex()
            .flex_col()
            .gap(GAP_SM)
            .w_full()
            .min_w(px(0.))
            .text_color(base_color)
            .text_size(px(size))
            .font_weight(weight)
            .line_height(relative(leading));
        let mut container = if variant == TextVariant::H1 {
            container.pb(px(H1_BOTTOM_PADDING))
        } else {
            container
        };

        for block in &self.blocks {
            match block {
                MarkdownBlock::Heading { level, spans } => {
                    let styled = render_inline_styled_text(spans, code_bg);
                    let (size, weight, leading) =
                        TextVariant::heading(*level).size_px_weight_and_leading();
                    let row = div()
                        .pt(GAP_XS)
                        .text_size(px(size))
                        .font_weight(weight)
                        .line_height(relative(leading))
                        .child(styled);
                    container = container.child(row);
                }
                MarkdownBlock::ListItem { spans } => {
                    let styled = render_inline_styled_text(spans, code_bg);
                    container = container.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(GAP_SM)
                            .pl(px(LIST_ITEM_INDENT))
                            .child(div().text_color(muted_fg).child(LIST_BULLET))
                            .child(div().flex_1().min_w(px(0.)).child(styled)),
                    );
                }
                MarkdownBlock::Paragraph { spans } => {
                    let styled = render_inline_styled_text(spans, code_bg);
                    container = container.child(div().w_full().child(styled));
                }
            }
        }

        container.into_any_element()
    }
}

fn render_inline_styled_text(spans: &[InlineSpan], code_bg: Hsla) -> StyledText {
    let mut full = String::new();
    let mut highlights = Vec::new();
    for span in spans {
        let start = full.len();
        match span {
            InlineSpan::Plain(t) => full.push_str(t),
            InlineSpan::Emphasis(t) => {
                full.push_str(t);
                highlights.push((
                    start..full.len(),
                    HighlightStyle {
                        font_style: Some(gpui_kit::FontStyle::Italic),
                        ..Default::default()
                    },
                ));
            }
            InlineSpan::Strong(t) => {
                full.push_str(t);
                highlights.push((
                    start..full.len(),
                    HighlightStyle {
                        font_weight: Some(FontWeight::BOLD),
                        ..Default::default()
                    },
                ));
            }
            InlineSpan::Code(t) => {
                full.push_str(t);
                highlights.push((
                    start..full.len(),
                    HighlightStyle {
                        background_color: Some(code_bg),
                        ..Default::default()
                    },
                ));
            }
        }
    }
    let text: SharedString = full.into();
    if highlights.is_empty() {
        StyledText::new(text)
    } else {
        StyledText::new(text).with_highlights(highlights)
    }
}
