/* How a 64-bit process's address space answers V8's reservations (#1995):
 * where VirtualAlloc(NULL) puts reservations of 64 KiB to 1 TiB (above
 * 4 GiB or not, their alignment), whether an address asked for is honoured
 * (rounded, taken, past the top), VirtualAlloc2's alignment requirements,
 * VirtualQuery of free, reserved and out-of-range addresses, VirtualFree's
 * refusals, and placeholders (split, replace, back, coalesce). Addresses that
 * Windows randomises are printed as facts (above 4 GiB, aligned to what). */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#ifndef MEM_RESERVE_PLACEHOLDER
#define MEM_RESERVE_PLACEHOLDER 0x00040000
#define MEM_REPLACE_PLACEHOLDER 0x00004000
#define MEM_PRESERVE_PLACEHOLDER 0x00000002
#define MEM_COALESCE_PLACEHOLDERS 0x00000001
#endif

typedef PVOID(WINAPI *VirtualAlloc2Fn)(HANDLE, PVOID, SIZE_T, ULONG, ULONG, MEM_EXTENDED_PARAMETER *, ULONG);
static VirtualAlloc2Fn alloc2;

static unsigned alignment_of(ULONG_PTR a)
{
    unsigned bits = 0;
    if (a == 0)
        return 64;
    while (!(a & 1)) {
        a >>= 1;
        bits++;
    }
    return bits;
}

static void fact(const char *what, void *p)
{
    ULONG_PTR a = (ULONG_PTR)p;
    printf("%s: ok=%d error=%lu above4g=%d align_log2=%u below47=%d raw=%p\n", what, p != NULL, p ? 0 : GetLastError(),
           a >= 0x100000000ull, alignment_of(a), a < 0x800000000000ull, p);
}

static void query(const char *what, void *at)
{
    MEMORY_BASIC_INFORMATION m;
    SIZE_T n;
    SetLastError(0);
    n = VirtualQuery(at, &m, sizeof m);
    if (n == 0) {
        printf("query %s: 0 error=%lu\n", what, GetLastError());
        return;
    }
    printf("query %s: n=%zu base-at=%lld allocbase=%s allocprot=%lx size=%llx state=%lx prot=%lx type=%lx\n", what, n,
           (long long)((char *)m.BaseAddress - (char *)at), m.AllocationBase == NULL ? "null" : "set", m.AllocationProtect,
           (unsigned long long)m.RegionSize, m.State, m.Protect, m.Type);
}

/* A free run of `size` bytes at a 47-bit address from `start` up (the
 * trace's fixed cage base), found by walking VirtualQuery. */
static char *free_high(ULONG_PTR start, SIZE_T size)
{
    ULONG_PTR at = start;
    MEMORY_BASIC_INFORMATION m;
    for (int i = 0; i < 4096; i++) {
        if (!VirtualQuery((void *)at, &m, sizeof m))
            return NULL;
        if (m.State == MEM_FREE && (ULONG_PTR)m.BaseAddress + m.RegionSize >= at + size)
            return (char *)at;
        at = ((ULONG_PTR)m.BaseAddress + m.RegionSize + 0xFFFF) & ~(ULONG_PTR)0xFFFF;
    }
    return NULL;
}

static void *requirements(SIZE_T size, ULONG_PTR lowest, ULONG_PTR highest, SIZE_T alignment, ULONG kind)
{
    MEM_ADDRESS_REQUIREMENTS r = {0};
    MEM_EXTENDED_PARAMETER p = {0};
    r.LowestStartingAddress = (PVOID)lowest;
    r.HighestEndingAddress = (PVOID)highest;
    r.Alignment = alignment;
    p.Type = MemExtendedParameterAddressRequirements;
    p.Pointer = &r;
    SetLastError(0);
    return alloc2(GetCurrentProcess(), NULL, size, kind, PAGE_NOACCESS, &p, 1);
}

static void freed(const char *what, BOOL ok)
{
    printf("free %s: %d error=%lu\n", what, ok, ok ? 0 : GetLastError());
}

