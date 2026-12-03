use crate::error::A2uiError;
use crate::regex_guard::charset::CharSet;
use crate::regex_guard::safety::check_safety;
use crate::regex_guard::{Node, unsupported};

struct Parser<'a> {
    chars: &'a [char],
    pos: usize,
}

pub(super) fn parse_pattern(chars: &[char]) -> Result<Node, A2uiError> {
    let mut parser = Parser { chars, pos: 0 };
    let ast = parser.parse_alternation()?;
    if parser.pos < parser.chars.len() {
        return Err(unsupported("unexpected trailing ')' or token"));
    }
    Ok(ast)
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<char> {
        let ch = self.peek()?;
        self.pos += 1;
        Some(ch)
    }

    fn parse_alternation(&mut self) -> Result<Node, A2uiError> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.pos += 1;
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 {
            Ok(branches.pop().unwrap_or(Node::Empty))
        } else {
            Ok(Node::Alt(branches))
        }
    }

    fn parse_concat(&mut self) -> Result<Node, A2uiError> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            items.push(self.parse_quantified()?);
        }
        match items.len() {
            0 => Ok(Node::Empty),
            1 => Ok(items.pop().unwrap_or(Node::Empty)),
            _ => Ok(Node::Concat(items)),
        }
    }

    fn parse_quantified(&mut self) -> Result<Node, A2uiError> {
        let atom = self.parse_atom()?;
        if let Some((min, max)) = self.try_parse_quantifier()? {
            if matches!(atom, Node::Assertion | Node::Empty) {
                return Err(unsupported("cannot quantify an assertion or empty atom"));
            }
            if self.peek() == Some('?') {
                self.pos += 1;
            }
            if matches!(self.peek(), Some('*' | '+' | '?')) || self.peek() == Some('{') {
                let save = self.pos;
                if self.try_parse_quantifier()?.is_some() {
                    return Err(unsupported("chained quantifiers are disallowed"));
                }
                self.pos = save;
            }
            return Ok(Node::Quantified {
                inner: Box::new(atom),
                min,
                max,
            });
        }
        Ok(atom)
    }

    fn try_parse_quantifier(&mut self) -> Result<Option<(usize, Option<usize>)>, A2uiError> {
        let Some(ch) = self.peek() else {
            return Ok(None);
        };
        match ch {
            '*' => {
                self.pos += 1;
                Ok(Some((0, None)))
            }
            '+' => {
                self.pos += 1;
                Ok(Some((1, None)))
            }
            '?' => {
                self.pos += 1;
                Ok(Some((0, Some(1))))
            }
            '{' => {
                let save = self.pos;
                self.pos += 1;
                let Some(min) = self.read_digits() else {
                    self.pos = save;
                    return Err(unsupported("unescaped '{' or invalid quantifier"));
                };
                let max = match self.peek() {
                    Some('}') => {
                        self.pos += 1;
                        Some(min)
                    }
                    Some(',') => {
                        self.pos += 1;
                        if self.peek() == Some('}') {
                            self.pos += 1;
                            None
                        } else if let Some(m) = self.read_digits() {
                            if self.next() != Some('}') {
                                return Err(unsupported("unclosed '{m,n}' quantifier"));
                            }
                            if m < min {
                                return Err(unsupported("quantifier max < min"));
                            }
                            Some(m)
                        } else {
                            return Err(unsupported("invalid '{m,n}' quantifier"));
                        }
                    }
                    _ => {
                        self.pos = save;
                        return Err(unsupported("invalid '{' quantifier"));
                    }
                };
                Ok(Some((min, max)))
            }
            _ => Ok(None),
        }
    }

    fn read_digits(&mut self) -> Option<usize> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        let s: String = self.chars[start..self.pos].iter().collect();
        s.parse::<usize>().ok()
    }

    fn parse_atom(&mut self) -> Result<Node, A2uiError> {
        let Some(ch) = self.next() else {
            return Err(unsupported("unexpected end of regex"));
        };
        match ch {
            '*' | '+' | '?' | '{' => Err(unsupported("quantifier without preceding atom")),
            '^' | '$' => Ok(Node::Assertion),
            '.' => Ok(Node::Atom(CharSet::dot())),
            '[' => self.parse_char_class(),
            '(' => self.parse_group(),
            '\\' => self.parse_escape(),
            ']' | '}' => Err(unsupported(format!("unescaped '{ch}' in u-mode regex"))),
            other => Ok(Node::Atom(CharSet::single(other))),
        }
    }

    fn parse_group(&mut self) -> Result<Node, A2uiError> {
        let mut is_assertion = false;
        if self.peek() == Some('?') {
            self.pos += 1;
            match self.next() {
                Some(':') => {}
                Some('=' | '!') => {
                    is_assertion = true;
                }
                Some('<') => {
                    return Err(unsupported(
                        "lookbehind and named capture groups are disallowed",
                    ));
                }
                Some(c) => {
                    return Err(unsupported(format!("unsupported group modifier '(?{c}'")));
                }
                None => return Err(unsupported("unclosed '(?' group")),
            }
        }
        let inner = self.parse_alternation()?;
        if self.next() != Some(')') {
            return Err(unsupported("unclosed '(' group"));
        }
        if is_assertion {
            check_safety(&inner)?;
            Ok(Node::Assertion)
        } else {
            Ok(Node::Group(Box::new(inner)))
        }
    }

    fn parse_char_class(&mut self) -> Result<Node, A2uiError> {
        let negated = if self.peek() == Some('^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut set = CharSet::empty();
        let mut prev_single: Option<char> = None;

        while let Some(ch) = self.next() {
            if ch == ']' {
                return Ok(Node::Atom(if negated { set.complement() } else { set }));
            }
            if ch == '-' && prev_single.is_some() && self.peek() != Some(']') {
                let start = prev_single.take().unwrap_or('\0');
                let end = self.read_class_char_single()?;
                if end < start {
                    return Err(unsupported("character class range out of order"));
                }
                set.union_with(&CharSet::range(start, end));
                prev_single = None;
                continue;
            }
            if ch == '\\' {
                match self.parse_class_escape()? {
                    ClassEscape::Single(c) => {
                        set.add_char(c);
                        prev_single = Some(c);
                    }
                    ClassEscape::Set(s) => {
                        set.union_with(&s);
                        prev_single = None;
                    }
                }
            } else {
                set.add_char(ch);
                prev_single = Some(ch);
            }
        }
        Err(unsupported("unclosed '[' character class"))
    }

    fn read_class_char_single(&mut self) -> Result<char, A2uiError> {
        let Some(ch) = self.next() else {
            return Err(unsupported("unclosed character class range"));
        };
        if ch == '\\' {
            match self.parse_class_escape()? {
                ClassEscape::Single(c) => Ok(c),
                ClassEscape::Set(_) => Err(unsupported(
                    "character class range endpoint cannot be a class escape",
                )),
            }
        } else {
            Ok(ch)
        }
    }

    fn parse_escape(&mut self) -> Result<Node, A2uiError> {
        let Some(ch) = self.next() else {
            return Err(unsupported("trailing '\\'"));
        };
        match ch {
            'b' | 'B' => Ok(Node::Assertion),
            'd' => Ok(Node::Atom(CharSet::digits())),
            'D' => Ok(Node::Atom(CharSet::digits().complement())),
            'w' => Ok(Node::Atom(CharSet::word())),
            'W' => Ok(Node::Atom(CharSet::word().complement())),
            's' => Ok(Node::Atom(CharSet::whitespace())),
            'S' => Ok(Node::Atom(CharSet::whitespace().complement())),
            '1'..='9' => Err(unsupported("backreferences are disallowed")),
            'k' => Err(unsupported("named backreferences are disallowed")),
            'p' | 'P' => Err(unsupported("Unicode property escapes are disallowed")),
            'c' => Err(unsupported("control escapes '\\cX' are disallowed")),
            _ => {
                let c = self.parse_char_escape_after(ch)?;
                Ok(Node::Atom(CharSet::single(c)))
            }
        }
    }

    fn parse_class_escape(&mut self) -> Result<ClassEscape, A2uiError> {
        let Some(ch) = self.next() else {
            return Err(unsupported("trailing '\\' in character class"));
        };
        match ch {
            'd' => Ok(ClassEscape::Set(CharSet::digits())),
            'D' => Ok(ClassEscape::Set(CharSet::digits().complement())),
            'w' => Ok(ClassEscape::Set(CharSet::word())),
            'W' => Ok(ClassEscape::Set(CharSet::word().complement())),
            's' => Ok(ClassEscape::Set(CharSet::whitespace())),
            'S' => Ok(ClassEscape::Set(CharSet::whitespace().complement())),
            'b' => Ok(ClassEscape::Single('\x08')),
            'p' | 'P' | 'k' | 'c' | '1'..='9' => {
                Err(unsupported(format!("unsupported class escape '\\{ch}'")))
            }
            _ => Ok(ClassEscape::Single(self.parse_char_escape_after(ch)?)),
        }
    }

    fn parse_char_escape_after(&mut self, ch: char) -> Result<char, A2uiError> {
        match ch {
            't' => Ok('\t'),
            'n' => Ok('\n'),
            'v' => Ok('\x0B'),
            'f' => Ok('\x0C'),
            'r' => Ok('\r'),
            '-' => Ok('-'),
            '/' => Ok('/'),
            '0' => {
                if self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    return Err(unsupported("legacy octal escapes are disallowed"));
                }
                Ok('\0')
            }
            'x' => {
                let cp = self.read_hex_exact(2)?;
                char::from_u32(cp).ok_or_else(|| unsupported("invalid \\xHH escape"))
            }
            'u' => {
                if self.peek() == Some('{') {
                    self.pos += 1;
                    let start = self.pos;
                    while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                        self.pos += 1;
                    }
                    if self.pos == start || self.next() != Some('}') {
                        return Err(unsupported("invalid \\u{...} escape"));
                    }
                    let hex: String = self.chars[start..self.pos - 1].iter().collect();
                    let cp = u32::from_str_radix(&hex, 16)
                        .map_err(|_| unsupported("unicode escape out of range"))?;
                    char::from_u32(cp).ok_or_else(|| unsupported("invalid unicode code point"))
                } else {
                    let cp = self.read_hex_exact(4)?;
                    char::from_u32(cp).ok_or_else(|| unsupported("invalid \\uHHHH code point"))
                }
            }
            '^' | '$' | '\\' | '.' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' => {
                Ok(ch)
            }
            _ => Err(unsupported(format!(
                "unsupported escape '\\{ch}' in u-mode"
            ))),
        }
    }

    fn read_hex_exact(&mut self, n: usize) -> Result<u32, A2uiError> {
        let mut s = String::with_capacity(n);
        for _ in 0..n {
            let Some(c) = self.next() else {
                return Err(unsupported("truncated hex escape"));
            };
            if !c.is_ascii_hexdigit() {
                return Err(unsupported("non-hex digit in escape"));
            }
            s.push(c);
        }
        u32::from_str_radix(&s, 16).map_err(|_| unsupported("hex escape out of range"))
    }
}

pub(super) enum ClassEscape {
    Single(char),
    Set(CharSet),
}
