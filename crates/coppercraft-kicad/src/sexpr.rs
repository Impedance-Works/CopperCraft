//! A tiny s-expression builder and writer in KiCad's style: tab indentation, strings quoted and
//! escaped, numbers without trailing zeros. [`Doc`] reads a file and keeps its text.

mod doc;

pub use doc::{Doc, Edits, Ref, nanometres};

/// One s-expression node.
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// A bare token such as `yes`, `F.Cu` or `12.5`.
    Atom(String),
    /// A quoted string.
    Str(String),
    List(Vec<Node>),
}

/// Start a list with its head atom: `node("at")` then `.num(1.0).num(2.0)` gives `(at 1 2)`.
pub fn node(head: &str) -> Node {
    Node::List(vec![Node::Atom(head.to_string())])
}

/// Format a number: at most six decimals (a nanometre in mm), no trailing zeros, no `-0`.
pub fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() { "0".into() } else { s.to_string() }
}

impl Node {
    fn items(&mut self) -> &mut Vec<Node> {
        match self {
            Node::List(v) => v,
            _ => panic!("not a list"),
        }
    }
    pub fn atom(mut self, s: &str) -> Node {
        self.items().push(Node::Atom(s.to_string()));
        self
    }
    pub fn str(mut self, s: &str) -> Node {
        self.items().push(Node::Str(s.to_string()));
        self
    }
    pub fn num(mut self, v: f64) -> Node {
        self.items().push(Node::Atom(fmt_num(v)));
        self
    }
    pub fn int(mut self, v: i64) -> Node {
        self.items().push(Node::Atom(v.to_string()));
        self
    }
    pub fn child(mut self, c: Node) -> Node {
        self.items().push(c);
        self
    }
    pub fn children(mut self, cs: impl IntoIterator<Item = Node>) -> Node {
        self.items().extend(cs);
        self
    }
    /// The head atom of a list.
    pub fn head(&self) -> Option<&str> {
        match self {
            Node::List(v) => match v.first() {
                Some(Node::Atom(a)) => Some(a),
                _ => None,
            },
            _ => None,
        }
    }
    /// Child lists with the given head.
    pub fn find_all<'a>(&'a self, head: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        let v: &[Node] = match self {
            Node::List(v) => v,
            _ => &[],
        };
        v.iter().filter(move |n| n.head() == Some(head))
    }
    pub fn find<'a>(&'a self, head: &'a str) -> Option<&'a Node> {
        self.find_all(head).next()
    }
    /// The text of an atom or string.
    pub fn text(&self) -> Option<&str> {
        match self {
            Node::Atom(s) | Node::Str(s) => Some(s),
            _ => None,
        }
    }
    /// The nth element after the head as text.
    pub fn arg(&self, n: usize) -> Option<&str> {
        match self {
            Node::List(v) => v.get(n + 1).and_then(Node::text),
            _ => None,
        }
    }
    /// Serialise with a trailing newline.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out.push('\n');
        out
    }
    fn write(&self, out: &mut String, depth: usize) {
        match self {
            Node::Atom(s) => out.push_str(s),
            Node::Str(s) => quote(s, out),
            Node::List(v) => {
                out.push('(');
                let lead = v.iter().take_while(|n| !matches!(n, Node::List(_))).count();
                for (i, n) in v.iter().take(lead).enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    n.write(out, depth);
                }
                // Short all-list bodies such as `(pts (xy 0 0) (xy 1 1))` stay on one line.
                let rest = &v[lead..];
                let flat = !rest.is_empty()
                    && rest.iter().all(|n| matches!(n, Node::List(c) if c.iter().all(|x| !matches!(x, Node::List(_)))))
                    && v.first().and_then(|h| h.text()) == Some("pts");
                if flat {
                    for n in rest {
                        out.push(' ');
                        n.write(out, depth);
                    }
                } else {
                    for n in rest {
                        out.push('\n');
                        for _ in 0..=depth {
                            out.push('\t');
                        }
                        n.write(out, depth + 1);
                    }
                    if !rest.is_empty() {
                        out.push('\n');
                        for _ in 0..depth {
                            out.push('\t');
                        }
                    }
                }
                out.push(')');
            }
        }
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The deepest nesting that is read. KiCad's own files stay under 20; far deeper overflows the stack.
const MAX_DEPTH: usize = 128;

/// Parse a file into nodes of their own. [`Doc`] keeps the text as well.
pub fn parse(text: &str) -> Result<Node, String> {
    Ok(Doc::parse(text)?.root().to_node())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small file can nest far deeper than the stack goes.
    #[test]
    fn deep_nesting_is_refused() {
        let nested = |n: usize| format!("{}x{}", "(a ".repeat(n), ")".repeat(n));
        assert!(parse(&nested(100)).is_ok());
        let said = parse(&nested(200_000)).unwrap_err();
        assert!(said.contains("nested more than") && said.contains("save it again in KiCad"), "{said}");
    }

    #[test]
    fn numbers_trim_zeros() {
        assert_eq!(fmt_num(1.0), "1");
        assert_eq!(fmt_num(1.27), "1.27");
        assert_eq!(fmt_num(-0.0), "0");
        assert_eq!(fmt_num(-0.0000001), "0");
        assert_eq!(fmt_num(0.1 + 0.2), "0.3");
        assert_eq!(fmt_num(2.540001), "2.540001");
        assert_eq!(fmt_num(f64::NAN), "0");
    }

    #[test]
    fn strings_are_escaped() {
        let n = node("t").str("a \"b\" \\ c\nd");
        assert_eq!(n.to_text(), "(t \"a \\\"b\\\" \\\\ c\\nd\")\n");
    }

    #[test]
    fn indentation_style() {
        let n = node("symbol").str("R").child(node("at").num(1.0).num(2.5).num(0.0)).child(
            node("effects").child(node("font").child(node("size").num(1.27).num(1.27))),
        );
        assert_eq!(
            n.to_text(),
            "(symbol \"R\"\n\t(at 1 2.5 0)\n\t(effects\n\t\t(font\n\t\t\t(size 1.27 1.27)\n\t\t)\n\t)\n)\n"
        );
    }

    #[test]
    fn pts_stay_flat() {
        let n = node("pts").child(node("xy").num(0.0).num(0.0)).child(node("xy").num(1.0).num(2.0));
        assert_eq!(n.to_text(), "(pts (xy 0 0) (xy 1 2))\n");
    }

    #[test]
    fn round_trip() {
        let n = node("a")
            .atom("yes")
            .str("he said \"hi\"\n")
            .child(node("b").num(-1.5))
            .child(node("c").child(node("d").str("")));
        let back = parse(&n.to_text()).unwrap();
        assert_eq!(back, n);
        assert_eq!(back.find("b").unwrap().arg(0), Some("-1.5"));
        assert_eq!(back.head(), Some("a"));
    }

    #[test]
    fn parse_errors() {
        assert!(parse("(a (b)").is_err());
        assert!(parse("(a))").is_err());
        assert!(parse("(a \"x)").is_err());
    }
}
