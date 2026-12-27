//! Altium-style accelerators: every menu title and item gets an underlined letter, and typing the
//! letters of a menu path (F, N, S...) runs that item. Letters follow the keymap's chords where
//! one exists (Place > Wire is W because of `P,W`), so the underlines and the shortcuts agree.

use super::outline::Node;
use coppercraft_keymap::{Binding, Context, Keymap, Stroke};

/// Menu titles whose letter is not their first (Project is C in Altium, Route is U).
const TITLES: &[(&str, char)] = &[("Project", 'C'), ("Route", 'U')];

/// Submenus one key opens on its own: A is Edit > Align. Their rows take the letters of that key's chords.
const POPUPS: &[(&str, char)] = &[("Align", 'A')];

/// The rows of the submenu that `key` opens on its own (see [`POPUPS`]).
pub fn popup(menus: &[Node], key: char) -> Option<&[Node]> {
    let (title, _) = POPUPS.iter().find(|(_, c)| c.eq_ignore_ascii_case(&key))?;
    menus.iter().flat_map(|m| &m.children).find(|n| n.label == *title && !n.children.is_empty()).map(|n| &n.children[..])
}

/// Underline letters for `menus` and return the chord bindings their paths make.
pub fn assign(menus: &mut [Node], map: &Keymap, ctx: Context) -> Vec<Binding> {
    let chords: Vec<(Vec<char>, &str)> = map
        .bindings
        .iter()
        .filter(|b| b.context == ctx || b.context == Context::Any)
        .filter_map(|b| {
            let keys: Option<Vec<char>> = b.keys.iter().map(|s| letter(s)).collect();
            keys.filter(|k| k.len() > 1).map(|k| (k, b.command.as_str()))
        })
        .collect();
    let mut out = Vec::new();
    level(menus, &mut Vec::new(), &chords, &mut out);
    out.retain(|(path, _)| {
        // The keymap wins: skip a path that is, or is a prefix of, or has as prefix, one of its chords.
        !map.bindings.iter().filter(|b| b.context == ctx || b.context == Context::Any).any(|b| {
            let n = b.keys.len().min(path.len());
            b.keys.iter().take(n).map(letter).eq(path.iter().take(n).map(|c| Some(*c)))
        })
    });
    out.into_iter()
        .map(|(path, command)| Binding { keys: path.iter().map(|c| c.to_string().parse::<Stroke>().expect("a letter parses")).collect(), command, context: ctx, when: Default::default() })
        .collect()
}

/// Forget underline letters and paths, before `assign` runs again for another keymap.
pub fn reset(nodes: &mut [Node]) {
    for n in nodes {
        n.accel = None;
        n.attrs.retain(|(k, _)| k != "path");
        reset(&mut n.children);
    }
}

fn letter(s: &Stroke) -> Option<char> {
    let k = s.key.as_str();
    (!s.ctrl && !s.alt && !s.shift && k.len() == 1).then(|| k.chars().next().unwrap()).filter(char::is_ascii_alphanumeric)
}

