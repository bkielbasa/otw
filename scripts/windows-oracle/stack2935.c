/* stack2935.c: creating and removing HotSpot-style stack guard pages on a
 * thread's stack (#2935).
 *
 * OpenJDK's HotSpot JVM commits guard pages at the bottom of each thread's
 * stack reservation (VirtualAlloc MEM_COMMIT PAGE_READWRITE, then
 * VirtualProtect PAGE_READWRITE | PAGE_GUARD) when the thread starts, and
 * decommits them with VirtualFree(..., MEM_DECOMMIT) as the thread ends.
 *
 * Measures on Windows (x86 and x64):
 *   - FIRST: the first thread's TEB bounds (StackBase, StackLimit,
 *     DeallocationStack) and VirtualQuery, VirtualProtect on reserved stack
 *     pages, VirtualAlloc(MEM_COMMIT) + VirtualProtect(PAGE_GUARD) +
 *     VirtualQuery + VirtualFree(MEM_DECOMMIT) + VirtualQuery + fault on
 *     read + recommit (zeroed);
 *   - WORKER: the same on a CreateThread stack (0x40000 reservation), split
 *     protections and partial decommits, decommitting already-reserved
 *     pages, and decommitting guard pages after stack growth moved
 *     StackLimit;
 *   - COMMITTED: decommitting and recommitting guard pages inside the
 *     already-committed portion [StackLimit, StackBase) of a thread's stack;
 *   - UNALIGNED: page-rounding of unaligned BaseAddress and RegionSize in
 *     VirtualAlloc(MEM_COMMIT), VirtualProtect, VirtualFree(MEM_DECOMMIT),
 *     and NtAllocate/NtProtect/NtFreeVirtualMemory on a stack;
 *   - CROSS_AND_REFUSALS: committing, guarding and decommitting another
 *     live thread's stack, VirtualFree(base, 0, MEM_DECOMMIT) at the stack's
 *     AllocationBase, and the refusals (size != 0 with MEM_RELEASE, interior
 *     address with MEM_RELEASE or size 0, bad FreeType flags, ranges running
 *     past the stack into free or another reservation);
 *   - HIGH64 (x64 only): the same lifecycle and refusals on a stack
 *     reservation above 4 GiB described in the TEB and switched onto.
 *
 *   cl /nologo /W3 /GS- /MT stack2935.c
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#ifdef _WIN64
#define OFF_BASE 0x8
#define OFF_LIMIT 0x10
#define OFF_DEALLOC 0x1478
#define OFF_GUARANTEE 0x1748
#else
#define OFF_BASE 0x4
#define OFF_LIMIT 0x8
#define OFF_DEALLOC 0xE0C
#define OFF_GUARANTEE 0xF78
#endif

#define PAGE 0x1000
#define GUARD_SIZE (4 * PAGE)

static ULONG_PTR *teb_ptr(int off) {
    return (ULONG_PTR *)((BYTE *)NtCurrentTeb() + off);
}

#define T_BASE (*teb_ptr(OFF_BASE))
#define T_LIMIT (*teb_ptr(OFF_LIMIT))
#define T_DEALLOC (*teb_ptr(OFF_DEALLOC))
#define T_GUARANTEE (*(ULONG *)((BYTE *)NtCurrentTeb() + OFF_GUARANTEE))

typedef LONG NTSTATUS;
typedef NTSTATUS(NTAPI *NtAllocFn)(HANDLE, PVOID *, ULONG_PTR, PSIZE_T, ULONG, ULONG);
typedef NTSTATUS(NTAPI *NtProtectFn)(HANDLE, PVOID *, PSIZE_T, ULONG, PULONG);
typedef NTSTATUS(NTAPI *NtFreeFn)(HANDLE, PVOID *, PSIZE_T, ULONG);

static NtAllocFn pNtAllocateVirtualMemory;
static NtProtectFn pNtProtectVirtualMemory;
static NtFreeFn pNtFreeVirtualMemory;

static const char *rel_to(char *buf, const char *name, ULONG_PTR val, ULONG_PTR origin) {
    if (val == 0) {
        strcpy(buf, "0");
    } else if (val == origin) {
        strcpy(buf, name);
    } else if (val > origin && val - origin <= 0x400000) {
        sprintf(buf, "%s+0x%llx", name, (unsigned long long)(val - origin));
    } else if (val < origin && origin - val <= 0x400000) {
        sprintf(buf, "%s-0x%llx", name, (unsigned long long)(origin - val));
    } else {
        strcpy(buf, "other");
    }
    return buf;
}

static const char *rel(char *buf, ULONG_PTR val, ULONG_PTR dealloc) {
    return rel_to(buf, "dealloc", val, dealloc);
}

static const char *state_name(DWORD s) {
    return s == MEM_COMMIT ? "commit" : s == MEM_RESERVE ? "reserve" : s == MEM_FREE ? "free" : "?";
}

static const char *type_name(DWORD t) {
    return t == MEM_PRIVATE ? "private" : t == MEM_MAPPED ? "mapped" : t == MEM_IMAGE ? "image" : t == 0 ? "0" : "?";
}

static void fill_pages(BYTE *p, SIZE_T bytes, BYTE seed) {
    SIZE_T i;
    for (i = 0; i < bytes; i++)
        p[i] = (BYTE)(seed + (i / PAGE) + (i % 251));
}

static const char *check_page(const BYTE *p, BYTE seed, SIZE_T idx) {
    int same = 1, zero = 1;
    SIZE_T i;
    __try {
        for (i = 0; i < PAGE; i++) {
            BYTE want = (BYTE)(seed + idx + (i % 251));
            if (p[i] != want) same = 0;
            if (p[i] != 0) zero = 0;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return "fault";
    }
    return same ? "same" : zero ? "zero" : "other";
}

static void print_pages(const char *sec, const char *what, const BYTE *p, SIZE_T count, BYTE seed) {
    SIZE_T i;
    printf("%s %s: pages", sec, what);
    for (i = 0; i < count; i++)
        printf(" %s", check_page(p + i * PAGE, seed, i));
    printf("\n");
}

static DWORD read_byte(ULONG_PTR addr) {
    DWORD code = 0;
    __try {
        volatile BYTE v = *(volatile BYTE *)addr;
        (void)v;
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
    }
    return code;
}

/* Walk VirtualQuery across [from, window_end) relative to `origin` (`name`).
 * If `clip_end` is non-zero, any region whose end exceeds `window_end` is
 * printed with end `>window_end` so OS-dependent StackLimit offsets above
 * the window do not change the line. */
