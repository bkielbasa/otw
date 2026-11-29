//! The desktop's background: one of OTW's own (gradients and colours) or
//! a picture (BMP, PNG, JPEG) placed by a fit mode on a colour.
//!
//! Each user's is kept where Windows keeps it, under
//! `HKEY_CURRENT_USER\Control Panel\Desktop` (`Wallpaper`,
//! `WallpaperStyle`, `TileWallpaper`) and `...\Control Panel\Colors`
//! (`Background`), with OTW's own backgrounds named in `OtwBackground`.
//! The one on the screen now is also here, for programs'
//! `SystemParametersInfo(SPI_GETDESKWALLPAPER)`, and what they set with
//! `SPI_SETDESKWALLPAPER` reaches the shell from here.
//!
//! [`render`] makes the whole background for a screen once (the picture
//! scaled once per change); the desktop copies it into its frames.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::gfx::{Rgb, Surface};
use crate::win32::registry;

/// How a picture covers the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fit {
    /// Fills the screen, cut at the edges if its shape differs.
    Fill,
    /// Whole, as large as fits, the colour round it.
    Fit,
    /// Stretched to the screen's size.
    Stretch,
    /// Its own size, in the middle.
    Centre,
    /// Its own size, repeated from the top-left corner.
    Tile,
}

pub const FITS: [Fit; 5] = [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Centre, Fit::Tile];

impl Fit {
    pub fn label(self) -> &'static str {
        match self {
            Fit::Fill => "Fill",
            Fit::Fit => "Fit",
            Fit::Stretch => "Stretch",
            Fit::Centre => "Centre",
            Fit::Tile => "Tile",
        }
    }

    /// Windows' `WallpaperStyle` and `TileWallpaper` for it.
    pub fn registry(self) -> (&'static str, &'static str) {
        match self {
            Fit::Fill => ("10", "0"),
            Fit::Fit => ("6", "0"),
            Fit::Stretch => ("2", "0"),
            Fit::Centre => ("0", "0"),
            Fit::Tile => ("0", "1"),
        }
    }

    /// The mode `WallpaperStyle` and `TileWallpaper` name (Span, 22, is
    /// Fill on one screen).
    pub fn from_registry(style: &str, tile: &str) -> Fit {
        match style.trim() {
            "10" | "22" => Fit::Fill,
            "6" => Fit::Fit,
            "2" => Fit::Stretch,
            _ if tile.trim() == "1" => Fit::Tile,
            _ => Fit::Centre,
        }
    }
}

/// One of OTW's own backgrounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preset {
    pub name: &'static str,
    /// From the top of the screen to the bottom (the same twice: a
    /// colour).
    pub top: Rgb,
    pub bottom: Rgb,
}

impl Preset {
    pub fn is_gradient(&self) -> bool {
        self.top != self.bottom
    }
}

/// OTW's backgrounds: quiet gradients, darker towards the taskbar, then
/// plain colours. The first is the one a new user has.
pub const PRESETS: &[Preset] = &[
    Preset { name: "Slate", top: 0x232733, bottom: 0x14161B },
    Preset { name: "Dusk", top: 0x34304F, bottom: 0x13141F },
    Preset { name: "Lagoon", top: 0x154150, bottom: 0x0A1A22 },
    Preset { name: "Ember", top: 0x4A2C25, bottom: 0x181314 },
    Preset { name: "Moss", top: 0x2E3D2C, bottom: 0x121712 },
    Preset { name: "Graphite", top: 0x1F2127, bottom: 0x1F2127 },
    Preset { name: "Navy", top: 0x172840, bottom: 0x172840 },
    Preset { name: "Pine", top: 0x1E352A, bottom: 0x1E352A },
    Preset { name: "Plum", top: 0x37253D, bottom: 0x37253D },
    Preset { name: "Sand", top: 0x8C7B62, bottom: 0x8C7B62 },
    Preset { name: "Fog", top: 0x6B7280, bottom: 0x6B7280 },
];

