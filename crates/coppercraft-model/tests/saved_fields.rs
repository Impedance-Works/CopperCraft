//! Every field that goes into a sheet, board or project file, listed in `saved_fields.txt`.
//!
//! An older version skips a field it does not know and drops it on the next save, unless the
//! file's format number is above what it reads. So a new field needs a decision, and this test
//! fails until it is made. The list is read from the source: it starts at the lines of the three
//! files and follows the type of every field.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use syn::{Attribute, Fields, Item};

/// The lines a document is made of, in `src/file.rs`.
const ROOTS: [&str; 6] = ["ProjectHeader", "ProjectLine", "SheetHeader", "SheetLine", "BoardHeader", "BoardLine"];

/// The crates whose types are saved.
const CRATES: [&str; 3] = ["coppercraft-model", "coppercraft-geom", "coppercraft-rules"];

/// Types from other crates that are saved as they are.
const PLAIN: [&str; 34] = [
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "str",
    "String", "Vec", "Option", "Box", "Result", "BTreeMap", "BTreeSet", "HashMap", "HashSet", "VecDeque", "Path", "PathBuf", "Cow", "OnceLock",
    "Duration", "SystemTime", "serde_json::Value",
];

/// A type as the source declares it.
struct Type {
    module: Vec<String>,
    /// The type parameters it declares.
    params: Vec<String>,
    /// What is saved of it, as the end of a line after the type's name.
    saved: Vec<String>,
    /// The paths its saved fields name.
    uses: Vec<Vec<String>>,
}

#[derive(Default)]
struct Source {
    types: BTreeMap<String, Vec<Type>>,
    /// Types with a `Serialize` written out by hand.
    by_hand: BTreeSet<String>,
}

/// Split at commas that are not inside brackets.
fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(text[start..i].to_string());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(text[start..].to_string());
    out.retain(|s| !s.trim().is_empty());
    out
}

/// The words of the `#[serde(...)]` and `#[derive(...)]` attributes called `name`.
fn words(attrs: &[Attribute], name: &str) -> Vec<String> {
    attrs.iter().filter(|a| a.path().is_ident(name)).filter_map(|a| a.meta.require_list().ok()).flat_map(|l| {
        split_args(&l.tokens.to_string()).into_iter().map(|w| w.replace([' ', '"'], "")).collect::<Vec<_>>()
    }).collect()
}

/// The names in a type: `Vec<crate::sch::Item>` gives `Vec` and `crate::sch::Item`.
fn paths(t: &syn::Type, out: &mut Vec<Vec<String>>) {
    use syn::Type as T;
    match t {
        T::Path(p) => {
            out.push(p.path.segments.iter().map(|s| s.ident.to_string()).collect());
            for s in &p.path.segments {
                if let syn::PathArguments::AngleBracketed(a) = &s.arguments {
                    for g in &a.args {
                        if let syn::GenericArgument::Type(t) = g {
                            paths(t, out);
                        }
                    }
                }
            }
        }
        T::Reference(r) => paths(&r.elem, out),
        T::Array(a) => paths(&a.elem, out),
        T::Slice(s) => paths(&s.elem, out),
        T::Tuple(t) => t.elems.iter().for_each(|t| paths(t, out)),
        _ => {}
    }
}

/// A type as it is written in the source, without spaces.
fn type_text(t: &syn::Type) -> String {
    use syn::Type as T;
    match t {
        T::Path(p) => path_text(&p.path),
        T::Reference(r) => {
            let mut out = String::from("&");
            if let Some(l) = &r.lifetime {
                out.push('\'');
                out.push_str(&l.ident.to_string());
            }
            if r.mutability.is_some() {
                out.push_str("mut");
            }
            out.push_str(&type_text(&r.elem));
            out
        }
        T::Array(a) => format!("[{};{}]", type_text(&a.elem), expr_text(&a.len)),
        T::Slice(s) => format!("[{}]", type_text(&s.elem)),
        T::Tuple(t) => format!("({})", t.elems.iter().map(type_text).collect::<Vec<_>>().join(",")),
        _ => String::new(),
    }
}

