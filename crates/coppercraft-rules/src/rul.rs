//! Altium `.RUL` rule export files: one rule per line, `|KEY=VALUE|KEY=VALUE...`, the same
//! keys as PcbDoc Rules6 records. Parsing keeps line endings, pipes, encoding and any line that
//! is not a rule, so `RulFile::parse(b)?.to_bytes() == b` for any file it accepts.

use crate::rule::Rule;

/// How the file's text is encoded. Altium writes the system ANSI code page; anything that is not
/// valid UTF-8 is read byte-per-char (Latin-1), which round-trips every byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Latin1,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RulLine {
    Rule {
        rule: Box<Rule>,
        leading_pipe: bool,
        trailing_pipe: bool,
        /// `\r\n`, `\n`, `\r` or empty (last line without a newline).
        eol: String,
    },
    /// A blank or unrecognised line, kept verbatim.
    Other { text: String, eol: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct RulFile {
    pub lines: Vec<RulLine>,
    pub encoding: Encoding,
    pub bom: bool,
}

impl Default for RulFile {
    fn default() -> Self {
        RulFile { lines: Vec::new(), encoding: Encoding::Utf8, bom: false }
    }
}

impl RulFile {
    pub fn parse(bytes: &[u8]) -> RulFile {
        let (bom, body) = match bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            Some(rest) => (true, rest),
            None => (false, bytes),
        };
        let (text, encoding) = match std::str::from_utf8(body) {
            Ok(s) => (s.to_string(), Encoding::Utf8),
            Err(_) => (body.iter().map(|&b| char::from(b)).collect(), Encoding::Latin1),
        };
        let mut lines = Vec::new();
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let (line, eol, next) = match rest.find(['\r', '\n']) {
                None => (rest, "", ""),
                Some(i) => {
                    let n = if rest[i..].starts_with("\r\n") { 2 } else { 1 };
                    (&rest[..i], &rest[i..i + n], &rest[i + n..])
                }
            };
            lines.push(parse_line(line, eol));
            rest = next;
        }
        RulFile { lines, encoding, bom }
    }

    pub fn read(path: &std::path::Path) -> std::io::Result<RulFile> {
        Ok(RulFile::parse(&std::fs::read(path)?))
    }

    pub fn write(&self, path: &std::path::Path) -> std::io::Result<()> {
        std::fs::write(path, self.to_bytes())
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut s = String::new();
        for l in &self.lines {
            match l {
                RulLine::Rule { rule, leading_pipe, trailing_pipe, eol } => {
                    if *leading_pipe {
                        s.push('|');
                    }
                    let body: Vec<String> = rule.props().iter().map(|(k, v)| format!("{k}={v}")).collect();
                    s.push_str(&body.join("|"));
                    if *trailing_pipe {
                        s.push('|');
                    }
                    s.push_str(eol);
                }
                RulLine::Other { text, eol } => {
                    s.push_str(text);
                    s.push_str(eol);
                }
            }
        }
        let mut out = if self.bom { vec![0xEF, 0xBB, 0xBF] } else { Vec::new() };
        match self.encoding {
            Encoding::Utf8 => out.extend_from_slice(s.as_bytes()),
            // Chars above U+00FF cannot be written in Latin-1; they become '?'.
            Encoding::Latin1 => out.extend(s.chars().map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))),
        }
        out
    }

    pub fn rules(&self) -> impl Iterator<Item = &Rule> {
        self.lines.iter().filter_map(|l| match l {
            RulLine::Rule { rule, .. } => Some(rule.as_ref()),
            RulLine::Other { .. } => None,
        })
    }

    pub fn rules_mut(&mut self) -> impl Iterator<Item = &mut Rule> {
        self.lines.iter_mut().filter_map(|l| match l {
            RulLine::Rule { rule, .. } => Some(rule.as_mut()),
            RulLine::Other { .. } => None,
        })
    }

    /// Append a rule in Altium's line style (`|KEY=VALUE...` and CRLF).
    pub fn push(&mut self, rule: Rule) {
        if let Some(RulLine::Rule { eol, .. } | RulLine::Other { eol, .. }) = self.lines.last_mut()
            && eol.is_empty()
        {
            *eol = "\r\n".to_string();
        }
        self.lines.push(RulLine::Rule { rule: Box::new(rule), leading_pipe: true, trailing_pipe: false, eol: "\r\n".to_string() });
    }

    pub fn from_rules(rules: impl IntoIterator<Item = Rule>) -> RulFile {
        let mut f = RulFile::default();
        for r in rules {
            f.push(r);
        }
        f
    }
}

fn parse_line(line: &str, eol: &str) -> RulLine {
    let other = || RulLine::Other { text: line.to_string(), eol: eol.to_string() };
    let leading_pipe = line.starts_with('|');
    let inner = line.strip_prefix('|').unwrap_or(line);
    let trailing_pipe = inner.ends_with('|') && !inner.is_empty();
    let inner = if trailing_pipe { &inner[..inner.len() - 1] } else { inner };
    if inner.is_empty() {
        return other();
    }
    let mut pairs = Vec::new();
    for seg in inner.split('|') {
        let Some((k, v)) = seg.split_once('=') else { return other() };
        if k.is_empty() {
            return other();
        }
        pairs.push((k.to_string(), v.to_string()));
    }
    if !pairs.iter().any(|(k, _)| k.eq_ignore_ascii_case("RULEKIND")) {
        return other();
    }
    RulLine::Rule { rule: Box::new(Rule::from_props(&pairs)), leading_pipe, trailing_pipe, eol: eol.to_string() }
}
