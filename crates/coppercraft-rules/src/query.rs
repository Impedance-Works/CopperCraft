//! Altium scope expressions (`InNet('GND') and not IsVia`): parse and evaluate.
//!
//! Functions this crate does not implement parse into [`Expr::Unsupported`], evaluate to false
//! (unless [`ObjectInfo::flag`] answers them) and are listed in [`Query::warnings`], so a rule
//! with one never silently matches everything.

/// The kind of a design object, as the query language sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Track,
    Arc,
    Pad,
    Via,
    Fill,
    Polygon,
    Region,
    Text,
    Component,
    ComponentBody,
    Other,
}

impl ObjectKind {
    /// Names `ObjectKind = '...'` accepts for this kind (lower case).
    fn names(self) -> &'static [&'static str] {
        match self {
            ObjectKind::Track => &["track"],
            ObjectKind::Arc => &["arc"],
            ObjectKind::Pad => &["pad"],
            ObjectKind::Via => &["via"],
            ObjectKind::Fill => &["fill"],
            ObjectKind::Polygon => &["polygon", "poly"],
            ObjectKind::Region => &["region"],
            ObjectKind::Text => &["text", "string"],
            ObjectKind::Component => &["component"],
            ObjectKind::ComponentBody => &["componentbody", "component body"],
            ObjectKind::Other => &[],
        }
    }
}

/// What a scope expression can ask about an object. coppercraft-drc implements this for its objects.
/// Names compare case-insensitively; layer names also ignore spaces (`Top Layer` = `TopLayer`).
pub trait ObjectInfo {
    fn kind(&self) -> ObjectKind;
    /// The object's kind by name when [`ObjectKind`] has no variant for it, such as a schematic
    /// `Net Label`; `ObjectKind = '...'` also matches it, ignoring case and spaces.
    fn kind_name(&self) -> Option<&str> {
        None
    }
    fn net(&self) -> Option<&str> {
        None
    }
    fn net_classes(&self) -> &[String] {
        &[]
    }
    /// Designator of the owning component.
    fn component(&self) -> Option<&str> {
        None
    }
    fn component_classes(&self) -> &[String] {
        &[]
    }
    /// On a panel, the name [`ObjectInfo::net`] has on the board this copy is of: a scope means it too.
    fn net_on_board(&self) -> Option<&str> {
        None
    }
    /// The same for [`ObjectInfo::component`].
    fn component_on_board(&self) -> Option<&str> {
        None
    }
    /// Altium layer name (`Top Layer`, `MultiLayer`, `Mid-Layer 1`, ...).
    fn layer(&self) -> Option<&str> {
        None
    }
    /// Footprint name of the owning component.
    fn footprint(&self) -> Option<&str> {
        None
    }
    /// Name of the polygon this object belongs to (pours and their pieces).
    fn polygon(&self) -> Option<&str> {
        None
    }
    fn diff_pair(&self) -> Option<&str> {
        None
    }
    fn diff_pair_classes(&self) -> &[String] {
        &[]
    }
    fn pad_classes(&self) -> &[String] {
        &[]
    }
    fn rooms(&self) -> &[String] {
        &[]
    }
    /// Object name (pad designator, text, polygon name).
    fn name(&self) -> Option<&str> {
        None
    }
    /// For pads and vias: true when there is a drilled hole.
    fn has_hole(&self) -> bool {
        matches!(self.kind(), ObjectKind::Via)
    }
    fn is_keepout(&self) -> bool {
        false
    }
    /// The polygon classes of a polygon pour.
    fn polygon_classes(&self) -> &[String] {
        &[]
    }
    /// Whether a via goes from the top copper layer to the bottom one, not blind or buried.
    fn is_through(&self) -> bool {
        false
    }
    /// A numeric property for comparisons (`HoleDiameter > 10mil`), lengths in nanometres.
    fn number(&self, _property: &str) -> Option<f64> {
        None
    }
    /// A text property for comparisons not covered by the methods above.
    fn text(&self, _property: &str) -> Option<String> {
        None
    }
    /// Answer for a zero-argument function this crate does not implement (`IsBGA`, `IsLCC`):
    /// `None` (the default) makes it false.
    fn flag(&self, _function: &str) -> Option<bool> {
        None
    }
    /// Whether this object cannot answer `e`, one function or comparison: what it says then is a
    /// guess (see [`Query::known`]).
    fn unknown(&self, _e: &Expr) -> bool {
        false
    }
}

/// Built-in functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    All,
    InNet,
    InNetClass,
    InComponent,
    InComponentClass,
    OnLayer,
    IsPad,
    IsVia,
    IsTrack,
    IsArc,
    IsFill,
    IsText,
    IsPolygon,
    IsRegion,
    IsComponent,
    IsComponentBody,
    IsSmdPad,
    IsThruPad,
    IsComponentPad,
    IsThruVia,
    IsKeepout,
    InPolygon,
    InNamedPolygon,
    HasFootprint,
    InDifferentialPair,
    InDifferentialPairClass,
    InAnyDifferentialPair,
    InPadClass,
    InPolygonClass,
    InRoom,
    InAnyNet,
    InAnyComponent,
    OnTopLayer,
    OnBottomLayer,
    OnMultiLayer,
    OnSignal,
    OnMid,
    OnOutside,
}

