//! Says when the app was built, in UTC seconds; the app shows it in the viewer's own time zone.
#[path = "src/built.rs"]
mod built;

fn main() {
    println!("cargo:rerun-if-env-changed=COPPERCRAFT_BUILD");
    // A fresh timestamp belongs to a recompiled app, not an unchanged Cargo invocation.
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=build.rs");

    // Packaging names the build by its time, which is then the same for every system.
    let named = std::env::var("COPPERCRAFT_BUILD").ok().and_then(|b| built::run_time(b.rsplit_once('.')?.1.parse().ok()?));
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().and_then(|d| i64::try_from(d.as_secs()).ok());
    if let Some(at) = named.or_else(now) {
        println!("cargo:rustc-env=COPPERCRAFT_BUILT={at}");
    }
}
