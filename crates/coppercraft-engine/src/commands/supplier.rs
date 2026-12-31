//! Find Parts: look a part up in the JLCPCB / LCSC parts library, attach its numbers to
//! a placed component, or make a library part from it. Only the query text leaves the machine.

use super::sheets;
use crate::{Command, Error, Result, params, params_part};
use coppercraft_model::{Id, sch};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::PathBuf;

pub fn all() -> Vec<&'static Command> {
    vec![&PART_SEARCH_SUPPLIER, &PART_SUPPLIER_ATTACH, &PART_SUPPLIER_CREATE]
}

const ENDPOINT: &str = "https://jlcpcb.com/api/overseas-pcb-order/v1/shoppingCart/smtGood/selectSmtComponentList";
/// How long a cached answer is used without asking again.
const FRESH_SECS: u64 = 24 * 3600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Price {
    from: u64,
    to: u64,
    usd: f64,
}

/// One listing, as kept in the cache and returned by the search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Hit {
    mpn: String,
    manufacturer: String,
    description: String,
    package: String,
    category: String,
    lcsc: String,
    stock: u64,
    /// `basic` (no extra feeder fee at JLCPCB) or `extended`.
    library: String,
    datasheet: String,
    url: String,
    prices: Vec<Price>,
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    fetched: u64,
    query: String,
    hits: Vec<Hit>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Text with the Chinese the listing sometimes carries dropped.