fn path_text(path: &syn::Path) -> String {
    let mut out = String::new();
    if path.leading_colon.is_some() {
        out.push_str("::");
    }
    for (i, s) in path.segments.iter().enumerate() {
        if i > 0 {
            out.push_str("::");
        }
        out.push_str(&s.ident.to_string());
        match &s.arguments {
            syn::PathArguments::None => {}
            syn::PathArguments::AngleBracketed(a) => {
                if a.colon2_token.is_some() {
                    out.push_str("::");
                }
                out.push('<');
                for (j, g) in a.args.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    match g {
                        syn::GenericArgument::Lifetime(l) => {
                            out.push('\'');
                            out.push_str(&l.ident.to_string());
                        }
                        syn::GenericArgument::Type(t) => out.push_str(&type_text(t)),
                        syn::GenericArgument::Const(e) => out.push_str(&expr_text(e)),
                        _ => {}
                    }
                }
                out.push('>');
            }
            syn::PathArguments::Parenthesized(a) => {
                out.push('(');
                for (j, t) in a.inputs.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    out.push_str(&type_text(t));
                }
                out.push(')');
                if let syn::ReturnType::Type(_, t) = &a.output {
                    out.push_str("->");
                    out.push_str(&type_text(t));
                }
            }
        }
    }
    out
}

fn expr_text(e: &syn::Expr) -> String {
    use syn::Expr as E;
    match e {
        E::Lit(l) => match &l.lit {
            syn::Lit::Int(i) => i.base10_digits().to_string(),
            _ => String::new(),
        },
        E::Path(p) => path_text(&p.path),
        E::Paren(p) => format!("({})", expr_text(&p.expr)),
        _ => String::new(),
    }
}

/// Add the fields of a struct or enum variant called `of` to `t`.
fn fields(t: &mut Type, of: &str, fields: &Fields) {
    for (index, f) in fields.iter().enumerate() {
        let serde = words(&f.attrs, "serde");
        if serde.iter().any(|w| w == "skip" || w == "skip_serializing") {
            continue;
        }
        let name = f.ident.as_ref().map_or_else(|| index.to_string(), |n| n.to_string());
        let mut line = format!("{of}.{name}:{}", type_text(&f.ty));
        for w in &serde {
            if ["rename=", "rename(serialize=", "with=", "serialize_with=", "skip_serializing_if="].iter().any(|k| w.starts_with(k)) {
                line.push(' ');
                line.push_str(w);
            }
        }
        t.saved.push(line);
        paths(&f.ty, &mut t.uses);
    }
}

fn type_params(generics: &syn::Generics) -> Vec<String> {
    generics.params.iter().filter_map(|p| match p {
        syn::GenericParam::Type(t) => Some(t.ident.to_string()),
        _ => None,
    }).collect()
}

impl Source {
    fn items(&mut self, module: &[String], items: &[Item]) {
        for item in items {
            let mut t = Type { module: module.to_vec(), params: vec![], saved: vec![], uses: vec![] };
            let (name, attrs) = match item {
                Item::Struct(s) => {
                    t.params = type_params(&s.generics);
                    fields(&mut t, "", &s.fields);
                    (&s.ident, &s.attrs)
                }
                Item::Enum(e) => {
                    t.params = type_params(&e.generics);
                    for v in &e.variants {
                        let of = format!("::{}", v.ident);
                        let mut line = of.clone();
                        for w in words(&v.attrs, "serde") {
                            if w.starts_with("rename=") || w.starts_with("rename(serialize=") {
                                line.push(' ');
                                line.push_str(&w);
                            }
                        }
                        t.saved.push(line);
                        fields(&mut t, &of, &v.fields);
                    }
                    (&e.ident, &e.attrs)
                }
                Item::Type(a) => {
                    t.params = type_params(&a.generics);
                    paths(&a.ty, &mut t.uses);
                    self.types.entry(a.ident.to_string()).or_default().push(t);
                    continue;
                }
                Item::Impl(i) => {
                    if i.trait_.as_ref().is_some_and(|(_, p, _)| p.segments.last().is_some_and(|s| s.ident == "Serialize")) {
                        let mut of = vec![];
                        paths(&i.self_ty, &mut of);
                        self.by_hand.extend(of.first().and_then(|p| p.last().cloned()));
                    }
                    continue;
                }
                Item::Mod(m) if !words(&m.attrs, "cfg").contains(&"test".to_string()) => {
                    if let Some((_, items)) = &m.content {
                        let inner: Vec<String> = module.iter().cloned().chain([m.ident.to_string()]).collect();
                        self.items(&inner, items);
                    }
                    continue;
                }
                _ => continue,
            };
            // How the names are spelled in the file.
            for w in words(attrs, "serde") {
                if ["rename", "tag=", "untagged", "transparent"].iter().any(|k| w.starts_with(k)) {
                    t.saved.push(format!(" {w}"));
                }
            }
            self.types.entry(name.to_string()).or_default().push(t);
        }
    }

