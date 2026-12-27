//! Net class patterns. KiCad reads each one both as a wildcard and as a regular expression, and a
//! net is in the class when either fits its whole name. An expression is matched by the set of
//! places it can have got to, so none takes long, and one with a part not known here is refused.

use std::collections::BTreeSet;

/// Whether `name` fits `pattern`, in which `*` is any text and `?` any one character.
fn fits(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // The last `*`, and how much of the name it has taken: only that one ever has to give.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
            }
            Some(c) if *c == '?' || *c == name[n] => (p, n) = (p + 1, n + 1),
            _ => {
                let Some((at, taken)) = star else { return false };
                star = Some((at, taken + 1));
                (p, n) = (at + 1, taken + 1);
            }
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Why an expression is not used.
#[derive(Debug, PartialEq)]
enum No {
    /// It is no expression, so KiCad has only the wildcard.
    Wrong,
    /// KiCad may read it, and this cannot.
    Unknown,
}

enum Part {
    /// One character in any of the ranges, or in none of them.
    One(Vec<(char, char)>, bool),
    Row(Vec<Part>),
    Either(Vec<Part>),
    /// Any number of times, and at least once or not.
    Many(Box<Part>, bool),
    /// The end of the name.
    End,
    /// Whatever is left of the name.
    Rest,
}

/// How deep groups go.
const DEEP: usize = 40;

const DIGIT: &[(char, char)] = &[('0', '9')];
const WORD: &[(char, char)] = &[('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')];
const SPACE: &[(char, char)] = &[('\t', '\r'), (' ', ' ')];

