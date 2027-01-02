//! Real parts with MPNs and datasheet pinouts, plus generic parts for every package generator.
//! Pin tables are typed from the manufacturer pinouts; a part whose pinout is not certain is
//! not here. Builtin parts carry no LCSC parameter; placement fills it from `lcsc_for`.

use super::generate::{Side, bjt_symbol, capacitor_symbol, crystal_symbol, ic, ic_symbol, label, led_symbol, line, nmos_symbol, npn_symbol, package_symbol, part, resistor_symbol, typed_symbol};
use super::packages as pk;
use super::{LINE, Part, mil, mils, pin, two_pin_symbol};
use coppercraft_model::Param;
use coppercraft_model::pcb::Footprint;
use coppercraft_model::sch::{Pin, PinType, Shape, Symbol};

/// An IC symbol from a pin table. One line per pin: `number name type side`, where type is
/// i (input), o (output), b (bidirectional), p (power), s (supply output), c (passive),
/// z (open collector) and side
/// is L, R, T or B. Pins are placed in the order given along each side.
fn table(spec: &str) -> Symbol {
    let rows: Vec<(&str, &str, Side, PinType)> = spec
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            assert_eq!(f.len(), 4, "pin table row `{l}`");
            let side = match f[3] {
                "L" => Side::Left,
                "R" => Side::Right,
                "T" => Side::Top,
                "B" => Side::Bottom,
                s => panic!("side `{s}`"),
            };
            let ty = match f[2] {
                "i" => PinType::Input,
                "o" => PinType::Output,
                "b" => PinType::Io,
                "p" => PinType::Power,
                "s" => PinType::PowerOutput,
                "c" => PinType::Passive,
                "z" => PinType::OpenCollector,
                t => panic!("type `{t}`"),
            };
            (f[1], f[0], side, ty)
        })
        .collect();
    typed_symbol(&rows)
}

/// A real part: id is the MPN.
fn device(mpn: &str, manufacturer: &str, prefix: &str, description: &str, symbol: Symbol, footprint: Footprint) -> Part {
    let mut p = part(mpn, prefix, description, "", symbol, footprint);
    p.mpn = mpn.into();
    p.manufacturer = manufacturer.into();
    p
}

// ---- symbols

pub(crate) fn pmos_symbol(g: &str, d: &str, s: &str) -> Symbol {
    let mut sym = nmos_symbol(g, d, s);
    for sh in &mut sym.shapes {
        if let Shape::Polygon { points, .. } = sh {
            *points = vec![mils(0.0, 0.0), mils(-20.0, 10.0), mils(-20.0, -10.0)];
        }
    }
    sym
}

/// PNP: emitter on the upper pin with the arrow pointing at the base.
pub(crate) fn pnp_symbol(b: &str, c: &str, e: &str) -> Symbol {
    bjt_symbol(("B", b), ("E", e), ("C", c), (-120.0, -80.0), (10.0, 40.0))
}

/// Anode left (pin 2), cathode right (pin 1) like the footprints; `schottky` adds the S bar ends.
pub(crate) fn diode_symbol(schottky: bool) -> Symbol {
    let mut shapes = vec![Shape::Polygon { points: vec![mils(-40.0, 50.0), mils(-40.0, -50.0), mils(40.0, 0.0)], width: LINE, filled: true }, Shape::Line { a: mils(40.0, 50.0), b: mils(40.0, -50.0), width: LINE }];
    if schottky {
        shapes.push(Shape::Polyline { points: vec![mils(40.0, 50.0), mils(60.0, 50.0), mils(60.0, 40.0)], width: LINE });
        shapes.push(Shape::Polyline { points: vec![mils(40.0, -50.0), mils(20.0, -50.0), mils(20.0, -40.0)], width: LINE });
    }
    let mut s = two_pin_symbol(shapes, ["A", "K"], ["2", "1"], 40.0);
    label(&mut s, 80.0);
    s
}

/// Polarised capacitor: pin 1 is the positive plate on the left.
fn polar_cap_symbol() -> Symbol {
    let mut s = capacitor_symbol();
    s.shapes.push(line((-70.0, 40.0), (-50.0, 40.0)));
    s.shapes.push(line((-60.0, 30.0), (-60.0, 50.0)));
    s.pins[0].name = "+".into();
    s.pins[1].name = "-".into();
    label(&mut s, 80.0);
    s
}

