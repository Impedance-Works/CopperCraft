use super::super::{fetching, updated};
use super::*;
use crate::shell::jobs::Progress;
use egui::{Event, PointerButton, Pos2, Shape, ViewportCommand, pos2};

fn down(version: &str, received: u64) -> State {
    State::Downloading { version: version.into(), received, total: Some(100) }
}

fn failed() -> State {
    State::Failed("no connection".into())
}

fn ready(version: &str) -> State {
    State::Ready(version.into())
}

#[test]
fn a_check_nobody_asked_for_only_speaks_when_there_is_an_update() {
    let (mut cards, now) = (Cards::default(), Instant::now());
    for state in [State::Unchecked, State::Checking, State::Current, failed()] {
        assert_eq!(cards.next(&state, now), None, "{state:?}");
    }
    assert_eq!(cards.next(&down("2", 5), now), Some(Card::Downloading { version: "2".into(), received: 5, total: Some(100) }));
    assert_eq!(cards.next(&ready("2"), now), Some(Card::Ready("2".into())));
    assert_eq!(cards.next(&State::Offered("2".into()), now), Some(Card::Offered("2".into())));
}

#[test]
fn an_asked_check_shows_and_up_to_date_goes_after_five_seconds() {
    let (mut cards, now) = (Cards::default(), Instant::now());
    let at = |s: f32| now + Duration::from_secs_f32(s);
    cards.ask();
    assert_eq!(cards.next(&State::Checking, now), Some(Card::Checking));
    assert_eq!(cards.next(&State::Current, at(1.0)), Some(Card::Current));
    assert_eq!(cards.left(at(2.0)), Some(Duration::from_secs(4)));
    assert_eq!(cards.next(&State::Current, at(5.9)), Some(Card::Current));
    assert_eq!(cards.next(&State::Current, at(6.0)), None);
    // The next hourly check is quiet again.
    assert_eq!(cards.next(&State::Checking, at(7.0)), None);
    assert_eq!(cards.next(&State::Current, at(8.0)), None);
    // Closed while it checks: nobody waits for the answer any more.
    cards.ask();
    cards.close(&Card::Checking);
    assert_eq!(cards.next(&State::Current, at(9.0)), None);
}

#[test]
fn an_asked_check_that_failed_stays_until_closed_or_a_later_one_works() {
    let (mut cards, now) = (Cards::default(), Instant::now());
    let card = Some(Card::Failed("no connection".into()));
    cards.ask();
    assert_eq!(cards.next(&failed(), now), card);
    // An hourly check does not take it away while it runs.
    assert_eq!(cards.next(&State::Checking, now + Duration::from_secs(3600)), card);
    assert_eq!(cards.next(&failed(), now + Duration::from_secs(3601)), card);
    assert_eq!(cards.left(now), None);
    assert_eq!(cards.next(&State::Current, now), None);
    cards.ask();
    cards.next(&failed(), now);
    cards.close(&Card::Failed("no connection".into()));
    assert_eq!(cards.next(&failed(), now), None);
}

#[test]
fn later_hides_that_version_only_until_somebody_asks_or_a_newer_one_comes() {
    let (mut cards, now) = (Cards::default(), Instant::now());
    for (two, three) in [(ready("2"), ready("3")), (State::Offered("2".into()), State::Offered("3".into()))] {
        cards = Cards::default();
        let card = cards.next(&two, now).unwrap();
        cards.close(&card);
        assert_eq!(cards.next(&two, now), None);
        assert_eq!(cards.next(&State::Checking, now), None);
        assert_eq!(cards.next(&two, now), None);
        assert!(cards.next(&three, now).is_some());
        assert_eq!(cards.next(&two, now), None);
    }
    cards.ask();
    assert_eq!(cards.next(&ready("2"), now), Some(Card::Ready("2".into())));
}

#[test]
fn a_closed_download_goes_on_unseen_and_still_says_when_it_is_ready() {
    let (mut cards, now) = (Cards::default(), Instant::now());
    let card = cards.next(&down("2", 5), now).unwrap();
    cards.close(&card);
    assert_eq!(cards.next(&down("2", 50), now), None);
    assert_eq!(cards.next(&ready("2"), now), Some(Card::Ready("2".into())));
}

