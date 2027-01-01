//! The SCH Filter: select schematic objects with a query (`IsComponent and Comment = '10k'`).

use coppercraft_engine_core::{Command, Error, Sel, params};
use coppercraft_model::rules::{ObjectInfo, ObjectKind, Query};
use coppercraft_model::{param, sch};
use serde::Deserialize;
use serde_json::json;

pub fn all() -> Vec<&'static Command> {
    vec![&SCH_SELECT_QUERY]
}

/// One schematic object as the query language sees it.
struct Obj<'a> {
    item: &'a sch::Item,
    net: Option<&'a str>,
}

/// `Net Label` -> `netlabel`: how `IsNetLabel` and `ObjectKind = 'NetLabel'` name a kind.
fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The kind a zero-argument `Is...` function asks about, when it names a schematic kind.
fn kind_flag(function: &str) -> Option<String> {
    let k = key(function);
    let k = k.strip_prefix("is").unwrap_or(&k);
    let k = match k {
        "part" => "component",
        "powerobject" => "powerport",
        k => k,
    };
    const KINDS: &[&str] = &[
        "component", "wire", "bus", "busentry", "junction", "netlabel", "powerport", "port", "sheetsymbol", "image", "noerc", "text",
        "line", "polyline", "polygon", "rectangle", "roundrectangle", "arc", "ellipse", "bezier", "harnessconnector",
        "signalharness", "textframe", "note", "parameterset", "compilemask", "blanket",
    ];
    KINDS.contains(&k).then(|| k.to_string())
}

impl Obj<'_> {
    fn part(&self) -> Option<&sch::Component> {
        if let sch::Kind::Component(c) = &self.item.kind { Some(c) } else { None }
    }
}

impl ObjectInfo for Obj<'_> {
    fn kind(&self) -> ObjectKind {
        match &self.item.kind {
            sch::Kind::Component(_) => ObjectKind::Component,
            // On a board `IsWire` asks for a track.
            sch::Kind::Wire { .. } => ObjectKind::Track,
            sch::Kind::Text(_) | sch::Kind::Shape(sch::Shape::Text(_)) => ObjectKind::Text,
            _ => ObjectKind::Other,
        }
    }
    fn kind_name(&self) -> Option<&str> {
        Some(self.item.kind.title())
    }
    fn net(&self) -> Option<&str> {
        self.net
    }
    fn component(&self) -> Option<&str> {
        self.part().map(|c| c.designator.as_str())
    }
    fn footprint(&self) -> Option<&str> {
        self.part().and_then(|c| c.footprints.first()).map(String::as_str)
    }
    fn name(&self) -> Option<&str> {
        Some(match &self.item.kind {
            sch::Kind::NetLabel(l) => &l.text,
            sch::Kind::PowerPort(p) => &p.net,
            sch::Kind::Port(p) => &p.name,
            sch::Kind::SheetSymbol(s) => &s.name,
            sch::Kind::Text(t) => &t.text,
            sch::Kind::Component(c) => &c.designator,
            _ => return None,
        })
    }
    fn text(&self, prop: &str) -> Option<String> {
        let k = key(prop);
        if matches!(k.as_str(), "netname" | "text") {
            return self.net.or(self.name()).map(str::to_string);
        }
        let c = self.part()?;
        let v = match k.as_str() {
            "comment" => param(&c.params, "Comment").or(param(&c.params, "Value")),
            "libref" | "libraryreference" | "designitemid" => Some(c.lib_ref.as_str()),
            "description" => Some(c.description.as_str()),
            _ => param(&c.params, prop),
        };
        v.map(str::to_string)
    }
    fn flag(&self, function: &str) -> Option<bool> {
        kind_flag(function).map(|k| k == key(self.item.kind.title()))
    }
}

