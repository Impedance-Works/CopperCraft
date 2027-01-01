//! What the parts of a repeated sheet are called on the board: R1.2, or as the project's Altium
//! Designator Format says (`$Component$ChannelAlpha` gives R1B).

use crate::channels::{Instance, symbol_name};
use coppercraft_model::sch::Kind;
use coppercraft_model::{Project, param};

/// The project parameter for Altium's Designator Format, under the name the .PrjPcb has for it.
pub const FORMAT_PARAM: &str = "ChannelDesignatorFormatString";
/// The format Altium gives a new project. Its documents do not say what a room is called, so
/// channels keep CopperCraft's own names under it.
pub const DEFAULT_FORMAT: &str = "$Component_$RoomName";

/// The one repeated sheet symbol above a sheet, for a project whose format can be followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel {
    pub number: i64,
    /// The sheet symbol's designator, without `Repeat(...)`.
    pub symbol: String,
    pub format: String,
}

/// The keywords that can be followed. A longer one comes before one it starts with.
const KEYWORDS: [&str; 6] = ["$ComponentPrefix", "$ComponentIndex", "$Component", "$ChannelPrefix", "$ChannelIndex", "$ChannelAlpha"];

/// The keywords and plain text of `format`, or `None` for a keyword that is not one of ours.
fn pieces(format: &str) -> Option<Vec<&str>> {
    let (mut rest, mut out) = (format, vec![]);
    while !rest.is_empty() {
        let len = if rest.starts_with('$') { KEYWORDS.iter().find(|k| rest.starts_with(**k))?.len() } else { rest.find('$').unwrap_or(rest.len()) };
        let (piece, after) = rest.split_at(len);
        out.push(piece);
        rest = after;
    }
    Some(out)
}

/// The project's Designator Format, if channels can be named by it: it must tell the parts and
/// the channels apart, with no two numbers side by side (part 1 of channel 12 is not part 11 of 2).
pub(crate) fn usable_format(project: &Project) -> Option<&str> {
    let format = param(&project.params, FORMAT_PARAM)?.trim();
    let pieces = pieces(format)?;
    let has = |k: &str| pieces.contains(&k);
    let part = has("$Component") || has("$ComponentPrefix") && has("$ComponentIndex");
    let number = |k: &str| ["$Component", "$ComponentIndex", "$ChannelIndex"].contains(&k);
    let clear = !pieces.windows(2).any(|w| number(w[0]) && ["$ComponentIndex", "$ChannelIndex"].contains(&w[1]));
    (part && clear && (has("$ChannelIndex") || has("$ChannelAlpha"))).then_some(format)
}

impl Channel {
    /// The name of the part drawn as `designator`, or `None` when the format has none for it:
    /// channel 27 has no letter, and a part called TP has no number.
    fn name(&self, designator: &str) -> Option<String> {
        let digits = designator.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (prefix, index) = designator.split_at(digits);
        pieces(&self.format)?.into_iter().map(|p| Some(match p {
            "$Component" => designator.to_string(),
            "$ComponentPrefix" | "$ComponentIndex" if prefix.is_empty() || index.is_empty() => return None,
            "$ComponentPrefix" => prefix.to_string(),
            "$ComponentIndex" => index.to_string(),
            "$ChannelPrefix" => self.symbol.clone(),
            "$ChannelIndex" => self.number.to_string(),
            "$ChannelAlpha" => char::from(b'A' + u8::try_from(self.number - 1).ok().filter(|n| *n < 26)?).to_string(),
            text => text.to_string(),
        })).collect()
    }
}

impl Instance {
    /// What the part drawn as `designator` is called on this sheet. Unnumbered parts stay as they are.
    pub fn name(&self, designator: &str) -> String {
        if let Some(own) = self.names.get(designator) {
            return own.clone();
        }
        if self.suffix.is_empty() || designator.is_empty() || designator.ends_with('?') {
            return designator.to_string();
        }
        self.channel.as_ref().and_then(|c| c.name(designator)).unwrap_or_else(|| format!("{designator}{}", self.suffix))
    }
}

impl Instance {
    /// What Altium can call the net `name` in this channel when the project's format puts the
    /// channel right after a part's designator: `CLKB_P` beside R1B.
    pub(crate) fn altium_net_name(&self, name: &str) -> Option<String> {
        let channel = self.channel.as_ref().filter(|c| pieces(&c.format).is_some_and(|p| p.contains(&"$Component")))?;
        let (base, side) = crate::channels::split_side(name);
        Some(format!("{}{side}", channel.name(base)?))
    }
}

