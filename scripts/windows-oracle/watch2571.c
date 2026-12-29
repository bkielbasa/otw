/*
 * watch2571.c: what kern2260.c's section `watch` left open about memory
 * whose writes are watched (#2571): MEM_RESET, discarding, offering and
 * committing it again, writes that fault, locking, the system's writes
 * across pages and the failed ones, GetWriteWatch's own array in the
 * watched memory, ranges over two reservations or past the address space,
 * which of two wrong arguments is reported, the kinds VirtualAlloc takes
 * inside a reservation, and memory above 4 GiB.
 *
 *   cl /nologo /W3 /MT watch2571.c
 *
 * One line per call: its answer, the last error (0xBEEF set before) and
 * the pages reported, as page numbers from the start of the allocation.
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>

typedef unsigned char u8;

#define WATCH 0x200000
#define SIZE 0x10000

static u8 *p;

static UINT ask(const char *name, u8 *base, void *at, SIZE_T size, DWORD flags)
{
    static PVOID pages[64];
    ULONG_PTR n = 64, i;
    DWORD granularity = 0xBEEF, error;
    UINT r;
    SetLastError(0xBEEF);
    r = GetWriteWatch(flags, at, size, pages, &n, &granularity);
    error = GetLastError();
    printf("%s: %X error %lu count %lu pages", name, r, error, (DWORD)n);
    if (r == 0) for (i = 0; i < n; i++) printf(" %ld", (LONG)(((u8 *)pages[i] - base) / 0x1000));
    printf("\n");
    return r;
}

static void all(const char *name) { ask(name, p, p, SIZE, WRITE_WATCH_FLAG_RESET); }

static void result(const char *name, BOOL ok)
{
    DWORD error = GetLastError();
    printf("%s: %d error %lu\n", name, ok != 0, error);
}

static void valloc(const char *name, void *at, SIZE_T size, DWORD kind, DWORD protect)
{
    void *q;
    SetLastError(0xBEEF);
    q = VirtualAlloc(at, size, kind, protect);
    result(name, q != NULL);
    if (q && at == NULL) VirtualFree(q, 0, MEM_RELEASE);
}

static int faulting(volatile u8 *at)
{
    __try { *at = 1; return 0; }
    __except (EXCEPTION_EXECUTE_HANDLER) { return 1; }
}

int main(void)
{
    char folder[MAX_PATH], path[MAX_PATH];
    u8 *q, *plain;
    HANDLE f;
    DWORD got, old, granularity;
    ULONG_PTR n;
    PVOID one[4];
    LONG found;
    UINT r;
    setvbuf(stdout, NULL, _IONBF, 0);
    GetTempPathA(MAX_PATH, folder);
    GetTempFileNameA(folder, "ww", 0, path);
    p = VirtualAlloc(NULL, SIZE, MEM_RESERVE | MEM_COMMIT | WATCH, PAGE_READWRITE);
    plain = VirtualAlloc(NULL, SIZE, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);

    /* What gives a page's contents up. */
    p[0x1000] = 1; p[0x2000] = 1; p[0x3000] = 1;
    SetLastError(0xBEEF); result("reset", VirtualAlloc(p + 0x1000, 0x1000, MEM_RESET, PAGE_READWRITE) != NULL);
    all("after reset");
    p[0x1000] = 1; VirtualAlloc(p + 0x1000, 0x1000, MEM_RESET, PAGE_READWRITE);
    SetLastError(0xBEEF); result("undo", VirtualAlloc(p + 0x1000, 0x1000, MEM_RESET_UNDO, PAGE_READWRITE) != NULL);
    all("after undo");
    p[0x1000] = 1; p[0x2000] = 1; p[0x3000] = 1;
    printf("discard: %lu\n", DiscardVirtualMemory(p + 0x2000, 0x1000));
    all("after discard");
    printf("discard clean: %lu\n", DiscardVirtualMemory(p + 0x5000, 0x1000));
    all("after discard clean");
    p[0x1000] = 1; p[0x2000] = 1;
    printf("offer: %lu\n", OfferVirtualMemory(p + 0x2000, 0x1000, VmOfferPriorityNormal));
    printf("reclaim: %lu\n", ReclaimVirtualMemory(p + 0x2000, 0x1000));
    all("after offer");
    p[0x1000] = 1; p[0x2000] = 1;
    VirtualAlloc(p + 0x1000, 0x3000, MEM_COMMIT, PAGE_READWRITE);
    all("after commit of committed");
    p[0x1000] = 1; VirtualFree(p + 0x1000, 0x2000, MEM_DECOMMIT);
    all("after decommit");
    all("after decommit again");
    VirtualAlloc(p + 0x1000, 0x2000, MEM_COMMIT, PAGE_READWRITE);
    all("after commit");
    got = p[0x1000]; all("after read");
    p[0x1000] = 1; ResetWriteWatch(p, SIZE); p[0x1000] = 2;
    all("written again after ResetWriteWatch");

    /* Writes that do not happen, and rights. */
    VirtualProtect(p + 0x4000, 0x1000, PAGE_READONLY, &old);
    printf("write to read-only: %d\n", faulting(p + 0x4000));
    all("after a fault");
    VirtualProtect(p + 0x4000, 0x1000, PAGE_READWRITE | PAGE_GUARD, &old);
    printf("write to guard: %d\n", faulting(p + 0x4000));
    all("after a guard fault");
    printf("write past the guard: %d\n", faulting(p + 0x4000));
    all("after the write past it");
    VirtualProtect(p + 0x4000, 0x1000, PAGE_READWRITE, &old);
    found = InterlockedCompareExchange((LONG *)(p + 0x5000), 5, 77);
    printf("compare exchange found %ld\n", found);
    all("after a failed compare exchange");
    SetLastError(0xBEEF); result("lock", VirtualLock(p + 0x6000, 0x1000)); VirtualUnlock(p + 0x6000, 0x1000);
    all("after VirtualLock");

    /* The system's writes. */
    f = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 7, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(f, plain, 0x3000, &got, NULL);
    SetFilePointer(f, 0, NULL, FILE_BEGIN);
    ReadFile(f, p + 0x1800, 0x1000, &got, NULL); printf("read %lu\n", got);
    all("ReadFile across pages");
    SetFilePointer(f, 0x2FF0, NULL, FILE_BEGIN);
    ReadFile(f, p + 0x1000, 0x4000, &got, NULL); printf("read %lu\n", got);
    all("ReadFile short");
    ReadFile(f, p + 0x1000, 0x4000, &got, NULL); printf("read %lu\n", got);
    all("ReadFile at the end");
    SetFilePointer(f, 0, NULL, FILE_BEGIN);
    WriteFile(f, p + 0x1000, 0x2000, &got, NULL);
    all("WriteFile from it");
    CloseHandle(f);
    DeleteFileA(path);
    ReadProcessMemory(GetCurrentProcess(), plain, p + 0x3000, 0x1800, NULL);
    all("ReadProcessMemory into it");
    VirtualQuery(p, (MEMORY_BASIC_INFORMATION *)(p + 0x7000), sizeof(MEMORY_BASIC_INFORMATION));
    all("VirtualQuery into it");

    /* GetWriteWatch's own answers in the watched memory. */
    p[0x1000] = 1; p[0x2000] = 1;
    n = 4; r = GetWriteWatch(WRITE_WATCH_FLAG_RESET, p, SIZE, (PVOID *)(p + 0x8000), &n, &granularity);
    printf("own array: %X count %lu\n", r, (DWORD)n);
    all("after own array");

    /* Which error, and what stays as it was. */
    p[0x1000] = 1;
    n = 4; SetLastError(0xBEEF); r = GetWriteWatch(2, p, SIZE, NULL, &n, &granularity); printf("flags and null array: %X error %lu\n", r, GetLastError());
    n = 0; SetLastError(0xBEEF); r = GetWriteWatch(0, p, SIZE, NULL, &n, &granularity); printf("count 0 and null array: %X error %lu\n", r, GetLastError());
    n = 4; SetLastError(0xBEEF); r = GetWriteWatch(0, plain, SIZE, NULL, &n, &granularity); printf("not watched and null array: %X error %lu\n", r, GetLastError());
    n = 4; SetLastError(0xBEEF); r = GetWriteWatch(0, p, SIZE, NULL, &n, &granularity); printf("null array: %X error %lu\n", r, GetLastError());
    SetLastError(0xBEEF); r = GetWriteWatch(0, p, SIZE, one, NULL, &granularity); printf("null count: %X error %lu\n", r, GetLastError());
    n = 4; SetLastError(0xBEEF); r = GetWriteWatch(2, p, 0, one, &n, NULL); printf("null granularity and flags: %X error %lu\n", r, GetLastError());
    SetLastError(0xBEEF); r = ResetWriteWatch(p, 0); printf("ResetWriteWatch no size: %X error %lu\n", r, GetLastError());
    SetLastError(0xBEEF); r = ResetWriteWatch(p + 0x1800, 1); printf("ResetWriteWatch inside a page: %X error %lu\n", r, GetLastError());
    all("after it");
    ask("huge size", p, p, (SIZE_T)0 - 0x1000, 0);
    ask("wrapping size", p, p, (SIZE_T)0 - 1, 0);
    ask("null address", p, NULL, 0x1000, 0);
    ask("last page to its end", p, p + SIZE - 1, 1, 0);
    ask("last page and one", p, p + SIZE - 1, 2, 0);

    /* Two reservations side by side. */
    q = VirtualAlloc(NULL, 0x40000, MEM_RESERVE, PAGE_READWRITE);
    VirtualFree(q, 0, MEM_RELEASE);
    q = VirtualAlloc(q, 0x10000, MEM_RESERVE | MEM_COMMIT | WATCH, PAGE_READWRITE);
    printf("beside: %d\n", VirtualAlloc(q + 0x10000, 0x10000, MEM_RESERVE | MEM_COMMIT | WATCH, PAGE_READWRITE) == q + 0x10000);
    q[0xF000] = 1; q[0x10000] = 1;
    ask("two reservations", q, q, 0x20000, 0);
    ask("the second", q, q + 0x10000, 0x10000, 0);
    ask("the first", q, q, 0x10000, 0);

    /* VirtualAlloc's kinds. */
    q = VirtualAlloc(NULL, SIZE, MEM_RESERVE, PAGE_READWRITE);
    valloc("commit with watch in a plain reservation", q, 0x1000, MEM_COMMIT | WATCH, PAGE_READWRITE);
    ask("after it", q, q, 0x1000, 0);
    q = VirtualAlloc(NULL, SIZE, MEM_RESERVE | WATCH, PAGE_READWRITE);
    valloc("commit with watch in a watched reservation", q, 0x1000, MEM_COMMIT | WATCH, PAGE_READWRITE);
    valloc("commit without watch in a watched reservation", q + 0x1000, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    q[0x1000] = 1;
    ask("after both", q, q, SIZE, 0);
    valloc("reserve with watch inside", q, 0x1000, MEM_RESERVE | WATCH, PAGE_READWRITE);
    valloc("watch and reset", p, 0x1000, MEM_RESET | WATCH, PAGE_READWRITE);
    valloc("watch, no size", NULL, 0, MEM_RESERVE | WATCH, PAGE_READWRITE);
    valloc("watch alone, no size", NULL, 0, WATCH, PAGE_READWRITE);
    valloc("watch alone, bad protection", NULL, 0x1000, WATCH, 0x1234);
    valloc("watch read-only", NULL, 0x1000, MEM_RESERVE | MEM_COMMIT | WATCH, PAGE_READONLY);
    valloc("watch execute", NULL, 0x1000, MEM_RESERVE | MEM_COMMIT | WATCH, PAGE_EXECUTE_READWRITE);
    valloc("watch no access", NULL, 0x1000, MEM_RESERVE | WATCH, PAGE_NOACCESS);
    valloc("watch write copy", NULL, 0x1000, MEM_RESERVE | MEM_COMMIT | WATCH, PAGE_WRITECOPY);

#ifdef _WIN64
    /* Above 4 GiB: a heap of 8 GiB, committed in pieces. */
    q = VirtualAlloc(NULL, 0x200000000, MEM_RESERVE | WATCH, PAGE_READWRITE);
    printf("8 GiB: %d\n", q != NULL);
    VirtualAlloc(q, 0x10000, MEM_COMMIT, PAGE_READWRITE);
    VirtualAlloc(q + 0x100000000, 0x10000, MEM_COMMIT, PAGE_READWRITE);
    q[0x2000] = 1; q[0x100003000] = 1;
    ask("8 GiB written", q, q, 0x200000000, 1);
    ask("8 GiB after reset", q, q, 0x200000000, 0);
#endif
    VirtualFree(p, 0, MEM_RELEASE);
    ask("released", p, p, SIZE, 0);
    return 0;
}
