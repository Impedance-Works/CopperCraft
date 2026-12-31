//! PrjPcb: an INI file listing the documents, variants and project parameters.

use crate::variants::number;
use coppercraft_connect::channel_names::{DEFAULT_FORMAT, FORMAT_PARAM};
use coppercraft_connect::{NAMING_PARAMS, NetScope, SCOPE_PARAM, naming_option, net_scope};
use coppercraft_model::{Param, PartRef, Project, StoredVariant};
use std::collections::BTreeMap;

pub struct Prj {
    sections: Vec<(String, Vec<(String, String)>)>,
}

impl Prj {
    pub fn parse(text: &str) -> Prj {
        let mut sections: Vec<(String, Vec<(String, String)>)> = vec![];
        for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                sections.push((name.to_string(), vec![]));
            } else if let (Some((k, v)), Some(s)) = (line.split_once('='), sections.last_mut()) {
                s.1.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        Prj { sections }
    }

    fn sections<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = &'a [(String, String)]> + 'a {
        self.sections
            .iter()
            .filter(move |(n, _)| n.strip_prefix(prefix).is_some_and(|r| !r.is_empty() && r.bytes().all(|c| c.is_ascii_digit())))
            .map(|(_, kv)| kv.as_slice())
    }

    /// Document paths in project order, as written (Windows separators included).
    pub fn documents(&self) -> Vec<String> {
        self.sections("Document").filter_map(|kv| get(kv, "DocumentPath")).map(str::to_string).collect()
    }

    /// The Net Identifier Scope number the project file sets.
    fn scope_mode(&self) -> Option<&str> {
        self.design("HierarchyMode")
    }

    /// The value of `key` in the project's own section.
    fn design(&self, key: &str) -> Option<&str> {
        self.sections.iter().filter(|(n, _)| n.eq_ignore_ascii_case("Design")).find_map(|(_, kv)| get(kv, key))
    }

    /// The value of `key` in the `[Annotate]` section.
    fn annotate(&self, key: &str) -> Option<&str> {
        self.sections.iter().filter(|(n, _)| n.eq_ignore_ascii_case("Annotate")).find_map(|(_, kv)| get(kv, key))
    }

    /// Set Flat where Altium's Automatic means that and ours does not, once `p` has its sheets.
    pub fn settle_scope(&self, p: &mut Project) {
        if net_scope(p) == NetScope::Automatic && self.scope_mode().is_none_or(|m| scope_of(m).is_some()) && coppercraft_connect::ports_alone(p) {
            p.params.retain(|q| !q.name.eq_ignore_ascii_case(SCOPE_PARAM));
            p.params.insert(0, Param { name: SCOPE_PARAM.into(), value: NetScope::Flat.name().into() });
        }
    }

    /// A warning when the project sets a net identifier scope Altium does not document.
    pub fn scope_warning(&self, p: &Project) -> Option<String> {
        let mode = self.scope_mode()?;
        let opens = net_scope(p).name();
        scope_of(mode).is_none().then(|| format!("the project sets a Net Identifier Scope (HierarchyMode={mode}) that is not known, so it opens as {opens} and nets may join or split differently: check the scope in Altium's Project Options and set the same one with sch.set_net_scope"))
    }

    /// A warning naming the alternate parts the project file gives no order number for.
    pub fn alternate_warning(&self, p: &Project) -> Option<String> {
        let mut found: Vec<String> = vec![];
        for v in p.variants.iter().map(StoredVariant::as_written) {
            for (d, _) in v.overrides.iter().filter(|(_, q)| q.name == "LibReference") {
                if let Some(alt) = v.unorderable(d) {
                    found.push(format!("{d} in {} ({alt})", v.name));
                }
            }
        }
        let more = found.len().saturating_sub(10);
        found.truncate(10);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        (!found.is_empty()).then(|| format!("no order number was read for the alternate part of {}{more}: its MPN and supplier numbers are empty in that variant's BOM, and a value it does not list is shown as the alternate's Comment or library reference. Set them with project.variant.set_param, or choose the library part with project.variant.alternate", found.join(", ")))
    }

