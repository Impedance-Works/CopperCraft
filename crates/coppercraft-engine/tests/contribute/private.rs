//! What the independent review got through Contribute Part, each with the way it is stopped now.

use super::*;
use std::collections::BTreeSet;

fn param(name: &str, value: &str) -> Param {
    Param { name: name.into(), value: value.into() }
}

impl World {
    /// Each text as the description of a part of its own, and the kinds of problem the check has with it.
    fn judged(&mut self, texts: &[&str]) -> Vec<Vec<String>> {
        let base = Part { model3d: String::new(), ..private_part(&self.root) };
        let ids: Vec<String> = (0..texts.len()).map(|n| format!("T{n:03}")).collect();
        for (id, text) in ids.iter().zip(texts) {
            self.s.add_project_part(Part { id: id.clone(), mpn: String::new(), description: text.to_string(), ..base.clone() });
        }
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let c = self.check(&ids);
        let kinds = |id: &str| c["problems"].as_array().unwrap().iter().filter(|p| p["part"] == id).map(|p| p["kind"].as_str().unwrap().to_string()).collect();
        ids.iter().map(|id| kinds(id)).collect()
    }

    fn put(&mut self, id: &str, change: impl FnOnce(&mut Part)) {
        let mut p = Part { id: id.into(), mpn: format!("{id}-9"), model3d: String::new(), ..private_part(&self.root) };
        change(&mut p);
        self.s.add_project_part(p);
    }

    fn run(&mut self, id: &str, params: Value) -> Result<Value, String> {
        self.s.run(id, params).map_err(|e| e.to_string())
    }

    /// Every object the shared repository holds, named by a ref or not.
    fn objects(&self) -> BTreeSet<String> {
        sh(&self.bare, &["cat-file", "--batch-all-objects", "--batch-check"]).lines().map(String::from).collect()
    }
}

/// Every file under `dir` with its content.
fn files(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
        if e.file_type().unwrap().is_dir() { out.extend(files(&e.path())) } else { out.insert(e.path(), std::fs::read(e.path()).unwrap()); }
    }
    out
}

#[test]
fn links_file_locations_and_prices_are_stopped_in_every_text() {
    let mut w = World::new("texts");
    let bad = [
        // Links.
        "https://wiki.acme.corp/ds?token=SECRETTOK", "https://sam:hunter2@example.com/a.pdf", "https://example.com/a.pdf?key=abc", "see (https://example.com/a.pdf#auth=1)", "https://nas.home.arpa/a.pdf", "http://nas.fritz.box/a",
        "wiki.acme.corp/ds?token=SECRETTOK", "nas.local:8080/a", "sam@example.com", "sam:hunter2@example.com/a.pdf", "ftp://nas/a", "ssh://git@example.com/a.git", "https://192.168.1.4/a.pdf", "x=https://nas/a.pdf",
        // Places.
        "(\\\\nas\\clients)", "\\\\nas\\clients", "/srv/", "from /data/zz", "(/srv/parts)", "%USERPROFILE%\\zz", "$HOME/zz", "${HOME}/zz", "../../clients/", "..\\clients\\zz", "Clients\\Acme\\zz.pdf", "file:a", "path=/home/sam", "C:\\zz", "\u{ff0f}Users\u{ff0f}sam", "//nas/clients",
        // Prices.
        "0.12USD", "USD0.12", "$.12", "1.20 usd", "CAD 1.20", "Price: 0.45", "price 0.45 each", "cost=2", "12 cents", "0,12 \u{20ac}", "CHF 1.10", "USD 1.20 each", "EUR5", "1.1 uSD, 1.20 USD",
        // What a reader of the list would not see.
        "a\u{200b}b", "a\u{202e}b", "a\u{0}b", "a\u{e0041}b",
    ];
    let through: Vec<&str> = bad.iter().zip(w.judged(&bad)).filter(|(_, k)| *k != ["private"]).map(|(t, _)| *t).collect();
    assert_eq!(through, Vec::<&str>::new(), "these got through");
}

