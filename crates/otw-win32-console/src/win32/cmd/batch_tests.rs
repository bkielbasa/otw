//! Unit tests for batch file transfers without `call`, `call` recursion
//! bounds, and stopping runaway batch loops (#3073).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::host::{DirEntry, Error, Handle, Host, Metadata, OpenInfo, OpenMode, Process, Stamp, StartInfo, Volume};
use super::super::memhost::MemoryHost;
use super::*;

#[test]
fn lines_and_labels() {
    assert_eq!(split_lines("a\r\nb\nc\x1ajunk"), vec!["a", "b", "c"]);
    assert_eq!(label_of(":start"), Some("start"));
    assert_eq!(label_of("  :loop rest"), Some("loop"));
    assert_eq!(label_of(":: comment"), Some(""));
    assert_eq!(label_of("echo :x"), None);
}

/// #3073: a batch file named `reg.bat` in the current folder resolves `reg`
/// to itself before `PATH` (`C:\Windows\System32\reg.exe`). Invoking a batch
/// file without `call` transfers control in a loop rather than recursing on
/// the Rust call stack, so thousands of self-transfers succeed on a 256 KiB
/// stack and lines after the transfer never run.
#[test]
fn self_transfer_without_call_runs_in_a_loop_without_growing_the_stack() {
    let join = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let mut host = MemoryHost::new();
            host.program("C:\\Windows\\System32\\reg.exe", |run| {
                run.print("system32-reg\r\n");
                0
            });
            host.file(
                "C:\\reg.bat",
                "@echo off\r\nset /a n+=1\r\nif %n% lss 5000 reg step-%n%\r\necho done %n% [%0] [%1] [%~f0]\r\n",
            );
            let mut cmd = Cmd::new(&mut host);
            let code = cmd.main("/c C:\\reg.bat");
            assert_eq!(code, 0);
            assert!(cmd.frames.is_empty());
            assert!(host.started.is_empty(), "C:\\reg.bat in CWD comes before PATH");
            assert_eq!(host.out(), "done 5000 [reg] [step-4999] [C:\\reg.bat]\r\n");
        })
        .unwrap();
    join.join().unwrap();
}

/// #3073: transferring between batch files without `call` replaces the
/// active batch frame (lines after the transfer do not run, `setlocal` and
/// redirected streams stay in force until the transferred chain ends, and
/// an outer `call` still returns to its caller with the final exit code).
#[test]
fn batch_transfer_without_call_replaces_caller_preserves_setlocal_and_redirects() {
    let mut host = MemoryHost::new();
    host.file(
        "C:\\outer.bat",
        "@echo off\r\nset V=outer\r\ncall C:\\a.bat 1\r\necho back el=%errorlevel% V=%V%\r\n",
    );
    host.file(
        "C:\\a.bat",
        "@echo off\r\nif \"%1\"==\"1\" (\r\n  setlocal\r\n  set V=in-a\r\n  C:\\b.bat 2 > C:\\redir.txt\r\n  echo never-a1\r\n)\r\necho a-final V=%V% arg=%1\r\nexit /b 7\r\n",
    );
    host.file(
        "C:\\b.bat",
        "@echo off\r\necho in-b V=%V% 0=%~nx0 1=%1\r\nset V=in-b\r\nC:\\a.bat 3\r\necho never-b\r\n",
    );
    let code = Cmd::new(&mut host).main("/c C:\\outer.bat");
    assert_eq!(code, 7);
    assert_eq!(host.out(), "back el=7 V=outer\r\n");
    assert_eq!(
        host.read_file("C:\\redir.txt").as_deref(),
        Some("in-b V=in-a 0=b.bat 1=2\r\na-final V=in-b arg=3\r\n"),
    );

    // A non-`call` transfer inside a `call :label` replaces only the label's
    // frame and returns to the line after `call :label`, and a transfer inside
    // `for` unwinds its loop variable cleanly.
    let mut host = MemoryHost::new();
    host.file("C:\\leaf.bat", "@echo off\r\necho leaf [%%i] %1\r\nexit /b 4\r\n");
    host.file(
        "C:\\sub.bat",
        "@echo off\r\ncall :work\r\necho after-sub el=%errorlevel%\r\ngoto :eof\r\n:work\r\nfor %%i in (first second) do (\r\n  C:\\leaf.bat %%i\r\n  echo never-for\r\n)\r\necho never-work\r\n",
    );
    let code = Cmd::new(&mut host).main("/c C:\\sub.bat");
    assert_eq!(code, 4);
    assert_eq!(host.out(), "leaf [%i] first\r\nafter-sub el=4\r\n");
}

