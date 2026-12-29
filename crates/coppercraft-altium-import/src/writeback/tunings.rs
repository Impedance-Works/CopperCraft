//! Altium's records of length tuning patterns whose settings or copper were changed here. Settings
//! that are only metadata are written into the pattern's record. Patterns whose copper or drawing
//! changed are not written as records yet, so theirs go and their tracks are plain ones there: a
//! record left behind would draw its old copper again when somebody touches the pattern in Altium.

use super::*;
use crate::tuning::{STREAM, lanes_of, union_of};
use coppercraft_model::Id;
use coppercraft_model::geom::Coord;
use coppercraft_model::tuning::{Straight, TargetFrom, Tuning, TuningCorners, TuningSettings, TuningSize, TuningStyle};
use coppercraft_altium::pcb::{nm_to_units, units_to_nm};

type Items<'a> = BTreeMap<(String, u32), (&'a Item, Option<Placement>)>;
type Shape<'a> = Vec<(&'a [Straight], Vec<Option<(&'a str, u32)>>)>;
type Look<'a> = (&'a TuningSettings, Shape<'a>);

/// The copper a pattern's lanes stand for, whatever ids its tracks have.
fn shape<'a>(t: &'a Tuning, origins: &BTreeMap<Id, (&'a str, u32)>) -> Shape<'a> {
    t.lanes.iter().map(|l| (&l.base[..], l.members.iter().map(|m| origins.get(m).copied()).collect())).collect()
}

/// What a pattern is, whatever ids its tracks have.
fn look<'a>(t: &'a Tuning, origins: &BTreeMap<Id, (&'a str, u32)>) -> Look<'a> {
    (&t.settings, shape(t, origins))
}

fn origins<'a>(b: &'a Board) -> BTreeMap<Id, (&'a str, u32)> {
    b.items.iter().filter_map(|i| Some((i.id, i.origin.as_ref().map(|o| (o.stream.as_str(), o.index))?))).collect()
}

fn looks(b: &Board) -> Vec<(&Tuning, Look<'_>)> {
    let origins = origins(b);
    b.tunings.iter().map(|t| (t, look(t, &origins))).collect()
}

/// Whether only the settings an Altium record holds as metadata differ: its copper and drawing
/// stay as the record has them.
fn metadata_only(was: &TuningSettings, now: &TuningSettings) -> bool {
    let drawn = |s: &TuningSettings| (s.style, s.corners, s.size, s.amplitude, s.space, s.miter, s.single_side, s.clip);
    drawn(was) == drawn(now) && (was.target, was.target_from, was.tolerance, was.amplitude_step, was.space_step) != (now.target, now.target_from, now.tolerance, now.amplitude_step, now.space_step)
}

/// Whether every member of `t` is the same copper the file's track or arc records hold.
fn members_same<'a>(t: &Tuning, origins: &BTreeMap<Id, (&'a str, u32)>, (cur, old): (&Items, &Items)) -> bool {
    t.lanes.iter().flat_map(|l| l.members.iter()).all(|id| {
        let Some((stream, index)) = origins.get(id) else { return false };
        match (cur.get(&(stream.to_string(), *index)), old.get(&(stream.to_string(), *index))) {
            (Some((a, pa)), Some((b, pb))) => as_written(&a.kind) == as_written(&b.kind) && a.net == b.net && pa == pb,
            _ => false,
        }
    })
}