#[test]
fn ordinary_part_text_is_not_refused() {
    let mut w = World::new("ordinary");
    let good = [
        "", "0.12 A", "1/4 W", "USB", "and/or", "10%/\u{b0}C", "\u{b1}1%/\u{b5}s", "IN+/OUT-", "/RESET", "/CS", "/WR/RD", "/DATA/CLK", "ADDR/DATA/CTRL", "SDA/MOSI", "R\\E\\S\\E\\T\\", "US$", "EUROPE", "1:1 transformer", "A//B", "(R1//R2)", "0402/0603",
        "Op-amp, rail to rail (https://example.com/home/a.pdf)", "See https://www.ti.com/lit/ds/symlink/tlv9061.pdf.", "600R@100MHz ferrite", "5V @ 2A", "1.5A@2.5V", "3D CAD 2020 model", "GBP206 bridge", "INR 18650 cell", "INR18650-25R", "AUD0603", "Low cost 2.4 GHz radio", "Low price 1.8V op amp",
        "100 mA, 3.3 V LDO, SOT-23-5", "50 % duty", "VCC/2", "1.27mm pitch 2x5", "N.C.", "D+/D-", "I\u{b2}C/SPI", "Try 2 of 3", "Caf\u{e9} \u{3a9} \u{3bc}F",
        "uSD 8 contacts", "Socket for uSD, 1.1 mm pitch", "Try 3.3 V", "AUD 1 / AUD 2", "Fixed/var/adj", "10k //5k", "1A@Vin.max",
    ];
    let refused: Vec<(&str, Vec<String>)> = good.iter().zip(w.judged(&good)).filter(|(_, k)| !k.is_empty()).map(|(t, k)| (*t, k)).collect();
    assert_eq!(refused, vec![]);
}

/// What only may be a price or a place is sent, with a word about it beside the text.
#[test]
fn a_text_that_may_be_a_price_or_a_place_is_pointed_out() {
    let mut w = World::new("doubt");
    for (id, text, why) in [("W1", "AUD 1 / AUD 2", "price"), ("W2", "Fixed/var/adj", "folder"), ("W3", "1A@Vin.max", "email"), ("W4", "EUR 3 net", "price"),
        ("W6", "CAD 1.20 Mouser", "price"), ("W7", "SEK 2.50 excluding", "price"), ("W8", "INR 45.50 landed", "price"), ("W9", "PLN 1,20 netto", "price"), ("X1", "price 0.45 from Mouser", "price"), ("X2", "cost 0.45", "price"),
        ("X3", "GBP5 each", "price"), ("X4", "NZD12 ea", "price"), ("X5", "AUD5", "price"), ("X6", "uSD1.20 each", "price"), ("X7", "//5nas/clients/x", "folder"), ("X8", "Fixed/srv/acme/x", "folder")] {
        w.put(id, |p| p.description = text.into());
        let c = w.check(&[id]);
        let d = &c["doubtful"][0];
        assert!(c["ready"] == true && d["part"] == id && d["what"] == "description" && d["text"] == text && d["why"].as_str().unwrap().contains(why), "{c}");
        assert!(c["warnings"].to_string().contains(why) && c["warnings"].to_string().contains(text), "{c}");
    }
    w.put("W5", |p| p.description = "uSD 8 contacts, 10k //5k, Try 3.3 V".into());
    assert_eq!(w.check(&["W5"])["doubtful"], json!([]));
    for text in ["Socket for uSD, 1.1 mm pitch", "Low cost 2.4 GHz radio", "Low cost 8-bit MCU", "Low price 1.8V op amp", "GBP206 bridge", "INR 18650 cell", "INR18650-25R", "AUD0603", "3D CAD 2020 model", "addr/data/ctrl", "(R1//R2)"] {
        w.put("W5", |p| p.description = text.into());
        assert_eq!(w.check(&["W5"])["doubtful"], json!([]), "{text}");
    }
}

#[test]
fn the_rules_reach_every_field_not_only_the_description() {
    let mut w = World::new("fields");
    let link = "https://wiki.acme.corp/ds";
    w.put("F1", |p| p.manufacturer = link.into());
    w.put("F2", |p| p.params = vec![param("Value", link)]);
    w.put("F3", |p| p.symbol.pins[0].hidden_net = Some(link.into()));
    w.put("F4", |p| p.footprint.name = link.into());
    w.put("F5", |p| p.symbol.shapes.push(sch::Shape::Text(sch::Text { at: pt(0, 0), text: "ok".into(), size: 1, angle: 0.0, justify: Default::default(), font: pcb::TextFont::TrueType { family: link.into(), bold: false, italic: false } })));
    w.put("F6", |p| if let pcb::Kind::Pad(d) = &mut p.footprint.items[0].kind { d.name = link.into() });
    let c = w.check(&["F1", "F2", "F3", "F4", "F5", "F6"]);
    for id in ["F1", "F2", "F3", "F4", "F5", "F6"] {
        assert!(c["problems"].as_array().unwrap().iter().any(|p| p["part"] == id && p["kind"] == "private"), "{id}: {}", c["problems"]);
    }
}

