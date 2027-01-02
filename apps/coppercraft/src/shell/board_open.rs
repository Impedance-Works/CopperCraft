//! Opening a large board without freezing the window. Before a board can be drawn its copper is
//! cut into triangles and its ratsnest worked out, which takes seconds on a board with many
//! planes. A board that heavy is prepared on its own thread while the canvas says "Opening
//! <name>…"; a small board, and an edit to the board on screen, is prepared in the frame.

use super::jobs::Job;
use crate::view::BoardCache;
use coppercraft_model::pcb;

/// The ratsnest kept by the shell: the board it is of, its lines, and what a drag reuses.
pub(super) type Rats = coppercraft_drc::LiveRats;

/// What the thread sends back: the cache, and the ratsnest when it is shown.
type Built = (BoardCache, Option<Rats>);

/// Boards of at least this [`weight`] open in the background: about a fifth of a second of work.
const HEAVY: usize = 60_000;

pub(super) struct BoardOpen {
    heavy: usize,
    /// The key of the cache being built, and where it arrives.
    job: Option<(u64, Job<Built>)>,
    /// The board drawn last, by id, and the frame that drew it.
    drawn: Option<(u64, u64)>,
    /// The frame a canvas last asked for the board being opened.
    asked: u64,
}

impl Default for BoardOpen {
    fn default() -> Self {
        Self { heavy: HEAVY, job: None, drawn: None, asked: 0 }
    }
}

/// How much there is to prepare: every primitive, and every corner of the poured copper.
fn weight(b: &pcb::Board) -> usize {
    let corners = |k: &pcb::Kind| match k {
        pcb::Kind::Pour(p) => p.fill.iter().map(|f| f.outline.len() + f.holes.iter().map(Vec::len).sum::<usize>()).sum(),
        pcb::Kind::Region { polygon, .. } => polygon.outline.len(),
        _ => 1,
    };
    b.items.iter().map(|i| corners(&i.kind)).sum::<usize>() + b.components.iter().flat_map(|c| &c.footprint.items).map(|i| corners(&i.kind)).sum::<usize>()
}

/// Whether preparing a board is felt: an edit that only looks nicer drawn twice is drawn once.
pub(super) fn heavy(b: &pcb::Board) -> bool {
    weight(b) >= HEAVY
}

/// The main window's frame number: every window is drawn in its frames.
fn frame(ctx: &egui::Context) -> u64 {
    ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT)
}

impl BoardOpen {
    /// Whether a canvas waits for a board being opened in the background (timing and screenshot
    /// runs wait too). In 3D, or on another document, no canvas asks for it, so it is not waited for.
    pub(super) fn busy(&self, ctx: &egui::Context) -> bool {
        self.job.is_some() && self.asked + 1 >= frame(ctx)
    }

    /// The board is still on screen in another view (3D): an edit to it is then prepared in the
    /// frame that shows it in 2D again.
    pub(super) fn keep(&mut self, board: u64, ctx: &egui::Context) {
        if let Some((_, at)) = self.drawn.as_mut().filter(|d| d.0 == board) {
            *at = frame(ctx);
        }
    }

    /// The board drawn last, by id.
    pub(super) fn last(&self) -> Option<u64> {
        self.drawn.map(|d| d.0)
    }

    /// Make `cache` the one for `key`: `Some(rebuilt)` once it is, `None` while a heavy board is
    /// still being opened (draw [`notice`] instead of the board). `shown` is `board` as the canvas
    /// draws it. `rats` is given when the ratsnest is shown: what to fill in, and the copper layers that
    /// are not drawn, on which its lines do not end.
    pub(super) fn ready(&mut self, cache: &mut BoardCache, rats: Option<(&mut Rats, &[pcb::Layer])>, ctx: &egui::Context, key: u64, board: &pcb::Board, shown: &pcb::Board) -> Option<bool> {
        self.asked = frame(ctx);
        let ready = self.prepare(cache, rats, ctx, key, board, shown);
        if ready.is_some() {
            self.job = None;
            self.drawn = Some((board.id.0, frame(ctx)));
        }
        ready
    }

