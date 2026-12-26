/* What VirtualAlloc's MEM_RESET and MEM_RESET_UNDO answer (#2340), and
 * what a commit, a reset, a discard and a decommit do to the commit
 * charge and to the working set (#2341).
 *
 * Prints `SECTION CASE: ...` lines; no addresses (offsets from the
 * block's base), no sizes of the machine. Per page of a block: `same`
 * (the pattern written), `zero`, `other`, `fault` (a read is an access
 * violation); `in`/`out` of the working set (QueryWorkingSetEx's Valid).
 *
 *   cl /nologo /W3 /MT reset2340.c
 *   reset2340.exe > reset2340.txt
 */
#include <windows.h>
#include <psapi.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "psapi.lib")

#ifndef MEM_RESET_UNDO
#define MEM_RESET_UNDO 0x1000000
#endif

#define PAGE 0x1000
#define PAGES 4
#define SIZE (PAGES * PAGE)

typedef DWORD(WINAPI *RangeFn)(PVOID, SIZE_T);
typedef DWORD(WINAPI *OfferFn)(PVOID, SIZE_T, int);
static RangeFn discard_fn, reclaim_fn;
static OfferFn offer_fn;

static void fill(BYTE *p, SIZE_T n, BYTE seed) {
    SIZE_T i;
    for (i = 0; i < n; i++) p[i] = (BYTE)(seed + i / PAGE + (i % PAGE) % 251);
}

