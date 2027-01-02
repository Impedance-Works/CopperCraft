//! ERC options of a project: Altium's connection matrix and the level each kind of violation is
//! reported at (Project Options, Error Reporting and Connection Matrix tabs).
//!
//! The matrix is stored in the project as the parameter `ErcMatrix` (17 rows joined by `|`) and
//! each level as `ErcLevel.<kind>`; a project with neither has the defaults, which are Altium's but
//! for an unwired supply pin and an IO pin on a supply ([`DEFAULT_MATRIX`]).

use coppercraft_model::sch::PinType;
use coppercraft_model::{Param, param};
use serde::Serialize;
use std::collections::BTreeMap;

/// How a violation is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    NoReport,
    Warning,
    Error,
    Fatal,
}

impl Level {
    pub fn parse(s: &str) -> Option<Level> {
        match s.trim().to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "noreport" | "none" | "n" => Some(Level::NoReport),
            "warning" | "w" => Some(Level::Warning),
            "error" | "e" => Some(Level::Error),
            "fatalerror" | "fatal" | "f" => Some(Level::Fatal),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Level::NoReport => "No Report",
            Level::Warning => "Warning",
            Level::Error => "Error",
            Level::Fatal => "Fatal Error",
        }
    }
    /// Severity in ERC output. No Report suppresses the violation.
    pub fn report_code(self) -> Option<&'static str> {
        match self {
            Level::NoReport => None,
            Level::Warning => Some("warning"),
            Level::Error => Some("error"),
            Level::Fatal => Some("fatal"),
        }
    }

    pub fn blocking(self) -> bool {
        matches!(self, Level::Error | Level::Fatal)
    }

    pub fn letter(self) -> char {
        match self {
            Level::NoReport => 'N',
            Level::Warning => 'W',
            Level::Error => 'E',
            Level::Fatal => 'F',
        }
    }
}

/// Size of Altium's connection matrix.
const ALTIUM_SLOTS: usize = 17;

/// Altium's matrix plus CopperCraft's Power Output pin, which is the last row and column.
pub const SLOTS: usize = ALTIUM_SLOTS + 1;

/// The default connection matrix: Altium's, as its documentation draws it (the "Connection Matrix"
/// tab of Project Options), where the colours are the default levels: green No Report, yellow Warning, orange Error.
/// Rows and columns, in the documentation's order: Input Pin, IO Pin, Output Pin, Open Collector
/// Pin, Passive Pin, HiZ Pin, Open Emitter Pin, Power Pin, Input Port, Output Port, Bidirectional
/// Port, Unspecified Port, Input Sheet Entry, Output Sheet Entry, Bidirectional Sheet Entry,
/// Unspecified Sheet Entry, Unconnected.
///
/// Three cells differ on purpose. Altium says nothing of a Power pin wired to nothing, and we warn,
/// because a part with an open supply pin does not work. An IO pin on a Power pin or a supply's
/// output (tying a part's mode or address pin to ground or a rail) is normal and not reported;
/// an Output on a supply still is. [`altium_default_rows`] has Altium's own.
///
/// The last row and column, Power Output, are CopperCraft's: an output that may feed Power pins,
/// and clashes with another Output or Power Output. A supply leaves a sheet through an Unspecified
/// port: Altium's matrix reports every other type of port on Power pins.
pub const DEFAULT_MATRIX: [&str; SLOTS] = [
    "NNNNNNNNNNNWNNNWWN",
    "NNWNNNNNWWNWNWNWNN",
    "NWEENEEEENEWNEEWNE",
    "NNENNNWEENNWNENWNE",
    "NNNNNNNNNNNNNNNNNN",
    "NNENNNNEENNWNENWNE",
    "NNEWNNWEENNWNENWNE",
    "NNEENEENEEENNEENWN",
    "NWEENEEEENEWNEEWWE",
    "NWNNNNNENNEWNNEWNN",
    "NNENNNNEEENWNENWNE",
    "WWWWNWWNWWWNWWWNNN",
    "NNNNNNNNNNNWNNNWWN",
    "NWEENEEEENEWNEEWWE",
    "NNENNNNEEENWNENWWE",
    "WWWWNWWNWWWNWWWNWN",
    "WNNNNNNWWNNNWWWWNN",
    "NNEENEENENENNEENNE",
];