/// The colours offered round a picture (and as a plain background).
pub const COLOURS: [Rgb; 8] = [0x000000, 0x1F2127, 0x172840, 0x1E352A, 0x37253D, 0x8C7B62, 0x6B7280, 0xFFFFFF];

/// A user's background.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wallpaper {
    /// The picture's Windows path (`C:\Users\...\photo.jpg`); empty: none.
    pub image: String,
    pub fit: Fit,
    /// Round the picture, and the whole screen without a picture or
    /// preset (Windows' `Background` colour).
    pub colour: Rgb,
    /// OTW's background shown without a picture (`PRESETS`' name); None:
    /// the colour.
    pub preset: Option<&'static str>,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self { image: String::new(), fit: Fit::Fill, colour: 0x000000, preset: Some(PRESETS[0].name) }
    }
}

fn desktop_key(hkcu: &str) -> String {
    format!("{hkcu}\\Control Panel\\Desktop")
}

fn colours_key(hkcu: &str) -> String {
    format!("{hkcu}\\Control Panel\\Colors")
}

fn text(path: &str, value: &str) -> Option<String> {
    registry::query(path, value).map(|(_, data)| crate::win32::unicode::ansi_to_string(&data))
}

/// `"R G B"`, as Windows writes colours.
pub fn parse_colour(text: &str) -> Option<Rgb> {
    let parts: Vec<u32> = text.split_whitespace().map(|p| p.parse::<u32>().ok().filter(|&v| v <= 255)).collect::<Option<_>>()?;
    match parts[..] {
        [r, g, b] => Some(r << 16 | g << 8 | b),
        _ => None,
    }
}

pub fn colour_text(colour: Rgb) -> String {
    format!("{} {} {}", colour >> 16 & 0xFF, colour >> 8 & 0xFF, colour & 0xFF)
}

impl Wallpaper {
    pub fn preset(&self) -> Option<&'static Preset> {
        let name = self.preset?;
        PRESETS.iter().find(|p| p.name == name)
    }

    /// The user's (`hkcu`: their `HKEY_USERS\<SID>`), as the registry has
    /// it; what is not there is the default.
    pub fn load(hkcu: &str) -> Wallpaper {
        let desktop = desktop_key(hkcu);
        let mut wallpaper = Wallpaper::default();
        if let Some(image) = text(&desktop, "Wallpaper") {
            wallpaper.image = image;
        }
        let style = text(&desktop, "WallpaperStyle").unwrap_or_default();
        let tile = text(&desktop, "TileWallpaper").unwrap_or_default();
        if !style.is_empty() || !tile.is_empty() {
            wallpaper.fit = Fit::from_registry(&style, &tile);
        }
        if let Some(colour) = text(&colours_key(hkcu), "Background").as_deref().and_then(parse_colour) {
            wallpaper.colour = colour;
        }
        if let Some(name) = text(&desktop, "OtwBackground") {
            wallpaper.preset = PRESETS.iter().find(|p| p.name.eq_ignore_ascii_case(name.trim())).map(|p| p.name);
        }
        wallpaper
    }

    /// Keep it as the user's.
    pub fn save(&self, hkcu: &str) {
        let desktop = desktop_key(hkcu);
        let (style, tile) = self.fit.registry();
        let ansi = crate::win32::unicode::string_to_ansi;
        registry::set_string(&desktop, "Wallpaper", &ansi(&self.image));
        registry::set_string(&desktop, "WallpaperStyle", style.as_bytes());
        registry::set_string(&desktop, "TileWallpaper", tile.as_bytes());
        registry::set_string(&desktop, "OtwBackground", self.preset.unwrap_or("").as_bytes());
        registry::set_string(&colours_key(hkcu), "Background", colour_text(self.colour).as_bytes());
        registry::flush();
    }
}

