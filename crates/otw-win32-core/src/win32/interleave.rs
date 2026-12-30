//! Places where another thread's step may come in between two steps of a
//! call (#2968), for tests that choose the order of the threads.
//!
//! A program's threads run on CPUs of their own, and a file call does its
//! disk work without the process's lock (`slow`), so what one thread does
//! to a file, its position or the pages of its views can fall between any
//! two steps of another thread's call. Such an order cannot be had by
//! waiting: a test names the place ([`at`]) and what the other thread does
//! there, and the call runs it when it gets there ([`point`]). Outside the
//! unit tests a point is nothing.

/// A place another thread's step may fall in: `name` says which.
#[inline(always)]
pub fn point(name: &'static str) {
    #[cfg(all(test, feature = "std"))]
    chosen::run(name);
    #[cfg(not(all(test, feature = "std")))]
    let _ = name;
}

#[cfg(all(test, feature = "std"))]
pub use chosen::{at, left};

#[cfg(all(test, feature = "std"))]
mod chosen {
    use ::std::cell::RefCell;

    type Step = Box<dyn FnOnce()>;

    ::std::thread_local! {
        /// What the other thread does, by the place it does it at, each
        /// once, in the order the test gave them.
        static STEPS: RefCell<Vec<(&'static str, Step)>> = const { RefCell::new(Vec::new()) };
    }

    /// The next time this thread's call is at `name`, `step` runs there
    /// (once): another thread's whole step, between two of the call's.
    pub fn at(name: &'static str, step: impl FnOnce() + 'static) {
        STEPS.with(|steps| steps.borrow_mut().push((name, Box::new(step))));
    }

    /// The places chosen that no call came to (a test's check that its
    /// order was the one that ran), forgotten.
    pub fn left() -> Vec<&'static str> {
        STEPS.with(|steps| steps.borrow_mut().drain(..).map(|(name, _)| name).collect())
    }

    pub(super) fn run(name: &'static str) {
        let step = STEPS.with(|steps| {
            let mut steps = steps.borrow_mut();
            let index = steps.iter().position(|(at, _)| *at == name)?;
            Some(steps.remove(index).1)
        });
        if let Some(step) = step {
            step();
        }
    }
}