    /// A warning naming the changed values that Altium gives to another part, or to none: it goes by
    /// the part's line above a value, not by the part named beside it. Exports before 0.2 had all
    /// the values at the end.
    pub fn misplaced_warning(&self) -> Option<String> {
        let mut found = vec![];
        for kv in self.sections("ProjectVariant") {
            let (mut above, mut counted) = (None, false);
            for (k, val) in kv {
                let field = |name| crate::variants::field(val, name);
                if number(k, "Variation").is_some() {
                    above = field("Designator");
                } else if k == "ParamVariationCount" {
                    counted = true;
                } else if let Some(n) = number(k, "ParamVariation")
                    && let Some(d) = get(kv, &format!("ParamDesignator{n}")).or(field("Designator"))
                    && (counted || above != Some(d))
                {
                    let part = format!("{d} in {}", get(kv, "Description").unwrap_or_default());
                    if !found.contains(&part) {
                        found.push(part);
                    }
                }
            }
        }
        let more = found.len().saturating_sub(10);
        found.truncate(10);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        (!found.is_empty()).then(|| format!("the project file has the changed values of {}{more} in a place where Altium misses them or gives them to another part, as CopperCraft wrote them before 0.2. They are right here. To put them right in the file, change a value in each of those variants and export again, and until then do not order from Altium's parts list", found.join(", ")))
    }

