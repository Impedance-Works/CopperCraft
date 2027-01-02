//! The STEP text itself: where each entity is, and its arguments, read when asked for.

/// One argument of an entity.
#[derive(Clone, Debug)]
pub enum Arg<'a> {
    Ref(u32),
    Num(f64),
    /// An enumeration value without its dots: `T`, `F`, `MILLI`.
    Word(&'a str),
    Text(&'a str),
    List(Vec<Arg<'a>>),
    /// A typed value, such as `LENGTH_MEASURE(25.4)`: its arguments.
    Typed(Vec<Arg<'a>>),
    /// `$` or `*`.
    None,
}

impl<'a> Arg<'a> {
    pub fn id(&self) -> Option<u32> {
        if let Arg::Ref(r) = self { Some(*r) } else { None }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            Arg::Num(n) => Some(*n),
            Arg::Typed(v) => v.first()?.num(),
            _ => None,
        }
    }
    pub fn list(&self) -> Option<&[Arg<'a>]> {
        if let Arg::List(v) = self { Some(v) } else { None }
    }
    pub fn ids(&self) -> Option<Vec<u32>> {
        self.list()?.iter().map(Arg::id).collect()
    }
    pub fn nums(&self) -> Option<Vec<f64>> {
        self.list()?.iter().map(Arg::num).collect()
    }
    pub fn text(&self) -> Option<&'a str> {
        if let Arg::Text(t) = self { Some(t) } else { None }
    }
    pub fn word(&self) -> Option<&'a str> {
        if let Arg::Word(w) = self { Some(w) } else { None }
    }
    pub fn yes(&self) -> Option<bool> {
        match self.word()? {
            "T" => Some(true),
            "F" => Some(false),
            _ => None,
        }
    }
}

/// An entity: one record, or several for a complex one.
pub struct Entity<'a> {
    pub records: Vec<(&'a str, Vec<Arg<'a>>)>,
}

impl<'a> Entity<'a> {
    /// The type of a plain entity; empty for a complex one.
    pub fn name(&self) -> &'a str {
        if self.records.len() == 1 { self.records[0].0 } else { "" }
    }
    pub fn args(&self) -> &[Arg<'a>] {
        if self.records.len() == 1 { &self.records[0].1 } else { &[] }
    }
    pub fn part(&self, name: &str) -> Option<&[Arg<'a>]> {
        self.records.iter().find(|r| r.0 == name).map(|r| r.1.as_slice())
    }
}

/// The entities of a file by number.
pub struct File<'a> {
    text: &'a str,
    /// Where each entity's right side starts, by its number; 0 when there is none.
    at: Vec<u32>,
    pub ids: Vec<u32>,
}

impl<'a> File<'a> {
    pub fn new(text: &'a str) -> Option<File<'a>> {
        let b = text.as_bytes();
        u32::try_from(b.len()).ok()?;
        let mut i = blank(b, 0);
        while word(text, i).0 != "DATA" {
            i = blank(b, end(b, i)?);
        }
        i = end(b, i)?;
        let (mut at, mut ids) = (vec![], vec![]);
        // The numbers index a table, so they must not be far more than the entities could be.
        let limit = (b.len() / 4).max(1 << 20);
        loop {
            i = blank(b, i);
            match b.get(i) {
                Some(b'#') => {
                    let (id, next) = number(b, i + 1)?;
                    let next = blank(b, next);
                    if b.get(next) != Some(&b'=') || id as usize > limit {
                        return None;
                    }
                    let start = blank(b, next + 1);
                    if at.len() <= id as usize {
                        at.resize(id as usize + 1, 0);
                    }
                    if at[id as usize] != 0 {
                        return None;
                    }
                    at[id as usize] = start as u32;
                    ids.push(id);
                    i = end(b, start)?;
                }
                Some(b'E') => break,
                Some(_) => i = end(b, i)?,
                None => return None,
            }
        }
        // A second data section would number its entities on its own.
        while i < b.len() {
            i = blank(b, end(b, i).unwrap_or(b.len()));
            if word(text, i).0 == "DATA" {
                return None;
            }
        }
        Some(File { text, at, ids })
    }

    fn start(&self, id: u32) -> Option<usize> {
        self.at.get(id as usize).filter(|s| **s != 0).map(|s| *s as usize)
    }

    /// An entity's right side as the file writes it, without its `;`.
    pub fn raw(&self, id: u32) -> Option<&'a str> {
        let start = self.start(id)?;
        let past = end(self.text.as_bytes(), start)?;
        self.text.get(start..past - 1)
    }