fn latin(s: &str) -> String {
    s.chars().filter(|c| (*c as u32) < 0x2e80).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The hits in a raw `selectSmtComponentList` answer.
fn parse(raw: &str) -> std::result::Result<Vec<Hit>, String> {
    let v: Value = serde_json::from_str(raw).map_err(|_| "the parts library answered with something that is not JSON".to_string())?;
    if v["code"].as_i64().is_some_and(|c| c != 200) {
        return Err(format!("the parts library refused the search: {}", v["message"].as_str().unwrap_or("no reason given")));
    }
    let list = v["data"]["componentPageInfo"]["list"].as_array().ok_or("the parts library answer has no result list")?;
    let text = |x: &Value, k: &str| x[k].as_str().unwrap_or("").trim().to_string();
    Ok(list
        .iter()
        .filter(|x| x["componentCode"].is_string())
        .map(|x| {
            let (cat, spec) = (latin(&text(x, "componentTypeEn")), latin(&text(x, "erpComponentName")));
            Hit {
                mpn: text(x, "componentModelEn"),
                manufacturer: text(x, "componentBrandEn"),
                description: if spec.is_empty() { cat.clone() } else { format!("{cat}: {spec}") },
                package: text(x, "componentSpecificationEn"),
                category: cat,
                lcsc: text(x, "componentCode"),
                stock: x["stockCount"].as_u64().unwrap_or(0),
                library: if x["componentLibraryType"] == "base" { "basic" } else { "extended" }.into(),
                datasheet: text(x, "dataManualUrl"),
                url: text(x, "lcscGoodsUrl"),
                prices: x["componentPrices"].as_array().map(|l| l.iter().map(|p| Price { from: p["startNumber"].as_u64().unwrap_or(0), to: p["endNumber"].as_u64().unwrap_or(0), usd: p["productPrice"].as_f64().unwrap_or(0.0) }).collect()).unwrap_or_default(),
            }
        })
        .collect())
}

/// Ask the parts library (system curl, nothing but the query in the request), or read the recorded answer.
fn download(fixture: Option<&std::path::Path>, query: &str, limit: usize) -> std::result::Result<String, String> {
    if let Some(f) = fixture {
        return std::fs::read_to_string(f).map_err(|_| "offline (no recorded answer)".to_string());
    }
    let body = json!({"keyword": query, "currentPage": 1, "pageSize": limit}).to_string();
    let out = std::process::Command::new("curl")
        .args(["-s", "-f", "-m", "20", "-A", "Mozilla/5.0 (compatible; Coppercraft)", "-H", "content-type: application/json", "-d", &body, ENDPOINT])
        .output()
        .map_err(|e| format!("cannot run curl ({e})"))?;
    if !out.status.success() {
        return Err(format!("cannot reach jlcpcb.com (curl exit {})", out.status.code().unwrap_or(-1)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn cache_file(dir: &std::path::Path, query: &str, limit: usize) -> PathBuf {
    let name: String = query.to_ascii_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
    dir.join(format!("{name}-{limit}.json"))
}

/// The hits for `query`, from the cache when it is under a day old, else from the parts library;
/// an older cached answer stands in when the library cannot be reached. Returns the source too.
fn lookup_in(dir: &std::path::Path, fixture: Option<&std::path::Path>, query: &str, limit: usize, refresh: bool, cache_only: bool) -> Result<(Vec<Hit>, &'static str, u64)> {
    let file = cache_file(dir, query, limit);
    let cached: Option<CacheFile> = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok())
        .filter(|c: &CacheFile| c.query.eq_ignore_ascii_case(query));
    if let Some(c) = &cached
        && (cache_only || (!refresh && now().saturating_sub(c.fetched) < FRESH_SECS))
    {
        return Ok((c.hits.clone(), if cache_only && now().saturating_sub(c.fetched) >= FRESH_SECS { "stale cache" } else { "cache" }, c.fetched));
    }
    if cache_only {
        return Err(Error::Refused(format!("no saved answer for \"{query}\"; search again with the network on")));
    }
    match download(fixture, query, limit).and_then(|raw| parse(&raw)) {
        Ok(hits) => {
            let c = CacheFile { fetched: now(), query: query.into(), hits };
            if std::fs::create_dir_all(dir).is_ok() {
                let _ = std::fs::write(&file, serde_json::to_string(&c).unwrap_or_default());
            }
            Ok((c.hits, if fixture.is_some() { "fixture" } else { "network" }, c.fetched))
        }
        Err(e) => match cached {
            Some(c) => Ok((c.hits, "stale cache", c.fetched)),
            None => Err(Error::Refused(format!("{e}, and no earlier answer for \"{query}\" is saved; connect to the internet and search again, or enter the MPN and LCSC number by hand with sch.set_param"))),
        },
    }
}

/// Download (or read the cache of) a search without a session, so the app can do it on a background
/// thread and then ask `part.search.supplier` with `cache_only: true`. Errors are the refusal text.
pub fn warm(dir: PathBuf, fixture: Option<PathBuf>, query: &str, limit: usize) -> std::result::Result<(), String> {
    lookup_in(&dir, fixture.as_deref(), query.trim(), limit.clamp(1, 100), false, false).map(|_| ()).map_err(|e| e.to_string())
}

cmd!(PART_SEARCH_SUPPLIER, "part.search.supplier", "Find Parts", "Search the JLCPCB / LCSC parts library by manufacturer part number or keywords (`AMS1117`, `RC0603FR-0710KL`, `10k 0603`). Each result has MPN, manufacturer, description, package, LCSC number, stock, basic or extended library, datasheet, price breaks in USD, `in_library` (the id of a library part with that MPN, else null) and `can_create` (a footprint generator fits the package). Only the query text is sent. Answers are saved on disk for a day; without a network an older saved answer is used, and with none the command refuses.", edits: false, effect: Files,
    example: json!({"query": "AMS1117", "limit": 10}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            query: String,
            #[serde(default)]
            limit: Option<usize>,
            #[serde(default)]
            refresh: bool,
            /// Use only what is saved on disk, however old (the app downloads on a background thread first).
            #[serde(default)]
            cache_only: bool,
        }
        let a: A = params("part.search.supplier", v)?;
        let q = a.query.trim();
        if q.is_empty() {
            return Err(Error::Refused("`query` is empty; give a manufacturer part number or keywords such as \"AMS1117\"".into()));
        }
        let limit = a.limit.unwrap_or(20).clamp(1, 100);
        let (hits, source, fetched) = lookup_in(&s.supplier_cache, s.supplier_fixture.as_deref(), q, limit, a.refresh, a.cache_only)?;
        let results: Vec<Value> = hits
            .iter()
            .map(|h| {
                let lib = s.library.parts.iter().find(|p| !h.mpn.is_empty() && p.mpn.eq_ignore_ascii_case(&h.mpn)).map(|p| p.id.clone());
                let mut r = serde_json::to_value(h).unwrap_or_default();
                r["in_library"] = json!(lib);
                let base = coppercraft_parts::supplier::from_package(&h.package, &h.category);
                r["can_create"] = json!(base.is_some());
                r["needs_pins"] = json!(base.is_none_or(|p| coppercraft_parts::supplier::needs_pin_names(&p)));
                r
            })
            .collect();
        Ok(json!({"query": q, "source": source, "fetched": fetched, "count": results.len(), "results": results}))
    });

cmd!(PART_SUPPLIER_ATTACH, "part.supplier.attach", "Use Supplier Part", "Put a supplier search result's MPN, LCSC number and manufacturer on a placed schematic component (then pcb.update_from_schematic carries them to the board). The component keeps its symbol and footprint; check that the footprint fits the package.", edits: true, effect: Files,
    example: json!({"sheet": 0, "id": 12, "mpn": "AMS1117-3.3", "lcsc": "C6186", "manufacturer": "Advanced Monolithic Systems"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            sheet: usize,
            id: u64,
            mpn: String,
            lcsc: String,
            #[serde(default)]
            manufacturer: Option<String>,
            #[serde(default)]
            datasheet: Option<String>,
        }
        let a: A = params("part.supplier.attach", v)?;
        if a.mpn.trim().is_empty() || a.lcsc.trim().is_empty() {
            return Err(Error::Refused("`mpn` and `lcsc` are both needed; take them from a part.search.supplier result".into()));
        }
        let item = super::sheet_mut(s, a.sheet)?.items.iter_mut().find(|i| i.id == Id(a.id)).ok_or_else(|| Error::Refused(format!("no item {} on sheet {}", a.id, a.sheet)))?;
        let sch::Kind::Component(c) = &mut item.kind else { return Err(Error::Refused(format!("item {} is not a component; select a placed part first", a.id))) };
        let mut set = vec![("MPN", a.mpn.trim().to_string()), ("LCSC", a.lcsc.trim().to_string())];
        set.extend(a.manufacturer.filter(|m| !m.is_empty()).map(|m| ("Manufacturer", m)));
        set.extend(a.datasheet.filter(|d| !d.is_empty() && !coppercraft_model::param(&c.params, "Datasheet").is_some_and(|x| !x.is_empty())).map(|d| ("Datasheet", d)));
        let names: Vec<&str> = set.iter().map(|(n, _)| *n).collect();
        let names = names.join(", ");
        for (n, val) in set {
            sheets::set_param(&mut c.params, n, val);
        }
        Ok(json!({"designator": c.designator, "set": names}))
    });

cmd!(PART_SUPPLIER_CREATE, "part.supplier.create", "Create Part from Supplier Result", "Make a library part from a supplier search result when a footprint generator fits its package (0402 to 1206 resistors, capacitors and LEDs, SOT-23-3/5/6, SOT-223, SOIC-8/14/16, TSSOP-14/20/28). The part is added to `out` (a .cclib; default the project's library) with the MPN, manufacturer, LCSC number and datasheet link, and comes in Unverified: check pins and land pattern against the datasheet before ordering boards. The listing gives no pinout, so anything but a resistor, capacitor or LED needs the datasheet's pin table too, as library.create_part takes it: `pins` or `pins_csv`. For any other package (a QFN, a QFP, a connector) add `footprint` as well (`{\"ipc\": \"qfn\", \"dims\": {...}}` or `{\"generator\": ...}`). The listing still gives the MPN, manufacturer, LCSC number, description and datasheet.", edits: false, effect: Files,
    example: json!({"mpn": "AMS1117-3.3", "manufacturer": "Advanced Monolithic Systems", "package": "SOT-223", "pins_csv": "1, GND, power_in\n2, VOUT, power_out\n3, VIN, power_in", "category": "Voltage Regulators - Linear, Low Drop Out (LDO) Regulators", "lcsc": "C6186", "datasheet": "https://www.lcsc.com/datasheet/lcsc_datasheet_2410121508_Advanced-Monolithic-Systems-AMS1117-3-3_C6186.pdf"}),
    run: |s, v| {
        #[derive(Deserialize)]
        struct A {
            mpn: String,
            #[serde(default)]
            manufacturer: String,
            package: String,
            #[serde(default)]
            category: String,
            #[serde(default)]
            description: String,
            lcsc: String,
            #[serde(default)]
            datasheet: String,
            #[serde(default)]
            id: Option<String>,
            #[serde(default)]
            out: Option<String>,
        }
        let custom = ["pins", "pins_csv", "footprint"].iter().any(|k| v.get(*k).is_some());
        // With pins of its own, what else is given describes the part, as for library.create_part.
        let a: A = if custom { params_part("part.supplier.create", &v)? } else { params("part.supplier.create", v.clone())? };
        let id = a.id.clone().unwrap_or_else(|| a.mpn.trim().to_string());
        if id.is_empty() {
            return Err(Error::Refused("`mpn` is empty; take it from a part.search.supplier result".into()));
        }
        if s.library.get(&id).is_some() {
            return Err(Error::Refused(format!("the library already has a part `{id}`; use part.supplier.attach to put its LCSC number on a placed component, or pass another `id`")));
        }
        if custom {
            // The datasheet's pins and package through library.create_part's builder; the listing names the part.
            let package = coppercraft_parts::supplier::from_package(&a.package, &a.category);
            if v.get("footprint").is_none() && package.is_none() {
                return Err(Error::Refused(format!("with `pins` or `pins_csv`, give `footprint` too: {{\"ipc\": \"qfn\", \"dims\": {{...}}}} with the package numbers of {}'s datasheet, or {{\"generator\": \"soic\", \"pins\": 8}}", a.mpn)));
            }
            let drawn = package.filter(|_| v.get("footprint").is_none()).map(|p| p.footprint);
            let mut b = v;
            if let Some(o) = b.as_object_mut() {
                o.retain(|k, _| !["package", "category", "lcsc", "out"].contains(&k.as_str()));
            }
            b["id"] = json!(id);
            if a.description.is_empty() {
                b["description"] = json!(a.category);
            }
            let (mut part, guessed) = super::library::build_part_on(s, &b, drawn).map_err(|e| match e {
                Error::Refused(m) => Error::Refused(m.replace("for library.create_part", "for part.supplier.create")),
                e => e,
            })?;
            if let Some(e) = super::library::unnamed(&part) {
                return Err(e);
            }
            part.params.retain(|p| !p.name.eq_ignore_ascii_case("LCSC"));
            if !a.lcsc.trim().is_empty() {
                part.params.push(coppercraft_model::Param { name: "LCSC".into(), value: a.lcsc.trim().into() });
            }
            part.source = format!("JLCPCB parts library {}, {}: pins and package as given from the datasheet; check them against it", a.lcsc.trim(), coppercraft_outjob::today());
            let (pins, pads) = (part.symbol.pins.len(), part.footprint.items.iter().filter(|i| matches!(i.kind, coppercraft_model::pcb::Kind::Pad(_))).count());
            let file = super::library::store_import(s, a.out.as_deref(), vec![part])?;
            return Ok(json!({"part": id, "file": file, "verified": false, "pins": pins, "pads": pads, "guessed_types": guessed, "note": "check pins and land pattern against the datasheet, then library.verify"}));
        }
        let base = coppercraft_parts::supplier::from_package(&a.package, &a.category).ok_or_else(|| Error::Refused(format!("no footprint generator fits package `{}`; send the datasheet's pin table (`pins_csv`) and package numbers (`footprint`: {{\"ipc\": \"qfn\", \"dims\": {{...}}}}, see library.footprints) with this result", a.package)))?;
        if coppercraft_parts::supplier::needs_pin_names(&base) {
            return Err(Error::Refused(format!("the listing does not say what the {} pins of {} are; add them from its datasheet{}: `pins_csv` as \"1, GND, power_in\\n2, VOUT, power_out\". The {} footprint is filled in for you", base.symbol.pins.len(), a.mpn, if a.datasheet.is_empty() { String::new() } else { format!(" ({})", a.datasheet) }, base.footprint.name)));
        }
        let mut part = coppercraft_parts::supplier::name_part(base, &a.mpn, &a.manufacturer, &a.description, a.lcsc.trim(), &a.datasheet, &coppercraft_outjob::today());
        part.id = id.clone();
        let file = super::library::store_import(s, a.out.as_deref(), vec![part])?;
        Ok(json!({"part": id, "file": file, "verified": false, "note": "generic symbol; check pins and land pattern against the datasheet"}))
    });

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Session;

    fn fixture() -> Session {
        let mut s = crate::session();
        let dir = std::env::temp_dir().join(format!("coppercraft-supplier-{}-{}-{}", std::process::id(), now(), { static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0); N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }));
        let _ = std::fs::remove_dir_all(&dir);
        s.supplier_cache = dir.join("cache");
        s.supplier_fixture = Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/jlc_ams1117.json")));
        s
    }

    #[test]
    fn search_reads_the_recording_caches_it_and_refuses_offline() {
        let mut s = fixture();
        let r = s.run("part.search.supplier", json!({"query": "AMS1117"})).unwrap();
        assert_eq!(r["source"], "fixture");
        let first = &r["results"][0];
        assert_eq!(first["mpn"], "AMS1117-1.8");
        assert_eq!(first["lcsc"], "C6185");
        assert_eq!(first["package"], "SOT-223");
        assert_eq!(first["manufacturer"], "Advanced Monolithic Systems");
        assert_eq!(first["library"], "extended");
        assert_eq!(r["results"][1]["library"], "basic");
        assert!(first["stock"].as_u64().unwrap() > 0 && first["prices"][0]["usd"].as_f64().unwrap() > 0.0, "{first}");
        assert!(first["datasheet"].as_str().unwrap().starts_with("https://"));
        assert_eq!(first["can_create"], true);
        // Offline: the saved answer serves the same query, a new query refuses and says so.
        s.supplier_fixture = Some(PathBuf::from("/nonexistent/none.json"));
        let r = s.run("part.search.supplier", json!({"query": "AMS1117"})).unwrap();
        assert_eq!(r["source"], "cache");
        let e = s.run("part.search.supplier", json!({"query": "LM358"})).unwrap_err().to_string();
        assert!(e.contains("offline") && e.contains("connect to the internet"), "{e}");
        let r = s.run("part.search.supplier", json!({"query": "AMS1117", "refresh": true})).unwrap();
        assert_eq!(r["source"], "stale cache");
        // The app downloads on a thread (`warm`), then reads only the disk.
        let e = s.run("part.search.supplier", json!({"query": "TL431", "cache_only": true})).unwrap_err().to_string();
        assert!(e.contains("no saved answer"), "{e}");
        assert!(warm(s.supplier_cache.clone(), Some(PathBuf::from("/nonexistent/none.json")), "NE555", 10).unwrap_err().contains("offline"));
        let fix = s.supplier_cache.parent().unwrap().join("fixture.json");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/jlc_ams1117.json"), &fix).unwrap();
        warm(s.supplier_cache.clone(), Some(fix), "AMS1117-X", 25).unwrap();
        let r = s.run("part.search.supplier", json!({"query": "AMS1117-X", "limit": 25, "cache_only": true})).unwrap();
        assert_eq!(r["count"], 6);
    }

    #[test]
    fn cached_answers_are_used_only_for_the_query_that_asked_for_them() {
        let mut s = fixture();
        let r = s.run("part.search.supplier", json!({"query": "10k 0603"})).unwrap();
        assert_eq!(r["source"], "fixture");
        s.supplier_fixture = Some(PathBuf::from("/nonexistent/none.json"));
        for other in ["10k_0603", "10k/0603"] {
            let e = s.run("part.search.supplier", json!({"query": other})).unwrap_err().to_string();
            assert!(e.contains("offline") && e.contains(other), "{e}");
        }
        assert_eq!(s.run("part.search.supplier", json!({"query": "10k 0603"})).unwrap()["source"], "cache");
    }

    #[test]
    fn a_result_is_attached_to_a_component_or_made_into_an_unverified_part() {
        let mut s = fixture();
        let dir = s.supplier_cache.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        s.run("project.save", json!({"path": dir.join("t.ccprj")})).unwrap();
        s.run("sch.sheet.add", json!({"name": "A"})).ok();
        let placed = s.run("sch.place.part", json!({"sheet": 0, "part": "SOT-223", "at": ["1000mil", "1000mil"], "designator": "U1"})).unwrap();
        let id = placed["id"].as_u64().unwrap();
        let hits = s.run("part.search.supplier", json!({"query": "AMS1117"})).unwrap();
        let h = &hits["results"][1];
        s.run("part.supplier.attach", json!({"sheet": 0, "id": id, "mpn": h["mpn"], "lcsc": h["lcsc"], "manufacturer": h["manufacturer"]})).unwrap();
        let c = s.project.sch_components().find(|(_, c)| c.designator == "U1").unwrap().1;
        assert_eq!(coppercraft_model::param(&c.params, "LCSC"), Some("C6186"));
        assert_eq!(coppercraft_model::param(&c.params, "MPN"), Some("AMS1117-3.3"));
        // The starter library already has the 3.3 V part, so creating it again is refused.
        let e = s.run("part.supplier.create", json!({"mpn": h["mpn"], "package": h["package"], "category": h["category"], "lcsc": h["lcsc"]})).unwrap_err().to_string();
        assert!(e.contains("already has a part"), "{e}");
        assert_eq!(hits["results"][1]["in_library"], "AMS1117-3.3");
        let h = &hits["results"][5];
        // The listing has no pinout: bare numbers are refused, the datasheet's names are enough.
        assert_eq!(h["needs_pins"], true);
        let mut ask = json!({"mpn": h["mpn"], "manufacturer": h["manufacturer"], "package": h["package"], "category": h["category"], "lcsc": h["lcsc"], "datasheet": h["datasheet"]});
        let e = s.run("part.supplier.create", ask.clone()).unwrap_err().to_string();
        assert!(e.contains("does not say what the 3 pins") && e.contains("pins_csv") && e.contains("https://"), "{e}");
        ask["pins_csv"] = json!("1, 1, passive\n2, 2, passive\n3, 3, passive");
        let e = s.run("part.supplier.create", ask.clone()).unwrap_err().to_string();
        assert!(e.contains("numbers but no names"), "{e}");
        assert!(s.library.get("AMS1117-1.2").is_none());
        ask["pins_csv"] = json!("1, GND, power_in\n2, VOUT, power_out\n3, VIN, power_in");
        let made = s.run("part.supplier.create", ask).unwrap();
        assert_eq!(made["part"], "AMS1117-1.2");
        let p = s.library.get("AMS1117-1.2").unwrap();
        assert_eq!(p.footprint.name, "SOT-223-3_TabPin2");
        assert_eq!(p.trust().label(), "no");
        assert_eq!(coppercraft_model::param(&p.params, "LCSC"), Some("C14529"));
        assert!(p.datasheet.starts_with("https://example.com/datasheets/"));
        // The library now has that MPN, so the next search says so.
        let again = s.run("part.search.supplier", json!({"query": "AMS1117"})).unwrap();
        assert_eq!(again["results"][5]["in_library"], "AMS1117-1.2");
        let e = s.run("part.supplier.create", json!({"mpn": "X", "package": "QFN-48", "lcsc": "C1"})).unwrap_err().to_string();
        assert!(e.contains("no footprint generator") && e.contains("pins_csv"), "{e}");
        // A resistor's pins need no names.
        let r = s.run("part.supplier.create", json!({"mpn": "R-TEST-10K", "package": "0603", "category": "Chip Resistor - Surface Mount", "lcsc": "C1"})).unwrap();
        assert_eq!(r["part"], "R-TEST-10K");
        std::fs::remove_dir_all(dir).ok();
    }

    /// A package no quick generator fits is made from the datasheet's pin table and package numbers,
    /// keeping what the listing gives.
    #[test]
    fn a_qfn_result_is_made_from_the_datasheet_pin_table_and_dims() {
        let mut s = fixture();
        let dir = s.supplier_cache.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        s.run("project.save", json!({"path": dir.join("q.ccprj")})).unwrap();
        let pins: String = (1..=36).map(|n| format!("{n}, P{n}, bidir\n")).collect();
        let dims = json!({"pins": 36, "pitch": 0.5, "body": [5.9, 6.1], "lead_len": [0.3, 0.5], "lead_w": [0.18, 0.3], "ep": [3.6, 3.8]});
        let hit = json!({"mpn": "TEST-QFN36", "manufacturer": "Test", "package": "QFN-36-EP(6x6)", "category": "Interface ICs", "lcsc": "", "datasheet": "https://example.invalid/ds.pdf"});
        let mut no_fp = hit.clone();
        no_fp["pins_csv"] = json!(pins);
        let e = s.run("part.supplier.create", no_fp.clone()).unwrap_err().to_string();
        assert!(e.contains("give `footprint` too"), "{e}");
        let mut a = no_fp;
        a["footprint"] = json!({"ipc": "qfn", "dims": dims});
        let r = s.run("part.supplier.create", a).unwrap();
        assert_eq!((r["pins"].as_u64(), r["pads"].as_u64(), &r["verified"]), (Some(37), Some(37), &json!(false)), "{r}");
        let p = s.library.get("TEST-QFN36").unwrap();
        assert_eq!((p.mpn.as_str(), p.manufacturer.as_str(), p.description.as_str()), ("TEST-QFN36", "Test", "Interface ICs"));
        assert_eq!(p.datasheet, "https://example.invalid/ds.pdf");
        assert_eq!(p.symbol.pins.iter().find(|pin| pin.number == "7").unwrap().name, "P7");
        assert!(p.footprint_source.as_ref().unwrap()["standard"].as_str().unwrap().contains("IPC-7351B"));
        assert_eq!(p.trust().label(), "no");
        assert!(p.source.contains("pins and package as given"), "{}", p.source);
        std::fs::remove_dir_all(dir).ok();
    }
}
