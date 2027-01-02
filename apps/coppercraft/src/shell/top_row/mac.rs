//! The AppKit side of the top row: safe calls only, on the window whose title egui reports.

use objc2_app_kit::{NSApplication, NSToolbar, NSWindow, NSWindowButton, NSWindowStyleMask, NSWindowTitleVisibility, NSWindowToolbarStyle, NSTitlebarSeparatorStyle};
use objc2::MainThreadMarker;

/// Hide the title bar of the window called `title` and let the content run under it; macOS may
/// move it by itself only when `movable`, and `edited` puts the dot in its close button.
pub(super) fn keep(title: &str, movable: bool, edited: bool) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    for window in NSApplication::sharedApplication(mtm).windows().iter() {
        // The splash has no title bar yet: nothing to take over.
        if !window.styleMask().contains(NSWindowStyleMask::Titled) || window.title().to_string() != title {
            continue;
        }
        merge(&window, mtm);
        if window.isMovable() != movable {
            window.setMovable(movable);
        }
        if window.isDocumentEdited() != edited {
            window.setDocumentEdited(edited);
        }
    }
}

/// Each step only when the window is not so already: changing the frame can drop them.
fn merge(window: &NSWindow, mtm: MainThreadMarker) {
    let mask = window.styleMask();
    if !mask.contains(NSWindowStyleMask::FullSizeContentView) {
        // AppKit keeps the content's size, so the window loses its title bar's height: a window
        // that filled the screen would leave a strip of desktop under the menu bar.
        let filled = window.isZoomed().then(|| window.frame());
        window.setStyleMask(mask | NSWindowStyleMask::FullSizeContentView);
        if let Some(frame) = filled {
            window.setFrame_display(frame, true);
        }
    }
    if !window.titlebarAppearsTransparent() {
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
    }
    // An empty compact tool bar makes the title bar as tall as the row, which centres the window
    // buttons in it. In full screen it would be a blank strip over the row.
    let full = mask.contains(NSWindowStyleMask::FullScreen);
    let has = window.toolbar().is_some();
    if full && has {
        window.setToolbar(None);
    } else if !full && !has {
        window.setToolbar(Some(&NSToolbar::new(mtm)));
        window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
    }
    if full {
        clear_hidden_title_bar(window);
    }
}

/// In full screen the title bar is a window of its own over the top of ours, invisible until the
/// pointer reaches the top of the screen; while invisible it must not take the row's clicks.
fn clear_hidden_title_bar(window: &NSWindow) {
    let Some(bar) = window.standardWindowButton(NSWindowButton::CloseButton).and_then(|b| b.window()) else { return };
    if &*bar == window {
        return;
    }
    let ignore = bar.alphaValue() <= 0.0;
    if bar.ignoresMouseEvents() != ignore {
        bar.setIgnoresMouseEvents(ignore);
    }
}