/// The background on the screen now, and changes programs ask for.
struct Shown {
    wallpaper: Option<Wallpaper>,
    /// Bumped by each change.
    generation: u64,
    /// Who changed it last: the shell (false) or a program (true), and
    /// whether that program asked for it to be kept (SPIF_UPDATEINIFILE).
    by_program: bool,
    keep: bool,
}

#[cfg(not(test))]
static SHOWN: std::sync::Mutex<Shown> = std::sync::Mutex::new(Shown { wallpaper: None, generation: 0, by_program: false, keep: false });

#[cfg(test)]
thread_local! {
    /// Each test's own (tests run side by side).
    static SHOWN: std::cell::RefCell<Shown> = const { std::cell::RefCell::new(Shown { wallpaper: None, generation: 0, by_program: false, keep: false }) };
}

fn with_shown<R>(f: impl FnOnce(&mut Shown) -> R) -> R {
    #[cfg(not(test))]
    return f(&mut SHOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
    #[cfg(test)]
    return SHOWN.with(|shown| f(&mut shown.borrow_mut()));
}

/// The shell shows `wallpaper` (or none: no one logged on).
pub fn publish(wallpaper: Option<Wallpaper>) {
    with_shown(|shown| {
        shown.wallpaper = wallpaper;
        shown.generation += 1;
        shown.by_program = false;
    });
}

/// The background on the screen, if the shell has shown one.
pub fn current() -> Option<Wallpaper> {
    with_shown(|shown| shown.wallpaper.clone())
}

/// A program set the background (`keep`: also as the user's).
pub fn request(wallpaper: Wallpaper, keep: bool) {
    with_shown(|shown| {
        shown.wallpaper = Some(wallpaper);
        shown.generation += 1;
        shown.by_program = true;
        shown.keep = keep;
    });
}

/// What a program set since `generation`: the background, whether to
/// keep it, and the generation now.
pub fn requested_since(generation: u64) -> Option<(Wallpaper, bool, u64)> {
    with_shown(|shown| (shown.by_program && shown.generation != generation).then(|| (shown.wallpaper.clone().unwrap_or_default(), shown.keep, shown.generation)))
}

pub fn generation() -> u64 {
    with_shown(|shown| shown.generation)
}

/// The picture formats this reads, by a file's name.
pub fn is_picture(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".bmp", ".dib", ".png", ".jpg", ".jpeg", ".jpe", ".jfif"].iter().any(|ext| lower.ends_with(ext))
}

/// A picture file's pixels: BMP, PNG or JPEG.
pub fn decode(bytes: &[u8]) -> Option<Surface> {
    if crate::win32::jpeg::is_jpeg(bytes) {
        return crate::win32::jpeg::decode(bytes);
    }
    if crate::win32::png::is_png(bytes) {
        let image = crate::win32::png::decode(bytes)?;
        let mut surface = Surface::new(image.width as i32, image.height as i32, 24);
        for (out, [r, g, b, a]) in surface.pixels.iter_mut().zip(image.pixels) {
            // Transparent parts over black, as Windows shows them.
            let (r, g, b, a) = (r as u32, g as u32, b as u32, a as u32);
            *out = (r * a / 255) << 16 | (g * a / 255) << 8 | b * a / 255;
        }
        return Some(surface);
    }
    if bytes.starts_with(b"BM") {
        return crate::win32::gdi::surface_from_bmp_file(bytes);
    }
    None
}

