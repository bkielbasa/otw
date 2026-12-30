//! Which vertices of a draw are the same one (#2979). A vertex shader's
//! outputs depend on its inputs alone, so vertices with the same inputs
//! are shaded once, and the draw's primitives name them by an order: an
//! element array names a vertex several times (a quad of two triangles has
//! four vertices and six indices), and an instance's own vertices repeat
//! in arrays drawn without elements (libvgcode's G-code segment is 24
//! vertices, of which eight differ).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

/// The distinct vertices of a list, and which one each of its vertices is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    /// The places in the list of the distinct ones, in the list's order.
    pub distinct: Vec<usize>,
    /// For each vertex of the list, its place in `distinct`.
    pub of: Vec<u32>,
}

impl Order {
    /// Of the vertices with these `keys` (the same key: the same vertex);
    /// None when no two are the same.
    pub fn by<K: core::hash::Hash + Eq>(keys: impl ExactSizeIterator<Item = K>) -> Option<Order> {
        let count = keys.len();
        let mut seen: HashMap<K, u32> = HashMap::with_capacity(count);
        let mut order = Order { distinct: Vec::new(), of: Vec::with_capacity(count) };
        for (at, key) in keys.enumerate() {
            let next = order.distinct.len() as u32;
            let which = *seen.entry(key).or_insert(next);
            if which == next {
                order.distinct.push(at);
            }
            order.of.push(which);
        }
        (order.distinct.len() < count).then_some(order)
    }

    /// Of a list of element indices from `lo` to `hi`, by the index.
    pub fn by_index(list: &[u32], lo: u32, hi: u32) -> Option<Order> {
        let span = (hi - lo) as usize + 1;
        // Indices close together (an ordinary mesh's): a table.
        if span > 4 * list.len() + 64 {
            return Order::by(list.iter().copied());
        }
        const NONE: u32 = u32::MAX;
        let mut table = vec![NONE; span];
        let mut order = Order { distinct: Vec::with_capacity(span.min(list.len())), of: Vec::with_capacity(list.len()) };
        for (at, &index) in list.iter().enumerate() {
            let slot = &mut table[(index - lo) as usize];
            if *slot == NONE {
                *slot = order.distinct.len() as u32;
                order.distinct.push(at);
            }
            order.of.push(*slot);
        }
        (order.distinct.len() < list.len()).then_some(order)
    }

    /// The order of `instances` of the list one after another, each with
    /// distinct vertices of its own.
    pub fn repeated(&self, instances: u32) -> Vec<u32> {
        let own = self.distinct.len() as u32;
        (0..instances).flat_map(|instance| self.of.iter().map(move |&which| which + instance * own)).collect()
    }
}
