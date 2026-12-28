//! Where a rule applies: Altium's choices (All, Net, Net Class, Layer, Net and Layer, Custom
//! Query) in front of the rule's scope query. Each choice writes the query it stands for.

use crate::shell::{net_pick, prop_rows};
use coppercraft_model::pcb::Board;
use coppercraft_model::rules::Query;
use coppercraft_model::rules::query::{Expr, Func};
use egui::{RichText, Ui};
use solidcraft_theme::Tokens;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    All,
    Net,
    NetClass,
    Layer,
    NetAndLayer,
    Custom,
}

const CHOICES: [(Choice, &str); 6] = [
    (Choice::All, "All"),
    (Choice::Net, "Net"),
    (Choice::NetClass, "Net Class"),
    (Choice::Layer, "Layer"),
    (Choice::NetAndLayer, "Net and Layer"),
    (Choice::Custom, "Custom Query"),
];

/// What a query's choice names: a net or a net class, and a layer.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Names {
    net: String,
    layer: String,
}

/// The choice a query stands for, and the names in it.
pub fn read(text: &str) -> (Choice, Names) {
    let arg = |e: &Expr, f: Func| match e {
        Expr::Call(g, a) if *g == f && a.len() == 1 => Some(a[0].clone()),
        _ => None,
    };
    let Ok(q) = Query::parse(text) else { return (Choice::Custom, Names::default()) };
    if q.is_all() {
        return (Choice::All, Names::default());
    }
    for (choice, f) in [(Choice::Net, Func::InNet), (Choice::NetClass, Func::InNetClass)] {
        if let Some(net) = arg(&q.expr, f) {
            return (choice, Names { net, ..Default::default() });
        }
    }
    if let Some(layer) = arg(&q.expr, Func::OnLayer) {
        return (Choice::Layer, Names { layer, ..Default::default() });
    }
    if let Expr::And(a, b) = &q.expr
        && let (Some(net), Some(layer)) = (arg(a, Func::InNet), arg(b, Func::OnLayer))
    {
        return (Choice::NetAndLayer, Names { net, layer });
    }
    (Choice::Custom, Names::default())
}

/// The query for `choice`; None for a custom one, which is typed.
pub fn write(choice: Choice, n: &Names) -> Option<String> {
    let call = |f: &str, v: &str| format!("{f}('{}')", v.replace('\'', "''"));
    Some(match choice {
        Choice::All => "All".into(),
        Choice::Net => call("InNet", &n.net),
        Choice::NetClass => call("InNetClass", &n.net),
        Choice::Layer => call("OnLayer", &n.layer),
        Choice::NetAndLayer => format!("{} And {}", call("InNet", &n.net), call("OnLayer", &n.layer)),
        Choice::Custom => return None,
    })
}

/// A drop-down of `names`, headed by what to choose until one is.
fn pick(ui: &mut Ui, width: f32, now: &mut String, what: &str, names: &[&str]) -> bool {
    let mut changed = false;
    let shown = if now.is_empty() { format!("Choose a {what}") } else { now.clone() };
    prop_rows::dropdown(ui, width, &shown, |ui| {
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            if names.is_empty() {
                ui.weak(format!("This board has no {what} yet"));
            }
            for n in names {
                if ui.selectable_label(now == n, *n).clicked() {
                    *now = n.to_string();
                    changed = true;
                }
            }
        });
    });
    changed
}

