//! Commands that hand most of their options to another one: their lists are made from that one's.

use super::{Kind, Param, p, stated};
use std::sync::LazyLock;

/// `own`, then those of `of` that `own` and `but` do not name.
fn with(own: &[Param], of: &str, but: &[&str]) -> Vec<Param> {
    let more = stated(of).into_iter().flatten().filter(|p| !but.contains(&p.name) && own.iter().all(|o| o.name != p.name));
    own.iter().chain(more).copied().collect()
}

const ANYWAY: Param = p("export_anyway", Kind::Yes, false, "Write a table that has errors in it; default false.");

static XLSX: LazyLock<Vec<Param>> = LazyLock::new(|| {
    let own = [p("path", Kind::Text, true, "File to write: .xlsx, .tsv, .txt, .html or .pdf, from the project's folder."), ANYWAY];
    with(&own, "reports.bill_of_materials", &[])
});

static PDF_BOM: LazyLock<Vec<Param>> = LazyLock::new(|| {
    let own = [p("path", Kind::Text, false, "A .pdf file or a folder, from the project's folder; default Project Outputs/<project>-BOM.pdf."), ANYWAY];
    with(&own, "reports.bill_of_materials", &[])
});

static CSV: LazyLock<Vec<Param>> = LazyLock::new(|| {
    let own = [
        p("path", Kind::Text, true, "CSV file to write, from the project's folder."),
        p("report", Kind::Text, false, "\"bill_of_materials\" (default), \"pick_place\" or \"component_cross_reference\"."),
        ANYWAY,
    ];
    let bom = with(&own, "reports.bill_of_materials", &[]);
    with(&bom, "reports.pick_place", &[])
});

static PADS: LazyLock<Vec<Param>> = LazyLock::new(|| {
    let own = [
        p("part", Kind::Text, true, "Id of the open part."),
        p("pads", Kind::Any, true, "List of pad names, or objects {\"pad\": \"3\", ...} with that pad's own new fields."),
    ];
    // A name and a place belong to one pad, so they go in that pad's own object.
    with(&own, "part.pad.set", &["pad", "name", "at", "id"])
});

static SUPPLIER: LazyLock<Vec<Param>> = LazyLock::new(|| {
    let own = [
        p("mpn", Kind::Text, true, "Manufacturer part number, from a part.search.supplier result."),
        p("package", Kind::Text, true, "Package as the listing names it, such as \"SOT-223\"."),
        p("lcsc", Kind::Text, true, "LCSC number, such as \"C6186\"."),
        p("category", Kind::Text, false, "Category as the listing names it; default empty."),
        p("out", Kind::Text, false, "Library file (.cclib) to add the part to; default the project's library."),
    ];
    // The part's own fields, taken with `pins`, `pins_csv` or `footprint` as library.create_part takes them.
    with(&own, "library.create_part", &["library", "file", "replace"])
});

static LASSO: [Param; 4] = [
    p("points", Kind::Points, false, "Three or more corners [x, y] of the shape; needed."),
    p("board", Kind::Whole, false, "Board index; default 0."),
    p("sheet", Kind::Whole, false, "Schematic sheet index, to select on a sheet instead of a board."),
    p("replace", Kind::Yes, false, "Drop the old selection first; default false."),
];

static RESTACK: [Param; 5] = [
    p("items", Kind::Any, false, "Objects to move; default the selected ones."),
    p("of", Kind::Any, false, "The object to go next to, as {in, sheet, id}; or give `at`."),
    p("at", Kind::Point, false, "A point on the object to go next to."),
    p("sheet", Kind::Whole, false, "Sheet index of `at`."),
    p("tolerance", Kind::Length, false, "How near `at` must be to the object."),
];

pub(super) fn stated_here(id: &str) -> Option<&'static [Param]> {
    Some(match id {
        "reports.export_xlsx" => &XLSX,
        "reports.export_csv" => &CSV,
        "export.pdf.bom" => &PDF_BOM,
        "part.pads.set" => &PADS,
        "part.supplier.create" => &SUPPLIER,
        "edit.select.lasso_select" => &LASSO,
        "edit.move.bring_to_front_of" | "edit.move.send_to_back_of" => &RESTACK,
        _ => return None,
    })
}