/// `R1` for `R1.2` and for the nested `R1.2.1`.
fn without_numbers(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((d, n)) if !d.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => without_numbers(d),
        _ => name,
    }
}

/// Whether `name` is what the part drawn as `designator` is called in some channel, there now or
/// not: R1.2, or R1B where the project's format says so.
pub fn is_channel_name(project: &Project, designator: &str, name: &str) -> bool {
    if without_numbers(name) == designator {
        return true;
    }
    let Some(format) = usable_format(project) else { return false };
    let written = name.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok());
    let numbers: Vec<i64> = (1..=26).chain(written).collect();
    let symbols = project.sheets.iter().flat_map(|s| &s.items).filter_map(|i| if let Kind::SheetSymbol(s) = &i.kind { Some(symbol_name(&s.name)) } else { None });
    symbols.chain([""]).any(|s| numbers.iter().any(|&number| Channel { number, symbol: s.into(), format: format.into() }.name(designator).as_deref() == Some(name)))
}

/// A channel part's name without the channel: `R1` for `R1.2`, and for R1B where the project's
/// format says so.
pub fn without_channel<'a>(project: &Project, name: &'a str) -> &'a str {
    let plain = without_numbers(name);
    if plain != name || usable_format(project).is_none() {
        return plain;
    }
    let ends = name.char_indices().map(|(k, _)| k).rev().filter(|&k| name[..k].ends_with(|c: char| c.is_ascii_digit()));
    ends.map(|k| &name[..k]).find(|d| is_channel_name(project, d, name)).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coppercraft_model::Param;

    fn project(format: &str) -> Project {
        let mut p = Project::new("t");
        p.params.push(Param { name: FORMAT_PARAM.into(), value: format.into() });
        p
    }

    fn name(format: &str, designator: &str, number: i64) -> Option<String> {
        let p = project(format);
        Channel { number, symbol: "CH".into(), format: usable_format(&p)?.into() }.name(designator)
    }

    #[test]
    fn altiums_formats_name_parts() {
        for (format, want) in [
            ("$Component$ChannelAlpha", "R12B"),
            ("$Component_$ChannelPrefix$ChannelAlpha", "R12_CHB"),
            ("$Component_$ChannelIndex", "R12_2"),
            ("$Component_$ChannelPrefix$ChannelIndex", "R12_CH2"),
            ("$ComponentPrefix_$ChannelIndex_$ComponentIndex", "R_2_12"),
        ] {
            assert_eq!(name(format, "R12", 2).as_deref(), Some(want), "{format}");
        }
    }

    #[test]
    fn a_format_that_cannot_be_followed_names_nothing() {
        for format in [DEFAULT_FORMAT, "$RoomName_$Component", "$ComponentPrefix_$RoomName_$ComponentIndex", "$Component", "$ChannelIndex", "$Component$ChannelIndex", "$ChannelIndex$ComponentIndex$ComponentPrefix", "$Else$Component$ChannelAlpha", ""] {
            assert_eq!(usable_format(&project(format)), None, "{format}");
        }
        assert_eq!((name("$Component$ChannelAlpha", "R1", 26).as_deref(), name("$Component$ChannelAlpha", "R1", 27), name("$Component$ChannelAlpha", "R1", 0)), (Some("R1Z"), None, None));
        assert_eq!(name("$ComponentPrefix_$ChannelIndex_$ComponentIndex", "TP", 1), None);
    }

    #[test]
    fn a_channel_name_leads_back_to_the_drawn_part() {
        let p = project("$Component$ChannelAlpha");
        assert!(is_channel_name(&p, "R1", "R1C") && is_channel_name(&p, "R1", "R1.3") && !is_channel_name(&p, "R1", "R12") && !is_channel_name(&p, "R1", "R1CC"));
        assert_eq!(["R1C", "R1.2.1", "R12", "U1AB"].map(|n| without_channel(&p, n)), ["R1", "R1", "R12", "U1AB"]);
        let p = Project::new("t");
        assert_eq!(["R1C", "R1.2"].map(|n| without_channel(&p, n)), ["R1C", "R1"]);
        let p = project("$ComponentPrefix_$ChannelIndex_$ComponentIndex");
        assert!(is_channel_name(&p, "R12", "R_40_12") && !is_channel_name(&p, "R1", "R_40_12"));
    }
}
