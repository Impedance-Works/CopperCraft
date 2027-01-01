//! Parameter sets and blankets: the directives that carry parameters to nets.

use super::*;

/// A polygon on the sheet (a rectangle is four points) carrying parameters for the nets inside.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Blanket {
    pub points: Vec<Point>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub params: Vec<Param>,
    /// Where the parameter directive touches the outline and which way (degrees, 90 is up) its
    /// stem points; None puts it at the middle of the first edge, pointing out of the area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<(Point, f64)>,
    /// Names of `params` the directive keeps off the sheet (Altium's ISHIDDEN), kept for export.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
}

/// Whether a parameter set of this name is Altium's Differential Pair directive.
fn diff_pair_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("DIFFPAIR") || name.eq_ignore_ascii_case("Differential Pair")
}

impl Blanket {
    /// Whether the directive attached to it is a Differential Pair one.
    pub fn is_diff_pair(&self) -> bool {
        diff_pair_name(&self.name)
    }

    pub fn bbox(&self) -> coppercraft_geom::Rect {
        self.points.iter().copied().collect()
    }

    /// The outline cut into dashes (`on` then `off` long, nm), for drawing it dashed.
    pub fn dashes(&self, on: i64, off: i64) -> Vec<(Point, Point)> {
        let mut out = vec![];
        let n = self.points.len();
        for i in 0..n {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            let len = (((b.x - a.x) as f64).powi(2) + ((b.y - a.y) as f64).powi(2)).sqrt();
            if len < 1.0 || n < 2 {
                continue;
            }
            let at = |d: f64| coppercraft_geom::pt(a.x + ((b.x - a.x) as f64 * d / len) as i64, a.y + ((b.y - a.y) as f64 * d / len) as i64);
            let mut d = 0.0;
            while d < len {
                out.push((at(d), at((d + on as f64).min(len))));
                d += (on + off) as f64;
            }
        }
        out
    }

    /// Whether `p` is inside the polygon (edges count as inside).
    pub fn contains(&self, p: Point) -> bool {
        let n = self.points.len();
        if n < 3 || !self.bbox().contains(p) {
            return false;
        }
        let mut inside = false;
        for i in 0..n {
            let (a, b) = (self.points[i], self.points[(i + 1) % n]);
            let cross = (b.x - a.x) as i128 * (p.y - a.y) as i128 - (b.y - a.y) as i128 * (p.x - a.x) as i128;
            let within = p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y);
            if cross == 0 && within {
                return true;
            }
            if (a.y > p.y) != (b.y > p.y) {
                let right = if b.y > a.y { cross > 0 } else { cross < 0 };
                if right {
                    inside = !inside;
                }
            }
        }
        inside
    }
}

impl ParameterSet {
    /// A Differential Pair directive, drawn as a pair of lines that swell apart: Altium's by its
    /// name, or one with no name that puts its net in a pair, as `sch.place.directives.differential_pair`
    /// places on a wire.
    pub fn is_diff_pair(&self) -> bool {
        let says = || crate::param(&self.params, "DifferentialPair").is_some_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "false" | "no" | "0"));
        self.only_mark() || self.name.is_empty() && says()
    }

    /// Whether nothing but the pair mark is drawn: the name of the directive says it all. One that is
    /// known by its parameters has them written beside the mark.
    pub fn only_mark(&self) -> bool {
        diff_pair_name(&self.name)
    }

    /// The type of the parameter called `name`, String unless one is set.
    pub fn type_of(&self, name: &str) -> ParamType {
        self.types.iter().find(|t| t.0.eq_ignore_ascii_case(name)).map_or(ParamType::String, |t| *t.1)
    }

    /// Give the parameter called `name` a type.
    pub fn set_type(&mut self, name: &str, to: ParamType) {
        self.types.retain(|n, _| !n.eq_ignore_ascii_case(name));
        if to != ParamType::String {
            self.types.insert(name.to_string(), to);
        }
    }

    /// Forget what is kept about parameters that are gone.
    pub fn tidy(&mut self) {
        let ParameterSet { params, hidden, types, .. } = self;
        hidden.retain(|h| params.iter().any(|q| &q.name == h));
        types.retain(|n, _| params.iter().any(|q| q.name.eq_ignore_ascii_case(n)));
    }
}

/// What the value of a parameter is, as Altium has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamType {
    #[default]
    String,
    Boolean,
    Integer,
    Float,
}

impl ParamType {
    /// Whether `value` can be read as this type.
    pub fn fits(self, value: &str) -> bool {
        let value = value.trim();
        match self {
            ParamType::String => true,
            ParamType::Boolean => ["true", "false"].iter().any(|b| value.eq_ignore_ascii_case(b)),
            ParamType::Integer => value.parse::<i64>().is_ok(),
            ParamType::Float => value.parse::<f64>().is_ok_and(f64::is_finite),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ParameterSet {
    /// The tip that touches a wire.
    pub at: Point,
    pub angle: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub params: Vec<Param>,
    /// Names of the parameters Altium keeps off the printed page (its Hidden switch).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    /// The parameters that are not a String, by name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub types: std::collections::BTreeMap<String, ParamType>,
}