fn inductor_symbol() -> Symbol {
    let mut pts = vec![];
    for k in 0..4 {
        for t in 0..=8 {
            let a = std::f64::consts::PI * t as f64 / 8.0;
            pts.push(mils(-100.0 + 50.0 * k as f64 + 25.0 - 25.0 * a.cos(), 25.0 * a.sin()));
        }
    }
    let mut s = two_pin_symbol(vec![Shape::Polyline { points: pts, width: LINE }], ["1", "2"], ["1", "2"], 100.0);
    label(&mut s, 60.0);
    s
}

fn fiducial_symbol() -> Symbol {
    // The placed component designator already labels this circle.
    Symbol { pins: vec![], shapes: vec![Shape::Ellipse { centre: mils(0.0, 0.0), radius: mils(40.0, 40.0), width: LINE, filled: true }], ..Default::default() }
}

/// A small circle on one pin. Its designator says all there is to say, so the pin has no text.
fn test_point_symbol() -> Symbol {
    Symbol {
        pins: vec![Pin { hide_number: true, hide_name: true, ..pin("1", "TP", mils(0.0, 0.0), 270.0, mil(100.0)) }],
        shapes: vec![Shape::Ellipse { centre: mils(0.0, 40.0), radius: mils(40.0, 40.0), width: LINE, filled: true }],
        ..Default::default()
    }
}

fn symmetrical(n: usize) -> Symbol {
    let names: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
    ic_symbol(&names.iter().map(|s| (s.as_str(), s.as_str(), Side::Left)).collect::<Vec<_>>())
}

// ---- generic parts for the package generators

fn generics() -> Vec<Part> {
    let mut v = vec![];
    for (id, fp, desc) in [("D-SOD-123", pk::sod123(), "Diode, SOD-123"), ("D-SOD-323", pk::sod323(), "Diode, SOD-323"), ("D-SMA", pk::sma(), "Diode, SMA (DO-214AC)"), ("D-SMB", pk::smb(), "Diode, SMB (DO-214AA)"), ("D-SMC", pk::smc(), "Diode, SMC (DO-214AB)")] {
        v.push(part(id, "D", &format!("{desc}: 1 cathode, 2 anode"), "", diode_symbol(false), fp));
    }
    v.push(part("LED-PLCC2", "D", "LED, PLCC-2 3.4 x 3.0 mm (3528): 1 cathode, 2 anode", "Red", led_symbol(), pk::led_plcc2()));
    v.push(ic("SOT-223", "U", "Generic 3-pin SOT-223 with tab on pin 2", package_symbol(3), pk::sot223()));
    v.push(ic("SOT-89", "U", "Generic 3-pin SOT-89 with tab on pin 2", package_symbol(3), pk::sot89()));
    v.push(ic("TO-252", "U", "Generic TO-252 (DPAK), 3 pins with tab on pin 2", package_symbol(3), pk::to252()));
    v.push(ic("SOT-363", "U", "Generic IC, SOT-363 (SC-70-6)", package_symbol(6), pk::sot363()));
    for n in [8, 10] {
        v.push(ic(&format!("MSOP-{n}"), "U", &format!("Generic IC, MSOP-{n}"), package_symbol(n), pk::msop(n)));
    }
    for n in [16, 20, 24, 28] {
        v.push(ic(&format!("SSOP-{n}"), "U", &format!("Generic IC, SSOP-{n}, 0.65 mm pitch"), package_symbol(n), pk::ssop(n)));
    }
    for (d, h) in [(4.0, 5.4), (5.0, 5.4), (6.3, 5.4), (6.3, 7.7), (8.0, 10.0), (10.0, 10.0)] {
        if let Some(fp) = pk::elec_cap(d, h) {
            v.push(part(&format!("CAP-ELEC-{d}x{h}"), "C", &format!("SMD electrolytic capacitor, {d} x {h} mm: 1 positive"), "100u", polar_cap_symbol(), fp));
        }
    }
    for s in [4, 6, 8] {
        if let Some(fp) = pk::power_inductor(s) {
            v.push(part(&format!("IND-{s}x{s}"), "L", &format!("SMD power inductor, {s} x {s} mm"), "4.7u", inductor_symbol(), fp));
        }
    }
    for p in [7.62, 10.16] {
        v.push(part(&format!("RES-AXIAL-{p:.2}"), "R", &format!("Axial resistor, 0207, {p:.2} mm pitch"), "10k", resistor_symbol(), pk::axial_resistor(p)));
    }
    for d in [5.0, 6.3, 8.0, 10.0] {
        if let Some(fp) = pk::radial_cap(d) {
            v.push(part(&format!("CAP-RADIAL-{d}"), "C", &format!("Radial electrolytic capacitor, {d} mm can: 1 positive"), "100u", polar_cap_symbol(), fp));
        }
    }
    for n in 2..=4 {
        let mut p = part(&format!("HDR-1x{n:02}-RA-2.54"), "J", &format!("Pin header, 1x{n}, 2.54 mm, right angle"), "", super::generate::pin_header(1, n).symbol, pk::pin_header_right_angle(n));
        p.footprint.description = String::new();
        v.push(p);
    }
    for pitch in [5.0, 5.08] {
        v.push(part(&format!("TERM-2-{pitch:.2}"), "J", &format!("2-pin screw terminal, {pitch:.2} mm pitch"), "", symmetrical(2), pk::screw_terminal_2(pitch)));
    }
    for d in [1.5, 2.0] {
        v.push(part(&format!("TP-{d}"), "TP", &format!("Test point, {d} mm SMD pad"), "", test_point_symbol(), pk::test_point(d)));
    }
    v.push(part("FIDUCIAL-1MM", "FID", "Fiducial, 1 mm pad with 2 mm mask opening", "", fiducial_symbol(), pk::fiducial()));
    v
}

