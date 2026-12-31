use super::*;
use crate::shell::{prefs, updates::forced};
use egui::{Event, PointerButton, Pos2, Rect, Shape, ViewportCommand};
use std::time::Duration;

/// A frame of the shell's Preferences and its save question: the texts drawn and where, and what the
/// window was told.
fn frame(ctx: &egui::Context, shell: &mut Shell, events: Vec<Event>) -> (Vec<(String, Pos2)>, Vec<ViewportCommand>) {
    let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100.0, 800.0))), events, ..Default::default() };
    let mut out = ctx.run_ui(input, |ui| {
        shell.prefs_dialog(ui.ctx());
        shell.recovery(ui.ctx());
    });
    out.textures_delta.clear();
    let mut found = Vec::new();
    for s in &out.shapes {
        texts(&s.shape, &mut found);
    }
    (found, std::mem::take(&mut out.viewport_output.get_mut(&egui::ViewportId::ROOT).unwrap().commands))
}

fn texts(shape: &Shape, found: &mut Vec<(String, Pos2)>) {
    match shape {
        Shape::Text(t) => found.push((t.galley.job.text.clone(), t.pos + t.galley.rect.center().to_vec2())),
        Shape::Vec(all) => all.iter().for_each(|s| texts(s, found)),
        _ => {}
    }
}

/// Click the last thing drawn with this text, then draw once more.
fn click(ctx: &egui::Context, shell: &mut Shell, text: &str) -> Vec<ViewportCommand> {
    let (shown, _) = frame(ctx, shell, vec![]);
    let pos = shown.iter().rfind(|(t, _)| t == text).unwrap_or_else(|| panic!("{text} is not in {shown:?}")).1;
    let button = |pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut told = frame(ctx, shell, vec![Event::PointerMoved(pos), button(true)]).1;
    told.extend(frame(ctx, shell, vec![button(false)]).1);
    told.extend(frame(ctx, shell, vec![]).1);
    told
}

fn open(view: &str) -> (egui::Context, Shell) {
    let ctx = egui::Context::default();
    let mut shell = Shell::new(&ctx, None);
    shell.updates.forced = Some(forced(view).expect("a view"));
    shell.prefs_show();
    frame(&ctx, &mut shell, vec![]);
    (ctx, shell)
}

fn shown(view: &str) -> String {
    let (ctx, mut shell) = open(view);
    frame(&ctx, &mut shell, vec![]).0.into_iter().map(|(t, _)| t + "\n").collect()
}

#[test]
fn every_state_says_what_happens_next_and_only_offers_what_works() {
    let all = ["Check Now", "Restart to Update", "Update", "Restart", "Try Again", "Copy Command to Switch to Staging", "Copy Command to Switch to Main", "Copy Command to Add It"];
    let at = crate::version::offered("0.3.0+2026.12.30.624945").1.unwrap();
    let ready = format!("0.3.0 beta, built {at}, is ready.");
    let available = format!("0.3.0 beta, built {at}, is available.");
    let downloading = format!("Downloading 0.3.0 beta, built {at}: 31 of 74 MB.");
    let cases: &[(&str, &[&str], &[&str])] = &[
        ("itself,current,staging,beta", &["Every change, as soon as it lands", "0.3.0 beta", "Built 30 December 2026, 6:12 pm", "Up to date. Last checked today at ", "every hour"], &["Check Now"]),
        ("itself,current,main,release", &["Finished releases only.\n", "0.1.2", "Up to date."], &["Check Now"]),
        ("itself,current,main,beta", &["You keep this beta until a newer release is out.", "Waiting for the next release."], &["Check Now"]),
        ("itself,ready,staging,beta", &[&ready, "You are asked about unsaved work first."], &["Restart to Update"]),
        ("itself,downloading,staging,beta", &[&downloading, "You can keep working."], &[]),
        ("itself,downloading-unknown,main,release", &["Downloading 0.1.3: 31 MB so far."], &[]),
        ("itself,offered,staging,beta", &[&available], &["Check Now"]),
        ("itself,checking,main,release", &["Checking for updates."], &[]),
        ("itself,failed,main,release", &["Could not check: no connection. Last checked yesterday at "], &["Check Now"]),
        ("system,offered,main,release", &["This follows the software source", "0.1.3 is available.", "It asks for your password."], &["Update", "Copy Command to Switch to Staging"]),
        ("system,installing,main,release", &["Installing 0.1.3.", "You can keep working."], &["Copy Command to Switch to Staging"]),
        ("system,installed,main,release", &["0.1.3 is installed.", "Restart to use it."], &["Restart", "Copy Command to Switch to Staging"]),
        ("system,not-installed,main,release", &["Could not install 0.1.3: another program", UPGRADE], &["Try Again", "Copy Command to Switch to Staging"]),
        ("system-manual,offered,main,release", &["0.1.3 is available.", UPGRADE], &["Check Now", "Copy Command to Switch to Staging"]),
        ("system,current,staging,beta", &["Up to date."], &["Check Now", "Copy Command to Switch to Main"]),
        ("system-no-source,current,main,release", &["software source is not on this computer"], &["Copy Command to Add It"]),
        ("never,current,main,release", &["0.1.2", "does not update itself"], &[]),
    ];
    for (view, says, buttons) in cases {
        let text = shown(view);
        for s in *says {
            assert!(text.contains(s), "{view}: {s} is not in {text}");
        }
        for b in all {
            assert_eq!(text.lines().any(|l| l == b), buttons.contains(&b), "{view}: {b}");
        }
        // The channel can only be chosen where CopperCraft installs the updates.
        assert_eq!(text.lines().any(|l| l == "Staging") && text.lines().any(|l| l == "Main"), view.starts_with("itself"), "{view}");
    }
    assert!(!shown("never,current,main,release").contains("Channel"));
}