#[test]
fn a_datasheet_link_goes_without_its_sign_in_and_query() {
    let mut w = World::new("datasheet");
    let cases = [
        ("https://sam:hunter2@example.com/a.pdf", "https://example.com/a.pdf"), ("https://example.com/a.pdf?key=K1", "https://example.com/a.pdf"), ("https://example.com/a.pdf?auth=K1", "https://example.com/a.pdf"),
        ("https://example.com/a.pdf#K1", "https://example.com/a.pdf"), ("https://example.com/a.pdf;jsessionid=K1?x=2", "https://example.com/a.pdf"), ("https://example.com/a.pdf", "https://example.com/a.pdf"),
        ("https://nas.home.arpa/a.pdf", ""), ("https://nas.fritz.box/a.pdf", ""), ("https://wiki.acme.corp/a.pdf", ""), ("ftp://example.com/a.pdf", ""), ("https://example.com/key=K1/a.pdf", ""),
    ];
    for (n, (link, _)) in cases.iter().enumerate() { w.put(&format!("D{n:02}"), |p| p.datasheet = link.to_string()); }
    let ids: Vec<String> = (0..cases.len()).map(|n| format!("D{n:02}")).collect();
    let c = w.check(&ids.iter().map(String::as_str).collect::<Vec<_>>());
    for (row, (link, want)) in c["parts"].as_array().unwrap().iter().zip(cases) {
        assert_eq!(row["datasheet"], want, "{link}");
        let changed = c["warnings"].as_array().unwrap().iter().any(|x| x.as_str().unwrap().starts_with(row["part"].as_str().unwrap()) && x.as_str().unwrap().contains("datasheet link"));
        assert_eq!(changed, link != want, "{link}: {}", c["warnings"]);
    }
    assert!(!c.to_string().contains("hunter2") && !c.to_string().contains("K1"), "{c}");
}

#[test]
fn the_projects_name_is_found_however_it_is_written() {
    let mut w = World::new("names");
    let bad = ["KestrelPSU", "MyKestrel board", "kestrelpsu", "Kes\u{200b}trel", "\u{ff2b}\u{ff45}\u{ff53}\u{ff54}\u{ff52}\u{ff45}\u{ff4c}", "for KESTREL-7", "kestrel_psu"];
    for (text, kinds) in bad.iter().zip(w.judged(&bad)) {
        assert!(kinds.contains(&"project_name".into()), "{text}: {kinds:?}");
    }
    let mut named = |name: &str, text: &str| {
        w.s.project.name = name.into();
        w.judged(&[text])[0].contains(&"project_name".to_string())
    };
    assert!(named("M\u{fc}hle", "for Mu\u{308}hle") && named("Mu\u{308}hle", "for M\u{fc}hle"), "composed and decomposed");
    assert!(named("Acme Kestrel 2", "AcmeKestrel2 sensor") && named("AcmeSensor", "acme-sensor"), "with and without spaces");
    assert!(named("Volt", "for VoltPSU") && !named("Volt", "Revolting"), "a short name counts where a word starts");
    // Too short to look for: that is said, not passed over.
    w.s.project.name = "PS1".into();
    w.put("SHORT-NAME", |p| p.description = "for PS1".into());
    let c = w.check(&["SHORT-NAME"]);
    assert!(c["warnings"].to_string().contains("PS1") && c["warnings"].to_string().contains("too short"), "{}", c["warnings"]);
}

#[test]
fn the_list_of_texts_is_made_from_the_bytes_that_go_out() {
    let mut w = World::new("sent");
    w.put("LISTED", |p| {
        p.symbol.pins[0].hidden = true;
        p.symbol.pins[0].hidden_net = Some("VDD_SENSE".into());
        p.symbol.shapes.push(sch::Shape::Text(sch::Text { at: pt(0, 0), text: "on symbol".into(), size: 1, angle: 0.0, justify: Default::default(), font: pcb::TextFont::TrueType { family: "Some Sans".into(), bold: false, italic: false } }));
        p.units = vec![Symbol { pins: vec![], ..p.symbol.clone() }];
        p.model3d = private_part(Path::new(&std::env::temp_dir())).model3d;
    });
    let c = w.run("library.contribute.check", json!({"parts": ["LISTED"], "library": "team", "lines": true})).unwrap();
    let _ = std::fs::remove_file(std::env::temp_dir().join(format!("{SECRET}-box.step")));
    // A parameter's name is in what the row is called.
    let sent: BTreeSet<&str> = c["parts"][0]["sent"].as_array().unwrap().iter().flat_map(|x| [x[1].as_str().unwrap(), x[0].as_str().unwrap().trim_start_matches("parameter ")]).collect();
    fn strings<'a>(v: &'a Value, out: &mut BTreeSet<&'a str>) {
        match v {
            Value::String(s) => { out.insert(s); }
            Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
            Value::Object(o) => o.values().for_each(|v| strings(v, out)),
            _ => {}
        }
    }
    let lines: Vec<Value> = c["lines"].as_array().unwrap().iter().map(|l| serde_json::from_str(l.as_str().unwrap()).unwrap()).collect();
    let mut all = BTreeSet::new();
    lines.iter().for_each(|l| strings(l, &mut all));
    // The format's own words, which nobody types.
    let missing: Vec<&&str> = all.iter().filter(|t| !t.is_empty() && !sent.contains(**t) && !["passive", "pad", "rect", "text", "true_type", "left", "bottom_left"].contains(*t)).collect();
    assert_eq!(missing, Vec::<&&str>::new(), "sent but not listed");
    assert!(sent.contains("VDD_SENSE") && sent.contains("Some Sans") && sent.contains("on symbol"), "{sent:?}");
}