// ---- real parts

pub fn all() -> Vec<Part> {
    let mut v = generics();
    v.extend(super::extra::all());
    v.push(device(
        "AMS1117-3.3",
        "Advanced Monolithic Systems",
        "U",
        "3.3 V 1 A LDO regulator, SOT-223 (tab is VOUT)",
        table("1 GND p B\n3 VIN p L\n2 VOUT s R"),
        pk::sot223(),
    ));
    v.push(device("AP2112K-3.3TRG1", "Diodes Incorporated", "U", "3.3 V 600 mA LDO regulator with enable, SOT-23-5", table("1 VIN p L\n3 EN i L\n2 GND p B\n4 NC c B\n5 VOUT s R"), pk::sot23_pads(5, 1.2, (0.8, 0.55))));
    v.push(device("MCP1700T-3302E/TT", "Microchip", "U", "3.3 V 250 mA low-quiescent LDO regulator, SOT-23-3", table("3 VIN p L\n1 GND p B\n2 VOUT s R"), pk::sot23_pads(3, 1.15, (1.05, 0.65))));
    v.push(device("AO3400A", "Alpha & Omega Semiconductor", "Q", "N-channel MOSFET 30 V 5.7 A, SOT-23: 1 gate, 2 source, 3 drain", nmos_symbol("1", "3", "2"), pk::sot23_pads(3, 1.2, (0.8, 0.8))));
    v.push(device("AO3401A", "Alpha & Omega Semiconductor", "Q", "P-channel MOSFET -30 V -4 A, SOT-23: 1 gate, 2 source, 3 drain", pmos_symbol("1", "3", "2"), pk::sot23_pads(3, 1.2, (0.8, 0.8))));
    v.push(device("BSS138", "", "Q", "N-channel MOSFET 50 V 220 mA logic level, SOT-23: 1 gate, 2 source, 3 drain", nmos_symbol("1", "3", "2"), super::generate::sot23(3)));
    v.push(device("MMBT3904", "", "Q", "NPN transistor 40 V 200 mA, SOT-23: 1 base, 2 emitter, 3 collector", npn_symbol("1", "3", "2"), super::generate::sot23(3)));
    v.push(device("MMBT3906", "", "Q", "PNP transistor -40 V -200 mA, SOT-23: 1 base, 2 emitter, 3 collector", pnp_symbol("1", "3", "2"), super::generate::sot23(3)));
    v.push(device("1N4148W", "", "D", "Switching diode 100 V 150 mA, SOD-123: 1 cathode, 2 anode", diode_symbol(false), pk::sod123()));
    let mut ss34 = device("SS34", "Vishay", "D", "Schottky diode 40 V 3 A, SMC (DO-214AB): 1 cathode, 2 anode", diode_symbol(true), pk::smc());
    ss34.datasheet_rev = "Vishay 88751, revision 23-Apr-2020 (SS32 to SS36, SMC only)".into();
    ss34.checked_against = "Package and polarity follow Vishay 88751 (SMC DO-214AB, band = cathode). Pads are the library SMC land (2.25 x 3.79 mm at +/-3.25 mm, onsemi 98AON97675F issue B), which sits inside the datasheet mounting pad layout limits (pad width at least 3.20, length at least 1.52, gap at most 4.69 mm). SMA parts (SK34A, SS34A) are different MPNs.".into();
    v.push(ss34);
    v.push(device("B5819W", "", "D", "Schottky diode 40 V 1 A, SOD-123: 1 cathode, 2 anode", diode_symbol(true), pk::sod123()));
    v.push(device(
        "USBLC6-2SC6",
        "STMicroelectronics",
        "U",
        "Low-capacitance ESD protection for two USB data lines, SOT-23-6",
        table("1 I/O1 c L\n3 I/O2 c L\n2 GND p B\n5 VBUS p T\n4 I/O2 c R\n6 I/O1 c R"),
        pk::sot23_pads(6, 1.15, (1.2, 0.6)),
    ));
    v.push(device(
        "CH340C",
        "WCH (Jiangsu Qinheng)",
        "U",
        "USB to serial UART bridge, SOIC-16",
        table("5 UD+ b L\n6 UD- b L\n7 NC c L\n8 ~OUT o L\n15 R232 i L\n2 TXD o R\n3 RXD i R\n9 ~CTS i R\n10 ~DSR i R\n11 ~RI i R\n12 ~DCD i R\n13 ~DTR o R\n14 ~RTS o R\n16 VCC p T\n4 V3 p T\n1 GND p B"),
        super::generate::soic(16, 1.27),
    ));
    v.push(device(
        "W25Q16JVSNIQ",
        "Winbond",
        "U",
        "16 Mbit (2 MB) SPI/QSPI NOR flash, SOIC-8 150 mil",
        table("1 ~CS i L\n6 CLK i L\n5 DI b L\n2 DO b R\n3 ~WP b R\n7 ~HOLD b R\n8 VCC p T\n4 GND p B"),
        super::generate::soic(8, 1.27),
    ));
    v.push(rp2040());
    v.push(atmega328p());
    v.push(stm32f103c8t6());
    v.push(device(
        "WS2812B",
        "Worldsemi",
        "D",
        "Addressable RGB LED, 5050 PLCC-4: 1 VDD, 2 DOUT, 3 VSS, 4 DIN",
        table("4 DIN i L\n1 VDD p T\n3 VSS p B\n2 DOUT o R"),
        pk::led_plcc4_5050(),
    ));
    let mut x = super::generate::crystal_3225();
    x.id = "XTAL-3225-12M".into();
    x.description = "Crystal, 12 MHz, 3.2 x 2.5 mm, 4 pad SMD (pins 1 and 3 crystal, 2 and 4 ground): for the RP2040".into();
    x.params = vec![Param { name: "Value".into(), value: "12M".into() }];
    x.symbol = crystal_symbol();
    v.push(x);
    v
}