impl Func {
    fn lookup(name: &str) -> Option<Func> {
        Some(match name.to_ascii_lowercase().as_str() {
            "all" => Func::All,
            "innet" | "net" => Func::InNet,
            "innetclass" | "netclass" => Func::InNetClass,
            "incomponent" | "component" => Func::InComponent,
            "incomponentclass" | "componentclass" => Func::InComponentClass,
            "onlayer" | "layer" => Func::OnLayer,
            "ispad" | "pad" => Func::IsPad,
            "isvia" | "via" => Func::IsVia,
            "istrack" | "iswire" | "track" => Func::IsTrack,
            "isarc" | "arc" => Func::IsArc,
            "isfill" | "fill" => Func::IsFill,
            "istext" | "text" => Func::IsText,
            "ispolygon" | "ispoly" | "polygon" => Func::IsPolygon,
            "isregion" | "region" => Func::IsRegion,
            "iscomponent" => Func::IsComponent,
            "iscomponentbody" => Func::IsComponentBody,
            "issmdpad" | "issmtpad" | "issmtpin" => Func::IsSmdPad,
            "isthrupad" | "isthrupin" | "isthroughpad" | "isthruholepad" => Func::IsThruPad,
            "iscomponentpad" => Func::IsComponentPad,
            "isthruvia" => Func::IsThruVia,
            "iskeepout" => Func::IsKeepout,
            "inpolygon" | "inpoly" | "inanypolygon" => Func::InPolygon,
            "innamedpolygon" | "polygonname" => Func::InNamedPolygon,
            "hasfootprint" | "footprint" => Func::HasFootprint,
            "indifferentialpair" | "differentialpair" => Func::InDifferentialPair,
            "indifferentialpairclass" | "differentialpairclass" => Func::InDifferentialPairClass,
            "inanydifferentialpair" => Func::InAnyDifferentialPair,
            "inpadclass" | "padclass" => Func::InPadClass,
            "inpolygonclass" => Func::InPolygonClass,
            "inroom" | "room" => Func::InRoom,
            "inanynet" => Func::InAnyNet,
            "inanycomponent" => Func::InAnyComponent,
            "ontoplayer" => Func::OnTopLayer,
            "onbottomlayer" => Func::OnBottomLayer,
            "onmultilayer" => Func::OnMultiLayer,
            "onsignal" | "onsignallayer" => Func::OnSignal,
            "onmid" | "onmidlayer" => Func::OnMid,
            "onoutside" => Func::OnOutside,
            _ => return None,
        })
    }

    /// Functions whose single argument is optional (InDifferentialPair alone means any pair).
    fn optional_arg(self) -> bool {
        matches!(self, Func::InDifferentialPair | Func::InPolygon)
    }

    fn takes_arg(self) -> bool {
        matches!(
            self,
            Func::InNet
                | Func::InNetClass
                | Func::InComponent
                | Func::InComponentClass
                | Func::OnLayer
                | Func::InNamedPolygon
                | Func::HasFootprint
                | Func::InDifferentialPair
                | Func::InDifferentialPairClass
                | Func::InPadClass
                | Func::InPolygonClass
                | Func::InRoom
                | Func::InPolygon
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Like,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Str(String),
    /// A number; with a length unit it is converted to nanometres.
    Num(f64),
}

/// A parsed scope expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Const(bool),
    Call(Func, Vec<String>),
    /// `Property op literal`, e.g. `Net = 'GND'`, `ObjectKind = 'Pad'`, `HoleDiameter > 10mil`.
    Cmp(String, CmpOp, Literal),
    Unsupported(String),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Xor(Box<Expr>, Box<Expr>),
}

impl Expr {
    /// Calls `f` on this expression and on every one inside it.
    pub fn each(&self, f: &mut dyn FnMut(&Expr)) {
        f(self);
        match self {
            Expr::Not(a) => a.each(f),
            Expr::And(a, b) | Expr::Or(a, b) | Expr::Xor(a, b) => {
                a.each(f);
                b.each(f);
            }
            _ => {}
        }
    }
}

/// The properties a comparison with a text value answers from [`ObjectInfo`]'s own methods
/// (`Net = 'GND'`), in lower case. Any other property is left to [`ObjectInfo::text`].
pub const TEXT_PROPERTIES: [&str; 13] = ["objectkind", "net", "netclass", "component", "designator", "componentclass", "layer", "footprint", "polygon", "polygonname", "differentialpair", "padclass", "name"];

/// A compiled query plus the warnings parsing produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub expr: Expr,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub pos: usize,
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "query error at {}: {}", self.pos, self.message)
    }
}