    /// The Altium unique id each variant's Variation lines give a designator, which finds the
    /// part whatever it is called now.
    pub fn unique_ids(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (k, val) in self.sections("ProjectVariant").flatten() {
            if !k.starts_with("Variation") {
                continue;
            }
            let fields: Vec<(&str, &str)> = val.split('|').filter_map(|f| f.split_once('=')).collect();
            let f = |name: &str| fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| *v);
            if let (Some(d), Some(u)) = (f("Designator"), f("UniqueId").filter(|u| !u.is_empty())) {
                out.insert(d.to_string(), u.to_string());
            }
        }
        out
    }

    /// Project parameters, the net identifier scope, variants, and the levels of the electrical checks.
    pub fn apply(&self, p: &mut Project) {
        // One [ParameterN] section each, as we export them, or all of them in [Parameters].
        for kv in self.sections("Parameter") {
            if let (Some(name), Some(value)) = (get(kv, "Name"), get(kv, "Value")) {
                p.params.push(Param { name: name.into(), value: value.into() });
            }
        }
        if let Some((_, kv)) = self.sections.iter().find(|(n, _)| n == "Parameters") {
            let n: usize = get(kv, "ParameterCount").and_then(|v| v.parse().ok()).unwrap_or(0);
            for i in 0..=n.min(kv.len()) {
                if let (Some(name), Some(value)) = (get(kv, &format!("Name{i}")), get(kv, &format!("Value{i}"))) {
                    p.params.push(Param { name: name.into(), value: value.into() });
                }
            }
        }
        // 0 (Automatic) says nothing: our exports before 0.2 kept another scope as a parameter beside it.
        if let Some(scope) = self.scope_mode().and_then(scope_of).filter(|s| *s != NetScope::Automatic) {
            p.params.retain(|q| !q.name.eq_ignore_ascii_case(SCOPE_PARAM));
            p.params.insert(0, Param { name: SCOPE_PARAM.into(), value: scope.name().into() });
        }
        for name in NAMING_PARAMS.into_iter().filter(|n| self.design(n).is_some_and(|v| v == "1")) {
            p.params.retain(|q| !q.name.eq_ignore_ascii_case(name));
            p.params.insert(0, Param { name: name.into(), value: "1".into() });
        }
        // [Annotate] counts only where [Design] says nothing: a stated default is a format too.
        let stated = [self.design(FORMAT_PARAM), self.annotate("PhysicalNamingFormat")].into_iter().flatten().map(str::trim).find(|f| !f.is_empty());
        if let Some(format) = stated.filter(|f| *f != DEFAULT_FORMAT) {
            p.params.retain(|q| !q.name.eq_ignore_ascii_case(FORMAT_PARAM));
            p.params.insert(0, Param { name: FORMAT_PARAM.into(), value: format.into() });
        }
        for kv in self.sections("ProjectVariant") {
            let mut v = StoredVariant { name: get(kv, "Description").unwrap_or_default().to_string(), ..Default::default() };
            for (k, val) in kv {
                if k.strip_prefix("Variation").is_some_and(|r| r.bytes().all(|c| c.is_ascii_digit()) && !r.is_empty()) {
                    let fields: Vec<(&str, &str)> = val.split('|').filter_map(|f| f.split_once('=')).collect();
                    let f = |name: &str| fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| *v);
                    // Kind 1 is Not Fitted; Kind 2 fits an alternate part, named in AlternatePart.
                    match (f("Kind"), f("Designator")) {
                        (Some("1"), Some(d)) => v.not_fitted.push(PartRef::Legacy(d.to_string())),
                        (Some("2"), Some(d)) => {
                            if let Some(alt) = f("AlternatePart").map(str::trim).filter(|a| !a.is_empty()) {
                                v.overrides.push((PartRef::Legacy(d.to_string()), Param { name: "LibReference".into(), value: alt.to_string() }));
                            }
                        }
                        _ => {}
                    }
                }
            }
            // Parameter variations: ParamVariationN holds ParameterName and VariantValue, and
            // ParamDesignatorN (or a Designator field in the same line) names the part, which is the
            // one with the line above it.
            let mut above = None;
            for (k, val) in kv {
                if number(k, "Variation").is_some() {
                    above = crate::variants::field(val, "Designator");
                }
                let Some(n) = number(k, "ParamVariation") else { continue };
                let fields: Vec<(&str, &str)> = val.split('|').filter_map(|f| f.split_once('=')).collect();
                let f = |name: &str| fields.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| *v);
                let d = get(kv, &format!("ParamDesignator{n}")).or(f("Designator")).or(above);
                if let (Some(d), Some(name), Some(value)) = (d, f("ParameterName"), f("VariantValue")) {
                    v.overrides.push((PartRef::Legacy(d.to_string()), Param { name: name.into(), value: value.into() }));
                }
            }
            p.variants.push(v);
        }
        crate::erc_levels::read(p, |section, key| {
            let (_, kv) = self.sections.iter().find(|(n, _)| n.eq_ignore_ascii_case(section))?;
            get(kv, key)
        });
    }
}

/// Altium's `HierarchyMode` numbers in order (`TFlattenMode` in its scripting documentation).
const SCOPES: [NetScope; 5] = [NetScope::Automatic, NetScope::Flat, NetScope::Hierarchical, NetScope::Global, NetScope::StrictHierarchical];

fn scope_of(mode: &str) -> Option<NetScope> {
    SCOPES.get(mode.parse::<usize>().ok()?).copied()
}

/// The `HierarchyMode` line for `scope`.
pub fn scope_line(scope: NetScope) -> String {
    format!("HierarchyMode={}", SCOPES.iter().position(|s| *s == scope).unwrap_or(0))
}

/// The scope the project file `file` should say for `project`. An Automatic that Altium reads as the
/// Flat of `project` stays.
pub fn scope_for(file: &[u8], project: &Project) -> NetScope {
    let mut was = Project::new("");
    Prj::parse(&String::from_utf8_lossy(file)).apply(&mut was);
    match (coppercraft_connect::altium_scope(project), net_scope(&was)) {
        (NetScope::Flat, NetScope::Automatic) if coppercraft_connect::ports_alone(project) => NetScope::Automatic,
        (scope, _) => scope,
    }
}