/// The 17 rows a .PrjPcb nobody has changed holds.
pub fn altium_default_rows() -> [String; ALTIUM_SLOTS] {
    let (power, io) = (slot(PinType::Power), slot(PinType::Io));
    std::array::from_fn(|i| DEFAULT_MATRIX[i].char_indices().take(ALTIUM_SLOTS).map(|(j, c)| {
        if (i, j) == (power, UNCONNECTED) || (j, i) == (power, UNCONNECTED) {
            'N'
        } else if (i, j) == (io, power) || (j, i) == (io, power) {
            'W'
        } else {
            c
        }
    }).collect())
}

/// The matrix slot of a pin type.
pub fn slot(t: PinType) -> usize {
    match t {
        PinType::Input => 0,
        PinType::Io => 1,
        PinType::Output => 2,
        PinType::OpenCollector => 3,
        PinType::Passive => 4,
        PinType::HiZ => 5,
        PinType::OpenEmitter => 6,
        PinType::Power => 7,
        PinType::PowerOutput => ALTIUM_SLOTS,
    }
}

pub use crate::erc_kinds::{Check, KINDS, kind};

/// The matrix slot names, in slot order.
pub const SLOT_NAMES: [&str; SLOTS] = [
    "Input Pin", "IO Pin", "Output Pin", "Open Collector Pin", "Passive Pin", "HiZ Pin", "Open Emitter Pin", "Power Pin",
    "Input Port", "Output Port", "Bidirectional Port", "Unspecified Port",
    "Input Sheet Entry", "Output Sheet Entry", "Bidirectional Sheet Entry", "Unspecified Sheet Entry",
    "Unconnected", "Power Output Pin",
];

/// The matrix slot of "nothing connected".
pub const UNCONNECTED: usize = 16;

/// The matrix slot a name means: a pin type (`Input`, `IO`, `Open Collector`, `Power Output`...,
/// with or without `Pin` after it), a port or sheet entry type (`Input Port`, `Unspecified Sheet
/// Entry`) or `Unconnected`. Spaces, case and `_ / -` do not matter.
pub fn slot_named(name: &str) -> Option<usize> {
    let plain = |s: &str| s.trim().to_ascii_lowercase().replace([' ', '_', '/', '-'], "");
    let n = plain(name);
    let n = match n.strip_suffix("pin").unwrap_or(&n) {
        "bidirectional" => "io",
        "powerout" => "poweroutput",
        n => n,
    };
    SLOT_NAMES.iter().position(|x| plain(x).trim_end_matches("pin") == n)
}

pub const MATRIX_PARAM: &str = "ErcMatrix";
pub const LEVEL_PREFIX: &str = "ErcLevel.";

/// Whether a project parameter holds an ERC option.
pub fn is_option(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == MATRIX_PARAM.to_ascii_lowercase() || name.starts_with(&LEVEL_PREFIX.to_ascii_lowercase())
}

/// Whether a project parameter sets a check to the level it has anyway, as [`ErcOptions::read_altium`]
/// has it: then it says nothing.
pub fn is_stock(p: &Param) -> bool {
    let kind = p.name.strip_prefix(LEVEL_PREFIX).and_then(crate::erc_kinds::kind).filter(|k| k.altium > 0);
    kind.is_some_and(|k| Level::parse(&p.value) == Some(k.level.unwrap_or(Level::Error)))
}

#[derive(Debug, Clone, PartialEq)]
pub struct ErcOptions {
    pub matrix: [[Level; SLOTS]; SLOTS],
    /// Levels set for a kind of violation; kinds not listed keep their own default.
    pub levels: BTreeMap<String, Level>,
}

impl Default for ErcOptions {
    fn default() -> Self {
        ErcOptions::from_rows(&DEFAULT_MATRIX.map(String::from)).unwrap_or_else(|| unreachable!("the default matrix is well formed"))
    }
}

