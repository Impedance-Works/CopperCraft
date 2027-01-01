//! The version that Windows shows for the program, linked in as a resource. Used by build.rs.
use std::path::Path;
use std::process::Command;

/// The resource script for `version`, which is numbers with dots.
fn script(version: &str) -> String {
    // Each of the four numbers has 16 bits, and a beta's last one is larger. The text says it in full.
    let mut parts = version.split(['.', '-', '+']).map(|p| p.parse::<u16>().unwrap_or(0));
    let numbers = [(); 4].map(|()| parts.next().unwrap_or(0).to_string()).join(",");
    format!(
        r#"1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004L
FILETYPE 0x1L
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "ProductName", "CopperCraft"
      VALUE "FileDescription", "CopperCraft"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "coppercraft.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}

/// Compile the version into `out` with MinGW's resource compiler and have the programs linked with it.
pub fn link(version: &str, arch: &str, out: &Path) -> Result<(), String> {
    let (source, object) = (out.join("version.rc"), out.join("version.o"));
    std::fs::write(&source, script(version)).map_err(|e| e.to_string())?;
    let cross = format!("{arch}-w64-mingw32-windres");
    let built = [cross.as_str(), "windres"].iter().any(|windres| {
        Command::new(windres).args(["-O", "coff", "-i"]).arg(&source).arg("-o").arg(&object).status().is_ok_and(|s| s.success())
    });
    if !built {
        return Err(format!("{cross} could not compile the version resource"));
    }
    println!("cargo:rustc-link-arg-bins={}", object.display());
    Ok(())
}
