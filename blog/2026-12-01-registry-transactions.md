---
title: "CreateTransaction returned NULL: giving Firefox's registry writes a real commit"
date: 2026-12-01
issue: [85, 84]
tags: [firefox, registry, advapi32, dotnet]
description: "Firefox writes some registry keys inside a kernel transaction. OTW had no KTM, so bare metal stubbed the calls to 0 and the writes went nowhere. How a copy of the tree and a three-way merge give transactions that commit all at once, and what one missing .NET call had in common with it."
---

Windows Vista added the Kernel Transaction Manager (KTM): a program can
open a transaction, make registry (and NTFS) changes "in" it, and commit
them all at once or roll them all back. Microsoft has discouraged
Transactional NTFS for years, but the registry half is small and still
used. Firefox's `xul.dll` imports three of its functions, and OTW had
none of them.

## The symptom

OTW's bare-metal kernel runs programs with a "stub missing functions"
policy: a function OTW does not implement returns 0 instead of stopping
the program, and the serial log says so. Firefox 161 printed:

```
[stub] ktmw32.dll!CreateTransaction returns 0
[stub] advapi32.dll!RegCreateKeyTransactedW returns 0
```

Both answers were wrong in a way the program could not see:

- `CreateTransaction` fails with `INVALID_HANDLE_VALUE` (-1), not NULL.
  NULL passed Firefox's check, and Firefox went on with a "transaction"
  of 0.
- `RegCreateKeyTransactedW` returning 0 means `ERROR_SUCCESS`, but it
  never wrote the `HKEY` out-parameter. Firefox then wrote its values
  through whatever was in that variable, and they went nowhere.

On the headless runner, which has no stubs, the first call would have
stopped Firefox instead. The headless loader's trace lists what xul.dll
wanted:

```
[module] xul.dll: missing ktmw32.dll!CommitTransaction
[module] xul.dll: missing ktmw32.dll!CreateTransaction
[module] xul.dll: missing advapi32.dll!RegCreateKeyTransactedW
```

Firefox imports no `RollbackTransaction`. Its pattern is create, write,
commit, close. A transaction that is never committed is rolled back when
its handle is closed.

## The design

OTW keeps the whole registry of a drive as one in-memory tree, shared by
every process and saved to `C:\WINDOWS\REGISTRY.REG`. All the `Reg*`
functions work on that tree through one helper, `with(|registry| ...)`,
which holds the registry lock for the duration of a closure. That made
transactions cheap to add without touching the functions themselves:

```mermaid
sequenceDiagram
    participant F as Firefox
    participant R as OTW registry
    participant W as transaction's tree
    F->>R: CreateTransaction() = T
    F->>R: RegCreateKeyTransactedW(HKCU, "...\\UserChoice", T)
    R->>W: first use: copy the tree (base + work)
    R->>W: create the key in work; HKEY now belongs to T
    F->>R: RegSetValueExW(HKEY, "ProgId" / "Hash")
    R->>W: set in work (others still see nothing)
    F->>R: CommitTransaction(T)
    R->>R: merge(real, base, work): apply only what T changed
    F->>R: RegCloseKey(HKEY), CloseHandle(T)
```

- **A transaction's view.** The first time a transaction touches the
  registry, it takes two copies of the tree: `base` (the tree as it was
  then) and `work` (where its changes go). While a call runs inside a
  transaction, which a thread-local marks, `with` swaps `work` in as
  the tree, runs the unchanged `Reg*` code, and swaps it back, all under
  the lock. Saving to disk is suppressed while the tree is swapped, so a
  `RegFlushKey` in a transaction cannot write uncommitted data.
- **Which calls are in it.** `RegCreateKeyTransacted`,
  `RegOpenKeyTransacted` and `RegDeleteKeyTransacted` name the
  transaction. Every key they open is recorded as belonging to it, and
  so is every key opened under such a key. Any other call on such a key
  runs in the transaction too, as on Windows.
- **Commit is a three-way merge.** Copying `work` over the real tree
  would undo whatever other processes wrote while the transaction was
  open. Instead the commit compares `work` with `base` and applies
  only the differences to the tree as it is now: values set or changed,
  values deleted, keys made, keys deleted.

```mermaid
flowchart LR
    B["base<br/>(tree at first use)"] --> D{"diff"}
    W["work<br/>(transaction's changes)"] --> D
    D -->|"set/delete values,<br/>make/delete keys"| R["real tree now<br/>(others' changes kept)"]
```

- **The rest of the lifecycle.** A rollback, or closing an uncommitted
  transaction's handle, drops both copies. After a commit or rollback,
  anything done through the transaction's keys fails with
  `ERROR_TRANSACTION_NOT_ACTIVE`, except closing them. An unknown
  transaction handle is `ERROR_INVALID_HANDLE`. Ordinary registry calls
  and `CloseHandle` only look for transactions while any exist, so
  programs that never use KTM pay nothing.

On bare metal, the serial log of four Firefox starts on one drive
(including one where it ran its "Set as default browser" path) no
longer lists any KTM or transacted registry stub.

The isolation is snapshot isolation. A transaction does not see what
others commit after its first use. That is close to what the KTM gives
for the registry and is all Firefox's pattern needs.

## The same shape: a .NET program and one missing function

The same week, a .NET 8 WinForms program (GHelper) died on the headless
runner as soon as the managed thread pool started a worker:

```
Unhandled exception. System.EntryPointNotFoundException: Unable to find an entry point named '(null)' in DLL 'kernel32.dll'.
   at Interop.Kernel32.GetThreadIOPendingFlag(IntPtr hThread, BOOL& lpIOIsPending)
   at System.Threading.PortableThreadPool.WorkerThread.get_IsIOPending()
```

.NET's portable thread pool asks `GetThreadIOPendingFlag` before it
lets an idle worker go, so that it does not end a thread that still has
overlapped I/O in flight. OTW completes every I/O request before the call
that made it returns, so the honest answer is always "nothing pending":
the function now writes FALSE and returns TRUE for the current-thread
pseudo handle or a real thread handle. With it, two thread pool workers
asked (both with the pseudo handle `GetCurrentThread()` gives), and
GHelper kept running until the test run's time limit.

Both bugs had the same shape: a small API that a large program calls on
an ordinary path, where a missing entry point (or a stub that says
"success" and does nothing) breaks something far away from the call.

## What it teaches

- A stub's return value is an answer, and it can be a dangerous one. 0
  is `ERROR_SUCCESS` for registry functions and a valid-looking handle
  check for `CreateTransaction`. A stub that claims success without
  doing the work hides the problem better than a crash would.
- If every operation on shared state goes through one choke point, many
  features can be added there without touching the operations
  themselves. Here a tree swap under the existing lock made every
  `Reg*` function transactional.
- A commit has to merge what the transaction changed, not copy its
  whole snapshot, or it loses other writers' updates.
