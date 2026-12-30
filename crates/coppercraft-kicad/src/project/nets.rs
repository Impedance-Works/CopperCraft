//! The nets of a board: KiCad 10 names them where they are used, and older boards number them.

use crate::util::GENERATOR;
use crate::sexpr::Node;
use coppercraft_model::pcb::{Net, NetId};
use std::collections::HashMap;

/// KiCad writes these characters of a name as a word in braces.
const ESCAPED: [(&str, &str); 15] = [
    ("slash", "/"), ("backslash", "\\"), ("lt", "<"), ("gt", ">"), ("colon", ":"), ("dblquote", "\""), ("quote", "'"), ("space", " "),
    ("bar", "|"), ("comma", ","), ("dollar", "$"), ("tab", "\t"), ("return", "\n"), ("brace", "{"), ("amp", "&"),
];

/// A KiCad name as people read it.
pub(crate) fn unescaped(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let word = ESCAPED.iter().find(|(w, _)| rest[i + 1..].strip_prefix(w).is_some_and(|r| r.starts_with('}')));
        let len = match word {
            Some((w, c)) => {
                out.push_str(c);
                w.len() + 2
            }
            None => {
                out.push('{');
                1
            }
        };
        rest = &rest[i + len..];
    }
    out + rest
}

#[derive(Default)]
pub(super) struct Nets {
    /// We wrote the board, so its "unconnected-(…)" names are pins on no net.
    own: bool,
    pub list: Vec<Net>,
    by_name: HashMap<String, NetId>,
    by_code: HashMap<String, String>,
    folded: HashMap<String, usize>,
    /// Names that had to change: nets here that differ only in capitals are one.
    pub renamed: Vec<(String, String)>,
}

impl Nets {
    /// With the table of nets a board of KiCad 9 or older starts with.
    pub fn new(root: &Node) -> Nets {
        let own = root.find("generator").and_then(|g| g.arg(0)) == Some(GENERATOR);
        let mut out = Nets { own, ..Default::default() };
        for n in root.find_all("net") {
            if let (Some(code), Some(name)) = (n.arg(0), n.arg(1)) {
                out.by_code.insert(code.into(), name.into());
                out.named(name);
            }
        }
        out
    }

    pub fn named(&mut self, name: &str) -> Option<NetId> {
        if name.is_empty() || self.own && name.starts_with("unconnected-(") {
            return None;
        }
        if let Some(id) = self.by_name.get(name) {
            return Some(*id);
        }
        let mut plain = unescaped(name);
        while let Some(n) = self.folded.get_mut(&plain.to_lowercase()) {
            *n += 1;
            let other = format!("{plain}_{n}");
            self.renamed.push((plain, other.clone()));
            plain = other;
        }
        self.folded.insert(plain.to_lowercase(), 1);
        let id = NetId(self.list.len() as u32);
        self.list.push(Net { name: plain });
        self.by_name.insert(name.into(), id);
        Some(id)
    }

    /// The net that `n`, a track, pad, via or zone, is on.
    pub fn of(&mut self, n: &Node) -> Option<NetId> {
        let Node::List(v) = n.find("net")? else { return None };
        match (v.get(1)?, v.get(2)) {
            (Node::Str(name), _) | (_, Some(Node::Str(name))) => self.named(name),
            (Node::Atom(code), _) => {
                let name = self.by_code.get(code).cloned()?;
                self.named(&name)
            }
            _ => None,
        }
    }

    /// KiCad's names of the nets in the list.
    pub fn names(&self) -> Vec<String> {
        let mut out = vec![String::new(); self.list.len()];
        self.by_name.iter().for_each(|(name, id)| out[id.0 as usize].clone_from(name));
        out
    }

    pub fn name(&self, id: NetId) -> &str {
        self.list.get(id.0 as usize).map_or("", |n| &n.name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sexpr::parse;

    #[test]
    fn a_net_is_found_by_name_or_number() {
        let root = parse(r#"(kicad_pcb (net 0 "") (net 7 "/A{slash}B") (net 8 "GND"))"#).unwrap();
        let mut nets = Nets::new(&root);
        let mut of = |t: &str| { let id = nets.of(&parse(t).unwrap()); id.map(|i| nets.name(i).to_string()) };
        assert_eq!(of("(segment (net 7))").as_deref(), Some("/A/B"));
        assert_eq!(of(r#"(pad "1" smd rect (net 8 "GND"))"#).as_deref(), Some("GND"));
        assert_eq!(of(r#"(via (net "gnd"))"#).as_deref(), Some("gnd_2"));
        assert_eq!((of("(segment (net 0))"), of("(segment (net 9))"), of("(segment)")), (None, None, None));
        assert_eq!(unescaped("{slash}{nothing}{lt"), "/{nothing}{lt");
    }
}
