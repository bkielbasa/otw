//! Directory indexes: the B-tree of file names in $INDEX_ROOT (in the
//! directory's record) and $INDEX_ALLOCATION (index blocks), ordered by
//! the volume's $UpCase table, read and (for writes) laid out again.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use alloc::{collections::BTreeSet, vec::Vec};
use core::cmp::Ordering;

use super::record::{apply_fixups, corrupt, prepare_fixups, put_u16, put_u32, put_u64, round8, u16_at, u32_at, u64_at, FileName};
use super::NtfsError;

/// Index entry flags.
const ENTRY_HAS_CHILD: u16 = 0x0001;
const ENTRY_LAST: u16 = 0x0002;

/// Deepest an index B-tree may be (a real one is a few levels).
pub(super) const MAX_DEPTH: usize = 32;

/// Upper-case for the volume's names: $UpCase, a table of 65536 units.
pub struct UpCase(Vec<u16>);

impl UpCase {
    /// From $UpCase's bytes (or a table made up when they are unusable).
    pub fn from_bytes(bytes: &[u8]) -> Self {
        if bytes.len() < 0x20000 {
            return Self::default();
        }
        Self(bytes[..0x20000].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }

    pub fn upper(&self, unit: u16) -> u16 {
        self.0[unit as usize]
    }

    /// The table as bytes (for a new volume).
    #[cfg(any(test, feature = "testing"))]
    pub fn bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    /// Names compared as NTFS orders them in a directory: case folded,
    /// shorter first on a common prefix.
    pub fn compare(&self, a: &[u16], b: &[u16]) -> Ordering {
        for (x, y) in a.iter().zip(b) {
            match self.upper(*x).cmp(&self.upper(*y)) {
                Ordering::Equal => {}
                other => return other,
            }
        }
        a.len().cmp(&b.len())
    }

    /// The order of entries in an index: case folded, then exact.
    pub fn collate(&self, a: &[u16], b: &[u16]) -> Ordering {
        self.compare(a, b).then_with(|| a.cmp(b))
    }

    #[cfg(test)]
    pub fn equal(&self, a: &[u16], b: &[u16]) -> bool {
        self.compare(a, b) == Ordering::Equal
    }
}

impl Default for UpCase {
    /// Upper case as Unicode says for single units (what $UpCase holds).
    fn default() -> Self {
        let table = (0..=0xffffu32)
            .map(|unit| {
                let Some(ch) = char::from_u32(unit) else { return unit as u16 };
                let mut upper = ch.to_uppercase();
                match (upper.next(), upper.next()) {
                    (Some(single), None) if (single as u32) < 0x10000 => single as u16,
                    _ => unit as u16,
                }
            })
            .collect();
        Self(table)
    }
}

/// One entry of an index node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub file_ref: u64,
    /// The key: a $FILE_NAME value.
    pub key: Vec<u8>,
    /// The node before this entry (index block VCN).
    pub child: Option<u64>,
}

impl IndexEntry {
    pub fn file_name(&self) -> Result<FileName, NtfsError> {
        FileName::parse(&self.key)
    }

    fn name(&self) -> Result<Vec<u16>, NtfsError> {
        Ok(self.file_name()?.name)
    }

    fn encoded_len(&self) -> usize {
        16 + round8(self.key.len()) + if self.child.is_some() { 8 } else { 0 }
    }
}

/// A node: its entries, and the child after the last (the end entry's).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Node {
    pub entries: Vec<IndexEntry>,
    pub last_child: Option<u64>,
}

/// Parse the entries of a node in `bytes[start..end]`.
pub(super) fn parse_node(bytes: &[u8], start: usize, end: usize) -> Result<Node, NtfsError> {
    if end > bytes.len() || start > end {
        return Err(corrupt("index entries outside their node"));
    }
    let mut node = Node::default();
    let mut offset = start;
    loop {
        if offset + 16 > end {
            return Err(corrupt("index node without an end entry"));
        }
        let file_ref = u64_at(bytes, offset)?;
        let length = u16_at(bytes, offset + 8)? as usize;
        let key_len = u16_at(bytes, offset + 10)? as usize;
        let flags = u16_at(bytes, offset + 12)?;
        if length < 16 || length % 8 != 0 || offset + length > end {
            return Err(corrupt("index entry out of its node"));
        }
        let child = if flags & ENTRY_HAS_CHILD != 0 {
            if length < 24 {
                return Err(corrupt("index entry too short for its child"));
            }
            Some(u64_at(bytes, offset + length - 8)?)
        } else {
            None
        };
        if flags & ENTRY_LAST != 0 {
            node.last_child = child;
            return Ok(node);
        }
        let key_room = length - 16 - if child.is_some() { 8 } else { 0 };
        if key_len > key_room || key_len < 0x42 {
            return Err(corrupt("index key out of its entry"));
        }
        node.entries.push(IndexEntry { file_ref, key: bytes[offset + 16..offset + 16 + key_len].to_vec(), child });
        offset += length;
    }
}

