//! Says when the app was built, in UTC seconds; the app shows it in the viewer's own time zone.
//! Gives the Windows program its version.
#[path = "src/built.rs"]
mod built;
#[path = "windows_version.rs"]
mod windows_version;

fn main() {
    println!("cargo:rerun-if-env-changed=COPPERCRAFT_BUILD");
    // A fresh timestamp belongs to a recompiled app, not an unchanged Cargo invocation.
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=windows_version.rs");
    let var = |name| std::env::var(name).unwrap_or_default();
    // Releases are built with MinGW. Another Windows toolchain goes without.
    if var("CARGO_CFG_TARGET_OS") == "windows" && var("CARGO_CFG_TARGET_ENV") == "gnu"
        && let Err(why) = windows_version::link(&var("CARGO_PKG_VERSION"), &var("CARGO_CFG_TARGET_ARCH"), var("OUT_DIR").as_ref())
    {
        println!("cargo:warning={why}");
    }

    // Packaging names the build by its time, which is then the same for every system.
    let named = std::env::var("COPPERCRAFT_BUILD").ok().and_then(|b| built::run_time(b.rsplit_once('.')?.1.parse().ok()?));
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok());
    if let Some(at) = named.or_else(now) {
        println!("cargo:rustc-env=COPPERCRAFT_BUILT={at}");
    }
}