cmd!(SCH_SELECT_QUERY, "sch.select.query", "SCH Filter", "Select the schematic objects a query matches, such as IsComponent and Comment = '10k', ObjectKind = 'Net Label', Net = 'GND' or IsWire. Searches schematic `sheet`, or every sheet when it is left out. `select: false` only counts; `add: true` keeps the current selection. Returns the matches with their sheet and id.", edits: false, effect: Selects,
    example: json!({"sheet": 0, "query": "IsComponent and Comment = '10k'"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A { sheet: Option<usize>, query: String, #[serde(default = "yes")] select: bool, #[serde(default)] add: bool }
        fn yes() -> bool { true }
        let a: A = params("sch.select.query", v)?;
        let mut q = Query::parse(&a.query).map_err(|e| Error::Refused(format!("{e}. Write queries like IsComponent and Comment = '10k', ObjectKind = 'Net Label', Net = 'GND', IsWire")))?;
        if let Some(i) = a.sheet && i >= s.project.sheets.len() {
            return Err(Error::Refused(format!("no sheet {i} (the project has {})", s.project.sheets.len())));
        }
        q.warnings.retain(|w| !w.strip_prefix("unsupported query function ").is_some_and(|f| kind_flag(f).is_some()));
        let nl = coppercraft_connect::netlist(&s.project);
        let mut found = vec![];
        for (i, sheet) in s.project.sheets.iter().enumerate().filter(|(i, _)| a.sheet.is_none_or(|n| n == *i)) {
            for item in &sheet.items {
                let o = Obj { item, net: nl.items.get(&(i, item.id)).map(String::as_str) };
                if q.matches(&o) {
                    found.push((Sel::Sheet { sheet: i, id: item.id.0 }, json!({"sheet": i, "id": item.id.0, "kind": item.kind.title(), "name": o.name()})));
                }
            }
        }
        if a.select {
            if !a.add {
                s.selection.clear();
            }
            for (sel, _) in &found {
                if !s.selection.contains(sel) {
                    s.selection.push(*sel);
                }
            }
        }
        Ok(json!({"count": found.len(), "items": found.into_iter().map(|f| f.1).collect::<Vec<_>>(), "selected": s.selection.len(), "warnings": q.warnings}))
    });

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn the_sch_filter_selects_by_value_kind_and_net() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let r1 = s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["1000mil", "1000mil"], "designator": "R1", "value": "10k"})).unwrap();
        let pin = &r1["pins"][0]["at"];
        s.run("sch.place.part", json!({"sheet": 0, "part": "RES-0603", "at": ["2000mil", "1000mil"], "designator": "R2", "value": "1k"})).unwrap();
        // The wire reaches R1.1: the netlist names only nets that have pins.
        s.run("sch.place.wire", json!({"sheet": 0, "points": [[0, 0], [pin["x"], 0], [pin["x"], pin["y"]]]})).unwrap();
        s.run("sch.place.net_label", json!({"sheet": 0, "at": [0, 0], "text": "SDA"})).unwrap();
        let r = s.run("sch.select.query", json!({"sheet": 0, "query": "IsComponent and Comment = '10k'"})).unwrap();
        assert_eq!(r["count"], 1, "{r:#}");
        assert_eq!(r["items"][0]["name"], "R1");
        assert_eq!(s.selection.len(), 1);
        let r = s.run("sch.select.query", json!({"query": "ObjectKind = 'NetLabel' or IsWire"})).unwrap();
        assert_eq!(r["count"], 2, "{r:#}");
        assert_eq!(r["warnings"], json!([]));
        let r = s.run("sch.select.query", json!({"query": "IsWire and Net = 'SDA'", "add": true})).unwrap();
        assert_eq!((r["count"].as_u64(), r["selected"].as_u64()), (Some(1), Some(2)), "{r:#}");
        let r = s.run("sch.select.query", json!({"query": "Designator = 'R2'", "select": false})).unwrap();
        assert_eq!((r["count"].as_u64(), s.selection.len()), (Some(1), 2));
        let e = s.run("sch.select.query", json!({"query": "IsComponent and"})).unwrap_err().to_string();
        assert!(e.contains("Write queries like"), "{e}");
    }

    #[test]
    fn the_sch_filter_matches_an_image_without_a_warning() {
        let mut s = coppercraft_engine::session();
        s.run("sch.sheet.add", json!({"name": "Main"})).unwrap();
        let id = s.project.new_id();
        let image = coppercraft_model::sch::Image {
            a: coppercraft_model::geom::pt(0, 0),
            b: coppercraft_model::geom::pt(1_000_000, 1_000_000),
            hash: String::new(),
            keep_aspect: false,
            border: false,
        };
        s.project.sheets[0].items.push(coppercraft_model::sch::Item {
            id,
            origin: None,
            style: Default::default(),
            kind: coppercraft_model::sch::Kind::Image(image),
        }.into());
        let r = s.run("sch.select.query", json!({"query": "IsImage", "select": false})).unwrap();
        assert_eq!(r["count"], 1, "{r:#}");
        assert_eq!(r["items"][0]["kind"], "Image");
        assert_eq!(r["warnings"], json!([]), "{r:#}");
    }
}
