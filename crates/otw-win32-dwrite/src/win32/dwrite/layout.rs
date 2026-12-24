//! The typesetting of an IDWriteTextLayout (#1948): its clusters broken
//! into lines (word wrapping, tab stops, mandatory breaks), the lines'
//! heights and baselines, alignment, justification and trimming, and hit
//! testing, as Windows' DirectWrite lays out simple left-to-right text
//! (`text1948.cpp`). The clusters' widths and fonts come from `text`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A cluster's kind (DWRITE_CLUSTER_METRICS' flags, and what the line
/// breaker needs).
pub(super) const WHITESPACE: u8 = 1;
pub(super) const NEWLINE: u8 = 2;
pub(super) const TAB: u8 = 4;
pub(super) const SOFT_HYPHEN: u8 = 8;
/// A line may break after it (DWRITE_CLUSTER_METRICS' canWrapLineAfter).
pub(super) const CAN_WRAP: u8 = 16;
/// A line must break after it (a newline's last unit).
pub(super) const MUST_BREAK: u8 = 32;
/// A carriage return (with the line feed after it, one newline of two units).
pub(super) const CARRIAGE: u8 = 64;
/// An inline object (a range the program put one in place of).
pub(super) const INLINE: u8 = 128;

/// DWRITE_WORD_WRAPPING.
pub(super) const WRAP: u32 = 0;
pub(super) const NO_WRAP: u32 = 1;
pub(super) const WHOLE_WORD: u32 = 3;
pub(super) const CHARACTER: u32 = 4;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Cluster {
    /// Its first code unit and how many.
    pub start: u32,
    pub length: u32,
    pub width: f32,
    pub flags: u8,
    /// Its font's part of a line above the baseline (ascent and line gap)
    /// and below it (descent), in DIPs.
    pub above: f32,
    pub below: f32,
    /// Its ink: left, top, right, bottom from its origin on the baseline
    /// (up is negative), none for a blank.
    pub ink: Option<[f32; 4]>,
}

