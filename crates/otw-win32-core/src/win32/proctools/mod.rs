//! TASKLIST.EXE and TASKKILL.EXE, built in (#3053): the processes that run,
//! listed (`tasklist`) and ended (`taskkill`) from the command line, with
//! the filters, the layouts and the exit codes measured on Windows
//! (`scripts/windows-oracle/proctools3053.c`). The processes come from
//! `procs` (its table of each process's windows, token and memory), the
//! ending from `procs` and `ipc::end_other_process`.

pub mod api;
pub mod filter;
pub mod taskkill;
pub mod tasklist;

#[cfg(all(test, feature = "std"))]
mod tests;
#[cfg(all(test, feature = "std"))]
mod taskkill_tests;
