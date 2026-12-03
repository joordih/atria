use super::{InlineSpan, MarkdownBlock, ParsedMarkdown};

const MAX_HEADING_LEVEL: usize = 6;

#[must_use]
pub fn parse_restricted_markdown(input: &str) -> ParsedMarkdown {
    let mut blocks = Vec::new();
    let mut paragraph_lines: Vec<String> = Vec::new();

    for raw_line in input.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            flush_paragraph(&mut paragraph_lines, &mut blocks);
            continue;
        }

        if let Some((level, rest)) = parse_heading_prefix(trimmed) {
            flush_paragraph(&mut paragraph_lines, &mut blocks);
            blocks.push(MarkdownBlock::Heading {
                level,
                spans: parse_inline(rest.trim()),
            });
            continue;
        }

        if let Some(rest) = parse_list_prefix(trimmed) {
            flush_paragraph(&mut paragraph_lines, &mut blocks);
            blocks.push(MarkdownBlock::ListItem {
                spans: parse_inline(rest.trim()),
            });
            continue;
        }

        paragraph_lines.push(trimmed.to_string());
    }
    flush_paragraph(&mut paragraph_lines, &mut blocks);

    ParsedMarkdown { blocks }
}

fn flush_paragraph(lines: &mut Vec<String>, out: &mut Vec<MarkdownBlock>) {
    if lines.is_empty() {
        return;
    }
    let joined = lines.join(" ");
    lines.clear();
    out.push(MarkdownBlock::Paragraph {
        spans: parse_inline(&joined),
    });
}

fn parse_heading_prefix(line: &str) -> Option<(u8, &str)> {
    let hashes = line.bytes().take_while(|&b| b == b'#').count();
    if !(1..=MAX_HEADING_LEVEL).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let level = u8::try_from(hashes).ok()?;
    Some((level, rest))
}

fn parse_list_prefix(line: &str) -> Option<&str> {
    if let Some(rest) = line.strip_prefix("- ") {
        return Some(rest);
    }
    if let Some(rest) = line.strip_prefix("* ") {
        return Some(rest);
    }
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        return line[digits..].strip_prefix(". ");
    }
    None
}

fn flush_plain(buf: &mut String, out: &mut Vec<InlineSpan>) {
    if !buf.is_empty() {
        out.push(InlineSpan::Plain(std::mem::take(buf)));
    }
}

fn parse_inline(input: &str) -> Vec<InlineSpan> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let bytes = input.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'`'
            && let Some(end_rel) = input[i + 1..].find('`')
        {
            flush_plain(&mut plain, &mut out);
            let code_text = &input[i + 1..i + 1 + end_rel];
            out.push(InlineSpan::Code(code_text.to_string()));
            i += 1 + end_rel + 1;
            continue;
        }

        if input[i..].starts_with("![")
            && let Some((image_alt_text, consumed)) = parse_bracket_paren(&input[i + 2..])
        {
            plain.push_str(image_alt_text);
            i += 2 + consumed;
            continue;
        }

        if bytes[i] == b'['
            && let Some((link_text, consumed)) = parse_bracket_paren(&input[i + 1..])
        {
            plain.push_str(link_text);
            i += 1 + consumed;
            continue;
        }

        if (input[i..].starts_with("**") || input[i..].starts_with("__")) && i + 2 < bytes.len() {
            let delim = &input[i..i + 2];
            if let Some(end_rel) = input[i + 2..].find(delim)
                && end_rel > 0
            {
                flush_plain(&mut plain, &mut out);
                let inner = &input[i + 2..i + 2 + end_rel];
                out.push(InlineSpan::Strong(inner.to_string()));
                i += 2 + end_rel + 2;
                continue;
            }
        }

        if (bytes[i] == b'*' || bytes[i] == b'_') && i + 1 < bytes.len() {
            let delim = char::from(bytes[i]);
            if let Some(end_rel) = input[i + 1..].find(delim)
                && end_rel > 0
                && !input[i + 1..].starts_with(' ')
            {
                flush_plain(&mut plain, &mut out);
                let inner = &input[i + 1..i + 1 + end_rel];
                out.push(InlineSpan::Emphasis(inner.to_string()));
                i += 1 + end_rel + 1;
                continue;
            }
        }

        let Some(literal_char) = input[i..].chars().next() else {
            break;
        };
        plain.push(literal_char);
        i += literal_char.len_utf8();
    }

    flush_plain(&mut plain, &mut out);
    out
}

fn parse_bracket_paren(rest_after_open_bracket: &str) -> Option<(&str, usize)> {
    let close_bracket = rest_after_open_bracket.find(']')?;
    let label = &rest_after_open_bracket[..close_bracket];
    let after_bracket = &rest_after_open_bracket[close_bracket + 1..];
    if !after_bracket.starts_with('(') {
        return None;
    }
    let close_paren = after_bracket[1..].find(')')?;
    let total_consumed = close_bracket + 1 + 1 + close_paren + 1;
    Some((label, total_consumed))
}
