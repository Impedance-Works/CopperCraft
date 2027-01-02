//! The native model every part of Coppercraft works on: importers fill it, editors change it
//! through commands, exporters write it out. It knows nothing about Altium or KiCad files; an
//! imported object carries an [`Origin`] so a writer can re-emit untouched records as they were.

use serde::{Deserialize, Serialize};

pub mod altium_link;
mod anchor;
pub mod bare;
pub mod change_order;
mod classes;
pub mod contact;
pub mod copper;
pub mod date;
pub mod dimension;
pub mod expansion;
mod field;
pub mod file;
pub mod flip;
pub mod frame;
pub mod harness_look;
pub mod impedance;
pub mod kicad_link;
pub mod layer_name;
pub mod order;
pub mod outline;
pub mod pairs;
pub mod panel;
pub mod params;
pub mod part_text;
pub mod pcb;
pub mod planning;
pub mod progress;
pub mod review;
pub mod rooms;
pub mod sch;
pub mod sch_look;
pub mod shared;
pub mod stroke_font;
pub mod tuning;
pub mod variant;

pub use altium_link::AltiumLink;
pub use kicad_link::{KicadLink, KicadRemoved};
pub use order::ORDER_FIELDS;
pub use shared::Shared;
pub use variant::{PartRef, StoredVariant};

pub use coppercraft_geom as geom;
pub use coppercraft_rules as rules;

/// A stable id, unique within a project.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Id(pub u64);

/// Where an imported object came from: a file of the source project, the stream in it and the
/// record's index there. Cleared when an edit makes the object new.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub file: String,
    pub stream: String,
    pub index: u32,
}

impl Origin {
    /// Whether the file is an Altium sheet or board.
    pub fn is_altium(&self) -> bool {
        let file = self.file.to_ascii_lowercase();
        file.ends_with(".schdoc") || file.ends_with(".pcbdoc")
    }

    /// Whether the file is a KiCad sheet or board.
    pub fn is_kicad(&self) -> bool {
        self.file.ends_with(".kicad_sch") || self.file.ends_with(".kicad_pcb")
    }
}

/// A name and value, in the order the source had them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    pub name: String,
    pub value: String,
}

pub fn param<'a>(params: &'a [Param], name: &str) -> Option<&'a str> {
    params.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.as_str())
}

/// Sort key for designators so R2 comes before R10: the letters, then the number, then the rest.
pub fn designator_key(d: &str) -> (String, u64, String) {
    let cut = d.find(|c: char| c.is_ascii_digit()).unwrap_or(d.len());
    let digits: String = d[cut..].chars().take_while(char::is_ascii_digit).collect();
    (d[..cut].to_string(), digits.parse().unwrap_or(0), d.to_string())
}

/// A variant by designator, as one board or the sheets see it: which are not fitted, which are not
/// in the bill of materials or the position files or not on the board, and parameter overrides. The
/// project stores [`StoredVariant`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Variant {
    pub name: String,
    #[serde(default)]
    pub not_fitted: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_in_bom: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_in_pos_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_on_board: Vec<String>,
    #[serde(default)]
    pub overrides: Vec<(String, Param)>,
    /// The variant the editors show and the BOM and pick and place build when none is named.
    /// At most one variant is active; none means the base design (everything fitted).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
}