/// `source` resampled to `width` x `height`: averaged where it shrinks,
/// interpolated where it grows (a separable triangle filter).
pub fn resample(source: &Surface, width: i32, height: i32) -> Surface {
    if width <= 0 || height <= 0 || source.width <= 0 || source.height <= 0 {
        return Surface::new(width.max(0), height.max(0), 24);
    }
    if (width, height) == (source.width, source.height) {
        return source.clone();
    }
    let columns = weights(source.width, width);
    let rows = weights(source.height, height);
    // Across first, into rows of the new width.
    let mut across = vec![[0u32; 3]; (width * source.height) as usize];
    for y in 0..source.height as usize {
        let line = &source.pixels[y * source.width as usize..(y + 1) * source.width as usize];
        for (x, (first, taps)) in columns.iter().enumerate() {
            let mut sum = [0u32; 3];
            for (i, &w) in taps.iter().enumerate() {
                let p = line[*first + i];
                sum[0] += (p >> 16 & 0xFF) * w;
                sum[1] += (p >> 8 & 0xFF) * w;
                sum[2] += (p & 0xFF) * w;
            }
            across[y * width as usize + x] = sum.map(|s| (s + (1 << 13)) >> 14);
        }
    }
    let mut out = Surface::new(width, height, 24);
    for (y, (first, taps)) in rows.iter().enumerate() {
        for x in 0..width as usize {
            let mut sum = [0u32; 3];
            for (i, &w) in taps.iter().enumerate() {
                let p = across[(*first + i) * width as usize + x];
                sum[0] += p[0] * w;
                sum[1] += p[1] * w;
                sum[2] += p[2] * w;
            }
            let [r, g, b] = sum.map(|s| ((s + (1 << 13)) >> 14).min(255));
            out.pixels[y * width as usize + x] = r << 16 | g << 8 | b;
        }
    }
    out
}

/// For each of `to` positions: the first of `from` it takes, and their
/// weights (summing to 1 << 14).
fn weights(from: i32, to: i32) -> Vec<(usize, Vec<u32>)> {
    // In 1/4096ths of a source pixel.
    let scale = (from as i64 * 4096) / to as i64;
    let support = scale.max(4096);
    (0..to as i64)
        .map(|i| {
            let centre = (2 * i + 1) * scale / 2;
            let first = ((centre - support) / 4096).max(0);
            let last = ((centre + support + 4095) / 4096).min(from as i64);
            let mut taps: Vec<i64> = (first..last)
                .map(|s| {
                    let distance = ((s * 4096 + 2048) - centre).abs();
                    (support - distance).max(0)
                })
                .collect();
            let total: i64 = taps.iter().sum();
            if total == 0 {
                let nearest = (centre / 4096).clamp(0, from as i64 - 1);
                return (nearest as usize, vec![1 << 14]);
            }
            let mut sum = 0;
            for t in taps.iter_mut() {
                *t = *t * (1 << 14) / total;
                sum += *t;
            }
            // What rounding lost goes to the largest.
            if let Some(max) = taps.iter_mut().max() {
                *max += (1 << 14) - sum;
            }
            (first as usize, taps.into_iter().map(|t| t as u32).collect())
        })
        .collect()
}

/// Copy `image` onto `target` with its top-left corner at (x, y),
/// clipped.
fn place(target: &mut Surface, image: &Surface, x: i32, y: i32) {
    let x0 = x.max(0);
    let x1 = (x + image.width).min(target.width);
    if x1 <= x0 {
        return;
    }
    for ty in y.max(0)..(y + image.height).min(target.height) {
        let from = ((ty - y) * image.width + (x0 - x)) as usize;
        let to = (ty * target.width + x0) as usize;
        let n = (x1 - x0) as usize;
        target.pixels[to..to + n].copy_from_slice(&image.pixels[from..from + n]);
    }
}

/// The part of `image` in the rectangle (x, y, width, height).
fn crop(image: &Surface, x: i32, y: i32, width: i32, height: i32) -> Surface {
    let mut out = Surface::new(width, height, 24);
    place(&mut out, image, -x, -y);
    out
}