struct Reader<'a> {
    text: &'a [char],
    at: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Option<char> {
        self.at += 1;
        self.text.get(self.at - 1).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let is = self.text.get(self.at) == Some(&c);
        self.at += usize::from(is);
        is
    }

    /// What follows a backslash: a class of characters, or the character itself.
    fn escaped(&mut self) -> Result<Vec<(char, char)>, No> {
        Ok(match self.next().ok_or(No::Wrong)? {
            'd' => DIGIT.to_vec(),
            'w' => WORD.to_vec(),
            's' => SPACE.to_vec(),
            c if c.is_alphanumeric() => return Err(No::Unknown),
            c => vec![(c, c)],
        })
    }

    /// The characters between brackets, whose first is read.
    fn set(&mut self) -> Result<Part, No> {
        let not = self.eat('^');
        let mut out = vec![];
        loop {
            let c = self.next().ok_or(No::Wrong)?;
            let first = match c {
                ']' if !out.is_empty() => return Ok(Part::One(out, not)),
                '[' if matches!(self.text.get(self.at), Some(':' | '.' | '=')) => {
                    let rest: String = self.text[self.at..].iter().take(9).collect();
                    let (name, of): (_, &[(char, char)]) = [(":digit:]", DIGIT), (":space:]", SPACE), (":alnum:]", &[('0', '9'), ('A', 'Z'), ('a', 'z')]), (":alpha:]", &[('A', 'Z'), ('a', 'z')]), (":upper:]", &[('A', 'Z')]), (":lower:]", &[('a', 'z')])]
                        .into_iter().find(|(n, _)| rest.starts_with(n)).ok_or(No::Unknown)?;
                    self.at += name.len();
                    out.extend(of);
                    continue;
                }
                '\\' => match self.escaped()?[..] {
                    [(a, b)] if a == b => a,
                    ref many => {
                        out.extend(many);
                        continue;
                    }
                },
                c => c,
            };
            let last = match (self.text.get(self.at), self.text.get(self.at + 1)) {
                (Some('-'), Some(b)) if *b != ']' => {
                    self.at += 2;
                    if matches!(b, '\\' | '[') { return Err(No::Unknown) }
                    *b
                }
                _ => first,
            };
            if last < first {
                return Err(No::Wrong);
            }
            out.push((first, last));
        }
    }

    /// The alternatives up to the end, or to the bracket that closes a group.
    fn either(&mut self, deep: usize) -> Result<Part, No> {
        if deep > DEEP {
            return Err(No::Unknown);
        }
        let (mut all, mut row) = (vec![], vec![]);
        let start = |r: &Reader| r.at == 0 || deep == 0 && r.text[r.at - 1] == '|';
        while let Some(c) = self.text.get(self.at).copied() {
            let first = start(self);
            self.at += 1;
            let part = match c {
                ')' if deep > 0 => {
                    self.at -= 1;
                    break;
                }
                ')' => return Err(No::Wrong),
                '|' => {
                    all.push(std::mem::take(&mut row));
                    continue;
                }
                '^' if first => continue,
                '$' if deep == 0 && matches!(self.text.get(self.at), None | Some('|')) => {
                    row.push(Part::End);
                    continue;
                }
                '^' | '$' | '{' | '}' => return Err(No::Unknown),
                '*' | '+' | '?' => return Err(No::Wrong),
                '(' => {
                    if self.eat('?') && !self.eat(':') {
                        return Err(No::Unknown);
                    }
                    let inner = self.either(deep + 1)?;
                    if !self.eat(')') {
                        return Err(No::Wrong);
                    }
                    inner
                }
                '[' => self.set()?,
                '.' => Part::One(vec![], true),
                '\\' => Part::One(self.escaped()?, false),
                c => Part::One(vec![(c, c)], false),
            };
            let part = match self.text.get(self.at) {
                Some('*') => Part::Many(Box::new(part), false),
                Some('+') => Part::Many(Box::new(part), true),
                Some('?') => Part::Either(vec![part, Part::Row(vec![])]),
                _ => {
                    row.push(part);
                    continue;
                }
            };
            self.at += 1;
            // How much it would rather take makes no difference to whether the whole name fits.
            self.eat('?');
            if self.text.get(self.at) == Some(&'+') {
                return Err(No::Unknown);
            }
            row.push(part);
        }
        all.push(row);
        if deep == 0 {
            // KiCad asks for the end of the name after the last alternative only: `A|B` fits `AX`.
            let last = all.len() - 1;
            for (i, row) in all.iter_mut().enumerate().filter(|(_, r)| !matches!(r.last(), Some(Part::End))) {
                row.push(if i == last { Part::End } else { Part::Rest });
            }
        }
        Ok(Part::Either(all.into_iter().map(Part::Row).collect()))
    }
}

/// Where in `name` the part can end when it starts at any of `from`.
fn step(part: &Part, name: &[char], from: &BTreeSet<usize>) -> BTreeSet<usize> {
    match part {
        Part::One(ranges, not) => from.iter().filter(|i| name.get(**i).is_some_and(|c| ranges.iter().any(|(a, b)| a <= c && c <= b) != *not)).map(|i| i + 1).collect(),
        Part::Row(parts) => parts.iter().fold(from.clone(), |at, p| step(p, name, &at)),
        Part::Either(parts) => parts.iter().flat_map(|p| step(p, name, from)).collect(),
        Part::Many(p, once) => {
            let mut all = if *once { BTreeSet::new() } else { from.clone() };
            let mut new = from.clone();
            while !new.is_empty() {
                new = step(p, name, &new).difference(&all).copied().collect();
                all.extend(&new);
            }
            all
        }
        Part::End => from.iter().filter(|i| **i == name.len()).copied().collect(),
        Part::Rest => from.iter().next().map(|_| name.len()).into_iter().collect(),
    }
}

/// A pattern of a net class.
pub(super) struct Pattern {
    wild: Vec<char>,
    parts: Result<Part, No>,
}

impl Pattern {
    pub fn new(text: &str) -> Pattern {
        let wild: Vec<char> = text.chars().collect();
        let parts = Reader { text: &wild, at: 0 }.either(0);
        Pattern { parts, wild }
    }

