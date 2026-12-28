//! What the last checks and git say of a file, as a row of a panel shows it.

/// What the last checks found in one document, or in all those inside a folded row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Check {
    pub errors: usize,
    pub warnings: usize,
    /// Documents checked with nothing wrong.
    pub clean: usize,
    /// Documents never checked, or changed since.
    pub unchecked: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Errors(usize),
    Warnings(usize),
    Clean,
}

impl Check {
    pub const UNCHECKED: Check = Check { errors: 0, warnings: 0, clean: 0, unchecked: 1 };

    /// A document's result.
    pub fn of(errors: usize, warnings: usize) -> Check {
        Check { errors, warnings, clean: usize::from(errors + warnings == 0), unchecked: 0 }
    }

    pub fn add(&mut self, other: Check) {
        self.errors += other.errors;
        self.warnings += other.warnings;
        self.clean += other.clean;
        self.unchecked += other.unchecked;
    }

    /// Errors come before warnings. A tick is a promise, so everything inside must be checked.
    pub fn mark(&self) -> Option<Mark> {
        match self {
            Check { errors: 1.., .. } => Some(Mark::Errors(self.errors)),
            Check { warnings: 1.., .. } => Some(Mark::Warnings(self.warnings)),
            Check { clean: 1.., unchecked: 0, .. } => Some(Mark::Clean),
            _ => None,
        }
    }

    /// The mark in words.
    pub fn words(&self) -> String {
        let count = |n: usize, what: &str| (n > 0).then(|| format!("{n} {what}{}", if n == 1 { "" } else { "s" }));
        let found: Vec<String> = [count(self.errors, "error"), count(self.warnings, "warning")].into_iter().flatten().collect();
        let found = if found.is_empty() { "Checked: no problems".to_string() } else { found.join(", ") };
        match self.unchecked {
            0 => found,
            n => format!("{found} ({n} of the files inside not checked since the last change)"),
        }
    }
}

/// What git says of a file. A folded row shows the greatest inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Git {
    New,
    Changed,
}
