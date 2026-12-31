//! Symbol for the Raspberry Pi Compute Module 5 (CM5): all 200 numbered pins, grouped by
//! connector (pins 1-100 and 101-200) and function.
//!
//! Pin numbers and names follow the official Raspberry Pi CM5 datasheet RP-008180-DS-9
//! (17 December 2026), sections 4.1 and 4.2, and the CM5IO rev 2 datasheet RP-008099-DD-1
//! (6 October 2025). Names are the datasheet names, with no aliases. The part is left unverified.
//!
//! Pins 57, 61-64, 67-70, 72-73 and 75 are the SD bus, present only on CM5Lite; the SD group is
//! labelled CM5Lite only.
//!
//! Electrical types are module-side roles from RP-008180-DS-9 Table 4 and sections 2.1-2.12 and
//! 3.4. CM5_3.3V and CM5_1.8V are rail outputs (power output); 5V, GPIO_VREF, VBAT and GND are
//! supply pins (power); Fan_PWM is open drain (open collector). Pins described as GPIO or
//! explicitly bidirectional are IO; descriptions saying Input or Output get those types,
//! including transceiver/clocks and LED/control outputs. Roles stay passive where the
//! description gives no direction: Ethernet pairs (transformer/MagJack), SD clock/command/data
//! (CM5Lite), CC1/CC2 PD negotiation, PCIE_nWAKE and PCIE_PWR_EN sideband, USB 2.0 D+/D- and
//! USB3 DP/DM data pairs, and MIPI0/1 lanes (which may be DSI outputs or CSI inputs). The part
//! stays unverified until the remaining fit checks are done.

use crate::generate::label;
use crate::{LINE, mils, pin};
use coppercraft_model::geom::mil;
use coppercraft_model::sch::{Justify, PinType, Shape, Symbol, Text};
use coppercraft_model::sch_look::TEXT_H;
use serde_json::{Value, json};

struct Group {
    title: &'static str,
    pins: &'static [u16],
}

struct Block {
    title: &'static str,
    note: Option<&'static str>,
    left: &'static [Group],
    right: &'static [Group],
}

