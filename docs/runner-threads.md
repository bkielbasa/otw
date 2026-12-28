# The headless runner's threads

How `otw-vm --run` (the Unicorn runner, `crates/otw-kernel/src/cpu.rs` and
`cpu_arm64.rs`) runs a program's threads. Bare metal is not described
here: there every thread has a kernel stack and the scheduler is the
kernel's.

## Two ways

- **Taking turns (the default).** One host thread, one Unicorn engine and
  one `RunState` per process. One guest thread runs at a time; the others
  are off the CPU (`RunState::threads`). The subsystem decides who runs
  (`sync::run_ready_threads`, in `otw-win32-core`), the runner only
  changes places (`GuestMemory::run_thread`, `suspend_thread`,
  `park_thread`).
- **A CPU each (`OTW_PARALLEL_THREADS=1`).** An engine, a host thread and
  a `RunState` per guest thread over one address space; the process's
  lock (`BigLock`) keeps the subsystem to one thread at a time. Nothing
  below applies to it.

Either way a process is not alone: each process has a host thread of its
own, and a section two of them map is the same host memory. So every
engine translates locked instructions (`lock cmpxchg`, `lock xadd`,
`xchg`) as host atomics, also when its own threads take turns
(`cpu::atomics::host_atomics`, #2418): as a plain load and store, two
processes' compare-and-swaps on a word of shared memory both succeeded.

## A host stack per guest thread ("strands", #489)

Both runners do this the same way: x86/x64 guests (`cpu.rs`) and ARM64
guests (`cpu_arm64.rs`, which uses `cpu.rs`'s `HostStack`), on x86-64
and AArch64 hosts.

Running a thread's guest code means `uc_emu_start` on some host stack,
and every callback the subsystem makes into the program in the middle of
an API call (a window procedure, an APC, a DllMain, an exception handler)
is another `uc_emu_start` nested in the hook of that call. So a thread in
the middle of a callback has host frames that cannot be put aside by
making its call again later.

Until #489 the threads were nested on the one host stack: the first
thread ran thread A from inside its own wait, A ran B from inside its
wait. A thread that waited at its top level came off the CPU by making
its call again later, and all was well. A thread that waited inside a
callback could not: it ran the others *over* itself and went on only when
they had all returned to it, and everything under it, the first thread
included, stood still meanwhile. If what it waited for was the work of a
thread under it, it waited for good (#274, #475, #459, #478).

Now every guest thread but the first has a host stack of its own
(`strand::Strand`: 64 MiB of address space, used pages only, a guard
page; switched with a few lines of assembly), all on the process's one
host thread:

- `run_thread(id)` switches to the thread's stack. Its guest code and
  everything it calls, callbacks included, live there.
- A thread that waits at its top level comes off the CPU as before: its
  call is made again when it next runs (`suspend_thread`), and its stack
  is empty meanwhile (parked in the loop that runs its code).
- A thread that waits where it cannot make its call again (inside a
  callback) **parks in place** (`park_thread`): control goes back to
  whoever gave it the CPU, its frames stay on its own stack, and the next
  `run_thread` goes on in the middle of its wait.
- The first thread keeps the host thread's own stack and is never parked:
  it is where the others are run from. When it waits, wherever, it runs
  the threads that can go on, each until it waits again.

Nothing is ever run *over* a waiting thread, so no thread goes on only
once another returns.

### Invariants

1. **One runs.** Exactly one host stack of a process runs at a time, and
   they change places only at `HostStack::run` (to a thread) and
   `strand::Handle::park` (back). No preemption by the host: a stack
   keeps the CPU until it calls one of the two.
2. **Parks only where another thread could get in anyway.** `park_thread`
   is called from the subsystem's waits (`sync::park_for`: the wait
   loop, a time slice's end at an API call, `Sleep(0)`), with the
   process's lock held once and no borrow of the process's state alive:
   the places where, with a CPU per thread, the lock is given up and any
   other thread may run the subsystem. So a switch brings no interleaving
   that `OTW_PARALLEL_THREADS=1` and bare metal do not already have.
3. **The lock stays with the host thread.** The process's lock is held
   across a switch, at the same depth on both sides (a hook holds it
   once). What goes with the *call* and not with the host thread changes
   hands with the stack (`HostStack::run`):
   - Unicorn's levels of `uc_emu_start` in progress (`otw_strand_switch`,
     see `vendor/unicorn-engine-sys/OTW.md`);
   - the call a panic's report would name (`contain::host` `SERVING`);
   - the call states saved by `BigLock::release_all` and not yet taken
     back (`lock::KEPT`): `reacquire` takes the innermost one, which is
     the running stack's only if the list ends with that stack's;
   - the process's call state itself (the running thread's id, its last
     error, whether it is in a system service): read before a park or a
     run and put back after (`BigLock::call_state`).
4. **Thread-locals are the host thread's.** Any other `thread_local!`
   that a call sets for its own length must not be set across a wait or a
   callback into the program (none is today: the ones that are set for
   the length of a call cover file, registry and allocation work that
   neither waits nor calls the program). One that must would have to
   change hands in `HostStack::run` like the three above.
5. **A parked thread's frames are left the ordinary way.** A stack is
   never thrown away with frames on it. At the process's end
   (`drain_strands`) each parked thread is given the CPU a last time: the
   process is ending, so its wait gives way, its callbacks return and its
   stack unwinds by returning. TerminateThread on a thread parked in
   place does the same for that thread. A stack that still does not end
   is leaked with a message, not freed.
6. **The first thread is not parked.** `park_thread` refuses on the host
   thread's own stack, for a thread on a CPU of its own, on bare metal,
   while the process is ending and while an exception's resume is on its
   way out through the levels; the caller then waits as before (it runs
   the others, or sleeps).
7. **Registers.** The engine holds the running thread's registers. A
   thread off the CPU has them in its `ThreadSlot`; a thread that gave
   the CPU to another has them in `RunState::beneath` until it gets the
   CPU back.

### What it replaced

With nothing run over a waiting thread, these are gone (#489, step 3):

- exceptions put off while a thread under the raising one might hold a
  lock (`put_off_dispatch`, up to a second, with the list of critical
  sections it looked through, #475);
- the 100 ms the first thread had to keep the CPU inside a callback
  before it ran the others there (`kept_cpu_in_callback`);
- the "waits for good" notes (#274, #475): the situations they named
  cannot arise.

Kept: `leave_left_levels` (#459). A thread that leaves a callback
without returning from it (CoreCLR going on after a catch, a `longjmp`
out of a window procedure) still has that level's frames on its host
stack and in the engine's count of nested runs; they are ended at its
next call so that they do not pile up, one per exception caught. It no
longer has anything to do with other threads.

### What still runs one thread from another

- The first thread runs every other thread: from its waits, at the end
  of its time slice, when a new internal thread must start at once. It
  is never under a thread that waits for it: that thread parks.
- A thread whose park is refused (invariant 6: the process ending, an
  exception's resume in progress) falls back to running the others from
  where it is, as all threads did before. It cannot wait for long there:
  the first is ending and waits give way, the second is on its way back
  to guest code.

## Time slices (#1107)

Threads that take turns change places in three ways:

- A thread **waits**: the others run (above).
- A thread has had the CPU for `OTW_SLICE_MS` (15 ms of wall-clock time)
  when it makes an API call (`sync::preempt`): it comes off the CPU, or
  parks, there.
- A thread has run **four million guest instructions** of its own code
  since it got the CPU (`OTW_SLICE_INSNS`; 0 turns it off): the engine
  stops it between two blocks (`otw_slice_set` in the vendored Unicorn,
  see its `OTW.md`), and `sync::slice_ended` lets the others have their
  turns. A thread on a stack of its own parks where it is; the first
  thread runs the threads that can go on. Without this a thread that
  spins in its own code and makes no calls kept the CPU for good, and a
  process whose first thread waited for it never ended.

The instruction slice is counted, not timed: the same program is stopped
at the same instructions every run. (The 15 ms slice at API calls is not
deterministic and never was.)

A thread stopped by its instruction slice is in its own code, not in a
call: its registers are the ones a debugger or a crash dump should see
(`ThreadSlot::own_code`), where a thread stopped in a call is shown at
the call's return.

If the process's state is in use when the slice ends (the thread is in a
callback that the subsystem made while it held a borrow), the thread just
goes on and is asked again a slice later.

What it costs: each translated block takes its instruction count off a
budget as it starts (a load, a subtraction, a store and an `or` more).
A loop of one tiny block, the worst case, runs about 7% slower; engines
of processes with a CPU per thread do not translate the check at all.