#[test]
fn a_send_needs_the_digest_of_what_was_shown() {
    let mut w = World::new("digest");
    w.put("DIG", |_| {});
    let send = |w: &mut World, digest: &Value, more: Value| {
        let mut p = json!({"parts": ["DIG"], "library": "team", "digest": digest});
        p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        w.run("library.contribute", p)
    };
    let (none, state) = (json!({}), w.state());
    let e = w.run("library.contribute", json!({"parts": ["DIG"], "library": "team"})).unwrap_err();
    assert!(e.contains("nothing was sent") && e.contains("library.contribute.check") && e.contains("digest"), "{e}");
    let d = w.check(&["DIG"])["digest"].clone();
    assert!(d.as_str().is_some_and(|d| d.len() == 64) && d == w.check(&["DIG"])["digest"], "{d}");

    // The part, the branch, the author and the library, each changed after it was shown.
    w.put("DIG", |p| p.description = "Changed".into());
    let again = |e: Result<Value, String>| { let e = e.unwrap_err(); assert!(e.contains("nothing was sent") && e.contains("check again"), "{e}") };
    again(send(&mut w, &d, none.clone()));
    w.put("DIG", |_| {});
    assert_eq!(w.check(&["DIG"])["digest"], d);
    again(send(&mut w, &d, json!({"branch": "elsewhere"})));
    let checkout = w.checkout();
    sh(&checkout, &["config", "user.name", "Someone Else"]);
    again(send(&mut w, &d, none.clone()));
    sh(&checkout, &["config", "user.name", "Test Sender"]);
    assert_eq!(w.state(), state);
    std::fs::write(w.work.join("README"), "theirs").unwrap();
    w.others(&["README"]);
    again(send(&mut w, &d, none.clone()));
    let d = w.check(&["DIG"])["digest"].clone();
    send(&mut w, &d, none).unwrap();
    // Not ready: there is nothing to agree to.
    w.put("BAD", |p| p.description = "see /Users/sam".into());
    assert_eq!(w.check(&["BAD"])["digest"], Value::Null);
}

#[test]
fn the_projects_name_is_sent_only_when_the_check_showed_it() {
    let mut w = World::new("accepted");
    w.put("OKAY", |p| p.description = "a kestrel sensor".into());
    let plain = json!({"parts": ["OKAY"], "library": "team"});
    let ok = json!({"parts": ["OKAY"], "library": "team", "project_name_ok": true});
    assert_eq!(w.run("library.contribute.check", plain).unwrap()["digest"], Value::Null);
    let c = w.run("library.contribute.check", ok.clone()).unwrap();
    assert!(c["project_name_in"].to_string().contains("a kestrel sensor") && c["warnings"].to_string().contains("project's name"), "{c}");
    let mut send = json!({"parts": ["OKAY"], "library": "team", "digest": c["digest"]});
    assert!(w.run("library.contribute", send.clone()).unwrap_err().contains("nothing was sent"));
    send["project_name_ok"] = json!(true);
    w.run("library.contribute", send).unwrap();
    // Set where the name is not there, it is another digest than without it.
    w.put("PLAIN", |_| {});
    let a = w.run("library.contribute.check", json!({"parts": ["PLAIN"], "library": "team"})).unwrap();
    let b = w.run("library.contribute.check", json!({"parts": ["PLAIN"], "library": "team", "project_name_ok": true})).unwrap();
    assert_ne!(a["digest"], b["digest"]);
}

#[test]
fn a_check_changes_no_file_of_the_clone_and_nothing_in_the_repository() {
    let mut w = World::new("untouched");
    w.put("LOOK", |_| {});
    // There is something new to fetch, and a tag.
    std::fs::write(w.work.join("README"), "theirs").unwrap();
    w.others(&["README"]);
    sh(&w.work, &["tag", "v2"]);
    sh(&w.work, &["push", "-q", "origin", "v2"]);
    let before = (files(&w.root), w.objects());
    let c = w.check(&["LOOK"]);
    assert_eq!(c["ready"], true, "{c}");
    let after = files(&w.root);
    let changed: Vec<&PathBuf> = before.0.keys().chain(after.keys()).filter(|p| before.0.get(*p) != after.get(*p)).collect();
    assert!(changed.is_empty(), "a check changed {changed:?}");
    assert_eq!(before.1, w.objects());
}