/// Redirected self-transfers (`>>`) across many iterations keep only active
/// handles open and append in order without overflowing the stack.
#[test]
fn redirected_self_transfers_do_not_leak_handles_or_stack() {
    let join = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let mut host = MemoryHost::new();
            host.file(
                "C:\\step.bat",
                "@echo off\r\nset /a n+=1\r\necho %n%\r\nif %n% lss 200 C:\\step.bat >> C:\\log.txt\r\n",
            );
            let code = Cmd::new(&mut host).main("/c C:\\step.bat > C:\\log.txt");
            assert_eq!(code, 0);
            let expected: String = (1..=200).map(|i| format!("{i}\r\n")).collect();
            assert_eq!(host.read_file("C:\\log.txt").as_deref(), Some(expected.as_str()));
        })
        .unwrap();
    join.join().unwrap();
}

/// A [`Host`] wrapper that marks the process as stopping once `remaining`
/// checks have passed, modelling the headless runner's timeout / process
/// termination on an unconditional infinite self-transferring `reg.bat`.
struct StoppingAfter {
    inner: MemoryHost,
    remaining: usize,
    checks: usize,
}

impl Host for StoppingAfter {
    fn environment(&mut self) -> Vec<(String, String)> { self.inner.environment() }
    fn current_directory(&mut self) -> String { self.inner.current_directory() }
    fn current_directory_changed(&mut self, path: &str) { self.inner.current_directory_changed(path); }
    fn version(&mut self) -> String { self.inner.version() }
    fn now(&mut self) -> Stamp { self.inner.now() }
    fn metadata(&mut self, path: &str) -> Result<Metadata, Error> { self.inner.metadata(path) }
    fn dot_metadata(&mut self, path: &str) -> (Metadata, Metadata) { self.inner.dot_metadata(path) }
    fn list_dir(&mut self, path: &str) -> Result<Vec<DirEntry>, Error> { self.inner.list_dir(path) }
    fn create_dir(&mut self, path: &str) -> Result<(), Error> { self.inner.create_dir(path) }
    fn remove_dir(&mut self, path: &str) -> Result<(), Error> { self.inner.remove_dir(path) }
    fn remove_file(&mut self, path: &str) -> Result<(), Error> { self.inner.remove_file(path) }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Error> { self.inner.rename(from, to) }
    fn copy_file(&mut self, from: &str, to: &str) -> Result<(), Error> { self.inner.copy_file(from, to) }
    fn volume(&mut self, drive: char) -> Option<Volume> { self.inner.volume(drive) }
    fn std_handles(&mut self) -> [Handle; 3] { self.inner.std_handles() }
    fn open(&mut self, path: &str, mode: OpenMode) -> Result<Handle, Error> { self.inner.open(path, mode) }
    fn open_null(&mut self) -> Handle { self.inner.open_null() }
    fn pipe(&mut self) -> Result<(Handle, Handle), Error> { self.inner.pipe() }
    fn read(&mut self, handle: Handle, buf: &mut [u8]) -> Result<usize, Error> { self.inner.read(handle, buf) }
    fn read_line(&mut self, handle: Handle) -> Result<Option<String>, Error> { self.inner.read_line(handle) }
    fn write(&mut self, handle: Handle, bytes: &[u8]) -> Result<(), Error> { self.inner.write(handle, bytes) }
    fn close(&mut self, handle: Handle) { self.inner.close(handle); }
    fn is_console(&mut self, handle: Handle) -> bool { self.inner.is_console(handle) }
    fn start(&mut self, info: &StartInfo) -> Result<Process, Error> { self.inner.start(info) }
    fn shell_open(&mut self, info: &OpenInfo) -> Result<Option<Process>, Error> { self.inner.shell_open(info) }
    fn wait(&mut self, process: Process) -> u32 { self.inner.wait(process) }
    fn release(&mut self, process: Process) { self.inner.release(process); }
    fn stopping(&mut self) -> bool {
        self.checks += 1;
        if self.remaining == 0 {
            true
        } else {
            self.remaining -= 1;
            false
        }
    }
}