    /// The type name of a plain entity, without reading its arguments; empty for a complex one.
    pub fn name(&self, id: u32) -> &'a str {
        self.start(id).map_or("", |s| word(self.text, s).0)
    }

    pub fn get(&self, id: u32) -> Option<Entity<'a>> {
        let b = self.text.as_bytes();
        let mut i = self.start(id)?;
        let complex = b.get(i) == Some(&b'(');
        if complex {
            i = blank(b, i + 1);
        }
        let mut records = vec![];
        loop {
            let (name, next) = word(self.text, i);
            if name.is_empty() {
                return None;
            }
            let (args, next) = self.args(blank(b, next), 0)?;
            records.push((name, args));
            i = blank(b, next);
            if !complex || b.get(i) == Some(&b')') {
                return Some(Entity { records });
            }
        }
    }

    /// The arguments of a plain entity of type `name`.
    pub fn plain(&self, id: u32, name: &str) -> Option<Vec<Arg<'a>>> {
        let mut e = self.get(id)?;
        (e.name() == name).then(|| e.records.swap_remove(0).1)
    }

    /// A bracketed list starting at `i`, and where it ends.
    fn args(&self, i: usize, depth: usize) -> Option<(Vec<Arg<'a>>, usize)> {
        let b = self.text.as_bytes();
        if b.get(i) != Some(&b'(') || depth > 32 {
            return None;
        }
        let (mut out, mut i) = (vec![], blank(b, i + 1));
        if b.get(i) == Some(&b')') {
            return Some((out, i + 1));
        }
        loop {
            let (arg, next) = self.arg(i, depth)?;
            out.push(arg);
            i = blank(b, next);
            match b.get(i)? {
                b',' => i = blank(b, i + 1),
                b')' => return Some((out, i + 1)),
                _ => return None,
            }
        }
    }

    fn arg(&self, i: usize, depth: usize) -> Option<(Arg<'a>, usize)> {
        let b = self.text.as_bytes();
        Some(match b.get(i)? {
            b'#' => {
                let (n, next) = number(b, i + 1)?;
                (Arg::Ref(n), next)
            }
            b'$' | b'*' => (Arg::None, i + 1),
            b'(' => {
                let (v, next) = self.args(i, depth + 1)?;
                (Arg::List(v), next)
            }
            b'\'' => {
                let next = quoted(b, i)?;
                (Arg::Text(self.text.get(i + 1..next - 1)?), next)
            }
            b'"' => {
                let next = i + 2 + b[i + 1..].iter().position(|c| *c == b'"')?;
                (Arg::None, next)
            }
            b'.' if b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) => {
                let len = b[i + 1..].iter().position(|c| *c == b'.')?;
                (Arg::Word(self.text.get(i + 1..i + 1 + len)?), i + len + 2)
            }
            c if c.is_ascii_alphabetic() => {
                let (_, next) = word(self.text, i);
                let (v, next) = self.args(blank(b, next), depth + 1)?;
                (Arg::Typed(v), next)
            }
            _ => {
                let len = b[i..].iter().position(|c| !matches!(c, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))?;
                (Arg::Num(self.text.get(i..i + len)?.parse().ok().filter(|n: &f64| n.is_finite())?), i + len)
            }
        })
    }
}

/// The next byte at or after `i` that is not white space or a comment.
fn blank(b: &[u8], mut i: usize) -> usize {
    loop {
        match b.get(i) {
            Some(c) if c.is_ascii_whitespace() => i += 1,
            Some(b'/') if b.get(i + 1) == Some(&b'*') => {
                i = b[i + 2..].windows(2).position(|w| w == b"*/").map_or(b.len(), |k| i + 4 + k);
            }
            _ => return i,
        }
    }
}

fn number(b: &[u8], mut i: usize) -> Option<(u32, usize)> {
    let start = i;
    let mut n = 0u32;
    while let Some(c @ b'0'..=b'9') = b.get(i) {
        n = n.checked_mul(10)?.checked_add(u32::from(c - b'0'))?;
        i += 1;
    }
    (i > start).then_some((n, i))
}

fn word(t: &str, i: usize) -> (&str, usize) {
    let len = t.as_bytes().get(i..).and_then(|b| b.iter().position(|c| !(c.is_ascii_alphanumeric() || *c == b'_'))).unwrap_or(0);
    (t.get(i..i + len).unwrap_or(""), i + len)
}

/// The end of the string that starts at `i`; a doubled quote is part of it.
fn quoted(b: &[u8], mut i: usize) -> Option<usize> {
    loop {
        i += 2 + b[i + 1..].iter().position(|c| *c == b'\'')?;
        if b.get(i) != Some(&b'\'') {
            return Some(i);
        }
    }
}

/// Just past the `;` that ends the statement at `i`.
fn end(b: &[u8], mut i: usize) -> Option<usize> {
    loop {
        match b.get(i)? {
            b';' => return Some(i + 1),
            b'\'' => i = quoted(b, i)?,
            b'/' => i = blank(b, i).max(i + 1),
            _ => i += 1,
        }
    }
}