impl std::error::Error for ParseError {}

impl Query {
    /// Parse strictly. An empty expression means `All`.
    pub fn parse(src: &str) -> Result<Query, ParseError> {
        let toks = lex(src)?;
        let mut p = Parser { toks, i: 0, warnings: Vec::new() };
        if p.toks.is_empty() {
            return Ok(Query { expr: Expr::Const(true), warnings: Vec::new() });
        }
        let expr = p.or()?;
        if let Some((pos, t)) = p.toks.get(p.i) {
            return Err(ParseError { pos: *pos, message: format!("unexpected {t:?}") });
        }
        Ok(Query { expr, warnings: p.warnings })
    }

    /// Parse, turning a syntax error into an `Unsupported` query that matches nothing.
    pub fn parse_lenient(src: &str) -> Query {
        Query::parse(src).unwrap_or_else(|e| Query { expr: Expr::Unsupported(src.to_string()), warnings: vec![format!("{e} in {src:?}")] })
    }

    pub fn matches(&self, obj: &dyn ObjectInfo) -> bool {
        eval(&self.expr, obj)
    }

    /// Whether the query matches, or None when that hangs on something `obj` cannot answer.
    pub fn known(&self, obj: &dyn ObjectInfo) -> Option<bool> {
        known(&self.expr, obj)
    }

    /// True when the expression is exactly `All` (or empty).
    pub fn is_all(&self) -> bool {
        matches!(self.expr, Expr::Const(true) | Expr::Call(Func::All, _))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(f64),
    LParen,
    RParen,
    Comma,
    Op(CmpOp),
    And,
    Or,
    Not,
    Xor,
}

fn lex(src: &str) -> Result<Vec<(usize, Tok)>, ParseError> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    let err = |pos: usize, m: &str| ParseError { pos, message: m.to_string() };
    while i < b.len() {
        let c = b[i];
        let start = i;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let tok = match c {
            '(' => {
                i += 1;
                Tok::LParen
            }
            ')' => {
                i += 1;
                Tok::RParen
            }
            ',' => {
                i += 1;
                Tok::Comma
            }
            '\'' | '"' => {
                let q = c;
                i += 1;
                let mut s = String::new();
                loop {
                    match b.get(i) {
                        None => return Err(err(start, "unterminated string")),
                        Some(&ch) if ch == q => {
                            if b.get(i + 1) == Some(&q) {
                                s.push(q);
                                i += 2;
                            } else {
                                i += 1;
                                break;
                            }
                        }
                        Some(&ch) => {
                            s.push(ch);
                            i += 1;
                        }
                    }
                }
                Tok::Str(s)
            }
            '=' => {
                i += if b.get(i + 1) == Some(&'=') { 2 } else { 1 };
                Tok::Op(CmpOp::Eq)
            }
            '<' => match b.get(i + 1) {
                Some('>') => {
                    i += 2;
                    Tok::Op(CmpOp::Ne)
                }
                Some('=') => {
                    i += 2;
                    Tok::Op(CmpOp::Le)
                }
                _ => {
                    i += 1;
                    Tok::Op(CmpOp::Lt)
                }
            },
            '>' => {
                if b.get(i + 1) == Some(&'=') {
                    i += 2;
                    Tok::Op(CmpOp::Ge)
                } else {
                    i += 1;
                    Tok::Op(CmpOp::Gt)
                }
            }
            '!' => {
                if b.get(i + 1) == Some(&'=') {
                    i += 2;
                    Tok::Op(CmpOp::Ne)
                } else {
                    i += 1;
                    Tok::Not
                }
            }
            '&' if b.get(i + 1) == Some(&'&') => {
                i += 2;
                Tok::And
            }
            '|' if b.get(i + 1) == Some(&'|') => {
                i += 2;
                Tok::Or
            }
            c if c.is_ascii_digit() || c == '.' || (c == '-' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit() || *d == '.')) => {
                i += 1;
                while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                    i += 1;
                }
                let num: String = b[start..i].iter().collect();
                let ustart = i;
                while i < b.len() && b[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let unit: String = b[ustart..i].iter().collect();
                let v: f64 = num.parse().map_err(|_| err(start, "bad number"))?;
                if unit.is_empty() {
                    Tok::Num(v)
                } else {
                    let nm = crate::units::parse_length(&format!("{num}{unit}")).ok_or_else(|| err(start, "bad unit"))?;
                    Tok::Num(nm as f64)
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                    i += 1;
                }
                let w: String = b[start..i].iter().collect();
                match w.to_ascii_lowercase().as_str() {
                    "and" => Tok::And,
                    "or" => Tok::Or,
                    "not" => Tok::Not,
                    "xor" => Tok::Xor,
                    "like" => Tok::Op(CmpOp::Like),
                    _ => Tok::Ident(w),
                }
            }
            _ => return Err(err(start, &format!("unexpected character {c:?}"))),
        };
        out.push((start, tok));
    }
    Ok(out)
}

