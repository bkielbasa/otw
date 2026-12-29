/* Placeholders (VirtualAlloc2 MEM_RESERVE_PLACEHOLDER, MEM_REPLACE_PLACEHOLDER,
 * VirtualFree MEM_PRESERVE_PLACEHOLDER, MEM_COALESCE_PLACEHOLDERS), as V8
 * reserves its tables, cages and sandbox with them (#2801, #2048).
 *
 * One line per call: `LABEL: ok=.. err=.. at=..`, addresses as offsets from
 * the block the case works in; `map` lines are VirtualQuery's runs over the
 * block: `offset+size state type allocation-base allocation-protection
 * protection`. No address is printed.
 *
 * cl /nologo /W3 /MT hold2801.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define REPLACE 0x4000
#define HOLD 0x40000
#define COALESCE 0x1
#define PRESERVE 0x2
#define RESERVE_HOLD (MEM_RESERVE | HOLD)

typedef PVOID(WINAPI *Alloc2Fn)(HANDLE, PVOID, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef PVOID(WINAPI *Map3Fn)(HANDLE, HANDLE, PVOID, ULONG64, SIZE_T, ULONG, ULONG, void *, ULONG);
typedef BOOL(WINAPI *Unmap2Fn)(HANDLE, PVOID, ULONG);

static Alloc2Fn alloc2;
static Map3Fn map3;
static Unmap2Fn unmap2;
static char *block; /* what offsets are from */
static HANDLE here;

static void at(const char *p) {
    if (!p) printf(" at=0");
    else if (block && p >= block && p < block + 0x1000000) printf(" at=+%IX", (SIZE_T)(p - block));
    else printf(" at=elsewhere low=%IX", (SIZE_T)p & 0xFFFF);
}

static void map(SIZE_T size) {
    char *p = block;
    printf("  map:");
    while (p < block + size) {
        MEMORY_BASIC_INFORMATION i = {0};
        if (!VirtualQuery(p, &i, sizeof i)) break;
        SIZE_T run = i.RegionSize;
        if (i.State == MEM_FREE) {
            if (p + run > block + size) run = block + size - p;
            printf(" [%IX+%IX free]", (SIZE_T)(p - block), run);
        } else {
            printf(" [%IX+%IX %lX %lX base=%IX ap=%lX p=%lX]", (SIZE_T)(p - block), run, i.State, i.Type,
                   (SIZE_T)((char *)i.AllocationBase - block), i.AllocationProtect, i.Protect);
        }
        p += i.RegionSize;
    }
    printf("\n");
}

static char *take(const char *label, void *address, SIZE_T size, ULONG type, ULONG protect) {
    SetLastError(57005);
    char *p = alloc2(here, address, size, type, protect, NULL, 0);
    DWORD error = GetLastError();
    printf("%s: ok=%d err=%lu", label, p != NULL, error);
    at(p);
    printf("\n");
    return p;
}

static char *plain(const char *label, void *address, SIZE_T size, ULONG type, ULONG protect) {
    SetLastError(57005);
    char *p = VirtualAlloc(address, size, type, protect);
    DWORD error = GetLastError();
    printf("%s: ok=%d err=%lu", label, p != NULL, error);
    at(p);
    printf("\n");
    return p;
}

static BOOL drop(const char *label, void *address, SIZE_T size, ULONG type) {
    SetLastError(57005);
    BOOL ok = VirtualFree(address, size, type);
    printf("%s: ok=%d err=%lu\n", label, ok, GetLastError());
    return ok;
}

static char *view(const char *label, HANDLE section, void *address, ULONG64 offset, SIZE_T size, ULONG type, ULONG protect) {
    SetLastError(57005);
    char *p = map3(section, here, address, offset, size, type, protect, NULL, 0);
    DWORD error = GetLastError();
    printf("%s: ok=%d err=%lu", label, p != NULL, error);
    at(p);
    printf("\n");
    return p;
}

static BOOL unview(const char *label, void *address, ULONG flags) {
    SetLastError(57005);
    BOOL ok = unmap2(here, address, flags);
    printf("%s: ok=%d err=%lu\n", label, ok, GetLastError());
    return ok;
}