/* One page: same, zero, other or fault. */
static const char *page_kind(BYTE *p, BYTE seed, SIZE_T index) {
    int same = 1, zero = 1;
    SIZE_T i;
    __try {
        for (i = 0; i < PAGE; i++) {
            BYTE want = (BYTE)(seed + index + i % 251);
            if (p[i] != want) same = 0;
            if (p[i] != 0) zero = 0;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return "fault";
    }
    return same ? "same" : zero ? "zero" : "other";
}

static void contents(const char *section, const char *what, BYTE *p, BYTE seed) {
    SIZE_T i;
    printf("%s %s: pages", section, what);
    for (i = 0; i < PAGES; i++) printf(" %s", page_kind(p + i * PAGE, seed, i));
    printf("\n");
}

static void resident(const char *section, const char *what, BYTE *p) {
    PSAPI_WORKING_SET_EX_INFORMATION info[PAGES];
    SIZE_T i;
    for (i = 0; i < PAGES; i++) info[i].VirtualAddress = p + i * PAGE;
    if (!QueryWorkingSetEx(GetCurrentProcess(), info, sizeof info)) {
        printf("%s %s: working set unknown err %lu\n", section, what, GetLastError());
        return;
    }
    printf("%s %s: working set", section, what);
    for (i = 0; i < PAGES; i++) printf(" %s", info[i].VirtualAttributes.Valid ? "in" : "out");
    printf("\n");
}

static void query(const char *section, const char *what, BYTE *p) {
    MEMORY_BASIC_INFORMATION mbi;
    if (!VirtualQuery(p, &mbi, sizeof mbi)) {
        printf("%s %s: query failed err %lu\n", section, what, GetLastError());
        return;
    }
    printf("%s %s: query size %#Ix state %#lx protect %#lx type %#lx\n", section, what, mbi.RegionSize, mbi.State, mbi.Protect, mbi.Type);
}

/* The working set emptied: every page of it out. */
static void trim(void) {
    SetProcessWorkingSetSize(GetCurrentProcess(), (SIZE_T)-1, (SIZE_T)-1);
}

/* VirtualAlloc(at, size, kind, protect): where, from `base`. */
static void *valloc(const char *section, const char *what, BYTE *base, BYTE *at, SIZE_T size, DWORD kind, DWORD protect) {
    void *r;
    SetLastError(0);
    r = VirtualAlloc(at, size, kind, protect);
    if (r == NULL)
        printf("%s %s: ret NULL err %lu\n", section, what, GetLastError());
    else if (base != NULL && (BYTE *)r >= base && (BYTE *)r < base + 0x100000)
        printf("%s %s: ret base+%#Ix err %lu\n", section, what, (SIZE_T)((BYTE *)r - base), GetLastError());
    else if (r == at)
        printf("%s %s: ret the address err %lu\n", section, what, GetLastError());
    else
        printf("%s %s: ret elsewhere err %lu\n", section, what, GetLastError());
    return r;
}

static void *reset(const char *section, const char *what, BYTE *base, BYTE *at, SIZE_T size) {
    return valloc(section, what, base, at, size, MEM_RESET, PAGE_READWRITE);
}

static void *undo(const char *section, const char *what, BYTE *base, BYTE *at, SIZE_T size) {
    return valloc(section, what, base, at, size, MEM_RESET_UNDO, PAGE_READWRITE);
}

static BYTE *block(DWORD kind, DWORD protect) {
    BYTE *p = (BYTE *)VirtualAlloc(NULL, SIZE, kind, protect);
    if (p == NULL) {
        printf("no block err %lu\n", GetLastError());
        ExitProcess(2);
    }
    return p;
}

/* A committed read-write block with the pattern `seed`. */
static BYTE *filled(BYTE seed) {
    BYTE *p = block(MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    fill(p, SIZE, seed);
    return p;
}

/* ---- what the calls take and return ---- */
static void section_args(void) {
    const char *s = "ARGS";
    BYTE *p = filled(1);
    DWORD old;
    static const DWORD protects[] = {0, PAGE_NOACCESS, PAGE_READONLY, PAGE_READWRITE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE | PAGE_GUARD, 0x12345};
    static const char *protect_names[] = {"protect 0", "protect noaccess", "protect readonly", "protect readwrite", "protect execute-readwrite", "protect readwrite guard", "protect 0x12345"};
    int i;

    reset(s, "reset committed", p, p, SIZE);
    query(s, "reset committed", p);
    contents(s, "reset committed", p, 1);
    resident(s, "reset committed", p);
    undo(s, "undo committed", p, p, SIZE);
    contents(s, "undo committed", p, 1);
    for (i = 0; i < 7; i++) {
        valloc(s, protect_names[i], p, p, SIZE, MEM_RESET, protects[i]);
        query(s, protect_names[i], p);
    }
    for (i = 0; i < 7; i++) {
        char name[64];
        sprintf(name, "undo %s", protect_names[i]);
        VirtualAlloc(p, SIZE, MEM_RESET, PAGE_READWRITE);
        valloc(s, name, p, p, SIZE, MEM_RESET_UNDO, protects[i]);
    }
    reset(s, "reset one page", p, p + PAGE, PAGE);
    reset(s, "reset unaligned address", p, p + 0x800, PAGE);
    reset(s, "reset inside a page", p, p + 0x10, 0x10);
    reset(s, "reset unaligned size", p, p, 100);
    reset(s, "reset a page and a half", p, p + PAGE, PAGE + 0x800);
    reset(s, "reset size 0", p, p, 0);
    reset(s, "reset null", p, NULL, SIZE);
    reset(s, "reset past the block", p, p, SIZE + PAGE);
    reset(s, "reset past the allocation", p, p, 0x10000 + PAGE);
    undo(s, "undo size 0", p, p, 0);
    undo(s, "undo null", p, NULL, SIZE);
    undo(s, "undo unaligned address", p, p + 0x800, PAGE);
    undo(s, "undo past the allocation", p, p, 0x10000 + PAGE);
    valloc(s, "reset with commit", p, p, SIZE, MEM_RESET | MEM_COMMIT, PAGE_READWRITE);
    valloc(s, "reset with reserve", p, p, SIZE, MEM_RESET | MEM_RESERVE, PAGE_READWRITE);
    valloc(s, "reset with undo", p, p, SIZE, MEM_RESET | MEM_RESET_UNDO, PAGE_READWRITE);
    valloc(s, "reset with top down", p, p, SIZE, MEM_RESET | MEM_TOP_DOWN, PAGE_READWRITE);
    valloc(s, "reset with write watch", p, p, SIZE, MEM_RESET | MEM_WRITE_WATCH, PAGE_READWRITE);
    valloc(s, "reset with large pages", p, p, SIZE, MEM_RESET | MEM_LARGE_PAGES, PAGE_READWRITE);
    valloc(s, "undo with commit", p, p, SIZE, MEM_RESET_UNDO | MEM_COMMIT, PAGE_READWRITE);
    valloc(s, "undo with reserve", p, p, SIZE, MEM_RESET_UNDO | MEM_RESERVE, PAGE_READWRITE);
    valloc(s, "undo with top down", p, p, SIZE, MEM_RESET_UNDO | MEM_TOP_DOWN, PAGE_READWRITE);
    contents(s, "after all", p, 1);
    query(s, "after all", p);

    /* Pages of other protections. */
    VirtualProtect(p, SIZE, PAGE_READONLY, &old);
    reset(s, "reset readonly pages", p, p, SIZE);
    undo(s, "undo readonly pages", p, p, SIZE);
    query(s, "readonly pages", p);
    VirtualProtect(p, SIZE, PAGE_NOACCESS, &old);
    reset(s, "reset noaccess pages", p, p, SIZE);
    undo(s, "undo noaccess pages", p, p, SIZE);
    VirtualProtect(p, SIZE, PAGE_EXECUTE_READWRITE, &old);
    reset(s, "reset execute-readwrite pages", p, p, SIZE);
    undo(s, "undo execute-readwrite pages", p, p, SIZE);
    VirtualProtect(p, SIZE, PAGE_READWRITE | PAGE_GUARD, &old);
    reset(s, "reset guard pages", p, p, SIZE);
    query(s, "guard pages after reset", p);
    undo(s, "undo guard pages", p, p, SIZE);
    VirtualProtect(p, SIZE, PAGE_READWRITE, &old);
    VirtualProtect(p + PAGE, PAGE, PAGE_READONLY, &old);
    reset(s, "reset pages of two protections", p, p, SIZE);
    undo(s, "undo pages of two protections", p, p, SIZE);
    VirtualFree(p, 0, MEM_RELEASE);
}

/* ---- memory that is not committed private pages ---- */
static void section_kinds(void) {
    const char *s = "KIND";
    BYTE *p;
    HANDLE map, file, heap;
    char path[MAX_PATH], name[MAX_PATH];
    static int in_image = 7;
    int on_stack = 0;

    p = block(MEM_RESERVE, PAGE_READWRITE);
    reset(s, "reset reserved", p, p, SIZE);
    undo(s, "undo reserved", p, p, SIZE);
    VirtualAlloc(p, PAGE, MEM_COMMIT, PAGE_READWRITE);
    reset(s, "reset committed then reserved", p, p, 2 * PAGE);
    undo(s, "undo committed then reserved", p, p, 2 * PAGE);
    reset(s, "reset the committed page of them", p, p, PAGE);
    query(s, "reserved after reset", p + PAGE);
    VirtualFree(p, PAGE, MEM_DECOMMIT);
    reset(s, "reset decommitted", p, p, PAGE);
    undo(s, "undo decommitted", p, p, PAGE);
    query(s, "decommitted after reset", p);
    VirtualFree(p, 0, MEM_RELEASE);
    reset(s, "reset freed", p, p, SIZE);
    undo(s, "undo freed", p, p, SIZE);
    query(s, "freed after reset", p);

    /* Two allocations side by side, if the second lands after the first. */
    p = (BYTE *)VirtualAlloc(NULL, 0x20000, MEM_RESERVE, PAGE_READWRITE);
    if (p != NULL) {
        VirtualFree(p, 0, MEM_RELEASE);
        if (VirtualAlloc(p, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) == p && VirtualAlloc(p + 0x10000, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) == p + 0x10000) {
            reset(s, "reset across two allocations", p, p + 0x10000 - PAGE, 2 * PAGE);
            undo(s, "undo across two allocations", p, p + 0x10000 - PAGE, 2 * PAGE);
            VirtualFree(p + 0x10000, 0, MEM_RELEASE);
        } else {
            printf("%s two allocations: not side by side\n", s);
        }
        VirtualFree(p, 0, MEM_RELEASE);
    }

    map = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, SIZE, NULL);
    p = (BYTE *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, SIZE);
    if (p != NULL) {
        fill(p, SIZE, 2);
        reset(s, "reset a view of the paging file", p, p, SIZE);
        contents(s, "reset a view of the paging file", p, 2);
        undo(s, "undo a view of the paging file", p, p, SIZE);
        trim();
        contents(s, "a view of the paging file after a trim", p, 2);
        UnmapViewOfFile(p);
    }
    CloseHandle(map);

    GetTempPathA(sizeof path, path);
    GetTempFileNameA(path, "rst", 0, name);
    file = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_TEMPORARY | FILE_FLAG_DELETE_ON_CLOSE, NULL);
    SetFilePointer(file, SIZE, NULL, FILE_BEGIN);
    SetEndOfFile(file);
    map = CreateFileMappingA(file, NULL, PAGE_READWRITE, 0, SIZE, NULL);
    p = map ? (BYTE *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, SIZE) : NULL;
    if (p != NULL) {
        fill(p, SIZE, 3);
        reset(s, "reset a view of a file", p, p, SIZE);
        undo(s, "undo a view of a file", p, p, SIZE);
        contents(s, "a view of a file", p, 3);
        UnmapViewOfFile(p);
    } else {
        printf("%s a view of a file: none err %lu\n", s, GetLastError());
    }
    if (map) CloseHandle(map);
    CloseHandle(file);

    p = (BYTE *)((ULONG_PTR)&in_image & ~(ULONG_PTR)(PAGE - 1));
    reset(s, "reset an image's data", NULL, p, PAGE);
    undo(s, "undo an image's data", NULL, p, PAGE);
    printf("%s an image's data: its value %s\n", s, in_image == 7 ? "kept" : "lost");
    p = (BYTE *)((ULONG_PTR)GetModuleHandleA(NULL));
    reset(s, "reset an image's headers", NULL, p, PAGE);
    undo(s, "undo an image's headers", NULL, p, PAGE);

    heap = GetProcessHeap();
    p = (BYTE *)HeapAlloc(heap, 0, 0x100000);
    if (p != NULL) {
        BYTE *page = (BYTE *)(((ULONG_PTR)p + PAGE - 1) & ~(ULONG_PTR)(PAGE - 1));
        reset(s, "reset the heap's pages", NULL, page, SIZE);
        undo(s, "undo the heap's pages", NULL, page, SIZE);
        HeapFree(heap, 0, p);
    }

    p = (BYTE *)((ULONG_PTR)&on_stack & ~(ULONG_PTR)(PAGE - 1));
    reset(s, "reset a page of the stack", NULL, p, PAGE);
    undo(s, "undo a page of the stack", NULL, p, PAGE);
}