#[test]
fn only_one_commit_reaches_the_repository_whatever_the_clone_holds() {
    let mut w = World::new("alone");
    w.put("ONE", |_| {});
    let checkout = w.checkout();
    // Something private in the clone: a commit, a branch and a tag that git was told to push along.
    std::fs::write(checkout.join("private.txt"), SECRET).unwrap();
    sh(&checkout, &["add", "private.txt"]);
    sh(&checkout, &["commit", "-q", "-m", SECRET]);
    sh(&checkout, &["tag", "-a", "-m", SECRET, "private-tag", "HEAD~1"]);
    sh(&checkout, &["config", "push.followTags", "true"]);
    let elsewhere = w.root.join("elsewhere.git");
    sh(&w.root, &["init", "-q", "--bare", "-b", "main", "elsewhere.git"]);
    sh(&checkout, &["config", "remote.origin.pushurl", elsewhere.to_str().unwrap()]);
    let (before, tip) = (w.objects(), w.tip());
    let r = w.send(&["ONE"]).unwrap();
    assert_eq!(sh(&elsewhere, &["for-each-ref"]), "", "it goes to the address shown");
    let rev = r["rev"].as_str().unwrap();
    assert_eq!(sh(&w.bare, &["for-each-ref", "--format=%(objectname) %(refname)"]), format!("{rev} refs/heads/main"));
    assert_eq!(sh(&w.bare, &["rev-parse", "main^"]), tip);
    // The commit, its folder and the library file: nothing else arrived.
    let new: Vec<String> = w.objects().difference(&before).map(|l| l.split(' ').nth(1).unwrap().to_string()).collect();
    assert_eq!(new.iter().filter(|k| *k == "commit").count(), 1, "{new:?}");
    assert_eq!(new.len(), 3, "{new:?}");
}

#[test]
fn a_branch_that_is_gone_is_not_brought_back() {
    let mut w = World::new("gone");
    w.put("NEWER", |_| {});
    // A branch with something on it was fetched here and then deleted there.
    sh(&w.work, &["checkout", "-q", "-b", "review"]);
    std::fs::write(w.work.join("old.txt"), "withdrawn").unwrap();
    sh(&w.work, &["add", "old.txt"]);
    sh(&w.work, &["commit", "-q", "-m", "withdrawn"]);
    sh(&w.work, &["push", "-q", "origin", "review"]);
    sh(&w.checkout(), &["fetch", "-q", "origin"]);
    sh(&w.work, &["push", "-q", "origin", ":review"]);
    let r = w.send_with(json!({"parts": ["NEWER"], "library": "team", "branch": "review"})).unwrap();
    assert_eq!(sh(&w.bare, &["log", "--format=%s", "review"]), "Add NEWER\nothers", "{r}");

    // The default branch has another name now: the parts go there, and the old one stays gone.
    sh(&w.bare, &["branch", "-m", "main", "trunk"]);
    let c = w.check(&["NEWER"]);
    assert_eq!(c["commit"]["branch"], "trunk");
    assert_eq!(w.send(&["NEWER"]).unwrap()["branch"], "trunk");
    assert_eq!(sh(&w.bare, &["for-each-ref", "--format=%(refname:short)"]), "review\ntrunk");
}

/// A server on this computer that takes connections and never says a word, and how many came.
fn listener() -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let (port, count) = (server.local_addr().unwrap().port(), std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)));
    let seen = count.clone();
    std::thread::spawn(move || {
        for c in server.incoming() {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            drop(c); // hangs up
        }
    });
    (port, count)
}

/// A project from someone else can name any address: nothing goes there before a yes.
#[test]
fn an_address_nobody_here_approved_is_not_contacted() {
    let mut w = World::new("stranger");
    w.put("OURS", |_| {});
    let (port, count) = listener();
    let came = || count.load(std::sync::atomic::Ordering::SeqCst);
    for url in [format!("http://sam:hunter2@127.0.0.1:{port}/team.git"), format!("ssh://git@127.0.0.1:{port}/team.git"), format!("git://127.0.0.1:{port}/team.git")] {
        w.s.project.libraries[0].url = url.clone();
        let shown = if url.contains("hunter2") { format!("{} (with a sign-in or a query that is not shown)", url.replace("sam:hunter2@", "")) } else { url.clone() };
        let ask = |more: Value| { let mut p = json!({"parts": ["OURS"], "library": "team"}); p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); p };
        let near = [json!({}), json!({"approve_address": "http://127.0.0.1/team.git"}), json!({"approve_address": shown.replace("team.git", "other.git")}), json!({"approve_address": shown.replace("127.0.0.1", "localhost")})];
        for more in near {
            let e = w.run("library.contribute.check", ask(more)).unwrap_err();
            assert!(e.contains(&shown) && e.contains("approve_address") && !e.contains("hunter2"), "{e}");
        }
        // A send never approves: it goes by a check, which did.
        let e = w.run("library.contribute", ask(json!({"approve_address": shown, "digest": "x"}))).unwrap_err();
        assert!(e.contains("nothing was sent") && e.contains(&shown) && e.contains("library.contribute.check"), "{e}");
        assert_eq!(came(), 0, "{url} was contacted");
    }
    w.s.project.libraries[0].url = format!("http://127.0.0.1:{port}/team.git");
    let yes = json!({"parts": ["OURS"], "library": "team", "approve_address": format!("http://127.0.0.1:{port}/team.git")});
    assert_eq!(w.run("library.contribute.check", yes).unwrap()["problems"][0]["kind"], "unreachable");
    let before = came();
    assert!(before > 0);
    // It is remembered here, and not in the project.
    assert_eq!(w.check(&["OURS"])["problems"][0]["kind"], "unreachable");
    assert!(came() > before && !serde_json::to_string(&w.s.project).unwrap().contains("approve"));
}