impl Cluster {
    fn is(&self, flag: u8) -> bool {
        self.flags & flag != 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Params {
    pub max_width: f32,
    pub max_height: f32,
    /// DWRITE_WORD_WRAPPING, DWRITE_TEXT_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT.
    pub wrapping: u32,
    pub align: u32,
    pub paragraph: u32,
    pub tab_stop: f32,
    /// DWRITE_LINE_SPACING_METHOD, the spacing and the baseline.
    pub spacing: (u32, f32, f32),
    /// The trimming granularity (none, character, word) and the sign's
    /// width and ink, if any.
    pub trimming: u32,
    pub sign: Option<(f32, Option<[f32; 4]>)>,
    /// The line parts of the font at the text's end (for an empty line).
    pub empty: (f32, f32),
}

impl Default for Params {
    fn default() -> Self {
        Params { max_width: 0.0, max_height: 0.0, wrapping: WRAP, align: 0, paragraph: 0, tab_stop: 48.0, spacing: (0, 0.0, 0.0), trimming: 0, sign: None, empty: (0.0, 0.0) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Line {
    /// Its clusters `first..end`, the trailing whitespace from `trailing_from`,
    /// and those shown (all but the trimmed ones) up to `shown`.
    pub first: usize,
    pub end: usize,
    pub trailing_from: usize,
    pub shown: usize,
    /// DWRITE_LINE_METRICS.
    pub start: u32,
    pub length: u32,
    pub trailing: u32,
    pub newline: u32,
    pub height: f32,
    pub baseline: f32,
    pub trimmed: bool,
    /// Its width without and with the trailing whitespace.
    pub width: f32,
    pub width_trailing: f32,
    /// Its top from the layout's, and its left edge (the alignment's offset).
    pub top: f32,
    pub x: f32,
    /// Each cluster's left edge from the layout's left, and its width as
    /// placed (a tab's to its stop, a justified blank's widened).
    pub xs: Vec<f32>,
    pub widths: Vec<f32>,
    /// The trimming sign's left edge.
    pub sign_x: Option<f32>,
}

impl Line {
    fn right(&self) -> f32 {
        self.x + self.width_trailing
    }

    fn cluster_x(&self, i: usize) -> f32 {
        self.xs[i - self.first]
    }

    fn cluster_width(&self, i: usize) -> f32 {
        self.widths[i - self.first]
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Typeset {
    pub lines: Vec<Line>,
    /// DWRITE_TEXT_METRICS' left, top, width, widthIncludingTrailingWhitespace, height.
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub width_trailing: f32,
    pub height: f32,
    pub text_length: u32,
}

/// The clusters of a layout broken into lines and placed.
pub(super) fn typeset(clusters: &[Cluster], p: &Params) -> Typeset {
    let text_length = clusters.last().map_or(0, |c| c.start + c.length);
    let mut lines = Vec::new();
    let mut i = 0;
    loop {
        let first = i;
        let (mut pen, mut last_break, mut widths) = (0.0f32, None, Vec::new());
        let mut forced = false;
        while i < clusters.len() {
            let c = &clusters[i];
            let w = if c.is(TAB) { tab_width(pen, p.tab_stop) } else { c.width };
            if !c.is(WHITESPACE) && i > first && p.wrapping != NO_WRAP && pen + w > p.max_width {
                let at = match last_break {
                    _ if p.wrapping == CHARACTER => Some(i),
                    Some(b) if b > first => Some(b),
                    _ if p.wrapping == WHOLE_WORD => None,
                    _ => Some(i),
                };
                if let Some(at) = at {
                    widths.truncate(at - first);
                    i = at;
                    break;
                }
            }
            widths.push(w);
            pen += w;
            i += 1;
            if c.is(CAN_WRAP) {
                last_break = Some(i);
            }
            if c.is(MUST_BREAK) {
                forced = true;
                break;
            }
        }
        lines.push(line_of(clusters, first, i, widths, p));
        if i >= clusters.len() {
            if forced {
                // A newline at the end: an empty line after it.
                lines.push(line_of(clusters, i, i, Vec::new(), p));
            }
            break;
        }
    }
    place(lines, clusters, p, text_length)
}

/// The width a tab at `pen` takes: to the next stop.
fn tab_width(pen: f32, stop: f32) -> f32 {
    if !(stop > 0.0) {
        return 0.0;
    }
    ((pen / stop).floor() + 1.0) * stop - pen
}

fn line_of(clusters: &[Cluster], first: usize, end: usize, widths: Vec<f32>, p: &Params) -> Line {
    let part = &clusters[first..end];
    let content = part.iter().rposition(|c| !c.is(WHITESPACE)).map_or(0, |k| k + 1);
    let trailing_from = first + content;
    let units = |cs: &[Cluster]| cs.iter().map(|c| c.length).sum::<u32>();
    let newline = match part.last() {
        Some(last) if last.is(NEWLINE) => last.length + part.len().checked_sub(2).map_or(0, |k| u32::from(part[k].is(CARRIAGE) && !part[k].is(NEWLINE))),
        _ => 0,
    };
    let start = clusters.get(first).map_or_else(|| clusters.last().map_or(0, |c| c.start + c.length), |c| c.start);
    let (above, below) = if part.is_empty() {
        // An empty line: the font of the newline before it, else the format's.
        first.checked_sub(1).map_or(p.empty, |k| (clusters[k].above, clusters[k].below))
    } else {
        part.iter().fold((0.0f32, 0.0f32), |(a, b), c| (a.max(c.above), b.max(c.below)))
    };
    let (height, baseline) = match p.spacing {
        (1, spacing, baseline) => (spacing, baseline),
        (2, spacing, baseline) => ((above + below) * spacing, above * baseline),
        _ => (above + below, above),
    };
    let width = widths[..content].iter().sum();
    let width_trailing = widths.iter().sum();
    Line {
        first,
        end,
        trailing_from,
        shown: end,
        start,
        length: units(part),
        trailing: units(&part[content..]),
        newline,
        height,
        baseline,
        trimmed: false,
        width,
        width_trailing,
        top: 0.0,
        x: 0.0,
        xs: Vec::new(),
        widths,
        sign_x: None,
    }
}

fn place(mut lines: Vec<Line>, clusters: &[Cluster], p: &Params, text_length: u32) -> Typeset {
    let count = lines.len();
    for (n, line) in lines.iter_mut().enumerate() {
        if p.trimming != 0 && line.width > p.max_width {
            trim(line, clusters, p);
        }
        let avail = p.max_width - line.width;
        // Justified: the blanks inside a line that wrapped take up the
        // room left (not the last line's, nor one a newline ends).
        if p.align == 3 && n + 1 < count && line.newline == 0 && avail > 0.0 && !line.trimmed {
            let blanks: Vec<usize> = (0..line.trailing_from - line.first).filter(|&k| line.widths[k] > 0.0 && is_blank(&clusters[line.first + k])).collect();
            if !blanks.is_empty() {
                let extra = avail / blanks.len() as f32;
                for k in blanks {
                    line.widths[k] += extra;
                }
                line.width += avail;
                line.width_trailing += avail;
            }
        }
        line.x = match p.align {
            1 => p.max_width - line.width,
            2 => (p.max_width - line.width) / 2.0,
            _ => 0.0,
        };
        let mut x = line.x;
        line.xs = line.widths.iter().map(|w| {
            let at = x;
            x += w;
            at
        }).collect();
        if line.trimmed {
            line.sign_x = p.sign.map(|_| line.x + line.width - p.sign.map_or(0.0, |s| s.0));
        }
    }
    let height: f32 = lines.iter().map(|l| l.height).sum();
    let top = match p.paragraph {
        1 => p.max_height - height,
        2 => (p.max_height - height) / 2.0,
        _ => 0.0,
    };
    let mut y = top;
    for line in &mut lines {
        line.top = y;
        y += line.height;
    }
    let fold = |f: fn(&Line) -> f32| lines.iter().map(f).fold(0.0f32, f32::max);
    let left = lines.iter().map(|l| l.x).fold(f32::INFINITY, f32::min);
    Typeset {
        left: if left.is_finite() { left } else { 0.0 },
        top,
        width: fold(|l| l.width),
        width_trailing: fold(|l| l.width_trailing),
        height,
        lines,
        text_length,
    }
}

/// Whether a cluster is a blank justification widens (a tab keeps its
/// stop).
fn is_blank(c: &Cluster) -> bool {
    c.is(WHITESPACE) && !c.is(TAB) && !c.is(NEWLINE)
}

/// A line wider than the layout cut to the last cluster (or word) that
/// fits with the trimming sign after it; the blanks before the cut go too.
fn trim(line: &mut Line, clusters: &[Cluster], p: &Params) {
    let sign = p.sign.map_or(0.0, |s| s.0);
    let content = line.trailing_from - line.first;
    let mut best = 0;
    let mut width = 0.0f32;
    for k in 0..content {
        width += line.widths[k];
        if width + sign > p.max_width {
            break;
        }
        // A word's end: before a cluster after which a line may break.
        let next_breaks = clusters[line.first + k].is(CAN_WRAP) || clusters.get(line.first + k + 1).is_some_and(|c| c.is(WHITESPACE));
        if p.trimming == 1 || next_breaks {
            best = k + 1;
        }
    }
    // The blanks at the cut's end are not shown.
    while best > 0 && clusters[line.first + best - 1].is(WHITESPACE) {
        best -= 1;
    }
    line.shown = line.first + best;
    line.width = line.widths[..best].iter().sum::<f32>() + sign;
    line.width_trailing = line.width;
    line.trimmed = true;
}

/// DWRITE_HIT_TEST_METRICS without its constant fields (bidi level 0,
/// text, not trimmed).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Hit {
    pub position: u32,
    pub length: u32,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Typeset {
    /// The line at a height (the first above the text, the last below it).
    fn line_at_y(&self, y: f32) -> usize {
        self.lines.iter().position(|l| y < l.top + l.height).unwrap_or(self.lines.len().saturating_sub(1))
    }

    fn caret(&self, line: &Line, i: usize, clusters: &[Cluster]) -> Hit {
        Hit { position: clusters[i].start, length: clusters[i].length, left: line.cluster_x(i), top: line.top, width: line.cluster_width(i), height: line.height }
    }

    /// HitTestPoint: (trailing, inside, the cluster's metrics).
    pub(super) fn hit_point(&self, clusters: &[Cluster], x: f32, y: f32) -> (bool, bool, Hit) {
        let Some(line) = self.lines.get(self.line_at_y(y)) else { return (false, false, Hit::default()) };
        let inside_y = self.lines.first().is_some_and(|f| y >= f.top) && y < self.top + self.height;
        let inside = inside_y && x >= line.x && x <= line.right();
        if line.first == line.end {
            let hit = Hit { position: line.start, length: 0, left: line.x, top: line.top, width: 0.0, height: line.height };
            return (false, inside, hit);
        }
        if x < line.cluster_x(line.first) {
            return (false, inside, self.caret(line, line.first, clusters));
        }
        for i in line.first..line.end {
            let (left, width) = (line.cluster_x(i), line.cluster_width(i));
            if x < left + width {
                return (x >= left + width / 2.0, inside, self.caret(line, i, clusters));
            }
        }
        // Past the line's end: its newline (before it), else after its
        // last cluster.
        match (line.first..line.end).find(|&i| clusters[i].is(NEWLINE) || clusters[i].is(CARRIAGE)) {
            Some(i) => (false, inside, self.caret(line, i, clusters)),
            None => (true, inside, self.caret(line, line.end - 1, clusters)),
        }
    }

    /// The end of the text: the last line's end, nothing wide.
    fn end_hit(&self) -> Hit {
        match self.lines.last() {
            Some(line) => Hit { position: self.text_length, length: 0, left: line.right(), top: line.top, width: 0.0, height: line.height },
            None => Hit::default(),
        }
    }

    fn line_of_cluster(&self, i: usize) -> Option<&Line> {
        self.lines.iter().find(|l| (l.first..l.end).contains(&i))
    }

    /// HitTestTextPosition: the caret's (x, y) and the cluster's metrics.
    pub(super) fn hit_position(&self, clusters: &[Cluster], position: u32, trailing: bool) -> (f32, f32, Hit) {
        let Some(i) = clusters.iter().position(|c| position < c.start + c.length) else {
            let hit = self.end_hit();
            return (hit.left, hit.top, hit);
        };
        let Some(line) = self.line_of_cluster(i) else { return (0.0, 0.0, Hit::default()) };
        let hit = self.caret(line, i, clusters);
        (hit.left + if trailing { hit.width } else { 0.0 }, hit.top, hit)
    }

    /// HitTestTextRange: a rectangle for each line the range is on,
    /// moved by the origin.
    pub(super) fn hit_range(&self, clusters: &[Cluster], position: u32, length: u32, origin: (f32, f32)) -> Vec<Hit> {
        let moved = |mut h: Hit| {
            h.left += origin.0;
            h.top += origin.1;
            h
        };
        let end = position.saturating_add(length).min(self.text_length);
        if length == 0 || position >= self.text_length {
            let (_, _, mut hit) = self.hit_position(clusters, position, false);
            hit.width = 0.0;
            hit.length = 0;
            hit.position = position.min(self.text_length);
            return vec![moved(hit)];
        }
        let mut out = Vec::new();
        for line in &self.lines {
            let inside: Vec<usize> = (line.first..line.end).filter(|&i| clusters[i].start + clusters[i].length > position && clusters[i].start < end).collect();
            let (Some(&a), Some(&b)) = (inside.first(), inside.last()) else { continue };
            let width = (a..=b).map(|i| line.cluster_width(i)).sum();
            let length = (a..=b).map(|i| clusters[i].length).sum();
            out.push(moved(Hit { position: clusters[a].start, length, left: line.cluster_x(a), top: line.top, width, height: line.height }));
        }
        out
    }

    /// GetOverhangMetrics: how far the ink is out of the layout box on
    /// each side (negative: inside it).
    pub(super) fn overhang(&self, clusters: &[Cluster], p: &Params) -> [f32; 4] {
        let mut ink: Option<[f32; 4]> = None;
        let mut add = |x: f32, y: f32, box_: [f32; 4]| {
            let b = [x + box_[0], y + box_[1], x + box_[2], y + box_[3]];
            ink = Some(match ink {
                None => b,
                Some(a) => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
            });
        };
        for line in &self.lines {
            let baseline = line.top + line.baseline;
            for i in line.first..line.shown {
                if let Some(b) = clusters[i].ink {
                    add(line.cluster_x(i), baseline, b);
                }
            }
            if let (Some(x), Some((_, Some(b)))) = (line.sign_x, p.sign) {
                add(x, baseline, b);
            }
        }
        let ink = ink.unwrap_or([0.0; 4]);
        [-ink[0], -ink[1], ink[2] - p.max_width, ink[3] - p.max_height]
    }
}

/// DetermineMinWidth: the widest word (the clusters between two places
/// a line may break), without the blanks after it.
pub(super) fn min_width(clusters: &[Cluster], tab_stop: f32) -> f32 {
    let (mut widest, mut word, mut content) = (0.0f32, 0.0f32, 0.0f32);
    for c in clusters {
        word += if c.is(TAB) { tab_width(word, tab_stop) } else { c.width };
        if !c.is(WHITESPACE) {
            content = word;
        }
        if c.is(CAN_WRAP) || c.is(MUST_BREAK) {
            widest = widest.max(content);
            (word, content) = (0.0, 0.0);
        }
    }
    widest.max(content)
}

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