const PIN_NAMES: [(u16, &str); 200] = [
    (1, "GND"),
    (2, "GND"),
    (3, "Ethernet_Pair3_P"),
    (4, "Ethernet_Pair1_P"),
    (5, "Ethernet_Pair3_N"),
    (6, "Ethernet_Pair1_N"),
    (7, "GND"),
    (8, "GND"),
    (9, "Ethernet_Pair2_N"),
    (10, "Ethernet_Pair0_N"),
    (11, "Ethernet_Pair2_P"),
    (12, "Ethernet_Pair0_P"),
    (13, "GND"),
    (14, "GND"),
    (15, "Ethernet_nLED3"),
    (16, "Fan_Tacho"),
    (17, "Ethernet_nLED2"),
    (18, "Ethernet_SYNC_OUT"),
    (19, "Fan_PWM"),
    (20, "EEPROM_nWP"),
    (21, "LED_nACT"),
    (22, "GND"),
    (23, "GND"),
    (24, "GPIO26"),
    (25, "GPIO21"),
    (26, "GPIO19"),
    (27, "GPIO20"),
    (28, "GPIO13"),
    (29, "GPIO16"),
    (30, "GPIO6"),
    (31, "GPIO12"),
    (32, "GND"),
    (33, "GND"),
    (34, "GPIO5"),
    (35, "ID_SC"),
    (36, "ID_SD"),
    (37, "GPIO7"),
    (38, "GPIO11"),
    (39, "GPIO8"),
    (40, "GPIO9"),
    (41, "GPIO25"),
    (42, "GND"),
    (43, "GND"),
    (44, "GPIO10"),
    (45, "GPIO24"),
    (46, "GPIO22"),
    (47, "GPIO23"),
    (48, "GPIO27"),
    (49, "GPIO18"),
    (50, "GPIO17"),
    (51, "GPIO15"),
    (52, "GND"),
    (53, "GND"),
    (54, "GPIO4"),
    (55, "GPIO14"),
    (56, "GPIO3"),
    (57, "SD_CLK"),
    (58, "GPIO2"),
    (59, "GND"),
    (60, "GND"),
    (61, "SD_DAT3"),
    (62, "SD_CMD"),
    (63, "SD_DAT0"),
    (64, "SD_DAT5"),
    (65, "GND"),
    (66, "GND"),
    (67, "SD_DAT1"),
    (68, "SD_DAT4"),
    (69, "SD_DAT2"),
    (70, "SD_DAT7"),
    (71, "GND"),
    (72, "SD_DAT6"),
    (73, "SD_VDD_OVERRIDE"),
    (74, "GND"),
    (75, "SD_PWR_ON"),
    (76, "VBAT"),
    (77, "5V"),
    (78, "GPIO_VREF"),
    (79, "5V"),
    (80, "SCL0"),
    (81, "5V"),
    (82, "SDA0"),
    (83, "5V"),
    (84, "CM5_3.3V"),
    (85, "5V"),
    (86, "CM5_3.3V"),
    (87, "5V"),
    (88, "CM5_1.8V"),
    (89, "WL_nDisable"),
    (90, "CM5_1.8V"),
    (91, "BT_nDisable"),
    (92, "PWR_Button"),
    (93, "nRPIBOOT"),
    (94, "CC1"),
    (95, "LED_nPWR"),
    (96, "CC2"),
    (97, "CAM_GPIO0"),
    (98, "GND"),
    (99, "PMIC_Enable"),
    (100, "CAM_GPIO1"),
    (101, "USB_OTG_ID"),
    (102, "PCIe_CLK_nREQ"),
    (103, "USB_N"),
    (104, "PCIE_nWAKE"),
    (105, "USB_P"),
    (106, "PCIE_PWR_EN"),
    (107, "GND"),
    (108, "GND"),
    (109, "PCIe_nRST"),
    (110, "PCIe_CLK_P"),
    (111, "VBUS_EN"),
    (112, "PCIe_CLK_N"),
    (113, "GND"),
    (114, "GND"),
    (115, "MIPI0_D0_N"),
    (116, "PCIe_RX_P"),
    (117, "MIPI0_D0_P"),
    (118, "PCIe_RX_N"),
    (119, "GND"),
    (120, "GND"),
    (121, "MIPI0_D1_N"),
    (122, "PCIe_TX_P"),
    (123, "MIPI0_D1_P"),
    (124, "PCIe_TX_N"),
    (125, "GND"),
    (126, "GND"),
    (127, "MIPI0_C_N"),
    (128, "USB3-0-RX_N"),
    (129, "MIPI0_C_P"),
    (130, "USB3-0-RX_P"),
    (131, "GND"),
    (132, "GND"),
    (133, "MIPI0_D2_N"),
    (134, "USB3-0-DP"),
    (135, "MIPI0_D2_P"),
    (136, "USB3-0-DM"),
    (137, "GND"),
    (138, "GND"),
    (139, "MIPI0_D3_N"),
    (140, "USB3-0-TX_N"),
    (141, "MIPI0_D3_P"),
    (142, "USB3-0-TX_P"),
    (143, "HDMI1_HOTPLUG"),
    (144, "GND"),
    (145, "HDMI1_SDA"),
    (146, "HDMI1_TX2_P"),
    (147, "HDMI1_SCL"),
    (148, "HDMI1_TX2_N"),
    (149, "HDMI1_CEC"),
    (150, "GND"),
    (151, "HDMI0_CEC"),
    (152, "HDMI1_TX1_P"),
    (153, "HDMI0_HOTPLUG"),
    (154, "HDMI1_TX1_N"),
    (155, "GND"),
    (156, "GND"),
    (157, "USB3-1-RX_N"),
    (158, "HDMI1_TX0_P"),
    (159, "USB3-1-RX_P"),
    (160, "HDMI1_TX0_N"),
    (161, "GND"),
    (162, "GND"),
    (163, "USB3-1-DP"),
    (164, "HDMI1_CLK_P"),
    (165, "USB3-1-DM"),
    (166, "HDMI1_CLK_N"),
    (167, "GND"),
    (168, "GND"),
    (169, "USB3-1-TX_N"),
    (170, "HDMI0_TX2_P"),
    (171, "USB3-1-TX_P"),
    (172, "HDMI0_TX2_N"),
    (173, "GND"),
    (174, "GND"),
    (175, "MIPI1_D0_N"),
    (176, "HDMI0_TX1_P"),
    (177, "MIPI1_D0_P"),
    (178, "HDMI0_TX1_N"),
    (179, "GND"),
    (180, "GND"),
    (181, "MIPI1_D1_N"),
    (182, "HDMI0_TX0_P"),
    (183, "MIPI1_D1_P"),
    (184, "HDMI0_TX0_N"),
    (185, "GND"),
    (186, "GND"),
    (187, "MIPI1_C_N"),
    (188, "HDMI0_CLK_P"),
    (189, "MIPI1_C_P"),
    (190, "HDMI0_CLK_N"),
    (191, "GND"),
    (192, "GND"),
    (193, "MIPI1_D2_N"),
    (194, "MIPI1_D3_N"),
    (195, "MIPI1_D2_P"),
    (196, "MIPI1_D3_P"),
    (197, "GND"),
    (198, "GND"),
    (199, "HDMI0_SDA"),
    (200, "HDMI0_SCL"),
];

