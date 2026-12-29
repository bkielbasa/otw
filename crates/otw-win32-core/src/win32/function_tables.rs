//! The function tables of code that is in no image (x64 and ARM64):
//! RtlAddFunctionTable's, RtlAddGrowableFunctionTable's, and those of
//! OTW's own machine code (`native::placed_at`). `seh64::lookup` asks them
//! for an address no module has.
//!
//! A deleted table must be gone at once: .NET 11 replaces its tables while
//! it runs and uses their memory again, so an entry read from one left
//! behind covers any address by chance (#2707: KERNELBASE's own, which cut
//! the walk off before the frame that would have caught the exception).
//!
//! What Windows does is `scripts/windows-oracle/ftable2707.c`
//! (`testdata/ftable2707-windows.txt`): the same table added twice needs
//! two deletes; a delete that finds none answers 0; RtlDeleteFunctionTable
//! takes a growable table by its address too; a growable table's entry past
//! the end of its range is not found, nor is one past its count. Windows
//! raises STATUS_BAD_FUNCTION_TABLE for a growable table deleted twice and
//! STATUS_INVALID_PARAMETER for one grown to fewer entries; here both
//! change nothing.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// One table: `count` entries at `table`, relative to `base`, for code in
/// [base, limit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FunctionTable {
    pub base: u64,
    pub limit: u64,
    pub table: u64,
    pub count: u32,
    /// A growable table's handle; 0 for the others.
    handle: u64,
}

/// The process's tables, in the order they were added.
#[derive(Debug, Default)]
pub struct FunctionTables {
    tables: Vec<FunctionTable>,
    /// Handles handed out so far: none is given twice.
    handles: u64,
}

/// Below the first handle: a value that is no address of the program's.
const HANDLES: u64 = 0x6F00_0000;

impl FunctionTables {
    /// RtlAddFunctionTable(table, count, base).
    pub fn add(&mut self, base: u64, table: u64, count: u32) {
        // (An entry's offsets have 32 bits.)
        let limit = base.saturating_add(1 << 32);
        self.tables.push(FunctionTable { base, limit, table, count, handle: 0 });
    }

    /// As `add`, once for each `base`: OTW's own code.
    pub fn add_once(&mut self, base: u64, table: u64, count: u32) {
        if !self.tables.iter().any(|t| t.base == base) {
            self.add(base, table, count);
        }
    }

    /// RtlAddGrowableFunctionTable: the table's handle.
    pub fn add_growable(&mut self, base: u64, limit: u64, table: u64, count: u32) -> u64 {
        self.handles += 1;
        let handle = HANDLES + self.handles;
        self.tables.push(FunctionTable { base, limit, table, count, handle });
        handle
    }

    /// RtlGrowFunctionTable: the table has `count` entries now.
    pub fn grow(&mut self, handle: u64, count: u32) {
        if let Some(table) = self.tables.iter_mut().find(|t| handle != 0 && t.handle == handle) {
            table.count = table.count.max(count);
        }
    }

    /// RtlDeleteGrowableFunctionTable.
    pub fn delete_growable(&mut self, handle: u64) {
        self.tables.retain(|t| handle == 0 || t.handle != handle);
    }

    /// RtlDeleteFunctionTable: one table at `table`, of either kind;
    /// whether there was one.
    pub fn delete(&mut self, table: u64) -> bool {
        let found = self.tables.iter().position(|t| t.table == table);
        if let Some(index) = found {
            self.tables.remove(index);
        }
        found.is_some()
    }

    /// The tables whose range has `pc` in it.
    pub fn covering(&self, pc: u64) -> Vec<FunctionTable> {
        self.tables.iter().copied().filter(|t| (t.base..t.limit).contains(&pc)).collect()
    }
}
