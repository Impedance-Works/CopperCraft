//! Which sheets are compiled and how far names reach across them.

use super::*;

/// The project parameter that holds the net identifier scope.
pub const SCOPE_PARAM: &str = "NetIdentifierScope";

/// How far net labels and ports reach, as Altium's Net Identifier Scope option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub enum NetScope {
    /// Hierarchical when a sheet symbol has a sheet entry. With symbols but no entries, Flat when
    /// there are hierarchical ports and Global when there are none (off-sheet connectors count as
    /// global labels), as Altium. Global with no sheet symbols.
    #[default]
    Automatic,
    /// Net labels and ports join by name across every sheet; sheet entries still join the
    /// ports of their child sheet.
    Global,
    /// Net labels stay on their sheet; ports join the sheet entries of the symbol above them.
    /// Power ports stay global.
    Hierarchical,
    /// Net labels stay on their sheet and only ports join by name, across every sheet. Power
    /// ports stay global.
    Flat,
    /// As Hierarchical, but power ports stay on their sheet too; only ports and entries carry a
    /// net between sheets.
    StrictHierarchical,
    /// As KiCad: labels stay on their sheet, ports join the sheet entries above them, off-sheet
    /// connectors (global labels) and power ports join everywhere, and capital letters count.
    /// Nets have KiCad's names, with the path of their sheet in front.
    #[serde(rename = "KiCad")]
    KiCad,
}

impl NetScope {
    pub fn parse(s: &str) -> Option<NetScope> {
        match s.trim().to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "automatic" | "auto" => Some(NetScope::Automatic),
            "global" => Some(NetScope::Global),
            "flat" => Some(NetScope::Flat),
            "hierarchical" => Some(NetScope::Hierarchical),
            "stricthierarchical" => Some(NetScope::StrictHierarchical),
            "kicad" => Some(NetScope::KiCad),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            NetScope::Automatic => "Automatic",
            NetScope::Global => "Global",
            NetScope::Hierarchical => "Hierarchical",
            NetScope::Flat => "Flat",
            NetScope::StrictHierarchical => "Strict Hierarchical",
            NetScope::KiCad => "KiCad",
        }
    }
}

/// The scope stored in the project (Automatic when unset or unreadable).
pub fn net_scope(project: &Project) -> NetScope {
    coppercraft_model::param(&project.params, SCOPE_PARAM).and_then(NetScope::parse).unwrap_or_default()
}

/// The sheet a sheet symbol stands for (see [`coppercraft_model::frame::sheet_called`]).
pub fn child_sheet(project: &Project, ss: &SheetSymbol) -> Option<usize> {
    coppercraft_model::frame::sheet_called(project, &ss.file, channels::symbol_name(&ss.name))
}

/// Resolve Automatic (see [`NetScope::Automatic`]). With no sheet symbols ports and labels both join
/// by name, where Altium would choose Flat, so existing designs keep their connectivity.
pub fn effective_scope(project: &Project) -> NetScope {
    let explicit = net_scope(project);
    if explicit != NetScope::Automatic {
        return explicit;
    }
    let any = |f: fn(&Kind) -> bool| project.sheets.iter().any(|s| s.items.iter().any(|i| f(&i.kind)));
    if any(|k| matches!(k, Kind::SheetSymbol(s) if !s.entries.is_empty())) {
        NetScope::Hierarchical
    } else if any(|k| matches!(k, Kind::SheetSymbol(_))) && any(|k| matches!(k, Kind::Port(p) if p.io != coppercraft_model::sch::PortIo::OffSheet)) {
        NetScope::Flat
    } else {
        NetScope::Global
    }
}

/// Whether the sheets have ports and no sheet symbols, where Altium's Automatic is Flat and ours is
/// Global. Off-sheet connectors alone make it Global in Altium too.
pub fn ports_alone(project: &Project) -> bool {
    no_symbols_but(project, |k| matches!(k, Kind::Port(p) if p.io != coppercraft_model::sch::PortIo::OffSheet))
}

fn no_symbols_but(project: &Project, port: fn(&Kind) -> bool) -> bool {
    let compiled = compiled(project);
    let any = |f: fn(&Kind) -> bool| compiled.sheets.iter().any(|s| s.items.iter().any(|i| f(&i.kind)));
    compiled.sheets.len() > 1 && any(port) && !any(|k| matches!(k, Kind::SheetSymbol(_)))
}

/// The scope a project file for Altium says, so that Altium joins the sheets as we do. The export
/// writes off-sheet connectors as ports, so they count.
pub fn altium_scope(project: &Project) -> NetScope {
    match net_scope(project) {
        NetScope::Automatic if no_symbols_but(project, |k| matches!(k, Kind::Port(_))) => NetScope::Global,
        // Altium has no such choice; this one joins sheets the same way.
        NetScope::KiCad => NetScope::Hierarchical,
        scope => scope,
    }
}

/// Whether net labels stay on their sheet.
pub fn hierarchical(project: &Project) -> bool {
    effective_scope(project) != NetScope::Global
}

/// The project as the compiler sees it: objects wholly inside a compile mask left out, and the
/// sheets that are not under the top sheet (see [`top`]).
pub fn compiled(project: &Project) -> std::borrow::Cow<'_, Project> {
    top::only(masked(project))
}

/// The project without what its compile masks cover.
pub(super) fn masked(project: &Project) -> std::borrow::Cow<'_, Project> {
    if !project.sheets.iter().any(|s| s.items.iter().any(|i| matches!(i.kind, Kind::CompileMask { .. }))) {
        return std::borrow::Cow::Borrowed(project);
    }
    let mut p = project.clone();
    for sheet in &mut p.sheets {
        let masked = coppercraft_model::sch::masked(sheet);
        sheet.items.retain(|i| !masked.contains(&i.id));
    }
    std::borrow::Cow::Owned(p)
}