/// The project file with its scope set to `scope`: that one line changed or added, every other
/// byte kept, and nothing changed when it reads as `scope` already.
pub fn with_scope(file: &[u8], scope: NetScope) -> Vec<u8> {
    let mut was = Project::new("");
    Prj::parse(&String::from_utf8_lossy(file)).apply(&mut was);
    if net_scope(&was) == scope {
        return file.to_vec();
    }
    set_design(file, &scope_line(scope))
}

/// The project file with its net naming options and the format of its channel names set to
/// `project`'s, each only when it reads as another now.
pub fn with_naming(file: &[u8], project: &Project) -> Vec<u8> {
    let mut was = Project::new("");
    Prj::parse(&String::from_utf8_lossy(file)).apply(&mut was);
    let changed = NAMING_PARAMS.into_iter().filter(|n| naming_option(&was.params, n) != naming_option(&project.params, n));
    let file = changed.fold(file.to_vec(), |file, name| set_design(&file, &naming_line(project, name)));
    let format = |p: &Project| coppercraft_model::param(&p.params, FORMAT_PARAM).unwrap_or(DEFAULT_FORMAT).trim().to_string();
    if format(&was) == format(project) { file } else { set_design(&file, &format!("{FORMAT_PARAM}={}", format(project))) }
}

/// The `[Design]` line for the naming option `name`.
pub fn naming_line(project: &Project, name: &str) -> String {
    format!("{name}={}", u8::from(naming_option(&project.params, name)))
}

/// The file with `line` (`Key=Value`) in its `[Design]` section, in place of the one with that key.
fn set_design(file: &[u8], line: &str) -> Vec<u8> {
    let key = line.split('=').next().unwrap_or_default().as_bytes();
    let eol: &[u8] = if file.windows(2).any(|w| w == b"\r\n") { b"\r\n" } else { b"\n" };
    let (mut out, mut design, mut found, mut after) = (Vec::with_capacity(file.len() + 20), false, false, None);
    for raw in file.split_inclusive(|c| *c == b'\n') {
        let text = raw.trim_ascii_end();
        let is = text.strip_prefix(b"\xef\xbb\xbf").unwrap_or(text).trim_ascii();
        if is.starts_with(b"[") {
            design = is.eq_ignore_ascii_case(b"[Design]");
        }
        if design && is.split(|c| *c == b'=').next().is_some_and(|k| k.trim_ascii().eq_ignore_ascii_case(key)) {
            out.extend_from_slice(line.as_bytes());
            out.extend_from_slice(&raw[text.len()..]);
            (design, found) = (false, true);
            continue;
        }
        out.extend_from_slice(raw);
        if design && is.starts_with(b"[") {
            after = Some(out.len());
        }
    }
    if found {
        return out;
    }
    let new = [line.as_bytes(), eol].concat();
    match after {
        Some(at) => drop(out.splice(at..at, new)),
        None => drop(out.splice(0..0, [b"[Design]", eol, &new, eol].concat())),
    }
    out
}

/// The section of a project file for document number `n`.
pub fn document(n: usize, path: &str) -> String {
    format!("\r\n[Document{n}]\r\nDocumentPath={path}\r\nAnnotationEnabled=1\r\n")
}