/// A yes is for the whole address: a sign-in and a query can lead elsewhere on the same server.
#[test]
fn another_sign_in_or_query_is_another_address() {
    let mut w = World::new("query");
    w.put("OURS", |_| {});
    let hidden = "http://127.0.0.1:1/git (with a sign-in or a query that is not shown)";
    let ask = |approve: &str| json!({"parts": ["OURS"], "library": "team", "approve_address": approve});
    w.s.project.libraries[0].url = "http://127.0.0.1:1/git?repo=a".into();
    assert!(w.run("library.contribute.check", ask("http://127.0.0.1:1/git")).is_err());
    w.run("library.contribute.check", ask(hidden)).unwrap();
    w.check(&["OURS"]);
    for other in ["http://127.0.0.1:1/git?repo=b", "http://bob@127.0.0.1:1/git", "http://bob@127.0.0.1:1/git?repo=a", "http://127.0.0.1:1/git", "http://127.0.0.1:1/git#a"] {
        w.s.project.libraries[0].url = other.into();
        assert!(w.run("library.contribute.check", ask("")).is_err(), "{other}");
    }
}

/// Where what is shown and where git goes could be told apart, or not read by a person.
#[test]
fn an_address_that_can_be_misread_is_refused() {
    let mut w = World::new("misread");
    w.put("OURS", |_| {});
    for url in ["https://sam:12/34@example.com/a.git", "https://a@evil.example@example.com/a.git", "https://evil.example\\@example.com/a.git", "https://exam\u{200b}ple.com/a.git", "ext::sh -c x", "-x", "https:///a.git"] {
        w.s.project.libraries[0].url = url.into();
        let e = w.run("library.contribute.check", json!({"parts": ["OURS"], "library": "team"})).unwrap_err();
        assert!(e.contains("library.add") && !e.contains("34") && !e.contains("approve_address"), "{url}: {e}");
    }
}

/// Run this one test again in a program of its own, whose git reads `config` as the user's.
fn with_git_config(test: &str, config: &str) -> bool {
    if std::env::var_os("CONTRIBUTE_INNER").is_some() {
        return true;
    }
    let file = std::env::temp_dir().join(format!("coppercraft-contribute-{test}-{}.gitconfig", std::process::id()));
    std::fs::write(&file, config).unwrap();
    let out = Command::new(std::env::current_exe().unwrap()).args([&format!("contribute::private::{test}"), "--exact"]).env("CONTRIBUTE_INNER", "1").env("GIT_CONFIG_GLOBAL", &file).output().unwrap();
    let _ = std::fs::remove_file(&file);
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
    false
}

/// The same for the commands that fetch a listed library or send its changes.
#[test]
fn an_update_or_a_commit_contacts_no_address_before_a_yes() {
    let mut w = World::new("strangerpin");
    std::fs::remove_dir_all(w.checkout()).unwrap();
    let (port, count) = listener();
    let came = || count.load(std::sync::atomic::Ordering::SeqCst);
    let url = format!("http://127.0.0.1:{port}/team.git");
    w.s.project.libraries[0].url.clone_from(&url);
    for id in ["library.update", "library.commit"] {
        for no in [json!({"name": "team"}), json!({"name": "TEAM", "approve_address": "http://127.0.0.1/team.git"})] {
            let e = w.run(id, no).unwrap_err();
            assert!(e.contains(&format!("\"{url}\"")) && e.contains("approve_address"), "{id}: {e}");
        }
    }
    assert!(came() == 0 && !w.checkout().exists());
    let e = w.run("library.update", json!({"name": "team", "approve_address": url})).unwrap_err();
    assert!(e.contains("cannot clone") && came() > 0, "{e}");
    // It is remembered.
    let e = w.run("library.commit", json!({"name": "team"})).unwrap_err();
    assert!(e.contains("cannot clone"), "{e}");
}