/// One scope: the choice, what it names, and for a custom query its box, checked as you type.
/// `custom` keeps the box open for a query that one of the other choices could show.
pub fn show(ui: &mut Ui, id: &str, title: &str, text: &mut String, custom: &mut bool, board: &Board) -> bool {
    let before = text.clone();
    ui.spacing_mut().item_spacing = egui::vec2(12.0, 8.0);
    ui.label(RichText::new(title).size(15.0).strong());
    let (read, mut names) = read(text);
    let mut choice = if *custom { Choice::Custom } else { read };
    let half = ((ui.available_width() - 12.0) / 2.0).min(200.0);
    let net = matches!(choice, Choice::Net | Choice::NetClass | Choice::NetAndLayer);
    ui.horizontal(|ui| {
        let now = CHOICES.iter().find(|c| c.0 == choice).map_or("", |c| c.1);
        let mut to = None;
        prop_rows::dropdown(ui, half, now, |ui| {
            for (c, name) in CHOICES {
                if ui.selectable_label(c == choice, name).clicked() {
                    to = Some(c);
                }
            }
        });
        if let Some(to) = to.filter(|c| *c != choice) {
            // A class and a net share a box, but one's name means nothing to the other.
            if (to == Choice::NetClass) != (choice == Choice::NetClass) {
                names.net.clear();
            }
            *custom = to == Choice::Custom;
            choice = to;
            if let Some(q) = write(to, &names) {
                *text = q;
            }
            return;
        }
        let mut changed = false;
        if net {
            let class = choice == Choice::NetClass;
            let mut all: Vec<&str> = if class { board.classes.iter().map(|c| c.name.as_str()).collect() } else { board.nets.iter().map(|n| n.name.as_str()).filter(|n| !n.is_empty()).collect() };
            all.sort_unstable();
            changed |= pick(ui, half - if class { 0.0 } else { 32.0 }, &mut names.net, if class { "net class" } else { "net" }, &all);
        }
        match choice {
            Choice::All => prop_rows::note(ui, "Every object on the board"),
            Choice::Layer => changed |= pick(ui, half, &mut names.layer, "layer", &layers(board)),
            Choice::Net | Choice::NetAndLayer => {
                if let Some(n) = net_pick::button(ui, ("rule_scope", id)) {
                    names.net = n;
                    changed = true;
                }
            }
            _ => {}
        }
        if changed && let Some(q) = write(choice, &names) {
            *text = q;
        }
    });
    if choice == Choice::NetAndLayer && pick(ui, half, &mut names.layer, "layer", &layers(board)) {
        *text = write(choice, &names).unwrap_or_default();
    }
    if choice == Choice::Custom {
        // Typing `All` must not take the box away.
        *custom = true;
        query(ui, id, text);
    } else if (net && names.net.is_empty()) || (matches!(choice, Choice::Layer | Choice::NetAndLayer) && names.layer.is_empty()) {
        ui.label(RichText::new("Matches nothing until you choose one").size(13.0).color(Tokens::get().warning));
    }
    *text != before
}

fn layers(board: &Board) -> Vec<&str> {
    use coppercraft_model::pcb::StackKind;
    board.stack.layers.iter().filter(|l| matches!(l.kind, StackKind::Signal | StackKind::Plane)).map(|l| l.name.as_str()).collect()
}

/// The box of a custom query with the net eyedropper, and what is wrong or what it matches.
fn query(ui: &mut Ui, id: &str, text: &mut String) {
    let t = Tokens::get();
    let edit = egui::Id::unique(("rule_query", id));
    let held = edit.with("typed");
    let focused_before = ui.memory(|m| m.has_focus(edit));
    // Keep what is typed apart from the rule while the box is focused, so the shown layer names do
    // not change under the cursor; the rule holds the stored names.
    let mut buf = if focused_before { ui.data_mut(|d| d.get_temp::<String>(held)).unwrap_or_else(|| text.clone()) } else { text.clone() };
    let parsed = Query::parse(&buf);
    let (mut focused, mut changed) = (false, false);
    ui.horizontal(|ui| {
        let size = egui::vec2(ui.available_width() - 32.0, 34.0);
        let hint = "InNet('GND') Or InNetClass('Power')";
        let r = ui.add_sized(size, prop_rows::text_box(ui, &mut buf, hint, focused_before, parsed.is_err()).id(edit).min_size(size).desired_width(size.x - 20.0));
        (focused, changed) = (r.has_focus(), r.changed());
        if let Some(n) = net_pick::button(ui, ("rule_scope", id)) {
            net_pick::add_in_net(&mut buf, &n);
        }
    });
    if focused || changed {
        ui.data_mut(|d| d.insert_temp(held, buf.clone()));
    } else {
        ui.data_mut(|d| d.remove::<String>(held));
    }
    *text = buf;
    let (said, colour) = match parsed {
        Ok(q) if q.warnings.is_empty() => (if q.is_all() { "Every object on the board".into() } else { "Query OK".into() }, t.form_success),
        Ok(q) => (format!("Query OK; not checked yet: {}", q.warnings.join("; ")), t.warning),
        Err(e) => {
            let left = text.get(..e.pos).unwrap_or(text);
            let after = if left.trim().is_empty() { String::new() } else { format!(", after {}", left.trim()) };
            (format!("Error at character {}{after}: {}", e.pos + 1, e.message), t.error)
        }
    };
    ui.add(egui::Label::new(RichText::new(said).size(13.0).color(colour)).wrap());
}