/// Write a node's entries (with its end entry).
fn encode_node(node: &Node) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in &node.entries {
        let length = entry.encoded_len();
        let at = out.len();
        out.resize(at + length, 0);
        put_u64(&mut out, at, entry.file_ref);
        put_u16(&mut out, at + 8, length as u16);
        put_u16(&mut out, at + 10, entry.key.len() as u16);
        put_u16(&mut out, at + 12, if entry.child.is_some() { ENTRY_HAS_CHILD } else { 0 });
        out[at + 16..at + 16 + entry.key.len()].copy_from_slice(&entry.key);
        if let Some(child) = entry.child {
            put_u64(&mut out, at + length - 8, child);
        }
    }
    let at = out.len();
    let length = if node.last_child.is_some() { 24 } else { 16 };
    out.resize(at + length, 0);
    put_u16(&mut out, at + 8, length as u16);
    put_u16(&mut out, at + 12, ENTRY_LAST | if node.last_child.is_some() { ENTRY_HAS_CHILD } else { 0 });
    if let Some(child) = node.last_child {
        put_u64(&mut out, at + 16, child);
    }
    out
}

fn node_len(node: &Node) -> usize {
    node.entries.iter().map(IndexEntry::encoded_len).sum::<usize>() + if node.last_child.is_some() { 24 } else { 16 }
}

/// An $INDEX_ROOT value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexRoot {
    pub indexed_type: u32,
    pub collation: u32,
    pub block_size: u32,
    pub clusters_per_block: u8,
    pub node: Node,
}

pub(super) const COLLATION_FILE_NAME: u32 = 1;

impl IndexRoot {
    pub fn parse(bytes: &[u8]) -> Result<Self, NtfsError> {
        let entries_offset = u32_at(bytes, 0x10)? as usize;
        let index_length = u32_at(bytes, 0x14)? as usize;
        let start = 0x10usize.checked_add(entries_offset).ok_or_else(|| corrupt("index root overflow"))?;
        let end = 0x10usize.checked_add(index_length).ok_or_else(|| corrupt("index root overflow"))?;
        Ok(Self {
            indexed_type: u32_at(bytes, 0)?,
            collation: u32_at(bytes, 4)?,
            block_size: u32_at(bytes, 8)?,
            clusters_per_block: *bytes.get(12).ok_or_else(|| corrupt("index root cut short"))?,
            node: parse_node(bytes, start, end.min(bytes.len()))?,
        })
    }

    pub fn build(&self) -> Vec<u8> {
        let entries = encode_node(&self.node);
        let mut out = vec![0u8; 0x20 + entries.len()];
        put_u32(&mut out, 0, self.indexed_type);
        put_u32(&mut out, 4, self.collation);
        put_u32(&mut out, 8, self.block_size);
        out[12] = self.clusters_per_block;
        put_u32(&mut out, 0x10, 0x10);
        put_u32(&mut out, 0x14, 0x10 + entries.len() as u32);
        put_u32(&mut out, 0x18, 0x10 + entries.len() as u32);
        out[0x1c] = u8::from(self.has_children());
        out[0x20..].copy_from_slice(&entries);
        out
    }

    pub fn has_children(&self) -> bool {
        self.node.last_child.is_some() || self.node.entries.iter().any(|e| e.child.is_some())
    }

    /// The root's size (as an attribute value) with these entries.
    #[cfg(test)]
    pub fn size_with(node: &Node) -> usize {
        0x20 + node_len(node)
    }
}

