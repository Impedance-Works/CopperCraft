//! One row of the `pcb.tuning.suggest` report and how it is read and worded.

use super::tune_tool::Mode;
use coppercraft_model::geom::{Coord, Point, pt};
use coppercraft_model::pcb::NetId;
use serde_json::Value;

/// Which `pcb.tuning.suggest` report a tuning tool reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum ReportMode {
    /// Pairs and single nets in MatchedLengths groups, for length and pair tuning.
    #[default]
    Inter,
    /// Within-pair skew sites, for Interactive Skew Tuning.
    Intra,
}

impl ReportMode {
    pub(super) fn of(tool: Mode) -> Self {
        if tool == Mode::Skew { ReportMode::Intra } else { ReportMode::Inter }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            ReportMode::Inter => "inter",
            ReportMode::Intra => "intra",
        }
    }
}

/// What kind of suggestion a report row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SuggestionKind {
    Net,
    Pair,
    Intra,
}

impl SuggestionKind {
    pub(super) fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "net" => Some(SuggestionKind::Net),
            "pair" => Some(SuggestionKind::Pair),
            "intra" => Some(SuggestionKind::Intra),
            _ => None,
        }
    }
}

/// One row of the `pcb.tuning.suggest` report, keeping only the JSON contract fields the preview
/// and the next workers need.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TuneSuggestion {
    pub kind: SuggestionKind,
    pub rule: Option<String>,
    pub pair: Option<String>,
    pub net: String,
    pub net_id: NetId,
    pub partner: Option<String>,
    pub partner_id: Option<NetId>,
    pub target: Option<Coord>,
    pub amount: Option<Coord>,
    pub position: Option<Point>,
    pub layer: Option<String>,
    pub track: Option<u64>,
    pub range: Option<(Point, Point)>,
    pub room: Option<Coord>,
    pub distance: Option<Coord>,
    pub fallback_distance: Option<Coord>,
    pub fallback: bool,
    pub no_room_reason: Option<String>,
    pub reason: Option<String>,
}

impl TuneSuggestion {
    pub(super) fn parse(v: &Value) -> Option<Self> {
        let kind = SuggestionKind::parse(v["kind"].as_str()?)?;
        let net = v["net"].as_str()?.to_string();
        let net_id = NetId(u32::try_from(v["net_id"].as_u64()?).ok()?);
        let string = |key: &str| v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
        let number = |key: &str| v.get(key).and_then(Value::as_i64);
        let id = |key: &str| v.get(key).and_then(Value::as_u64);
        let partner_id = id("partner_id").and_then(|n| u32::try_from(n).ok()).map(NetId);
        let fallback_distance = number("fallback_distance");
        let fallback = v.get("fallback").and_then(Value::as_bool).unwrap_or(false) || fallback_distance.is_some();
        Some(Self {
            kind,
            rule: string("rule"),
            pair: string("pair"),
            net,
            net_id,
            partner: string("partner"),
            partner_id,
            target: number("target"),
            amount: number("amount"),
            position: v.get("position").and_then(xy),
            layer: string("layer"),
            track: id("track"),
            range: v.get("range").and_then(segment),
            room: number("room"),
            distance: number("distance"),
            fallback_distance,
            fallback,
            no_room_reason: extra_reason(v),
            reason: string("reason"),
        })
    }

    pub(crate) fn viable(&self) -> bool {
        self.reason.is_none() && self.track.is_some() && self.range.is_some() && self.target.is_some() && (self.kind != SuggestionKind::Pair || self.partner_id.is_some())
    }

    pub(super) fn anchor(&self) -> Option<Point> {
        self.position.or_else(|| self.range.map(|(a, b)| pt((a.x + b.x) / 2, (a.y + b.y) / 2)))
    }

    pub(super) fn title(&self) -> String {
        match self.kind {
            SuggestionKind::Pair => {
                let pair = self.pair.as_deref().unwrap_or("pair");
                let partner = self.partner.as_deref().unwrap_or("?");
                format!("Pair {pair} · {} / {partner}", self.net)
            }
            SuggestionKind::Intra => {
                let pair = self.pair.as_deref().unwrap_or("pair");
                format!("Pair {pair} skew · {}", self.net)
            }
            SuggestionKind::Net => match &self.rule {
                Some(rule) => format!("{} · rule {rule}", self.net),
                None => self.net.clone(),
            },
        }
    }

    pub(super) fn run_text(&self) -> String {
        if self.fallback {
            match (self.fallback_distance, self.distance) {
                (Some(fd), Some(d)) if fd != d => format!("fallback run {} mm (nearer fallback {} mm)", mm(d), mm(fd)),
                (_, Some(d)) => format!("fallback run {} mm (nearer run had no room)", mm(d)),
                (Some(fd), None) => format!("fallback run {} mm", mm(fd)),
                _ => "fallback run".into(),
            }
        } else {
            self.distance.map_or_else(|| "nearer run".into(), |d| format!("nearer run {} mm", mm(d)))
        }
    }

    pub(super) fn row_text(&self) -> String {
        let mut parts = vec![self.title()];
        if let Some(a) = self.amount {
            parts.push(format!("+{} mm", mm(a)));
        }
        if let Some(l) = &self.layer {
            parts.push(l.clone());
        }
        if let Some(pos) = self.position {
            parts.push(format!("site {}", at_text(pos)));
        }
        if let Some((a, b)) = self.range {
            parts.push(format!("run {} to {}", at_text(a), at_text(b)));
        }
        parts.push(self.run_text());
        if let Some(r) = self.room {
            parts.push(format!("room {} mm", mm(r)));
        }
        if self.reason.is_some() {
            parts.push("no room".into());
        }
        parts.join(" · ")
    }

    pub(super) fn brief(&self) -> String {
        let mut out = self.title();
        if let Some(a) = self.amount {
            out += &format!(" +{} mm", mm(a));
        }
        if let Some(l) = &self.layer {
            out += &format!(" on {l}");
        }
        out += &format!(" ({})", self.run_text());
        out
    }
}

pub(super) fn xy(v: &Value) -> Option<Point> {
    let a = v.as_array()?;
    Some(pt(a.first()?.as_i64()?, a.get(1)?.as_i64()?))
}

pub(super) fn segment(v: &Value) -> Option<(Point, Point)> {
    let a = v.as_array()?;
    Some((xy(a.first()?)?, xy(a.get(1)?)?))
}

pub(super) fn extra_reason(v: &Value) -> Option<String> {
    for key in ["nearer_reason", "fallback_reason", "no_room_reason"] {
        if let Some(s) = v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty()) {
            return Some(s.to_string());
        }
    }
    match v.get("no_room")? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Array(a) => {
            let reasons: Vec<&str> = a.iter().filter_map(|x| x.get("reason").and_then(Value::as_str).or_else(|| x.as_str())).filter(|s| !s.is_empty()).collect();
            (!reasons.is_empty()).then(|| reasons.join("; "))
        }
        _ => None,
    }
}

pub(super) fn mm(c: Coord) -> String {
    format!("{:.3}", c as f64 / 1e6)
}

pub(super) fn at_text(p: Point) -> String {
    format!("({}, {}) mm", mm(p.x), mm(p.y))
}
