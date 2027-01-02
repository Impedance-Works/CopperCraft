//! Floating panels, SolidCraft style: every panel is a rounded card over the canvas, which fills
//! the whole window behind them. Drag a panel by its title or tab to snap it to the left, right or
//! bottom edge, into another panel's tabs, or leave it anywhere as a free card; drop targets light
//! up while dragging, the splitters resize, and a card collapses to its header. SolidCraft's panel runtime (`solidcraft-panel-layout` for the
//! layout as data, `solidcraft_ui_kit::panel_runtime` for the egui host and its gestures) does the
//! placing; this file registers the panels of ui/panels.txt with it, draws each panel's body, and
//! keeps the layout in layout.json beside prefs.json in the app data folder (never in the
//! project). Automated runs start from the default layout and never write the file.
//!
//! Dev click `dock:<panel>:<left|right|bottom|float|panel>` drags `<panel>` (its id without
//! `view.panel.`) by its header with the real pointer to that dock edge, the middle of the
//! canvas, or into another panel's tabs (`<other>`), or splits another panel's column above or below
//! it (`<other>.above`, `<other>.below`); `hold:` in place of `dock:` stops before the release to
//! show the drop target.

mod gestures;

use super::panel_rows::{NOTE, TEXT};
use super::{DocKind, Shell, recovery};
use solidcraft_panel_layout::*;
use solidcraft_theme::{Tokens, scoped_panel_tokens};
use solidcraft_ui_kit::panel_runtime::*;
use std::collections::VecDeque;

const WORKSPACE: &str = "coppercraft.main";
/// The panels open in the default layout: (panel, section it opens in). Projects at the top left;
/// Components, Properties and Messages tabbed on the right.
const DEFAULT_OPEN: [(&str, &str); 5] = [("projects", "left"), ("components", "right"), ("properties", "right"), ("messages", "right"), ("comments", "right")];

/// A change to the layout asked for by a menu command or a dev hook, applied at the end of the frame.
pub(super) enum Request {
    Toggle(String),
    Show(String),
    /// Show a panel nobody asked for: it never covers Agents, where the person follows a conversation.
    Offer(String),
    Reset,
    /// The tool that showed a panel ended: bring back the tab it covered.
    Restore,
    /// Drag a panel with the pointer to a target (`dock:` / `hold:`), releasing unless `hold`.
    Drag { panel: String, target: String, hold: bool },
}

/// The current editor, which panels read for their availability ("sch" or "pcb").
struct Models(&'static str);
impl PanelModels for Models {
    fn read(&self, _owner: &ContentOwner, key: &str) -> PanelResult<serde_json::Value> {
        Ok(if key == "editor" { self.0.into() } else { serde_json::Value::Null })
    }
}

struct NoCommands;
impl ContentCommandSink for NoCommands {
    fn execute(&mut self, _owner: &ContentOwner, _command: &str, _input: serde_json::Value) -> PanelResult<serde_json::Value> {
        Ok(serde_json::Value::Null)
    }
}

struct NoLocal;
impl PanelLocalServices for NoLocal {
    fn request(&mut self, scope: &LocalScope, request: LocalRequest) -> PanelResult<()> {
        scope.validate()?;
        request.validate()
    }
    fn release(&mut self, _scope: &LocalScope, _instance: &InstanceId) {}
}

/// One panel's controller: its title and the editors it belongs to. The body is drawn by [`Bodies`].
struct Panel {
    title: String,
    editors: Option<Vec<String>>,
}
impl PanelController for Panel {
    fn availability(&self, owner: &ContentOwner, models: &dyn PanelModels) -> Availability {
        let editor = models.read(owner, "editor").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        match &self.editors {
            Some(e) if !e.contains(&editor) => Availability::Unavailable { reason: "not in this editor".into() },
            _ => Availability::Available,
        }
    }
    fn update(&mut self, _owner: &ContentOwner, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        Ok(())
    }
    fn presentation(&self) -> PanelPresentation {
        PanelPresentation { title: self.title.clone(), icon: "list".into(), status: None, attention: false, actions: vec![], menu_heading: None }
    }
    fn prepare_lifecycle(&self, _event: &LifecycleEvent) -> PanelResult<()> {
        Ok(())
    }
    fn lifecycle(&mut self, _event: &LifecycleEvent) {}
    fn render(&mut self, _slot: ContentSlot, _ui: &mut egui::Ui, _context: &PanelContext, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        Ok(())
    }
    fn action(&mut self, _owner: &ContentOwner, _action: &ControlId, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        Ok(())
    }
}

/// Draws the panel bodies with the shell borrowed for this frame, in the theme's own sizes and not
/// the ones [`header_tokens`] gives the headers around them.
struct Bodies<'a>(&'a mut Shell, Tokens);
impl FramePanelContent for Bodies<'_> {
    fn render(&mut self, slot: ContentSlot, ui: &mut egui::Ui, context: &PanelContext, _content: &mut dyn PanelController, _services: &mut ContentServices<'_>) -> PanelResult<()> {
        if matches!(slot, ContentSlot::Body | ContentSlot::Inline) {
            let _sizes = scoped_panel_tokens(Tokens { font_label: TEXT, font_small: NOTE, ..self.1 });
            // What does not ask for a size gets the panels' own, and so do the rows of Properties.
            ui.style_mut().override_font_id = Some(egui::FontId::proportional(TEXT));
            // Its message box stays at the bottom; it scrolls the conversation itself.
            if context.instance.0 == "view.panel.agents" {
                self.0.agents_panel(ui);
                return Ok(());
            }
            // Its header and its Variants, libraries and output rows stay put around the scrolled list.
            if context.instance.0 == "view.panel.projects" {
                self.0.pn_projects(ui);
                return Ok(());
            }
            egui::Frame::NONE.inner_margin(egui::Margin { left: 8, right: 4, top: 4, bottom: 4 }).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt(("panel", &context.instance.0)).auto_shrink([false, false]).show(ui, |ui| self.0.panel_content(ui, &context.instance.0));
            });
        }
        Ok(())
    }
}