const BLOCK_1_LEFT: [Group; 5] = [
    Group { title: "Power rails and supplies", pins: &[76, 77, 78, 79, 81, 83, 84, 85, 86, 87, 88, 90] },
    Group { title: "Ethernet", pins: &[3, 4, 5, 6, 9, 10, 11, 12, 15, 17, 18] },
    Group { title: "Fan", pins: &[16, 19] },
    Group { title: "ID EEPROM and ACT LED", pins: &[20, 21, 35, 36] },
    Group { title: "GND", pins: &[1, 2, 7, 8, 13, 14, 22, 23, 32, 33, 42, 43, 52, 53, 59, 60, 65, 66, 71, 74, 98] },
];

const BLOCK_1_RIGHT: [Group; 6] = [
    Group { title: "GPIO", pins: &[24, 25, 26, 27, 28, 29, 30, 31, 34, 37, 38, 39, 40, 41, 44, 45, 46, 47, 48, 49, 50, 51, 54, 55, 56, 58] },
    Group { title: "SD bus (CM5Lite only)", pins: &[57, 61, 62, 63, 64, 67, 68, 69, 70, 72, 73, 75] },
    Group { title: "I2C0", pins: &[80, 82] },
    Group { title: "Wireless disable", pins: &[89, 91] },
    Group { title: "USB-C CC", pins: &[94, 96] },
    Group { title: "System control", pins: &[92, 93, 95, 97, 99, 100] },
];

const BLOCK_2_LEFT: [Group; 5] = [
    Group { title: "PCIe", pins: &[102, 104, 106, 109, 110, 112, 116, 118, 122, 124] },
    Group { title: "USB3-0", pins: &[128, 130, 134, 136, 140, 142] },
    Group { title: "USB2", pins: &[101, 103, 105] },
    Group { title: "VBUS_EN", pins: &[111] },
    Group { title: "GND", pins: &[107, 108, 113, 114, 119, 120, 125, 126, 131, 132, 137, 138, 144, 150, 155, 156, 161, 162, 167, 168, 173, 174, 179, 180, 185, 186, 191, 192, 197, 198] },
];

const BLOCK_2_RIGHT: [Group; 5] = [
    Group { title: "HDMI0", pins: &[151, 153, 170, 172, 176, 178, 182, 184, 188, 190, 199, 200] },
    Group { title: "HDMI1", pins: &[143, 145, 146, 147, 148, 149, 152, 154, 158, 160, 164, 166] },
    Group { title: "MIPI0", pins: &[115, 117, 121, 123, 127, 129, 133, 135, 139, 141] },
    Group { title: "MIPI1", pins: &[175, 177, 181, 183, 187, 189, 193, 194, 195, 196] },
    Group { title: "USB3-1", pins: &[157, 159, 163, 165, 169, 171] },
];