/// The project file with documents `new` after the ones it has, every other byte kept. One that
/// it lists already is not listed again.
pub fn with_documents(file: &[u8], new: &[String]) -> Vec<u8> {
    let text = String::from_utf8_lossy(file);
    let listed = Prj::parse(&text).documents();
    let new: Vec<&String> = new.iter().filter(|f| !listed.iter().any(|d| d.rsplit(['\\', '/']).next().is_some_and(|d| d.eq_ignore_ascii_case(f)))).collect();
    if new.is_empty() {
        return file.to_vec();
    }
    let number = |line: &[u8]| -> Option<usize> {
        let line = std::str::from_utf8(line.trim_ascii()).ok()?;
        line.strip_prefix("[Document")?.strip_suffix(']')?.parse().ok()
    };
    // Where the section after the last document starts, or the file ends.
    let (mut at, mut end, mut last, mut inside) = (0, file.len(), 0, false);
    for raw in file.split_inclusive(|c| *c == b'\n') {
        if raw.trim_ascii().starts_with(b"[") {
            if inside {
                end = at;
            }
            inside = false;
            if let Some(n) = number(raw) {
                (last, inside) = (last.max(n), true);
            }
        }
        at += raw.len();
    }
    if inside {
        end = file.len();
    }
    let mut add: String = new.iter().enumerate().map(|(k, f)| document(last + k + 1, f)).collect();
    if file[..end].ends_with(b"\n") {
        // The document before ends in the empty line that comes between two.
        if file[..end].trim_ascii_end().len() + 2 < end {
            add = format!("{}\r\n", &add[2..]);
        }
    } else {
        add.insert_str(0, "\r\n");
    }
    if !file.windows(2).any(|w| w == b"\r\n") {
        add = add.replace("\r\n", "\n");
    }
    let mut out = file.to_vec();
    out.splice(end..end, add.into_bytes());
    // Altium marks a project file with letters outside ASCII as UTF-8.
    if file.is_ascii() && !out.is_ascii() {
        out.splice(0..0, *b"\xef\xbb\xbf");
    }
    out
}