#[test]
fn the_channel_changes_on_apply_and_not_on_cancel() {
    let (ctx, mut shell) = open("itself,current,staging,beta");
    click(&ctx, &mut shell, "Main");
    assert_eq!(prefs::get().update_channel, None);
    let text: String = frame(&ctx, &mut shell, vec![]).0.into_iter().map(|(t, _)| t).collect();
    assert!(text.contains("Looks for updates on Main after OK or Apply.") && !text.contains("Check Now"));
    click(&ctx, &mut shell, "Cancel");
    assert_eq!(prefs::get().update_channel, None);

    shell.prefs_show();
    click(&ctx, &mut shell, "Main");
    click(&ctx, &mut shell, "Apply");
    assert_eq!(prefs::get().update_channel, Some(Channel::Main));
    click(&ctx, &mut shell, "Staging");
    click(&ctx, &mut shell, "OK");
    assert_eq!(prefs::get().update_channel, Some(Channel::Staging));
}

#[test]
fn restart_to_update_asks_about_unsaved_work_and_cancel_keeps_it_waiting() {
    let (ctx, mut shell) = open("itself,ready,staging,beta");
    shell.session.dirty = true;
    let told = click(&ctx, &mut shell, "Restart to Update");
    assert!(shell.quitting() && !told.contains(&ViewportCommand::Close));
    click(&ctx, &mut shell, "Cancel");
    assert!(!shell.quitting() && shell.session.dirty);
    assert_eq!(shell.update_view().state, State::Ready("0.3.0+2026.12.30.624945".into()));

    click(&ctx, &mut shell, "Restart to Update");
    let told = click(&ctx, &mut shell, "Don't Save");
    assert!(told.contains(&ViewportCommand::Close));
    // Sparkle then asks the app to quit, which must not ask again.
    let out = ctx.run_logic(&egui::RawInput::default(), |ctx| shell.quit_from_os(ctx));
    assert!(out.viewport_commands[&egui::ViewportId::ROOT].contains(&ViewportCommand::Close) && !shell.quit_or_replace_waiting());

    let (ctx, mut shell) = open("itself,ready,staging,beta");
    assert!(click(&ctx, &mut shell, "Restart to Update").contains(&ViewportCommand::Close), "nothing to save, nothing to ask");
}

#[cfg(unix)]
#[test]
fn the_switch_command_changes_the_channel_of_both_forms_of_the_source_and_nothing_else() {
    let run = |script: String, text: &str| {
        let mut sed = std::process::Command::new("sed").args(["-E", &script]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(&mut sed.stdin.take().unwrap(), text.as_bytes()).unwrap();
        String::from_utf8(sed.wait_with_output().unwrap().stdout).unwrap()
    };
    for suites in ["main/", "raw/branch/main/apt/main/"] {
        let source = format!("# For the other channel, write staging or main in the Suites line.\nURIs: https://x/main/\nSuites: {suites}\nSigned-By: /k/main\n");
        let staging = source.replace(&format!("Suites: {suites}"), &format!("Suites: {}staging/", suites.strip_suffix("main/").unwrap()));
        assert_eq!(run(switch(Channel::Main, Channel::Staging), &source), staging);
        assert_eq!(run(switch(Channel::Staging, Channel::Main), &staging), source);
    }
}

#[test]
fn a_time_reads_as_people_say_it() {
    let now: jiff::ZonedDateTime = "2026-12-24T14:30:00+09:00[Asia/Tokyo]".parse().unwrap();
    let at = |t: &str| when(SystemTime::UNIX_EPOCH + Duration::from_secs(t.parse::<jiff::ZonedDateTime>().unwrap().timestamp().as_second() as u64), &now);
    assert_eq!(at("2026-12-24T14:05:00+09:00[Asia/Tokyo]"), "today at 14:05");
    assert_eq!(at("2026-12-23T17:40:00+09:00[Asia/Tokyo]"), "yesterday at 17:40");
    assert_eq!(at("2026-12-04T09:00:00+09:00[Asia/Tokyo]"), "on 4 December at 09:00");
}
