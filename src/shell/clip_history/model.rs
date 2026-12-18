//! What clipboard history keeps, and its rules, without the shell: which
//! copies are kept (never one a program marks private), what each is
//! (text, a link, a picture, files), the limits, pinning, searching, and
//! the pinned items' file.
//!
//! The history looks at the session's clipboard only when a change is
//! whole (`clipboard::System::notified`, the moment its listeners hear of
//! it), so a password manager's "keep it private" format is always seen
//! together with the password it marks.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::fold::{self, Fold};
use super::super::icons::Bitmap;
use crate::win32::clipboard::{self as clip, ClipFormat, CF_DIB, CF_DIBV5, CF_HDROP, CF_TEXT, CF_UNICODETEXT};

/// The most items kept that are not pinned, as on Windows; the oldest
/// go first.
pub const MAX_ITEMS: usize = 25;
/// The most pinned items.
pub const MAX_PINNED: usize = 25;
/// The largest copy kept, as on Windows (4 MB, as kept: large formats
/// are kept compressed): a bigger one is pasted as usual but not kept.
pub const MAX_ITEM_BYTES: usize = 4 << 20;
/// The largest copy looked at, before compressing: a picture of a 4K
/// screen at 32 bits (33 MB) fits.
pub const MAX_RAW_BYTES: usize = 64 << 20;
/// Formats from this size are kept compressed (deflate): a screen-sized
/// picture is megabytes as it is and mostly runs of the same colour.
const PACK_AT: usize = 64 << 10;
/// What every item together may take; past it the oldest unpinned go.
pub const MAX_TOTAL_BYTES: usize = 48 << 20;
/// A picture's thumbnail fits in this square (kept with the item).
pub const THUMB: i32 = 160;

/// A program saying "keep this out of clipboard history and sync":
/// present at all, the copy is private (Windows' rule).
pub const EXCLUDE: &str = "ExcludeClipboardContentFromMonitorProcessing";
/// A DWORD: 0 keeps the copy out of the history, 1 lets it in.
pub const CAN_INCLUDE: &str = "CanIncludeInClipboardHistory";
/// The older convention (KeePass, clipboard viewers): ignore this copy.
pub const VIEWER_IGNORE: &str = "Clipboard Viewer Ignore";

/// Formats that point at a live object in the program that copied (OLE's
/// links and embeddings): worthless, even harmful, once it has gone, so
/// they are not kept.
const LIVE: &[&str] = &["Ole Private Data", "DataObject", "Object Descriptor", "Link Source Descriptor", "Embed Source", "Link Source", "Embedded Object", "Native", "OwnerLink", "ObjectLink"];

/// What a copy is: its filter and the word for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Content {
    Text,
    /// Text that is one web address.
    Link,
    Image,
    Files,
}

impl Content {
    pub fn word(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Link => "Link",
            Self::Image => "Image",
            Self::Files => "Files",
        }
    }
}

/// The list's filter (Tab goes through them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    /// Text, links included.
    Text,
    Links,
    Images,
    Files,
}

impl Filter {
    pub const ALL: [Filter; 5] = [Filter::All, Filter::Text, Filter::Links, Filter::Images, Filter::Files];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Text => "Text",
            Self::Links => "Links",
            Self::Images => "Images",
            Self::Files => "Files",
        }
    }

    pub fn admits(self, content: Content) -> bool {
        match self {
            Self::All => true,
            Self::Text => matches!(content, Content::Text | Content::Link),
            Self::Links => content == Content::Link,
            Self::Images => content == Content::Image,
            Self::Files => content == Content::Files,
        }
    }

    /// The next (or previous) filter, round.
    pub fn step(self, back: bool) -> Self {
        let at = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        let n = Self::ALL.len();
        Self::ALL[if back { (at + n - 1) % n } else { (at + 1) % n }]
    }
}

/// One copy kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// For this session (pinned items get new ones when read back).
    pub id: u64,
    /// The formats, as the program put them (large ones compressed):
    /// given back whole on paste, see `formats`.
    kept: Vec<(ClipFormat, Kept)>,
    pub content: Content,
    /// The text (for files: their paths, one a line), searched and shown.
    pub text: String,
    /// A picture's size, and its thumbnail.
    pub image: Option<(i32, i32)>,
    pub thumb: Option<Bitmap>,
    /// The files' paths.
    pub files: Vec<String>,
    /// The program it came from ("Notepad"); empty when not known.
    pub source: String,
    /// When first and last copied (seconds since 1970), and how often.
    pub first: i64,
    pub last: i64,
    pub times: u32,
    pub pinned: bool,
    /// What it is, to know the same copy again.
    pub fingerprint: u64,
    /// What it takes, as kept.
    pub size: usize,
}

/// A format's data as kept.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kept {
    Raw(Vec<u8>),
    /// Deflated, and how long it is unpacked.
    Packed(Vec<u8>, usize),
}

impl Kept {
    fn new(data: Vec<u8>) -> Kept {
        if data.len() < PACK_AT {
            return Kept::Raw(data);
        }
        let packed = crate::archive::deflate::deflate(&data, 1);
        match packed.len() < data.len() {
            true => Kept::Packed(packed, data.len()),
            false => Kept::Raw(data),
        }
    }

    fn len(&self) -> usize {
        match self {
            Kept::Raw(data) | Kept::Packed(data, _) => data.len(),
        }
    }

    fn data(&self) -> Vec<u8> {
        match self {
            Kept::Raw(data) => data.clone(),
            Kept::Packed(packed, len) => crate::archive::inflate::inflate_at_most(packed, *len).unwrap_or_default(),
        }
    }
}