/// A scripted pointer gesture for the dev hook: events to feed one frame at a time.
#[derive(Default)]
struct Script {
    events: VecDeque<Vec<egui::Event>>,
}

/// The tokens of the panels' headers: a panel alone has its title at the size of a tab's and as far
/// from the card's edge. The kit puts them at `space_12 + space_10 + space_8` and at
/// `space_10 + 2 * space_8 + space_2 / 2`.
fn header_tokens(t: Tokens) -> Tokens {
    Tokens { font_heading: t.font_button, space_12: t.space_8 + t.space_2 / 2.0, ..t }
}

/// The icon buttons on a panel's card header.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Header {
    Menu,
    Close,
}

const HEADER_BUTTON: f32 = 20.0;

pub(super) struct Docking {
    runtime: PanelRuntime,
    host: WorkspacePanelHost,
    native: InAppNativeAdapter,
    store: DirectLayoutStore,
    registry: PanelRegistry,
    /// panels.txt, kept to rebuild the runtime when Allow Dock changes a panel's zones.
    nodes: Vec<super::outline::Node>,
    /// Write layout.json when the layout changes (not in automated runs).
    save: bool,
    saved_revision: u64,
    script: Script,
    wheel_started_on_panel: bool,
    trackpad_gesture: bool,
    /// The theme the host last styled its cards for: it keeps the palette it captured.
    dark: bool,
    /// A panel a tool brought to the front of its tabs, and the tab it covered: that tab comes
    /// back when the tool ends (placing from Components shows Properties, then Components again).
    /// A panel shown without a tool stays.
    restore: Option<(InstanceId, InstanceId)>,
    away: Away,
    /// Whether Messages was in the bottom dock last frame: Log joins it when it arrives there.
    messages_low: Option<bool>,
    /// The Altium-style right-click menu on a panel's title bar or tab: where it was opened and for which panel.
    menu: Option<(egui::Pos2, InstanceId)>,
    menu_id: egui::Id,
    /// The icon button held down on a panel's card header, and one clicked and not yet carried out.
    held: Option<(InstanceId, Header)>,
    clicked: Option<(InstanceId, Header, egui::Rect)>,
    /// Allow Dock per panel: (horizontally, vertically). Missing means both.
    allow: std::collections::HashMap<String, (bool, bool)>,
    /// A floating panel's origin and size before Maximize.
    unmaximized: std::collections::HashMap<String, (Point, Size)>,
}

/// The id of a panel in panels.txt's command column, as the layout knows it.
fn instance(command: &str) -> Option<InstanceId> {
    InstanceId::new(command).ok()
}

fn file() -> Option<std::path::PathBuf> {
    eframe::storage_dir("Coppercraft").map(|d| d.join("layout.json"))
}

fn zone_of(dock: Option<&str>) -> Zone {
    match dock {
        Some("left") => Zone::Left,
        Some("bottom") => Zone::Bottom,
        _ => Zone::Right,
    }
}

/// Whether a panel of panels.txt works in `editor` ("sch" or "pcb").
pub(super) fn panel_works_in(panel: &super::outline::Node, editor: &str) -> bool {
    panel.attr("editors").is_none_or(|e| e.split(',').any(|x| x == editor))
}

/// The registry of every panel in panels.txt.
pub(super) fn registry(panels: &[super::outline::Node]) -> PanelRegistry {
    registry_allowing(panels, &Default::default())
}

/// The zones a panel may be docked in: floating always, the bottom edge when it may dock
/// horizontally, the left and right edges when it may dock vertically.
fn allowed_zones((horizontal, vertical): (bool, bool)) -> std::collections::BTreeSet<Zone> {
    let mut zones: std::collections::BTreeSet<Zone> = [Zone::Floating].into_iter().collect();
    if horizontal {
        zones.insert(Zone::Bottom);
    }
    if vertical {
        zones.insert(Zone::Left);
        zones.insert(Zone::Right);
    }
    zones
}

/// The registry with each panel's Allow Dock choice applied: the host offers drop targets only in
/// the zones a spec allows, so a barred side shows none while that panel is dragged.
fn registry_allowing(panels: &[super::outline::Node], allow: &std::collections::HashMap<String, (bool, bool)>) -> PanelRegistry {
    let mut registry = PanelRegistry::default();
    for p in panels {
        let Some(kind) = p.command.as_deref().and_then(|c| PanelKind::new(c).ok()) else { continue };
        let allowed_zones = allowed_zones(allow.get(&kind.0).copied().unwrap_or((true, true)));
        let default_zone = Some(zone_of(p.attr("dock"))).filter(|z| allowed_zones.contains(z)).unwrap_or(Zone::Floating);
        let spec = PanelSpec {
            title_key: format!("{}.title", kind.0),
            icon: "list".into(),
            allowed_zones,
            default_zone,
            min_size: Size { width: 180.0, height: 120.0 },
            default_size: Size { width: SIDE, height: 260.0 },
            // No limit on height: a docked panel fills its column however tall the window is.
            max_size: Size { width: 1600.0, height: MAX_LOGICAL },
            edge_rule: EdgeRule::None,
            surface: PanelSurface::Translucent,
            features: PanelFeatures { closable: true, collapsible: true, popout: false, tabbable: true, multi_instance: false, ..PanelFeatures::default() },
            // Docked panels fill their column top to bottom, as Altium's do; panels stacked in a
            // column share its height.
            side_height_policy: SideHeightPolicy::Fill,
            fixed_bottom_height: None,
            bottom_always_open: false,
            header_actions: vec![],
            text_heavy: false,
            kind,
        };
        let _ = registry.register(spec);
    }
    registry
}