impl ErcOptions {
    /// 18 rows, or Altium's 17 with Power Output at its defaults.
    fn from_rows(rows: &[String]) -> Option<ErcOptions> {
        let n = rows.len();
        if n != SLOTS && n != ALTIUM_SLOTS {
            return None;
        }
        let mut matrix = [[Level::NoReport; SLOTS]; SLOTS];
        for (i, row) in DEFAULT_MATRIX.iter().enumerate() {
            for (j, c) in row.chars().enumerate() {
                matrix[i][j] = Level::parse(&c.to_string())?;
            }
        }
        for (i, row) in rows.iter().enumerate() {
            if row.chars().count() != n {
                return None;
            }
            for (j, c) in row.chars().enumerate() {
                matrix[i][j] = Level::parse(&c.to_string())?;
            }
        }
        Some(ErcOptions { matrix, levels: BTreeMap::new() })
    }

    /// The options stored in a project's parameters (defaults for whatever is missing or unreadable).
    pub fn from_params(params: &[Param]) -> ErcOptions {
        let mut o = param(params, MATRIX_PARAM)
            .and_then(|m| ErcOptions::from_rows(&m.split('|').map(str::to_string).collect::<Vec<_>>()))
            .unwrap_or_default();
        for p in params {
            if let Some(kind) = p.name.strip_prefix(LEVEL_PREFIX)
                && let Some(l) = Level::parse(&p.value)
            {
                o.levels.insert(kind.to_string(), l);
            }
        }
        o
    }

    /// Writes the options into a project's parameters, leaving out the matrix when it is at its default.
    pub fn store(&self, params: &mut Vec<Param>) {
        params.retain(|p| !is_option(&p.name));
        let mut rows: Vec<String> = self.matrix.iter().map(|r| r.iter().map(|l| l.letter()).collect()).collect();
        if rows.iter().map(String::as_str).ne(DEFAULT_MATRIX) {
            // With Power Output untouched, keep Altium's 17 x 17 form.
            let default = ErcOptions::default().matrix;
            if self.matrix[ALTIUM_SLOTS] == default[ALTIUM_SLOTS] {
                rows.truncate(ALTIUM_SLOTS);
                rows.iter_mut().for_each(|r| r.truncate(ALTIUM_SLOTS));
            }
            params.push(Param { name: MATRIX_PARAM.into(), value: rows.join("|") });
        }
        for (k, l) in &self.levels {
            params.push(Param { name: format!("{LEVEL_PREFIX}{k}"), value: l.name().into() });
        }
    }

    /// Takes the levels of a .PrjPcb: `level(n)` is its `TypeN=` value and `rows` its `L1=` to
    /// `L17=`. What is at our default is not stored, and a value nobody knows is left out. For a kind
    /// the matrix decides, Altium's own default is Error and means the same.
    pub fn read_altium(&mut self, level: impl Fn(u16) -> Option<Level>, rows: &[String]) {
        for k in KINDS.iter().filter(|k| k.altium > 0) {
            match level(k.altium) {
                Some(l) if l == k.level.unwrap_or(Level::Error) => self.levels.remove(k.id),
                Some(l) => self.levels.insert(k.id.to_string(), l),
                None => None,
            };
        }
        if let Some(o) = ErcOptions::from_rows(rows) {
            for (mine, row) in self.matrix.iter_mut().zip(&o.matrix[..ALTIUM_SLOTS]) {
                mine[..ALTIUM_SLOTS].copy_from_slice(&row[..ALTIUM_SLOTS]);
            }
        }
    }

    /// Altium's 17 rows of the matrix, as `L1=` to `L17=` hold them.
    pub fn altium_rows(&self) -> Vec<String> {
        self.matrix[..ALTIUM_SLOTS].iter().map(|r| r[..ALTIUM_SLOTS].iter().map(|l| l.letter()).collect()).collect()
    }

    /// The level `kind` is reported at: the one set for it, else its own. `None`: the matrix says.
    pub fn level_of(&self, kind: &str) -> Option<Level> {
        self.levels.get(kind).copied().or_else(|| crate::erc_kinds::kind(kind)?.level)
    }

    /// Whether any check or matrix cell is above No Report.
    pub fn reports_any(&self) -> bool {
        KINDS.iter().any(|k| self.level_of(k.id).is_some_and(|l| l != Level::NoReport)) || self.matrix.iter().flatten().any(|l| *l != Level::NoReport)
    }