/// Why a copy was not kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skipped {
    /// The program marked it private.
    Private,
    /// Bigger than `MAX_ITEM_BYTES`.
    TooLarge,
    /// Nothing the history can show: empty, or only formats it does not
    /// know.
    Nothing,
}

/// Whether a program marked this copy private: Windows' two formats, and
/// the older "Clipboard Viewer Ignore".
pub fn private(entries: &[(ClipFormat, Vec<u8>)]) -> bool {
    entries.iter().any(|(format, data)| match format {
        ClipFormat::Named(name) if name.eq_ignore_ascii_case(EXCLUDE) || name.eq_ignore_ascii_case(VIEWER_IGNORE) => true,
        // Only an explicit 1 lets it in; 0, or a value too short to read,
        // keeps it out.
        ClipFormat::Named(name) if name.eq_ignore_ascii_case(CAN_INCLUDE) => data.get(..4).map_or(true, |d| u32::from_le_bytes([d[0], d[1], d[2], d[3]]) == 0),
        _ => false,
    })
}

/// A whole change as the history judges it: what is there, and the
/// private markers still only promised (`SetClipboardData(format, NULL)`)
/// with no data (a marker's presence is what counts; a promised
/// CanIncludeInClipboardHistory the owner never rendered keeps it out).
pub fn with_promised_markers(entries: &[(ClipFormat, Vec<u8>)], delayed: &[ClipFormat]) -> Vec<(ClipFormat, Vec<u8>)> {
    let mut out = entries.to_vec();
    for format in delayed {
        if named(format, &[EXCLUDE, VIEWER_IGNORE, CAN_INCLUDE]) && !out.iter().any(|(f, _)| f == format) {
            out.push((format.clone(), Vec::new()));
        }
    }
    out
}

/// The promised formats the history asks the owner to render, as
/// Windows' history asks for what it keeps when the copy happens: the
/// text (its Unicode form first) unless some form of it is there, the
/// picture likewise, dropped files, and CanIncludeInClipboardHistory
/// (its value decides). Nothing for a copy marked private, or none
/// promised.
pub fn promised_wanted(entries: &[(ClipFormat, Vec<u8>)], delayed: &[ClipFormat]) -> Vec<ClipFormat> {
    if delayed.is_empty() || delayed.iter().chain(entries.iter().map(|(f, _)| f)).any(|f| named(f, &[EXCLUDE, VIEWER_IGNORE])) {
        return Vec::new();
    }
    let there = |cf: u32| entries.iter().any(|(f, _)| *f == ClipFormat::Standard(cf));
    let promised = |cf: u32| delayed.contains(&ClipFormat::Standard(cf));
    let mut wanted = Vec::new();
    for family in [&[CF_UNICODETEXT, CF_TEXT, clip::CF_OEMTEXT][..], &[CF_DIB, CF_DIBV5, clip::CF_BITMAP][..], &[CF_HDROP][..]] {
        if family.iter().any(|&cf| there(cf)) {
            continue;
        }
        if let Some(&cf) = family.iter().find(|&&cf| promised(cf)) {
            wanted.push(ClipFormat::Standard(cf));
        }
    }
    if let Some(marker) = delayed.iter().find(|f| named(f, &[CAN_INCLUDE])) {
        wanted.push(marker.clone());
    }
    wanted
}

fn named(format: &ClipFormat, names: &[&str]) -> bool {
    matches!(format, ClipFormat::Named(name) if names.iter().any(|n| name.eq_ignore_ascii_case(n)))
}

fn find<'a>(entries: &'a [(ClipFormat, Vec<u8>)], cf: u32) -> Option<&'a [u8]> {
    entries.iter().find(|(f, _)| *f == ClipFormat::Standard(cf)).map(|(_, d)| d.as_slice())
}