fn get<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_of_channel_names_is_read_and_written_back() {
        let read = |f: &[u8]| {
            let mut p = Project::new("P");
            Prj::parse(&String::from_utf8_lossy(f)).apply(&mut p);
            p
        };
        let format = |p: &Project| coppercraft_model::param(&p.params, FORMAT_PARAM).map(str::to_string);
        let alpha = b"[Design]\r\nChannelDesignatorFormatString=$Component$ChannelAlpha\r\nX=1\r\n";
        let usual = b"[Design]\r\nChannelDesignatorFormatString=$Component_$RoomName\r\nX=1\r\n";
        assert_eq!((format(&read(alpha)).as_deref(), format(&read(usual)), format(&read(b"[Design]\r\n"))), (Some("$Component$ChannelAlpha"), None, None));
        assert_eq!(with_naming(alpha, &read(alpha)), alpha);
        assert_eq!(with_naming(usual, &read(usual)), usual);
        assert_eq!(with_naming(usual, &read(alpha)), alpha);
        assert_eq!(with_naming(alpha, &read(usual)), usual);
    }

    #[test]
    fn an_annotate_naming_format_is_read_when_the_design_has_none() {
        let read = |f: &[u8]| {
            let mut p = Project::new("P");
            Prj::parse(&String::from_utf8_lossy(f)).apply(&mut p);
            coppercraft_model::param(&p.params, FORMAT_PARAM).map(str::to_string)
        };
        assert_eq!(read(b"[Annotate]\r\nPhysicalNamingFormat=$Component$ChannelAlpha\r\n").as_deref(), Some("$Component$ChannelAlpha"));
        let usual = b"[Annotate]\r\nPhysicalNamingFormat=$Component_$RoomName\r\n";
        assert_eq!(read(usual), None);
        let usual_design = b"[Design]\r\nChannelDesignatorFormatString=$Component_$RoomName\r\n[Annotate]\r\nPhysicalNamingFormat=$Component$ChannelAlpha\r\n";
        assert_eq!(read(usual_design), None);
        let other_design = b"[Design]\r\nChannelDesignatorFormatString=$Component$ChannelAlpha\r\n[Annotate]\r\nPhysicalNamingFormat=$Component_$RoomName\r\n";
        assert_eq!(read(other_design).as_deref(), Some("$Component$ChannelAlpha"));
    }

    #[test]
    fn a_parameter_count_is_not_trusted() {
        let mut p = Project::new("x");
        let start = std::time::Instant::now();
        Prj::parse("[Parameters]\r\nParameterCount=30000000\r\nName0=Rev\r\nValue0=B\r\nName1=By\r\nValue1=Me\r\n").apply(&mut p);
        assert_eq!(p.params.iter().map(|q| q.name.as_str()).collect::<Vec<_>>(), ["Rev", "By"]);
        assert!(start.elapsed().as_secs() < 2, "looked for parameters that are not there");
    }

    /// Altium's five scopes are read, and only the scope's line changes when one is written.
    #[test]
    fn the_net_identifier_scope_is_read_and_written_in_place() {
        let read = |b: &[u8]| {
            let mut p = Project::new("x");
            let prj = Prj::parse(&String::from_utf8_lossy(b));
            prj.apply(&mut p);
            (net_scope(&p), prj.scope_warning(&p).is_some())
        };
        use NetScope::*;
        let named = |mode: &str| format!("\u{feff}[Design]\r\nVersion=1.0\r\nHierarchyMode={mode}\r\nX=2\r\n\r\n[Other]\r\nHierarchyMode=9\r\n").into_bytes();
        for (n, scope) in [Automatic, Flat, Hierarchical, Global, StrictHierarchical].into_iter().enumerate() {
            assert_eq!(read(&named(&n.to_string())), (scope, false));
            assert_eq!(with_scope(&named("2"), scope), named(&n.to_string()));
        }
        assert_eq!(read(&named("7")), (Automatic, true));
        // A file without the line gets one; a name that is not UTF-8 is kept.
        assert_eq!(with_scope(b"[Design]\nName=Caf\xe9\n", Flat), b"[Design]\nHierarchyMode=1\nName=Caf\xe9\n");
        assert_eq!(read(&with_scope(b"[Document1]\nDocumentPath=A.SchDoc\n", Global)).0, Global);
        // Our own older exports keep the scope as a parameter, which is left as it is.
        let old = b"[Design]\nHierarchyMode=0\n[Parameter1]\nName=NetIdentifierScope\nValue=Global\n";
        assert_eq!((read(old).0, with_scope(old, Global)), (Global, old.to_vec()));
        assert_eq!(read(&with_scope(old, Flat)).0, Flat);
    }

    /// Only `1` turns a naming option on, and only the line of one that changed is written.
    #[test]
    fn the_net_naming_options_are_read_and_written_in_place() {
        let read = |b: &[u8]| {
            let mut p = Project::new("x");
            Prj::parse(&String::from_utf8_lossy(b)).apply(&mut p);
            p
        };
        let file = |power: u8, numbers: u8| format!("[Design]\r\nPowerPortNamesTakePriority={power}\r\nAppendSheetNumberToLocalNets={numbers}\r\nX=2\r\n").into_bytes();
        let p = read(&file(0, 1));
        assert_eq!(NAMING_PARAMS.map(|n| naming_option(&p.params, n)), [true, false, false]);
        assert_eq!(with_naming(&file(0, 1), &p), file(0, 1));
        assert_eq!(with_naming(&file(1, 0), &p), file(0, 1));
        // A file without a line gets it only when the option is on.
        assert_eq!(with_naming(b"[Design]\nX=2\n", &read(b"")), b"[Design]\nX=2\n");
        assert_eq!(with_naming(b"[Design]\nX=2\n", &p), b"[Design]\nAppendSheetNumberToLocalNets=1\nX=2\n");
    }

    #[test]
    fn documents_and_variants() {
        let p = Prj::parse("[Design]\nX=1\n[Document1]\nDocumentPath=Sheets\\Top.SchDoc\n[Document2]\nDocumentPath=Board.PcbDoc\n[ProjectVariant1]\nDescription=Lite\nVariationCount=1\nVariation1=Designator=R5|UniqueId=\\ABC|Kind=1|AlternatePart=\n");
        assert_eq!(p.documents(), ["Sheets\\Top.SchDoc", "Board.PcbDoc"]);
        let mut pr = Project::new("x");
        p.apply(&mut pr);
        assert_eq!(pr.variants[0].name, "Lite");
        assert_eq!(pr.variants[0].as_written().not_fitted, ["R5"]);
        assert_eq!(p.unique_ids()["R5"], "\\ABC");
    }

    #[test]
    fn alternate_parts_and_parameter_variations_become_overrides() {
        let p = Prj::parse("[ProjectVariant1]\nDescription=Hi\nVariationCount=1\nVariation1=Designator=U2|UniqueId=\\X|Kind=2|AlternatePart=LM1117-3.3\nParamVariationCount=1\nParamVariation1=ParameterName=Comment|VariantValue=4k7\nParamDesignator1=R7\n");
        let mut pr = Project::new("x");
        p.apply(&mut pr);
        let written = pr.variants[0].as_written();
        let o: Vec<(&str, &str, &str)> = written.overrides.iter().map(|(d, q)| (d.as_str(), q.name.as_str(), q.value.as_str())).collect();
        assert_eq!(o, [("U2", "LibReference", "LM1117-3.3"), ("R7", "Comment", "4k7")]);
        assert!(pr.variants[0].not_fitted.is_empty());
        // U2's own number does not stand for the alternate's.
        let mut params = vec![Param { name: "MPN".into(), value: "OLD".into() }, Param { name: "Value".into(), value: "3.3V".into() }];
        pr.variants[0].as_written().apply("U2", &mut params);
        assert_eq!((coppercraft_model::param(&params, "MPN"), coppercraft_model::param(&params, "Value")), (Some(""), Some("LM1117-3.3")));
        let w = p.alternate_warning(&pr).unwrap();
        assert!(w.contains("U2 in Hi (LM1117-3.3)") && !w.contains("R7"), "{w}");
        // One the project file gives a number for keeps it.
        pr.variants[0].overrides.push((PartRef::Legacy("U2".into()), Param { name: "MPN".into(), value: "NEW".into() }));
        pr.variants[0].as_written().apply("U2", &mut params);
        assert_eq!((coppercraft_model::param(&params, "MPN"), p.alternate_warning(&pr)), (Some("NEW"), None));
    }

    #[test]
    fn an_alternate_part_shows_the_value_or_comment_the_project_file_gives() {
        let shown = |given: &[(&str, &str)]| {
            let more: String = given.iter().enumerate().map(|(i, (n, v))| format!("ParamVariation{0}=ParameterName={n}|VariantValue={v}\nParamDesignator{0}=U2\n", i + 1)).collect();
            let p = Prj::parse(&format!("[ProjectVariant1]\nDescription=Hi\nVariationCount=1\nVariation1=Designator=U2|UniqueId=\\X|Kind=2|AlternatePart=LM1117-3.3\n{more}"));
            let mut pr = Project::new("x");
            p.apply(&mut pr);
            let mut params = vec![Param { name: "Value".into(), value: "OLD".into() }, Param { name: "Comment".into(), value: "OLD".into() }];
            pr.variants[0].as_written().apply("U2", &mut params);
            ["Value", "Comment"].map(|n| coppercraft_model::param(&params, n).unwrap().to_string())
        };
        assert_eq!(shown(&[]), ["LM1117-3.3", "LM1117-3.3"]);
        assert_eq!(shown(&[("Value", "3.3V")]), ["3.3V", "3.3V"]);
        assert_eq!(shown(&[("Comment", "LDO 3.3V")]), ["LDO 3.3V", "LDO 3.3V"]);
        assert_eq!(shown(&[("Comment", "LDO 3.3V"), ("Value", "3.3V")]), ["3.3V", "LDO 3.3V"], "a Value wins");
        // An empty one gives nothing, and an indirect one never reaches the BOM as `=Name`.
        assert_eq!(shown(&[("Value", ""), ("Comment", "")]), ["LM1117-3.3", "LM1117-3.3"]);
        assert_eq!(shown(&[("Comment", "=Value")]), ["LM1117-3.3", "LM1117-3.3"]);
        assert_eq!(shown(&[("Comment", "=MPN"), ("MPN", "NEW-1")]), ["NEW-1", "NEW-1"]);
    }
}