/* A fresh placeholder of `size` as the block. */
static void hold(SIZE_T size) {
    block = alloc2(here, NULL, size, RESERVE_HOLD, PAGE_NOACCESS, NULL, 0);
    if (!block) printf("no placeholder: %lu\n", GetLastError());
}

/* Everything in [block, +size) freed, whatever it is. */
static void clear(SIZE_T size) {
    char *p = block;
    while (p < block + size) {
        MEMORY_BASIC_INFORMATION i = {0};
        if (!VirtualQuery(p, &i, sizeof i)) break;
        char *next = (char *)i.BaseAddress + i.RegionSize;
        if (i.State != MEM_FREE) {
            if (i.Type == MEM_MAPPED) UnmapViewOfFile(i.AllocationBase);
            else VirtualFree(i.AllocationBase, 0, MEM_RELEASE);
        }
        p = next;
    }
    block = NULL;
}

static void making(void) {
    char *p;
    printf("== making\n");
    static const struct { const char *label; SIZE_T size; ULONG type, protect; } cases[] = {
        {"reserve hold noaccess", 0x20000, RESERVE_HOLD, PAGE_NOACCESS},
        {"reserve hold readwrite", 0x20000, RESERVE_HOLD, PAGE_READWRITE},
        {"reserve hold execute-readwrite", 0x20000, RESERVE_HOLD, PAGE_EXECUTE_READWRITE},
        {"reserve hold protect 0", 0x20000, RESERVE_HOLD, 0},
        {"hold without reserve", 0x20000, HOLD, PAGE_NOACCESS},
        {"reserve hold commit", 0x20000, RESERVE_HOLD | MEM_COMMIT, PAGE_NOACCESS},
        {"reserve hold replace", 0x20000, RESERVE_HOLD | REPLACE, PAGE_NOACCESS},
        {"reserve hold top-down", 0x20000, RESERVE_HOLD | MEM_TOP_DOWN, PAGE_NOACCESS},
        {"reserve hold write-watch", 0x20000, RESERVE_HOLD | MEM_WRITE_WATCH, PAGE_NOACCESS},
        {"reserve hold size 0", 0, RESERVE_HOLD, PAGE_NOACCESS},
        {"reserve hold size 0x1234", 0x1234, RESERVE_HOLD, PAGE_NOACCESS},
        {"reserve replace nowhere", 0x20000, MEM_RESERVE | REPLACE, PAGE_NOACCESS},
    };
    for (int i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        block = NULL;
        p = take(cases[i].label, NULL, cases[i].size, cases[i].type, cases[i].protect);
        if (p) {
            block = p;
            map(0x20000);
            VirtualFree(p, 0, MEM_RELEASE);
        }
    }
    block = NULL;
    p = plain("VirtualAlloc reserve hold", NULL, 0x20000, RESERVE_HOLD, PAGE_NOACCESS);
    if (p) VirtualFree(p, 0, MEM_RELEASE);
    /* At an address of one's own, on 64 KiB and not. */
    hold(0x100000);
    p = block;
    VirtualFree(p, 0, MEM_RELEASE);
    take("reserve hold at a free address", p + 0x10000, 0x20000, RESERVE_HOLD, PAGE_NOACCESS);
    take("reserve hold at a free address, not on 64K", p + 0x51000, 0x10000, RESERVE_HOLD, PAGE_NOACCESS);
    take("reserve hold where one is", p + 0x10000, 0x20000, RESERVE_HOLD, PAGE_NOACCESS);
    map(0x100000);
    clear(0x100000);
    /* An alignment, as V8 asks. */
    MEM_ADDRESS_REQUIREMENTS wanted = {0};
    MEM_EXTENDED_PARAMETER parameter = {0};
    wanted.Alignment = 0x1000000;
    parameter.Type = MemExtendedParameterAddressRequirements;
    parameter.Pointer = &wanted;
    p = alloc2(here, NULL, 0x20000, RESERVE_HOLD, PAGE_NOACCESS, &parameter, 1);
    printf("reserve hold aligned to 16M: ok=%d aligned=%d\n", p != NULL, ((SIZE_T)p & 0xFFFFFF) == 0);
    if (p) VirtualFree(p, 0, MEM_RELEASE);
    if (sizeof(void *) == 8) {
        SIZE_T tib = (SIZE_T)1 << 40;
        wanted.Alignment = (SIZE_T)1 << 32;
        p = alloc2(here, NULL, tib, RESERVE_HOLD, PAGE_NOACCESS, &parameter, 1);
        printf("reserve hold 1T aligned to 4G: ok=%d err=%lu aligned=%d\n", p != NULL, p ? 0 : GetLastError(), ((SIZE_T)p & 0xFFFFFFFF) == 0);
        if (p) VirtualFree(p, 0, MEM_RELEASE);
    }
}

