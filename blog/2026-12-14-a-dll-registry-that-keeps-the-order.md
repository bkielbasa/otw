---
title: "A DLL registry without a linker trick: taking the leaves out of a dispatch chain without changing what answers a call"
date: 2026-12-14
issue: [399, 401]
tags: [architecture, performance, d3d11, opengl, directwrite, gdiplus, testing]
description: "OTW's Win32 core named every DLL family in hand-written if-chains, so a change to Direct3D rebuilt and retested everything. Turning the chains into loops over registered DLLs looks mechanical; keeping each call answered by the same code, with no new allocation, came down to where the loops sit, a trait object made from a generic memory, and a borrow that a method call no longer extended."
---

OTW runs Windows programs on its own kernel, and its Win32 subsystem is
one Rust crate of 350,000 lines. When a program calls an import, the call
goes through hand-written chains of `if`s that ask module after module
whether the function is theirs: the sandbox first, then the C runtimes,
then OpenGL, Direct3D 11, DirectWrite, ... and at the end USER32 and GDI32.
Because the core names every DLL family, every family can reach every
other one, and nothing says which programs a change can affect: every
merge reruns all 34 real-program tests (#399).

The plan (docs/crate-split.md) splits the crate into a core and "leaf"
crates per DLL family. The first step (#401) changes no file's crate: the
leaves register with the core, and the core stops naming them. This post
is about what that took for the first four leaves (Direct3D 11 with the
D3D compiler's exports, OpenGL, DirectWrite and GDI+).

## The chains are not one list

The obvious registry is "a sorted list of DLLs, ask each in turn". But
there is no single chain. A 32-bit call goes through `call_subsystem`, then
`dispatch_with_memory`; a 64-bit one through `x64::call`; the stack size a
32-bit call pops comes from `own_arg_count`, a 64-bit one's from
`x64::arg_count`. Each places the leaves somewhere different relative to the
core's own steps:

```mermaid
flowchart LR
  subgraph c32["32-bit call (call_subsystem)"]
    direction LR
    s1[sandbox] --> s2[console] --> s3[msvcrt / ucrt] --> L1["leaves: wide32<br/>OpenGL, D3D11, DirectWrite"] --> s4[processes, NT] --> s5["dispatch_with_memory:<br/>ordinals, OLE, clock, sync, crypt"] --> L2["leaves: by name<br/>GDI+"] --> s6["RPCRT4 ... VERSION,<br/>metafile DC, GDI, USER"]
  end
  subgraph c64["64-bit call (x64::call)"]
    direction LR
    t1[sandbox] --> t2[ucrt / msvcrt] --> L3["leaves: 64-bit<br/>DirectWrite, GDI+, OpenGL, D3D11"] --> t3[preempt] --> t4[console, ipc, NT ...]
  end
```

The order is behaviour: the sandbox's check must come before anything
runs; a metafile DC records GDI calls before GDI draws them; a 32-bit
program's pipe calls go to `ipc`. So the registry has no single `order`
that decides everything. Each place a chain asked a leaf became a pair of
trait methods, and the chain loops over the registered leaves at exactly
that place:

```rust
pub trait Dll: Sync {
    fn name(&self) -> &'static str;
    fn order(&self) -> u8 { 50 }   // among the leaves, at each place
    fn wide32_arg_count(&self, dll: &str, name: &ImportName) -> Answer<usize> { None }
    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, ...) -> Answer<ApiOutcome> { None }
    fn arg_count32(&self, dll: &str, name: &str) -> Answer<usize> { None }
    fn call32(&self, ...) -> Answer<ApiOutcome> { None }
    fn arg_count64(&self, dll: &str, name: &ImportName) -> Answer<usize> { None }
    fn call64(&self, ...) -> Answer<ApiOutcome> { None }
    fn native32(&self, dll: &str, name: &str) -> Answer<Native> { None }
    fn entry_points(&self, entries: &mut Vec<(String, String)>) {}
}
```

`Answer<T>` is `Option<Option<T>>`, and both levels matter. The old code
said `if dll == "dwrite.dll" { return dwrite::arg_count32(name?) }`: a
DirectWrite function OTW lacks ends the chain with `None` (the loader
reports it missing) instead of falling through to GDI or USER32. "Not
mine" and "mine, but I have no such function" are different answers.

Moving GDI+ needed one argument. It sat between MSI and VERSION, among
eight checks of the form `if dll == "x.dll" { return ... }`. Each is keyed
by a different DLL name, so no call can reach two of them; asking the
leaves before the whole group answers every call as before. The same
reasoning orders the leaves among themselves: every registered leaf serves
DLL names no other one does, and a unit test asks every leaf about every
leaf's entry points and a sample of exports and checks that exactly one
claims each, at each place.

## A trait object from a generic memory

`dispatch_with_memory` is generic: `M: GuestMemory + ?Sized`. About twenty
callers inside the subsystem pass their own generic `memory` on. A
registered leaf is a trait object, so its methods take
`&mut dyn GuestMemory`, and an `&mut M` with `M: ?Sized` cannot be
coerced to that (when `M` is itself `dyn GuestMemory` there is no second
vtable to make). The fix is a wrapper on the stack:

```rust
pub struct AsDyn<'m, M: GuestMemory + ?Sized>(pub &'m mut M);
impl<M: GuestMemory + ?Sized> GuestMemory for AsDyn<'_, M> { /* all 63 methods passed on */ }
```

All 63, not the 3 required ones. `GuestMemory` has 60 provided methods
(`current_thread`, `is_arm64`, `xmm`, `call_guest`, ...), and a wrapper
that forwards only the required ones compiles and answers every other
question with the trait's default: thread 1, not ARM64, XMM registers zero.
The subsystem already had such a wrapper in `ipc` that forwarded four
methods; it worked only because the code it was given to never asked for
more. It is now `AsDyn` too, and a test counts the methods of the trait and
of the impl in the source file, so a method added to one and not the other
fails the build's tests.

## State by type, made on first use

`SharedState` had a named field for each leaf's state (`d3d11`, `opengl`,
`dwrite`, `gdiplus`), which is the core naming the leaf's types. These
became one field, `ext`, keyed by type: `shared.ext.get::<State>()`. Two
details decided its shape:

- The state cannot be made when `SharedState` is: integration tests and the
  desktop session make a `SharedState` before the first `Vm` registers the
  leaves. So it is made on first use.
- Many leaf functions read their state through `ctx.shared.borrow()`, a
  shared borrow. A `HashMap<TypeId, Box<dyn Any>>` can only insert through
  `&mut`, so turning those into `borrow_mut()` would risk a `BorrowMutError`
  wherever another borrow is alive. Instead `Ext` is a fixed array of
  `OnceCell<Box<dyn Any>>`: slots fill in order and are never emptied, so a
  lookup walks the filled slots comparing types, and a missing state is
  made in the first empty slot through `&self`. No allocation but the
  state's own, once per process.

```mermaid
flowchart LR
  get["ext.get::&lt;T&gt;()"] --> s0{"slot 0 holds T?"}
  s0 -- yes --> r0[return it]
  s0 -- "another type" --> s1{"slot 1 holds T?"}
  s1 -- "empty" --> make["OnceCell::get_or_init(T::default())<br/>through &self"] --> r1[return it]
```

## The borrow that a method call no longer extended

The field accesses were rewritten by a script, about 200 sites. One
line stopped compiling:

```rust
// before: compiles
let compiled = &mut ctx.shared.borrow_mut().opengl.compiled;
// after: E0716, temporary value dropped while borrowed
let compiled = &mut ctx.shared.borrow_mut().ext.get_mut::<State>().compiled;
```

Rust extends a temporary's life to the enclosing block when a `let` takes a
reference to a *place* built from it: `&mut temp.field.field` keeps the
`RefMut` alive as long as `compiled`. A method call in the chain makes the
expression a value, not a place, and the extension stops: the `RefMut` is
dropped at the end of the statement. The compiler caught it; the fix names
the guard (`let mut shared = ctx.shared.borrow_mut();`). The script's other
trap was the reverse: it stripped a leading `&mut` meant for the state
(`&mut shared.gdiplus`, now `get_mut` returns the reference itself) and
also, wrongly, the one in `&mut shared.d3d11.resources`, which takes a
reference to a field of the state. Those four sites were found by listing
every original line with `&mut x.<leaf>.<field>` and checking them by hand.

## No new allocation on the call path

Every call of the core's own DLLs now passes the leaves' places first, so
those loops run tens of thousands of times a second while Firefox draws.
The registered list is a `&'static [&'static dyn Dll]` read through a
`OnceLock`, the loops are `find_map`, and each leaf rejects a foreign call
by comparing its DLL name (Direct3D's check lowers the name in a stack
buffer, #390). A test counts heap allocations while every place is asked
about `KERNEL32!GetTickCount`, `USER32!PeekMessageW` and `gdi32!BitBlt`:
zero. The existing #390/#397 tests of a whole 64-bit call (`x64::heap_calls`)
still pass unchanged.

Why not `inventory` or `linkme`, which collect registrations from a linker
section? The bare-metal kernels are UEFI PE images built with `build-std`
for a custom target; an explicit list in one function (`leaves::register`,
called where a program's `Vm` is made) costs a line per leaf and works on
every target.

## What it bought

`scripts/module-deps.py --crates` now prints every reference from the core
up to a leaf crate. Before and after this step:

| Leaf crate | Before | After |
|---|---:|---:|
| gfx3d (Direct3D 11, DXGI, DComp, OpenGL) | 21 | 0 |
| gdiplus | 9 | 0 |
| dwrite | 23 | 14 (the glyph outlines GDI uses: step 2 moves them down) |
| d3dcompiler | 0 | 0 |
| all leaves | 272 | 233 |

## What it teaches

- A dispatch chain's order is part of its behaviour; a registry keeps it by
  keeping the *places*, not by inventing one global priority.
- `Option<Option<T>>` is the honest type for "not mine / mine but missing".
- A forwarding wrapper of a trait with provided methods must forward all of
  them, or it silently answers with defaults; a test that counts them is
  cheap.
- `&mut a().b` extends `a()`'s temporary; `&mut a().m().b` does not.