    /// KiCad may find more nets with it than [`Pattern::fits`] does.
    pub fn unknown(&self) -> bool {
        matches!(self.parts, Err(No::Unknown))
    }

    pub fn fits(&self, name: &str) -> bool {
        let name: Vec<char> = name.chars().collect();
        fits(&self.wild, &name) || self.parts.as_ref().is_ok_and(|p| step(p, &name, &BTreeSet::from([0])).contains(&name.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What kicad-cli 10.0.7 puts in the class of each pattern.
    #[test]
    fn patterns_find_the_nets_that_kicad_finds() {
        let nets = ["USB_DP", "USB_DN", "usb_dp", "XUSB_DP", "USB", "/A/D0", "/A/D12", "D0", "D[0]", "A.B", "AXB", "VCC+", "VCCC", "VCC"];
        let found = |p: &str, nets: &[&'static str]| nets.iter().copied().filter(|n| Pattern::new(p).fits(n)).collect::<Vec<_>>();
        for (pattern, nets_of) in [
            ("USB_D[PN]", vec!["USB_DP", "USB_DN"]), ("USB_D.", vec!["USB_DP", "USB_DN"]), ("USB", vec!["USB"]), ("^USB", vec!["USB"]), ("USB$", vec!["USB"]),
            ("^USB_D[PN]$", vec!["USB_DP", "USB_DN"]), ("/A/D[0-9]+", vec!["/A/D0", "/A/D12"]), ("/A/D\\d+", vec!["/A/D0", "/A/D12"]), ("D[0]", vec!["D0", "D[0]"]),
            ("A.B", vec!["A.B", "AXB"]), ("A?B", vec!["A.B", "AXB"]), ("VCC+", vec!["VCC+", "VCCC", "VCC"]), ("USB_D(P|N)", vec!["USB_DP", "USB_DN"]),
            (".*_DP", vec!["USB_DP", "XUSB_DP"]), ("*_DP", vec!["USB_DP", "XUSB_DP"]), ("D[[:digit:]]", vec!["D0"]), (".*[", vec![]), ("USB_D[^P]", vec!["USB_DN"]),
            ("X?USB_DP", vec!["USB_DP", "XUSB_DP"]), ("VCC\\+", vec!["VCC+"]), ("/A/*", vec!["/A/D0", "/A/D12"]),
        ] {
            assert_eq!(found(pattern, &nets), nets_of, "{pattern}");
            assert!(!Pattern::new(pattern).unknown(), "{pattern}");
        }
        let nets = ["USB_DP", "USB_DPx", "xD0", "D0", "A", "AB", "AXB", "xAB", "A B"];
        for (pattern, nets_of) in [
            ("USB_DP|D0", vec!["USB_DP", "USB_DPx", "D0"]), ("A|AB", vec!["A", "AB", "AXB", "A B"]), ("^A|^AB", vec!["A", "AB", "AXB", "A B"]), ("A$|AB$", vec!["A", "AB"]),
            ("A.*?", vec!["A", "AB", "AXB", "A B"]), ("(A|x)B", vec!["AB"]), ("[A-Z]+", vec!["A", "AB", "AXB"]),
        ] {
            assert_eq!(found(pattern, &nets), nets_of, "{pattern}");
        }
        for odd in ["(?i)usb", "(?!USB).*", "(U)SB\\1", "VC{2}", "A++", "\\bUSB", &"(".repeat(5_000)] {
            assert!(Pattern::new(odd).unknown(), "{odd}");
        }
        // Not an expression at all, only a wildcard.
        assert!(!Pattern::new("+3.3V").unknown() && Pattern::new("+3.3V").fits("+3.3V") && !Pattern::new("+3.3V").fits("33V"));
    }

    #[test]
    fn no_pattern_takes_long() {
        let name = "a".repeat(300);
        assert!(!Pattern::new("(((a*)*)*)*b").fits(&name) && !Pattern::new(&"*a".repeat(400)).fits(&name));
    }
}