#[test]
fn a_push_address_in_the_users_settings_does_not_change_where_it_goes() {
    if !with_git_config("a_push_address_in_the_users_settings_does_not_change_where_it_goes", "[remote \"origin\"]\n\tpushurl = /nowhere/else.git\n[user]\n\tname = t\n\temail = t@example.com\n") { return }
    let mut w = World::new("pushurl");
    w.put("STAYS", |_| {});
    let url = w.check(&["STAYS"])["url"].clone();
    assert_eq!(url, w.bare.display().to_string());
    w.send(&["STAYS"]).unwrap();
    assert!(sh(&w.bare, &["log", "--format=%s", "main"]).contains("Add STAYS"));
}

/// Git's own rewriting counts: what is approved is where git goes.
#[test]
fn an_address_git_rewrites_is_shown_and_approved_as_git_goes_there() {
    if !with_git_config("an_address_git_rewrites_is_shown_and_approved_as_git_goes_there", "[url \"http://127.0.0.1:1/\"]\n\tinsteadOf = https://example.com/\n[url \"http://127.0.0.1:2/\"]\n\tpushInsteadOf = https://example.org/\n") { return }
    let mut w = World::new("rewrite");
    w.put("OURS", |_| {});
    for (url, shown) in [("https://example.com/a.git", "http://127.0.0.1:1/a.git"), ("https://example.org/a.git", "https://example.org/a.git, sending to http://127.0.0.1:2/a.git")] {
        w.s.project.libraries[0].url = url.into();
        let e = w.run("library.contribute.check", json!({"parts": ["OURS"], "library": "team", "approve_address": url})).unwrap_err();
        assert!(e.contains(&format!("\"{shown}\"")), "{e}");
    }
}

/// The address never answers: port 1 of this computer.
#[test]
fn no_error_shows_the_sign_in_of_an_address() {
    let mut w = World::new("redact");
    w.put("SHOWN", |_| {});
    let url = "http://sam:hunter2@127.0.0.1:1/team.git?private_token=TOK9";
    let mut said = vec![w.run("library.add", json!({"name": "far", "url": url, "path": "parts.cclib"})).unwrap_err()];
    sh(&w.checkout(), &["remote", "set-url", "origin", url]);
    w.s.project.libraries[0].url = url.into();
    said.push(w.send(&["SHOWN"]).unwrap_err());
    w.run("library.contribute.check", json!({"parts": ["SHOWN"], "library": "team", "approve_address": "http://127.0.0.1:1/team.git (with a sign-in or a query that is not shown)"})).unwrap();
    let list = std::fs::read_to_string(w.s.cache.with_file_name("approved-libraries.txt")).unwrap();
    assert!(!["hunter2", "sam", "TOK9"].iter().any(|x| list.contains(x)), "{list}");
    said.push(w.run("library.update", json!({"name": "team"})).unwrap_err());
    said.push(w.run("library.commit", json!({"name": "team", "message": "x"})).unwrap_err());
    said.push(w.send(&["SHOWN"]).unwrap_err());
    said.push(w.check(&["SHOWN"]).to_string());
    for e in said {
        assert!(!["hunter2", "sam:", "TOK9"].iter().any(|x| e.contains(x)) && e.contains("127.0.0.1:1/team.git"), "{e}");
    }
}

#[test]
fn a_file_or_branch_name_is_held_to_the_same_rules() {
    let mut w = World::new("filename");
    w.s.run("library.add", json!({"name": "all", "url": w.bare, "path": "."})).unwrap();
    w.put("NAMES", |_| {});
    // A plain name is fine, so what follows is refused for the name alone.
    assert_eq!(w.run("library.contribute.check", json!({"parts": ["NAMES"], "library": "all", "file": "new/x.cclib"})).unwrap()["ready"], true);
    assert_eq!(w.run("library.contribute.check", json!({"parts": ["NAMES"], "library": "team", "branch": "add-names"})).unwrap()["commit"]["branch"], "add-names");
    for (library, what, name) in [("team", "branch", "kestrel-parts"), ("all", "file", "kestrel.cclib")] {
        let mut p = json!({"parts": ["NAMES"], "library": library});
        p[what] = json!(name);
        assert!(w.run("library.contribute", p.clone()).unwrap_err().contains("holds this project's name"));
        p["project_name_ok"] = json!(true);
        assert_eq!(w.run("library.contribute.check", p).unwrap()["project_name_in"], json!([{"part": "", "what": what, "text": name}]));
    }
    for file in ["C:\\Users\\sam\\Clients\\x.cclib", "clients\\x.cclib", "Users/sam/$HOME/x.cclib", "a\u{200b}.cclib", "0.12USD.cclib"] {
        assert!(w.run("library.contribute.check", json!({"parts": ["NAMES"], "library": "all", "file": file})).unwrap_err().contains("file"), "{file}");
    }
    for branch in ["HEAD", "head", "-x", "refs/heads/x", "price-0.12USD", "a b", "https://nas/x"] {
        let r = w.run("library.contribute.check", json!({"parts": ["NAMES"], "library": "team", "branch": branch}));
        assert!(r.unwrap_err().contains("branch"), "{branch}");
    }
}