/// Offset of the entries in an index block of `block_size`.
fn block_entries_offset(block_size: usize) -> usize {
    let usa_count = block_size / super::record::FIXUP_STRIDE + 1;
    round8(0x28 + usa_count * 2)
}

/// Bytes available for a node's entries (and its end entry) in a block.
pub(super) fn block_capacity(block_size: usize) -> usize {
    block_size - block_entries_offset(block_size)
}

/// Read an index block's node (after fixups), checking it is the block at
/// `vcn`.
pub(super) fn parse_block(block: &mut [u8], vcn: u64) -> Result<Node, NtfsError> {
    apply_fixups(block, b"INDX")?;
    if u64_at(block, 0x10)? != vcn {
        return Err(corrupt("index block in the wrong place"));
    }
    let entries_offset = u32_at(block, 0x18)? as usize;
    let index_length = u32_at(block, 0x1c)? as usize;
    let start = 0x18usize.checked_add(entries_offset).ok_or_else(|| corrupt("index block overflow"))?;
    let end = 0x18usize.checked_add(index_length).ok_or_else(|| corrupt("index block overflow"))?;
    parse_node(block, start, end)
}

/// An index block holding `node`, ready to be written.
pub(super) fn build_block(block_size: usize, vcn: u64, node: &Node) -> Result<Vec<u8>, NtfsError> {
    let entries = encode_node(node);
    let entries_offset = block_entries_offset(block_size);
    if entries_offset + entries.len() > block_size {
        return Err(corrupt("index node too big for its block"));
    }
    let mut block = vec![0u8; block_size];
    block[0..4].copy_from_slice(b"INDX");
    put_u16(&mut block, 4, 0x28);
    put_u16(&mut block, 6, (block_size / super::record::FIXUP_STRIDE + 1) as u16);
    put_u64(&mut block, 0x10, vcn);
    put_u32(&mut block, 0x18, (entries_offset - 0x18) as u32);
    put_u32(&mut block, 0x1c, (entries_offset - 0x18 + entries.len()) as u32);
    put_u32(&mut block, 0x20, (block_size - 0x18) as u32);
    let has_children = node.last_child.is_some() || node.entries.iter().any(|e| e.child.is_some());
    block[0x24] = u8::from(has_children);
    block[entries_offset..entries_offset + entries.len()].copy_from_slice(&entries);
    prepare_fixups(&mut block)?;
    Ok(block)
}

/// Where a directory's index blocks come from.
pub(super) trait Blocks {
    /// The node of the index block at `vcn`.
    fn node(&self, vcn: u64) -> Result<Node, NtfsError>;
}

/// Every entry of the index, in order (children before their entry).
pub(super) fn walk(root: &Node, blocks: &dyn Blocks) -> Result<Vec<IndexEntry>, NtfsError> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    walk_node(root, blocks, &mut seen, &mut out, 0)?;
    Ok(out)
}

fn walk_node(node: &Node, blocks: &dyn Blocks, seen: &mut BTreeSet<u64>, out: &mut Vec<IndexEntry>, depth: usize) -> Result<(), NtfsError> {
    if depth > MAX_DEPTH {
        return Err(corrupt("index tree too deep"));
    }
    let visit = |vcn: u64, seen: &mut BTreeSet<u64>, out: &mut Vec<IndexEntry>| -> Result<(), NtfsError> {
        if !seen.insert(vcn) {
            return Err(corrupt("index block reached twice (a cycle)"));
        }
        let child = blocks.node(vcn)?;
        walk_node(&child, blocks, seen, out, depth + 1)
    };
    for entry in &node.entries {
        if let Some(vcn) = entry.child {
            visit(vcn, seen, out)?;
        }
        let mut plain = entry.clone();
        plain.child = None;
        out.push(plain);
    }
    if let Some(vcn) = node.last_child {
        visit(vcn, seen, out)?;
    }
    Ok(())
}

/// The entry for `name` (case folded), found by descending the tree.
pub(super) fn find(root: &Node, blocks: &dyn Blocks, upcase: &UpCase, name: &[u16]) -> Result<Option<IndexEntry>, NtfsError> {
    let mut node = root.clone();
    let mut seen = BTreeSet::new();
    for _ in 0..=MAX_DEPTH {
        let mut next = node.last_child;
        for entry in &node.entries {
            match upcase.compare(name, &entry.name()?) {
                Ordering::Equal => return Ok(Some(entry.clone())),
                Ordering::Less => {
                    next = entry.child;
                    break;
                }
                Ordering::Greater => {}
            }
        }
        let Some(vcn) = next else { return Ok(None) };
        if !seen.insert(vcn) {
            return Err(corrupt("index block reached twice (a cycle)"));
        }
        node = blocks.node(vcn)?;
    }
    Err(corrupt("index tree too deep"))
}