int main(void)
{
    static const struct { const char *name; SIZE_T size; } sizes[] = {
        {"64k", 0x10000}, {"1m", 0x100000}, {"128m", 0x8000000}, {"512m", 0x20000000},
        {"4g", 0x100000000ull}, {"8g", 0x200000000ull}, {"64g", 0x1000000000ull}, {"1t", 0x10000000000ull},
    };
    HMODULE kb = GetModuleHandleA("kernelbase.dll");
    char *base, *at;
    void *p, *q;
    alloc2 = (VirtualAlloc2Fn)GetProcAddress(kb, "VirtualAlloc2");
    printf("exports VirtualAlloc2=%d MapViewOfFile3=%d UnmapViewOfFile2=%d\n", alloc2 != NULL,
           GetProcAddress(kb, "MapViewOfFile3") != NULL, GetProcAddress(kb, "UnmapViewOfFile2") != NULL);

    /* A. Where reservations go when no address is asked for. */
    for (int i = 0; i < 8; i++) {
        char what[64];
        SetLastError(0);
        p = VirtualAlloc(NULL, sizes[i].size, MEM_RESERVE, PAGE_NOACCESS);
        sprintf(what, "null %s", sizes[i].name);
        fact(what, p);
        SetLastError(0);
        q = VirtualAlloc(NULL, sizes[i].size, MEM_RESERVE | MEM_TOP_DOWN, PAGE_NOACCESS);
        sprintf(what, "topdown %s", sizes[i].name);
        fact(what, q);
        if (i == 4 && p && q)
            printf("null 4g below topdown 4g=%d\n", (ULONG_PTR)p < (ULONG_PTR)q);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        if (q)
            VirtualFree(q, 0, MEM_RELEASE);
    }
    SetLastError(0);
    p = VirtualAlloc(NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    fact("null 64k commit readwrite", p);
    VirtualFree(p, 0, MEM_RELEASE);
    SetLastError(0);
    fact("null 128t", VirtualAlloc(NULL, 0x800000000000ull, MEM_RESERVE, PAGE_NOACCESS));
    SetLastError(0);
    fact("null 0", VirtualAlloc(NULL, 0, MEM_RESERVE, PAGE_NOACCESS));

    /* B. An address asked for. */
    base = free_high(0x3e6134900000ull, 0x400000000ull);
    printf("free run near the cage base found=%d\n", base != NULL);
    if (base) {
        SetLastError(0);
        p = VirtualAlloc(base, 0x200000000ull, MEM_RESERVE, PAGE_NOACCESS);
        printf("fixed 8g: same=%d error=%lu\n", p == base, p ? 0 : GetLastError());
        query("inside fixed 8g", base + 0x123456);
        query("at fixed 8g end", base + 0x200000000ull);
        SetLastError(0);
        q = VirtualAlloc(base + 0x10000, 0x10000, MEM_RESERVE, PAGE_NOACCESS);
        printf("taken: null=%d error=%lu\n", q == NULL, q ? 0 : GetLastError());
        SetLastError(0);
        q = VirtualAlloc(base + 0x1FFFF0000ull, 0x20000, MEM_RESERVE, PAGE_NOACCESS);
        printf("overlapping the end: null=%d error=%lu\n", q == NULL, q ? 0 : GetLastError());
        SetLastError(0);
        q = VirtualAlloc(base + 0x10000, 0x10000, MEM_COMMIT, PAGE_READWRITE);
        printf("commit inside: same=%d error=%lu\n", q == base + 0x10000, q ? 0 : GetLastError());
        query("committed page", base + 0x10000);
        query("after committed page", base + 0x20000);
        SetLastError(0);
        q = VirtualAlloc(base + 0x10000, 0x10000, MEM_RESERVE, PAGE_NOACCESS);
        printf("reserve over committed: null=%d error=%lu\n", q == NULL, q ? 0 : GetLastError());
        SetLastError(0);
        freed("release with size", VirtualFree(base, 0x10000, MEM_RELEASE));
        SetLastError(0);
        freed("release not at base", VirtualFree(base + 0x10000, 0, MEM_RELEASE));
        SetLastError(0);
        freed("decommit reserved-only", VirtualFree(base + 0x100000, 0x10000, MEM_DECOMMIT));
        /* Written, decommitted, committed again: what it reads (PartitionAlloc
         * and V8 decommit and recommit their pages). */
        memset(base + 0x10000, 0xAB, 0x10000);
        freed("decommit written", VirtualFree(base + 0x18000, 0x2000, MEM_DECOMMIT));
        query("decommitted page", base + 0x18000);
        q = VirtualAlloc(base + 0x18000, 0x2000, MEM_COMMIT, PAGE_READWRITE);
        printf("recommit: same=%d first=%02x last=%02x before=%02x after=%02x\n", q == base + 0x18000, (unsigned char)base[0x18000],
               (unsigned char)base[0x19FFF], (unsigned char)base[0x17FFF], (unsigned char)base[0x1A000]);
        SetLastError(0);
        freed("release", VirtualFree(base, 0, MEM_RELEASE));
        SetLastError(0);
        freed("release again", VirtualFree(base, 0, MEM_RELEASE));
        query("released fixed 8g", base + 0x123456);
        SetLastError(0);
        p = VirtualAlloc(base + 0x1234, 0x10000, MEM_RESERVE, PAGE_NOACCESS);
        printf("unaligned reserve: rounded-down=%d offset=%lld error=%lu\n", p == base, p ? (long long)((char *)p - base) : -1,
               p ? 0 : GetLastError());
        query("unaligned reserve's region", base);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        SetLastError(0);
        p = VirtualAlloc(base + 0xF000, 0x2000, MEM_RESERVE, PAGE_NOACCESS);
        printf("reserve across 64k: same-as-base=%d error=%lu\n", p == base, p ? 0 : GetLastError());
        query("reserve across 64k's region", base);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        SetLastError(0);
        p = VirtualAlloc(base + 0x1234, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        printf("unaligned reserve+commit: same=%d error=%lu\n", p == base, p ? 0 : GetLastError());
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        SetLastError(0);
        p = VirtualAlloc(base, 0x10000, MEM_COMMIT, PAGE_READWRITE);
        printf("commit of free: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
    }
    SetLastError(0);
    p = VirtualAlloc((void *)0x7FFFFFF00000ull, 0x200000, MEM_RESERVE, PAGE_NOACCESS);
    printf("past the top: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
    SetLastError(0);
    p = VirtualAlloc((void *)0x800000000000ull, 0x10000, MEM_RESERVE, PAGE_NOACCESS);
    printf("at 2^47: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
    SetLastError(0);
    p = VirtualAlloc((void *)0x8000, 0x10000, MEM_RESERVE, PAGE_NOACCESS);
    printf("below 64k: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
    query("free high", (void *)0x3e6134900000ull);
    query("top page", (void *)0x7FFFFFFE0000ull);
    query("past the top", (void *)0x7FFFFFFF0000ull);
    query("2^47", (void *)0x800000000000ull);
    query("zero", (void *)0);

    /* C. VirtualAlloc2's requirements. */
    if (alloc2) {
        p = requirements(0x100000000ull, 0, 0, 0x100000000ull, MEM_RESERVE);
        fact("align 4g size 4g", p);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        p = requirements(0x20000000, 0, 0, 0x40000, MEM_RESERVE);
        fact("align 256k size 512m", p);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        p = requirements(0x10000, 0x100000000ull, 0, 0, MEM_RESERVE);
        fact("lowest 4g", p);
        printf("lowest 4g at 4g=%d\n", p == (void *)0x100000000ull);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        p = requirements(0x10000, 0, 0x7FFFFFFF, 0, MEM_RESERVE);
        fact("highest 2g", p);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        SetLastError(0);
        p = alloc2(NULL, NULL, 0x10000, MEM_RESERVE, PAGE_NOACCESS, NULL, 0);
        fact("null process", p);
        if (p)
            VirtualFree(p, 0, MEM_RELEASE);
        if (base) {
            SetLastError(0);
            p = alloc2(GetCurrentProcess(), base, 0x200000000ull, MEM_RESERVE, PAGE_NOACCESS, NULL, 0);
            printf("alloc2 fixed 8g: same=%d error=%lu\n", p == base, p ? 0 : GetLastError());
            if (p)
                VirtualFree(p, 0, MEM_RELEASE);
        }

        /* F. Placeholders. */
        SetLastError(0);
        at = alloc2(GetCurrentProcess(), NULL, 0x100000, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, NULL, 0);
        fact("placeholder 1m", at);
        if (at) {
            query("placeholder", at + 0x40000);
            SetLastError(0);
            p = alloc2(GetCurrentProcess(), NULL, 0x100000, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_READWRITE, NULL, 0);
            printf("placeholder readwrite: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
            if (p)
                VirtualFree(p, 0, MEM_RELEASE);
            SetLastError(0);
            p = alloc2(GetCurrentProcess(), NULL, 0x100000, MEM_RESERVE | MEM_COMMIT | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, NULL, 0);
            printf("placeholder committed: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
            SetLastError(0);
            p = VirtualAlloc(at + 0x40000, 0x10000, MEM_COMMIT, PAGE_READWRITE);
            printf("commit in placeholder: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
            SetLastError(0);
            freed("split middle", VirtualFree(at + 0x40000, 0x40000, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
            query("split first", at);
            query("split middle", at + 0x40000);
            query("split last", at + 0x80000);
            SetLastError(0);
            freed("split whole", VirtualFree(at + 0x40000, 0x40000, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
            SetLastError(0);
            freed("split unaligned", VirtualFree(at + 0x1000, 0x1000, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
            SetLastError(0);
            p = alloc2(GetCurrentProcess(), at + 0x40000, 0x20000, MEM_RESERVE | MEM_REPLACE_PLACEHOLDER, PAGE_READWRITE, NULL, 0);
            printf("replace part: null=%d error=%lu\n", p == NULL, p ? 0 : GetLastError());
            SetLastError(0);
            p = alloc2(GetCurrentProcess(), at + 0x40000, 0x40000, MEM_RESERVE | MEM_REPLACE_PLACEHOLDER, PAGE_READWRITE, NULL, 0);
            printf("replace whole: same=%d error=%lu\n", p == at + 0x40000, p ? 0 : GetLastError());
            query("replaced", at + 0x40000);
            SetLastError(0);
            p = VirtualAlloc(at + 0x40000, 0x10000, MEM_COMMIT, PAGE_READWRITE);
            printf("commit in replaced: same=%d error=%lu\n", p == at + 0x40000, p ? 0 : GetLastError());
            SetLastError(0);
            p = alloc2(GetCurrentProcess(), at + 0x80000, 0x80000, MEM_RESERVE | MEM_COMMIT | MEM_REPLACE_PLACEHOLDER, PAGE_READWRITE, NULL, 0);
            printf("replace with commit: same=%d error=%lu\n", p == at + 0x80000, p ? 0 : GetLastError());
            query("replaced committed", at + 0x80000);
            SetLastError(0);
            freed("coalesce across a replaced", VirtualFree(at, 0x100000, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS));
            SetLastError(0);
            freed("back to placeholder", VirtualFree(at + 0x40000, 0x40000, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
            query("back", at + 0x40000);
            SetLastError(0);
            freed("back size 0", VirtualFree(at + 0x80000, 0, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
            SetLastError(0);
            freed("back to placeholder 2", VirtualFree(at + 0x80000, 0x80000, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
            SetLastError(0);
            freed("coalesce part", VirtualFree(at, 0x80000, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS));
            query("coalesced part", at);
            SetLastError(0);
            freed("coalesce", VirtualFree(at, 0x100000, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS));
            query("coalesced", at + 0x40000);
            SetLastError(0);
            freed("coalesce size 0", VirtualFree(at, 0, MEM_RELEASE | MEM_COALESCE_PLACEHOLDERS));
            SetLastError(0);
            freed("release placeholder", VirtualFree(at, 0, MEM_RELEASE));
            query("released placeholder", at);
        }
        /* A normal reservation is no placeholder. */
        at = VirtualAlloc(NULL, 0x100000, MEM_RESERVE, PAGE_NOACCESS);
        SetLastError(0);
        freed("split a normal reservation", VirtualFree(at + 0x40000, 0x40000, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
        SetLastError(0);
        freed("release normal with preserve size 0", VirtualFree(at, 0, MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER));
        SetLastError(0);
        freed("release normal", VirtualFree(at, 0, MEM_RELEASE));
    }
    return 0;
}