impl Variant {
    /// What this variant gives `name` of part `designator`, when it is not empty.
    pub fn value(&self, designator: &str, name: &str) -> Option<&str> {
        self.overrides.iter().find(|(d, q)| d == designator && q.name.eq_ignore_ascii_case(name)).map(|(_, q)| q.value.as_str()).filter(|v| !v.trim().is_empty())
    }
    /// The library part fitted in place of `designator`'s own.
    pub fn alternate(&self, designator: &str) -> Option<&str> {
        self.value(designator, "LibReference")
    }
    /// The description of `designator` in this variant, `own` being the part's. The part's never
    /// stands for its alternate.
    pub fn description<'a>(&'a self, designator: &str, own: &'a str) -> &'a str {
        let own = if self.alternate(designator).is_some() { "" } else { own };
        self.value(designator, "Description").unwrap_or(own)
    }
    /// What this variant gives `name` of a part with parameters `params`, `=Name` followed one step
    /// (for an alternate only to a field the variant gives). None when that leads nowhere.
    fn resolved<'a>(&'a self, designator: &str, name: &str, params: &'a [Param]) -> Option<&'a str> {
        let given = self.value(designator, name)?;
        let own = |n| param(params, n).filter(|_| self.alternate(designator).is_none()).filter(|v| !v.trim().is_empty());
        let v = params::reference_name(given).map_or(Some(given), |n| self.value(designator, n).or_else(|| own(n)));
        v.filter(|v| params::reference_name(v).is_none())
    }
    /// What the BOM shows as the value of `designator`, a part with parameters `params`, when this
    /// variant changes it: the Value it gives, else its Comment, as Altium variants change a value
    /// through the Comment, else the library reference of an alternate. None is the part's own.
    pub fn shown_value<'a>(&'a self, designator: &str, params: &'a [Param]) -> Option<&'a str> {
        self.resolved(designator, "Value", params).or_else(|| self.resolved(designator, "Comment", params)).or_else(|| self.alternate(designator))
    }
    /// Turn a part's parameters into the ones it has in this variant, its value being
    /// [`Self::shown_value`]. The part's own order fields (under any name libraries give them),
    /// description, value and datasheet check never stand for its alternate: an order field or
    /// description the variant does not give is empty, and the alternate is unverified. A changed
    /// value is the Comment too, unless the variant gives one.
    pub fn apply(&self, designator: &str, params: &mut Vec<Param>) {
        let mine: Vec<&Param> = self.overrides.iter().filter(|(d, _)| d == designator).map(|(_, q)| q).collect();
        if mine.is_empty() {
            return;
        }
        let alternate = self.alternate(designator).is_some();
        let value = self.shown_value(designator, params).map(str::to_string);
        let comment = self.resolved(designator, "Comment", params).map(str::to_string).or_else(|| value.clone().filter(|_| alternate || param(params, "Comment").is_some_and(|c| params::reference_name(c).is_none())));
        let ordered = order::overridden(&mine, params, alternate);
        if alternate {
            params.iter_mut().filter(|q| order::order_field(&q.name).is_some() || order::custom_order_number(&q.name)).for_each(|q| q.value.clear());
        }
        let mut set = |name: &str, value: &str| match params.iter_mut().find(|q| q.name.eq_ignore_ascii_case(name)) {
            Some(q) => q.value = value.to_string(),
            None => params.push(Param { name: name.to_string(), value: value.to_string() }),
        };
        if alternate {
            ORDER_FIELDS.iter().chain(&["Description"]).for_each(|n| set(n, ""));
            set("Verified", "no");
        }
        mine.iter().for_each(|q| set(&q.name, &q.value));
        ordered.iter().for_each(|(n, v)| set(n, v));
        for (name, v) in [("Value", value), ("Comment", comment)] {
            if let Some(v) = v {
                set(name, &v);
            }
        }
    }
    /// The alternate of `designator` when this variant has no number to order it by.
    pub fn unorderable(&self, designator: &str) -> Option<&str> {
        self.alternate(designator).filter(|_| !self.overrides.iter().any(|(d, q)| d == designator && !q.value.trim().is_empty() && order::is_order_number(&q.name)))
    }
}

/// A part library the project uses, like a lockfile entry. A pinned library is one `.cclib`
/// file (`path`) in a git repository (`url`) at a commit (`rev`). With no `url` the file is
/// local, `path` relative to the project: the project's own library is listed this way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryPin {
    pub name: String,
    pub url: String,
    pub rev: String,
    #[serde(default)]
    pub path: String,
}

/// A 3D model kept with the design (STEP bytes), shared by the footprints that use it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub id: Id,
    pub name: String,
    /// For one that the KiCad import embedded: [`Model::kicad_tag`] of the path KiCad named it by,
    /// so that a save into the KiCad files knows it is the same model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kicad: Option<String>,
    #[serde(skip)]
    pub step: Vec<u8>,
    /// [`Model::sha256`] once worked out. Never change `step` in place: make a new model.
    #[serde(skip)]
    pub hash: StepHash,
}

impl Model {
    /// Stands for a KiCad model path, which can name a user's folders and so is not kept itself.
    pub fn kicad_tag(path: &str) -> String {
        altium_link::fingerprint(path.as_bytes())[..16].into()
    }

    pub fn new(id: Id, name: String, step: Vec<u8>) -> Self {
        Model { id, name, kicad: None, step, hash: StepHash::default() }
    }

    /// Opened without its file, which was not there: its parts are drawn with a plain body, and
    /// saving keeps the project's word on it, so it is back once the file is.
    pub fn missing(&self) -> bool {
        self.step.is_empty()
    }

    /// The SHA-256 of the STEP bytes in hex, which names the model's file. Worked out once per
    /// model (copies of the project keep it), so saving does not hash unchanged models again.
    pub fn sha256(&self) -> &str {
        self.hash.0.get_or_init(|| {
            use sha2::Digest;
            sha2::Sha256::digest(&self.step).iter().map(|b| format!("{b:02x}")).collect()
        })
    }
}

/// A remembered [`Model::sha256`]. It never makes two models unequal: only their bytes do.
#[derive(Debug, Clone, Default)]
pub struct StepHash(std::sync::OnceLock<String>);