/// A directory index laid out from its sorted entries: the root's node,
/// and the blocks (in VCN order, block `i` at VCN `i * vcns_per_block`).
pub(super) struct Layout {
    pub root: Node,
    pub blocks: Vec<Node>,
}

/// Lay out sorted entries as a B-tree: as many as fit in the root (of
/// `root_room` bytes for its entries), the rest in blocks.
pub(super) fn layout(entries: Vec<IndexEntry>, root_room: usize, block_size: usize, vcns_per_block: u64) -> Result<Layout, NtfsError> {
    let capacity = block_capacity(block_size);
    let mut blocks: Vec<Node> = Vec::new();
    // The level being packed: entries with their left children, and the
    // child after the last.
    let mut level: Vec<IndexEntry> = entries;
    let mut last_child: Option<u64> = None;
    for _ in 0..=MAX_DEPTH {
        let as_root = Node { entries: level.clone(), last_child };
        if node_len(&as_root) <= root_room {
            return Ok(Layout { root: as_root, blocks });
        }
        // Pack the level into nodes; between nodes, one entry goes up.
        let mut upper: Vec<IndexEntry> = Vec::new();
        let mut current = Node::default();
        let mut used = 24; // the end entry, with a child
        let mut items = level.into_iter().peekable();
        while let Some(entry) = items.next() {
            let len = entry.encoded_len();
            if len + 24 > capacity {
                return Err(NtfsError::InvalidName("name too long for an index block".into()));
            }
            if used + len <= capacity {
                used += len;
                current.entries.push(entry);
                continue;
            }
            // Full: an entry goes up, the entries before it make a node.
            // The last entry stays down (a final node is never empty), and
            // the one before it goes up instead.
            let (mut separator, next) = if items.peek().is_none() {
                let previous = current.entries.pop().ok_or_else(|| corrupt("index block too small"))?;
                (previous, Some(entry))
            } else {
                (entry, None)
            };
            if current.entries.is_empty() && current.last_child.is_none() && separator.child.is_none() {
                return Err(corrupt("index block too small"));
            }
            current.last_child = separator.child.take();
            let vcn = blocks.len() as u64 * vcns_per_block;
            blocks.push(core::mem::take(&mut current));
            separator.child = Some(vcn);
            upper.push(separator);
            used = 24;
            if let Some(entry) = next {
                used += entry.encoded_len();
                current.entries.push(entry);
            }
        }
        current.last_child = last_child;
        let vcn = blocks.len() as u64 * vcns_per_block;
        blocks.push(current);
        last_child = Some(vcn);
        level = upper;
    }
    Err(corrupt("index too deep to lay out"))
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use super::super::record::NAMESPACE_WIN32;
    use alloc::collections::BTreeMap;

    fn key(name: &str) -> Vec<u8> {
        FileName {
            parent: 5,
            created: 0,
            modified: 0,
            changed: 0,
            accessed: 0,
            allocated: 0,
            size: 0,
            flags: 0,
            reparse: 0,
            namespace: NAMESPACE_WIN32,
            name: name.encode_utf16().collect(),
        }
        .build()
    }

    fn entry(name: &str, file_ref: u64) -> IndexEntry {
        IndexEntry { file_ref, key: key(name), child: None }
    }

    struct Map(BTreeMap<u64, Node>);

    impl Blocks for Map {
        fn node(&self, vcn: u64) -> Result<Node, NtfsError> {
            self.0.get(&vcn).cloned().ok_or_else(|| corrupt("no such block"))
        }
    }

    fn sorted(upcase: &UpCase, count: usize) -> Vec<IndexEntry> {
        let mut entries: Vec<IndexEntry> = (0..count).map(|i| entry(&format!("File number {i:05} with a long name.txt"), i as u64 + 64)).collect();
        entries.sort_by(|a, b| upcase.collate(&a.name().unwrap(), &b.name().unwrap()));
        entries
    }

    #[test]
    fn upcase_compares_like_ntfs() {
        let upcase = UpCase::default();
        let a: Vec<u16> = "readme.TXT".encode_utf16().collect();
        let b: Vec<u16> = "README.txt".encode_utf16().collect();
        assert_eq!(upcase.compare(&a, &b), Ordering::Equal);
        assert_ne!(upcase.collate(&a, &b), Ordering::Equal);
        let short: Vec<u16> = "abc".encode_utf16().collect();
        let long: Vec<u16> = "ABCD".encode_utf16().collect();
        assert_eq!(upcase.compare(&short, &long), Ordering::Less);
        // Beyond ASCII: ä and Ä.
        assert!(upcase.equal(&[0xe4], &[0xc4]));
        // A table from bytes.
        let table = UpCase::from_bytes(&upcase.bytes());
        assert_eq!(table.upper(b'q' as u16), b'Q' as u16);
        // Too short to be a table: the built-in one.
        assert_eq!(UpCase::from_bytes(&[1, 2]).upper(b'z' as u16), b'Z' as u16);
    }

    #[test]
    fn layout_builds_a_tree_that_walks_and_finds_everything() {
        let upcase = UpCase::default();
        for count in [0usize, 1, 5, 40, 200, 3000] {
            let entries = sorted(&upcase, count);
            let layout = layout(entries.clone(), 400, 4096, 1).unwrap();
            let blocks = Map(layout.blocks.iter().cloned().enumerate().map(|(i, n)| (i as u64, n)).collect());
            for node in &layout.blocks {
                assert!(node_len(node) <= block_capacity(4096));
                assert!(!node.entries.is_empty() || node.last_child.is_some(), "empty leaf at count {count}");
            }
            assert!(node_len(&layout.root) <= 400);
            let walked = walk(&layout.root, &blocks).unwrap();
            assert_eq!(walked, entries, "count {count}");
            for e in entries.iter().step_by(7) {
                let name = e.name().unwrap();
                let found = find(&layout.root, &blocks, &upcase, &name).unwrap().unwrap();
                assert_eq!(found.file_ref, e.file_ref);
                let upper: Vec<u16> = name.iter().map(|&u| upcase.upper(u)).collect();
                assert_eq!(find(&layout.root, &blocks, &upcase, &upper).unwrap().unwrap().file_ref, e.file_ref);
            }
            let missing: Vec<u16> = "No such file".encode_utf16().collect();
            assert_eq!(find(&layout.root, &blocks, &upcase, &missing).unwrap(), None);
        }
    }

    #[test]
    fn blocks_and_roots_round_trip() {
        let upcase = UpCase::default();
        let node = Node { entries: sorted(&upcase, 10), last_child: Some(4) };
        let mut block = build_block(4096, 3, &node).unwrap();
        assert_eq!(parse_block(&mut block.clone(), 3).unwrap(), node);
        // In the wrong place.
        assert!(parse_block(&mut block, 2).is_err());
        let root = IndexRoot { indexed_type: 0x30, collation: 1, block_size: 4096, clusters_per_block: 1, node: Node { entries: sorted(&upcase, 2), last_child: None } };
        assert_eq!(IndexRoot::parse(&root.build()).unwrap(), root);
        assert_eq!(root.build().len(), IndexRoot::size_with(&root.node));
    }

    #[test]
    fn cycles_and_bad_entries_are_errors() {
        let upcase = UpCase::default();
        let looping = Map([(0u64, Node { entries: vec![], last_child: Some(0) })].into_iter().collect());
        let root = Node { entries: vec![], last_child: Some(0) };
        assert!(walk(&root, &looping).is_err());
        let name: Vec<u16> = "x".encode_utf16().collect();
        assert!(find(&root, &looping, &upcase, &name).is_err());
        // Entries claiming more than there is.
        let mut raw = encode_node(&Node { entries: sorted(&upcase, 3), last_child: None });
        put_u16(&mut raw, 8, 4000);
        assert!(parse_node(&raw, 0, raw.len()).is_err());
        let mut raw = encode_node(&Node { entries: sorted(&upcase, 3), last_child: None });
        let end = raw.len() - 16;
        raw.truncate(end);
        assert!(parse_node(&raw, 0, raw.len()).is_err());
    }
}
