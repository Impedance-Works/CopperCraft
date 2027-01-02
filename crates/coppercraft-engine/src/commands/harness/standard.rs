//! The built-in harness types: common buses and interfaces, their signals spelled one way.
//! `~{X}` is an active-low name, with a bar over it.

/// One built-in harness type.
pub struct BuiltIn {
    pub name: &'static str,
    pub signals: &'static [&'static str],
}

impl BuiltIn {
    /// The signals, as a project's harness type holds them.
    pub fn signals(&self) -> Vec<String> {
        self.signals.iter().map(|s| (*s).to_string()).collect()
    }
}

/// None has one of `[]{}.:` in its name: a harness type cannot (`harness_type_syntax`).
pub const TYPES: &[BuiltIn] = &[
    BuiltIn { name: "I2C", signals: &["SCL", "SDA"] },
    BuiltIn { name: "SPI", signals: &["SCK", "MOSI", "MISO", "~{CS}"] },
    BuiltIn { name: "QSPI", signals: &["SCK", "~{CS}", "IO0", "IO1", "IO2", "IO3"] },
    BuiltIn { name: "I2S", signals: &["MCLK", "BCLK", "LRCLK", "DIN", "DOUT"] },
    BuiltIn { name: "UART", signals: &["TX", "RX"] },
    BuiltIn { name: "UART with flow control", signals: &["TX", "RX", "~{RTS}", "~{CTS}"] },
    BuiltIn { name: "SWD", signals: &["SWDIO", "SWCLK", "SWO", "~{RESET}"] },
    BuiltIn { name: "JTAG", signals: &["TCK", "TMS", "TDI", "TDO", "~{TRST}"] },
    BuiltIn { name: "CAN", signals: &["CANH", "CANL"] },
    BuiltIn { name: "RS-485", signals: &["A", "B"] },
    BuiltIn { name: "USB 2", signals: &["D_P", "D_N"] },
    BuiltIn { name: "USB-C", signals: &["VBUS", "D_P", "D_N", "CC1", "CC2"] },
    BuiltIn { name: "USB 3", signals: &["D_P", "D_N", "SSTX_P", "SSTX_N", "SSRX_P", "SSRX_N"] },
    BuiltIn { name: "HDMI", signals: &["D0_P", "D0_N", "D1_P", "D1_N", "D2_P", "D2_N", "CLK_P", "CLK_N", "SCL", "SDA", "CEC", "HPD"] },
    BuiltIn { name: "DisplayPort", signals: &["ML0_P", "ML0_N", "ML1_P", "ML1_N", "ML2_P", "ML2_N", "ML3_P", "ML3_N", "AUX_P", "AUX_N", "HPD"] },
    BuiltIn { name: "MIPI 2 lanes", signals: &["CLK_P", "CLK_N", "D0_P", "D0_N", "D1_P", "D1_N"] },
    BuiltIn { name: "MIPI 4 lanes", signals: &["CLK_P", "CLK_N", "D0_P", "D0_N", "D1_P", "D1_N", "D2_P", "D2_N", "D3_P", "D3_N"] },
    BuiltIn { name: "SD card", signals: &["CLK", "CMD", "D0", "D1", "D2", "D3", "CD"] },
    BuiltIn { name: "RMII", signals: &["REF_CLK", "TX_EN", "TXD0", "TXD1", "CRS_DV", "RXD0", "RXD1", "MDC", "MDIO"] },
    BuiltIn { name: "Gigabit Ethernet pairs", signals: &["TRD0_P", "TRD0_N", "TRD1_P", "TRD1_N", "TRD2_P", "TRD2_N", "TRD3_P", "TRD3_N"] },
    BuiltIn { name: "PCIe x1", signals: &["TX_P", "TX_N", "RX_P", "RX_N", "REFCLK_P", "REFCLK_N", "~{PERST}", "~{CLKREQ}", "~{WAKE}"] },
];

/// The built-in type called `name`, in any capital letters.
pub fn find(name: &str) -> Option<&'static BuiltIn> {
    let name = name.trim();
    TYPES.iter().find(|t| t.name.eq_ignore_ascii_case(name))
}

/// The closest built-in names to `name`, nearest first, at most three.
pub fn closest(name: &str) -> Vec<&'static str> {
    let mut named: Vec<(usize, &'static str)> = TYPES.iter().map(|t| (distance(name.trim(), t.name), t.name)).collect();
    named.sort_by_key(|(d, n)| (*d, *n));
    named.into_iter().take(3).map(|(_, n)| n).collect()
}

/// How many letters `a` and `b` differ by, for suggesting a type name that is not known.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.to_lowercase().chars().collect(), b.to_lowercase().chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + usize::from(ca != cb));
        }
        prev = cur;
    }
    prev[b.len()]
}
