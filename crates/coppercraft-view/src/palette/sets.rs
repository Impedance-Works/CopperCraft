//! The four sets, as data.

use super::{LayerColors, MarkColors, Palette};

/// The colours the board editor has always had.
pub(super) static CLASSIC: Palette = Palette {
    workspace: 0x1C1C1C,
    grid: [0x262626, 0x323232],
    // The board shape, dark against the lighter workspace. Its cutouts are open to the workspace.
    board: 0x000000,
    edge: 0x5A5A5A,
    hole: 0x404040,
    // About what the pours of the other layers add up to, so dimmed tracks read as faded and not as
    // dark holes in them.
    dimmed: [0x484848, 0x000000],
    pour: None,
    selected: 0x00B4FF,
    unrouted: 0xE8E8B0,
    marks: MarkColors { rule: 0x30FF70, thermal: 0x8AD8FE, open: 0xFFC773, ground: 0x161B22 },
    layers: LayerColors {
        outer: [0xFF0000, 0x0000FF],
        mid: &[0xBC8E00, 0x70DBFA, 0x00CC66, 0x9966FF, 0x00FFFF, 0x800080, 0xFF00FF, 0x808000],
        plane: &[0x008000, 0x800000, 0x808000, 0x008080],
        mech: &[
            0xFF00FF, 0x800080, 0x008000, 0x808000, 0xFF6600, 0x0080FF, 0x00FF80, 0xFFAAFF, 0xB0B000, 0x80FFFF, 0x6699FF, 0xFF9999, 0xCC66FF, 0x99FF66, 0x00CCCC, 0xFFCC66,
        ],
        overlay: [0xFFFF00, 0x808000],
        paste: [0x808080, 0x800000],
        solder: [0x800080, 0xFF00FF],
        keep_out: 0xFF00FF,
        drill_guide: 0x800000,
        drill_drawing: 0xFF002A,
        multi: 0xC0C0C0,
    },
};

/// Dark slate.
pub(super) static COPPER_TEAL: Palette = Palette {
    workspace: 0x14171C,
    grid: [0x1D2128, 0x282D36],
    board: 0x1F242B,
    edge: 0xC9B79C,
    hole: 0x14171C,
    dimmed: [0x2F3B43, 0x1F242B],
    pour: Some([0.42, 0.08]),
    selected: 0x25DDFD,
    unrouted: 0xFEE73F,
    marks: MarkColors { rule: 0xFF388E, thermal: 0xFF388E, open: 0xFF388E, ground: 0x14171C },
    layers: LayerColors {
        outer: [0xEE9020, 0x419C9D],
        mid: &[0xC0EAA3, 0x9C83FA, 0x668000, 0xE00000, 0x0073BF, 0xFFA6ED, 0x9E7267, 0xFFB8A6],
        plane: &[0x00BF00, 0xBF1DBF, 0x9E5F00, 0x138054],
        mech: &[
            0x6A7560, 0xFF00FF, 0x4570E6, 0xFF0000, 0x00CC52, 0x0087E0, 0xFFC9A6, 0x00BF26, 0x9E6772, 0x9E5F00, 0xFFA6C9, 0xBF9F1D, 0x009E9E, 0xA292E0, 0xA6FFB8, 0x644DFF,
        ],
        overlay: [0xFAF9F1, 0x8F8A80],
        paste: [0xE000E0, 0xE0002D],
        solder: [0x226EE0, 0xA0E000],
        keep_out: 0x53C66A,
        drill_guide: 0xB8A6FF,
        drill_drawing: 0x00E6A8,
        multi: 0x6C737C,
    },
};

/// Dark plum.
pub(super) static MINT_PLUM: Palette = Palette {
    workspace: 0x19151D,
    grid: [0x221D27, 0x2E2836],
    board: 0x261F2D,
    edge: 0xCBB7D6,
    hole: 0x19151D,
    dimmed: [0x3C2F3F, 0x261F2D],
    pour: Some([0.42, 0.08]),
    selected: 0xFFFFFF,
    unrouted: 0xF7EB30,
    marks: MarkColors { rule: 0xEA596E, thermal: 0xEA596E, open: 0xEA596E, ground: 0x19151D },
    layers: LayerColors {
        outer: [0x75E8A6, 0xB1659E],
        mid: &[0xD7A22F, 0x668EF3, 0x008000, 0x008080, 0x806E53, 0xFF6600, 0x26D4FF, 0xFFB8A6],
        plane: &[0x939E67, 0xA826FF, 0x67679E, 0x00BF00],
        mech: &[
            0x75688A, 0x99FF00, 0xFF9900, 0x66E0FF, 0x008033, 0xAD5C00, 0xFFA6FF, 0x007E9E, 0x806E53, 0x00E0B4, 0xCC00FF, 0x9E9E00, 0x92A2E0, 0xFFB8A6, 0xFFEDA6, 0x8C7000,
        ],
        overlay: [0xBCBCBC, 0x92889B],
        paste: [0xE02D00, 0x008080],
        solder: [0xFF9900, 0x8CFF66],
        keep_out: 0x868613,
        drill_guide: 0x0066FF,
        drill_drawing: 0x26D4FF,
        multi: 0x7A6C85,
    },
};

/// A light board, for a bright room.
pub(super) static DAYLIGHT: Palette = Palette {
    workspace: 0xD5D9DD,
    grid: [0xC8CDD2, 0xB4BAC1],
    board: 0xFAF9F5,
    edge: 0x4B5563,
    hole: 0xFAF9F5,
    dimmed: [0xDEE1DE, 0xFAF9F5],
    pour: Some([0.42, 0.08]),
    selected: 0x4B25CA,
    unrouted: 0x090607,
    marks: MarkColors { rule: 0x5C0001, thermal: 0x5C0001, open: 0x5C0001, ground: 0xD5D9DD },
    layers: LayerColors {
        outer: [0x804002, 0x105E72],
        mid: &[0x838100, 0x9963D5, 0x004C1F, 0xAD7171, 0x8C155D, 0x008C70, 0x4C4732, 0xAD721A],
        plane: &[0x1C8C00, 0x3D89CC, 0x3D004C, 0x5B5B8C],
        mech: &[
            0xA3ABB5, 0xFF4D4D, 0x004C00, 0xD0006F, 0xAD6800, 0xAD4584, 0x7B8C38, 0x466B6B, 0x3D004C, 0x4C4232, 0xAD2300, 0xAD7D71, 0x7D71AD, 0x158C5D, 0x6B464D, 0x4584AD,
        ],
        overlay: [0x1C293C, 0x8B9199],
        paste: [0xAD1A55, 0x8C8C00],
        solder: [0x3D4C00, 0xB35900],
        keep_out: 0x138658,
        drill_guide: 0x0077B3,
        drill_drawing: 0xAD7D71,
        multi: 0x727B82,
    },
};