/// A runtime over `layout` with a controller registered for every panel in panels.txt.
fn build_runtime(panels: &[super::outline::Node], registry: &PanelRegistry, layout: Layout) -> PanelResult<PanelRuntime> {
    let service = LayoutService::new(registry.clone(), layout, HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 })?;
    let environment = RuntimeEnvironment {
        workspace: WorkspaceId::new(WORKSPACE)?,
        document: Some(DocumentId::new("coppercraft.project")?),
        window: HostId::new("coppercraft.window")?,
        viewport: ViewportId::new("coppercraft.viewport")?,
        direction: Direction::Ltr,
        motion: Motion::Reduced,
    };
    let mut runtime = PanelRuntime::new(service, environment)?;
    for p in panels {
        let Some(kind) = p.command.as_deref().and_then(|c| PanelKind::new(c).ok()) else { continue };
        let title = p.label.clone();
        let editors: Option<Vec<String>> = p.attr("editors").map(|e| e.split(',').map(str::to_string).collect());
        runtime.register(
            kind,
            ControllerBinding { ownership: Ownership::Workspace, create: Box::new(move |_, _| Ok(Box::new(Panel { title: title.clone(), editors: editors.clone() }))) },
        )?;
    }
    Ok(runtime)
}

fn section(name: &str) -> SectionId {
    SectionId::new(format!("dock.{name}")).expect("section id")
}

/// How wide a side dock is until the user drags it, and what it was before 0.2.
const SIDE: f32 = 320.0;
const OLD_SIDE: f32 = 280.0;
/// The default width of the right dock: room for the whole names of its three tabs.
const RIGHT: f32 = 340.0;
/// The record of [`SIDE`] in a layout.json: one without it holds the old default.
const SIDE_KEY: &str = "side_dock";

/// Give the side docks still at the old default width the new one. Widths the user set stay.
fn widen(layout: &mut Layout) {
    let new = |w: &mut f32| if *w == OLD_SIDE { *w = SIDE };
    layout.columns.iter_mut().for_each(|c| new(&mut c.width));
    let side = |zone| matches!(zone, Zone::Left | Zone::Right);
    layout.sections.iter_mut().filter(|s| side(s.location.zone())).for_each(|s| new(&mut s.size.width));
    // What a closed panel opens at again.
    for m in layout.instances.iter_mut().map(|i| &mut i.memory).filter(|m| side(m.location.zone())) {
        new(&mut m.size.width);
        m.column_width.iter_mut().for_each(new);
    }
}

/// Where a panel opens for the first time: as a tab of the first section in its default dock,
/// else a new section there.
fn first_destination(layout: &Layout, registry: &PanelRegistry, kind: &PanelKind) -> Destination {
    let zone = registry.get(kind).map(|s| s.default_zone).unwrap_or(Zone::Right);
    if let Some(s) = layout.sections.iter().find(|s| s.location == SectionLocation::Dock { zone }) {
        return Destination::JoinTab { section: s.id.clone(), index: s.tabs.len() };
    }
    // Named after the panel: an emptied dock's section id stays reserved by placement memory.
    let id = section(&format!("{}.{}", zone_name(zone), kind.0.trim_start_matches("view.panel.")));
    Destination::NewSection { section: id, index: 0, location: SectionLocation::Dock { zone }, size: Size { width: SIDE, height: 260.0 } }
}

fn zone_name(zone: Zone) -> &'static str {
    match zone {
        Zone::Left => "left",
        Zone::Bottom => "bottom",
        Zone::Floating => "float",
        _ => "right",
    }
}

/// The default layout: Projects on the left, Components, Properties, Messages and
/// Comments tabbed on the right.
pub(super) fn default_layout(registry: &PanelRegistry) -> PanelResult<Layout> {
    let mut service = LayoutService::new(registry.clone(), Layout::empty(WorkspaceId::new(WORKSPACE)?), HostCapabilities { native_windows: false, persistence: true, max_native_hosts: 0 })?;
    let mut mutations = vec![];
    let mut made: Vec<&str> = vec![];
    for (panel, sec) in DEFAULT_OPEN {
        let id = format!("view.panel.{panel}");
        let Ok(kind) = PanelKind::new(id.clone()) else { continue };
        if registry.get(&kind).is_err() {
            continue;
        }
        let destination = if made.contains(&sec) {
            Destination::JoinTab { section: section(sec), index: usize::MAX }
        } else {
            made.push(sec);
            let zone = match sec {
                "left" => Zone::Left,
                "bottom" => Zone::Bottom,
                _ => Zone::Right,
            };
            let size = if zone == Zone::Bottom { Size { width: 600.0, height: 200.0 } } else { Size { width: if zone == Zone::Right { RIGHT } else { SIDE }, height: 400.0 } };
            Destination::NewSection { section: section(sec), index: 0, location: SectionLocation::Dock { zone }, size }
        };
        mutations.push(Mutation::Open { kind, instance: InstanceId::new(id)?, destination: Some(destination) });
    }
    mutations.push(Mutation::Activate { instance: InstanceId::new("view.panel.projects")? });
    mutations.push(Mutation::Activate { instance: InstanceId::new("view.panel.properties")? });
    // JoinTab with usize::MAX appends: resolve it to the section's tab count.
    for m in mutations {
        let m = match m {
            Mutation::Open { kind, instance, destination: Some(Destination::JoinTab { section, index: usize::MAX }) } => {
                let tabs = service.layout().section(&section).map(|s| s.tabs.len()).unwrap_or(0);
                Mutation::Open { kind, instance, destination: Some(Destination::JoinTab { section, index: tabs }) }
            }
            m => m,
        };
        service.dispatch(LayoutAction::Apply { expected_revision: None, mutations: vec![m] })?;
    }
    Ok(service.inspect().layout)
}