/// The background without a picture: the preset's gradient (or colour),
/// else the colour.
fn fill_background(surface: &mut Surface, wallpaper: &Wallpaper) {
    let (top, bottom) = match wallpaper.preset() {
        Some(preset) if wallpaper.image.is_empty() => (preset.top, preset.bottom),
        _ => (wallpaper.colour, wallpaper.colour),
    };
    let height = surface.height.max(1);
    for y in 0..surface.height {
        let colour = blend(top, bottom, y, height);
        let row = (y * surface.width) as usize;
        surface.pixels[row..row + surface.width as usize].fill(colour);
    }
}

/// From `a` at 0 to `b` at `of`, at `at`.
pub fn blend(a: Rgb, b: Rgb, at: i32, of: i32) -> Rgb {
    let t = at.clamp(0, of.max(1)) as u32;
    let h = of.max(1) as u32;
    let channel = |shift: u32| (((a >> shift) & 0xFF) * (h - t) + ((b >> shift) & 0xFF) * t) / h;
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

/// The whole background for a `width` x `height` screen: `image` is the
/// picture's pixels (None: there is none, or it could not be read).
pub fn render(wallpaper: &Wallpaper, image: Option<&Surface>, width: i32, height: i32) -> Surface {
    let mut surface = Surface::new(width, height, 24);
    fill_background(&mut surface, wallpaper);
    let Some(image) = image.filter(|i| i.width > 0 && i.height > 0 && !wallpaper.image.is_empty()) else {
        return surface;
    };
    let (iw, ih) = (image.width as i64, image.height as i64);
    let (w, h) = (width as i64, height as i64);
    match wallpaper.fit {
        Fit::Stretch => place(&mut surface, &resample(image, width, height), 0, 0),
        Fit::Fill => {
            // The middle of the picture with the screen's shape.
            let (cw, ch) = if iw * h > ih * w { ((ih * w / h).max(1), ih) } else { (iw, (iw * h / w).max(1)) };
            let part = crop(image, ((iw - cw) / 2) as i32, ((ih - ch) / 2) as i32, cw as i32, ch as i32);
            place(&mut surface, &resample(&part, width, height), 0, 0);
        }
        Fit::Fit => {
            let (fw, fh) = if iw * h > ih * w { (w, (ih * w / iw).max(1)) } else { ((iw * h / ih).max(1), h) };
            let scaled = resample(image, fw as i32, fh as i32);
            place(&mut surface, &scaled, ((w - fw) / 2) as i32, ((h - fh) / 2) as i32);
        }
        Fit::Centre => place(&mut surface, image, ((w - iw) / 2) as i32, ((h - ih) / 2) as i32),
        Fit::Tile => {
            for y in (0..height).step_by(image.height as usize) {
                for x in (0..width).step_by(image.width as usize) {
                    place(&mut surface, image, x, y);
                }
            }
        }
    }
    surface
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    fn solid(width: i32, height: i32, colour: Rgb) -> Surface {
        let mut surface = Surface::new(width, height, 24);
        surface.pixels.fill(colour);
        surface
    }

    fn at(surface: &Surface, x: i32, y: i32) -> Rgb {
        surface.pixels[(y * surface.width + x) as usize]
    }

    fn picture(fit: Fit) -> Wallpaper {
        Wallpaper { image: "C:\\pic.bmp".into(), fit, colour: 0x0000FF, preset: None }
    }

    #[test]
    fn fit_modes_are_kept_as_windows_keeps_them() {
        for fit in FITS {
            let (style, tile) = fit.registry();
            assert_eq!(Fit::from_registry(style, tile), fit);
        }
        assert_eq!(Fit::Fill.registry(), ("10", "0"));
        assert_eq!(Fit::Tile.registry(), ("0", "1"));
        // Span (one screen) fills; an unknown style is centred.
        assert_eq!(Fit::from_registry("22", "0"), Fit::Fill);
        assert_eq!(Fit::from_registry("", ""), Fit::Centre);
        assert_eq!(parse_colour("58 110 165"), Some(0x3A6EA5));
        assert_eq!(parse_colour("1 2"), None);
        assert_eq!(parse_colour("256 0 0"), None);
        assert_eq!(colour_text(0x3A6EA5), "58 110 165");
    }

    #[test]
    fn a_users_background_is_kept_in_their_registry_key() {
        let root = std::env::temp_dir().join(format!("otw-wallpaper-registry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("WINDOWS")).unwrap();
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.clone()));
        let hkcu = "HKEY_USERS\\S-1-5-21-1-2-3-1001";
        // Nothing kept: OTW's first background.
        assert_eq!(Wallpaper::load(hkcu), Wallpaper::default());
        assert_eq!(Wallpaper::default().preset, Some("Slate"));
        let chosen = Wallpaper { image: "C:\\Users\\Ann\\Pictures\\lake.jpg".into(), fit: Fit::Tile, colour: 0x112233, preset: Some("Dusk") };
        chosen.save(hkcu);
        let desktop = format!("{hkcu}\\Control Panel\\Desktop");
        assert_eq!(registry::query(&desktop, "Wallpaper").unwrap().1, b"C:\\Users\\Ann\\Pictures\\lake.jpg");
        assert_eq!(registry::query(&desktop, "WallpaperStyle").unwrap().1, b"0");
        assert_eq!(registry::query(&desktop, "TileWallpaper").unwrap().1, b"1");
        assert_eq!(registry::query(&format!("{hkcu}\\Control Panel\\Colors"), "Background").unwrap().1, b"17 34 51");
        assert_eq!(Wallpaper::load(hkcu), chosen);
        // On drive C:, for the next start.
        let file = std::fs::read_to_string(root.join("WINDOWS/REGISTRY.REG")).unwrap();
        assert!(file.contains("lake.jpg"));
        // Another user's is their own.
        assert_eq!(Wallpaper::load("HKEY_USERS\\S-1-5-21-1-2-3-1002"), Wallpaper::default());
        // A plain colour: no preset.
        Wallpaper { image: String::new(), preset: None, ..chosen.clone() }.save(hkcu);
        assert_eq!(Wallpaper::load(hkcu).preset, None);
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_first_background_is_the_desktops_old_gradient() {
        let view = render(&Wallpaper::default(), None, 40, 700);
        for y in [0, 350, 699] {
            assert_eq!(at(&view, 20, y), crate::win32::theme::desktop_shade(y, 700));
        }
        // A plain colour, and a picture that could not be read: the colour.
        let plain = Wallpaper { preset: None, colour: 0x123456, ..Wallpaper::default() };
        assert!(render(&plain, None, 4, 4).pixels.iter().all(|&p| p == 0x123456));
        assert!(render(&picture(Fit::Fill), None, 4, 4).pixels.iter().all(|&p| p == 0x0000FF));
        // OTW's preset shows only without a picture.
        let red = solid(2, 2, 0xFF0000);
        let over = Wallpaper { preset: Some("Dusk"), ..picture(Fit::Centre) };
        assert_eq!(at(&render(&over, Some(&red), 6, 6), 0, 0), 0x0000FF);
    }

    #[test]
    fn each_fit_mode_places_the_picture_as_windows_does() {
        // A 4x2 picture on an 8x8 screen.
        let red = solid(4, 2, 0xFF0000);
        let fit = render(&picture(Fit::Fit), Some(&red), 8, 8);
        // Whole, 8x4, in the middle: the colour above and below.
        assert_eq!(at(&fit, 0, 0), 0x0000FF);
        assert_eq!(at(&fit, 0, 2), 0xFF0000);
        assert_eq!(at(&fit, 7, 5), 0xFF0000);
        assert_eq!(at(&fit, 7, 6), 0x0000FF);
        // Fill and Stretch cover all of it.
        for mode in [Fit::Fill, Fit::Stretch] {
            assert!(render(&picture(mode), Some(&red), 8, 8).pixels.iter().all(|&p| p == 0xFF0000), "{mode:?}");
        }
        // Centre: its own size, in the middle.
        let centre = render(&picture(Fit::Centre), Some(&red), 8, 8);
        assert_eq!((at(&centre, 2, 3), at(&centre, 5, 4), at(&centre, 1, 3), at(&centre, 2, 2)), (0xFF0000, 0xFF0000, 0x0000FF, 0x0000FF));
        // Tile: repeated from the corner.
        let mut two = solid(2, 2, 0xFF0000);
        two.pixels[3] = 0x00FF00;
        let tile = render(&picture(Fit::Tile), Some(&two), 5, 5);
        assert_eq!((at(&tile, 0, 0), at(&tile, 1, 1), at(&tile, 3, 3), at(&tile, 4, 4)), (0xFF0000, 0x00FF00, 0x00FF00, 0xFF0000));
        // Fill cuts the sides of a wide picture: its middle shows.
        let mut wide = solid(6, 2, 0xFF0000);
        for y in 0..2 {
            wide.pixels[y * 6] = 0x00FF00;
            wide.pixels[y * 6 + 5] = 0x00FF00;
        }
        assert!(render(&picture(Fit::Fill), Some(&wide), 4, 4).pixels.iter().all(|&p| p == 0xFF0000));
    }

    #[test]
    fn resampling_averages_when_shrinking_and_keeps_flat_colour() {
        let mut stripes = Surface::new(4, 1, 24);
        stripes.pixels.copy_from_slice(&[0x000000, 0xFFFFFF, 0x000000, 0xFFFFFF]);
        let half = resample(&stripes, 2, 1);
        for p in half.pixels {
            let level = p & 0xFF;
            assert!((100..=155).contains(&level), "{p:#x}");
        }
        let flat = resample(&solid(7, 5, 0x336699), 23, 3);
        assert_eq!((flat.width, flat.height), (23, 3));
        assert!(flat.pixels.iter().all(|&p| p == 0x336699));
        let big = resample(&solid(1000, 10, 0x808080), 3, 1);
        assert!(big.pixels.iter().all(|&p| p == 0x808080));
    }

    #[test]
    fn pictures_are_read_as_bmp_png_and_jpeg() {
        assert!(is_picture("Lake.JPG") && is_picture("a.jpeg") && is_picture("b.png") && is_picture("c.bmp"));
        assert!(!is_picture("notes.txt") && !is_picture("jpg"));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries/test-images");
        let jpeg = decode(&std::fs::read(dir.join("base420.jpg")).unwrap()).unwrap();
        assert_eq!((jpeg.width, jpeg.height), (61, 45));
        // A 2x1 24-bit BMP, bottom row first.
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&(54u32 + 8).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        for v in [40u32, 2, 1] {
            bmp.extend_from_slice(&v.to_le_bytes());
        }
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&[0; 24]);
        bmp.extend_from_slice(&[0, 0, 255, 255, 0, 0, 0, 0]);
        let image = decode(&bmp).unwrap();
        assert_eq!((image.width, image.height, image.pixels[0], image.pixels[1]), (2, 1, 0xFF0000, 0x0000FF));
        assert!(decode(b"not a picture").is_none());
    }

    #[test]
    fn a_programs_change_reaches_the_shell_once() {
        publish(Some(Wallpaper::default()));
        let seen = generation();
        assert_eq!(requested_since(seen), None, "the shell's own");
        let asked = picture(Fit::Fit);
        request(asked.clone(), true);
        assert_eq!(current(), Some(asked.clone()), "programs see it at once");
        let (wallpaper, keep, now) = requested_since(seen).unwrap();
        assert_eq!((wallpaper, keep), (asked.clone(), true));
        assert_eq!(requested_since(now), None);
        // The shell shows it: no longer a request.
        publish(Some(asked));
        assert_eq!(requested_since(now), None);
    }
}