const BLOCKS: [Block; 2] = [
    Block {
        title: "CM5 pins 1-100",
        note: Some("SD bus 57, 61-64, 67-70, 72-73, 75: CM5Lite only"),
        left: &BLOCK_1_LEFT,
        right: &BLOCK_1_RIGHT,
    },
    Block { title: "CM5 pins 101-200", note: None, left: &BLOCK_2_LEFT, right: &BLOCK_2_RIGHT },
];

const ROW_MIL: i64 = 100;
const HEADER_MIL: i64 = 400;
const BACK_MARGIN_MIL: i64 = 100;
const BLOCK_GAP_MIL: i64 = 400;
const CENTRE_GAP_MIL: i64 = 200;
const TEXT_MARGIN_MIL: i64 = 100;
const PIN_LENGTH_MIL: i64 = 200;
const CHAR_MIL: i64 = TEXT_H * 6 / 10 / 25_400 + 1;
const NAME_GAP_MIL: i64 = 70;

fn name_of(number: u16) -> &'static str {
    PIN_NAMES[(number - 1) as usize].1
}

fn electrical(number: u16) -> PinType {
    match number {
        84 | 86 | 88 | 90 => PinType::PowerOutput,
        16 | 20 | 73 | 92 | 93 | 99 | 101 | 102 | 116 | 118 | 128 | 130 | 143 | 149 | 151 | 153 | 157 | 159 => PinType::Input,
        15 | 17 | 21 | 75 | 95 | 109 | 110 | 111 | 112 | 122 | 124 | 140 | 142 | 146 | 148 | 152 | 154 | 158 | 160 | 164 | 166 | 169 | 170 | 171 | 172 | 176 | 178 | 182 | 184 | 188 | 190 => PinType::Output,
        18 | 24..=31 | 34..=41 | 44..=51 | 54..=56 | 58 | 80 | 82 | 89 | 91 | 97 | 100 | 145 | 147 | 199 | 200 => PinType::Io,
        19 => PinType::OpenCollector,
        76 | 77 | 78 | 79 | 81 | 83 | 85 | 87 => PinType::Power,
        _ if name_of(number) == "GND" => PinType::Power,
        _ => PinType::Passive,
    }
}

fn round_up_100(v: i64) -> i64 {
    (v + 99) / 100 * 100
}

fn rows(groups: &[Group]) -> i64 {
    groups.iter().map(|g| g.pins.len() as i64).sum::<i64>() + groups.len().saturating_sub(1) as i64
}

pub(super) fn group_metadata() -> Value {
    let groups = |groups: &[Group]| groups.iter().map(|g| json!({"title": g.title, "pins": g.pins})).collect::<Vec<Value>>();
    Value::Array(BLOCKS.iter().map(|b| json!({"block": b.title, "left": groups(b.left), "right": groups(b.right)})).collect())
}

