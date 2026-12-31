//! PcbLib: a footprint library. Each footprint is a storage `/<name>/` whose `Data` stream holds
//! the footprint name and then its primitives of every kind mixed together (the same records as
//! a PcbDoc's Tracks6, Pads6, ... streams); `Parameters` holds PATTERN and DESCRIPTION. 3D models
//! are shared under `/Library/Models/`.
//!
//! [`PcbLib::footprints`] turns each footprint into a small [`PcbDoc`] with one component at the
//! origin that owns every primitive, so the PcbDoc readers (and importers) work on it unchanged.

use super::props::PropRecord;
use super::record::{Record, Records, rd_u32};
use super::{Arc, Body, Fill, Pad, PcbDoc, Prim, Primitive, Region, Text, Track, Via, prim::kind};
use crate::ole::{Compound, Stream};
use std::path::Path;

/// One footprint of a library, as a one-component board.
#[derive(Debug, Clone)]
pub struct LibFootprint {
    pub doc: PcbDoc,
}

pub struct PcbLib {
    pub compound: Compound,
}

fn props(bytes: &[u8]) -> Option<PropRecord> {
    Records::<PropRecord>::decode(bytes).items.into_iter().next()
}

/// The record's bytes with its owner set to component 0.
fn own<T: Record + Primitive>(raw: &[u8]) -> Vec<u8> {
    let mut t = T::from_raw(raw.to_vec());
    t.set_component(Some(0));
    t.raw().to_vec()
}

fn stream(path: &str, data: Vec<u8>) -> Stream {
    Stream { path: path.into(), data }
}

/// `|ENCODEDTEXTn=72,105|` lists (a footprint's `WideStrings`) as WideStrings6 records.
fn wide_strings(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let Some(p) = props(bytes) else { return out };
    for (k, v) in p.pairs() {
        let Some(i) = k.strip_prefix("ENCODEDTEXT").and_then(|n| n.parse::<u32>().ok()) else { continue };
        let mut text: Vec<u8> = v.split(',').filter_map(|c| c.trim().parse::<u16>().ok()).flat_map(u16::to_le_bytes).collect();
        text.extend([0, 0]);
        out.extend(i.to_le_bytes());
        out.extend((text.len() as u32).to_le_bytes());
        out.extend(text);
    }
    out
}

impl PcbLib {
    pub fn read(path: &Path) -> crate::Result<PcbLib> {
        Ok(PcbLib { compound: Compound::read(path)? })
    }

    pub fn from_compound(compound: Compound) -> PcbLib {
        PcbLib { compound }
    }

    pub fn footprints(&self) -> Vec<LibFootprint> {
        let c = &self.compound;
        let models: Vec<Stream> = c.streams.iter().filter_map(|s| s.path.strip_prefix("/Library/Models/").map(|rest| stream(&format!("/Models/{rest}"), s.data.clone()))).collect();
        let mut out = vec![];
        for s in &c.streams {
            let Some(storage) = s.path.strip_prefix('/').and_then(|p| p.strip_suffix("/Data")).filter(|p| !p.contains('/') && *p != "Library") else { continue };
            // A length-prefixed block holding the name as a Pascal string, then the primitives.
            let d = &s.data;
            let head = rd_u32(d, 0) as usize;
            if d.len() < 4 + head {
                continue;
            }
            let short = d.get(4).map(|&n| String::from_utf8_lossy(d.get(5..5 + n as usize).unwrap_or_default()).into_owned()).unwrap_or_default();
            // Every footprint has Parameters; Library and FileVersionInfo do not.
            let Some(params) = c.stream(&format!("/{storage}/Parameters")).and_then(props) else { continue };
            let name = params.get("PATTERN").filter(|n| !n.is_empty()).unwrap_or(short);
            let description = params.get("DESCRIPTION").unwrap_or_default();
            // Sort the primitives into per-kind streams, each owned by component 0.
            let mut by_kind: Vec<(&str, Vec<u8>)> = ["Arcs6", "Pads6", "Vias6", "Tracks6", "Texts6", "Fills6", "Regions6", "ComponentBodies6"].iter().map(|n| (*n, vec![])).collect();
            for p in Records::<Prim>::decode(&d[4 + head..]).items {
                let r = p.raw();
                let (slot, raw) = match p.kind() {
                    kind::ARC => (0, own::<Arc>(r)),
                    kind::PAD => (1, own::<Pad>(r)),
                    kind::VIA => (2, own::<Via>(r)),
                    kind::TRACK => (3, own::<Track>(r)),
                    kind::TEXT => (4, own::<Text>(r)),
                    kind::FILL => (5, own::<Fill>(r)),
                    kind::REGION => (6, own::<Region>(r)),
                    kind::BODY => (7, own::<Body>(r)),
                    _ => continue,
                };
                by_kind[slot].1.extend(raw);
            }
            let comp = format!("|PATTERN={name}|X=0mil|Y=0mil|ROTATION=0|LAYER=TOP|NAMEON=TRUE|COMMENTON=TRUE|SOURCEDESIGNATOR=.Designator|FOOTPRINTDESCRIPTION={description}|\0");
            let mut comp_bytes = (comp.len() as u32).to_le_bytes().to_vec();
            comp_bytes.extend(comp.as_bytes());
            let mut streams = vec![stream("/Components6/Data", comp_bytes)];
            streams.extend(by_kind.into_iter().map(|(n, b)| stream(&format!("/{n}/Data"), b)));
            if let Some(w) = c.stream(&format!("/{storage}/WideStrings")) {
                streams.push(stream("/WideStrings6/Data", wide_strings(w)));
            }
            streams.extend(models.iter().cloned());
            out.push(LibFootprint { doc: PcbDoc::from_compound(Compound { storages: vec![], streams }) });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_footprint_becomes_a_one_component_board() {
        // One track (type 4, one 45 byte subrecord) with component 0xFFFF.
        let mut track = vec![4u8];
        track.extend(45u32.to_le_bytes());
        let mut main = vec![0u8; 45];
        main[0] = 1; // top layer
        main[7..9].copy_from_slice(&0xFFFFu16.to_le_bytes());
        track.extend(main);
        let mut data = 6u32.to_le_bytes().to_vec();
        data.extend([5]);
        data.extend(b"MH_M3");
        data.extend(&track);
        let params = "|PATTERN=MH_M3 long|DESCRIPTION=Hole|\0";
        let mut pbytes = (params.len() as u32).to_le_bytes().to_vec();
        pbytes.extend(params.as_bytes());
        let lib = PcbLib::from_compound(Compound { storages: vec![], streams: vec![stream("/MH_M3/Data", data), stream("/MH_M3/Parameters", pbytes), stream("/Library/Data", vec![])] });
        let fps = lib.footprints();
        assert_eq!(fps.len(), 1);
        let doc = &fps[0].doc;
        assert_eq!(doc.components().len(), 1);
        assert_eq!((doc.components()[0].get("PATTERN").as_deref(), doc.components()[0].get("FOOTPRINTDESCRIPTION").as_deref()), (Some("MH_M3 long"), Some("Hole")));
        assert_eq!(doc.tracks().len(), 1);
        assert_eq!(doc.tracks()[0].component(), Some(0));
    }
}