/// The clipboard's text, from its Unicode form, else its ANSI one; CR LF
/// as LF.
pub fn text_of(entries: &[(ClipFormat, Vec<u8>)]) -> Option<String> {
    let text = if let Some(wide) = find(entries, CF_UNICODETEXT) {
        let units: Vec<u16> = wide.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
        String::from_utf16_lossy(&units)
    } else {
        let ansi = find(entries, CF_TEXT)?;
        let end = ansi.iter().position(|b| *b == 0).unwrap_or(ansi.len());
        crate::win32::unicode::ansi_to_string(&ansi[..end])
    };
    Some(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// FNV-1a, 64 bits: enough to know a copy again.
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash ^= 0xFF;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

/// Whether `text` is one web address.
pub fn is_link(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.contains(char::is_whitespace) || t.len() > 2048 {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    ["http://", "https://", "ftp://", "mailto:", "www."].iter().any(|p| lower.starts_with(p) && lower.len() > p.len() + 1)
}

/// A colour written as `#RGB` or `#RRGGBB`, as 0xRRGGBB.
pub fn colour(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        3 => {
            let v = u32::from_str_radix(hex, 16).ok()?;
            let (r, g, b) = ((v >> 8) & 0xF, (v >> 4) & 0xF, v & 0xF);
            Some((r * 17) << 16 | (g * 17) << 8 | b * 17)
        }
        _ => None,
    }
}

/// A picture made small enough for a thumbnail: each pixel the average
/// of the ones it stands for.
pub fn thumbnail(surface: &crate::win32::gfx::Surface, max: i32) -> Bitmap {
    let (w, h) = (surface.width.max(1), surface.height.max(1));
    let (tw, th) = if w >= h { (max.min(w), (h * max.min(w) / w).max(1)) } else { ((w * max.min(h) / h).max(1), max.min(h)) };
    let mut pixels = Vec::with_capacity((tw * th) as usize);
    for ty in 0..th {
        let (y0, y1) = (ty * h / th, ((ty + 1) * h / th).max(ty * h / th + 1));
        for tx in 0..tw {
            let (x0, x1) = (tx * w / tw, ((tx + 1) * w / tw).max(tx * w / tw + 1));
            // At most 4x4 samples a pixel: quick for big pictures.
            let (sx, sy) = (((x1 - x0) / 4).max(1), ((y1 - y0) / 4).max(1));
            let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
            let mut y = y0;
            while y < y1 {
                let mut x = x0;
                while x < x1 {
                    if let Some(c) = surface.get(x, y) {
                        r += (c >> 16) & 0xFF;
                        g += (c >> 8) & 0xFF;
                        b += c & 0xFF;
                        n += 1;
                    }
                    x += sx;
                }
                y += sy;
            }
            let n = n.max(1);
            pixels.push(Some((r / n) << 16 | (g / n) << 8 | (b / n)));
        }
    }
    Bitmap { width: tw, height: th, pixels }
}

/// A thumbnail in a square (transparent at its sides), for icons.
pub fn square(thumb: &Bitmap) -> Bitmap {
    let side = thumb.width.max(thumb.height).max(1);
    let (dx, dy) = ((side - thumb.width) / 2, (side - thumb.height) / 2);
    let mut pixels = vec![None; (side * side) as usize];
    for y in 0..thumb.height {
        for x in 0..thumb.width {
            pixels[((y + dy) * side + x + dx) as usize] = thumb.pixels[(y * thumb.width + x) as usize];
        }
    }
    Bitmap { width: side, height: side, pixels }
}

impl Item {
    /// The item for what is on the clipboard, or why there is none.
    pub fn capture(id: u64, entries: &[(ClipFormat, Vec<u8>)], source: &str, now: i64) -> Result<Item, Skipped> {
        if private(entries) {
            return Err(Skipped::Private);
        }
        // What is kept: everything but live objects' formats, and the
        // DIBV5 next to a DIB (it is made again from it on demand).
        let has_dib = find(entries, CF_DIB).is_some();
        let mut formats: Vec<(ClipFormat, Vec<u8>)> = entries
            .iter()
            .filter(|(f, _)| !named(f, LIVE) && !(has_dib && *f == ClipFormat::Standard(CF_DIBV5)))
            .cloned()
            .collect();
        let size = |formats: &[(ClipFormat, Vec<u8>)]| formats.iter().map(|(_, d)| d.len()).sum::<usize>();
        // Too big: the other formats go first, then the copy itself.
        let main = |f: &ClipFormat| matches!(f, ClipFormat::Standard(CF_TEXT | CF_UNICODETEXT | CF_DIB | CF_DIBV5 | CF_HDROP | clip::CF_LOCALE));
        if size(&formats) > MAX_RAW_BYTES {
            formats.retain(|(f, _)| main(f));
        }
        if size(&formats) > MAX_RAW_BYTES {
            return Err(Skipped::TooLarge);
        }
        let mut item = Item { id, kept: Vec::new(), content: Content::Text, text: String::new(), image: None, thumb: None, files: Vec::new(), source: source.to_string(), first: now, last: now, times: 1, pinned: false, fingerprint: 0, size: 0 };
        if !item.describe(&formats) {
            return Err(Skipped::Nothing);
        }
        let pack = |formats: Vec<(ClipFormat, Vec<u8>)>| -> Vec<(ClipFormat, Kept)> { formats.into_iter().map(|(f, d)| (f, Kept::new(d))).collect() };
        let kept_size = |kept: &[(ClipFormat, Kept)]| kept.iter().map(|(_, k)| k.len()).sum::<usize>();
        let (others, mains): (Vec<_>, Vec<_>) = formats.into_iter().partition(|(f, _)| !main(f));
        item.kept = pack(mains);
        if kept_size(&item.kept) > MAX_ITEM_BYTES {
            return Err(Skipped::TooLarge);
        }
        // The other formats too, while the whole stays under the limit.
        let others = pack(others);
        if kept_size(&item.kept) + kept_size(&others) <= MAX_ITEM_BYTES {
            item.kept.extend(others);
        }
        item.size = kept_size(&item.kept);
        Ok(item)
    }

    /// One of the files of a files item, as an item of its own (for its
    /// icon); without the formats.
    pub fn file(&self, path: &str) -> Item {
        Item { id: self.id, kept: Vec::new(), content: Content::Files, text: path.to_string(), image: None, thumb: None, files: vec![path.to_string()], source: self.source.clone(), first: self.first, last: self.last, times: 1, pinned: false, fingerprint: 0, size: 0 }
    }

    /// The formats, as the program put them on the clipboard.
    pub fn formats(&self) -> Vec<(ClipFormat, Vec<u8>)> {
        self.kept.iter().map(|(f, k)| (f.clone(), k.data())).collect()
    }

    /// Work out what the item is from its formats (files, a picture,
    /// text); false when it is none of them.
    fn describe(&mut self, formats: &[(ClipFormat, Vec<u8>)]) -> bool {
        if let Some(drop) = find(formats, CF_HDROP) {
            let (names, _) = clip::dropped_files(drop);
            self.files = names.iter().map(|n| String::from_utf16_lossy(n)).collect();
            if !self.files.is_empty() {
                self.content = Content::Files;
                self.text = self.files.join("\n");
                self.fingerprint = fnv(&[b"files", self.text.to_ascii_lowercase().as_bytes()]);
                return true;
            }
        }
        if let Some(text) = text_of(formats).filter(|t| !t.trim().is_empty()) {
            self.content = if is_link(&text) { Content::Link } else { Content::Text };
            self.fingerprint = fnv(&[b"text", text.as_bytes()]);
            self.text = text;
            return true;
        }
        let dib = find(formats, CF_DIB).or_else(|| find(formats, CF_DIBV5));
        if let Some(surface) = dib.and_then(clip::dib_to_surface) {
            self.content = Content::Image;
            self.image = Some((surface.width, surface.height));
            self.thumb = Some(thumbnail(&surface, THUMB));
            self.fingerprint = fnv(&[b"image", dib.unwrap_or_default()]);
            return true;
        }
        false
    }

    /// One line for the list: the text's first line (spaces squeezed), a
    /// picture's size, the files' names.
    pub fn title(&self) -> String {
        match self.content {
            Content::Text | Content::Link => {
                let line = self.text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
                let mut out = String::new();
                for word in line.split_whitespace() {
                    if !out.is_empty() {
                        out.push(' ');
                    }
                    out.push_str(word);
                    if out.len() > 200 {
                        break;
                    }
                }
                out
            }
            Content::Image => match self.image {
                Some((w, h)) => format!("Image, {w} x {h}"),
                None => String::from("Image"),
            },
            Content::Files => {
                let name = |p: &String| p.rsplit(['\\', '/']).next().unwrap_or(p).to_string();
                match self.files.len() {
                    0 => String::from("Files"),
                    1 => name(&self.files[0]),
                    n => format!("{} and {} more", name(&self.files[0]), n - 1),
                }
            }
        }
    }

    /// The colour the text names (`#2F6AD0`), shown as a swatch.
    pub fn colour(&self) -> Option<u32> {
        (self.content == Content::Text).then(|| colour(&self.text)).flatten()
    }

    /// What the item is, in words: "Text, 12 characters, 2 words",
    /// "Image, 640 x 480", "3 files".
    pub fn details(&self) -> String {
        match self.content {
            Content::Text | Content::Link => {
                let chars = self.text.chars().count();
                let words = self.text.split_whitespace().count();
                let lines = self.text.lines().count().max(1);
                let mut out = format!("{}, {} character{}, {} word{}", self.content.word(), chars, plural(chars), words, plural(words));
                if lines > 1 {
                    out.push_str(&format!(", {lines} lines"));
                }
                out
            }
            Content::Image => self.title(),
            Content::Files => format!("{} file{}", self.files.len(), plural(self.files.len())),
        }
    }

    /// Whether every word of `query` is in its text, its program's name
    /// or its kind, without case or accents (`shell::fold`: "zolw" finds
    /// "Żółw", "strasse" "Straße").
    pub fn matches(&self, query: &str) -> bool {
        let haystack = format!("{}\n{}\n{}", self.text, self.source, self.content.word());
        let (case, loose) = (fold::key(&haystack, Fold::Case), fold::key(&haystack, Fold::Loose));
        query.split_whitespace().all(|word| case.contains(&fold::key(word, Fold::Case)) || loose.contains(&fold::key(word, Fold::Loose)))
    }

    /// The formats for "Paste as plain text": the text alone.
    pub fn plain(&self) -> Option<Vec<(ClipFormat, Vec<u8>)>> {
        if !matches!(self.content, Content::Text | Content::Link | Content::Files) {
            return None;
        }
        let text = self.text.replace('\n', "\r\n");
        let mut unicode: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        unicode.extend([0, 0]);
        let mut ansi = crate::win32::unicode::string_to_ansi(&text);
        ansi.push(0);
        Some(vec![(ClipFormat::Standard(CF_UNICODETEXT), unicode), (ClipFormat::Standard(CF_TEXT), ansi)])
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// How long ago, in a few words: "Just now", "5 minutes ago",
/// "Yesterday", "3 days ago".
pub fn ago(now: i64, then: i64) -> String {
    let s = (now - then).max(0);
    let unit = |n: i64, word: &str| format!("{n} {word}{} ago", if n == 1 { "" } else { "s" });
    match s {
        0..=44 => String::from("Just now"),
        45..=3_599 => unit(((s + 30) / 60).min(59), "minute"),
        3_600..=86_399 => unit(s / 3_600, "hour"),
        86_400..=172_799 => String::from("Yesterday"),
        _ => unit(s / 86_400, "day"),
    }
}

/// What happened to a change of the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// Kept as a new item.
    New(u64),
    /// The same as an item already kept: that one moved to the top.
    Again(u64),
    Skipped(Skipped),
}

/// The history: newest first.
#[derive(Clone, Debug, Default)]
pub struct History {
    pub items: Vec<Item>,
    next: u64,
}

impl History {
    pub fn get(&self, id: u64) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    fn at(&self, id: u64) -> Option<usize> {
        self.items.iter().position(|i| i.id == id)
    }

    pub fn pinned_count(&self) -> usize {
        self.items.iter().filter(|i| i.pinned).count()
    }

    /// A change of the clipboard (whole): kept, known again, or skipped.
    pub fn observe(&mut self, entries: &[(ClipFormat, Vec<u8>)], source: &str, now: i64) -> Observed {
        self.next += 1;
        let item = match Item::capture(self.next, entries, source, now) {
            Ok(item) => item,
            Err(why) => return Observed::Skipped(why),
        };
        if let Some(at) = self.items.iter().position(|i| i.fingerprint == item.fingerprint && i.content == item.content) {
            // Copied again: it moves up, newest formats and all (a pinned
            // one stays pinned).
            let mut old = self.items.remove(at);
            old.kept = item.kept;
            old.size = item.size;
            old.last = now;
            old.times += 1;
            if !source.is_empty() {
                old.source = source.to_string();
            }
            let id = old.id;
            self.items.insert(0, old);
            return Observed::Again(id);
        }
        let id = item.id;
        self.items.insert(0, item);
        self.trim();
        Observed::New(id)
    }

    /// Put an item at the top again (pasted from the history: it is what
    /// the clipboard holds now).
    pub fn raise(&mut self, id: u64) {
        if let Some(at) = self.at(id) {
            let item = self.items.remove(at);
            self.items.insert(0, item);
        }
    }

    /// The limits: at most `MAX_ITEMS` unpinned and `MAX_TOTAL_BYTES` in
    /// all; the oldest unpinned go (never the newest).
    fn trim(&mut self) {
        let mut unpinned = 0;
        let mut total = 0;
        let mut keep = Vec::with_capacity(self.items.len());
        for (n, item) in self.items.iter().enumerate() {
            let fits = n == 0 || item.pinned || (unpinned < MAX_ITEMS && total + item.size <= MAX_TOTAL_BYTES);
            if fits {
                if !item.pinned {
                    unpinned += 1;
                }
                total += item.size;
            }
            keep.push(fits);
        }
        let mut flags = keep.into_iter();
        self.items.retain(|_| flags.next().unwrap_or(true));
    }

    /// Pin or unpin; Err when there are as many pinned as there may be.
    pub fn pin(&mut self, id: u64, on: bool) -> Result<(), String> {
        if on && self.pinned_count() >= MAX_PINNED && !self.get(id).is_some_and(|i| i.pinned) {
            return Err(format!("Up to {MAX_PINNED} items can be pinned: unpin one first."));
        }
        if let Some(at) = self.at(id) {
            self.items[at].pinned = on;
        }
        self.trim();
        Ok(())
    }

    pub fn delete(&mut self, id: u64) -> Option<Item> {
        let at = self.at(id)?;
        Some(self.items.remove(at))
    }

    /// "Clear all": the pinned items stay. How many went.
    pub fn clear(&mut self) -> usize {
        let before = self.items.len();
        self.items.retain(|i| i.pinned);
        before - self.items.len()
    }

    /// The items for a search and a filter: pinned first, then the rest,
    /// each newest first.
    pub fn find(&self, query: &str, filter: Filter) -> (Vec<u64>, Vec<u64>) {
        let hits = self.items.iter().filter(|i| filter.admits(i.content) && i.matches(query));
        let (pinned, rest): (Vec<&Item>, Vec<&Item>) = hits.partition(|i| i.pinned);
        (pinned.iter().map(|i| i.id).collect(), rest.iter().map(|i| i.id).collect())
    }

    /// Take pinned items read back from their file (after the ones there,
    /// without doubles).
    pub fn restore(&mut self, items: Vec<Item>) {
        for mut item in items {
            if let Some(same) = self.items.iter_mut().find(|i| i.fingerprint == item.fingerprint && i.content == item.content) {
                same.pinned = true;
                continue;
            }
            self.next += 1;
            item.id = self.next;
            item.pinned = true;
            self.items.push(item);
        }
    }
}

// ── The pinned items' file ───────────────────────────────────────────────

const MAGIC: &[u8; 8] = b"OTWCLIP1";

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// The pinned items, as their file keeps them: each one's formats as the
/// program gave them, where it came from and when.
pub fn encode(items: &[&Item]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    put_u32(&mut out, items.len() as u32);
    for item in items {
        out.extend_from_slice(&item.first.to_le_bytes());
        out.extend_from_slice(&item.last.to_le_bytes());
        put_u32(&mut out, item.times);
        put_str(&mut out, &item.source);
        let formats = item.formats();
        put_u32(&mut out, formats.len() as u32);
        for (format, data) in &formats {
            match format {
                ClipFormat::Standard(cf) => {
                    out.push(0);
                    put_u32(&mut out, *cf);
                }
                ClipFormat::Named(name) => {
                    out.push(1);
                    put_str(&mut out, name);
                }
            }
            put_u32(&mut out, data.len() as u32);
            out.extend_from_slice(data);
        }
    }
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let end = self.at.checked_add(n)?;
        let slice = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(slice)
    }

    fn u32(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i64(&mut self) -> Option<i64> {
        let b = self.take(8)?;
        Some(i64::from_le_bytes(b.try_into().ok()?))
    }

    fn str(&mut self) -> Option<String> {
        let n = self.u32()? as usize;
        Some(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// The pinned items read back; a damaged file gives what could be read
/// before the damage (nothing when it is not this file at all).
pub fn decode(bytes: &[u8]) -> Vec<Item> {
    let mut out = Vec::new();
    if bytes.get(..8) != Some(&MAGIC[..]) {
        return out;
    }
    let mut r = Reader { bytes, at: 8 };
    let Some(count) = r.u32() else { return out };
    for _ in 0..count.min(MAX_PINNED as u32 * 4) {
        let Some(item) = (|| {
            let (first, last, times, source) = (r.i64()?, r.i64()?, r.u32()?, r.str()?);
            let n = r.u32()?;
            let mut formats = Vec::new();
            for _ in 0..n.min(256) {
                let format = match r.take(1)?[0] {
                    0 => ClipFormat::Standard(r.u32()?),
                    _ => ClipFormat::Named(r.str()?),
                };
                let len = r.u32()? as usize;
                formats.push((format, r.take(len)?.to_vec()));
            }
            let mut item = Item::capture(0, &formats, &source, first).ok()?;
            item.last = last;
            item.times = times.max(1);
            item.pinned = true;
            Some(item)
        })() else {
            break;
        };
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    /// A program's copy of `text`, as Notepad gives it: Unicode and ANSI.
    pub fn text(text: &str) -> Vec<(ClipFormat, Vec<u8>)> {
        let mut unicode: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        unicode.extend([0, 0]);
        let mut ansi = crate::win32::unicode::string_to_ansi(text);
        ansi.push(0);
        vec![(ClipFormat::Standard(CF_UNICODETEXT), unicode), (ClipFormat::Standard(CF_TEXT), ansi)]
    }

    fn picture(w: i32, h: i32, colour: u32) -> Vec<(ClipFormat, Vec<u8>)> {
        let mut surface = crate::win32::gfx::Surface::new(w, h, 24);
        for y in 0..h {
            for x in 0..w {
                surface.put(x, y, colour);
            }
        }
        vec![(ClipFormat::Standard(CF_DIB), clip::surface_to_dib(&surface))]
    }

    fn named(name: &str, data: &[u8]) -> (ClipFormat, Vec<u8>) {
        (ClipFormat::Named(name.into()), data.to_vec())
    }

    /// Bytes nothing compresses (xorshift).
    fn noise(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect()
    }

    /// A picture of noise: it stays as big as it is.
    fn noisy(w: i32, h: i32, seed: u64) -> Vec<(ClipFormat, Vec<u8>)> {
        let mut dib = clip::surface_to_dib(&crate::win32::gfx::Surface::new(w, h, 24));
        let header = 40;
        let pixels = dib.len() - header;
        dib[header..].copy_from_slice(&noise(pixels, seed));
        vec![(ClipFormat::Standard(CF_DIB), dib)]
    }

    #[test]
    fn what_a_program_marks_private_is_never_kept() {
        let mut history = History::default();
        // KeePass, 1Password, Bitwarden: Windows' format, present at all.
        let mut password = text("hunter2");
        password.push(named(EXCLUDE, &[]));
        assert_eq!(history.observe(&password, "KeePass", 0), Observed::Skipped(Skipped::Private));
        // CanIncludeInClipboardHistory = 0 keeps it out, = 1 lets it in;
        // case of the name does not matter.
        let mut zero = text("secret");
        zero.push(named("canincludeinclipboardhistory", &0u32.to_le_bytes()));
        assert_eq!(history.observe(&zero, "", 0), Observed::Skipped(Skipped::Private));
        let mut short = text("secret");
        short.push(named(CAN_INCLUDE, &[]));
        assert_eq!(history.observe(&short, "", 0), Observed::Skipped(Skipped::Private), "unreadable: kept out");
        let mut one = text("public");
        one.push(named(CAN_INCLUDE, &1u32.to_le_bytes()));
        assert!(matches!(history.observe(&one, "", 0), Observed::New(_)));
        // The older convention.
        let mut ignore = text("viewer");
        ignore.push(named(VIEWER_IGNORE, b""));
        assert_eq!(history.observe(&ignore, "", 0), Observed::Skipped(Skipped::Private));
        // Exclude wins over an include.
        let mut both = text("both");
        both.push(named(CAN_INCLUDE, &1u32.to_le_bytes()));
        both.push(named(EXCLUDE, &[]));
        assert!(private(&both));
        assert_eq!(history.items.len(), 1);
        assert!(history.items.iter().all(|i| !i.text.contains("hunter2") && !i.text.contains("secret")));
    }

    #[test]
    fn text_links_pictures_and_files_are_told_apart() {
        let mut history = History::default();
        history.observe(&text("Hello\r\n  big   world\r\nsecond line"), "Notepad", 10);
        let item = &history.items[0];
        assert_eq!((item.content, item.title().as_str()), (Content::Text, "Hello"));
        assert_eq!(item.text, "Hello\n  big   world\nsecond line");
        assert_eq!(item.details(), "Text, 31 characters, 5 words, 3 lines");
        history.observe(&text("https://github.com/bkielbasa/otw"), "Firefox", 11);
        assert_eq!(history.items[0].content, Content::Link);
        assert!(!is_link("see https://x.org"));
        assert!(is_link("www.example.com"));
        assert!(!is_link("http://"));
        history.observe(&picture(640, 480, 0x2F6AD0), "Paint", 12);
        let image = &history.items[0];
        assert_eq!((image.content, image.image, image.title().as_str()), (Content::Image, Some((640, 480)), "Image, 640 x 480"));
        let thumb = image.thumb.as_ref().unwrap();
        assert_eq!((thumb.width, thumb.height), (THUMB, 120));
        assert_eq!(thumb.pixels[0], Some(0x2F6AD0), "averaged pixels keep a flat colour");
        let files = vec![(ClipFormat::Standard(CF_HDROP), clip::dropfiles(&["C:\\My Documents\\a.txt", "C:\\My Documents\\b.png"], (0, 0), true))];
        history.observe(&files, "Explorer", 13);
        let item = &history.items[0];
        assert_eq!((item.content, item.title().as_str(), item.details().as_str()), (Content::Files, "a.txt and 1 more", "2 files"));
        // ANSI text alone, from an old program.
        history.observe(&[(ClipFormat::Standard(CF_TEXT), b"caf\xE9\0".to_vec())], "", 14);
        assert_eq!(history.items[0].text, "café");
        // Nothing to show: not kept.
        assert_eq!(history.observe(&text("   "), "", 15), Observed::Skipped(Skipped::Nothing));
        assert_eq!(history.observe(&[named("Private Thing", b"x")], "", 15), Observed::Skipped(Skipped::Nothing));
        assert_eq!(colour("#2F6AD0"), Some(0x2F6AD0));
        assert_eq!(colour("#fff"), Some(0xFFFFFF));
        assert_eq!(colour("2F6AD0"), None);
    }

    #[test]
    fn copying_the_same_again_moves_it_up_instead_of_doubling_it() {
        let mut history = History::default();
        let Observed::New(first) = history.observe(&text("one"), "Notepad", 1) else { panic!() };
        history.observe(&text("two"), "Notepad", 2);
        assert_eq!(history.observe(&text("one"), "WordPad", 3), Observed::Again(first));
        let item = &history.items[0];
        assert_eq!((item.id, item.times, item.first, item.last, item.source.as_str()), (first, 2, 1, 3, "WordPad"));
        assert_eq!(history.items.len(), 2);
        // Pasting from the history raises it too.
        history.raise(history.items[1].id);
        assert_eq!(history.items[0].text, "two");
    }

    #[test]
    fn the_limits_drop_the_oldest_unpinned_and_never_a_pinned_one() {
        let mut history = History::default();
        let Observed::New(pinned) = history.observe(&text("keep me"), "", 0) else { panic!() };
        history.pin(pinned, true).unwrap();
        for n in 0..40 {
            history.observe(&text(&format!("copy {n}")), "", n);
        }
        assert_eq!(history.items.iter().filter(|i| !i.pinned).count(), MAX_ITEMS);
        assert!(history.get(pinned).is_some());
        assert_eq!(history.items[0].text, "copy 39");
        assert!(!history.items.iter().any(|i| i.text == "copy 14"), "the oldest went");
        // A copy over 4 MB (as kept, compressed) is not kept: text that
        // hardly compresses (3 million random CJK characters, 6 MB).
        let cjk: Vec<u8> = noise(6 << 20, 7).chunks(2).flat_map(|b| (0x4E00 + (u16::from_le_bytes([b[0], b[1]]) % 0x5000)).to_le_bytes()).chain([0, 0]).collect();
        assert_eq!(history.observe(&[(ClipFormat::Standard(CF_UNICODETEXT), cjk)], "", 50), Observed::Skipped(Skipped::TooLarge));
        // The formats beside a big one go before it does.
        let mut rich = text("small text");
        rich.push(named("Rich Text Format", &noise(MAX_ITEM_BYTES, 3)));
        assert!(matches!(history.observe(&rich, "", 51), Observed::New(_)));
        assert!(history.items[0].formats().iter().all(|(f, _)| !matches!(f, ClipFormat::Named(_))));
        // Live objects' formats are never kept.
        let mut ole = text("cell");
        ole.push(named("Ole Private Data", b"ptr"));
        ole.push(named("HTML Format", b"<b>cell</b>"));
        history.observe(&ole, "", 52);
        let names: Vec<String> = history.items[0].formats().iter().filter_map(|(f, _)| if let ClipFormat::Named(n) = f { Some(n.clone()) } else { None }).collect();
        assert_eq!(names, ["HTML Format"]);
        // At most 25 pinned.
        for item in history.items.clone().iter().take(MAX_PINNED + 2) {
            let _ = history.pin(item.id, true);
        }
        assert_eq!(history.pinned_count(), MAX_PINNED);
        let unpinned = history.items.iter().find(|i| !i.pinned).unwrap().id;
        assert!(history.pin(unpinned, true).unwrap_err().contains("25"));
    }

    #[test]
    fn total_size_is_capped_too() {
        let mut history = History::default();
        for n in 0..20 {
            history.observe(&noisy(1024, 1024, n), "", n as i64);
        }
        let total: usize = history.items.iter().map(|i| i.size).sum();
        assert!(total <= MAX_TOTAL_BYTES, "{total}");
        assert!(history.items.len() < 20);
        assert_eq!(history.items[0].image, Some((1024, 1024)));
    }

    #[test]
    fn a_screen_sized_picture_is_kept_compressed() {
        // Paint's "Select All" + Copy on a 1920 x 1080 screen: a 6 MB DIB,
        // over Windows' 4 MB as it is (the VM's first Paint copy was
        // skipped as too large), a few kilobytes compressed.
        let mut history = History::default();
        let mut surface = crate::win32::gfx::Surface::new(1920, 1080, 24);
        for y in 0..1080 {
            for x in 0..1920 {
                surface.put(x, y, if (x - y).abs() < 3 { 0 } else { 0xFF_FF_FF });
            }
        }
        let dib = clip::surface_to_dib(&surface);
        assert!(dib.len() > MAX_ITEM_BYTES);
        let copy = vec![(ClipFormat::Standard(CF_DIB), dib.clone())];
        let Observed::New(id) = history.observe(&copy, "Paint", 1) else { panic!("kept") };
        let item = history.get(id).unwrap();
        assert_eq!(item.image, Some((1920, 1080)));
        assert!(item.size < MAX_ITEM_BYTES / 4, "kept compressed: {}", item.size);
        assert_eq!(item.formats(), copy, "given back as it was");
        // Pinned and read back from the file: the same picture.
        history.pin(id, true).unwrap();
        let back = decode(&encode(&[history.get(id).unwrap()]));
        assert_eq!(back[0].formats(), copy);
    }

    #[test]
    fn search_ignores_case_for_all_of_unicode_and_accents() {
        let mut history = History::default();
        let Observed::New(a) = history.observe(&text("Żółw ąę — notatka"), "Notepad", 1) else { panic!() };
        let Observed::New(b) = history.observe(&text("Straße 5"), "Notepad", 2) else { panic!() };
        let Observed::New(c) = history.observe(&text("ÉCOLE normale"), "Notepad", 3) else { panic!() };
        for (query, id) in [("żółw", a), ("ŻÓŁW", a), ("zolw", a), ("ĄĘ", a), ("strasse", b), ("STRASSE", b), ("école", c), ("ecole", c), ("ecole normale", c)] {
            assert_eq!(history.find(query, Filter::All).1, vec![id], "{query}");
        }
        assert!(history.find("zolwik", Filter::All).1.is_empty());
    }

    #[test]
    fn delete_clear_and_find() {
        let mut history = History::default();
        let Observed::New(a) = history.observe(&text("Alpha report"), "Notepad", 1) else { panic!() };
        let Observed::New(b) = history.observe(&text("https://example.com/beta"), "Firefox", 2) else { panic!() };
        let Observed::New(c) = history.observe(&picture(4, 4, 0), "Paint", 3) else { panic!() };
        history.pin(a, true).unwrap();
        assert_eq!(history.find("", Filter::All), (vec![a], vec![c, b]));
        assert_eq!(history.find("REPORT alpha", Filter::All), (vec![a], vec![]));
        assert_eq!(history.find("firefox", Filter::All).1, vec![b], "by the program too");
        assert_eq!(history.find("image", Filter::All).1, vec![c], "and the kind");
        assert_eq!(history.find("", Filter::Text), (vec![a], vec![b]));
        assert_eq!(history.find("", Filter::Links), (vec![], vec![b]));
        assert_eq!(history.find("", Filter::Images), (vec![], vec![c]));
        assert_eq!(history.find("", Filter::Files), (vec![], vec![]));
        assert_eq!(Filter::All.step(true), Filter::Files);
        assert_eq!(Filter::Files.step(false), Filter::All);
        assert_eq!(history.delete(b).map(|i| i.id), Some(b));
        assert_eq!(history.clear(), 1);
        assert_eq!(history.items.iter().map(|i| i.id).collect::<Vec<_>>(), vec![a], "pinned items stay");
    }

    #[test]
    fn plain_text_drops_the_formatting() {
        let mut history = History::default();
        let mut rich = text("bold\nline");
        rich.push(named("HTML Format", b"<b>bold</b>"));
        history.observe(&rich, "", 0);
        let plain = history.items[0].plain().unwrap();
        assert_eq!(plain.len(), 2);
        assert_eq!(text_of(&plain).as_deref(), Some("bold\nline"));
        assert!(plain[0].1.windows(4).any(|w| w == [b'\r', 0, b'\n', 0]), "CR LF, as programs expect");
        assert!(plain[0].1.ends_with(&[0, 0]));
        history.observe(&picture(2, 2, 0), "", 0);
        assert!(history.items[0].plain().is_none());
    }

    #[test]
    fn pinned_items_survive_their_file_and_damage_to_it() {
        let mut history = History::default();
        history.observe(&text("first"), "Notepad", 100);
        history.observe(&picture(3, 2, 0x112233), "Paint", 200);
        let mut extra = text("rich");
        extra.push(named("HTML Format", b"<i>rich</i>"));
        history.observe(&extra, "WordPad", 300);
        for item in history.items.clone() {
            history.pin(item.id, true).unwrap();
        }
        let items: Vec<&Item> = history.items.iter().collect();
        let bytes = encode(&items);
        let back = decode(&bytes);
        assert_eq!(back.len(), 3);
        assert_eq!(back[0].text, "rich");
        assert_eq!(back[0].formats(), history.items[0].formats(), "every format, as given");
        assert_eq!((back[1].image, back[1].source.as_str(), back[1].first), (Some((3, 2)), "Paint", 200));
        assert!(back.iter().all(|i| i.pinned));
        // Damage: what came before it is kept; another file gives nothing.
        assert_eq!(decode(&bytes[..bytes.len() - 3]).len(), 2);
        assert!(decode(b"not ours").is_empty());
        // Read back into a history: pinned, fresh ids, no doubles.
        let mut fresh = History::default();
        fresh.observe(&text("first"), "", 0);
        fresh.restore(back);
        assert_eq!(fresh.items.len(), 3);
        assert!(fresh.items.iter().all(|i| i.pinned), "the copy already there is pinned now");
        let ids: Vec<u64> = fresh.items.iter().map(|i| i.id).collect();
        assert!(ids.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn a_thumbnail_squared_keeps_its_shape() {
        let thumb = Bitmap { width: 4, height: 2, pixels: vec![Some(1); 8] };
        let sq = square(&thumb);
        assert_eq!((sq.width, sq.height), (4, 4));
        assert_eq!(sq.pixels.iter().filter(|p| p.is_some()).count(), 8);
        assert_eq!((sq.pixels[0], sq.pixels[4]), (None, Some(1)), "a row of space above");
    }

    #[test]
    fn how_long_ago_in_words() {
        assert_eq!(ago(100, 100), "Just now");
        assert_eq!(ago(100, 50), "1 minute ago");
        assert_eq!(ago(1000, 100), "15 minutes ago");
        assert_eq!(ago(7200, 0), "2 hours ago");
        assert_eq!(ago(90_000, 0), "Yesterday");
        assert_eq!(ago(3 * 86_400, 0), "3 days ago");
    }
}
