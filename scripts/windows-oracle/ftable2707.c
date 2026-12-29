/* The function tables a program adds for code it generates (#2707): which
 * of them RtlLookupFunctionEntry finds after they grow and are deleted, and
 * what the calls answer. .NET 11 deletes its growable tables and frees or
 * uses their memory again while it runs. x64 only.
 *
 * Each case builds its tables anew in one block: the code's "base" is a
 * reserved region, its pages never touched (a lookup reads tables, not
 * code). `find` prints the entry found as its index in the table A, B or
 * C, and the base as "base" or "other". */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef DWORD (NTAPI *ADD)(PVOID *, PRUNTIME_FUNCTION, DWORD, DWORD, ULONG_PTR, ULONG_PTR);
typedef void (NTAPI *GROW)(PVOID, DWORD);
typedef void (NTAPI *DEL)(PVOID);
static ADD add_growable;
static GROW grow;
static DEL delete_growable;

static BYTE *base;
static RUNTIME_FUNCTION a[8], b[8], c[8];

static void fill(RUNTIME_FUNCTION *t, int count, DWORD first, DWORD step, DWORD length)
{
    int i;
    memset(t, 0, 8 * sizeof *t);
    for (i = 0; i < count; i++) {
        t[i].BeginAddress = first + i * step;
        t[i].EndAddress = first + i * step + length;
        t[i].UnwindData = 0x8000; /* even: no indirection */
    }
}

static void find(const char *what, DWORD rva)
{
    DWORD64 at = 0x1111;
    PRUNTIME_FUNCTION f = RtlLookupFunctionEntry((DWORD64)base + rva, &at, NULL);
    printf("%s: %05lx ", what, rva);
    if (!f)
        printf("none\n");
    else {
        const char *which = f >= a && f < a + 8 ? "A" : f >= b && f < b + 8 ? "B" : f >= c && f < c + 8 ? "C" : "?";
        int index = *which == 'A' ? (int)(f - a) : *which == 'B' ? (int)(f - b) : *which == 'C' ? (int)(f - c) : -1;
        printf("%s%d base=%s\n", which, index, at == (DWORD64)base ? "base" : "other");
    }
}

int main(void)
{
    HMODULE nt = GetModuleHandleA("ntdll.dll");
    PVOID h = NULL, h2 = NULL;
    DWORD s;
    add_growable = (ADD)GetProcAddress(nt, "RtlAddGrowableFunctionTable");
    grow = (GROW)GetProcAddress(nt, "RtlGrowFunctionTable");
    delete_growable = (DEL)GetProcAddress(nt, "RtlDeleteGrowableFunctionTable");
    base = VirtualAlloc(NULL, 0x100000, MEM_RESERVE, PAGE_NOACCESS);
    setvbuf(stdout, NULL, _IONBF, 0);

    /* A plain table: found, deleted once, deleted again. */
    fill(a, 3, 0x1000, 0x100, 0x80);
    find("plain before", 0x1010);
    printf("plain add: %d\n", RtlAddFunctionTable(a, 3, (DWORD64)base));
    find("plain", 0x1010);
    find("plain", 0x1090);
    find("plain", 0x1210);
    printf("plain delete: %d\n", RtlDeleteFunctionTable(a));
    find("plain deleted", 0x1010);
    printf("plain delete again: %d\n", RtlDeleteFunctionTable(a));
    printf("never added delete: %d\n", RtlDeleteFunctionTable(b));

    /* Added twice, deleted once and once more. */
    printf("twice add: %d", RtlAddFunctionTable(a, 3, (DWORD64)base));
    printf(" %d\n", RtlAddFunctionTable(a, 3, (DWORD64)base));
    printf("twice delete: %d\n", RtlDeleteFunctionTable(a));
    find("twice deleted once", 0x1010);
    printf("twice delete again: %d\n", RtlDeleteFunctionTable(a));
    find("twice deleted twice", 0x1010);

    /* A growable one: 2 of 5 entries, grown, past its range's end. */
    fill(a, 5, 0x2000, 0x100, 0x80);
    s = add_growable(&h, a, 2, 5, (ULONG_PTR)base, (ULONG_PTR)base + 0x2380);
    printf("growable add: %08lx handle=%s\n", s, h ? "set" : "null");
    find("growable of 2", 0x2110);
    find("growable of 2", 0x2210);
    grow(h, 4);
    find("grown to 4", 0x2210);
    find("grown to 4", 0x2310);
    grow(h, 5);
    find("entry past the range", 0x2410);
    /* By the wrong call: the table's address, then the handle. */
    printf("growable by RtlDeleteFunctionTable(table): %d\n", RtlDeleteFunctionTable(a));
    find("after it", 0x2010);
    /* Its handle deleted once more (round 1 ended here with the code). */
    __try {
        delete_growable(h);
        printf("handle deleted again: returned\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("handle deleted again: raised %08lx\n", GetExceptionCode());
    }
    /* Grown with fewer entries than it has. */
    add_growable(&h, a, 4, 5, (ULONG_PTR)base, (ULONG_PTR)base + 0x8000);
    __try {
        grow(h, 2);
        printf("grow from 4 to 2: returned\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) { /* round 2 ended here with the code */
        printf("grow from 4 to 2: raised %08lx\n", GetExceptionCode());
    }
    find("grown from 4 to 2", 0x2110);
    find("grown from 4 to 2", 0x2210);
    delete_growable(h);
    find("growable deleted", 0x2010);

    /* Two growable ones: the first deleted, the second's handle still its
     * own, and the first's memory used for something else. */
    fill(a, 3, 0x3000, 0x100, 0x80);
    fill(b, 3, 0x4000, 0x100, 0x80);
    add_growable(&h, a, 3, 8, (ULONG_PTR)base, (ULONG_PTR)base + 0x4000);
    add_growable(&h2, b, 1, 8, (ULONG_PTR)base + 0x4000 - 0x4000, (ULONG_PTR)base + 0x8000);
    delete_growable(h);
    fill(a, 3, 0x4000, 0x100, 0x100);
    find("second of two", 0x4010);
    grow(h2, 3);
    find("second of two grown", 0x4210);
    /* The table replaced by a longer one, as .NET does. */
    fill(c, 5, 0x4000, 0x100, 0x80);
    delete_growable(h2);
    add_growable(&h2, c, 5, 8, (ULONG_PTR)base, (ULONG_PTR)base + 0x8000);
    find("replaced", 0x4410);
    find("replaced", 0x4010);
    delete_growable(h2);
    find("replaced deleted", 0x4010);
    return 0;
}
