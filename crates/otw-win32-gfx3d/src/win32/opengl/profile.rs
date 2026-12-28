//! OTW_TRACE_GL_FRAMES: where a frame's draws spend their time (#2054).
//! Counters a frame's draws add to, printed with the frame's line and
//! reset (`api::frames`): the vertex stage, the rasterizer, the fragment
//! shader and the per-fragment operations, and how many triangles,
//! fragments and quads there were. Atomics: a big draw is shaded on a
//! thread of its own (`slow::start_off_cpu`). Nothing is counted while
//! the trace is off.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What is counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Counter {
    /// Draws with a program.
    Draws,
    /// Vertices the vertex shader ran for.
    Vertices,
    /// Microseconds in the vertex stage (and the rest of `begin_program`).
    VertexUs,
    /// Microseconds in `Pass::run`.
    RunUs,
    /// Microseconds running the fragment shader on quads.
    ShadeUs,
    /// Microseconds in the per-fragment operations after it.
    MergeUs,
    Triangles,
    /// Fragments the rasterizer made (scissored already).
    Fragments,
    /// Of them, admitted (the early depth test).
    Admitted,
    Quads,
    /// Lanes of the quads that were pixels.
    PixelLanes,
    /// Fragments that reached the merge (not discarded).
    Merged,
    /// Draws through the whole-rectangle path.
    Rects,
    /// Draws shaded in bands of rows on several processors
    /// (`context::bands`; their shade and merge times are the bands'
    /// added up, more than the time the draw took).
    Banded,
    /// Microseconds the draws shaded in bands took (from the first band's
    /// start to the last one's end): the rest of `RunUs` is on one thread.
    BandedUs,
    /// Fragments of the draws shaded in bands.
    BandedFragments,
    /// Microseconds the bands took, added up (raster, gather, shade and
    /// merge on every processor).
    BandsUs,
    /// Draws whose pixels were shaded many at a time (`shading::spans`).
    Wide,
}

const COUNT: usize = 18;

static COUNTERS: [AtomicU64; COUNT] = [const { AtomicU64::new(0) }; COUNT];

/// Whether the counters count.
#[inline]
pub fn on() -> bool {
    super::api::frames::trace()
}

/// Add `n` to `counter` (when the trace is on).
#[inline]
pub fn add(counter: Counter, n: u64) {
    if on() {
        COUNTERS[counter as usize].fetch_add(n, Relaxed);
    }
}

/// A timer that adds its nanoseconds to a counter when dropped (does
/// nothing while the trace is off); `take` reports them as microseconds.
pub struct Timer(Option<(Counter, std::time::Instant)>);

impl Timer {
    #[inline]
    pub fn start(counter: Counter) -> Self {
        Timer(on().then(|| (counter, std::time::Instant::now())))
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some((counter, started)) = self.0 {
            // Nanoseconds (a quad takes about a microsecond), shown in µs.
            COUNTERS[counter as usize].fetch_add(started.elapsed().as_nanos() as u64, Relaxed);
        }
    }
}

/// Print a draw's state (`text`), for the first draws traced.
pub fn describe(text: impl FnOnce() -> String) {
    static DESCRIBED: AtomicU64 = AtomicU64::new(0);
    if on() && DESCRIBED.fetch_add(1, Relaxed) < 80 {
        let line = text();
        crate::kernel::lock::released(|| eprintln!("[gl frames] draw: {line}"));
    }
}

/// The counters as a line's tail (empty when nothing was drawn with a
/// program), and reset.
pub fn take() -> String {
    let v: [u64; COUNT] = core::array::from_fn(|i| COUNTERS[i].swap(0, Relaxed));
    if v[Counter::Draws as usize] == 0 {
        return String::new();
    }
    let g = |c: Counter| match c {
        Counter::VertexUs | Counter::RunUs | Counter::ShadeUs | Counter::MergeUs | Counter::BandedUs | Counter::BandsUs => v[c as usize] / 1000,
        _ => v[c as usize],
    };
    format!(
        "; programs: {} draws ({} rects, {} in bands, {} wide), {} vertices in {} us, run {} us (shade {} us, merge {} us), {} triangles, {} fragments, {} admitted, {} quads, {} pixel lanes, {} merged; in bands {} us ({} fragments, the bands {} us added up)",
        g(Counter::Draws),
        g(Counter::Rects),
        g(Counter::Banded),
        g(Counter::Wide),
        g(Counter::Vertices),
        g(Counter::VertexUs),
        g(Counter::RunUs),
        g(Counter::ShadeUs),
        g(Counter::MergeUs),
        g(Counter::Triangles),
        g(Counter::Fragments),
        g(Counter::Admitted),
        g(Counter::Quads),
        g(Counter::PixelLanes),
        g(Counter::Merged),
        g(Counter::BandedUs),
        g(Counter::BandedFragments),
        g(Counter::BandsUs),
    )
}
