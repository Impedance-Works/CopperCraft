//! Auto size: the amplitude and space of tuning bumps that reach the target, inside the clearance
//! rules and the room there is.

use super::{PatternOptions, Style, TuneOptions, Tuned, attempt};
use crate::index::Index;
use coppercraft_drc::net_length;
use coppercraft_geom::Coord;
use coppercraft_model::pcb::{Board, Kind, NetId};
use coppercraft_model::rules::ObjectKind;
use std::collections::BTreeSet;

/// The space between legs in track widths, and the amplitudes to try with it in default ones. The
/// ordinary size is first, lower bumps are for tight places, and the legs come close only when
/// nothing else helps.
const SIZES: [(&[f64], &[f64]); 3] =
    [(&[3.0, 2.0], &[1.0, 1.5, 2.0, 3.0, 0.75, 0.5]), (&[3.0, 2.0], &[4.0, 6.0, 10.0]), (&[1.0], &[1.0, 2.0, 4.0, 10.0, 0.5])];

/// The amplitude of a trombone that takes as many runs as its target needs.
pub(super) const UNBOUNDED: Coord = 1 << 50;

/// The amplitudes and spaces to try for bumps on a track `width` wide, best first. The legs are
/// never closer than `gap`.
pub(super) fn sizes(style: Style, width: Coord, gap: Coord) -> Vec<(Coord, Coord)> {
    let w = width as f64;
    let of = |space: f64, amp: f64| ((amp * style.default_amplitude(w)).round() as Coord, ((space * w).round() as Coord).max(gap));
    let mut out: Vec<(Coord, Coord)> = vec![];
    // A trombone's runs are as many as it takes; only their space is a choice.
    if style == Style::Trombone {
        out.extend([3.0, 2.0, 1.0].map(|s| (UNBOUNDED, ((s * w).round() as Coord).max(gap))));
        out.dedup();
        return out;
    }
    for (spaces, amps) in SIZES {
        for size in spaces.iter().flat_map(|s| amps.iter().map(|a| of(*s, *a))) {
            if !out.contains(&size) {
                out.push(size);
            }
        }
    }
    out
}

/// How far apart the rules keep the copper of `net` on copper layer `layer`.
pub(super) fn gap(board: &Board, ix: &Index, net: NetId, layer: usize) -> Coord {
    let info = ix.world.info(board, ObjectKind::Track, Some(net), Some(layer), None);
    ix.world.clearance(&info, &info)
}

/// [`super::tune_length`] with bumps of the size that reaches the target: the ordinary one when it
/// does. Bumps put on one track by hand ([`TuneOptions::along`]) keep the ordinary size. The error
/// is that of the size that comes nearest.
pub fn tune_fitted(board: &Board, net: NetId, opts: &TuneOptions) -> Result<(Tuned, TuneOptions), String> {
    let form = PatternOptions::from_options(opts);
    tune_fitted_with(board, net, opts, &form)
}

/// [`tune_fitted`], drawing the bumps with `form`: both sides in turn, and mitered corners.
pub fn tune_fitted_with(board: &Board, net: NetId, opts: &TuneOptions, form: &PatternOptions) -> Result<(Tuned, TuneOptions), String> {
    fitted_on(board, &Index::new(board), (net, net_length(board, net)), opts, form)
}

/// [`tune_fitted_with`] over an index of `board` and the net's length, which a caller that tries
/// many runs works out once.
pub(super) fn fitted_on(board: &Board, ix: &Index, (net, length): (NetId, Coord), opts: &TuneOptions, form: &PatternOptions) -> Result<(Tuned, TuneOptions), String> {
    let mut nearest = match attempt(board, ix, (net, length), opts, form, "") {
        Ok(t) => return Ok((t, opts.clone())),
        Err(e) => e,
    };
    // Nothing a size can help with.
    if nearest.have.is_none() {
        return Err(nearest.why);
    }
    let tracks = || board.items.iter().filter(|i| i.net == Some(net)).filter_map(|i| if let Kind::Track { width, layer, .. } = i.kind { Some((width, layer)) } else { None });
    let width = tracks().map(|t| t.0).max().unwrap_or(0);
    let gap = tracks().filter_map(|t| ix.world.layer_pos(t.1)).collect::<BTreeSet<_>>().into_iter().map(|l| gap(board, ix, net, l)).max().unwrap_or(0);
    for (amplitude, space) in sizes(opts.style, width, gap) {
        let opts = TuneOptions { amplitude: Some(amplitude), spacing: Some(space), ..opts.clone() };
        match attempt(board, ix, (net, length), &opts, form, "") {
            Ok(t) => return Ok((t, opts)),
            Err(e) if e.have > nearest.have => nearest = e,
            Err(_) => {}
        }
    }
    Err(nearest.why)
}