#[test]
fn the_first_start_after_an_update_says_so_until_closed_or_something_newer_waits() {
    let (mut cards, now) = (Cards { updated: Some("2".into()), ..Cards::default() }, Instant::now());
    let card = Some(Card::Updated("2".into()));
    for state in [State::Unchecked, State::Checking, State::Current, down("3", 1)] {
        assert_eq!(cards.next(&state, now), card, "{state:?}");
    }
    assert_eq!(cards.next(&ready("3"), now), Some(Card::Ready("3".into())));
    cards.updated = Some("2".into());
    cards.close(&Card::Updated("2".into()));
    assert_eq!(cards.next(&State::Current, now), None);
}

#[test]
fn the_last_version_is_kept_and_a_first_install_says_nothing() {
    let dir = std::env::temp_dir().join(format!("coppercraft-version-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("version.txt");
    assert!(!updated(&file, "0.1.2"), "a first install");
    assert!(!updated(&file, "0.1.2"), "the same version again");
    assert!(updated(&file, "0.1.3"));
    assert!(!updated(&file, "0.1.3"), "only on the first start");
    // Two betas of one version are told apart by their build.
    assert!(updated(&file, "2026.12.30.624945"));
    assert!(updated(&file, "2026.12.31.625000"));
    // It could not be kept, so it would come back at every start.
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(!updated(&file, "0.1.4"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_download_says_what_is_known_of_its_size() {
    let mb = 1_000_000;
    assert_eq!(amount(31_400_000, Some(74_200_000)).as_deref(), Some("31 of 74 MB"));
    assert_eq!(amount(0, Some(74 * mb)).as_deref(), Some("0 of 74 MB"));
    assert_eq!(amount(31 * mb, None).as_deref(), Some("31 MB so far"));
    assert_eq!(amount(0, None), None);
    // A total that is already passed was wrong.
    assert_eq!(amount(80 * mb, Some(74 * mb)).as_deref(), Some("80 MB so far"));
    let view = super::super::forced("itself,current,main,release").unwrap();
    let text = |received, total| body(&Card::Downloading { version: "0.1.3".into(), received, total }, &view, false);
    assert_eq!(text(31 * mb, Some(74 * mb)), "31 of 74 MB. You can keep working.");
    assert_eq!(text(0, None), "You can keep working.");
}

#[test]
fn a_windows_check_becomes_a_download_once_it_names_a_version() {
    let step = |step: &str, done, total| fetching(Progress { step: step.into(), done, total });
    assert_eq!(step("", 0, 0), State::Checking);
    assert_eq!(step("2", 0, 0), State::Downloading { version: "2".into(), received: 0, total: None });
    assert_eq!(step("2", 5, 100), down("2", 5));
}

const AREA: Rect = Rect { min: Pos2::ZERO, max: pos2(900.0, 700.0) };

/// What a frame drew and where, what the window was told, and what was pressed under the card.
struct Seen {
    texts: Vec<(String, Pos2)>,
    fonts: Vec<egui::FontFamily>,
    told: Vec<ViewportCommand>,
    copied: Option<String>,
    under: bool,
}

fn frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> Seen {
    let mut under = false;
    let input = egui::RawInput { screen_rect: Some(AREA), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        under = ui.interact(AREA, egui::Id::unique("board"), egui::Sense::click()).clicked();
        shell.update_card(ui.ctx(), AREA);
        shell.recovery(ui.ctx());
    });
    out.textures_delta.clear();
    fn walk(shape: &Shape, found: &mut Vec<(String, Pos2)>, fonts: &mut Vec<egui::FontFamily>) {
        match shape {
            Shape::Text(t) => {
                found.push((t.galley.job.text.clone(), t.pos + t.galley.rect.center().to_vec2()));
                fonts.extend(t.galley.job.sections.iter().map(|s| s.format.font_id.family.clone()));
            }
            Shape::Vec(all) => all.iter().for_each(|s| walk(s, found, fonts)),
            _ => {}
        }
    }
    let (mut texts, mut fonts) = (Vec::new(), Vec::new());
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut texts, &mut fonts));
    let copied = out.platform_output.commands.iter().find_map(|c| if let egui::OutputCommand::CopyText(text) = c { Some(text.clone()) } else { None });
    let told = std::mem::take(&mut out.viewport_output.get_mut(&egui::ViewportId::ROOT).unwrap().commands);
    Seen { texts, fonts, told, copied, under }
}

fn press(ctx: &egui::Context, shell: &mut Shell, pos: Pos2) -> Seen {
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(ctx, shell, vec![Event::PointerMoved(pos)]);
    frame(ctx, shell, vec![button(true)]);
    let mut seen = frame(ctx, shell, vec![button(false)]);
    let after = frame(ctx, shell, vec![]);
    seen.told.extend(after.told);
    seen.texts = after.texts;
    seen
}

fn click(ctx: &egui::Context, shell: &mut Shell, text: &str) -> Seen {
    let shown = frame(ctx, shell, vec![]).texts;
    let pos = shown.iter().rfind(|(t, _)| t == text).unwrap_or_else(|| panic!("{text} is not in {shown:?}")).1;
    press(ctx, shell, pos)
}

fn open(names: &str) -> (egui::Context, Shell) {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.updates.show(names);
    frame(&ctx, &mut shell, vec![]);
    (ctx, shell)
}

fn words(seen: &Seen) -> Vec<&str> {
    seen.texts.iter().map(|(t, _)| t.as_str()).filter(|t| *t != "\u{d7}").collect()
}

#[test]
fn each_card_says_and_offers_what_the_approved_picture_does() {
    // The offered beta's time is shown in this computer's time zone.
    let at = crate::version::offered("0.3.0+2026.12.30.624945").1.unwrap();
    let built = |then: &str| format!("Built {at}. {then}");
    let downloading = built("31 of 74 MB. You can keep working.");
    let ready = built("It installs when you quit. You are asked about unsaved work first.");
    let offered = built("It asks for your password. You can keep working.");
    let installing = built("You can keep working.");
    let installed = built("Restart to use it.");
    let not_installed = built("Another program is installing software, so try again when it has finished. You can also run:");
    let by_system = built("Your software updater installs it, or run:");
    let cases: &[(&str, &[&str])] = &[
        ("itself,checking,staging,beta", &["Checking for updates"]),
        ("itself,current,staging,beta", &["CopperCraft is up to date", "0.3.0 beta"]),
        ("itself,current,main,release", &["CopperCraft is up to date", "0.1.2"]),
        ("itself,downloading,staging,beta", &["Downloading 0.3.0 beta", &downloading]),
        ("itself,downloading-unknown,main,release", &["Downloading 0.1.3", "31 MB so far. You can keep working."]),
        ("itself,ready,staging,beta", &["0.3.0 beta is ready", &ready, "Restart to Update", "Later"]),
        ("itself,updated,staging,beta", &["Updated to 0.3.0 beta", "Built 30 December 2026, 6:12 pm", "What's New"]),
        ("itself,failed,staging,beta", &["Could not check for updates", "No connection.", "Try Again"]),
        ("system,offered,staging,beta", &["0.3.0 beta is available", &offered, "Update", "Later"]),
        ("system,installing,staging,beta", &["Installing 0.3.0 beta", &installing]),
        ("system,installed,staging,beta", &["0.3.0 beta is installed", &installed, "Restart", "Later"]),
        ("system,not-installed,staging,beta", &["Could not install 0.3.0 beta", &not_installed, UPGRADE, "Copy Command"]),
        ("system-manual,offered,staging,beta", &["0.3.0 beta is available", &by_system, UPGRADE, "Copy Command"]),
        ("system-no-source,current,main,release", &["Could not check for updates", "The CopperCraft software source is not on this computer. Preferences > General shows how to add it.", "Try Again"]),
        ("never,ready,main,release", &[]),
        ("itself,unchecked,main,release", &[]),
    ];
    for (names, says) in cases {
        let (ctx, mut shell) = open(names);
        assert_eq!(words(&frame(&ctx, &mut shell, vec![])), *says, "{names}");
    }
}

/// At start only Home is drawn, so the panels have not yet bound the other weights of the font.
#[test]
fn every_text_has_a_face_before_a_panel_was_drawn() {
    let (ctx, mut shell) = open("itself,updated,staging,beta");
    let fonts = frame(&ctx, &mut shell, vec![]).fonts;
    assert!(!fonts.is_empty());
    for font in fonts {
        assert!(ctx.fonts(|f| f.definitions().families.contains_key(&font)), "{font:?} draws only boxes");
    }
}

#[test]
fn the_card_is_at_the_bottom_right_and_only_takes_clicks_on_itself() {
    let (ctx, mut shell) = open("itself,ready,staging,beta");
    frame(&ctx, &mut shell, vec![]);
    let layer = ctx.layer_id_at(AREA.right_bottom() - vec2(20.0, 20.0)).expect("the card");
    let card = ctx.memory(|m| m.area_rect(layer.id)).unwrap();
    assert_eq!((card.width(), card.right_bottom()), (WIDTH, AREA.right_bottom() - vec2(MARGIN, MARGIN)));
    assert!(!press(&ctx, &mut shell, card.left_top() + vec2(4.0, 4.0)).under);
    for beside in [card.left_top() - vec2(4.0, 4.0), card.right_bottom() + vec2(4.0, 4.0), pos2(100.0, 100.0)] {
        assert!(press(&ctx, &mut shell, beside).under, "{beside:?}");
    }
    assert!(words(&frame(&ctx, &mut shell, vec![])).contains(&"Later"), "it stays until answered");
}

#[test]
fn the_buttons_do_what_they_say() {
    for close in ["Later", "\u{d7}"] {
        let (ctx, mut shell) = open("itself,ready,staging,beta");
        assert!(words(&click(&ctx, &mut shell, close)).is_empty(), "{close}");
    }
    let (ctx, mut shell) = open("itself,ready,staging,beta");
    shell.session.dirty = true;
    let seen = click(&ctx, &mut shell, "Restart to Update");
    assert!(shell.quitting() && !seen.told.contains(&ViewportCommand::Close), "unsaved work is asked about first");
    let (ctx, mut shell) = open("itself,ready,staging,beta");
    assert!(click(&ctx, &mut shell, "Restart to Update").told.contains(&ViewportCommand::Close));

    let (ctx, mut shell) = open("system,installed,staging,beta");
    assert!(click(&ctx, &mut shell, "Restart").told.contains(&ViewportCommand::Close));

    let (ctx, mut shell) = open("system-manual,offered,staging,beta");
    assert_eq!(click(&ctx, &mut shell, "Copy Command").copied.as_deref(), Some(UPGRADE));

    let (ctx, mut shell) = open("itself,updated,staging,beta");
    assert!(words(&click(&ctx, &mut shell, "What's New")).is_empty());
    assert!(shell.whats_new.open.is_some());

    // Trying again checks again.
    let (ctx, mut shell) = open("itself,failed,staging,beta");
    shell.updates.forced.as_mut().unwrap().state = State::Checking;
    click(&ctx, &mut shell, "Try Again");
    // egui only measures a new card in its first frame.
    assert_eq!(words(&frame(&ctx, &mut shell, vec![])), ["Checking for updates"]);
}

#[test]
fn a_test_or_scripted_run_never_looks_nor_keeps_the_version() {
    assert!(super::super::quiet());
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.updates_frame(&ctx);
    shell.check_for_updates();
    assert!(shell.updates.started && !shell.updates.cards.asked && shell.updates.cards.updated.is_none());
    assert_eq!(shell.update_view().state, State::Unchecked);
    assert!(shell.messages.last().is_some_and(|m| m.contains("does not update itself")));
}
