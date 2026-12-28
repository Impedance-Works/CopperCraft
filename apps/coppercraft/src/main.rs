//! Coppercraft: the desktop editor. Day 1 shell: menu bar, document tabs, Projects /
//! Properties / Messages panels, the Tool Bar over the canvas, PCB layer tabs and a status bar.
//! Every menu item and shortcut dispatches a command id; the engine arrives on day 8.

mod shell;
mod splash;
use coppercraft_view as view;

/// A build date, followed by the run number when packaged by CI.
pub fn version() -> &'static str {
    option_env!("COPPERCRAFT_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

pub fn version_label() -> String {
    version().to_string()
}

fn build_time_label() -> Option<String> {
    format_build_time(option_env!("COPPERCRAFT_BUILD_TIME")?)
}

fn format_build_time(time: &str) -> Option<String> {
    if time.len() != 4 || !time.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (hour, minute) = time.split_at(2);
    let (hour, minute) = (hour.parse::<u8>().ok()?, minute.parse::<u8>().ok()?);
    if hour >= 24 || minute >= 60 {
        return None;
    }
    let suffix = if hour < 12 { "am" } else { "pm" };
    let hour = (hour + 11) % 12 + 1;
    Some(format!("Built at {hour}:{minute:02}{suffix}"))
}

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
    let result = eframe::run_native("CopperCraft", splash::native_options(splash), Box::new(move |cc| Ok(Box::new(splash::Boot::new(&cc.egui_ctx, open, splash, inbox)))));
    #[cfg(target_os = "macos")]
    solidcraft_3dx_client::stop();
    result
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn splash_formats_the_build_time_separately() {
        use super::format_build_time;
        for (time, label) in [
            ("1030", "Built at 10:30am"),
            ("0005", "Built at 12:05am"),
            ("1200", "Built at 12:00pm"),
            ("2130", "Built at 9:30pm"),
        ] {
            assert_eq!(format_build_time(time).as_deref(), Some(label));
        }
        for time in ["2430", "1260", "", "1:30", "083"] {
            assert_eq!(format_build_time(time), None);
        }
        assert_eq!(super::shell::home_version_line(), format!("Schematic capture and PCB design  ·  Version {}", super::version()));
    }
}