/// The patterns in a query (`Net Like '3V3*'`) that match the net name `old` but not `new`.
pub fn patterns_lost(src: &str, old: &str, new: &str) -> Vec<String> {
    lex(src).unwrap_or_default().windows(3).filter_map(|w| match w {
        [(_, Tok::Ident(p)), (_, Tok::Op(CmpOp::Like)), (_, Tok::Str(pat) | Tok::Ident(pat))] if p.eq_ignore_ascii_case("net") => Some(pat),
        _ => None,
    }).filter(|pat| like(old, pat) && !like(new, pat)).cloned().collect()
}

/// Where a query names the `target` (`InNet('GND')`, `Net = 'GND'`): the characters of the name
/// with its quotes, and the name. Empty for a query that does not read.
fn named_refs(src: &str, target: Func) -> Vec<(std::ops::Range<usize>, String)> {
    let toks = lex(src).unwrap_or_default();
    let is = |t: &Tok| matches!(t, Tok::Ident(f) if Func::lookup(f) == Some(target));
    toks.windows(4).filter_map(|w| match w {
        [(_, f), (_, Tok::LParen), (at, Tok::Str(n) | Tok::Ident(n)), (end, Tok::RParen)] if is(f) => Some((*at, *end, n)),
        _ => None,
    }).chain(toks.iter().enumerate().skip(2).filter_map(|(i, (at, t))| match (&toks[i - 2].1, &toks[i - 1].1, t) {
        (p, Tok::Op(CmpOp::Eq | CmpOp::Ne), Tok::Str(n) | Tok::Ident(n)) if is(p) => Some((*at, toks.get(i + 1).map_or(usize::MAX, |t| t.0), n)),
        _ => None,
    })).map(|(at, end, n)| {
        let text: Vec<char> = src.chars().take(end).skip(at).collect();
        let len = text.iter().rposition(|c| !c.is_whitespace()).map_or(0, |k| k + 1);
        (at..at + len, n.clone())
    }).collect()
}

/// Where a query names a net (`InNet('GND')`, `Net = 'GND'`).
fn net_refs(src: &str) -> Vec<(std::ops::Range<usize>, String)> {
    named_refs(src, Func::InNet)
}

/// The nets a query names (`InNet('GND')`, `Net = 'GND'`), not its wildcards.
pub fn nets_named(src: &str) -> Vec<String> {
    net_refs(src).into_iter().map(|(_, n)| n.trim().to_string()).collect()
}

/// Whether a query names this net, compared as the query itself would.
pub fn names_net(src: &str, net: &str) -> bool {
    net_refs(src).iter().any(|(_, n)| eq_ci(n, net))
}

fn rename_refs(src: &str, target: Func, to: impl Fn(&str) -> Option<String>) -> Option<String> {
    let mut refs: Vec<_> = named_refs(src, target).into_iter().filter_map(|(at, n)| Some((at, to(n.trim())?))).collect();
    refs.sort_by_key(|(at, _)| at.start);
    let mut text: Vec<char> = src.chars().collect();
    for (at, new) in refs.iter().rev() {
        let q = if text[at.start] == '"' { '"' } else { '\'' };
        let quoted = format!("{q}{}{q}", new.replace(q, &format!("{q}{q}")));
        text.splice(at.clone(), quoted.chars());
    }
    (!refs.is_empty()).then(|| text.into_iter().collect())
}

/// The query with the nets it names renamed, all at once, so two may swap; `to` gives a net's new
/// name. None when nothing changes. Wildcards (`Net Like 'V*'`) and the rest of the text stay.
pub fn rename_nets(src: &str, to: impl Fn(&str) -> Option<String>) -> Option<String> {
    rename_refs(src, Func::InNet, to)
}

/// The query with the net class `old` renamed to `new` where `InNetClass` or `NetClass =` names it,
/// compared as the query does. Other text and classes stay. None when nothing changes.
pub fn rename_net_class(src: &str, old: &str, new: &str) -> Option<String> {
    rename_refs(src, Func::InNetClass, |n| eq_ci(n, old).then(|| new.to_string()))
}

/// The query with the component class `old` renamed to `new` where `InComponentClass` or
/// `ComponentClass =` names it, compared as the query does. None when nothing changes.
pub fn rename_component_class(src: &str, old: &str, new: &str) -> Option<String> {
    rename_refs(src, Func::InComponentClass, |n| eq_ci(n, old).then(|| new.to_string()))
}