impl StepHash {
    /// A hash already known, such as the content name of the file the bytes were read from.
    pub fn known(hex: String) -> Self {
        let h = StepHash::default();
        let _ = h.0.set(hex);
        h
    }
}

impl PartialEq for StepHash {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// A net of several names, of which the board of an imported design has another than the one
/// CopperCraft chooses. It only counts while `board` is still a name the sheets give that net.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NetName {
    pub sheets: String,
    pub board: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    #[serde(default)]
    pub params: Vec<Param>,
    #[serde(default)]
    pub sheets: Vec<Shared<sch::Sheet>>,
    #[serde(default)]
    pub boards: Vec<Shared<pcb::Board>>,
    #[serde(default)]
    pub variants: Vec<StoredVariant>,
    #[serde(default)]
    pub libraries: Vec<LibraryPin>,
    /// Signal harness types (SPI, I2C...) schematic harness connectors can carry.
    #[serde(default)]
    pub harness_types: Vec<sch::HarnessType>,
    /// What the imported board calls the nets that CopperCraft would name otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_names: Vec<NetName>,
    #[serde(default)]
    pub models: Shared<Vec<Model>>,
    /// The company logo title blocks show (PNG bytes, empty for none), saved as `logo.png`.
    #[serde(skip)]
    pub logo: Shared<Vec<u8>>,
    /// It has a logo whose file was not there when it was opened: a save keeps naming it.
    #[serde(skip)]
    pub logo_missing: bool,
    /// Board name and keepout id of the kinds an old file had that opening it could not give an
    /// owner ([`pcb::Board::own_keepout_kinds`]): `project.open` warns.
    #[serde(skip)]
    pub unowned_kinds: Vec<(String, Id)>,
    /// Pictures placed on sheets (PNG bytes by SHA-256 hex), saved as `images/<hash>.png`.
    #[serde(skip)]
    pub images: Shared<std::collections::BTreeMap<String, Vec<u8>>>,
    /// The change orders made, oldest first, saved as `<project>.cceco`.
    #[serde(skip)]
    pub change_orders: Shared<Vec<change_order::ChangeOrder>>,
    /// Sheet templates from the project folder's `templates/`, read on open, never saved.
    #[serde(skip)]
    pub templates: Shared<Vec<frame::Template>>,
    /// The documents taken out of it whose files the next save moves to the Trash.
    #[serde(skip)]
    pub doomed: Vec<file::Doomed>,
    /// Where documents that were taken out had their files, for when undo brings one back.
    #[serde(skip)]
    pub left: file::Left,
    /// Revision and date for title blocks, from version control and the last save.
    #[serde(skip)]
    pub stamp: frame::Stamp,
    /// The next unused [`Id`].
    #[serde(default)]
    pub next_id: u64,
    /// The Altium files it was imported from, which export.altium starts from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub altium: Option<AltiumLink>,
    /// The KiCad project it was imported from, with the fingerprints of the files that were read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kicad: Option<KicadLink>,
    /// The font its sheets and new board text start with (project.font).
    #[serde(default, skip_serializing_if = "pcb::TextFont::is_default")]
    pub font: pcb::TextFont,
}

impl Project {
    /// Keep a PNG in the project's image store and return its hash.
    pub fn add_image(&mut self, png: Vec<u8>) -> String {
        let h = file::sha256_hex(&png);
        self.images.entry(h.clone()).or_insert(png);
        h
    }

    /// Whether any sheet came from an Altium file. An import from before revisions were recorded
    /// (`imported` 0) is known by its objects' origins.
    pub fn sheets_from_altium(&self) -> bool {
        self.sheets.iter().any(|s| s.imported > 0 || s.items.iter().any(|i| i.origin.as_ref().is_some_and(Origin::is_altium)))
    }

    pub fn new(name: &str) -> Project {
        Project { name: name.into(), next_id: 1, ..Default::default() }
    }

    pub fn new_id(&mut self) -> Id {
        self.next_id = self.next_id.max(1);
        self.next_id += 1;
        Id(self.next_id - 1)
    }

    /// Give the items of a footprint that goes on a board ids of their own: from the library they
    /// have those of there, which other objects of the design can have too.
    pub fn own_items(&mut self, footprint: &mut pcb::Footprint) {
        footprint.items.iter_mut().for_each(|i| i.id = self.new_id());
    }

    /// The active variant, if one is chosen.
    pub fn active_variant(&self) -> Option<&StoredVariant> {
        self.variants.iter().find(|v| v.active)
    }

    /// Every schematic component across all sheets, with its sheet.
    pub fn sch_components(&self) -> impl Iterator<Item = (&sch::Sheet, &sch::Component)> {
        self.sheets.iter().flat_map(|s| s.items.iter().filter_map(move |i| match &i.kind {
            sch::Kind::Component(c) => Some((&**s, c)),
            _ => None,
        }))
    }
}
