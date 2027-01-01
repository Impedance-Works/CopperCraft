//! Coppercraft: the desktop editor. Day 1 shell: menu bar, document tabs, Projects /
//! Properties / Messages panels, the Tool Bar over the canvas, PCB layer tabs and a status bar.
//! Every menu item and shortcut dispatches a command id; the engine arrives on day 8.

mod built;
mod shell;
mod splash;
mod version;
use coppercraft_view as view;

fn main() -> std::process::ExitCode {
    if coppercraft_cli::called() {
        return coppercraft_cli::main();
    }
    shell::prefs::install_user_colors();
    match window() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn window() -> eframe::Result {
    let splash = splash::enabled();
    // A full path, so folders beside the project are found wherever the app was started.
    let open = std::env::args_os().nth(1).map(|p| std::path::absolute(&p).unwrap_or_else(|_| p.into()));
    // Files from Finder arrive as Apple events, not arguments; the guard lives until the app quits.
    #[cfg(target_os = "macos")]
    let (_events, inbox) = fmv_macos_events::Registration::install();
    #[cfg(not(target_os = "macos"))]
    let inbox = ();
    let result = eframe::run_native("CopperCraft", splash::native_options(splash), Box::new(move |cc| {
        shell::fps_paint::FpsPaint::install(cc);
        // The switch is for comparing the two, and for a graphics driver that draws boards wrong.
        coppercraft_view::gpu::start(&cc.egui_ctx, cc.wgpu_render_state.as_ref(), std::env::var_os("COPPERCRAFT_PLAIN_BOARDS").is_some());
        // Dev hook: COPPERCRAFT_SCALE=0.5 shows on a 2x screen what a 1x screen shows.
        if let Some(scale) = std::env::var("COPPERCRAFT_SCALE").ok().and_then(|s| s.parse().ok()) {
            cc.egui_ctx.set_zoom_factor(scale);
        }
        Ok(Box::new(splash::Boot::new(&cc.egui_ctx, open, splash, inbox)))
    }));
    #[cfg(target_os = "macos")]
    solidcraft_3dx_client::stop();
    result
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn home_shows_the_version_under_the_name() {
        let line = super::shell::home_version_line();
        assert_eq!(line, format!("Schematic capture and PCB design  ·  Version {}", super::version::label()));
    }
}
