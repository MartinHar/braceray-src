//! Windows builds: embeds the app icon and the version info (Explorer → Properties →
//! Details) into `braceray.exe` with `winresource` (step 12d).
//!
//! Needs the Windows resource compiler, so it runs only when building *on* Windows for
//! Windows; a cross-check from macOS / Linux (`cargo clippy --target …-windows-msvc`)
//! skips it with a warning.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=assets/icon/braceray.ico");
    println!("cargo:rerun-if-changed=build.rs");
    let target_windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    if !target_windows {
        return Ok(());
    }
    if !std::env::var("HOST")
        .unwrap_or_default()
        .contains("windows")
    {
        println!("cargo:warning=not building on Windows: the .exe gets no icon / version info");
        return Ok(());
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon/braceray.ico")
        .set("ProductName", "Braceray")
        .set("FileDescription", "Braceray - viewer for huge JSON files")
        .set("CompanyName", "Martin Harutyunyan")
        .set("LegalCopyright", "© 2026 Martin Harutyunyan. MIT License.")
        .set("OriginalFilename", "Braceray.exe")
        .set("InternalName", "braceray");
    res.compile()?;
    Ok(())
}