/// Take the changed patterns off `doc`, while its tracks and arcs are where the import found them.
/// `cur` and `old` are the board's and the original's items by record.
pub(super) fn drop_changed(board: &Board, reference: &Board, doc: &mut PcbDoc, (cur, old): (&Items, &Items), file: &str, report: &mut Report) {
    let unions: BTreeSet<u32> = doc.smart_unions().iter().filter(|r| lanes_of(r) > 0).filter_map(union_of).collect();
    if unions.is_empty() {
        return;
    }
    let mut stale = BTreeSet::new();
    let tracks = doc.tracks().iter().enumerate().map(|(i, t)| ("Tracks6", i, t.union_index()));
    let arcs = doc.arcs().iter().enumerate().map(|(i, t)| ("Arcs6", i, t.union_index()));
    for (stream, i, union) in tracks.chain(arcs).filter(|t| unions.contains(&t.2)) {
        let key = (stream.to_string(), i as u32);
        let same = match (cur.get(&key), old.get(&key)) {
            (Some((a, pa)), Some((b, pb))) => as_written(&a.kind) == as_written(&b.kind) && a.net == b.net && pa == pb,
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            stale.insert(union);
        }
    }
    // Settings that an Altium record holds as metadata change the record in place when the copper,
    // lanes, bases and origin are all the import's. The same copper with other settings, or made
    // plain tracks, falls back to dropping its record. An older import read no patterns.
    let mut updated = BTreeSet::new();
    if board.imported >= crate::TUNING_REV {
        let (cur_origins, old_origins) = (origins(board), origins(reference));
        let mut changes: Vec<(usize, PropRecord)> = vec![];
        for t in &board.tunings {
            let Some(o) = t.origin.as_ref().filter(|o| o.file == file && o.stream == STREAM) else { continue };
            if board.tunings.iter().filter(|x| x.origin.as_ref().is_some_and(|x| x.file == o.file && x.stream == o.stream && x.index == o.index)).count() != 1 {
                continue;
            }
            let Ok(index) = usize::try_from(o.index) else { continue };
            let Some(rec) = doc.smart_unions().get(index).filter(|r| lanes_of(r) > 0) else { continue };
            if union_of(rec).is_none_or(|u| stale.contains(&u)) {
                continue;
            }
            let mut refs = reference.tunings.iter().filter(|r| r.origin.as_ref().is_some_and(|x| x.file == o.file && x.stream == o.stream && x.index == o.index));
            let Some(was) = refs.next() else { continue };
            if refs.next().is_some() || shape(t, &cur_origins) != shape(was, &old_origins) || !metadata_only(&was.settings, &t.settings) || !members_same(t, &cur_origins, (cur, old)) {
                continue;
            }
            let mut out = rec.clone();
            if put_settings(&mut out, &t.settings).is_err() || crate::tuning::settings(&out).as_ref() != Ok(&t.settings) || out == *rec {
                continue;
            }
            changes.push((index, out));
            updated.insert((o.file.clone(), o.stream.clone(), o.index));
        }
        for (index, out) in changes {
            doc.smart_unions_mut()[index] = out;
            *report.changed.entry(STREAM.into()).or_default() += 1;
        }
        let ours = looks(board);
        let gone = looks(reference).into_iter().filter(|(t, l)| {
            let kept = t.origin.as_ref().is_some_and(|o| updated.contains(&(o.file.clone(), o.stream.clone(), o.index)));
            !kept && !ours.iter().any(|(_, o)| o == l)
        });
        stale.extend(gone.filter_map(|(t, _)| union_of(doc.smart_unions().get(t.origin.as_ref()?.index as usize)?)));
    }
    if stale.is_empty() {
        return;
    }
    let is_stale = |r: &PropRecord| lanes_of(r) > 0 && union_of(r).is_some_and(|u| stale.contains(&u));
    let nets: BTreeSet<String> = doc.smart_unions().iter().filter(|r| is_stale(r)).filter_map(|r| r.get("NETNAME").or_else(|| r.get("TUNEDOBJECT"))).collect();
    let before = doc.smart_unions().len();
    doc.smart_unions_mut().retain(|r| !is_stale(r));
    *report.deleted.entry(STREAM.into()).or_default() += before - doc.smart_unions().len();
    if !doc.union_names().is_empty() && let Some(names) = doc.union_names_mut() {
        names.retain(|n| !stale.contains(&n.0));
    }
    doc.tracks_mut().iter_mut().filter(|t| t.union().is_some_and(|u| stale.contains(&u))).for_each(|t| _ = t.set_union_index(0));
    doc.arcs_mut().iter_mut().filter(|t| t.union().is_some_and(|u| stale.contains(&u))).for_each(|t| _ = t.set_union_index(0));
    let names: Vec<&str> = nets.iter().map(String::as_str).take(8).collect();
    let more = if nets.len() > 8 { format!(" and {} more", nets.len() - 8) } else { String::new() };
    report.warnings.push(format!("{file}: the length tuning patterns changed here are plain tracks in the Altium file, on {}{more}: the copper is the same as here, but Altium cannot change its bumps as a pattern", names.join(", ")));
}

/// Altium's default tolerance (500 mil), which [`crate::tuning::settings`] reads as `0`.
const DEFAULT_TOLERANCE: Coord = 12_700_000;

