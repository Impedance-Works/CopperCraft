//! Excellon drill files.

use coppercraft_geom::Coord;
use coppercraft_model::pcb::ViaProtection;
use coppercraft_shapes::{Drill, span_name};
use std::fmt::Write;

/// Millimetres with up to six decimals, at least one.
fn mm(nm: Coord) -> String {
    let s = crate::gbr::mm6(nm);
    let t = s.trim_end_matches('0');
    if t.ends_with('.') { format!("{t}0") } else { t.to_string() }
}

/// Now, on this computer's clock and in its time zone: `2026-12-21T03:40:00+09:00`.
pub(crate) fn local_stamp() -> String {
    let ts = jiff::Timestamp::now();
    let off = i64::from(jiff::tz::TimeZone::system().to_offset(ts).seconds());
    let t = ts.as_second() + off;
    let (sign, a) = if off < 0 { ('-', -off) } else { ('+', off) };
    let day = t.rem_euclid(86400);
    format!("{}T{:02}:{:02}:{:02}{sign}{:02}:{:02}", coppercraft_model::frame::date_of(t), day / 3600, day % 3600 / 60, day % 60, a / 3600, a % 3600 / 60)
}

fn file(drills: &[&Drill], function: &str) -> String {
    let mut tools: Vec<(Coord, Option<ViaProtection>)> = drills.iter().map(|d| (d.dia, d.protection)).collect();
    tools.sort_unstable();
    tools.dedup();
    // The local date and time the file was written, with its UTC offset, as KiCad and Altium stamp theirs.
    let date = local_stamp();
    let mut s = format!("M48\n; DRILL file {{CopperCraft}} date {date}\n; FORMAT={{-:-/ absolute / metric / decimal}}\n");
    let _ = writeln!(s, "; #@! TF.FileFunction,{function}");
    // Absolute coordinates are a header setting (gerbonara and CAM tools read G90 there).
    s.push_str("FMAT,2\nMETRIC\nG90\n");
    let (kind, span_kind) = (function.split(',').next().unwrap_or(""), function.rsplit(',').next().unwrap_or(""));
    for (i, (dia, protection)) in tools.iter().enumerate() {
        if let Some(p) = protection {
            // The Gerber format has one VI for both sides and for one.
            let code = if matches!(p, ViaProtection::VIa | ViaProtection::VIb) { "VI" } else { p.code() };
            let _ = writeln!(s, "; #@! TA.AperFunction,{kind},{span_kind},ViaDrill,{code}");
        }
        let _ = writeln!(s, "T{}C{}", i + 1, mm(*dia));
        if protection.is_some() {
            s.push_str("; #@! TD.AperFunction\n");
        }
    }
    s.push_str("%\nG05\n");
    for (i, (dia, protection)) in tools.iter().enumerate() {
        let _ = writeln!(s, "T{}", i + 1);
        for d in drills.iter().filter(|d| d.dia == *dia && d.protection == *protection) {
            match d.slot {
                None => {
                    let _ = writeln!(s, "X{}Y{}", mm(d.at.x), mm(d.at.y));
                }
                Some((a, b)) => {
                    // Routed form, as KiCad writes it: move, tool down, cut to the end, tool up, back to drilling.
                    let _ = writeln!(s, "G00X{}Y{}\nM15\nG01X{}Y{}\nM16\nG05", mm(a.x), mm(a.y), mm(b.x), mm(b.y));
                }
            }
        }
    }
    s.push_str("M30\n");
    s
}

/// The drill files as (name suffix, file function, text): through plated holes (PTH), non-plated
/// holes (NPTH), then one for each blind or buried span, which must not be drilled right through.
pub fn files(drills: &[Drill], copper: usize) -> Vec<(String, String, String)> {
    let n_cu = copper.max(2);
    let of = |plated: bool, span: Option<(u8, u8)>| -> Vec<&Drill> { drills.iter().filter(|d| d.plated == plated && d.span == span).collect() };
    let mut out = vec![("PTH".to_string(), format!("Plated,1,{n_cu},PTH"), of(true, None)), ("NPTH".to_string(), format!("NonPlated,1,{n_cu},NPTH"), of(false, None))];
    let mut spans: Vec<(u8, u8)> = drills.iter().filter_map(|d| d.span).collect();
    spans.sort_unstable();
    spans.dedup();
    for (a, b) in spans {
        let kind = if a == 0 || usize::from(b) + 1 == n_cu { "Blind" } else { "Buried" };
        out.push((span_name((a, b)), format!("Plated,{},{},{kind}", a + 1, b + 1), of(true, Some((a, b)))));
    }
    out.into_iter().map(|(suffix, function, holes)| (suffix, function.clone(), file(&holes, &function))).collect()
}
