/* What reset2340.c left open about MEM_RESET (#2384): offered pages and
 * a reset's undo, views of files, which writes end the reset state, a
 * discard of the kinds of memory a program does not reserve itself, every
 * bit of the protection, and addresses below 64 KiB.
 *
 * Prints `SECTION CASE: ...` lines; no addresses (offsets from the
 * block's base). Per page of a block: `same` (the pattern written),
 * `zero`, `other`, `fault` (a read is an access violation).
 *
 *   cl /nologo /W3 /MT reset2384.c
 *   reset2384.exe > reset2384.txt
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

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

static void contents(const char *what, BYTE *p, BYTE seed) {
    SIZE_T i;
    printf("%s: pages", what);
    for (i = 0; i < PAGES; i++) printf(" %s", page_kind(p + i * PAGE, seed, i));
    printf("\n");
}

static void query(const char *what, BYTE *p) {
    MEMORY_BASIC_INFORMATION mbi;
    if (!VirtualQuery(p, &mbi, sizeof mbi)) {
        printf("%s: query failed err %lu\n", what, GetLastError());
        return;
    }
    printf("%s: query size %#Ix state %#lx protect %#lx type %#lx\n", what, mbi.RegionSize, mbi.State, mbi.Protect, mbi.Type);
}

static void valloc(const char *what, BYTE *base, BYTE *at, SIZE_T size, DWORD kind, DWORD protect) {
    BYTE *r;
    DWORD err;
    SetLastError(0);
    r = (BYTE *)VirtualAlloc(at, size, kind, protect);
    err = GetLastError();
    if (r == NULL)
        printf("%s: ret NULL err %lu\n", what, err);
    else if (r >= base && r < base + 0x100000)
        printf("%s: ret base+%#Ix err %lu\n", what, (SIZE_T)(r - base), err);
    else
        printf("%s: ret elsewhere err %lu\n", what, err);
}

static void reset(const char *what, BYTE *base, BYTE *at, SIZE_T size) { valloc(what, base, at, size, MEM_RESET, PAGE_READWRITE); }
static void undo(const char *what, BYTE *base, BYTE *at, SIZE_T size) { valloc(what, base, at, size, MEM_RESET_UNDO, PAGE_READWRITE); }

static void discard(const char *what, BYTE *p, SIZE_T size) { printf("%s: ret %lu\n", what, discard_fn(p, size)); }
static void offer(const char *what, BYTE *p, SIZE_T size) { printf("%s: ret %lu\n", what, offer_fn(p, size, 4)); }
static void reclaim(const char *what, BYTE *p, SIZE_T size) { printf("%s: ret %lu\n", what, reclaim_fn(p, size)); }

static BYTE *filled(BYTE seed) {
    BYTE *p = (BYTE *)VirtualAlloc(NULL, SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    if (p == NULL) ExitProcess(2);
    fill(p, SIZE, seed);
    return p;
}

/* ---- offered pages ---- */
static void section_offered(void) {
    BYTE *p = filled(1);
    DWORD old;

    offer("OFFER one", p, SIZE);
    reset("OFFER one, reset", p, p, SIZE);
    query("OFFER one, reset", p);
    reclaim("OFFER one, reset, reclaim", p, SIZE);
    query("OFFER one, reset, reclaim", p);
    contents("OFFER one, reset, reclaim", p, 1);
    undo("OFFER one, reset, reclaim, undo", p, p, SIZE);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    offer("OFFER two", p, SIZE);
    undo("OFFER two, undo alone", p, p, SIZE);
    query("OFFER two, undo alone", p);
    reclaim("OFFER two, undo alone, reclaim", p, SIZE);
    query("OFFER two, undo alone, reclaim", p);
    contents("OFFER two, undo alone, reclaim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    offer("OFFER three", p, SIZE);
    reset("OFFER three, reset", p, p, SIZE);
    undo("OFFER three, undo", p, p, SIZE);
    query("OFFER three, undo", p);
    contents("OFFER three, undo", p, 1);
    offer("OFFER three, undo, offer", p, SIZE);
    reclaim("OFFER three, undo, reclaim", p, SIZE);
    query("OFFER three, undo, reclaim", p);
    contents("OFFER three, undo, reclaim", p, 1);
    reclaim("OFFER three, reclaim again", p, SIZE);
    offer("OFFER three, offer again", p, SIZE);
    reclaim("OFFER three, reclaim of it", p, SIZE);
    contents("OFFER three, reclaim of it", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    /* Half of the offered pages reset and undone. */
    p = filled(1);
    offer("OFFER four", p, SIZE);
    reset("OFFER four, reset half", p, p, 2 * PAGE);
    undo("OFFER four, undo half", p, p, 2 * PAGE);
    query("OFFER four, undo half", p);
    query("OFFER four, the other half", p + 2 * PAGE);
    reclaim("OFFER four, reclaim all", p, SIZE);
    query("OFFER four, reclaim all", p);
    contents("OFFER four, reclaim all", p, 1);
    reclaim("OFFER four, reclaim the first half", p, 2 * PAGE);
    reclaim("OFFER four, reclaim the other half", p + 2 * PAGE, 2 * PAGE);
    contents("OFFER four, reclaimed", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    /* The halves the other way round: which of them stops a reclaim. */
    p = filled(1);
    offer("OFFER five", p, SIZE);
    reset("OFFER five, reset the last half", p, p + 2 * PAGE, 2 * PAGE);
    undo("OFFER five, undo the last half", p, p + 2 * PAGE, 2 * PAGE);
    reclaim("OFFER five, reclaim all", p, SIZE);
    query("OFFER five, reclaim all", p);
    contents("OFFER five, reclaim all", p, 1);
    reclaim("OFFER five, reclaim all again", p, SIZE);
    VirtualFree(p, 0, MEM_RELEASE);

    /* Offered, undone, then made read-write by the program itself. */
    p = filled(1);
    offer("OFFER six", p, SIZE);
    reset("OFFER six, reset", p, p, SIZE);
    undo("OFFER six, undo", p, p, SIZE);
    SetLastError(0);
    printf("OFFER six, protect: ret %d\n", VirtualProtect(p, SIZE, PAGE_READWRITE, &old));
    contents("OFFER six, protect", p, 1);
    reclaim("OFFER six, protect, reclaim", p, SIZE);
    contents("OFFER six, protect, reclaim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);
}

/* ---- views ---- */
static void view_case(const char *name, DWORD protect, DWORD access, BOOL with_file) {
    char path[MAX_PATH], file_name[MAX_PATH], what[128];
    HANDLE file = INVALID_HANDLE_VALUE, map;
    BYTE *p, *w;
    GetTempPathA(sizeof path, path);
    if (with_file) {
        GetTempFileNameA(path, "rst", 0, file_name);
        file = CreateFileA(file_name, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_TEMPORARY | FILE_FLAG_DELETE_ON_CLOSE, NULL);
    }
    map = CreateFileMappingA(file, NULL, protect, 0, SIZE, NULL);
    w = map ? (BYTE *)MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, SIZE) : NULL;
    if (w == NULL) {
        printf("VIEW %s: no view err %lu\n", name, GetLastError());
        return;
    }
    fill(w, SIZE, 3);
    p = (BYTE *)MapViewOfFile(map, access, 0, 0, SIZE);
#define CASE(text) (sprintf(what, "VIEW %s, %s", name, text), what)
    if (access == FILE_MAP_COPY) p[0] = p[0]; /* its own copy of page 0 */
    reset(CASE("reset"), p, p, SIZE);
    undo(CASE("undo"), p, p, SIZE);
    valloc(CASE("reset protect 0"), p, p, SIZE, MEM_RESET, 0);
    valloc(CASE("reset inside a page"), p, p + 0x10, 0x10, MEM_RESET, PAGE_READWRITE);
    valloc(CASE("reset size 0"), p, p, 0, MEM_RESET, PAGE_READWRITE);
    valloc(CASE("reset with commit"), p, p, SIZE, MEM_RESET | MEM_COMMIT, PAGE_READWRITE);
    reset(CASE("reset past the end"), p, p, SIZE + PAGE);
    contents(CASE("resets"), p, 3);
    discard(CASE("discard"), p, SIZE);
    undo(CASE("undo after the discard"), p, p, SIZE);
    contents(CASE("discard"), p, 3);
    contents(CASE("discard, the other view"), w, 3);
    if (access == FILE_MAP_WRITE) {
        fill(p, SIZE, 3);
        offer(CASE("offer"), p, SIZE);
        query(CASE("offer"), p);
        reclaim(CASE("reclaim"), p, SIZE);
        contents(CASE("reclaim"), p, 3);
        fill(p, SIZE, 3);
        reset(CASE("reset, written through the other view"), p, p, SIZE);
        fill(w, SIZE, 3);
        undo(CASE("undo of it"), p, p, SIZE);
        reset(CASE("reset for the other view"), p, p, SIZE);
        undo(CASE("undo through the other view"), w, w, SIZE);
        undo(CASE("undo after it"), p, p, SIZE);
    }
#undef CASE
    UnmapViewOfFile(p);
    UnmapViewOfFile(w);
    CloseHandle(map);
    if (with_file) CloseHandle(file);
}

/* ---- what ends the reset state ---- */
static void section_writes(void) {
    BYTE *p = filled(1), b;
    DWORD old, n;
    HANDLE rd, wr, heap;

    reset("WRITE one byte the same", p, p, SIZE);
    b = p[5];
    *(volatile BYTE *)(p + 5) = b;
    undo("WRITE one byte the same, undo page 0", p, p, PAGE);
    undo("WRITE one byte the same, undo the others", p, p + PAGE, 3 * PAGE);

    CreatePipe(&rd, &wr, NULL, 0);
    WriteFile(wr, "x", 1, &n, NULL);
    reset("WRITE by the kernel", p, p, SIZE);
    ReadFile(rd, p + PAGE, 1, &n, NULL);
    undo("WRITE by the kernel, undo page 1", p, p + PAGE, PAGE);
    undo("WRITE by the kernel, undo page 0", p, p, PAGE);

    fill(p, SIZE, 1);
    reset("WRITE none, noaccess and back", p, p, SIZE);
    VirtualProtect(p, SIZE, PAGE_NOACCESS, &old);
    VirtualProtect(p, SIZE, PAGE_READWRITE, &old);
    undo("WRITE none, noaccess and back, undo", p, p, SIZE);

    /* Discarded pages: one read, one written, one read by the kernel. */
    discard("WRITE discard", p, SIZE);
    b = *(volatile BYTE *)(p + PAGE);
    *(volatile BYTE *)(p + 2 * PAGE) = 0;
    WriteFile(wr, p + 3 * PAGE, 1, &n, NULL);
    undo("WRITE discard, undo page 0 (left alone)", p, p, PAGE);
    undo("WRITE discard, undo page 1 (read)", p, p + PAGE, PAGE);
    undo("WRITE discard, undo page 2 (a zero written)", p, p + 2 * PAGE, PAGE);
    undo("WRITE discard, undo page 3 (read by the kernel)", p, p + 3 * PAGE, PAGE);

    discard("WRITE discard, reset", p, SIZE);
    reset("WRITE discard, reset", p, p, SIZE);
    undo("WRITE discard, reset, undo", p, p, SIZE);
    discard("WRITE discard, protect", p, SIZE);
    VirtualProtect(p, SIZE, PAGE_READONLY, &old);
    VirtualProtect(p, SIZE, PAGE_READWRITE, &old);
    undo("WRITE discard, protect, undo", p, p, SIZE);
    discard("WRITE discard, recommit", p, SIZE);
    VirtualAlloc(p, SIZE, MEM_COMMIT, PAGE_READWRITE);
    undo("WRITE discard, recommit, undo", p, p, SIZE);
    discard("WRITE discard, decommit", p, SIZE);
    VirtualFree(p, SIZE, MEM_DECOMMIT);
    VirtualAlloc(p, SIZE, MEM_COMMIT, PAGE_READWRITE);
    undo("WRITE discard, decommit, commit, undo", p, p, SIZE);
    fill(p, SIZE, 1);
    discard("WRITE discard, offer", p, SIZE);
    offer("WRITE discard, offer", p, SIZE);
    reclaim("WRITE discard, offer, reclaim", p, SIZE);
    undo("WRITE discard, offer, reclaim, undo", p, p, SIZE);

    /* Reset pages of which a discard takes two. */
    fill(p, SIZE, 1);
    reset("WRITE reset, discard half", p, p, SIZE);
    discard("WRITE reset, discard half", p, 2 * PAGE);
    undo("WRITE reset, discard half, undo", p, p, SIZE);
    contents("WRITE reset, discard half, undo", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    heap = GetProcessHeap();
    p = (BYTE *)HeapAlloc(heap, 0, 0x100000);
    p = (BYTE *)(((ULONG_PTR)p + PAGE - 1) & ~(ULONG_PTR)(PAGE - 1));
    fill(p, SIZE, 1);
    discard("WRITE discard of the heap's pages", p, SIZE);
    undo("WRITE discard of the heap's pages, undo", p, p, SIZE);
    contents("WRITE discard of the heap's pages", p, 1);
}

/* ---- the protection's bits ---- */
static void section_protect(void) {
    BYTE *p = filled(1);
    char what[64];
    int bit;
    static const DWORD some[] = {0x3, 0x5, 0x6, 0xC, 0xFF, 0x24, 0x100, 0x200, 0x300, 0x500, 0x600, 0x101, 0x201, 0x401, 0x102, 0x202, 0x402, 0x304, 0x504, 0x604, 0x704, 0x12345, 0x12344, 0x12304, 0x345, 0x344, 0x40000040, 0x40000010, 0x40000004, 0xFFFFFFFF};
    for (bit = 0; bit < 32; bit++) {
        sprintf(what, "PROTECT %#x", 1u << bit);
        valloc(what, p, p, SIZE, MEM_RESET, 1u << bit);
        VirtualAlloc(p, SIZE, MEM_RESET, PAGE_READWRITE);
        sprintf(what, "PROTECT undo %#x", 1u << bit);
        valloc(what, p, p, SIZE, MEM_RESET_UNDO, 1u << bit);
        sprintf(what, "PROTECT 4 with %#x", 1u << bit);
        valloc(what, p, p, SIZE, MEM_RESET, 4 | 1u << bit);
    }
    for (bit = 0; bit < (int)(sizeof some / sizeof some[0]); bit++) {
        sprintf(what, "PROTECT some %#lx", some[bit]);
        valloc(what, p, p, SIZE, MEM_RESET, some[bit]);
    }
    /* What is checked first. */
    valloc("ORDER bad protection, size 0", p, p, 0, MEM_RESET, 0x12345);
    valloc("ORDER bad protection, null", p, NULL, SIZE, MEM_RESET, 0x12345);
    valloc("ORDER bad protection, with commit", p, p, SIZE, MEM_RESET | MEM_COMMIT, 0x12345);
    valloc("ORDER protection 0, null", p, NULL, SIZE, MEM_RESET, 0);
    valloc("ORDER bad protection, no whole page", p, p + 16, 16, MEM_RESET, 0x12345);
    VirtualFree(p, 0, MEM_RELEASE);
}

/* ---- addresses below 64 KiB, and the end of the address space ---- */
static void section_low(void) {
    static const SIZE_T at[] = {0, 1, 0x10, 0x800, 0xFFF, 0x1000, 0x1001, 0x8000, 0xF000, 0xFFFF};
    static const SIZE_T sizes[] = {1, PAGE, 2 * PAGE, 0x20000};
    char what[64];
    int i, j;
    for (i = 0; i < 10; i++) {
        for (j = 0; j < 4; j++) {
            sprintf(what, "LOW reset %#Ix size %#Ix", at[i], sizes[j]);
            valloc(what, NULL, (BYTE *)at[i], sizes[j], MEM_RESET, PAGE_READWRITE);
            sprintf(what, "LOW undo %#Ix size %#Ix", at[i], sizes[j]);
            valloc(what, NULL, (BYTE *)at[i], sizes[j], MEM_RESET_UNDO, PAGE_READWRITE);
        }
    }
    valloc("HIGH end of the address space", NULL, (BYTE *)(SIZE_T)-PAGE, PAGE, MEM_RESET, PAGE_READWRITE);
    valloc("HIGH past the address space", NULL, (BYTE *)(SIZE_T)-PAGE, 2 * PAGE, MEM_RESET, PAGE_READWRITE);
    valloc("HIGH a size past the address space", NULL, (BYTE *)0x10000, (SIZE_T)-PAGE, MEM_RESET, PAGE_READWRITE);
}

/* ---- round b: what the first round left open ---- */
static void file_bytes(const char *what, HANDLE file) {
    static BYTE bytes[SIZE];
    DWORD n = 0;
    SetFilePointer(file, 0, NULL, FILE_BEGIN);
    ReadFile(file, bytes, SIZE, &n, NULL);
    contents(what, bytes, 3);
}

/* A file whose bytes are on the disk, its view discarded and offered. */
static void section_file(void) {
    char path[MAX_PATH], name[MAX_PATH];
    HANDLE file, map;
    BYTE *p;
    DWORD n;
    static BYTE bytes[SIZE];
    GetTempPathA(sizeof path, path);
    GetTempFileNameA(path, "rst", 0, name);
    file = CreateFileA(name, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    fill(bytes, SIZE, 3);
    WriteFile(file, bytes, SIZE, &n, NULL);
    FlushFileBuffers(file);
    map = CreateFileMappingA(file, NULL, PAGE_READWRITE, 0, SIZE, NULL);
    p = (BYTE *)MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, SIZE);
    contents("FILE mapped", p, 3);
    discard("FILE discard", p, SIZE);
    contents("FILE discard", p, 3);
    file_bytes("FILE discard, read from the file", file);
    printf("FILE flush: ret %d %d\n", FlushViewOfFile(p, 0), FlushFileBuffers(file));
    file_bytes("FILE flush, read from the file", file);
    fill(p, SIZE, 3);
    FlushViewOfFile(p, 0);
    offer("FILE offer", p, SIZE);
    contents("FILE offer", p, 3);
    file_bytes("FILE offer, read from the file", file);
    UnmapViewOfFile(p);
    CloseHandle(map);
    CloseHandle(file);
}

static void section_more(void) {
    BYTE *p, *w;
    DWORD old;
    HANDLE map;
    BYTE b;

    p = filled(1);
    offer("OFFER seven", p, SIZE);
    printf("OFFER seven, protect: ret %d\n", VirtualProtect(p, SIZE, PAGE_READWRITE, &old));
    contents("OFFER seven, protect", p, 1);
    reclaim("OFFER seven, protect, reclaim", p, SIZE);
    undo("OFFER seven, protect, reclaim, undo", p, p, SIZE);
    contents("OFFER seven, protect, reclaim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    offer("OFFER eight", p, SIZE);
    undo("OFFER eight, undo", p, p, SIZE);
    undo("OFFER eight, undo again", p, p, SIZE);
    reclaim("OFFER eight, reclaim", p, SIZE);
    contents("OFFER eight, reclaim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    offer("OFFER nine, the first half", p, 2 * PAGE);
    undo("OFFER nine, undo all four", p, p, SIZE);
    reclaim("OFFER nine, reclaim the first half", p, 2 * PAGE);
    contents("OFFER nine, reclaim the first half", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    offer("OFFER ten", p, SIZE);
    undo("OFFER ten, undo", p, p, SIZE);
    reset("OFFER ten, undo, reset", p, p, SIZE);
    reclaim("OFFER ten, undo, reset, reclaim", p, SIZE);
    contents("OFFER ten, undo, reset, reclaim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    p = filled(1);
    offer("OFFER eleven", p, SIZE);
    discard("OFFER eleven, discard", p, SIZE);
    reclaim("OFFER eleven, reclaim", p, SIZE);
    contents("OFFER eleven, reclaim", p, 1);
    VirtualFree(p, 0, MEM_RELEASE);

    map = CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, SIZE, NULL);
    p = (BYTE *)MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, SIZE);
    w = (BYTE *)MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, SIZE);
    fill(p, SIZE, 3);
    reset("SHARED reset", p, p, SIZE);
    fill(w, SIZE, 9);
    undo("SHARED written through the other view, undo", p, p, SIZE);
    contents("SHARED written through the other view, undo", p, 9);
    reset("SHARED reset, written", p, p, SIZE);
    fill(p, SIZE, 3);
    undo("SHARED reset, written, undo", p, p, SIZE);
    discard("SHARED discard", p, SIZE);
    b = *(volatile BYTE *)p;
    *(volatile BYTE *)(p + PAGE) = 0;
    b = *(volatile BYTE *)(w + 2 * PAGE);
    undo("SHARED discard, undo page 0 (read)", p, p, PAGE);
    undo("SHARED discard, undo page 1 (written)", p, p + PAGE, PAGE);
    undo("SHARED discard, undo page 2 (read through the other view)", p, p + 2 * PAGE, PAGE);
    undo("SHARED discard, undo page 3 (left alone)", p, p + 3 * PAGE, PAGE);
    fill(p, SIZE, 3);
    VirtualProtect(p, SIZE, PAGE_READONLY, &old);
    reset("SHARED made read-only, reset", p, p, SIZE);
    undo("SHARED made read-only, undo", p, p, SIZE);
    VirtualProtect(p, SIZE, PAGE_NOACCESS, &old);
    reset("SHARED made no access, reset", p, p, SIZE);
    UnmapViewOfFile(p);
    p = (BYTE *)MapViewOfFile(map, FILE_MAP_READ, 0, 0, SIZE);
    VirtualProtect(p, SIZE, PAGE_WRITECOPY, &old);
    reset("SHARED a read view made copy-on-write, reset", p, p, SIZE);
    UnmapViewOfFile(p);
    UnmapViewOfFile(w);
    CloseHandle(map);
}

static void section_limits(void) {
    BYTE *p = filled(1);
    char what[64];
    int i;
    static const DWORD some[] = {0x40000080, 0x40000020, 0x40000140, 0x80000040, 0x20000040, 0x10000040, 0x08000040, 0x40000001, 0x40000002, 0x40000008, 0xC0000040, 0x40000840};
    for (i = 0; i < (int)(sizeof some / sizeof some[0]); i++) {
        sprintf(what, "PROTECT some %#lx", some[i]);
        valloc(what, p, p, SIZE, MEM_RESET, some[i]);
    }
#ifdef _WIN64
    valloc("LIMIT the last page", NULL, (BYTE *)0x7FFFFFFEF000, PAGE, MEM_RESET, PAGE_READWRITE);
    valloc("LIMIT past the last page", NULL, (BYTE *)0x7FFFFFFEF000, 2 * PAGE, MEM_RESET, PAGE_READWRITE);
    valloc("LIMIT after the last page", NULL, (BYTE *)0x7FFFFFFF0000, PAGE, MEM_RESET, PAGE_READWRITE);
#endif
}

int main(int argc, char **argv) {
    HMODULE k = GetModuleHandleA("kernel32.dll");
    discard_fn = (RangeFn)GetProcAddress(k, "DiscardVirtualMemory");
    reclaim_fn = (RangeFn)GetProcAddress(k, "ReclaimVirtualMemory");
    offer_fn = (OfferFn)GetProcAddress(k, "OfferVirtualMemory");
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("# reset2384 %u-bit\n", (unsigned)(sizeof(void *) * 8));
    if (argc > 1 && argv[1][0] == 'b') {
        section_file();
        section_more();
        section_limits();
        return 0;
    }
    section_offered();
    view_case("paging file", PAGE_READWRITE, FILE_MAP_WRITE, FALSE);
    view_case("paging file read", PAGE_READWRITE, FILE_MAP_READ, FALSE);
    view_case("paging file copy", PAGE_READWRITE, FILE_MAP_COPY, FALSE);
    view_case("file", PAGE_READWRITE, FILE_MAP_WRITE, TRUE);
    view_case("file read", PAGE_READWRITE, FILE_MAP_READ, TRUE);
    view_case("file copy", PAGE_READWRITE, FILE_MAP_COPY, TRUE);
    section_writes();
    section_protect();
    section_low();
    return 0;
}
