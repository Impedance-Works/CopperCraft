use super::*;
use crate::shell::view3d::MOVES;
use std::sync::atomic::Ordering;
use std::time::Instant;

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 1000.0));

/// Home with the first example saved as `names`, in a folder of its own.
fn home(name: &str, names: &[&str]) -> (PathBuf, egui::Context, Shell, Vec<PathBuf>) {
    let dir = std::env::temp_dir().join(format!("cc-hero-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let mut session = coppercraft_engine::session();
    for c in &serde_json::from_str::<Vec<serde_json::Value>>(EXAMPLES[0].source).unwrap() {
        session.run(c["command"].as_str().unwrap(), c["params"].clone()).unwrap();
    }
    let paths: Vec<PathBuf> = names.iter().map(|n| dir.join(format!("{n}/{n}.ccprj"))).collect();
    for p in &paths {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        coppercraft_model::file::save(&session.project, p).unwrap();
    }
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.home = State::at(Some(dir.join("data")), true);
    (shell.home.recent, shell.home.active) = (paths.clone(), true);
    (dir, ctx, shell, paths)
}

/// One frame of Home at `time`, and how soon it wants the next.
fn frame(ctx: &egui::Context, shell: &mut Shell, time: f64, events: Vec<egui::Event>) -> (Option<Act>, Duration) {
    let mut act = None;
    let input = egui::RawInput { screen_rect: Some(SCREEN), time: Some(time), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| act = shell.home_body(ui).or(act.take()));
    out.textures_delta.clear();
    (act, out.viewport_output[&egui::ViewportId::ROOT].repaint_delay)
}

fn click(ctx: &egui::Context, shell: &mut Shell, time: f64, pos: Pos2) -> Option<Act> {
    let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(ctx, shell, time, vec![egui::Event::PointerMoved(pos)]);
    frame(ctx, shell, time + 0.02, vec![press(true)]);
    frame(ctx, shell, time + 0.04, vec![press(false)]).0
}

/// Draw until every picture asked for is here.
fn settle(ctx: &egui::Context, shell: &mut Shell, time: f64) {
    let start = Instant::now();
    loop {
        frame(ctx, shell, time, vec![]);
        if !shell.home.loading() {
            return;
        }
        assert!(start.elapsed().as_secs() < 90, "Home never settles");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A click in the strip shows that project, and the button under its name opens it with the
/// document it says in front.
#[test]
fn a_picked_project_opens_at_the_document_asked_for() {
    let (dir, ctx, mut shell, paths) = home("pick", &["One", "Two"]);
    settle(&ctx, &mut shell, 1.0);
    let page = Page::new(SCREEN);
    assert!(click(&ctx, &mut shell, 2.0, page.item(1).center()).is_none(), "one click opens nothing");
    assert_eq!(shell.home.hero.picked.as_ref(), Some(&paths[1]));
    settle(&ctx, &mut shell, 3.0);
    let open_board = pos2(page.left() + 30.0, page.strip - 76.0 - BIG / 2.0);
    match click(&ctx, &mut shell, 4.0, open_board) {
        Some(Act::Doc(path, DocKind::Pcb)) => assert_eq!(path, paths[1]),
        _ => panic!("Open Board did not ask for the board"),
    }
    for kind in [DocKind::Schematic, DocKind::Pcb] {
        shell.home.active = true;
        shell.home_open_doc(paths[1].clone(), kind);
        let start = Instant::now();
        while shell.job_running() {
            ctx.run_ui(egui::RawInput::default(), |ui| shell.jobs_frame(ui.ctx())).textures_delta.clear();
            assert!(start.elapsed().as_secs() < 60);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!shell.home.active && shell.home.hero.want.is_none());
        assert_eq!(shell.docs[shell.active].kind, kind);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The studio pictures are made once, a project that was only opened keeps them, and they go
/// when it leaves the list.
#[test]
fn a_big_picture_is_made_once_and_goes_with_the_project() {
    let (dir, ctx, mut shell, paths) = home("stage", &["One"]);
    let data = dir.join("data");
    let files = |p: &Path| {
        let pictures = data.join("pictures");
        [pictures::file(&pictures, p), pictures::stage_file(&pictures, p), pictures::lit_file(&pictures, p)]
    };
    shell.home.pictures.wide = Some((96, 96));
    settle(&ctx, &mut shell, 1.0);
    let made = |files: &[PathBuf; 3]| files.each_ref().map(|f| f.metadata().and_then(|m| m.modified()).ok());
    let first = made(&files(&paths[0]));
    assert!(first.iter().all(Option::is_some), "{first:?}");
    assert!(matches!(&shell.home.hero.scenes.last().unwrap().0, Scene::Big(Of::Project(p, _)) if *p == paths[0]));
    assert_eq!(image::open(&files(&paths[0])[1]).unwrap().width(), 96);

    let drawn = shell.home.pictures.drawn.load(Ordering::SeqCst);
    let project = coppercraft_model::file::open(&paths[0]).unwrap();
    shell.home.pictures.draw(&paths[0], &project);
    shell.home.pictures.settle();
    settle(&ctx, &mut shell, 2.0);
    assert_eq!((shell.home.pictures.drawn.load(Ordering::SeqCst), made(&files(&paths[0]))), (drawn, first));

    shell.home.forget(&paths[0]);
    shell.home.pictures.settle();
    assert!(files(&paths[0]).iter().all(|f| !f.exists()));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A window with more pixels gets a new big picture once it kept its size, a smaller one keeps it,
/// and while one is made the page says so.
#[test]
fn a_big_picture_grows_with_the_window() {
    let (dir, ctx, mut shell, paths) = home("grows", &["One"]);
    let at = pictures::stage_file(&dir.join("data/pictures"), &paths[0]);
    let mut said = vec![];
    for (time, most, wide) in [(1.0, 96, 96), (3.0, 192, 192), (5.0, 200, 192), (7.0, 96, 192)] {
        shell.home.pictures.wide = Some((96, most));
        frame(&ctx, &mut shell, time, vec![]);
        let projects = shell.home_projects();
        said.extend(shell.home_making(projects.first()));
        settle(&ctx, &mut shell, time);
        assert_eq!(image::image_dimensions(&at).unwrap(), (wide, wide * 5 / 8), "at most {most}");
    }
    assert!(!said.is_empty() && said.iter().all(|s| s.starts_with("Making a picture of your board")), "{said:?}");
    assert!(shell.home_making(None).is_none());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A rough picture is there first. After a stop the sharp one goes on where it was, and is the same
/// as one made at once.
#[test]
fn a_stopped_picture_goes_on() {
    use crate::shell::home::big::{Told, make, rows_file};
    let (dir, _, _, paths) = home("goes-on", &["One"]);
    let of = paths[0].metadata().unwrap().modified().ok();
    let go = |to: &str, until: f32| {
        let (rough, saved, from) = (std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new(1.0f32));
        let to = dir.join(to);
        std::fs::create_dir_all(&to).unwrap();
        let told = Told {
            rough: &|| _ = rough.fetch_add(1, Ordering::SeqCst),
            saved: &|| _ = saved.fetch_add(1, Ordering::SeqCst),
            go_on: &|done| {
                let mut from = from.lock().unwrap();
                *from = from.min(done);
                done <= until
            },
        };
        let ended = make(&to, &paths[0], 1008, of, &told).unwrap();
        let wide = image::image_dimensions(pictures::stage_file(&to, &paths[0])).unwrap().0;
        (ended == pictures::Ended::Done, wide, rough.into_inner(), saved.into_inner() > 0, from.into_inner().unwrap())
    };
    // Stopped at the small one, after the rough one: that is still to come.
    let (done, wide, rough, saved, _) = go("one", 0.3);
    assert!(!done && wide == 400 && rough == 1 && !saved, "{done} {wide} {rough} {saved}");
    let (done, wide, rough, saved, _) = go("one", 0.9);
    assert!(!done && wide == 400 && rough == 1 && saved, "{done} {wide} {rough} {saved}");
    assert!(rows_file(&dir.join("one"), &paths[0]).exists());
    let (done, wide, rough, _, from) = go("one", 1.0);
    assert!(done && wide == 1008 && rough == 0 && from > 0.2, "{done} {wide} {rough} {from}");
    assert!(!rows_file(&dir.join("one"), &paths[0]).exists());
    assert!(go("other", 1.0).0);
    for at in [pictures::stage_file, pictures::lit_file] {
        let [one, other] = ["one", "other"].map(|to| std::fs::read(at(&dir.join(to), &paths[0])).unwrap());
        assert!(one == other, "it is another picture");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The launch waits for a window over Home, ends at a click, and the light stops when nobody is
/// there.
#[test]
fn the_launch_waits_and_can_be_skipped() {
    MOVES.set(true);
    let (dir, ctx, mut shell, _) = home("launch", &["One"]);
    shell.home_launch();
    shell.set_up.open = Some(Default::default());
    frame(&ctx, &mut shell, 1.0, vec![]);
    assert!(matches!(shell.home.hero.launch, Launch::Wanted));
    shell.set_up.open = None;
    frame(&ctx, &mut shell, 5.0, vec![]);
    assert!(matches!(shell.home.hero.launch, Launch::Since(t) if t == 5.0));
    click(&ctx, &mut shell, 5.5, pos2(900.0, 400.0));
    assert!(matches!(shell.home.hero.launch, Launch::Over) && shell.home.hero.launched(5.5).is_infinite());
    let hero = &mut shell.home.hero;
    (hero.pulse, hero.touched) = (10.0, 10.0);
    ctx.run_ui(egui::RawInput { focused: true, ..Default::default() }, |ui| {
        assert!(hero.pulse(ui.ctx(), 11.0).is_some(), "no light");
        assert!(hero.pulse(ui.ctx(), 10.0 + IDLE + 30.0).is_none(), "light for nobody");
    })
    .textures_delta
    .clear();
    MOVES.set(false);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The splash and Set Up are over a Home that is already drawn: the film still comes after them, and
/// Home does not draw itself again behind Set Up. Behind What's New it is all there, and still, and
/// the launch plays once that is closed.
#[test]
fn somebody_new_sees_the_film_after_the_splash() {
    MOVES.set(true);
    let (dir, ctx, mut shell, _) = home("film", &[]);
    settle(&ctx, &mut shell, 1.0);
    assert!(matches!(shell.home.hero.scenes.last(), Some((Scene::Big(Of::New), _))) && shell.home.hero.film.is_none());
    shell.home_launch();
    shell.set_up.open = Some(Default::default());
    let wait = (0..4).map(|i| frame(&ctx, &mut shell, 4.0 + f64::from(i), vec![]).1).last().unwrap();
    assert!(wait > Duration::from_secs(5), "draws again after {wait:?}");
    shell.set_up.open = None;
    frame(&ctx, &mut shell, 9.0, vec![]);
    assert!(matches!(shell.home.hero.launch, Launch::Since(9.0)) && shell.home.hero.film.is_some(), "no film");

    shell.home_launch();
    shell.whats_new.open = crate::shell::release_notes::all().first().map(|r| (r, 0));
    let wait = (0..4).map(|i| frame(&ctx, &mut shell, 30.0 + f64::from(i), vec![]).1).last().unwrap();
    assert!(matches!(shell.home.hero.launch, Launch::Behind) && shell.home.hero.launched(33.0).is_infinite());
    assert!(wait > Duration::from_secs(5), "draws again after {wait:?}");
    shell.whats_new.open = None;
    // The key that closed it is still held.
    let held = egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: true, modifiers: Default::default() };
    for i in 0..5 {
        frame(&ctx, &mut shell, 40.0 + f64::from(i) * 0.1, vec![held.clone()]);
    }
    assert!(matches!(shell.home.hero.launch, Launch::Since(t) if t > 40.0) && shell.home.hero.film.is_some(), "no launch after What's New");
    // What's New opens late, over the logo: it comes again.
    shell.whats_new.open = crate::shell::release_notes::all().first().map(|r| (r, 0));
    frame(&ctx, &mut shell, 41.0, vec![]);
    assert!(matches!(shell.home.hero.launch, Launch::Behind));
    MOVES.set(false);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The small picture is as large as its pixels at most, on a screen of any density.
#[test]
fn a_small_picture_is_not_stretched() {
    let room = Rect::from_min_size(pos2(900.0, 200.0), vec2(1865.0, 980.0));
    for density in [1.0, 2.0] {
        let at = sharp(vec2(760.0, 480.0), room, density);
        assert!((at.width() * density - 760.0).abs() < 0.1 && at.center() == room.center(), "{at:?}");
    }
    assert!(room.expand(0.1).contains_rect(sharp(vec2(7600.0, 4800.0), room, 2.0)));
}

/// With less motion there is no launch and no light, and an idle Home does not draw at all.
#[test]
fn less_motion_is_still() {
    let (dir, ctx, mut shell, _) = home("still", &["One"]);
    shell.home_launch();
    assert!(matches!(shell.home.hero.launch, Launch::Over));
    settle(&ctx, &mut shell, 1.0);
    let wait = (0..4).map(|i| frame(&ctx, &mut shell, 3.0 + f64::from(i), vec![]).1).last().unwrap();
    assert!(wait > Duration::from_secs(5), "draws again after {wait:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}