/// Panels of the other editor that were open there, and whether each was at the front of its tabs:
/// closed while this editor is in front, they open again with theirs.
type Away = std::collections::BTreeMap<InstanceId, bool>;
/// The key of an [`Away`] panel's record in layout.json.
const AWAY: &str = "opens_with_its_editor";

/// The layout as layout.json holds it.
fn save_bytes(layout: &Layout, away: &Away, registry: &PanelRegistry) -> PanelResult<Vec<u8>> {
    let mut envelope = LayoutEnvelope::new(layout.clone());
    envelope.retained_data = away.iter().map(|(id, front)| (id.clone(), serde_json::json!({ AWAY: front }))).collect();
    envelope.retained_data.insert(InstanceId::new(SIDE_KEY)?, serde_json::json!(SIDE));
    encode(&envelope, registry)
}

/// A saved layout, or the default one if `bytes` is missing or unreadable.
fn load_bytes(bytes: Option<&[u8]>, registry: &PanelRegistry) -> PanelResult<(Layout, Away)> {
    let fallback = default_layout(registry)?;
    let Some(bytes) = bytes else { return Ok((fallback, Away::new())) };
    let mut envelope = decode(bytes, registry, &fallback)?.envelope;
    if envelope.retained_data.keys().all(|k| k.0 != SIDE_KEY) {
        widen(&mut envelope.layout);
    }
    let away = envelope.retained_data.into_iter().filter_map(|(id, v)| Some((id, v.get(AWAY)?.as_bool()?))).collect();
    Ok((envelope.layout, away))
}

impl Docking {
    pub(super) fn new(panels: &[super::outline::Node]) -> PanelResult<Self> {
        let registry = registry(panels);
        let automated = cfg!(test) || recovery::automated() || std::env::vars_os().any(|(k, _)| { let k = k.to_string_lossy(); k.starts_with("COPPERCRAFT_") && k != "COPPERCRAFT_TIMING" });
        let saved = if automated { None } else { file().and_then(|f| std::fs::read(f).ok()) };
        let (layout, away) = load_bytes(saved.as_deref(), &registry).or_else(|_| load_bytes(None, &registry))?;
        let runtime = build_runtime(panels, &registry, layout)?;
        // As SolidCraft's own panels: cards that let the canvas show through their edges.
        // The tab row is the only header and there is no footer: without these zeros the host keeps
        // an empty band above and below every panel's body.
        let mut options = HostOptions { content_header_height: 0.0, ..Default::default() };
        options.metrics.footer_height = 0.0;
        options.geometry.default_opaque = false;
        // Tabs keep their whole title: a tab narrower than its title would be cut to "Mess…", so
        // the tabs that do not fit go into the strip's overflow menu instead (the host's limit).
        options.metrics.tab_min_width = 256.0;
        let mut host = WorkspacePanelHost::new(options)?;
        host.set_float_on_empty_drop(true);
        let saved_revision = runtime.layout().inspect().revision;
        Ok(Self { runtime, host, native: InAppNativeAdapter, store: DirectLayoutStore, registry, nodes: panels.to_vec(), save: !automated, saved_revision, script: Script::default(), wheel_started_on_panel: false, trackpad_gesture: false, dark: solidcraft_theme::is_dark(), restore: None, away, messages_low: None, menu: None, menu_id: egui::Id::unique("panel-menu"), held: None, clicked: None, allow: Default::default(), unmaximized: Default::default() })
    }

    fn apply(&mut self, models: &Models, mutations: Vec<Mutation>) -> PanelResult<LayoutReply> {
        let (mut commands, mut local) = (NoCommands, NoLocal);
        let mut services = ContentServices { models, commands: &mut commands, local: &mut local };
        let reply = self.runtime.dispatch(LayoutAction::Apply { expected_revision: None, mutations }, &mut self.native, &mut services);
        self.host.invalidate_geometry();
        reply
    }

    /// Open panels by id, in no particular order.
    pub(super) fn open(&self) -> Vec<String> {
        let layout = self.runtime.layout().layout();
        layout.instances.iter().filter(|i| i.requested_open).map(|i| i.id.0.clone()).collect()
    }

    /// The panels on screen: in front, or a tab that shows. A tab that does not fit is only in its
    /// group's overflow menu, so it is not one of them.
    fn on_screen(&self) -> Vec<String> {
        let Some(frame) = self.host.frame() else { return self.open() };
        let mut ids: Vec<String> = frame.layout.sections.iter().flat_map(|s| s.tabs.iter().map(|t| &t.instance).chain([&s.instance])).map(|i| i.0.clone()).collect();
        ids.sort();
        ids.dedup();
        ids
    }

    /// Whether `panel` works on the document in front (the `editors` of panels.txt).
    fn works_in(&self, models: &Models, panel: &str) -> bool {
        self.nodes.iter().find(|n| n.command.as_deref() == Some(panel)).is_none_or(|n| panel_works_in(n, models.0))
    }