fn rp2040() -> Part {
    let mut spec = String::new();
    // GPIO0 to GPIO15 on the left with the clock, reset and debug pins.
    let gpio_lo = [2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16, 17, 18];
    for (g, n) in gpio_lo.iter().enumerate() {
        spec += &format!("{n} GPIO{g} b L\n");
    }
    spec += "20 XIN i L\n21 XOUT o L\n26 RUN i L\n19 TESTEN i L\n24 SWCLK i L\n25 SWD b L\n46 USB_DM b L\n47 USB_DP b L\n";
    let gpio_hi = [(27, 16), (28, 17), (29, 18), (30, 19), (31, 20), (32, 21), (34, 22), (35, 23), (36, 24), (37, 25), (38, 26), (39, 27), (40, 28), (41, 29)];
    for (n, g) in gpio_hi {
        let alt = if g >= 26 { format!("_ADC{}", g - 26) } else { String::new() };
        spec += &format!("{n} GPIO{g}{alt} b R\n");
    }
    spec += "51 QSPI_SD3 b R\n52 QSPI_SCLK b R\n53 QSPI_SD0 b R\n54 QSPI_SD2 b R\n55 QSPI_SD1 b R\n56 QSPI_SS b R\n";
    for n in [1, 10, 22, 33, 42, 49] {
        spec += &format!("{n} IOVDD p T\n");
    }
    spec += "23 DVDD p T\n50 DVDD p T\n43 ADC_AVDD p T\n44 VREG_IN p T\n45 VREG_VOUT s T\n48 USB_VDD p T\nEP GND p B\n";
    device("RP2040", "Raspberry Pi", "U", "Dual-core Arm Cortex-M0+ microcontroller, QFN-56 7 x 7 mm (exposed pad is GND)", table(&spec), super::generate::qfn(56, 0.4, 7.0, Some((3.2, 3.2))))
}

