//! egui's built-in fonts have no Chinese or Japanese glyphs, so the system's CJK
//! fonts are added as fallbacks. Nothing is bundled: the app stays small.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{Context, FontData, FontDefinitions, FontFamily};

/// Tried in order; the first two that exist are used.
fn candidates() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "macos") {
        // Newer macOS versions keep PingFang among the downloadable font assets.
        paths.extend(find("/System/Library/AssetsV2", "PingFang.ttc", 3));
        for p in [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/Hiragino Sans GB.ttc",
            "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
            "/System/Library/Fonts/STHeiti Light.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
        ] {
            paths.push(p.into());
        }
    } else if cfg!(target_os = "windows") {
        let fonts = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
        for f in ["msjh.ttc", "msjh.ttf", "YuGothR.ttc", "meiryo.ttc", "msyh.ttc", "mingliu.ttc"] {
            paths.push(PathBuf::from(&fonts).join(f));
        }
    } else {
        for p in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        ] {
            paths.push(p.into());
        }
    }
    paths
}

/// Looks for `name` up to `depth` folders below `root`.
fn find(root: &str, name: &str, depth: usize) -> Vec<PathBuf> {
    fn walk(dir: &Path, name: &str, depth: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.file_name().is_some_and(|f| f == name) {
                out.push(path);
            } else if depth > 0 && path.is_dir() {
                walk(&path, name, depth - 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(Path::new(root), name, depth, &mut out);
    out
}

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let mut added = 0;
    for path in candidates() {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let name = format!("system-cjk-{added}");
        fonts.font_data.insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.clone());
        }
        added += 1;
        if added == 2 {
            break;
        }
    }
    ctx.set_fonts(fonts);
}