    /// Close the open panels that do not work on the document in front, and open again those that
    /// were closed so and do.
    fn follow_editor(&mut self, models: &Models) -> Result<(), String> {
        let leave: Vec<InstanceId> = self.open().iter().filter(|p| !self.works_in(models, p)).filter_map(|p| instance(p)).collect();
        // All the fronts first: closing one brings the next tab forward.
        let leave: Vec<(InstanceId, bool)> = leave.into_iter().map(|id| (id.clone(), self.front_of(&id).as_ref() == Some(&id))).collect();
        for (id, front) in leave {
            self.apply(models, vec![Mutation::Close { instance: id.clone() }]).map_err(|e| e.to_string())?;
            self.away.insert(id, front);
        }
        let back: Vec<InstanceId> = self.away.keys().filter(|id| self.works_in(models, &id.0)).cloned().collect();
        for id in back {
            let front = self.away.remove(&id).unwrap_or(true);
            let fronts: Vec<InstanceId> = self.fronts_of_all();
            self.open_panel(models, &id.0)?;
            if !front {
                let covered = self.runtime.layout().layout().containing(&id).ok().and_then(|s| fronts.iter().find(|f| s.tabs.contains(f)).cloned());
                if let Some(instance) = covered {
                    self.apply(models, vec![Mutation::Activate { instance }]).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }

    /// The panel at the front of every group.
    pub(super) fn fronts_of_all(&self) -> Vec<InstanceId> {
        self.runtime.layout().layout().sections.iter().filter_map(|s| self.front_of(s.tabs.first()?)).collect()
    }

    /// The panel at the front of the tabs that hold `panel`.
    fn front_of(&self, panel: &InstanceId) -> Option<InstanceId> {
        let service = self.runtime.layout();
        let s = service.layout().sections.iter().find(|s| s.tabs.contains(panel))?;
        let availability: AvailabilityMap = s.tabs.iter().map(|i| (i.clone(), service.availability(i))).collect();
        presented_tab(s, &availability).cloned()
    }

    /// The panel at the front of the first section of each dock (left, right, bottom).
    fn fronts(&self) -> [Option<String>; 3] {
        let service = self.runtime.layout();
        let front = |zone| {
            service.layout().sections.iter().filter(|s| s.location == SectionLocation::Dock { zone }).find_map(|s| {
                let availability: AvailabilityMap = s.tabs.iter().map(|i| (i.clone(), service.availability(i))).collect();
                presented_tab(s, &availability).map(|i| i.0.clone())
            })
        };
        [front(Zone::Left), front(Zone::Right), front(Zone::Bottom)]
    }

    fn handle(&mut self, models: &Models, request: Request) -> Result<(), String> {
        let err = |e: PanelError| e.to_string();
        match request {
            Request::Toggle(panel) | Request::Show(panel) if !self.works_in(models, &panel) => {
                let name = self.nodes.iter().find(|n| n.command.as_deref() == Some(panel.as_str())).map_or(panel.as_str(), |n| n.label.as_str());
                let other = if models.0 == "sch" { "board" } else { "schematic sheet" };
                self.away.insert(instance(&panel).ok_or("bad panel id")?, true);
                self.saved_revision = u64::MAX;
                return Err(format!("{name} works on a {other}: it opens when one is in front"));
            }
            Request::Reset => {
                self.away.clear();
                let layout = default_layout(&self.registry).map_err(err)?;
                let (mut commands, mut local) = (NoCommands, NoLocal);
                let mut services = ContentServices { models, commands: &mut commands, local: &mut local };
                self.runtime.dispatch(LayoutAction::Replace { expected_revision: None, layout }, &mut self.native, &mut services).map_err(err)?;
                self.host.invalidate_context();
            }
            Request::Toggle(panel) => {
                let id = instance(&panel).ok_or("bad panel id")?;
                // A panel behind another tab looks closed, so choosing it brings it forward.
                if !self.runtime.layout().layout().instance(&id).is_ok_and(|i| i.requested_open) {
                    self.open_panel(models, &panel)?;
                } else if self.front_of(&id).is_some_and(|f| f != id) {
                    self.apply(models, vec![Mutation::Activate { instance: id }]).map_err(err)?;
                } else {
                    self.apply(models, vec![Mutation::Close { instance: id }]).map_err(err)?;
                }
            }
            Request::Show(panel) => {
                let id = instance(&panel).ok_or("bad panel id")?;
                if !self.runtime.layout().layout().instance(&id).is_ok_and(|i| i.requested_open) {
                    self.open_panel(models, &panel)?;
                } else {
                    if let Some(covered) = self.front_of(&id).filter(|f| *f != id) {
                        self.restore = Some((id.clone(), covered));
                    }
                    self.apply(models, vec![Mutation::Activate { instance: id }]).map_err(err)?;
                }
            }
            Request::Offer(panel) => {
                let agents = instance("view.panel.agents").ok_or("bad panel id")?;
                let front = self.front_of(&agents).as_ref() == Some(&agents);
                self.handle(models, Request::Show(panel))?;
                if front && self.front_of(&agents).as_ref() != Some(&agents) {
                    self.restore = None;
                    self.apply(models, vec![Mutation::Activate { instance: agents }]).map_err(err)?;
                }
            }
            Request::Restore => {
                if let Some((shown, covered)) = self.restore.take() {
                    // Only while the panel the tool showed is still in front: not after a tab click.
                    if self.front_of(&shown).as_ref() == Some(&shown) && self.front_of(&covered).is_some() {
                        self.apply(models, vec![Mutation::Activate { instance: covered }]).map_err(err)?;
                    }
                }
            }
            Request::Drag { panel, target, hold } => self.script_drag(&panel, &target, hold)?
        }
        Ok(())
    }

    fn open_panel(&mut self, models: &Models, panel: &str) -> Result<(), String> {
        let err = |e: PanelError| e.to_string();
        let id = instance(panel).ok_or("bad panel id")?;
        let kind = PanelKind::new(panel).map_err(err)?;
        let layout = self.runtime.layout().layout();
        // A panel closed before goes back where it was; a new one to its default dock.
        let destination = if layout.instance(&id).is_ok() { None } else { Some(first_destination(layout, &self.registry, &kind)) };
        self.apply(models, vec![Mutation::Open { kind, instance: id.clone(), destination }]).map_err(err)?;
        self.apply(models, vec![Mutation::Activate { instance: id }]).map_err(err)?;
        Ok(())
    }

    /// Messages has just been docked at the bottom: open Log as its second tab, unless it is open.
    fn pair_log(&mut self, models: &Models) -> PanelResult<()> {
        let [messages, log] = ["view.panel.messages", "view.panel.log"].map(|p| instance(p).expect("a panel id"));
        let layout = self.runtime.layout().layout();
        let open = |id: &InstanceId| layout.instance(id).is_ok_and(|i| i.requested_open);
        let low = layout.containing(&messages).ok().filter(|s| open(&messages) && s.location == SectionLocation::Dock { zone: Zone::Bottom }).map(|s| (s.id.clone(), s.tabs.len()));
        let was = self.messages_low.replace(low.is_some());
        let (Some((section, index)), Some(false)) = (low, was) else { return Ok(()) };
        if open(&log) {
            return Ok(());
        }
        let join = Destination::JoinTab { section, index };
        let step = if layout.instance(&log).is_ok() { Mutation::Move { instance: log.clone(), destination: join } } else { Mutation::Open { kind: PanelKind::new("view.panel.log")?, instance: log.clone(), destination: Some(join) } };
        self.apply(models, vec![step])?;
        if !self.runtime.layout().layout().instance(&log).is_ok_and(|i| i.requested_open) {
            self.apply(models, vec![Mutation::Open { kind: PanelKind::new("view.panel.log")?, instance: log, destination: None }])?;
        }
        self.apply(models, vec![Mutation::Activate { instance: messages }]).map(|_| ())
    }

    /// A side column always reaches the bottom of its dock. Heights the user set (a dragged splitter
    /// or card edge, maybe in a smaller window) can add up to less than that, so the largest open
    /// card of such a column gives up its set height and takes the rest. True if the layout changed.
    fn fill_side_columns(&mut self, models: &Models) -> PanelResult<bool> {
        let Some(frame) = self.host.frame().filter(|_| !self.host.interaction().is_captured()) else { return Ok(false) };
        let (layout, shown) = (self.runtime.layout().layout(), &frame.layout);
        let gap = shown.metrics.gap;
        let bottom = shown.sections.iter().filter(|s| s.zone == Zone::Bottom).map(|s| s.outer.size.height + gap).fold(0.0, f32::max);
        let room = shown.capacity.size.height - bottom;
        let mut resets = vec![];
        for column in &layout.columns {
            let cards: Vec<_> = layout.sections.iter().filter(|s| s.column.as_ref() == Some(&column.id)).filter_map(|s| Some((s, shown.sections.iter().find(|h| h.section == s.id && !h.peek)?))).collect();
            let used: f32 = cards.iter().map(|(_, h)| h.outer.size.height + gap).sum::<f32>() - gap;
            if used < room - 1.0 {
                let largest = cards.iter().map(|(s, _)| s).filter(|s| !s.collapsed && s.preferred_extent.is_some()).max_by(|a, b| a.weight.total_cmp(&b.weight));
                resets.extend(largest.map(|s| Mutation::ResetSideHeight { section: s.id.clone() }));
            }
        }
        let changed = !resets.is_empty();
        if changed {
            self.apply(models, resets)?;
        }
        Ok(changed)
    }

    fn save_if_changed(&mut self) {
        let state = self.runtime.layout().inspect();
        if !self.save || state.revision == self.saved_revision || self.host.interaction().is_captured() {
            return;
        }
        self.saved_revision = state.revision;
        if let (Some(f), Ok(bytes)) = (file(), save_bytes(&state.layout, &self.away, &self.registry)) {
            let _ = std::fs::create_dir_all(f.parent().unwrap_or(std::path::Path::new("."))).and_then(|_| std::fs::write(&f, bytes));
        }
    }
}

impl Shell {
    /// View > Panels: turn a panel on or off.
    pub(super) fn dock_toggle(&mut self, panel: &str) {
        self.dock_requests.push(Request::Toggle(panel.to_string()));
    }

    /// Open a panel if it is closed and bring it to the front of its tabs.
    pub(super) fn dock_show(&mut self, panel: &str) {
        self.dock_requests.push(Request::Show(panel.to_string()));
    }

    /// The same for a panel nobody asked for, which leaves Agents in front.
    pub(super) fn dock_offer(&mut self, panel: &str) {
        self.dock_requests.push(Request::Offer(panel.to_string()));
    }

    pub(super) fn dock_reset(&mut self) {
        self.dock_requests.push(Request::Reset);
    }

    /// The dev click `dock:<panel>:<target>` or `hold:<panel>:<target>`.
    pub(super) fn dock_dev(&mut self, click: &str) -> bool {
        let (hold, rest) = match click.split_once(':') {
            Some(("dock", r)) => (false, r),
            Some(("hold", r)) if !r.contains('>') => (true, r),
            _ => return false,
        };
        let Some((panel, target)) = rest.split_once(':') else { return false };
        self.dock_requests.push(Request::Drag { panel: panel.trim().to_string(), target: target.trim().to_string(), hold });
        true
    }

    /// Scripted pointer events for a dev drag.
    pub(super) fn dock_raw_input(&mut self, raw: &mut egui::RawInput) {
        if let Some(d) = self.docking.as_mut() {
            d.raw_input(raw);
        }
    }

    /// After the dev clicks are in the input: take right-clicks on panel title bars and tabs.
    pub(super) fn dock_intercept(&mut self, raw: &mut egui::RawInput) {
        if let Some(d) = self.docking.as_mut() {
            d.intercept_menu(raw);
        }
    }

    /// The body of one panel.
    pub(super) fn panel_content(&mut self, ui: &mut egui::Ui, id: &str) {
        match id {
            "view.panel.properties" => self.properties(ui),
            "view.panel.projects" => self.pn_projects(ui),
            "view.panel.messages" => self.messages_panel(ui),
            "view.panel.agents" => self.agents_panel(ui),
            "view.panel.comments" => self.comments_panel(ui),
            "view.panel.log" => self.log_panel(ui),
            "view.panel.components" => self.pn_components(ui),
            "view.panel.manufacturer_part_search" => self.pn_supplier(ui),
            other => {
                let label = self.ui.panels.iter().find(|p| p.command.as_deref() == Some(other)).map(|p| p.label.clone()).unwrap_or_default();
                self.panel_body(ui, other, &label);
            }
        }
        self.soon_fields(ui, id);
    }

    /// Draw the documents over the whole window (`documents`), then the panel cards over them.
    /// [`uncovered`] then gives the part of the documents no panel covers.
    pub(super) fn docks(&mut self, ui: &mut egui::Ui, documents: impl FnOnce(&mut Shell, &mut egui::Ui, egui::Rect, bool)) {
        let capacity = ui.available_rect_before_wrap();
        let mut d = match self.docking.take() {
            Some(d) => d,
            None => match Docking::new(&self.ui.panels) {
                Ok(d) => Box::new(d),
                Err(e) => {
                    self.messages.push(format!("panels: {e}"));
                    FREE.set(Some(capacity));
                    return documents(self, ui, capacity, false);
                }
            },
        };
        let models = Models(if self.kind() == DocKind::Schematic { "sch" } else { "pcb" });
        // A live theme switch: restyle the cards and tabs in the new palette.
        if d.dark != solidcraft_theme::is_dark() {
            d.dark = solidcraft_theme::is_dark();
            d.host.invalidate_context();
        }
        let idle = self.tool == super::tools::Tool::Select;
        if idle && d.restore.is_some() {
            self.dock_requests.push(Request::Restore);
        }
        for r in std::mem::take(&mut self.dock_requests) {
            if let Err(e) = d.handle(&models, r) {
                self.messages.push(format!("panels: {e}"));
            }
        }
        if let Err(e) = d.follow_editor(&models) {
            self.messages.push(format!("panels: {e}"));
        }
        if let Err(e) = d.pair_log(&models) {
            self.messages.push(format!("panels: {e}"));
        }
        if idle {
            // Shown by a selection, say: the next tool to end did not cover anything here.
            d.restore = None;
        }
        // Size the bottom dock to the panel that came to its front (BOM lines, messages).
        self.dock_tab = d.fronts();
        if let Some(h) = self.pn_bottom_size() {
            let front = self.dock_tab[2].clone().and_then(|p| instance(&p));
            if let Some(s) = front.and_then(|i| d.runtime.layout().layout().containing(&i).ok().map(|s| s.id.clone())) {
                let _ = d.apply(&models, vec![Mutation::SetBottomHeight { section: s, height: h }]);
            }
        }
        let (mut commands, mut local) = (NoCommands, NoLocal);
        let viewport = capacity;
        let mut documents = Some(documents);
        // SolidCraft draws panel tabs in its application bar's colours, which are light on dark
        // in both themes; on light cards give them the cards' own ink.
        let mut body = Tokens::get();
        if !solidcraft_theme::is_dark() {
            (body.app_bar_text, body.app_bar_tab_active, body.app_bar_hover) = (body.text, body.accent_soft, body.hover);
        }
        let _headers = scoped_panel_tokens(header_tokens(body));
        let result = (|| -> PanelResult<()> {
            let mut services = ContentServices { models: &models, commands: &mut commands, local: &mut local };
            let _ = d.runtime.update(&mut services);
            d.host.note_egui_context(ui.ctx(), true);
            // Cards keep a gap from the window edges and each other, as SolidCraft's do.
            let gap = solidcraft_ui_kit::Container::new(ui.ctx(), solidcraft_ui_kit::Surface::Panel).gap();
            let room = capacity.shrink(gap.min(capacity.width().min(capacity.height()) / 4.0));
            // Lay out again, from new measurements, if a side column had to be made to fill its height.
            for pass in 0..2 {
                d.host.capture_metrics(&d.runtime, &models)?;
                d.host.capture_reservations(&d.runtime, &d.store)?;
                d.host.set_gap(gap)?;
                d.host.set_wide_grab(true);
                d.host.prepare_in_domain(&d.runtime, logical_rect(capacity), logical_rect(room), &[])?;
                if pass > 0 || !d.fill_side_columns(&models)? {
                    break;
                }
            }
            // Until the open panels have been laid out there is nothing to fit around yet.
            let laid_out = d.host.frame().filter(|f| !f.layout.sections.is_empty() || d.open().is_empty());
            FREE.set(laid_out.map(|f| free_area(capacity, f.layout.sections.iter().map(|s| egui_rect(s.outer)))));
            if let Some(f) = documents.take() {
                // Panel content receives the wheel input after the documents have been drawn.
                let (pointer, new_scroll) = ui.input(|i| {
                    use egui::{MouseWheelSource::{Trackpad, Unknown, Wheel}, TouchPhase::{Cancel, End, Move, Start}};
                    let mut starts = false;
                    for event in &i.events {
                        let egui::Event::MouseWheel { phase, source, .. } = *event else { continue };
                        match (source, phase) {
                            (Trackpad, Start) => { d.trackpad_gesture = true; starts = true; }
                            (Trackpad, End | Cancel) => d.trackpad_gesture = false,
                            (Wheel | Unknown, Start | Move) => { d.trackpad_gesture = false; starts = true; }
                            // Some precise scroll devices report moves without a gesture start.
                            (Trackpad, Move) if !d.trackpad_gesture => starts = true,
                            _ => {}
                        }
                    }
                    (i.pointer.hover_pos(), starts)
                });
                let over_panel = pointer.is_some_and(|p| {
                    laid_out.is_some_and(|frame| frame.layout.sections.iter().any(|s| egui_rect(s.outer).contains(p)))
                });
                if new_scroll {
                    d.wheel_started_on_panel = over_panel;
                }
                // egui can keep delivering smooth wheel delta after the pointer leaves a panel.
                let _own = scoped_panel_tokens(body);
                f(self, ui, viewport, over_panel || d.wheel_started_on_panel);
            }
            let Docking { runtime, host, native, store, .. } = &mut *d;
            let mut content = Bodies(self, body);
            host.show_deferred_with_content(ui, runtime, native, &mut services, &mut content)?;
            host.finish(ui, runtime, native, &mut services, store)
        })();
        if let Some(f) = documents.take() {
            f(self, ui, viewport, false);
        }
        if let Err(e) = result {
            log_once(&mut self.messages, format!("panels: {e}"));
        }
        if let Some(e) = d.header_buttons(ui.ctx(), &models) {
            log_once(&mut self.messages, e);
        }
        let titles: Vec<(String, String)> = self.ui.panels.iter().filter_map(|p| Some((p.command.clone()?, p.label.clone()))).collect();
        if let Some(e) = d.show_menu(ui.ctx(), &models, &|i: &InstanceId| titles.iter().find(|(c, _)| *c == i.0).map_or_else(|| i.0.clone(), |t| t.1.clone())) {
            log_once(&mut self.messages, e);
        }
        self.dev.held = d.scripted();
        if d.scripted() {
            ui.ctx().request_repaint();
            // Hold a screenshot run's count until the scripted drag is done.
            self.dev.frame = self.dev.frame.min(8);
        }
        let shown = d.on_screen();
        if shown != self.open_panels {
            self.open_panels = shown;
            self.invalidate_native_menu();
        }
        let was = std::mem::replace(&mut self.dock_tab, d.fronts());
        // Only a click on its tab brings Components forward while drawing: that opens it to search.
        let search = Some("view.panel.components");
        if ui.input(|i| i.pointer.any_click()) && self.dock_tab.iter().zip(&was).any(|(now, was)| now.as_deref() == search && now != was) {
            self.opts.search_focus = true;
        }
        d.save_if_changed();
        self.docking = Some(d);
    }
}

#[cfg(test)]
impl Shell {
    pub(super) fn panel_state(&self) -> (serde_json::Value, Vec<String>, Vec<String>) {
        let d = self.docking.as_ref().unwrap();
        (serde_json::to_value(d.runtime.layout().layout()).unwrap(), d.fronts_of_all().into_iter().map(|i| i.0).collect(), self.open_panels.clone())
    }
}
#[cfg(test)]
impl Docking {
    pub(super) fn float_for_test(&mut self, panel: &str) {
        let id = instance(panel).unwrap();
        let m = self.float_move(&id, egui::pos2(600.0, 200.0));
        self.apply(&Models("pcb"), vec![m]).unwrap();
    }
}

/// What a row of the panel menu asks for.
enum Pick {
    Allow(bool, bool),
    Float,
    Group(SectionId),
    Maximize,
    Restore,
    Close,
}

fn is_dock_zone(zone: Zone, horizontal: bool) -> bool {
    if horizontal { zone == Zone::Bottom } else { matches!(zone, Zone::Left | Zone::Right) }
}

fn log_once(messages: &mut super::msgs::Msgs, m: String) {
    if messages.last() != Some(&m) {
        messages.push(m);
    }
}

thread_local!(static FREE: std::cell::Cell<Option<egui::Rect>> = const { std::cell::Cell::new(None) });

/// The part of the document area that no docked or floating panel covers, as laid out this
/// frame (None before the panels are first laid out). Fit to document uses it, so a fitted
/// sheet is never under a panel.
pub(super) fn uncovered() -> Option<egui::Rect> {
    FREE.get()
}

/// Where a bar floating over `canvas` goes: the part of it no panel covers, or all of it when
/// the panels leave next to nothing.
pub(super) fn bar_area(canvas: egui::Rect) -> egui::Rect {
    uncovered().map(|f| f.intersect(canvas)).filter(|f| f.width() > 60.0 && f.height() > 60.0).unwrap_or(canvas)
}

/// Say that `area` is all free, for a window with no panels; returns what was free before.
pub(super) fn set_uncovered(area: Option<egui::Rect>) -> Option<egui::Rect> {
    FREE.replace(area)
}

/// The biggest rectangle of `area` that none of `panels` is in.
fn free_area(area: egui::Rect, panels: impl Iterator<Item = egui::Rect>) -> egui::Rect {
    let mut panels: Vec<egui::Rect> = panels.map(|p| p.intersect(area)).filter(|p| p.is_positive()).collect();
    panels.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let edges = |side: fn(&egui::Rect) -> f32, end: f32| panels.iter().map(side).chain([end]).collect::<Vec<_>>();
    let (lefts, rights) = (edges(egui::Rect::right, area.left()), edges(egui::Rect::left, area.right()));
    let mut best = egui::Rect::NOTHING;
    for (&left, &right) in lefts.iter().flat_map(|l| rights.iter().map(move |r| (l, r))).filter(|(l, r)| l < r) {
        // Down this strip, the gap above each panel in it and the one under the last.
        let mut top = area.top();
        let within = panels.iter().filter(|p| p.left() < right && p.right() > left).map(|p| (p.top(), p.bottom()));
        for (above, below) in within.chain([(area.bottom(), area.bottom())]) {
            let gap = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, above));
            if gap.is_positive() && (!best.is_positive() || gap.area() > best.area()) {
                best = gap;
            }
            top = top.max(below);
        }
    }
    if best.is_positive() { best } else { area }
}

#[cfg(test)]
mod tests;