fn atmega328p() -> Part {
    let mut spec = String::from("29 PC6-RESET i L\n23 PC0 b L\n24 PC1 b L\n25 PC2 b L\n26 PC3 b L\n27 PC4-SDA b L\n28 PC5-SCL b L\n19 ADC6 i L\n22 ADC7 i L\n7 PB6-XTAL1 b L\n8 PB7-XTAL2 b L\n");
    spec += "30 PD0-RXD b R\n31 PD1-TXD b R\n32 PD2-INT0 b R\n1 PD3-INT1 b R\n2 PD4 b R\n9 PD5 b R\n10 PD6 b R\n11 PD7 b R\n12 PB0 b R\n13 PB1 b R\n14 PB2-SS b R\n15 PB3-MOSI b R\n16 PB4-MISO b R\n17 PB5-SCK b R\n";
    spec += "4 VCC p T\n6 VCC p T\n18 AVCC p T\n20 AREF i T\n3 GND p B\n5 GND p B\n21 GND p B\n";
    device("ATMEGA328P-AU", "Microchip", "U", "8-bit AVR microcontroller, 32 KB flash, TQFP-32 7 x 7 mm", table(&spec), super::generate::qfp(32, 0.8, 7.0, None, None))
}

fn stm32f103c8t6() -> Part {
    let mut spec = String::from("7 NRST i L\n44 BOOT0 i L\n2 PC13 b L\n3 PC14 b L\n4 PC15 b L\n5 PD0-OSC_IN b L\n6 PD1-OSC_OUT b L\n");
    let pb = [(18, 0), (19, 1), (20, 2), (39, 3), (40, 4), (41, 5), (42, 6), (43, 7), (45, 8), (46, 9), (21, 10), (22, 11), (25, 12), (26, 13), (27, 14), (28, 15)];
    for (n, i) in pb {
        spec += &format!("{n} PB{i} b L\n");
    }
    let pa = [(10, 0), (11, 1), (12, 2), (13, 3), (14, 4), (15, 5), (16, 6), (17, 7), (29, 8), (30, 9), (31, 10), (32, 11), (33, 12), (34, 13), (37, 14), (38, 15)];
    for (n, i) in pa {
        spec += &format!("{n} PA{i} b R\n");
    }
    spec += "1 VBAT p T\n9 VDDA p T\n24 VDD p T\n36 VDD p T\n48 VDD p T\n8 VSSA p B\n23 VSS p B\n35 VSS p B\n47 VSS p B\n";
    device("STM32F103C8T6", "STMicroelectronics", "U", "Arm Cortex-M3 microcontroller, 64 KB flash, LQFP-48 7 x 7 mm", table(&spec), super::packages::qfp_pads(48, 0.5, 7.0, 4.25, (1.2, 0.3), None))
}