fn level(nodes: &mut [Node], path: &mut Vec<char>, chords: &[(Vec<char>, &str)], out: &mut Vec<(Vec<char>, String)>) {
    let depth = path.len();
    let mut used: Vec<char> = Vec::new();
    // The letter the keymap wants for a node: from any command below it whose chord runs along this path.
    let wanted = |n: &Node| -> Option<char> {
        if depth == 0 {
            if let Some((_, c)) = TITLES.iter().find(|(t, _)| *t == n.label) {
                return Some(*c);
            }
        }
        let mut cmds = Vec::new();
        n.commands(&mut cmds);
        cmds.iter().find_map(|c| chords.iter().find(|(k, cmd)| cmd == c && k.len() > depth && k[..depth] == path[..]).map(|(k, _)| k[depth]))
    };
    let mut picks: Vec<Option<usize>> = vec![None; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        if let Some(c) = wanted(n).filter(|c| !used.contains(c)) {
            if let Some(at) = find(&n.label, c) {
                picks[i] = Some(at);
                used.push(c);
            }
        }
    }
    for (i, n) in nodes.iter().enumerate() {
        if n.separator || picks[i].is_some() {
            continue;
        }
        let chars: Vec<char> = n.label.chars().collect();
        let starts = (0..chars.len()).filter(|&j| j == 0 || !chars[j - 1].is_alphanumeric());
        let any = 0..chars.len();
        if let Some(at) = starts.chain(any).find(|&j| chars[j].is_ascii_alphanumeric() && !used.contains(&chars[j].to_ascii_uppercase())) {
            picks[i] = Some(at);
            used.push(chars[at].to_ascii_uppercase());
        }
    }
    for (n, pick) in nodes.iter_mut().zip(picks) {
        n.accel = pick;
        let Some(at) = pick else { continue };
        path.push(n.label.chars().nth(at).unwrap().to_ascii_uppercase());
        n.attrs.push(("path".into(), path.iter().map(char::to_string).collect::<Vec<_>>().join(",")));
        if n.children.is_empty() {
            if let Some(c) = &n.command {
                out.push((path.clone(), c.clone()));
            }
        } else {
            // A popup's chords (A,L) name its rows wherever its menu path (E,G) leads.
            let own: Vec<_> = POPUPS.iter().filter(|(t, _)| *t == n.label)
                .flat_map(|(_, key)| chords.iter().filter(move |(k, _)| k[0] == *key))
                .map(|(k, c)| ([&path[..], &k[1..]].concat(), *c)).collect();
            level(&mut n.children, path, if own.is_empty() { chords } else { &own }, out);
        }
        path.pop();
    }
}

/// Every node's accelerator path and label, for the chord hint ("P,W" -> "Wire").
pub fn labels(nodes: &[Node], ctx: Context, out: &mut Vec<(Context, String, String)>) {
    for n in nodes {
        if let Some(p) = n.attr("path") {
            let more = if n.children.is_empty() { "" } else { " >" };
            out.push((ctx, p.to_string(), format!("{}{more}", n.label.trim_end_matches("..."))));
        }
        labels(&n.children, ctx, out);
    }
}

/// Where letter `c` sits in a label, a word start first.
fn find(label: &str, c: char) -> Option<usize> {
    let chars: Vec<char> = label.chars().collect();
    let hit = |j: usize| chars[j].to_ascii_uppercase() == c;
    (0..chars.len()).find(|&j| hit(j) && (j == 0 || !chars[j - 1].is_alphanumeric())).or_else(|| (0..chars.len()).find(|&j| hit(j)))
}