    fn prepare(&mut self, cache: &mut BoardCache, rats: Option<(&mut Rats, &[pcb::Layer])>, ctx: &egui::Context, key: u64, board: &pcb::Board, shown: &pcb::Board) -> Option<bool> {
        if cache.fits(key, shown) {
            return Some(false);
        }
        if let Some((_, job)) = self.job.as_mut().filter(|j| j.0 == key) {
            return job.poll_done().map(|built| match built {
                Ok((built, lines)) => {
                    *cache = built;
                    if let (Some((rats, _)), Some(lines)) = (rats, lines) {
                        *rats = lines;
                    }
                    true
                }
                // Do the work here, where a failure is seen.
                Err(_) => cache.update(key, shown),
            });
        }
        // An edit to the board on screen is drawn in its own frame, never blanked.
        let on_screen = self.drawn.is_some_and(|(id, at)| id == board.id.0 && at + 1 >= frame(ctx));
        if on_screen || weight(shown) < self.heavy {
            return Some(cache.update(key, shown));
        }
        let (drawn, whole) = (shown.clone(), rats.map(|(_, hidden)| (board.clone(), hidden.to_vec())));
        let work = move |_: &super::jobs::Worker<Built>| {
            // The ratsnest is one long sum on one core: work it out beside the cache.
            let (built, lines) = std::thread::scope(|scope| {
                let lines = scope.spawn(|| whole.as_ref().map(|(b, hidden)| Rats::of_hiding(b, hidden)));
                (BoardCache::build(key, &drawn), lines.join().ok().flatten())
            });
            (built, lines)
        };
        self.job = Some((key, Job::start(&format!("Opening {}", board.name), ctx, work)));
        None
    }
}