pub(super) fn symbol() -> Symbol {
    let max_chars = |sides: [&[Group]; 2]| {
        sides
            .into_iter()
            .flat_map(|groups| groups.iter())
            .flat_map(|g| g.pins.iter())
            .map(|&n| name_of(n).chars().count() as i64)
            .max()
            .unwrap_or(0)
    };
    let left_chars = BLOCKS.iter().map(|b| max_chars([b.left, &[]])).max().unwrap_or(0);
    let right_chars = BLOCKS.iter().map(|b| max_chars([b.right, &[]])).max().unwrap_or(0);
    let header_chars = BLOCKS
        .iter()
        .flat_map(|b| std::iter::once(b.title).chain(b.note))
        .map(|t| t.chars().count() as i64)
        .max()
        .unwrap_or(0);
    let left_depth = NAME_GAP_MIL + left_chars * CHAR_MIL;
    let right_depth = NAME_GAP_MIL + right_chars * CHAR_MIL;
    let half_width = round_up_100((left_depth + right_depth + CENTRE_GAP_MIL + 1) / 2)
        .max(round_up_100((header_chars * CHAR_MIL + 2 * TEXT_MARGIN_MIL + 1) / 2))
        .max(300);
    let height_of = |b: &Block| HEADER_MIL + ROW_MIL * (rows(b.left).max(rows(b.right)) - 1) + BACK_MARGIN_MIL;
    let total = BLOCKS.iter().map(&height_of).sum::<i64>() + BLOCK_GAP_MIL * (BLOCKS.len() as i64 - 1);
    let first_top = ((total + 199) / 200) * 100;
    let mut top = first_top;
    let mut pins = vec![];
    let mut shapes = vec![];
    for block in &BLOCKS {
        let bottom = top - height_of(block);
        shapes.push(Shape::Rect {
            a: mils(-half_width as f64, top as f64),
            b: mils(half_width as f64, bottom as f64),
            width: LINE,
            filled: false,
        });
        shapes.push(Shape::Text(Text {
            at: mils(0.0, (top - 100) as f64),
            text: block.title.into(),
            size: TEXT_H,
            angle: 0.0,
            justify: Justify::MiddleCentre,
            font: Default::default(),
        }));
        if let Some(note) = block.note {
            shapes.push(Shape::Text(Text {
                at: mils(0.0, (top - 220) as f64),
                text: note.into(),
                size: TEXT_H,
                angle: 0.0,
                justify: Justify::MiddleCentre,
                font: Default::default(),
            }));
        }
        let mut put = |groups: &[Group], left: bool| {
            let mut row = 0i64;
            for (gi, group) in groups.iter().enumerate() {
                if gi > 0 {
                    row += 1;
                }
                for &n in group.pins {
                    let y = top - HEADER_MIL - ROW_MIL * row;
                    let (x, angle) = if left { (-half_width as f64, 180.0) } else { (half_width as f64, 0.0) };
                    let number = n.to_string();
                    let mut p = pin(&number, name_of(n), mils(x, y as f64), angle, mil(PIN_LENGTH_MIL as f64));
                    p.electrical = electrical(n);
                    pins.push(p);
                    row += 1;
                }
            }
        };
        put(block.left, true);
        put(block.right, false);
        top = bottom - BLOCK_GAP_MIL;
    }
    let mut s = Symbol { pins, shapes, ..Default::default() };
    label(&mut s, (first_top + 250) as f64);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_two_hundred_pins_are_numbered_once_and_named_as_given() {
        for (i, &(number, name)) in PIN_NAMES.iter().enumerate() {
            assert_eq!(number as usize, i + 1, "pin table order");
            assert!(!name.is_empty());
        }
        let s = symbol();
        assert_eq!(s.pins.len(), 200);
        let mut seen = std::collections::HashSet::new();
        for p in &s.pins {
            let n: u16 = p.number.parse().expect("pin numbers are 1..200");
            assert!(seen.insert(n), "pin {n} appears twice");
            assert_eq!(p.name, name_of(n), "pin {n} name");
            assert!(!p.hidden);
            assert_eq!(p.at.x % 25_400, 0);
            assert_eq!(p.at.y % 25_400, 0);
            assert_eq!(p.hot().x % 25_400, 0);
            assert_eq!(p.hot().y % 25_400, 0);
        }
        for n in 1..=200u16 {
            assert!(seen.contains(&n), "pin {n} is missing");
        }
        let count = |name: &str| s.pins.iter().filter(|p| p.name == name).count();
        assert_eq!(count("GND"), 51);
        assert_eq!(count("5V"), 6);
        assert_eq!(count("CM5_3.3V"), 2);
        assert_eq!(count("CM5_1.8V"), 2);
        assert_eq!(count("Fan_Tacho"), 1);
        assert_eq!(count("Fan_PWM"), 1);
        let names: Vec<_> = s.pins.iter().map(|p| (p.number.as_str(), p.name.as_str())).collect();
        for (number, name) in [
            ("4", "Ethernet_Pair1_P"),
            ("16", "Fan_Tacho"),
            ("19", "Fan_PWM"),
            ("20", "EEPROM_nWP"),
            ("35", "ID_SC"),
            ("57", "SD_CLK"),
            ("73", "SD_VDD_OVERRIDE"),
            ("75", "SD_PWR_ON"),
            ("78", "GPIO_VREF"),
            ("80", "SCL0"),
            ("82", "SDA0"),
            ("89", "WL_nDisable"),
            ("91", "BT_nDisable"),
            ("94", "CC1"),
            ("96", "CC2"),
            ("104", "PCIE_nWAKE"),
            ("106", "PCIE_PWR_EN"),
            ("109", "PCIe_nRST"),
            ("112", "PCIe_CLK_N"),
            ("128", "USB3-0-RX_N"),
            ("134", "USB3-0-DP"),
            ("143", "HDMI1_HOTPLUG"),
            ("194", "MIPI1_D3_N"),
            ("195", "MIPI1_D2_P"),
            ("199", "HDMI0_SDA"),
            ("200", "HDMI0_SCL"),
        ] {
            assert!(names.contains(&(number, name)), "pin {number} should be {name}");
        }
    }

    #[test]
    fn pins_are_grouped_by_connector_and_function() {
        let mut seen = std::collections::HashSet::new();
        for (bi, block) in BLOCKS.iter().enumerate() {
            assert!(!block.title.is_empty());
            for groups in [block.left, block.right] {
                for group in groups {
                    assert!(!group.title.is_empty());
                    assert!(!group.pins.is_empty());
                    assert!(group.pins.windows(2).all(|w| w[0] < w[1]), "{} pins must stay in numeric order", group.title);
                    for &n in group.pins {
                        assert!(seen.insert(n), "pin {n} is in more than one group");
                        let wanted = if bi == 0 { 1..=100 } else { 101..=200 };
                        assert!(wanted.contains(&n), "pin {n} is in the wrong connector block");
                    }
                }
            }
        }
        for n in 1..=200u16 {
            assert!(seen.contains(&n), "pin {n} is missing from the groups");
        }
        let s = symbol();
        let pin = |n: u16| s.pins.iter().find(|p| p.number == n.to_string()).unwrap();
        let mil = |c: i64| c / 25_400;
        let lowest_first = (1..=100u16).map(|n| pin(n).at.y).min().unwrap();
        let highest_second = (101..=200u16).map(|n| pin(n).at.y).max().unwrap();
        assert!(lowest_first > highest_second, "pins 1-100 sit above pins 101-200");
        for block in &BLOCKS {
            for groups in [block.left, block.right] {
                let mut previous = None;
                for group in groups {
                    let ys: Vec<i64> = group.pins.iter().map(|&n| mil(pin(n).at.y)).collect();
                    if let Some(last) = previous {
                        assert_eq!(ys[0], last - 200, "{} should have a row gap after the previous group", group.title);
                    }
                    for w in ys.windows(2) {
                        assert_eq!(w[0] - w[1], 100, "{} pins should be contiguous", group.title);
                    }
                    previous = ys.last().copied();
                }
            }
        }
        let sd = BLOCK_1_RIGHT.iter().find(|g| g.pins.contains(&57)).unwrap();
        assert_eq!(sd.pins, &[57, 61, 62, 63, 64, 67, 68, 69, 70, 72, 73, 75][..]);
        assert!(sd.title.contains("CM5Lite"));
    }

    #[test]
    fn electrical_roles_follow_pin_descriptions() {
        use PinType::*;
        let s = symbol();
        let pin = |n: u16| s.pins.iter().find(|p| p.number == n.to_string()).unwrap();
        let expect = |numbers: &[u16], kind: PinType, what: &str| {
            for &n in numbers {
                assert_eq!(pin(n).electrical, kind, "{what}: pin {n}");
            }
        };
        expect(&[84, 86, 88, 90], PowerOutput, "rail outputs");
        expect(&[76, 77, 78, 79, 81, 83, 85, 87], Power, "supply inputs");
        for p in &s.pins {
            if p.name == "GND" {
                assert_eq!(p.electrical, Power, "GND pin {}", p.number);
            }
        }
        expect(&[19], OpenCollector, "open drain output");
        let inputs = [16, 20, 73, 92, 93, 99, 101, 102, 116, 118, 128, 130, 143, 149, 151, 153, 157, 159];
        expect(&inputs, Input, "documented inputs");
        let outputs = [15, 17, 21, 75, 95, 109, 110, 111, 112, 122, 124, 140, 142, 146, 148, 152, 154, 158, 160, 164, 166, 169, 170, 171, 172, 176, 178, 182, 184, 188, 190];
        expect(&outputs, Output, "documented outputs");
        let io = [18, 24, 25, 26, 27, 28, 29, 30, 31, 34, 35, 36, 37, 38, 39, 40, 41, 44, 45, 46, 47, 48, 49, 50, 51, 54, 55, 56, 58, 80, 82, 89, 91, 97, 100, 145, 147, 199, 200];
        expect(&io, Io, "GPIO and bidirectional pins");
        let passive = [3, 4, 5, 6, 9, 10, 11, 12, 57, 61, 62, 63, 64, 67, 68, 69, 70, 72, 94, 96, 103, 104, 105, 106, 115, 117, 121, 123, 127, 129, 133, 134, 135, 136, 139, 141, 163, 165, 175, 177, 181, 183, 187, 189, 193, 194, 195, 196];
        expect(&passive, Passive, "ambiguous direction");
        let mut seen = std::collections::BTreeSet::new();
        for list in [&inputs[..], &outputs[..], &io[..], &passive[..]] {
            for &n in list {
                assert!(seen.insert(n), "pin {n} has more than one role");
            }
        }
        for n in [84, 86, 88, 90, 76, 77, 78, 79, 81, 83, 85, 87, 19] {
            assert!(seen.insert(n), "pin {n} has more than one role");
        }
        for p in &s.pins {
            if p.name == "GND" {
                assert!(seen.insert(p.number.parse().unwrap()), "GND pin {} has more than one role", p.number);
            }
        }
        assert_eq!(seen.len(), 200, "every pin has exactly one documented role");
        assert_eq!(inputs.len(), 18);
        assert_eq!(outputs.len(), 31);
        assert_eq!(io.len(), 39);
        assert_eq!(passive.len(), 48);
    }

    #[test]
    fn pin_labels_do_not_overlap() {
        type Box_ = (f64, f64, f64, f64);
        let hit = |a: &Box_, b: &Box_| a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3;
        let sym = symbol();
        let text_h = TEXT_H as f64 / 1e6;
        let mm = |c: i64| c as f64 / 1e6;
        let (mut numbers, mut names): (Vec<(String, Box_)>, Vec<(String, Box_)>) = (vec![], vec![]);
        for pin in &sym.pins {
            let (body, hot) = (pin.at, pin.hot());
            let (mx, my) = (mm((body.x + hot.x) / 2), mm((body.y + hot.y) / 2));
            let w = pin.number.chars().count() as f64 * 0.6 * text_h;
            numbers.push((pin.number.clone(), (mx - w / 2.0, my + 0.254, mx + w / 2.0, my + 0.254 + text_h)));
            if let Some(l) = coppercraft_model::sch::pin_label(&sym, pin, &Default::default()) {
                let len = l.text.chars().count() as f64 * 0.6 * text_h;
                let (x, y) = (mm(l.at.x), mm(l.at.y));
                let up = l.anchor.0 == 0.0;
                names.push((
                    l.text.clone(),
                    if l.angle == 0.0 {
                        let (x0, x1) = if up { (x, x + len) } else { (x - len, x) };
                        (x0, y - text_h / 2.0, x1, y + text_h / 2.0)
                    } else {
                        let (y0, y1) = if up { (y, y + len) } else { (y - len, y) };
                        (x - text_h / 2.0, y0, x + text_h / 2.0, y1)
                    },
                ));
            }
        }
        for (what, list) in [("number", &numbers), ("name", &names)] {
            for (i, a) in list.iter().enumerate() {
                for b in list[i + 1..].iter() {
                    assert!(!hit(&a.1, &b.1), "pin {what}s {} and {} overlap", a.0, b.0);
                }
            }
        }
    }
}