    fn folder(&mut self, module: &[String], dir: &Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            if name == "tests" {
                continue;
            }
            let inner: Vec<String> = module.iter().cloned().chain((name != "lib").then(|| name.clone())).collect();
            if path.is_dir() {
                self.folder(&inner, &path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let file = syn::parse_file(&std::fs::read_to_string(&path).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                self.items(&inner, &file.items);
            }
        }
    }

    /// The types `path` can mean where `module` writes it: those of a module it names, else the
    /// module's own, else all of the name.
    fn meant(&self, module: &[String], path: &[String]) -> Vec<(&str, usize)> {
        let Some((name, all)) = path.last().and_then(|n| self.types.get_key_value(n)) else { return vec![] };
        let by = |f: &dyn Fn(&Type) -> bool| -> Vec<(&str, usize)> { all.iter().enumerate().filter(|(_, t)| f(t)).map(|(i, _)| (name.as_str(), i)).collect() };
        let named = by(&|t| path[..path.len() - 1].iter().any(|m| t.module.contains(m)));
        let own = by(&|t| t.module == module);
        if !named.is_empty() { named } else if !own.is_empty() { own } else { by(&|_| true) }
    }

    fn internal(&self, path: &[String]) -> bool {
        let Some((last, rest)) = path.split_last() else { return true };
        if rest.is_empty() {
            return self.types.contains_key(last);
        }
        let first = &rest[0];
        if matches!(first.as_str(), "crate" | "self" | "super" | "geom" | "rules") {
            return true;
        }
        let crate_name = first.replace('-', "_");
        if CRATES.iter().any(|c| c.replace('-', "_") == crate_name) {
            return true;
        }
        self.types.values().flatten().any(|t| t.module.iter().any(|m| m == first))
    }

    fn check_saved_type(&self, t: &Type, path: &[String]) {
        if path.len() == 1 && t.params.contains(&path[0]) {
            return;
        }
        let full = path.join("::");
        let plain = path.last().is_some_and(|last| PLAIN.contains(&last.as_str())) || PLAIN.contains(&full.as_str());
        if self.internal(path) || plain {
            return;
        }
        match path {
            [one] => panic!("saved field type {one} comes from a crate not in CRATES: add its crate to CRATES or {one} to PLAIN"),
            [first, .., last] => panic!("saved field type {first}::{last} comes from crate {first}, which is not in CRATES: add {first} to CRATES or {last} to PLAIN"),
            _ => {}
        }
    }

    fn saved(&self) -> BTreeSet<String> {
        self.saved_in(&ROOTS)
    }

    fn saved_in(&self, roots: &[&str]) -> BTreeSet<String> {
        let root = ["coppercraft-model".to_string(), "file".to_string()];
        let mut next: Vec<(&str, usize)> = roots.iter().flat_map(|r| {
            let found = self.meant(&root, &[r.to_string()]);
            assert!(!found.is_empty(), "no type {r} in src/file.rs: update ROOTS in this test");
            found
        }).collect();
        let mut reached = BTreeSet::new();
        while let Some((name, i)) = next.pop() {
            // What a hand-written `Serialize` saves is not in the fields.
            if reached.insert((name, i)) && !self.by_hand.contains(name) {
                let t = &self.types[name][i];
                for p in &t.uses {
                    self.check_saved_type(t, p);
                }
                next.extend(t.uses.iter().flat_map(|p| self.meant(&t.module, p)));
            }
        }
        let mut out = BTreeSet::new();
        for &(name, i) in &reached {
            let t = &self.types[name][i];
            // Two types of one name are told apart by their module.
            let shared = reached.iter().filter(|r| r.0 == name).count() > 1;
            let full = if shared { format!("{}::{name}", t.module[1..].join("::")) } else { name.to_string() };
            if self.by_hand.contains(name) {
                out.insert(format!("{full} written by hand"));
            } else {
                out.extend(t.saved.iter().map(|s| format!("{full}{s}")));
            }
        }
        out
    }
}

const FIX: &str = "\
The saved fields changed. An older version drops a field it does not know the next time it saves,
so decide first, for each new line:
  - A file that uses it must not be opened by an older version: raise the format number in
    crates/coppercraft-model/src/file/format.rs (of_sheet, of_board or of_project). Add it to the
    newest number while no release writes that one, and to a new number after.
  - Losing it does no harm (it is worked out again, or only for show): leave the number.
Then make crates/coppercraft-model/tests/saved_fields.txt match, adding and removing these lines.";

#[test]
fn a_new_saved_field_needs_a_format_decision() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut source = Source::default();
    for name in CRATES {
        source.folder(&[name.to_string()], &crates.join(name).join("src"));
    }
    let now = source.saved();
    if std::env::var("COPPERCRAFT_WRITE_SAVED_FIELDS").is_ok_and(|v| v == "1") {
        let text: String = now.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/saved_fields.txt"), text).unwrap();
        panic!("written, look at the change");
    }
    let listed: BTreeSet<String> = include_str!("saved_fields.txt").lines().map(str::to_string).collect();
    let new: Vec<&String> = now.difference(&listed).collect();
    let gone: Vec<&String> = listed.difference(&now).collect();
    let lines = |v: &[&String], mark: &str| v.iter().map(|l| format!("{mark}{l}\n")).collect::<String>();
    assert!(new.is_empty() && gone.is_empty(), "{FIX}\n\nAdd:\n{}\nRemove:\n{}", lines(&new, "+"), lines(&gone, "-"));
}

