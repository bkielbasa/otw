//! The leaves' per-process state (#401), kept by type: what
//! `SharedState` had a named field of each leaf's type for. A leaf asks
//! for its own type (`shared.ext.get::<gdiplus::GdiplusState>()`) and the
//! core never names it; the state is made, as its `Default`, the first
//! time it is asked for, and lives as long as the process's
//! `SharedState`.
//!
//! The slots are filled in order and never emptied, so a lookup is a walk
//! over the states made so far, comparing types: no allocation but the
//! state's own, once. Reading through `&self` makes a missing state too
//! (each slot is a `OnceCell`), so a leaf that only reads its state does
//! not need the `SharedState` borrowed mutably.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use core::any::Any;
use core::cell::OnceCell;

/// How many leaf states a process can have: more than the leaves have
/// types (about 30 when every leaf is out of the core).
const SLOTS: usize = 48;

/// The leaves' states of one process.
pub struct Ext {
    slots: [OnceCell<Box<dyn Any>>; SLOTS],
}

impl Default for Ext {
    fn default() -> Self {
        Ext { slots: core::array::from_fn(|_| OnceCell::new()) }
    }
}

impl core::fmt::Debug for Ext {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Ext({} states)", self.len())
    }
}

impl Ext {
    /// How many states have been made.
    pub fn len(&self) -> usize {
        self.slots.iter().take_while(|slot| slot.get().is_some()).count()
    }

    /// Whether none has been made.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The slot holding `T`, made now if there is none.
    fn index<T: Any + Default>(&self) -> usize {
        for (index, slot) in self.slots.iter().enumerate() {
            match slot.get() {
                Some(state) if state.is::<T>() => return index,
                Some(_) => {}
                None => {
                    slot.get_or_init(|| Box::new(T::default()));
                    return index;
                }
            }
        }
        panic!("more than {SLOTS} leaf states in one process");
    }

    /// The state of type `T`.
    pub fn get<T: Any + Default>(&self) -> &T {
        let index = self.index::<T>();
        self.slots[index].get().and_then(|state| state.downcast_ref()).expect("the slot holds T")
    }

    /// The state of type `T` if it has been made (nothing is made: for
    /// the questions asked on every call).
    pub fn find<T: Any>(&self) -> Option<&T> {
        self.slots.iter().map_while(|slot| slot.get()).find_map(|state| state.downcast_ref())
    }

    /// The state of type `T` to change, if it has been made.
    pub fn find_mut<T: Any>(&mut self) -> Option<&mut T> {
        self.slots.iter_mut().map_while(|slot| slot.get_mut()).find_map(|state| state.downcast_mut())
    }

    /// `T` back to its default, if it has been made (a new program in the
    /// process's place).
    pub fn reset<T: Any + Default>(&mut self) {
        for slot in self.slots.iter_mut() {
            match slot.get_mut() {
                Some(state) => {
                    if let Some(state) = state.downcast_mut::<T>() {
                        *state = T::default();
                        return;
                    }
                }
                None => return,
            }
        }
    }

    /// The state of type `T`, to change.
    pub fn get_mut<T: Any + Default>(&mut self) -> &mut T {
        let index = self.index::<T>();
        self.slots[index].get_mut().and_then(|state| state.downcast_mut()).expect("the slot holds T")
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[derive(Default)]
    struct A(u32);
    #[derive(Default)]
    struct B(Vec<u8>);

    #[test]
    fn each_type_has_one_state_made_on_first_use() {
        let mut ext = Ext::default();
        assert!(ext.is_empty());
        assert_eq!(ext.get::<A>().0, 0);
        ext.get_mut::<A>().0 = 7;
        ext.get_mut::<B>().0.push(1);
        assert_eq!(ext.get::<A>().0, 7);
        assert_eq!(ext.get::<B>().0, [1]);
        assert_eq!(ext.len(), 2);
        ext.reset::<A>();
        assert!(ext.find::<A>().is_some() && ext.find_mut::<B>().is_some());
        assert!(ext.find::<u64>().is_none(), "not made by asking");
        assert_eq!(ext.len(), 2);
        assert_eq!(ext.get::<A>().0, 0);
        assert_eq!(ext.get::<B>().0, [1], "only A");
        // Read before ever written: made by the read, through `&self`.
        let other = Ext::default();
        assert_eq!(other.get::<B>().0.len(), 0);
        assert_eq!(other.len(), 1);
    }
}