/// A label with its accelerator underlined, coloured by the widget (PLACEHOLDER) or by `ink`.
pub fn job(label: &str, accel: Option<usize>, font: egui::FontId, ink: egui::Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let fmt = |underline: bool| egui::TextFormat {
        font_id: font.clone(),
        color: ink,
        underline: if underline { egui::Stroke::new(1.0, ink) } else { egui::Stroke::NONE },
        ..Default::default()
    };
    let chars: Vec<char> = label.chars().collect();
    match accel.filter(|&a| a < chars.len()) {
        Some(a) => {
            job.append(&chars[..a].iter().collect::<String>(), 0.0, fmt(false));
            job.append(&chars[a].to_string(), 0.0, fmt(true));
            job.append(&chars[a + 1..].iter().collect::<String>(), 0.0, fmt(false));
        }
        None => job.append(label, 0.0, fmt(false)),
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_letters_win_and_siblings_stay_unique() {
        let map = Keymap::from_toml(super::super::keys::ALTIUM).unwrap();
        let mut ui = super::super::outline::Ui::load();
        let made = assign(&mut ui.sch_menus, &map, Context::Schematic);
        let place = ui.sch_menus.iter().find(|n| n.label == "Place").unwrap();
        assert_eq!(place.label.chars().nth(place.accel.unwrap()), Some('P'));
        let wire = place.children.iter().find(|n| n.label == "Wire").unwrap();
        assert_eq!(wire.attr("path"), Some("P,W"));
        fn unique(nodes: &[Node]) {
            let mut seen = Vec::new();
            for n in nodes.iter().filter(|n| !n.separator) {
                if let Some(a) = n.accel {
                    let c = n.label.chars().nth(a).unwrap().to_ascii_uppercase();
                    assert!(!seen.contains(&c), "{c} twice beside {}", n.label);
                    seen.push(c);
                }
                unique(&n.children);
            }
        }
        unique(&ui.sch_menus);
        assert!(made.len() > 200, "menu paths make chords: {}", made.len());
        assert!(!made.iter().any(|b| b.command == "sch.place.wire"), "the keymap's own chord is not repeated");
    }

    /// Design > Board Shape opens with S and its rows keep Altium's letters, without taking D,R or D,K.
    #[test]
    fn board_shape_opens_with_s_and_keeps_altiums_row_letters() {
        use coppercraft_keymap::{ChordState, Outcome};
        let map = Keymap::from_toml(super::super::keys::ALTIUM).unwrap();
        let mut ui = super::super::outline::Ui::load();
        assign(&mut ui.pcb_menus, &map, Context::Pcb);
        let design = ui.pcb_menus.iter().find(|n| n.label == "Design").unwrap();
        let letter = |n: &Node| n.label.chars().nth(n.accel.expect("a letter")).unwrap().to_ascii_uppercase();
        let s_rows: Vec<_> = design.children.iter().filter(|n| !n.separator && n.accel.is_some_and(|a| n.label.chars().nth(a).is_some_and(|c| c.eq_ignore_ascii_case(&'S')))).map(|n| n.label.as_str()).collect();
        assert_eq!(s_rows, ["Board Shape"]);
        let board = design.children.iter().find(|n| n.label == "Board Shape").unwrap();
        assert_eq!(letter(board), 'S');
        let mut chord = ChordState::default();
        for (label, want, command) in [
            ("Redefine Board Shape", 'R', "pcb.design.board_shape.redefine_board_shape"),
            ("Edit Board Shape", 'E', "pcb.design.board_shape.edit_board_shape"),
            ("Define from Selected Objects", 'D', "pcb.design.board_shape.define_from_selected_objects"),
            ("Define from 3D Body", 'B', "pcb.design.board_shape.define_from_3d_body"),
            ("Move Board Vertices", 'V', "pcb.design.board_shape.move_board_vertices"),
            ("Create Primitives From Board Shape", 'P', "pcb.design.board_shape.create_primitives_from_board_shape"),
            ("Move Board Shape", 'M', "pcb.design.board_shape.move_board_shape"),
            ("Define Split Line", 'L', "pcb.design.board_shape.define_split_line"),
            ("Auto-Position Sheet", 'A', "pcb.design.board_shape.auto_position_sheet"),
        ] {
            let row = board.children.iter().find(|n| n.label == label).unwrap_or_else(|| panic!("{label} is not in Board Shape"));
            assert_eq!(letter(row), want, "{label}");
            assert!(matches!(chord.press(&map, "D".parse().unwrap(), Context::Pcb), Outcome::Pending(_)));
            assert!(matches!(chord.press(&map, "S".parse().unwrap(), Context::Pcb), Outcome::Pending(_)));
            assert_eq!(chord.press(&map, want.to_string().parse().unwrap(), Context::Pcb), Outcome::Command(command.into()), "D,S,{want}");
        }
        for (second, command) in [("R", "pcb.rules"), ("K", "pcb.layer_stack")] {
            assert!(matches!(chord.press(&map, "D".parse().unwrap(), Context::Pcb), Outcome::Pending(_)));
            assert_eq!(chord.press(&map, second.parse().unwrap(), Context::Pcb), Outcome::Command(command.into()), "D,{second}");
        }
    }
}