static void touching(void) {
    printf("== using a placeholder as memory\n");
    hold(0x40000);
    DWORD old = 0;
    plain("VirtualAlloc commit in it", block, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    plain("VirtualAlloc reserve in it", block, 0x10000, MEM_RESERVE, PAGE_READWRITE);
    plain("VirtualAlloc reserve commit replace", block, 0x40000, MEM_RESERVE | MEM_COMMIT | REPLACE, PAGE_READWRITE);
    take("VirtualAlloc2 commit in it", block, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    take("VirtualAlloc2 commit replace", block, 0x40000, MEM_COMMIT | REPLACE, PAGE_READWRITE);
    take("VirtualAlloc2 replace alone", block, 0x40000, REPLACE, PAGE_READWRITE);
    SetLastError(57005);
    printf("VirtualProtect: ok=%d", VirtualProtect(block, 0x1000, PAGE_READWRITE, &old));
    printf(" err=%lu\n", GetLastError());
    drop("decommit", block, 0x1000, MEM_DECOMMIT);
    drop("decommit all", block, 0, MEM_DECOMMIT);
    drop("release a part", block, 0x10000, MEM_RELEASE);
    drop("release from the middle", block + 0x10000, 0, MEM_RELEASE);
    map(0x40000);
    drop("release", block, 0, MEM_RELEASE);
    map(0x40000);
    clear(0x40000);
}

static void replacing(void) {
    char *p;
    printf("== replacing\n");
    hold(0x40000);
    take("a part at its start", block, 0x10000, MEM_RESERVE | REPLACE, PAGE_READWRITE);
    take("a part inside", block + 0x10000, 0x10000, MEM_RESERVE | REPLACE, PAGE_READWRITE);
    take("more than it", block, 0x50000, MEM_RESERVE | REPLACE, PAGE_READWRITE);
    take("not on a page", block + 0x10, 0x40000, MEM_RESERVE | REPLACE, PAGE_READWRITE);
    take("size not whole pages", block, 0x3FFF0, MEM_RESERVE | REPLACE, PAGE_READWRITE);
    map(0x40000);
    clear(0x40000);
    hold(0x40000);
    take("reserve", block, 0x40000, MEM_RESERVE | REPLACE, PAGE_NOACCESS);
    map(0x40000);
    take("again", block, 0x40000, MEM_RESERVE | REPLACE, PAGE_READWRITE);
    plain("commit in it", block + 0x3000, 0x2000, MEM_COMMIT, PAGE_READWRITE);
    memset(block + 0x3000, 0x5A, 0x2000);
    map(0x40000);
    drop("decommit in it", block + 0x3000, 0x1000, MEM_DECOMMIT);
    map(0x40000);
    drop("preserve a part", block, 0x10000, MEM_RELEASE | PRESERVE);
    map(0x40000);
    drop("preserve all", block, 0x40000, MEM_RELEASE | PRESERVE);
    map(0x40000);
    clear(0x40000);
    hold(0x40000);
    take("reserve commit", block, 0x40000, MEM_RESERVE | MEM_COMMIT | REPLACE, PAGE_READWRITE);
    map(0x40000);
    memset(block, 0x5A, 0x40000);
    drop("preserve all, size 0", block, 0, MEM_RELEASE | PRESERVE);
    map(0x40000);
    drop("preserve without release", block, 0x40000, PRESERVE);
    drop("decommit preserve", block, 0x40000, MEM_DECOMMIT | PRESERVE);
    drop("preserve all, whole", block, 0x40000, MEM_RELEASE | PRESERVE);
    p = take("commit again", block, 0x40000, MEM_RESERVE | MEM_COMMIT | REPLACE, PAGE_READWRITE);
    if (p) printf("reads %02X\n", (unsigned char)p[0x1000]);
    drop("release", block, 0, MEM_RELEASE);
    map(0x40000);
    clear(0x40000);
    /* An allocation that replaced nothing. */
    block = VirtualAlloc(NULL, 0x40000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    drop("a plain allocation: preserve a part", block, 0x10000, MEM_RELEASE | PRESERVE);
    map(0x40000);
    drop("a plain allocation: preserve the middle", block + 0x20000, 0x10000, MEM_RELEASE | PRESERVE);
    map(0x40000);
    drop("a plain allocation: preserve all", block, 0x40000, MEM_RELEASE | PRESERVE);
    map(0x40000);
    clear(0x40000);
    drop("preserve at a free address", (void *)(SIZE_T)0x7FFD0000, 0x10000, MEM_RELEASE | PRESERVE);
}

static void splitting(void) {
    printf("== splitting\n");
    hold(0x100000);
    drop("the middle", block + 0x40000, 0x20000, MEM_RELEASE | PRESERVE);
    map(0x100000);
    drop("the start", block, 0x10000, MEM_RELEASE | PRESERVE);
    drop("the end", block + 0xF0000, 0x10000, MEM_RELEASE | PRESERVE);
    map(0x100000);
    drop("all of one", block, 0x10000, MEM_RELEASE | PRESERVE);
    drop("across two", block, 0x20000, MEM_RELEASE | PRESERVE);
    drop("past its end", block + 0x50000, 0x20000, MEM_RELEASE | PRESERVE);
    drop("size 0", block + 0x40000, 0, MEM_RELEASE | PRESERVE);
    drop("one page inside", block + 0x72000, 0x1000, MEM_RELEASE | PRESERVE);
    map(0x100000);
    drop("not on a page", block + 0x80010, 0x1000, MEM_RELEASE | PRESERVE);
    map(0x100000);
    drop("size not whole pages", block + 0xA0000, 0x1010, MEM_RELEASE | PRESERVE);
    map(0x100000);
    take("one page replaced", block + 0x72000, 0x1000, MEM_RESERVE | MEM_COMMIT | REPLACE, PAGE_READWRITE);
    take("one replaced", block + 0x40000, 0x20000, MEM_RESERVE | REPLACE, PAGE_READWRITE);
    map(0x100000);
    drop("release one", block, 0, MEM_RELEASE);
    map(0x100000);
    clear(0x100000);
}

static void coalescing(void) {
    printf("== coalescing\n");
    hold(0x40000);
    for (int i = 0; i < 3; i++) VirtualFree(block + i * 0x10000, 0x10000, MEM_RELEASE | PRESERVE);
    map(0x40000);
    drop("one alone", block, 0x10000, MEM_RELEASE | COALESCE);
    drop("one and a half", block, 0x18000, MEM_RELEASE | COALESCE);
    drop("from inside one", block + 0x8000, 0x18000, MEM_RELEASE | COALESCE);
    drop("size 0", block, 0, MEM_RELEASE | COALESCE);
    drop("two", block, 0x20000, MEM_RELEASE | COALESCE);
    map(0x40000);
    drop("coalesce and preserve", block, 0x40000, MEM_RELEASE | COALESCE | PRESERVE);
    drop("coalesce without release", block, 0x40000, COALESCE);
    drop("past the end", block, 0x50000, MEM_RELEASE | COALESCE);
    take("the third replaced", block + 0x20000, 0x10000, MEM_RESERVE | MEM_COMMIT | REPLACE, PAGE_READWRITE);
    drop("over an allocation", block, 0x40000, MEM_RELEASE | COALESCE);
    map(0x40000);
    drop("the third back", block + 0x20000, 0x10000, MEM_RELEASE | PRESERVE);
    drop("all", block, 0x40000, MEM_RELEASE | COALESCE);
    map(0x40000);
    clear(0x40000);
    /* Two reserved apart, side by side. */
    hold(0x40000);
    char *p = block;
    VirtualFree(p, 0, MEM_RELEASE);
    take("one of its own", p, 0x10000, RESERVE_HOLD, PAGE_NOACCESS);
    block = p;
    take("another after it", p + 0x10000, 0x10000, RESERVE_HOLD, PAGE_NOACCESS);
    drop("both", p, 0x20000, MEM_RELEASE | COALESCE);
    map(0x40000);
    clear(0x40000);
}

static void views(void) {
    printf("== views\n");
    HANDLE section = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x40000, NULL);
    hold(0x40000);
    view("a part of the placeholder", section, block, 0, 0x10000, REPLACE, PAGE_READWRITE);
    view("more than it", section, block + 0x10000, 0, 0x40000, REPLACE, PAGE_READWRITE);
    drop("split off a page inside", block + 0x13000, 0x1000, MEM_RELEASE | PRESERVE);
    view("one page at 0x13000", section, block + 0x13000, 0, 0x1000, REPLACE, PAGE_READWRITE);
    drop("split off 64K", block + 0x20000, 0x10000, MEM_RELEASE | PRESERVE);
    view("64K at offset 64K", section, block + 0x20000, 0x10000, 0x10000, REPLACE, PAGE_READWRITE);
    map(0x40000);
    view("one page at offset 0x1000", section, block, 0x1000, 0x13000, REPLACE, PAGE_READWRITE);
    map(0x40000);
    drop("VirtualFree release of a view", block + 0x20000, 0, MEM_RELEASE);
    drop("VirtualFree preserve of a view", block + 0x20000, 0x10000, MEM_RELEASE | PRESERVE);
    drop("coalesce over views", block, 0x40000, MEM_RELEASE | COALESCE);
    unview("unmap preserve from inside", block + 0x21000, PRESERVE);
    map(0x40000);
    unview("unmap a placeholder", block + 0x20000, 0);
    unview("unmap preserve a placeholder", block + 0x20000, PRESERVE);
    unview("unmap preserve", block + 0x13000, PRESERVE);
    unview("unmap preserve at the start", block, PRESERVE);
    drop("coalesce", block, 0x40000, MEM_RELEASE | COALESCE);
    map(0x40000);
    char *p = view("all of it", section, block, 0, 0x40000, REPLACE, PAGE_READONLY);
    unview("unmap flags 3", p, 3);
    unview("unmap flags 4", p, 4);
    unview("unmap, not preserving", p, 0);
    map(0x40000);
    clear(0x40000);
    block = MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, 0);
    unview("a plain view, preserving", block, PRESERVE);
    map(0x40000);
    clear(0x40000);
    hold(0x40000);
    view("copy on write", section, block, 0, 0x40000, REPLACE, PAGE_WRITECOPY);
    map(0x40000);
    clear(0x40000);
    hold(0x40000);
    view("size 0", section, block, 0, 0, REPLACE, PAGE_READWRITE);
    map(0x40000);
    clear(0x40000);
    CloseHandle(section);
}

int main(void) {
    HMODULE base = GetModuleHandleA("kernelbase.dll");
    here = GetCurrentProcess();
    alloc2 = (Alloc2Fn)GetProcAddress(base, "VirtualAlloc2");
    map3 = (Map3Fn)GetProcAddress(base, "MapViewOfFile3");
    unmap2 = (Unmap2Fn)GetProcAddress(base, "UnmapViewOfFile2");
    if (!alloc2 || !map3 || !unmap2) {
        printf("not there\n");
        return 1;
    }
    making();
    touching();
    replacing();
    splitting();
    coalescing();
    views();
    return 0;
}