/* ---- what a reset does to the contents, and what an undo answers ---- */
static void section_contents(void) {
    const char *s = "DATA";
    BYTE *p;
    DWORD old;

    p = filled(1);
    undo(s, "undo never reset", p, p, SIZE);
    contents(s, "undo never reset", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    p = block(MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    undo(s, "undo never reset, never touched", p, p, SIZE);
    reset(s, "reset never touched", p, p, SIZE);
    resident(s, "reset never touched", p);
    undo(s, "undo of never touched", p, p, SIZE);
    reset(s, "reset never touched again", p, p, SIZE);
    trim();
    undo(s, "undo of never touched after a trim", p, p, SIZE);
    contents(s, "never touched after all", p, 0);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    reset(s, "reset then undo", p, p, SIZE);
    undo(s, "reset then undo", p, p, SIZE);
    undo(s, "a second undo", p, p, SIZE);
    contents(s, "reset then undo", p, 1);
    trim();
    contents(s, "reset, undo, trim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    reset(s, "reset twice (1)", p, p, SIZE);
    reset(s, "reset twice (2)", p, p, SIZE);
    undo(s, "undo after two resets", p, p, SIZE);
    undo(s, "undo again after two resets", p, p, SIZE);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    reset(s, "reset, trim", p, p, SIZE);
    resident(s, "reset, before the trim", p);
    trim();
    resident(s, "reset, trim", p);
    undo(s, "undo after reset, trim", p, p, SIZE);
    resident(s, "after the undo after reset, trim", p);
    contents(s, "after the undo after reset, trim", p, 1);
    undo(s, "a second undo after reset, trim", p, p, SIZE);
    /* Is the range still reset after the undo that failed? */
    fill(p, SIZE, 5);
    trim();
    contents(s, "written after the undo, trim", p, 5);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    reset(s, "reset, trim, read", p, p, SIZE);
    trim();
    contents(s, "reset, trim, read", p, 1);
    resident(s, "reset, trim, read", p);
    undo(s, "undo after reset, trim, read", p, p, SIZE);
    contents(s, "after undo after reset, trim, read", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    /* Read (not written) after the reset, then trimmed. */
    p = filled(1);
    reset(s, "reset, read, trim", p, p, SIZE);
    contents(s, "reset, read", p, 1);
    trim();
    contents(s, "reset, read, trim", p, 1);
    undo(s, "undo after reset, read, trim", p, p, SIZE);
    VirtualFree(p, 0, MEM_RELEASE);

    /* The first two pages written after the reset, then trimmed. */
    p = filled(1);
    reset(s, "reset, write two pages, trim", p, p, SIZE);
    fill(p, 2 * PAGE, 9);
    trim();
    printf("%s reset, write two pages, trim: written pages %s %s\n", s, page_kind(p, 9, 0), page_kind(p + PAGE, 9, 1));
    printf("%s reset, write two pages, trim: other pages %s %s\n", s, page_kind(p + 2 * PAGE, 1, 2), page_kind(p + 3 * PAGE, 1, 3));
    undo(s, "undo of the written pages", p, p, 2 * PAGE);
    undo(s, "undo of the other pages", p, p + 2 * PAGE, 2 * PAGE);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    reset(s, "reset, write, undo", p, p, SIZE);
    fill(p, SIZE, 9);
    undo(s, "reset, write, undo", p, p, SIZE);
    contents(s, "reset, write, undo", p, 9);
    VirtualFree(p, 0, MEM_RELEASE);

    /* Parts. */
    p = filled(1);
    reset(s, "reset the middle pages", p, p + PAGE, 2 * PAGE);
    undo(s, "undo all four", p, p, SIZE);
    reset(s, "reset the middle pages again", p, p + PAGE, 2 * PAGE);
    undo(s, "undo the first page (not reset)", p, p, PAGE);
    undo(s, "undo one of the middle pages", p, p + PAGE, PAGE);
    undo(s, "undo the other middle page", p, p + 2 * PAGE, PAGE);
    reset(s, "reset the middle pages a third time", p, p + PAGE, 2 * PAGE);
    trim();
    contents(s, "middle pages reset, trim", p, 1);
    undo(s, "undo the first page after the trim", p, p, PAGE);
    undo(s, "undo all four after the trim", p, p, SIZE);
    VirtualFree(p, 0, MEM_RELEASE);

    /* Unaligned: which pages a reset covers. */
    p = filled(1);
    reset(s, "reset from the middle of page 1 for a page", p, p + PAGE + 0x800, PAGE);
    trim();
    contents(s, "reset from the middle of page 1 for a page, trim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);
    p = filled(1);
    reset(s, "reset 16 bytes in page 1", p, p + PAGE + 0x10, 0x10);
    trim();
    contents(s, "reset 16 bytes in page 1, trim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    /* A reset and the other calls. */
    p = filled(1);
    reset(s, "reset, protect", p, p, SIZE);
    VirtualProtect(p, SIZE, PAGE_READONLY, &old);
    VirtualProtect(p, SIZE, PAGE_READWRITE, &old);
    undo(s, "undo after reset, protect", p, p, SIZE);
    reset(s, "reset, recommit", p, p, SIZE);
    valloc(s, "recommit of reset pages", p, p, SIZE, MEM_COMMIT, PAGE_READWRITE);
    undo(s, "undo after reset, recommit", p, p, SIZE);
    contents(s, "after reset, recommit, undo", p, 1);
    reset(s, "reset, decommit, commit", p, p, SIZE);
    VirtualFree(p, SIZE, MEM_DECOMMIT);
    VirtualAlloc(p, SIZE, MEM_COMMIT, PAGE_READWRITE);
    undo(s, "undo after reset, decommit, commit", p, p, SIZE);
    contents(s, "after reset, decommit, commit", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    if (discard_fn && offer_fn && reclaim_fn) {
        DWORD r;
        p = filled(1);
        r = discard_fn(p, SIZE);
        printf("%s discard: ret %lu\n", s, r);
        undo(s, "undo after a discard", p, p, SIZE);
        contents(s, "after a discard and the undo", p, 1);
        fill(p, SIZE, 1);
        reset(s, "reset, discard", p, p, SIZE);
        r = discard_fn(p, SIZE);
        printf("%s discard of reset pages: ret %lu\n", s, r);
        undo(s, "undo after reset, discard", p, p, SIZE);
        fill(p, SIZE, 1);
        reset(s, "reset, offer", p, p, SIZE);
        r = offer_fn(p, SIZE, 4);
        printf("%s offer of reset pages: ret %lu\n", s, r);
        r = reclaim_fn(p, SIZE);
        printf("%s reclaim of them: ret %lu\n", s, r);
        contents(s, "after reset, offer, reclaim", p, 1);
        undo(s, "undo after reset, offer, reclaim", p, p, SIZE);
        fill(p, SIZE, 1);
        r = offer_fn(p, SIZE, 4);
        printf("%s offer: ret %lu\n", s, r);
        reset(s, "reset of offered pages", p, p, SIZE);
        undo(s, "undo of offered pages", p, p, SIZE);
        r = reclaim_fn(p, SIZE);
        printf("%s reclaim after them: ret %lu\n", s, r);
        r = reclaim_fn(p, SIZE);
        printf("%s reclaim of pages not offered: ret %lu\n", s, r);
        reset(s, "reset before a reclaim", p, p, SIZE);
        r = reclaim_fn(p, SIZE);
        printf("%s reclaim of reset pages: ret %lu\n", s, r);
        VirtualFree(p, 0, MEM_RELEASE);
    } else {
        printf("%s discard, offer, reclaim: not exported\n", s);
    }
}

/* ---- the commit charge and the working set ---- */
#define MIB ((SIZE_T)1 << 20)
#define BIG (256 * MIB)

static SIZE_T charge0;
static DWORDLONG avail0;

/* The process's commit charge and the system's commit left, as changes
 * since the start in eighths of the block (rounded), and how much of the
 * block is in the working set, in eighths (rounded). */
static void counts(const char *what, BYTE *p) {
    PROCESS_MEMORY_COUNTERS_EX pmc;
    MEMORYSTATUSEX ms;
    static PSAPI_WORKING_SET_EX_INFORMATION info[1024];
    SIZE_T i, in = 0, step = BIG / 1024;
    long long charge, avail;
    const long long eighth = (long long)(BIG / 8);
    memset(&pmc, 0, sizeof pmc);
    pmc.cb = sizeof pmc;
    GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS *)&pmc, sizeof pmc);
    ms.dwLength = sizeof ms;
    GlobalMemoryStatusEx(&ms);
    charge = (long long)pmc.PagefileUsage - (long long)charge0;
    avail = (long long)ms.ullAvailPageFile - (long long)avail0;
    printf("COUNT %s: process charge %+lld/8", what, (charge + (charge < 0 ? -eighth / 2 : eighth / 2)) / eighth);
    printf(" private usage %s", pmc.PrivateUsage == pmc.PagefileUsage ? "the same" : "another");
    printf(" system commit left %+lld/8", (avail + (avail < 0 ? -eighth / 2 : eighth / 2)) / eighth);
    if (p != NULL) {
        /* A page of every 1024th part of the block. */
        for (i = 0; i < 1024; i++) info[i].VirtualAddress = p + i * step;
        if (QueryWorkingSetEx(GetCurrentProcess(), info, sizeof info)) {
            for (i = 0; i < 1024; i++) in += info[i].VirtualAttributes.Valid ? 1 : 0;
            printf(" in the working set %Iu/8", (in + 64) / 128);
        }
    }
    printf("\n");
}

static void touch(BYTE *p) {
    SIZE_T i;
    for (i = 0; i < BIG; i += PAGE) p[i] = (BYTE)(1 + i / PAGE);
}

static const char *sampled(BYTE *p) {
    SIZE_T i, same = 0, zero = 0, n = 0;
    for (i = 0; i < BIG; i += 64 * PAGE, n++) {
        if (p[i] == (BYTE)(1 + i / PAGE)) same++;
        /* (A page whose byte is 0 by the pattern counts as the same.) */
        else if (p[i] == 0) zero++;
    }
    return same == n ? "same" : zero == n ? "zero" : same + zero == n ? "same and zero" : "other";
}

static void section_counts(void) {
    PROCESS_MEMORY_COUNTERS_EX pmc;
    MEMORYSTATUSEX ms;
    BYTE *p;
    void *r;
    DWORD d;
    memset(&pmc, 0, sizeof pmc);
    pmc.cb = sizeof pmc;
    GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS *)&pmc, sizeof pmc);
    ms.dwLength = sizeof ms;
    GlobalMemoryStatusEx(&ms);
    charge0 = pmc.PagefileUsage;
    avail0 = ms.ullAvailPageFile;

    counts("start", NULL);
    p = (BYTE *)VirtualAlloc(NULL, BIG, MEM_RESERVE, PAGE_READWRITE);
    if (p == NULL) {
        printf("COUNT no block err %lu\n", GetLastError());
        return;
    }
    counts("reserved", p);
    VirtualAlloc(p, BIG, MEM_COMMIT, PAGE_READWRITE);
    counts("committed", p);
    touch(p);
    counts("touched", p);
    r = VirtualAlloc(p, BIG, MEM_RESET, PAGE_READWRITE);
    printf("COUNT reset: ret %s\n", r == p ? "the address" : "NULL");
    counts("reset", p);
    printf("COUNT reset: contents %s\n", sampled(p));
    counts("reset, read", p);
    trim();
    counts("reset, trimmed", p);
    r = VirtualAlloc(p, BIG, MEM_RESET_UNDO, PAGE_READWRITE);
    printf("COUNT undo after the trim: ret %s err %lu\n", r == p ? "the address" : "NULL", r ? 0 : GetLastError());
    counts("reset, trimmed, undone", p);
    printf("COUNT reset, trimmed: contents %s\n", sampled(p));
    counts("reset, trimmed, read", p);
    touch(p);
    counts("touched again", p);
    trim();
    counts("trimmed with no reset", p);
    printf("COUNT trimmed with no reset: contents %s\n", sampled(p));
    touch(p);
    if (discard_fn) {
        d = discard_fn(p, BIG);
        printf("COUNT discard: ret %lu\n", d);
        counts("discarded", p);
        printf("COUNT discarded: contents %s\n", sampled(p));
        counts("discarded, read", p);
        touch(p);
        counts("discarded, written", p);
    }
    if (offer_fn && reclaim_fn) {
        d = offer_fn(p, BIG, 1);
        printf("COUNT offer: ret %lu\n", d);
        counts("offered", p);
        d = reclaim_fn(p, BIG);
        printf("COUNT reclaim: ret %lu\n", d);
        counts("reclaimed", p);
        printf("COUNT reclaimed: contents %s\n", sampled(p));
        touch(p);
    }
    VirtualFree(p, BIG / 2, MEM_DECOMMIT);
    counts("half decommitted", p);
    VirtualFree(p, BIG, MEM_DECOMMIT);
    counts("decommitted", p);
    VirtualAlloc(p, BIG, MEM_COMMIT, PAGE_READWRITE);
    counts("committed again", p);
    printf("COUNT committed again: contents %s\n", sampled(p));
    counts("committed again, read", p);
    VirtualFree(p, 0, MEM_RELEASE);
    counts("released", NULL);
}

/* ---- round b: an undo that fails part way, a discard and the reset
 * state, and what an undo answers once the system took the pages ---- */
static void section_partial(void) {
    const char *s = "PART";
    BYTE *p;
    DWORD r;

    p = filled(1);
    reset(s, "reset the middle pages", p, p + PAGE, 2 * PAGE);
    undo(s, "undo all four (the first not reset)", p, p, SIZE);
    undo(s, "undo the middle pages after it", p, p + PAGE, 2 * PAGE);
    reset(s, "reset the first two pages", p, p, 2 * PAGE);
    undo(s, "undo all four (the last two not reset)", p, p, SIZE);
    undo(s, "undo the first two after it", p, p, 2 * PAGE);
    contents(s, "after them", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    if (discard_fn) {
        p = filled(1);
        r = discard_fn(p, SIZE);
        printf("%s discard: ret %lu\n", s, r);
        undo(s, "undo after a discard", p, p, SIZE);
        undo(s, "undo again after a discard", p, p, SIZE);
        r = discard_fn(p, SIZE);
        printf("%s discard again: ret %lu\n", s, r);
        fill(p, 2 * PAGE, 1);
        undo(s, "undo of discarded pages written", p, p, 2 * PAGE);
        undo(s, "undo of discarded pages not written", p, p + 2 * PAGE, 2 * PAGE);
        r = discard_fn(p, SIZE);
        printf("%s discard a third time: ret %lu\n", s, r);
        contents(s, "discarded, read", p, 1);
        undo(s, "undo of discarded pages read", p, p, SIZE);
        VirtualFree(p, 0, MEM_RELEASE);
    }

    /* Protections after a reset. */
    p = filled(1);
    reset(s, "reset then query", p, p, SIZE);
    query(s, "reset then query", p);
    undo(s, "undo of half", p, p, 2 * PAGE);
    query(s, "after the undo of half", p);
    VirtualFree(p, 0, MEM_RELEASE);
}

/* Memory taken until little is free, so that the system needs the pages
 * of a reset block that left the working set. */
static void section_pressure(void) {
    MEMORYSTATUSEX ms;
    BYTE *p, *plain;
    void *r;
    SIZE_T taken = 0, chunk = 256 * MIB, i;
    DWORDLONG limit;
    int chunks = 0;
    DWORD err;

    p = (BYTE *)VirtualAlloc(NULL, BIG, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    plain = (BYTE *)VirtualAlloc(NULL, BIG, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (p == NULL || plain == NULL) {
        printf("PRESSURE no block err %lu\n", GetLastError());
        return;
    }
    touch(p);
    touch(plain);
    r = VirtualAlloc(p, BIG, MEM_RESET, PAGE_READWRITE);
    printf("PRESSURE reset: ret %s\n", r == p ? "the address" : "NULL");
    trim();
    ms.dwLength = sizeof ms;
    GlobalMemoryStatusEx(&ms);
    /* As much as the physical memory (more than is free), at most 40 GiB. */
    limit = ms.ullTotalPhys;
    if (limit > (DWORDLONG)40 << 30) limit = (DWORDLONG)40 << 30;
    while ((DWORDLONG)taken < limit) {
        BYTE *more = (BYTE *)VirtualAlloc(NULL, chunk, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        if (more == NULL) break;
        for (i = 0; i < chunk; i += PAGE) more[i] = 1;
        taken += chunk;
        chunks++;
    }
    GlobalMemoryStatusEx(&ms);
    printf("PRESSURE taken: %s the physical memory, %s\n", (DWORDLONG)taken >= ms.ullTotalPhys ? "more than" : "less than", (DWORDLONG)taken >= limit ? "all that was wanted" : "until a commit failed");
    SetLastError(0);
    r = VirtualAlloc(p, BIG, MEM_RESET_UNDO, PAGE_READWRITE);
    err = GetLastError();
    printf("PRESSURE undo: ret %s err %lu\n", r == p ? "the address" : "NULL", r ? 0 : err);
    printf("PRESSURE reset block: contents %s\n", sampled(p));
    printf("PRESSURE block not reset: contents %s\n", sampled(plain));
    SetLastError(0);
    r = VirtualAlloc(p, BIG, MEM_RESET_UNDO, PAGE_READWRITE);
    err = GetLastError();
    printf("PRESSURE undo again: ret %s err %lu\n", r == p ? "the address" : "NULL", r ? 0 : err);
}

int main(int argc, char **argv) {
    HMODULE k = GetModuleHandleA("kernel32.dll");
    discard_fn = (RangeFn)GetProcAddress(k, "DiscardVirtualMemory");
    reclaim_fn = (RangeFn)GetProcAddress(k, "ReclaimVirtualMemory");
    offer_fn = (OfferFn)GetProcAddress(k, "OfferVirtualMemory");
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("# reset2340 %u-bit\n", (unsigned)(sizeof(void *) * 8));
    if (argc > 1 && argv[1][0] == 'b') {
        section_partial();
        return 0;
    }
    if (argc > 1 && argv[1][0] == 'p') {
        section_pressure();
        return 0;
    }
    section_args();
    section_kinds();
    section_contents();
    section_counts();
    return 0;
}