static void walk_window(
    const char *sec,
    const char *what,
    const char *name,
    ULONG_PTR origin,
    ULONG_PTR dealloc,
    ULONG_PTR from,
    ULONG_PTR window_end,
    int clip_end
) {
    MEMORY_BASIC_INFORMATION mbi;
    ULONG_PTR p = from;
    char b0[48], b1[48], ba[48], bw[48];
    printf("%s %s:\n", sec, what);
    while (p < window_end && VirtualQuery((LPCVOID)p, &mbi, sizeof mbi)) {
        ULONG_PTR rbase = (ULONG_PTR)mbi.BaseAddress;
        ULONG_PTR rend = rbase + mbi.RegionSize;
        rel_to(b0, name, rbase, origin);
        if (clip_end && rend > window_end) {
            sprintf(b1, ">%s", rel_to(bw, name, window_end, origin));
        } else {
            rel_to(b1, name, rend, origin);
        }
        rel(ba, (ULONG_PTR)mbi.AllocationBase, dealloc);
        printf(
            "  [%s, %s) %s protect=0x%lx alloc=%s allocprotect=0x%lx type=%s\n",
            b0,
            b1,
            state_name(mbi.State),
            (unsigned long)mbi.Protect,
            ba,
            (unsigned long)mbi.AllocationProtect,
            type_name(mbi.Type)
        );
        if (rend <= p) break;
        p = rend;
    }
}