/// "Opening <name>…" in the middle of the canvas, with a spinner, while the board is prepared.
pub(super) fn notice(ui: &egui::Ui, canvas: egui::Rect, name: &str) {
    let p = ui.painter_at(canvas);
    let text = p.layout_no_wrap(format!("Opening {name}…"), egui::FontId::proportional(14.0), egui::Color32::from_gray(0xDF));
    let size = text.size() + egui::vec2(16.0 + 10.0, 0.0);
    let at = canvas.center() - size / 2.0;
    p.rect_filled(egui::Rect::from_min_size(at, size).expand2(egui::vec2(14.0, 10.0)), 6.0, egui::Color32::from_gray(0x2C));
    egui::Spinner::new().paint_at(ui, egui::Rect::from_min_size(at + egui::vec2(0.0, (size.y - 16.0) / 2.0), egui::Vec2::splat(16.0)));
    p.galley(at + egui::vec2(26.0, 0.0), text, egui::Color32::from_gray(0xDF));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A board with two pads of one net, so it has a ratsnest line.
    fn board() -> pcb::Board {
        let mut s = coppercraft_engine::session();
        for (command, params) in [
            ("project.new", serde_json::json!({"name": "T"})),
            ("pcb.board.add", serde_json::json!({"name": "B"})),
            ("pcb.place.pad", serde_json::json!({"at": ["1mm", "1mm"], "net": "A"})),
            ("pcb.place.pad", serde_json::json!({"at": ["9mm", "1mm"], "net": "A"})),
        ] {
            s.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        pcb::Board::clone(&s.project.boards[0])
    }

    /// Ask for the board until it is there.
    fn wait(open: &mut BoardOpen, cache: &mut BoardCache, rats: &mut Rats, ctx: &egui::Context, key: u64, b: &pcb::Board) -> bool {
        let start = std::time::Instant::now();
        loop {
            if let Some(rebuilt) = open.ready(cache, Some((rats, &[])), ctx, key, b, b) {
                return rebuilt;
            }
            assert!(start.elapsed().as_secs() < 30, "the board never opened");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn a_heavy_board_opens_in_the_background_and_an_edit_to_it_does_not() {
        let (b, ctx) = (board(), egui::Context::default());
        let (mut cache, mut rats): (BoardCache, Rats) = Default::default();
        // A light board is ready in the same frame.
        let mut open = BoardOpen::default();
        assert_eq!(open.ready(&mut cache, Some((&mut rats, &[])), &ctx, 1, &b, &b), Some(true));
        assert!(!open.busy(&ctx) && rats.lines().is_none(), "the canvas works a light board's ratsnest out itself");
        // Made heavy, it is not ready at once, and the window keeps running until it is.
        let (mut cache, mut open) = (BoardCache::default(), BoardOpen { heavy: 0, ..Default::default() });
        assert_eq!(open.ready(&mut cache, Some((&mut rats, &[])), &ctx, 1, &b, &b), None);
        assert!(open.busy(&ctx));
        assert!(wait(&mut open, &mut cache, &mut rats, &ctx, 1, &b) && !open.busy(&ctx));
        assert_eq!(rats.lines_of(&b), Some(&coppercraft_drc::ratsnest(&b)[..]));
        // An edit to the board on screen is drawn in its own frame.
        let mut edited = b.clone();
        edited.items.pop();
        assert_eq!(open.ready(&mut cache, None, &ctx, 2, &edited, &edited), Some(true));
        // A result for a key that is no longer wanted is dropped and the board opened again.
        let (mut cache, mut open) = (BoardCache::default(), BoardOpen { heavy: 0, ..Default::default() });
        assert_eq!(open.ready(&mut cache, None, &ctx, 3, &b, &b), None);
        assert_eq!(open.ready(&mut cache, None, &ctx, 4, &b, &b), None);
        assert_eq!(open.job.as_ref().map(|j| j.0), Some(4));
    }

    #[test]
    fn a_board_opens_with_its_lines_made_for_the_layers_it_hides() {
        let mut s = coppercraft_engine::session();
        for (command, params) in [
            ("project.new", serde_json::json!({"name": "T"})),
            ("pcb.board.add", serde_json::json!({"name": "B"})),
            ("pcb.place.pad", serde_json::json!({"board": 0, "at": [0, 0], "net": "A"})),
            ("pcb.place.pad", serde_json::json!({"board": 0, "at": ["20mm", 0], "net": "A"})),
            ("pcb.place.line", serde_json::json!({"board": 0, "width": "0.2mm", "points": [[0, 0], ["2mm", 0]], "layer": 0, "net": "A"})),
            ("pcb.place.via", serde_json::json!({"board": 0, "diameter": "0.5mm", "hole": "0.25mm", "at": ["2mm", 0], "net": "A"})),
            ("pcb.place.line", serde_json::json!({"board": 0, "width": "0.2mm", "points": [["2mm", 0], ["12mm", "3mm"]], "layer": 1, "net": "A"})),
        ] {
            s.run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        let (b, ctx, hidden) = (pcb::Board::clone(&s.project.boards[0]), egui::Context::default(), [pcb::Layer::Copper(1)]);
        let (mut cache, mut rats, mut open): (BoardCache, Rats, _) = (Default::default(), Default::default(), BoardOpen { heavy: 0, ..Default::default() });
        let start = std::time::Instant::now();
        while open.ready(&mut cache, Some((&mut rats, &hidden)), &ctx, 1, &b, &b).is_none() {
            assert!(start.elapsed().as_secs() < 30, "the board never opened");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(rats.lines_of(&b), Rats::of_hiding(&b, &hidden).lines_of(&b));
        assert_ne!(rats.lines_of(&b), Rats::of(&b).lines_of(&b));
    }

    #[test]
    fn a_board_left_while_it_opens_is_not_waited_for() {
        let (b, ctx) = (board(), egui::Context::default());
        let (mut cache, mut rats, mut open): (BoardCache, Rats, _) = (Default::default(), Default::default(), BoardOpen { heavy: 0, ..Default::default() });
        assert_eq!(open.ready(&mut cache, Some((&mut rats, &[])), &ctx, 1, &b, &b), None);
        // Some frames in 3D: the 2D canvas is not drawn, so nothing takes the result.
        for _ in 0..3 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
        assert!(!open.busy(&ctx), "a timed 3D run would wait for ever");
        assert!(wait(&mut open, &mut cache, &mut rats, &ctx, 1, &b), "back in 2D it opens as before");
    }

    #[test]
    fn going_back_to_a_board_reuses_it_unless_it_changed_meanwhile() {
        let (b, ctx) = (board(), egui::Context::default());
        let (mut cache, mut rats, mut open): (BoardCache, Rats, _) = (Default::default(), Default::default(), BoardOpen { heavy: 0, ..Default::default() });
        wait(&mut open, &mut cache, &mut rats, &ctx, 1, &b);
        // Some frames on a sheet, which is edited: the project's edit count (the key) goes up.
        for _ in 0..3 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
        assert_eq!(open.ready(&mut cache, Some((&mut rats, &[])), &ctx, 2, &b, &b), Some(false), "the same board is not prepared again");
        for _ in 0..3 {
            ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        }
        // Update PCB from the sheet: the board is another one when it comes back.
        let mut edited = b.clone();
        edited.items.pop();
        assert_eq!(open.ready(&mut cache, Some((&mut rats, &[])), &ctx, 3, &edited, &edited), None, "opened in the background");
        assert!(wait(&mut open, &mut cache, &mut rats, &ctx, 3, &edited));
    }
}