/// #3073: an unconditional `reg.bat` (`reg add ...` with no base case) loops
/// with constant stack until `Host::stopping()` becomes true, then exits
/// immediately without prompting `Terminate batch job (Y/N)?` even when
/// stdin contains `n`.
#[test]
fn unconditional_self_transfer_stops_cleanly_when_stopping() {
    let join = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(|| {
            let mut inner = MemoryHost::new();
            inner.program("C:\\Windows\\System32\\reg.exe", |_| 0);
            inner.file("C:\\reg.bat", "@echo off\r\nreg add HKCU\\Software\\Test /f\r\necho unreachable\r\n");
            inner.type_input(&"n\r\n".repeat(32));
            let mut host = StoppingAfter { inner, remaining: 2_000, checks: 0 };
            let mut cmd = Cmd::new(&mut host);
            let _ = cmd.main("/c C:\\reg.bat");
            assert!(cmd.frames.is_empty());
            assert!(host.checks > 2_000);
            assert_eq!(host.inner.out(), "");
            assert_eq!(host.inner.err(), "");
        })
        .unwrap();
    join.join().unwrap();
}

/// Unbounded `call` recursion (`call self.bat` or `call :loop`) stops at the
/// recursion limit instead of overflowing the host/kernel stack, while normal
/// nested `call`s return to their callers.
#[test]
fn infinite_call_recursion_stops_before_overflowing_the_stack() {
    let join = std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let mut host = MemoryHost::new();
            host.file("C:\\rec.bat", "@echo off\r\ncall C:\\rec.bat\r\necho unreachable\r\n");
            let code = Cmd::new(&mut host).main("/c C:\\rec.bat");
            assert_eq!(code, 1);
            assert_eq!(host.out(), "");
            assert!(!host.err().is_empty(), "recursion error reported on stderr");

            let mut host = MemoryHost::new();
            host.file("C:\\lbl.bat", "@echo off\r\ncall :sub\r\necho unreachable\r\n:sub\r\ncall :sub\r\n");
            let code = Cmd::new(&mut host).main("/c C:\\lbl.bat");
            assert_eq!(code, 1);
            assert_eq!(host.out(), "");
            assert!(!host.err().is_empty());
        })
        .unwrap();
    join.join().unwrap();

    // Normal nested `call` (20 levels) still returns all the way out.
    let mut host = MemoryHost::new();
    host.file(
        "C:\\nest.bat",
        "@echo off\r\nif %1 geq 20 (\r\n  set reached=%1\r\n  exit /b 0\r\n)\r\nset /a next=%1+1\r\ncall C:\\nest.bat %next%\r\nif %1==1 echo done %reached%\r\n",
    );
    let code = Cmd::new(&mut host).main("/c C:\\nest.bat 1");
    assert_eq!(code, 0);
    assert_eq!(host.out(), "done 20\r\n");
}

/// Without `ComSpec`/`cmd.exe`, a batch file on a pipe side runs in-process
/// without terminating the outer batch file, even when the piped batch file
/// itself transfers to another batch file without `call`.
#[test]
fn piped_batch_without_comspec_does_not_end_outer_batch() {
    let mut host = MemoryHost::new();
    host.remove_cmd();
    host.file("C:\\b1.bat", "@echo off\r\nC:\\b2.bat\r\necho never-b1\r\n");
    host.file("C:\\b2.bat", "@echo off\r\necho piped-ok\r\n");
    host.file(
        "C:\\outer.bat",
        "@echo off\r\nC:\\b1.bat | findstr piped\r\nfor /f %%x in ('C:\\b1.bat') do echo forf-%%x\r\necho outer-after\r\n",
    );
    let code = Cmd::new(&mut host).main("/c C:\\outer.bat");
    assert_eq!(code, 0);
    assert_eq!(host.out(), "piped-ok\r\nforf-piped-ok\r\nouter-after\r\n");
}