static void hotspot_cycle(const char *sec, ULONG_PTR dealloc) {
    DWORD old = 0xdead, err;
    BOOL ok;
    PVOID got;
    char b[48];

    walk_window(sec, "initial", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, 1);

    /* VirtualProtect on uncommitted (MEM_RESERVE) stack pages fails. */
    SetLastError(0);
    ok = VirtualProtect((LPVOID)dealloc, GUARD_SIZE, PAGE_READWRITE | PAGE_GUARD, &old);
    err = ok ? 0 : GetLastError();
    printf("%s protect-reserved: ok=%d err=%lu\n", sec, ok ? 1 : 0, (unsigned long)err);

    /* HotSpot os::pd_commit_memory + os::guard_memory. */
    SetLastError(0);
    got = VirtualAlloc((LPVOID)dealloc, GUARD_SIZE, MEM_COMMIT, PAGE_READWRITE);
    err = got ? 0 : GetLastError();
    printf("%s commit: ret=%s err=%lu\n", sec, rel(b, (ULONG_PTR)got, dealloc), (unsigned long)err);
    walk_window(sec, "after-commit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, 1);

    fill_pages((BYTE *)dealloc, GUARD_SIZE, 0x31);
    print_pages(sec, "written", (const BYTE *)dealloc, 4, 0x31);

    old = 0xdead;
    SetLastError(0);
    ok = VirtualProtect((LPVOID)dealloc, GUARD_SIZE, PAGE_READWRITE | PAGE_GUARD, &old);
    err = ok ? 0 : GetLastError();
    printf("%s guard: ok=%d old=0x%lx err=%lu\n", sec, ok ? 1 : 0, (unsigned long)old, (unsigned long)err);
    walk_window(sec, "after-guard", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, 1);

    /* HotSpot os::remove_stack_guard_pages -> os::pd_uncommit_memory. */
    SetLastError(0);
    ok = VirtualFree((LPVOID)dealloc, GUARD_SIZE, MEM_DECOMMIT);
    err = ok ? 0 : GetLastError();
    printf("%s decommit: ok=%d err=%lu\n", sec, ok ? 1 : 0, (unsigned long)err);
    walk_window(sec, "after-decommit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, 1);

    /* Decommitted pages fault with STATUS_ACCESS_VIOLATION (not guard violation),
     * and VirtualProtect refuses them as reserved again. */
    printf("%s read-decommitted: exc=0x%08lx\n", sec, (unsigned long)read_byte(dealloc + 0x10));
    SetLastError(0);
    ok = VirtualProtect((LPVOID)dealloc, GUARD_SIZE, PAGE_READWRITE, &old);
    err = ok ? 0 : GetLastError();
    printf("%s protect-decommitted: ok=%d err=%lu\n", sec, ok ? 1 : 0, (unsigned long)err);

    /* Recommit: succeeds and reads as zeros. */
    SetLastError(0);
    got = VirtualAlloc((LPVOID)dealloc, GUARD_SIZE, MEM_COMMIT, PAGE_READWRITE);
    err = got ? 0 : GetLastError();
    printf("%s recommit: ret=%s err=%lu\n", sec, rel(b, (ULONG_PTR)got, dealloc), (unsigned long)err);
    print_pages(sec, "after-recommit", (const BYTE *)dealloc, 4, 0x31);

    SetLastError(0);
    ok = VirtualFree((LPVOID)dealloc, GUARD_SIZE, MEM_DECOMMIT);
    printf("%s decommit-again: ok=%d err=%lu\n", sec, ok ? 1 : 0, (unsigned long)(ok ? 0 : GetLastError()));
}

static void test_first_thread(void) {
    ULONG_PTR base = T_BASE, limit = T_LIMIT, dealloc = T_DEALLOC;
    MEMORY_BASIC_INFORMATION mbi;
    VirtualQuery(&mbi, &mbi, sizeof mbi);
    printf(
        "FIRST invariants: dealloc_lt_limit=%d limit_lt_base=%d dealloc_64k=%d base_page=%d sp_alloc_eq_dealloc=%d sp_type=%s\n",
        dealloc < limit ? 1 : 0,
        limit < base ? 1 : 0,
        (dealloc & 0xFFFF) == 0 ? 1 : 0,
        (base & 0xFFF) == 0 ? 1 : 0,
        (ULONG_PTR)mbi.AllocationBase == dealloc ? 1 : 0,
        type_name(mbi.Type)
    );
    hotspot_cycle("FIRST", dealloc);
}

static DWORD WINAPI worker_proc(LPVOID unused) {
    ULONG_PTR base = T_BASE, limit = T_LIMIT, dealloc = T_DEALLOC;
    DWORD old = 0, err;
    BOOL ok;
    char b0[48], b1[48];
    (void)unused;

    printf(
        "WORKER bounds: size=0x%llx dealloc_lt_limit=%d limit_lt_base=%d\n",
        (unsigned long long)(base - dealloc),
        dealloc < limit ? 1 : 0,
        limit < base ? 1 : 0
    );
    hotspot_cycle("WORKER", dealloc);

    /* Split protections and partial decommit inside [dealloc, dealloc+0x4000). */
    VirtualAlloc((LPVOID)dealloc, GUARD_SIZE, MEM_COMMIT, PAGE_READWRITE | PAGE_GUARD);
    old = 0;
    ok = VirtualProtect((LPVOID)(dealloc + PAGE), 2 * PAGE, PAGE_READONLY, &old);
    printf("WORKER split-protect: ok=%d old=0x%lx\n", ok ? 1 : 0, (unsigned long)old);
    walk_window("WORKER", "after-split-protect", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x5000, 1);

    ok = VirtualFree((LPVOID)(dealloc + PAGE), 2 * PAGE, MEM_DECOMMIT);
    printf("WORKER partial-decommit: ok=%d\n", ok ? 1 : 0);
    walk_window("WORKER", "after-partial-decommit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x5000, 1);

    /* Decommitting a range mixing committed guard pages and already-reserved pages. */
    SetLastError(0);
    ok = VirtualFree((LPVOID)dealloc, 0x6000, MEM_DECOMMIT);
    err = ok ? 0 : GetLastError();
    printf("WORKER mixed-decommit: ok=%d err=%lu\n", ok ? 1 : 0, (unsigned long)err);
    walk_window("WORKER", "after-mixed-decommit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x8000, 1);

    /* Decommitting already-reserved pages alone succeeds. */
    SetLastError(0);
    ok = VirtualFree((LPVOID)dealloc, GUARD_SIZE, MEM_DECOMMIT);
    err = ok ? 0 : GetLastError();
    printf("WORKER reserved-decommit: ok=%d err=%lu\n", ok ? 1 : 0, (unsigned long)err);

    /* Touching a guard page at dealloc+0x7000 moves StackLimit down there;
     * decommitting [dealloc+0x4000, dealloc+0x8000) afterwards while SP is
     * high near base. */
    VirtualAlloc((LPVOID)(dealloc + 0x4000), 0x4000, MEM_COMMIT, PAGE_READWRITE | PAGE_GUARD);
    printf("WORKER touch-guard: exc=0x%08lx limit=%s\n", (unsigned long)read_byte(dealloc + 0x7008), rel(b0, T_LIMIT, dealloc));
    SetLastError(0);
    ok = VirtualFree((LPVOID)(dealloc + 0x1000), 0x7000, MEM_DECOMMIT);
    err = ok ? 0 : GetLastError();
    printf(
        "WORKER decommit-after-growth: ok=%d err=%lu limit=%s dealloc=%s\n",
        ok ? 1 : 0,
        (unsigned long)err,
        rel(b0, T_LIMIT, dealloc),
        rel(b1, T_DEALLOC, dealloc)
    );
    walk_window("WORKER", "after-growth-decommit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x9000, 1);
    return 0;
}

static DWORD WINAPI committed_proc(LPVOID unused) {
    ULONG_PTR base = T_BASE, limit = T_LIMIT, dealloc = T_DEALLOC;
    ULONG_PTR slice = limit + 2 * PAGE;
    DWORD old = 0, err;
    BOOL ok;
    PVOID got;
    char b[48];
    (void)unused;

    printf("COMMITTED span: committed=0x%llx\n", (unsigned long long)(base - limit));
    walk_window("COMMITTED", "initial", "limit", limit, dealloc, limit, limit + 0x8000, 1);

    fill_pages((BYTE *)slice, GUARD_SIZE, 0x55);
    print_pages("COMMITTED", "written", (const BYTE *)slice, 4, 0x55);

    ok = VirtualProtect((LPVOID)slice, GUARD_SIZE, PAGE_READWRITE | PAGE_GUARD, &old);
    printf("COMMITTED guard: ok=%d old=0x%lx\n", ok ? 1 : 0, (unsigned long)old);
    walk_window("COMMITTED", "after-guard", "limit", limit, dealloc, limit, limit + 0x8000, 1);

    SetLastError(0);
    ok = VirtualFree((LPVOID)slice, GUARD_SIZE, MEM_DECOMMIT);
    err = ok ? 0 : GetLastError();
    printf("COMMITTED decommit: ok=%d err=%lu limit_unchanged=%d\n", ok ? 1 : 0, (unsigned long)err, T_LIMIT == limit ? 1 : 0);
    walk_window("COMMITTED", "after-decommit", "limit", limit, dealloc, limit, limit + 0x8000, 1);
    printf("COMMITTED read-decommitted: exc=0x%08lx\n", (unsigned long)read_byte(slice + 0x20));

    got = VirtualAlloc((LPVOID)slice, GUARD_SIZE, MEM_COMMIT, PAGE_READWRITE);
    printf("COMMITTED recommit: ret=%s\n", rel_to(b, "limit", (ULONG_PTR)got, limit));
    print_pages("COMMITTED", "after-recommit", (const BYTE *)slice, 4, 0x55);
    walk_window("COMMITTED", "after-recommit-walk", "limit", limit, dealloc, limit, limit + 0x8000, 1);
    return 0;
}

static DWORD WINAPI unaligned_proc(LPVOID unused) {
    ULONG_PTR dealloc = T_DEALLOC;
    DWORD old = 0;
    ULONG uold = 0;
    BOOL ok;
    PVOID got, base_io;
    SIZE_T size_io;
    NTSTATUS st;
    char b0[48];
    (void)unused;

    /* Unaligned [dealloc+0x800, dealloc+0x1800) spans two pages [0, 0x2000). */
    got = VirtualAlloc((LPVOID)(dealloc + 0x800), 0x1000, MEM_COMMIT, PAGE_READWRITE);
    printf("UNALIGNED commit: ret=%s\n", rel(b0, (ULONG_PTR)got, dealloc));
    walk_window("UNALIGNED", "after-commit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, 1);

    ok = VirtualProtect((LPVOID)(dealloc + 0x800), 0x1000, PAGE_READONLY, &old);
    printf("UNALIGNED protect: ok=%d old=0x%lx\n", ok ? 1 : 0, (unsigned long)old);
    walk_window("UNALIGNED", "after-protect", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, 1);

    ok = VirtualFree((LPVOID)(dealloc + 0x800), 0x1000, MEM_DECOMMIT);
    printf("UNALIGNED decommit: ok=%d\n", ok ? 1 : 0);
    walk_window("UNALIGNED", "after-decommit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, 1);

    /* NTDLL forms: out BaseAddress and RegionSize rounding. */
    base_io = (PVOID)(dealloc + 0x800);
    size_io = 0x1000;
    st = pNtAllocateVirtualMemory(GetCurrentProcess(), &base_io, 0, &size_io, MEM_COMMIT, PAGE_READWRITE);
    printf("NT alloc: status=0x%08lx base=%s size=0x%llx\n", (unsigned long)st, rel(b0, (ULONG_PTR)base_io, dealloc), (unsigned long long)size_io);

    base_io = (PVOID)(dealloc + 0x800);
    size_io = 0x1000;
    uold = 0;
    st = pNtProtectVirtualMemory(GetCurrentProcess(), &base_io, &size_io, PAGE_READWRITE | PAGE_GUARD, &uold);
    printf("NT protect: status=0x%08lx base=%s size=0x%llx old=0x%lx\n", (unsigned long)st, rel(b0, (ULONG_PTR)base_io, dealloc), (unsigned long long)size_io, (unsigned long)uold);

    base_io = (PVOID)(dealloc + 0x800);
    size_io = 0x1000;
    st = pNtFreeVirtualMemory(GetCurrentProcess(), &base_io, &size_io, MEM_DECOMMIT);
    printf("NT decommit: status=0x%08lx base=%s size=0x%llx\n", (unsigned long)st, rel(b0, (ULONG_PTR)base_io, dealloc), (unsigned long long)size_io);
    walk_window("NT", "after-decommit", "dealloc", dealloc, dealloc, dealloc, dealloc + 0x4000, 1);
    return 0;
}

struct parked_info {
    HANDLE ready;
    HANDLE stop;
    ULONG_PTR dealloc;
    ULONG_PTR limit;
    ULONG_PTR base;
};

static DWORD WINAPI parked_proc(LPVOID arg) {
    struct parked_info *info = (struct parked_info *)arg;
    info->dealloc = T_DEALLOC;
    info->limit = T_LIMIT;
    info->base = T_BASE;
    SetEvent(info->ready);
    WaitForSingleObject(info->stop, INFINITE);
    return 0;
}

static void try_free(const char *sec, const char *label, ULONG_PTR addr, SIZE_T size, DWORD kind) {
    BOOL ok;
    DWORD err;
    PVOID base_io = (PVOID)addr;
    SIZE_T size_io = size;
    NTSTATUS st;

    SetLastError(0xdead);
    ok = VirtualFree((LPVOID)addr, size, kind);
    err = ok ? 0 : GetLastError();
    st = pNtFreeVirtualMemory(GetCurrentProcess(), &base_io, &size_io, kind);
    printf("%s %s: vf_ok=%d vf_err=%lu nt=0x%08lx\n", sec, label, ok ? 1 : 0, (unsigned long)err, (unsigned long)st);
}

static void test_cross_and_refusals(void) {
    struct parked_info info;
    HANDLE th;
    BYTE *span, *r1, *r2;
    ULONG_PTR saved_base, saved_limit, saved_dealloc;
    BOOL ok;
    DWORD err;

    ZeroMemory(&info, sizeof info);
    info.ready = CreateEventA(NULL, TRUE, FALSE, NULL);
    info.stop = CreateEventA(NULL, TRUE, FALSE, NULL);
    th = CreateThread(NULL, 0x40000, parked_proc, &info, STACK_SIZE_PARAM_IS_A_RESERVATION, NULL);
    WaitForSingleObject(info.ready, INFINITE);

    /* Main thread operates on the parked worker's stack. */
    hotspot_cycle("CROSS", info.dealloc);

    /* Refusals on a live thread's stack. */
    try_free("REFUSE", "decommit-size0-interior", info.dealloc + PAGE, 0, MEM_DECOMMIT);
    try_free("REFUSE", "release-size0-interior", info.dealloc + PAGE, 0, MEM_RELEASE);
    try_free("REFUSE", "release-sized-base", info.dealloc, GUARD_SIZE, MEM_RELEASE);
    try_free("REFUSE", "release-sized-interior", info.dealloc + PAGE, PAGE, MEM_RELEASE);
    try_free("REFUSE", "both-flags", info.dealloc, PAGE, MEM_DECOMMIT | MEM_RELEASE);
    try_free("REFUSE", "zero-flags", info.dealloc, PAGE, 0);
    try_free("REFUSE", "zero-flags-size0", info.dealloc, 0, 0);
    try_free("REFUSE", "null-decommit", 0, PAGE, MEM_DECOMMIT);
    try_free("REFUSE", "null-release", 0, 0, MEM_RELEASE);

    SetEvent(info.stop);
    WaitForSingleObject(th, INFINITE);
    CloseHandle(th);
    CloseHandle(info.ready);
    CloseHandle(info.stop);

    /* Controlled layout for boundary crossings and size-0 MEM_DECOMMIT at base:
     * reserve 0x40000, release it, then place [r1, r1+0x10000) and
     * [r1+0x20000, r1+0x30000) leaving [r1+0x10000, r1+0x20000) free, and
     * [r1+0x30000, r1+0x40000) adjacent to r2. */
    span = (BYTE *)VirtualAlloc(NULL, 0x40000, MEM_RESERVE, PAGE_READWRITE);
    VirtualFree(span, 0, MEM_RELEASE);
    r1 = (BYTE *)VirtualAlloc(span, 0x10000, MEM_RESERVE, PAGE_READWRITE);
    r2 = (BYTE *)VirtualAlloc(span + 0x20000, 0x10000, MEM_RESERVE, PAGE_READWRITE);
    VirtualAlloc(span + 0x30000, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);

    VirtualAlloc(r1, 0x4000, MEM_COMMIT, PAGE_READWRITE);
    VirtualAlloc(r1 + 0xC000, 0x4000, MEM_COMMIT, PAGE_READWRITE);
    VirtualAlloc(r2, 0x10000, MEM_COMMIT, PAGE_READWRITE);

    saved_base = T_BASE;
    saved_limit = T_LIMIT;
    saved_dealloc = T_DEALLOC;
    T_DEALLOC = (ULONG_PTR)r1;
    T_LIMIT = (ULONG_PTR)(r1 + 0xC000);
    T_BASE = (ULONG_PTR)(r1 + 0x10000);

    /* Past end into MEM_FREE, and past end into an adjacent reservation. */
    try_free("REFUSE", "decommit-into-free", (ULONG_PTR)(r1 + 0xF000), 0x2000, MEM_DECOMMIT);
    try_free("REFUSE", "decommit-across-two", (ULONG_PTR)(r2 + 0xF000), 0x2000, MEM_DECOMMIT);

    /* VirtualFree(base, 0, MEM_DECOMMIT) at AllocationBase decommits the whole stack reservation. */
    SetLastError(0);
    ok = VirtualFree(r1, 0, MEM_DECOMMIT);
    err = ok ? 0 : GetLastError();
    printf("WHOLE decommit-size0-at-base: ok=%d err=%lu\n", ok ? 1 : 0, (unsigned long)err);
    walk_window("WHOLE", "after-size0-decommit", "dealloc", (ULONG_PTR)r1, (ULONG_PTR)r1, (ULONG_PTR)r1, (ULONG_PTR)(r1 + 0x10000), 0);

    T_BASE = saved_base;
    T_LIMIT = saved_limit;
    T_DEALLOC = saved_dealloc;

    VirtualFree(r1, 0, MEM_RELEASE);
    VirtualFree(r2, 0, MEM_RELEASE);
    VirtualFree(span + 0x30000, 0, MEM_RELEASE);
}

#ifdef _WIN64
typedef void (*call_on_fn)(ULONG_PTR sp, void (*body)(void *), void *arg);

static void on_high_stack(void *arg) {
    ULONG_PTR dealloc = (ULONG_PTR)arg;
    hotspot_cycle("HIGH64", dealloc);
    try_free("HIGH64_REFUSE", "decommit-size0-interior", dealloc + PAGE, 0, MEM_DECOMMIT);
    try_free("HIGH64_REFUSE", "release-size0-interior", dealloc + PAGE, 0, MEM_RELEASE);
    try_free("HIGH64_REFUSE", "release-sized-base", dealloc, GUARD_SIZE, MEM_RELEASE);
    try_free("HIGH64_REFUSE", "both-flags", dealloc, PAGE, MEM_DECOMMIT | MEM_RELEASE);
    try_free("HIGH64_REFUSE", "zero-flags", dealloc, PAGE, 0);
}

static void test_high64(void) {
    /* push rbp; mov rbp, rsp; mov rsp, rcx; sub rsp, 0x20; mov rcx, r8;
     * call rdx; mov rsp, rbp; pop rbp; ret */
    static const BYTE thunk_bytes[] = {
        0x55, 0x48, 0x89, 0xE5, 0x48, 0x89, 0xCC, 0x48, 0x83, 0xEC, 0x20,
        0x4C, 0x89, 0xC1, 0xFF, 0xD2, 0x48, 0x89, 0xEC, 0x5D, 0xC3
    };
    BYTE *code = (BYTE *)VirtualAlloc(NULL, PAGE, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE);
    ULONG_PTR at = 0x600000000ULL;
    BYTE *high = (BYTE *)VirtualAlloc((LPVOID)at, 0x100000, MEM_RESERVE, PAGE_READWRITE);
    ULONG_PTR saved_base = T_BASE, saved_limit = T_LIMIT, saved_dealloc = T_DEALLOC;
    call_on_fn call_on;

    if (!high || !code) {
        printf("HIGH64 reserve failed\n");
        return;
    }
    memcpy(code, thunk_bytes, sizeof thunk_bytes);
    FlushInstructionCache(GetCurrentProcess(), code, sizeof thunk_bytes);
    call_on = (call_on_fn)code;

    VirtualAlloc(high + 0xF0000, 0x10000, MEM_COMMIT, PAGE_READWRITE);
    VirtualAlloc(high + 0xED000, 0x3000, MEM_COMMIT, PAGE_READWRITE | PAGE_GUARD);
    T_DEALLOC = (ULONG_PTR)high;
    T_LIMIT = (ULONG_PTR)(high + 0xF0000);
    T_BASE = (ULONG_PTR)(high + 0x100000);

    call_on((ULONG_PTR)(high + 0x100000 - 0x40), on_high_stack, (void *)high);

    T_BASE = saved_base;
    T_LIMIT = saved_limit;
    T_DEALLOC = saved_dealloc;

    VirtualFree(high, 0, MEM_RELEASE);
    VirtualFree(code, 0, MEM_RELEASE);
}
#endif

static void run_thread(LPTHREAD_START_ROUTINE proc, SIZE_T size, DWORD flags) {
    HANDLE th = CreateThread(NULL, size, proc, NULL, flags, NULL);
    WaitForSingleObject(th, INFINITE);
    CloseHandle(th);
}

int main(int argc, char **argv) {
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    pNtAllocateVirtualMemory = (NtAllocFn)GetProcAddress(ntdll, "NtAllocateVirtualMemory");
    pNtProtectVirtualMemory = (NtProtectFn)GetProcAddress(ntdll, "NtProtectVirtualMemory");
    pNtFreeVirtualMemory = (NtFreeFn)GetProcAddress(ntdll, "NtFreeVirtualMemory");

    if (argc > 1 && strcmp(argv[1], "high") == 0) {
#ifdef _WIN64
        test_high64();
#endif
        return 0;
    }

    test_first_thread();
    run_thread(worker_proc, 0x40000, STACK_SIZE_PARAM_IS_A_RESERVATION);
    run_thread(committed_proc, 0x20000, 0);
    run_thread(unaligned_proc, 0x40000, STACK_SIZE_PARAM_IS_A_RESERVATION);
    test_cross_and_refusals();
    printf("done\n");
    return 0;
}
