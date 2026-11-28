//! Renders `crates/braceray-app/assets/icon/icon.svg` (and `icon-small.svg` for 16 and 32 px)
//! to PNG files, `braceray.ico` (Windows) and `braceray.icns` (macOS).
//!
//! Run `cargo run -p braceray-icon` after changing an SVG and commit the outputs; normal
//! builds only read the committed files.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use resvg::{tiny_skia, usvg};

/// PNG sizes written next to the SVGs.
const SIZES: [u32; 8] = [16, 32, 48, 64, 128, 256, 512, 1024];
/// Sizes up to this use `icon-small.svg` (heavier strokes, no glow).
const SMALL_MAX: u32 = 32;
/// Sizes in the Windows `.ico`.
const ICO_SIZES: [u32; 6] = [16, 32, 48, 64, 128, 256];
/// Sizes in the macOS `.icns` (32 and 64 double as the @2x of 16 and 32).
const ICNS_SIZES: [u32; 7] = [16, 32, 64, 128, 256, 512, 1024];

fn main() -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/braceray-app/assets/icon");
    let big = load(&dir.join("icon.svg"))?;
    let small = load(&dir.join("icon-small.svg"))?;
    let mut pngs = Vec::new();
    for size in SIZES {
        let tree = if size <= SMALL_MAX { &small } else { &big };
        let png = render(tree, size)?;
        let path = dir.join(format!("icon-{size}.png"));
        fs::write(&path, &png).with_context(|| format!("writing {}", path.display()))?;
        pngs.push((size, png));
    }
    write_ico(&dir.join("braceray.ico"), &pngs)?;
    write_icns(&dir.join("braceray.icns"), &pngs)?;
    println!("icon files written to {}", dir.display());
    Ok(())
}

fn load(path: &PathBuf) -> Result<usvg::Tree> {
    let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    usvg::Tree::from_data(&data, &usvg::Options::default())
        .with_context(|| format!("parsing {}", path.display()))
}

fn render(tree: &usvg::Tree, size: u32) -> Result<Vec<u8>> {
    let mut pixmap = tiny_skia::Pixmap::new(size, size).context("pixmap")?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.encode_png().context("encoding PNG")
}

fn png_of(pngs: &[(u32, Vec<u8>)], size: u32) -> Result<&[u8]> {
    pngs.iter()
        .find(|(s, _)| *s == size)
        .map(|(_, p)| p.as_slice())
        .with_context(|| format!("no {size} px PNG"))
}

fn write_ico(path: &Path, pngs: &[(u32, Vec<u8>)]) -> Result<()> {
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in ICO_SIZES {
        let image = ico::IconImage::read_png(std::io::Cursor::new(png_of(pngs, size)?))?;
        dir.add_entry(ico::IconDirEntry::encode(&image)?);
    }
    dir.write(fs::File::create(path)?)?;
    Ok(())
}

fn write_icns(path: &Path, pngs: &[(u32, Vec<u8>)]) -> Result<()> {
    let mut family = icns::IconFamily::new();
    for size in ICNS_SIZES {
        let image = icns::Image::read_png(std::io::Cursor::new(png_of(pngs, size)?))?;
        family.add_icon(&image)?;
    }
    family.write(fs::File::create(path)?)?;
    Ok(())
}
