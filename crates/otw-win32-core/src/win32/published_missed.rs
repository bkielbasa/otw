//! The programs a frame left out because their locks were busy, and what
//! a slow step of the desktop waited for (#3037).
//!
//! A frame does not wait for a program in a long call: it draws the
//! windows as it last took them ([`super::Answering::wait_us`]). The
//! program's "I changed" flag was taken for that frame all the same, so
//! nothing would ask for another one: what it drew in that call stayed
//! off the screen until it drew again, or the frame made once a second.
//! [`Missed`] remembers the programs left out and asks for a frame once
//! the lock of one is free (or was given up and taken anew), without
//! taking any lock: two words read of each, every step.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::Why;

/// The programs the last frame drew as they were before (by the desktop's
/// id), each with the hold of its lock (`BigLock::holds_begun`) the frame
/// found it in.
#[derive(Debug, Default)]
pub struct Missed {
    programs: Vec<(u64, u64)>,
}

impl Missed {
    /// A frame could not have `program`'s lock, in its hold `hold`.
    pub fn left_out(&mut self, program: u64, hold: u64) {
        match self.programs.iter_mut().find(|(id, _)| *id == program) {
            Some(entry) => entry.1 = hold,
            None => self.programs.push((program, hold)),
        }
    }

    /// A frame drew `program` as it is now.
    pub fn had(&mut self, program: u64) {
        self.programs.retain(|(id, _)| *id != program);
    }

    /// Only the programs still `running` stay.
    pub fn keep(&mut self, running: impl Fn(u64) -> bool) {
        self.programs.retain(|(id, _)| running(*id));
    }

    pub fn is_empty(&self) -> bool {
        self.programs.is_empty()
    }

    /// Whether a frame is due for one of them: its lock (`lock`: whether
    /// a thread holds it now and its `holds_begun`; None: the program is
    /// gone) is free, or in another hold than the frame found it in (it
    /// was given up meanwhile: the frame's short, urgent wait has it at
    /// the next release). One still in the same hold asks for nothing.
    pub fn due(&self, lock: impl Fn(u64) -> Option<(bool, u64)>) -> bool {
        self.programs.iter().any(|&(program, hold)| lock(program).is_some_and(|(taken, now)| !taken || now != hold))
    }
}

/// The longest wait of a step for a program's lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlowLook {
    pub us: u64,
    pub program: String,
    pub why: Why,
    /// Whether the look had the lock in the end.
    pub got: bool,
    /// Who held it (`BigLock::holder_said`, asked right after the look).
    pub holder: String,
}

/// What the desktop's looks at programs cost in one step, for the
/// profiling build's line about a step that took over [`Slow::OVER_US`].
#[derive(Debug, Default)]
pub struct Slow {
    looks: u32,
    waited_us: u64,
    longest: Option<SlowLook>,
    /// Lines since the last report.
    said: u32,
    unsaid: u32,
}

impl Slow {
    /// A step (its frame included) that takes longer is told of.
    pub const OVER_US: u64 = 10_000;
    /// A look that waited this long is worth asking the holder's name for.
    pub const NAMED_US: u64 = 500;
    /// How many lines between two reports at most.
    pub const LINES: u32 = 20;

    /// A look waited `us` for the lock. `named`: what to say of it, asked
    /// only of the step's longest so far that waited [`Slow::NAMED_US`].
    pub fn look(&mut self, us: u64, named: impl FnOnce() -> SlowLook) {
        self.looks += 1;
        self.waited_us += us;
        if us >= Self::NAMED_US && self.longest.as_ref().is_none_or(|l| us > l.us) {
            self.longest = Some(named());
        }
    }

    /// The step ends, having taken `work_us`; `frame`: its frame's time
    /// and phases, if it made one (input before it, background, with the
    /// programs' locks, windows, layers, top, showing). The line to log
    /// if it was slow; the step's counts begin anew.
    pub fn step(&mut self, work_us: u64, frame: Option<(u64, [u64; 7])>) -> Option<String> {
        let (looks, waited, longest) = (core::mem::take(&mut self.looks), core::mem::take(&mut self.waited_us), self.longest.take());
        if work_us <= Self::OVER_US {
            return None;
        }
        if self.said >= Self::LINES {
            self.unsaid += 1;
            return None;
        }
        self.said += 1;
        let frame = match frame {
            Some((us, [input, background, locks, windows, layers, top, show])) => {
                format!("its frame {us} us (input before it {input}, background {background}, with the programs' locks {locks}, windows {windows}, layers {layers}, top {top}, showing {show})")
            }
            None => "no frame".to_string(),
        };
        let longest = match longest {
            Some(l) => {
                let why = match l.why {
                    Why::Frame => "the frame's look",
                    Why::Step => "a look for input",
                    Why::Act => "a look for an act of the user's",
                };
                format!(", the longest {} us for {} ({why}, {}): its lock {}", l.us, l.program, if l.got { "had in the end" } else { "not had" }, l.holder)
            }
            None => String::new(),
        };
        Some(format!("[slow step] {work_us} us, {frame}; {looks} looks at programs waited {waited} us for their locks{longest}"))
    }

    /// The report's interval ended: lines are said again. How many slow
    /// steps went unsaid since the last one.
    pub fn interval(&mut self) -> u32 {
        self.said = 0;
        core::mem::take(&mut self.unsaid)
    }
}