/// Write `s`'s settings into an existing tuning record, leaving every other field alone. Returns
/// what is wrong when Altium has no exact form for a value.
fn put_settings(r: &mut PropRecord, s: &TuningSettings) -> Result<(), String> {
    if s.size != TuningSize::Manual {
        return Err("its size is automatic, which an Altium tuning record does not hold".into());
    }
    let corners = match s.corners {
        TuningCorners::MiteredLines => "0",
        TuningCorners::MiteredArcs => "1",
        TuningCorners::Rounded => "2",
        TuningCorners::Square => return Err("its corners are square, which an Altium tuning record does not hold".into()),
    };
    let style = match s.style {
        TuningStyle::Accordion => "0",
        TuningStyle::Trombone => "1",
        TuningStyle::Sawtooth => "2",
    };
    let target_from = match s.target_from {
        TargetFrom::Manual => "0",
        TargetFrom::Net => "1",
        TargetFrom::Rules => "2",
    };
    let length = |v: Coord, name: &str| -> Result<String, String> {
        let u = nm_to_units(v);
        (units_to_nm(u) == v).then(|| fmt_mil(u)).ok_or_else(|| format!("its {name} ({v} nm) is not a length an Altium tuning record can hold"))
    };
    let positive = |v: Coord, name: &str| -> Result<String, String> {
        if v <= 0 {
            return Err(format!("its {name} ({v} nm) is not above 0"));
        }
        length(v, name)
    };
    let amplitude = positive(s.amplitude, "amplitude")?;
    let space = positive(s.space, "gap")?;
    let amplitude_step = positive(s.amplitude_step, "amplitude step")?;
    let space_step = positive(s.space_step, "gap step")?;
    let tolerance = if s.tolerance == 0 {
        fmt_mil(nm_to_units(DEFAULT_TOLERANCE))
    } else {
        if s.tolerance == DEFAULT_TOLERANCE {
            return Err(format!("its tolerance ({DEFAULT_TOLERANCE} nm) is Altium's default, which reads back as 0"));
        }
        length(s.tolerance, "tolerance")?
    };
    let miter = if !s.miter.is_finite() {
        return Err(format!("its corner size ({}) is not a finite number", s.miter));
    } else {
        let ratio = s.miter / 100.0;
        let like = r.get("MITTERRADIUSRATIO").unwrap_or_default();
        let text = if like.contains(['E', 'e']) { fmt_float(ratio, &like) } else { ratio.to_string() };
        let read = text.trim().parse::<f64>().ok().map(|v| (v * 1e8).round() / 1e6);
        if ratio.is_finite() && read == Some(s.miter) {
            text
        } else {
            return Err(format!("its corner size ({}%) cannot be written to an Altium tuning record", s.miter));
        }
    };
    let target = match s.target {
        Some(v) => {
            if v <= 0 {
                return Err(format!("its target length ({v} nm) is not above 0"));
            }
            let u = nm_to_units(v);
            if units_to_nm(u) != v {
                return Err(format!("its target length ({v} nm) is not a length an Altium tuning record can hold"));
            }
            u.to_string()
        }
        None => "0".into(),
    };
    let mut out = r.clone();
    out.set("MODE", style);
    out.set("STYLE", corners);
    out.set("AMPLITUDE", &amplitude);
    out.set("GAP", &space);
    out.set("MITTERRADIUSRATIO", &miter);
    set_bool(&mut out, "SINGLESIDE", s.single_side);
    set_bool(&mut out, "CLIPTOTARGETLENGTH", s.clip);
    out.set("TARGETLENGTH", &target);
    out.set("TARGETLENGTHMODE", target_from);
    out.set("TOLERANCE", &tolerance);
    out.set("AMPLITUDEINCREMENT", &amplitude_step);
    out.set("GAPINCREMENT", &space_step);
    if crate::tuning::settings(&out).as_ref() != Ok(s) {
        return Err("these settings cannot be written to an Altium tuning record without losing a value".into());
    }
    *r = out;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_altium::pcb::Record;

    const SETTING_KEYS: [&str; 12] = ["MODE", "STYLE", "AMPLITUDE", "GAP", "MITTERRADIUSRATIO", "SINGLESIDE", "CLIPTOTARGETLENGTH", "TARGETLENGTH", "TARGETLENGTHMODE", "TOLERANCE", "AMPLITUDEINCREMENT", "GAPINCREMENT"];

    fn record(pair: bool) -> PropRecord {
        let pairs: Vec<(&str, &str)> = if pair {
            vec![
                ("UNIONTYPE", "8"),
                ("UNIONINDEX", "7"),
                ("TUNEDOBJECT", "SIG_A"),
                ("TUNEDOBJECTDIFFPAIR", "SIG_B"),
                ("LINE0", "1"),
                ("LINEOTHER0", "2"),
                ("MODE", "0"),
                ("STYLE", "2"),
                ("AMPLITUDE", "2mil"),
                ("GAP", "1mil"),
                ("MITTERRADIUSRATIO", "0.5"),
                ("SINGLESIDE", "TRUE"),
                ("CLIPTOTARGETLENGTH", "FALSE"),
                ("TARGETLENGTH", "200"),
                ("TARGETLENGTHMODE", "1"),
                ("TOLERANCE", "500mil"),
                ("AMPLITUDEINCREMENT", "1mil"),
                ("GAPINCREMENT", "2mil"),
                ("LOCKED", "TRUE"),
            ]
        } else {
            vec![
                ("UNIONTYPE", "4"),
                ("UNIONINDEX", "9"),
                ("TUNEDOBJECT", "SIG"),
                ("LINE0", "1"),
                ("MODE", "1"),
                ("STYLE", "1"),
                ("AMPLITUDE", "3mil"),
                ("GAP", "1.5mil"),
                ("MITTERRADIUSRATIO", " 5.00000000000000E-0001"),
                ("SINGLESIDE", "False"),
                ("CLIPTOTARGETLENGTH", "TRUE"),
                ("TARGETLENGTH", "400"),
                ("TARGETLENGTHMODE", "2"),
                ("TOLERANCE", "7mil"),
                ("AMPLITUDEINCREMENT", "2mil"),
                ("GAPINCREMENT", "3mil"),
                ("KEEP", "me"),
            ]
        };
        PropRecord::from_pairs(&pairs)
    }

    fn round_trip(pair: bool, change: impl FnOnce(&mut TuningSettings)) {
        let mut r = record(pair);
        let before = r.pairs();
        let mut want = crate::tuning::settings(&r).unwrap();
        change(&mut want);
        put_settings(&mut r, &want).unwrap();
        assert_eq!(crate::tuning::settings(&r).unwrap(), want);
        let after = r.pairs();
        let unrelated = |pairs: &[(String, String)]| pairs.iter().filter(|(k, _)| !SETTING_KEYS.contains(&k.as_str())).cloned().collect::<Vec<_>>();
        assert_eq!(unrelated(&after), unrelated(&before));
    }

    #[test]
    fn settings_round_trip_changed_amplitude_spacing_and_style() {
        for pair in [false, true] {
            round_trip(pair, |s| {
                s.style = TuningStyle::Sawtooth;
                s.amplitude = 4_064_000;
                s.space = 1_524_000;
            });
            round_trip(pair, |s| {
                s.style = TuningStyle::Trombone;
                s.corners = TuningCorners::Rounded;
                s.amplitude_step = 762_000;
                s.space_step = 1_016_000;
            });
        }
    }

    #[test]
    fn settings_round_trip_pair_and_single_records_preserving_unrelated_fields() {
        for pair in [false, true] {
            round_trip(pair, |s| {
                s.corners = TuningCorners::MiteredArcs;
                s.single_side = !s.single_side;
                s.clip = !s.clip;
                s.target = Some(1_016_000);
                s.target_from = TargetFrom::Rules;
                s.tolerance = 254_000;
            });
            round_trip(pair, |s| {
                s.corners = TuningCorners::MiteredLines;
                s.target = None;
                s.target_from = TargetFrom::Manual;
                s.tolerance = 0;
                s.miter = 0.0;
            });
        }
    }

    #[test]
    fn settings_reject_unrepresentable_values_and_change_nothing() {
        let mut base = record(true);
        base.set("GAPINCREMENT", "3mil");
        let bad: Vec<Box<dyn Fn(&mut TuningSettings)>> = vec![
            Box::new(|s| s.size = TuningSize::Auto),
            Box::new(|s| s.corners = TuningCorners::Square),
            Box::new(|s| s.amplitude = 1),
            Box::new(|s| s.space = 0),
            Box::new(|s| s.amplitude_step = 0),
            Box::new(|s| s.space_step = -25_400),
            Box::new(|s| s.tolerance = DEFAULT_TOLERANCE),
            Box::new(|s| s.miter = 1.234_567_8),
            Box::new(|s| s.target = Some(1)),
            Box::new(|s| s.target = Some(0)),
            Box::new(|s| s.miter = f64::NAN),
        ];
        for change in bad {
            let mut r = base.clone();
            let before = r.raw().to_vec();
            let mut want = crate::tuning::settings(&r).unwrap();
            change(&mut want);
            assert!(put_settings(&mut r, &want).is_err(), "{want:?}");
            assert_eq!(r.raw(), before);
        }
        base.set("GAPINCREMENT", "2mil");
        let before = base.raw().to_vec();
        let mut want = crate::tuning::settings(&base).unwrap();
        want.amplitude_step = 1;
        assert!(put_settings(&mut base, &want).is_err());
        assert_eq!(base.raw(), before);
    }
}