struct Parser {
    toks: Vec<(usize, Tok)>,
    i: usize,
    warnings: Vec<String>,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|(_, t)| t)
    }

    fn pos(&self) -> usize {
        self.toks.get(self.i).map_or_else(|| self.toks.last().map_or(0, |(p, _)| *p), |(p, _)| *p)
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn fail<T>(&self, m: &str) -> Result<T, ParseError> {
        Err(ParseError { pos: self.pos(), message: m.to_string() })
    }

    fn or(&mut self) -> Result<Expr, ParseError> {
        let mut l = self.xor()?;
        while self.eat(&Tok::Or) {
            l = Expr::Or(Box::new(l), Box::new(self.xor()?));
        }
        Ok(l)
    }

    fn xor(&mut self) -> Result<Expr, ParseError> {
        let mut l = self.and()?;
        while self.eat(&Tok::Xor) {
            l = Expr::Xor(Box::new(l), Box::new(self.and()?));
        }
        Ok(l)
    }

    fn and(&mut self) -> Result<Expr, ParseError> {
        let mut l = self.unary()?;
        while self.eat(&Tok::And) {
            l = Expr::And(Box::new(l), Box::new(self.unary()?));
        }
        Ok(l)
    }

    fn unary(&mut self) -> Result<Expr, ParseError> {
        if self.eat(&Tok::Not) {
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn literal(&mut self) -> Result<Literal, ParseError> {
        match self.peek().cloned() {
            Some(Tok::Str(s)) => {
                self.i += 1;
                Ok(Literal::Str(s))
            }
            Some(Tok::Num(n)) => {
                self.i += 1;
                Ok(Literal::Num(n))
            }
            Some(Tok::Ident(s)) => {
                self.i += 1;
                Ok(Literal::Str(s))
            }
            _ => self.fail("expected a value"),
        }
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        match self.peek().cloned() {
            Some(Tok::LParen) => {
                self.i += 1;
                let e = self.or()?;
                if !self.eat(&Tok::RParen) {
                    return self.fail("expected ')'");
                }
                Ok(e)
            }
            Some(Tok::Ident(name)) => {
                self.i += 1;
                let mut args = Vec::new();
                let mut called = false;
                if self.eat(&Tok::LParen) {
                    called = true;
                    if !self.eat(&Tok::RParen) {
                        loop {
                            args.push(match self.literal()? {
                                Literal::Str(s) => s,
                                Literal::Num(n) => n.to_string(),
                            });
                            if self.eat(&Tok::RParen) {
                                break;
                            }
                            if !self.eat(&Tok::Comma) {
                                return self.fail("expected ',' or ')'");
                            }
                        }
                    }
                }
                if let Some(Tok::Op(op)) = self.peek().cloned() {
                    if called {
                        // `Func(args) = value`: not modelled.
                        self.i += 1;
                        self.literal()?;
                        self.warnings.push(format!("unsupported comparison on {name}()"));
                        return Ok(Expr::Unsupported(name));
                    }
                    self.i += 1;
                    let lit = self.literal()?;
                    return Ok(Expr::Cmp(name, op, lit));
                }
                if name.eq_ignore_ascii_case("true") && !called {
                    return Ok(Expr::Const(true));
                }
                if name.eq_ignore_ascii_case("false") && !called {
                    return Ok(Expr::Const(false));
                }
                match Func::lookup(&name) {
                    Some(f) if f.takes_arg() && args.len() == 1 => Ok(Expr::Call(f, args)),
                    Some(f) if f.takes_arg() && args.is_empty() && f.optional_arg() => Ok(Expr::Call(f, args)),
                    Some(f) if !f.takes_arg() && args.is_empty() => Ok(Expr::Call(f, args)),
                    Some(_) => {
                        self.warnings.push(format!("{name}: wrong number of arguments ({})", args.len()));
                        Ok(Expr::Unsupported(name))
                    }
                    None => {
                        self.warnings.push(format!("unsupported query function {name}"));
                        Ok(Expr::Unsupported(name))
                    }
                }
            }
            Some(Tok::Str(_) | Tok::Num(_)) => self.fail("unexpected value"),
            _ => self.fail("expected an expression"),
        }
    }
}

fn eq_ci(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Layer names compare without spaces, dashes or case: `Top Layer` = `TopLayer`. A silkscreen layer
/// goes by its old name too: `Top Silkscreen` = `Top Overlay`.
fn layer_key(s: &str) -> String {
    let key: String = s.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '_').flat_map(char::to_lowercase).collect();
    match key.as_str() {
        "topsilkscreen" => "topoverlay".into(),
        "bottomsilkscreen" => "bottomoverlay".into(),
        _ => key,
    }
}

fn layer_eq(a: &str, b: &str) -> bool {
    layer_key(a) == layer_key(b)
}

fn any_ci(list: &[String], s: &str) -> bool {
    list.iter().any(|x| eq_ci(x, s))
}

fn eval(e: &Expr, o: &dyn ObjectInfo) -> bool {
    match e {
        Expr::Const(b) => *b,
        Expr::Unsupported(name) => o.flag(name).unwrap_or(false),
        Expr::Not(a) => !eval(a, o),
        Expr::And(a, b) => eval(a, o) && eval(b, o),
        Expr::Or(a, b) => eval(a, o) || eval(b, o),
        Expr::Xor(a, b) => eval(a, o) != eval(b, o),
        Expr::Call(f, args) => call(*f, args.first().map(String::as_str), o),
        Expr::Cmp(prop, op, lit) => compare(prop, *op, lit, o),
    }
}

/// [`eval`], with None for what the object cannot answer.
fn known(e: &Expr, o: &dyn ObjectInfo) -> Option<bool> {
    match e {
        Expr::Unsupported(name) => o.flag(name),
        Expr::Not(a) => known(a, o).map(|v| !v),
        // One side can settle `and` and `or` whatever the other is.
        Expr::And(a, b) | Expr::Or(a, b) => {
            let settles = matches!(e, Expr::Or(..));
            match (known(a, o), known(b, o)) {
                (Some(x), _) | (_, Some(x)) if x == settles => Some(x),
                (Some(_), Some(_)) => Some(!settles),
                _ => None,
            }
        }
        Expr::Xor(a, b) => Some(known(a, o)? != known(b, o)?),
        _ => (!o.unknown(e)).then(|| eval(e, o)),
    }
}

fn call(f: Func, arg: Option<&str>, o: &dyn ObjectInfo) -> bool {
    let a = arg.unwrap_or("");
    let k = o.kind();
    match f {
        Func::All => true,
        Func::InNet => o.net().into_iter().chain(o.net_on_board()).any(|n| eq_ci(n, a)),
        Func::InNetClass => any_ci(o.net_classes(), a) || (eq_ci(a, "All Nets") && o.net().is_some()),
        Func::InComponent => o.component().into_iter().chain(o.component_on_board()).any(|c| eq_ci(c, a)),
        Func::InComponentClass => any_ci(o.component_classes(), a) || (eq_ci(a, "All Components") && o.component().is_some()),
        Func::OnLayer => o.layer().is_some_and(|l| layer_eq(l, a)),
        Func::IsPad => k == ObjectKind::Pad,
        Func::IsVia => k == ObjectKind::Via,
        Func::IsTrack => k == ObjectKind::Track,
        Func::IsArc => k == ObjectKind::Arc,
        Func::IsFill => k == ObjectKind::Fill,
        Func::IsText => k == ObjectKind::Text,
        Func::IsPolygon => k == ObjectKind::Polygon,
        Func::IsRegion => k == ObjectKind::Region,
        Func::IsComponent => k == ObjectKind::Component,
        Func::IsComponentBody => k == ObjectKind::ComponentBody,
        Func::IsSmdPad => k == ObjectKind::Pad && !o.has_hole(),
        Func::IsThruPad => k == ObjectKind::Pad && o.has_hole(),
        Func::IsComponentPad => k == ObjectKind::Pad && o.component().is_some(),
        Func::IsThruVia => k == ObjectKind::Via && o.is_through(),
        Func::IsKeepout => o.is_keepout(),
        Func::InPolygon => match arg {
            None => o.polygon().is_some(),
            Some(n) => o.polygon().is_some_and(|p| eq_ci(p, n)),
        },
        Func::InNamedPolygon => o.polygon().is_some_and(|p| eq_ci(p, a)),
        Func::HasFootprint => o.footprint().is_some_and(|p| eq_ci(p, a)),
        Func::InDifferentialPair => match arg {
            None => o.diff_pair().is_some(),
            Some(n) => o.diff_pair().is_some_and(|p| eq_ci(p, n)),
        },
        Func::InDifferentialPairClass => any_ci(o.diff_pair_classes(), a),
        Func::InAnyDifferentialPair => o.diff_pair().is_some(),
        Func::InPadClass => any_ci(o.pad_classes(), a),
        Func::InPolygonClass => any_ci(o.polygon_classes(), a),
        Func::InRoom => any_ci(o.rooms(), a),
        Func::InAnyNet => o.net().is_some(),
        Func::InAnyComponent => o.component().is_some(),
        Func::OnTopLayer => o.layer().is_some_and(|l| layer_eq(l, "Top Layer")),
        Func::OnBottomLayer => o.layer().is_some_and(|l| layer_eq(l, "Bottom Layer")),
        Func::OnMultiLayer => o.layer().is_some_and(|l| layer_eq(l, "MultiLayer")),
        Func::OnSignal => on_mid(o) || on_outside(o),
        Func::OnMid => on_mid(o),
        Func::OnOutside => on_outside(o),
    }
}

fn on_mid(o: &dyn ObjectInfo) -> bool {
    o.layer().is_some_and(|l| layer_key(l).starts_with("midlayer"))
}

fn on_outside(o: &dyn ObjectInfo) -> bool {
    o.layer().is_some_and(|l| layer_eq(l, "Top Layer") || layer_eq(l, "Bottom Layer"))
}

/// `*` and `?` wildcards, case-insensitive.
fn like(text: &str, pat: &str) -> bool {
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let p: Vec<char> = pat.to_lowercase().chars().collect();
    let (mut ti, mut pi, mut star, mut mark) = (0, 0, None, 0);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn compare(prop: &str, op: CmpOp, lit: &Literal, o: &dyn ObjectInfo) -> bool {
    let key = prop.to_ascii_lowercase();
    if let Literal::Num(n) = lit {
        let Some(v) = o.number(prop) else { return false };
        return match op {
            CmpOp::Eq => v == *n,
            CmpOp::Ne => v != *n,
            CmpOp::Lt => v < *n,
            CmpOp::Le => v <= *n,
            CmpOp::Gt => v > *n,
            CmpOp::Ge => v >= *n,
            CmpOp::Like => false,
        };
    }
    let Literal::Str(s) = lit else { return false };
    let cmp_str = |v: &str| -> bool {
        match op {
            CmpOp::Eq => eq_ci(v, s),
            CmpOp::Ne => !eq_ci(v, s),
            CmpOp::Like => like(v, s),
            CmpOp::Lt => v.to_lowercase() < s.to_lowercase(),
            CmpOp::Le => v.to_lowercase() <= s.to_lowercase(),
            CmpOp::Gt => v.to_lowercase() > s.to_lowercase(),
            CmpOp::Ge => v.to_lowercase() >= s.to_lowercase(),
        }
    };
    let list = |l: &[String], extra: Option<&str>| match op {
        CmpOp::Ne => !any_ci(l, s) && !extra.is_some_and(|v| eq_ci(v, s)),
        _ => l.iter().any(|v| cmp_str(v)) || extra.is_some_and(cmp_str),
    };
    // A panel copy's own name or its board's.
    let either = |own: Option<&str>, board: Option<&str>| match op {
        CmpOp::Ne => own.is_some_and(cmp_str) && board.is_none_or(cmp_str),
        _ => own.into_iter().chain(board).any(cmp_str),
    };
    match key.as_str() {
        "objectkind" => {
            let names: Vec<&str> = o.kind().names().iter().copied().chain(o.kind_name()).collect();
            match op {
                CmpOp::Eq => names.iter().any(|n| layer_eq(n, s)),
                CmpOp::Ne => !names.iter().any(|n| layer_eq(n, s)),
                _ => names.iter().any(|n| cmp_str(n)),
            }
        }
        "net" => either(o.net(), o.net_on_board()),
        "netclass" => list(o.net_classes(), o.net().is_some().then_some("All Nets")),
        "component" | "designator" => either(o.component(), o.component_on_board()),
        "componentclass" => list(o.component_classes(), o.component().is_some().then_some("All Components")),
        "layer" => match op {
            CmpOp::Eq => o.layer().is_some_and(|l| layer_eq(l, s)),
            CmpOp::Ne => !o.layer().is_some_and(|l| layer_eq(l, s)),
            _ => o.layer().is_some_and(cmp_str),
        },
        "footprint" => o.footprint().is_some_and(cmp_str),
        "polygon" | "polygonname" => o.polygon().is_some_and(cmp_str),
        "differentialpair" => o.diff_pair().is_some_and(cmp_str),
        "padclass" => list(o.pad_classes(), None),
        // Altium calls pad 1 of U1 `U1-1` here; plain `1` is taken too.
        "name" => o.name().is_some_and(|n| {
            let mut parts = o.component().into_iter().chain(o.component_on_board()).filter(|_| o.kind() == ObjectKind::Pad);
            match parts.find(|c| s.get(..c.len()).is_some_and(|p| eq_ci(p, c)) && s[c.len()..].starts_with('-')) {
                Some(c) => cmp_str(&format!("{c}-{n}")),
                None => cmp_str(n),
            }
        }),
        // A property added above goes in [`TEXT_PROPERTIES`] too.
        _ => o.text(prop).is_some_and(|v| cmp_str(&v)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_listed_text_properties_are_the_ones_compared_without_asking_for_text() {
        struct Asked(std::cell::Cell<bool>);
        impl ObjectInfo for Asked {
            fn kind(&self) -> ObjectKind {
                ObjectKind::Pad
            }
            fn text(&self, _: &str) -> Option<String> {
                self.0.set(true);
                None
            }
        }
        for prop in TEXT_PROPERTIES.iter().copied().chain(["Colour"]) {
            let o = Asked(Default::default());
            Query::parse(&format!("{prop} = 'x'")).unwrap().matches(&o);
            assert_eq!(o.0.get(), prop == "Colour", "{prop}");
        }
        let mut seen = vec![];
        Query::parse("not (IsVia and Foo) or Net = 'A'").unwrap().expr.each(&mut |e| seen.push(matches!(e, Expr::Unsupported(_) | Expr::Cmp(..))));
        assert_eq!(seen.iter().filter(|s| **s).count(), 2);
    }

    #[test]
    fn a_silkscreen_layer_goes_by_its_old_and_its_new_name() {
        struct Track(&'static str);
        impl ObjectInfo for Track {
            fn kind(&self) -> ObjectKind {
                ObjectKind::Track
            }
            fn layer(&self) -> Option<&str> {
                Some(self.0)
            }
        }
        let m = |q: &str, on: &'static str| Query::parse(q).unwrap().matches(&Track(on));
        for on in ["Top Overlay", "Top Silkscreen", "TopOverlay"] {
            for q in ["OnLayer('Top Overlay')", "OnLayer('Top Silkscreen')", "OnLayer('topsilkscreen')", "Layer = 'Top Overlay'", "Layer = 'Top Silkscreen'", "Layer <> 'Bottom Silkscreen'"] {
                assert!(m(q, on), "{q} on {on}");
            }
            for q in ["OnLayer('Bottom Silkscreen')", "Layer = 'Bottom Overlay'", "Layer <> 'Top Silkscreen'", "Layer <> 'Top Overlay'"] {
                assert!(!m(q, on), "{q} on {on}");
            }
        }
    }

    #[test]
    fn pads_of_parts_and_their_part_and_pad_names() {
        struct Pad(Option<&'static str>);
        impl ObjectInfo for Pad {
            fn kind(&self) -> ObjectKind {
                ObjectKind::Pad
            }
            fn component(&self) -> Option<&str> {
                self.0
            }
            fn name(&self) -> Option<&str> {
                Some("H14")
            }
        }
        let is = |q: &str, o: &Pad| Query::parse(q).unwrap().matches(o);
        let (of_part, free) = (Pad(Some("IC8")), Pad(None));
        assert!(is("IsComponentPad", &of_part) && !is("IsComponentPad", &free));
        assert!(is("ComponentClass = 'All Components'", &of_part) && !is("ComponentClass = 'All Components'", &free));
        assert!(!is("ComponentClass <> 'all components'", &of_part));
        assert!(is("Name = 'IC8-H14'", &of_part) && is("Name = 'H14'", &of_part) && is("Name = 'H14'", &free));
        assert!(!is("Name = 'IC8-H1'", &of_part) && !is("Name = 'IC80-H14'", &of_part) && !is("Name = 'IC8-H14'", &free));
    }

    #[test]
    fn wildcards() {
        assert!(like("GND_A", "gnd*"));
        assert!(like("U12", "U?2"));
        assert!(!like("VCC", "GND*"));
        assert!(like("abc", "*"));
    }

    #[test]
    fn net_class_names_in_a_query_are_renamed_exactly() {
        let q = "InNetClass('Power') and OnLayer('Top Layer') or NetClass = 'power' and InComponentClass('Power') and InNet('Power') and Name = 'InNetClass(''Power'')' and InNetClass('Power 2') and innetclass( \"Power\" )";
        let want = "InNetClass('Supplies') and OnLayer('Top Layer') or NetClass = 'Supplies' and InComponentClass('Power') and InNet('Power') and Name = 'InNetClass(''Power'')' and InNetClass('Power 2') and innetclass( \"Supplies\" )";
        assert_eq!(rename_net_class(q, "Power", "Supplies").as_deref(), Some(want));
        assert_eq!(rename_net_class("InComponentClass('Power') and Name = 'Power'", "Power", "Supplies"), None);
        assert_eq!(rename_net_class("InNetClass('Q')", "Q", "Q'1").as_deref(), Some("InNetClass('Q''1')"));
    }

    #[test]
    fn nets_in_a_query_are_renamed_all_at_once() {
        let to = |n: &str| match n.to_ascii_uppercase().as_str() {
            "A" => Some("B".to_string()),
            "B" => Some("A".to_string()),
            "Q" => Some("Q'1".to_string()),
            _ => None,
        };
        for (q, want) in [
            ("InNet('A') or InNet('B')", Some("InNet('B') or InNet('A')")),
            ("innet( \"a\" ) and Net = 'B' ", Some("innet( \"B\" ) and Net = 'A' ")),
            ("not InNet(A)", Some("not InNet('B')")),
            ("InNet('Q')", Some("InNet('Q''1')")),
            ("Net <> A", Some("Net <> 'B'")),
            ("InNetClass('A') and InComponent('B') and Net Like 'A'", None),
            ("InNet('A'", None),
            ("All", None),
            ("", None),
        ] {
            assert_eq!(rename_nets(q, to).as_deref(), want, "{q}");
            assert!(want.is_none_or(|w| Query::parse(w).is_ok()), "{q}");
        }
        assert_eq!(nets_named("InNet('A') or Net = ' b ' or InNetClass('C') or Net Like 'D*'"), ["A", "b"]);
        assert!(names_net("IsVia and Net = 'gnd'", "GND") && !names_net("InNetClass('GND')", "GND"));
    }

    #[test]
    fn patterns_that_lose_a_renamed_net_are_found() {
        let lost = |q: &str| patterns_lost(q, "3V3", "+3V3");
        assert_eq!(lost("Net Like '3v3*' or net like '*3V3' or Net Like 'GND*'"), ["3v3*"]);
        for q in ["Net = '3V3'", "Layer Like '3V3*'", "InNet(12)", "Net Like 12", "Net Like '3V3*"] {
            assert!(lost(q).is_empty(), "{q}");
        }
    }
}