    /// The same with everything at No Report raised to Warning, so each check looks.
    pub fn all_reported(&self) -> ErcOptions {
        let mut o = self.clone();
        let quiet = KINDS.iter().filter(|k| self.level_of(k.id) == Some(Level::NoReport)).map(|k| (k.id.to_string(), Level::Warning));
        o.levels.extend(quiet);
        o.matrix.iter_mut().flatten().filter(|l| **l == Level::NoReport).for_each(|l| *l = Level::Warning);
        o
    }

    /// What two pin types on one net are reported as.
    pub fn pins(&self, a: PinType, b: PinType) -> Level {
        self.matrix[slot(a)][slot(b)]
    }

    /// Sets a matrix cell (both halves: the matrix stays symmetric).
    pub fn set_pins(&mut self, a: PinType, b: PinType, l: Level) {
        self.matrix[slot(a)][slot(b)] = l;
        self.matrix[slot(b)][slot(a)] = l;
    }

    /// Sets the cell of two matrix slots, as [`slot_named`] finds them.
    pub fn set_slots(&mut self, a: usize, b: usize, l: Level) {
        self.matrix[a][b] = l;
        self.matrix[b][a] = l;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_matrix_settles_io_on_a_supply_and_keeps_output_clashes() {
        let o = ErcOptions::default();
        for i in 0..SLOTS {
            for j in 0..SLOTS {
                assert_eq!(o.matrix[i][j], o.matrix[j][i], "slot {i},{j}");
            }
        }
        assert_eq!(o.pins(PinType::Io, PinType::Power), Level::NoReport);
        assert_eq!(o.pins(PinType::Io, PinType::PowerOutput), Level::NoReport);
        assert_eq!(o.pins(PinType::Output, PinType::Output), Level::Error);
        assert_eq!(o.pins(PinType::Output, PinType::Power), Level::Error);
        assert_eq!(o.pins(PinType::Output, PinType::PowerOutput), Level::Error);
        assert_eq!(o.pins(PinType::PowerOutput, PinType::Power), Level::NoReport);
        assert_eq!(o.pins(PinType::PowerOutput, PinType::Output), Level::Error);
        assert_eq!(o.pins(PinType::PowerOutput, PinType::PowerOutput), Level::Error);
        assert_eq!(o.pins(PinType::Output, PinType::Io), Level::Warning);
        assert_eq!(o.pins(PinType::Input, PinType::Output), Level::NoReport);
        assert_eq!(o.pins(PinType::Passive, PinType::Output), Level::NoReport);
        let open = |t| o.matrix[slot(t)][UNCONNECTED];
        assert_eq!((open(PinType::Power), open(PinType::Input)), (Level::Warning, Level::Warning));
        assert_eq!([PinType::PowerOutput, PinType::Passive, PinType::Output, PinType::Io].map(open), [Level::NoReport; 4]);
        let altium = altium_default_rows();
        assert_eq!((altium[1].as_str(), altium[7].as_str(), altium[16].as_str()), ("NNWNNNNWWWNWNWNWN", "NWEENEENEEENNEENN", "WNNNNNNNWNNNWWWWN"));
        assert_eq!((0..ALTIUM_SLOTS).filter(|i| altium[*i] != DEFAULT_MATRIX[*i][..ALTIUM_SLOTS]).collect::<Vec<_>>(), [1, 7, 16]);
    }

    #[test]
    fn options_round_trip_through_project_parameters_and_defaults_store_nothing() {
        let mut params = vec![];
        ErcOptions::default().store(&mut params);
        assert!(params.is_empty());
        let mut o = ErcOptions::default();
        o.set_pins(PinType::Output, PinType::Power, Level::NoReport);
        o.levels.insert("unconnected_pin".into(), Level::Warning);
        o.store(&mut params);
        let back = ErcOptions::from_params(&params);
        assert_eq!(back, o);
        assert_eq!(back.pins(PinType::Power, PinType::Output), Level::NoReport);
        assert_eq!(back.level_of("unconnected_pin"), Some(Level::Warning));
        assert_eq!(back.level_of("single_pin_net"), Some(Level::NoReport));
        assert_eq!(params[0].value.split('|').count(), ALTIUM_SLOTS);
        o.set_pins(PinType::PowerOutput, PinType::Power, Level::Warning);
        o.store(&mut params);
        assert_eq!(ErcOptions::from_params(&params), o);
    }
}
