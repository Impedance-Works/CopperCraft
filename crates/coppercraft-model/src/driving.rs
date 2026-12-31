//! Driving dimensions: a [`Dimension`] tied to a board outline edge and the centre of a part. It
//! measures the horizontal or vertical distance between them; setting its value moves the part
//! along the same side of the edge, and moving the part by hand makes the dimension follow it.

use crate::Id;
use crate::dimension::{Dimension, Drive, DriveAxis};
use crate::pcb;
use coppercraft_geom::{Coord, Point, pt};

/// How far apart two target positions may be and still count as the same (1 micron).
const SAME: Coord = 1_000;

impl DriveAxis {
    pub fn name(self) -> &'static str {
        match self {
            DriveAxis::Horizontal => "horizontal",
            DriveAxis::Vertical => "vertical",
        }
    }

    pub fn parse(s: &str) -> Option<DriveAxis> {
        match s.trim().to_ascii_lowercase().as_str() {
            "horizontal" | "x" | "h" => Some(DriveAxis::Horizontal),
            "vertical" | "y" | "v" => Some(DriveAxis::Vertical),
            _ => None,
        }
    }

    pub fn coord(self, p: Point) -> Coord {
        match self {
            DriveAxis::Horizontal => p.x,
            DriveAxis::Vertical => p.y,
        }
    }

    fn points(self, edge: Coord, centre: Point) -> (Point, Point) {
        match self {
            DriveAxis::Horizontal => (pt(edge, centre.y), centre),
            DriveAxis::Vertical => (pt(centre.x, edge), centre),
        }
    }
}

impl Drive {
    /// The edge's coordinate along the drive axis, or why the edge is gone or wrong.
    pub fn edge_coord(&self, outline: &[pcb::Edge]) -> Result<Coord, String> {
        if outline.is_empty() {
            return Err(format!("the board has no outline, so its {} edge is gone: draw one with pcb.outline.rect, or delete the dimension", self.axis.name()));
        }
        let Some(edge) = outline.get(self.edge) else {
            return Err(format!("board edge {} is gone (the outline has {} edges): delete the dimension or redraw the outline", self.edge, outline.len()));
        };
        match edge {
            pcb::Edge::Line { a, b } if self.axis == DriveAxis::Horizontal && a.x == b.x => Ok(a.x),
            pcb::Edge::Line { a, b } if self.axis == DriveAxis::Vertical && a.y == b.y => Ok(a.y),
            pcb::Edge::Line { .. } if self.axis == DriveAxis::Horizontal => Err(format!("board edge {} is not vertical, so it has no horizontal distance: pick a vertical edge or place the dimension again", self.edge)),
            pcb::Edge::Line { .. } => Err(format!("board edge {} is not horizontal, so it has no vertical distance: pick a horizontal edge or place the dimension again", self.edge)),
            pcb::Edge::Arc { .. } => Err(format!("board edge {} is a round arc: pick a straight edge or place the dimension again", self.edge)),
        }
    }
}

impl Dimension {
    pub fn is_driving(&self) -> bool {
        self.drive.is_some()
    }

    /// Why the part or edge it needs is gone, if either is.
    pub fn drive_broken(&self, b: &pcb::Board) -> Option<String> {
        let drive = self.drive.as_ref()?;
        if !b.components.iter().any(|c| c.id == drive.component) {
            return Some(format!("its part (id {}) is gone: delete the dimension or update the PCB from the schematic", drive.component.0));
        }
        let edge = match drive.edge_coord(&b.outline) {
            Ok(c) => c,
            Err(e) => return Some(e),
        };
        if self.points.len() < 2 {
            return Some("the driving dimension lost its measured points: delete it and place it again".into());
        }
        if drive.axis.coord(self.points[0]) != edge {
            return Some(format!("board edge {} has moved or changed since the dimension was placed: delete the dimension or place it again", drive.edge));
        }
        None
    }

    /// Why it cannot hold now: its part is locked, or another driving dimension on the same part
    /// and axis has its own target.
    pub fn drive_impossible(&self, b: &pcb::Board) -> Option<String> {
        let drive = self.drive.as_ref()?;
        if self.drive_broken(b).is_some() {
            return None;
        }
        let part = b.components.iter().find(|c| c.id == drive.component)?;
        if part.locked {
            return Some(format!("{} is locked: unlock it first with pcb.unlock {{\"designators\": [\"{}\"]}}", part.designator, part.designator));
        }
        let target = drive.axis.coord(self.points[1]);
        for it in &b.items {
            let pcb::Kind::Dimension(other) = &it.kind else { continue };
            let Some(od) = &other.drive else { continue };
            if od.component != drive.component || od.axis != drive.axis || other.drive_broken(b).is_some() || other.points.len() < 2 {
                continue;
            }
            if (od.axis.coord(other.points[1]) - target).abs() > SAME || od.edge != drive.edge {
                return Some(format!(
                    "{} has another driving {} dimension (id {}) with its own value, so both cannot hold: delete one (edit.delete) or move the part by hand, then set the value again",
                    part.designator, drive.axis.name(), it.id.0
                ));
            }
        }
        None
    }

    /// Anything wrong with a driving dimension: gone part or edge, locked part, or conflicting
    /// driving dimensions.
    pub fn drive_problem(&self, b: &pcb::Board) -> Option<String> {
        self.drive_broken(b).or_else(|| self.drive_impossible(b))
    }
}

impl pcb::Board {
    /// Make the driving dimensions of `component` show where the part is now, unless their edge
    /// is gone or has moved.
    pub fn sync_driving_dimensions(&mut self, component: Id) {
        let Some(centre) = self.components.iter().find(|c| c.id == component).map(|c| c.placement.at) else { return };
        for item in &mut self.items {
            let pcb::Kind::Dimension(d) = &mut item.kind else { continue };
            let Some(drive) = d.drive.as_ref() else { continue };
            if drive.component != component || d.points.len() < 2 {
                continue;
            }
            let Ok(edge) = drive.edge_coord(&self.outline) else { continue };
            if drive.axis.coord(d.points[0]) != edge {
                continue;
            }
            let (p0, p1) = drive.axis.points(edge, centre);
            d.points = vec![p0, p1];
        }
    }

    /// Every driving dimension that is broken or impossible, with why.
    pub fn driving_issues(&self) -> Vec<(Id, String)> {
        self.items.iter().filter_map(|it| match &it.kind {
            pcb::Kind::Dimension(d) => d.drive_problem(self).map(|why| (it.id, why)),
            _ => None,
        }).collect()
    }
}