#[test]
fn a_line_break_in_a_name_adds_nothing_to_the_commit_message() {
    let mut w = World::new("newline");
    w.put("A\n\nSigned-off-by: Sam", |_| {});
    let c = w.check(&["A\n\nSigned-off-by: Sam"]);
    assert_eq!((&c["ready"], &c["problems"][0]["kind"]), (&json!(false), &json!("private")), "{c}");
    assert!(c["problems"][0]["text"].as_str().unwrap().contains("line break"));
}

#[test]
fn a_library_with_windows_line_endings_keeps_them() {
    let mut w = World::new("crlf");
    w.put("CR", |_| {});
    let text = std::fs::read_to_string(w.work.join("parts.cclib")).unwrap().replace('\n', "\r\n");
    std::fs::write(w.work.join("parts.cclib"), text).unwrap();
    sh(&w.work, &["config", "core.autocrlf", "false"]);
    w.others(&["parts.cclib"]);
    w.send(&["CR"]).unwrap();
    assert_eq!(sh(&w.bare, &["diff", "--numstat", "main^", "main"]), "3\t0\tparts.cclib", "three lines more and none changed");
}

/// The commit arrives, the answer does not, and someone else pushes on top of it.
#[cfg(unix)]
#[test]
fn a_send_whose_answer_was_lost_is_found_in_the_history() {
    let mut w = World::new("lost");
    w.put("ARRIVED", |_| {});
    std::fs::write(w.work.join("README"), "theirs").unwrap();
    let (mark, work) = (w.root.join("hooked"), w.work.display().to_string());
    hook(&w.bare.join("hooks/reference-transaction"), &format!(
        "[ \"$1\" = committed ] || exit 0\n[ -e '{m}' ] && exit 0\ntouch '{m}'\nunset GIT_DIR GIT_QUARANTINE_PATH GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES\ncd '{work}' && git pull -q --ff-only origin main && git add README && git -c user.name=t -c user.email=t@example.com commit -q -m after && git push -q origin HEAD:main\nkill -9 $PPID", m = mark.display()));
    let r = w.send(&["ARRIVED"]).unwrap();
    assert_eq!(sh(&w.bare, &["log", "--format=%s", "main"]), "after\nAdd ARRIVED\nothers");
    assert_eq!(r["rev"], sh(&w.bare, &["rev-parse", "main^"]));
}

/// The settings send pushes elsewhere than fetches: whether the parts arrived is looked up there.
#[cfg(unix)]
#[test]
fn a_lost_answer_is_looked_up_where_the_push_went() {
    if !with_git_config("a_lost_answer_is_looked_up_where_the_push_went", "[user]\n\tname = t\n\temail = t@example.com\n") { return }
    for (n, rewritten) in [false, true].into_iter().enumerate() {
        let mut w = World::new(&format!("pushto{n}"));
        w.put("ARRIVED", |_| {});
        let there = w.root.join("there.git");
        sh(&w.root, &["clone", "-q", "--bare", &w.bare.display().to_string(), &there.display().to_string()]);
        hook(&there.join("hooks/reference-transaction"), "[ \"$1\" = committed ] && kill -9 $PPID\nexit 0");
        let mut config = format!("[user]\n\tname = t\n\temail = t@example.com\n[url \"{}\"]\n\tpushInsteadOf = {}\n", there.display(), w.bare.display());
        // Fetching from there leads to yet another place, so nobody can look.
        if rewritten { config += &format!("[url \"/nowhere\"]\n\tinsteadOf = {}\n", there.display()) }
        std::fs::write(std::env::var("GIT_CONFIG_GLOBAL").unwrap(), config).unwrap();
        let shown = w.run("library.contribute.check", json!({"parts": ["ARRIVED"], "library": "team"})).unwrap_err();
        let at = shown.split('"').nth(1).unwrap().to_string();
        let mut ask = json!({"parts": ["ARRIVED"], "library": "team", "approve_address": at});
        ask["digest"] = w.run("library.contribute.check", ask.clone()).unwrap()["digest"].clone();
        let sent = w.run("library.contribute", ask);
        assert_eq!(sh(&there, &["log", "-1", "--format=%s", "main"]), "Add ARRIVED");
        if rewritten { assert!(sent.as_ref().is_err_and(|e| e.contains("cannot be told")), "{sent:?}") } else { sent.unwrap(); }
    }
}