fn listed(text: &str) -> BTreeSet<String> {
    let mut source = Source::default();
    let file = syn::parse_file(text).unwrap();
    let module = ["coppercraft-model".to_string(), "file".to_string()];
    source.items(&module, &file.items);
    source.saved_in(&["Root"])
}

#[test]
fn a_variant_rename_is_listed() {
    let base = listed("enum Root { A }");
    let renamed = listed("enum Root { #[serde(rename = \"B\")] A }");
    assert!(base.contains("Root::A"));
    assert!(renamed.contains("Root::A rename=B"));
    assert_ne!(base, renamed);
}

#[test]
fn a_variant_serialize_rename_is_listed() {
    let base = listed("enum Root { A }");
    let renamed = listed("enum Root { #[serde(rename(serialize = \"B\", deserialize = \"C\"))] A }");
    assert!(renamed.contains("Root::A rename(serialize=B,deserialize=C)"));
    assert_ne!(base, renamed);
}

#[test]
fn tuple_fields_are_listed_by_position() {
    let one = listed("struct Root(u8);");
    assert!(one.contains("Root.0:u8"));
    let two = listed("struct Root(u8, String);");
    assert!(two.contains("Root.1:String"));
    assert_ne!(one, two);
    let variant = listed("enum Root { A(u8, u16) }");
    assert!(variant.contains("Root::A.0:u8") && variant.contains("Root::A.1:u16"));
    assert_ne!(listed("enum Root { A(u8) }"), variant);
}

#[test]
fn a_field_type_is_listed_without_spaces() {
    let a = listed("struct Root { x: Vec< u8 > }");
    let b = listed("struct Root { x: Vec<(u8, u16)> }");
    let c = listed("struct Root { x: [u8; 4] }");
    assert!(a.contains("Root.x:Vec<u8>"));
    assert!(b.contains("Root.x:Vec<(u8,u16)>"));
    assert!(c.contains("Root.x:[u8;4]"));
    assert_ne!(a, b);
}

#[test]
fn a_serde_with_is_listed() {
    let base = listed("struct Root { x: u32 }");
    let with = listed("struct Root { #[serde(with = \"colour\")] x: u32 }");
    assert!(with.contains("Root.x:u32 with=colour"));
    assert_ne!(base, with);
}

#[test]
fn a_serialize_with_is_listed() {
    let base = listed("struct Root { x: u32 }");
    let with = listed("struct Root { #[serde(serialize_with = \"crate::write\")] x: u32 }");
    assert!(with.contains("Root.x:u32 serialize_with=crate::write"));
    assert_ne!(base, with);
}

#[test]
fn a_skip_serializing_if_is_listed() {
    let base = listed("struct Root { x: u32 }");
    let skip = listed("struct Root { #[serde(default, skip_serializing_if = \"Option::is_none\")] x: u32 }");
    assert!(skip.contains("Root.x:u32 skip_serializing_if=Option::is_none"));
    assert_ne!(base, skip);
}

#[test]
#[should_panic(expected = "othercrate::Thing")]
fn a_saved_type_from_another_crate_fails_the_test() {
    let _ = listed("struct Root { x: othercrate::Thing }");
}

#[test]
fn a_plain_type_from_another_crate_is_allowed() {
    let a = listed("struct Root { x: Option<u8> }");
    let b = listed("struct Root { x: serde_json::Value }");
    assert!(a.contains("Root.x:Option<u8>"));
    assert!(b.contains("Root.x:serde_json::Value"));
    assert_ne!(a, b);
}
