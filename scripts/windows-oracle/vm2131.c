/* What V8 and PartitionAlloc rely on from Windows' memory and thread
 * calls (#2131: VS Code's agent host dies of an access violation in V8
 * code after many SuspendThread calls of running threads and many
 * DiscardVirtualMemory calls):
 *
 * - discard: DiscardVirtualMemory of committed pages (page-aligned and
 *   not), of reserved pages, of free memory and of one byte; its return
 *   and what the pages hold after (they stay committed and readable).
 * - offer: OfferVirtualMemory / ReclaimVirtualMemory of committed pages
 *   (offered pages are not read: they cannot be until reclaimed).
 * - reset: VirtualAlloc(MEM_RESET) and MEM_RESET_UNDO: the returned
 *   address and the last error.
 * - decommit: a committed page written, VirtualFree(MEM_DECOMMIT), then
 *   VirtualAlloc(MEM_COMMIT) again: what it reads.
 * - suspend: SuspendThread of a thread spinning on another CPU, then
 *   GetThreadContext twice 50 ms apart, and its loop counter: whether
 *   it had stopped by the time GetThreadContext returned; repeated 200
 *   times; then SuspendThread of a thread already suspended, and of the
 *   thread itself from another thread while it sleeps.
 *
 * cl /nologo /W3 /MT vm2131.c
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef DWORD (WINAPI *discard_fn)(PVOID, SIZE_T);
typedef DWORD (WINAPI *offer_fn)(PVOID, SIZE_T, DWORD);
typedef DWORD (WINAPI *reclaim_fn)(PVOID, SIZE_T);

static volatile LONG64 counter;
static volatile LONG stop;

static DWORD WINAPI spin(void *arg)
{
    (void)arg;
    while (!stop)
        counter++;
    return 0;
}

static DWORD WINAPI sleeper(void *arg)
{
    (void)arg;
    while (!stop)
        Sleep(5);
    return 0;
}

static void show_page(const char *label, unsigned char *p)
{
    MEMORY_BASIC_INFORMATION mbi;
    VirtualQuery(p, &mbi, sizeof mbi);
    printf("%s state=%lx protect=%lx type=%lx", label, mbi.State, mbi.Protect, mbi.Type);
    if (mbi.State == MEM_COMMIT)
        printf(" byte0=%02x byte4096=%02x", p[0], p[4096]);
    printf("\n");
}

static void discard_part(void)
{
    HMODULE k32 = GetModuleHandleA("kernel32.dll");
    discard_fn discard = (discard_fn)GetProcAddress(k32, "DiscardVirtualMemory");
    offer_fn offer = (offer_fn)GetProcAddress(k32, "OfferVirtualMemory");
    reclaim_fn reclaim = (reclaim_fn)GetProcAddress(k32, "ReclaimVirtualMemory");
    unsigned char *p = VirtualAlloc(NULL, 65536 * 4, MEM_RESERVE, PAGE_NOACCESS);
    DWORD r;
    void *v;
    VirtualAlloc(p, 65536 * 2, MEM_COMMIT, PAGE_READWRITE);
    memset(p, 0x5A, 65536 * 2);
    printf("have discard=%d offer=%d reclaim=%d\n", discard != NULL, offer != NULL, reclaim != NULL);
    SetLastError(0);
    r = discard(p, 8192);
    printf("discard aligned ret=%lu gle=%lu\n", r, GetLastError());
    show_page("discard aligned", p);
    SetLastError(0);
    r = discard(p + 100, 8192);
    printf("discard unaligned-start ret=%lu gle=%lu\n", r, GetLastError());
    SetLastError(0);
    r = discard(p + 16384, 100);
    printf("discard unaligned-size ret=%lu gle=%lu\n", r, GetLastError());
    show_page("discard unaligned-size", p + 16384);
    SetLastError(0);
    r = discard(p + 16384, 0);
    printf("discard zero-size ret=%lu gle=%lu\n", r, GetLastError());
    SetLastError(0);
    r = discard(p + 65536 * 2, 4096);
    printf("discard reserved ret=%lu gle=%lu\n", r, GetLastError());
    SetLastError(0);
    r = discard(p + 65536, 65536 * 2);
    printf("discard committed+reserved ret=%lu gle=%lu\n", r, GetLastError());
    SetLastError(0);
    r = discard((void *)0x10000, 4096);
    printf("discard free ret=%lu gle=%lu\n", r, GetLastError());
    /* the pages can be written again after a discard */
    memset(p, 0x33, 8192);
    show_page("discard rewrite", p);

    memset(p + 32768, 0x44, 8192);
    if (offer) {
        SetLastError(0);
        r = offer(p + 32768, 8192, 1 /* VmOfferPriorityVeryLow */);
        printf("offer ret=%lu gle=%lu\n", r, GetLastError());
        {
            /* (offered pages cannot be read until they are reclaimed) */
            MEMORY_BASIC_INFORMATION mbi;
            VirtualQuery(p + 32768, &mbi, sizeof mbi);
            printf("offer state=%lx protect=%lx type=%lx\n", mbi.State, mbi.Protect, mbi.Type);
        }
        SetLastError(0);
        r = reclaim(p + 32768, 8192);
        printf("reclaim ret=%lu gle=%lu\n", r, GetLastError());
        show_page("reclaim", p + 32768);
        SetLastError(0);
        r = offer(p + 32768 + 100, 8192, 1);
        printf("offer unaligned ret=%lu gle=%lu\n", r, GetLastError());
    }

    memset(p + 49152, 0x66, 8192);
    SetLastError(0);
    v = VirtualAlloc(p + 49152, 8192, MEM_RESET, PAGE_NOACCESS);
    printf("reset ret=%s gle=%lu\n", v == p + 49152 ? "addr" : v ? "other" : "null", GetLastError());
    show_page("reset", p + 49152);
    SetLastError(0);
    v = VirtualAlloc(p + 49152, 8192, MEM_RESET_UNDO, PAGE_NOACCESS);
    printf("reset-undo ret=%s gle=%lu\n", v == p + 49152 ? "addr" : v ? "other" : "null", GetLastError());
    SetLastError(0);
    v = VirtualAlloc(p + 49152 + 100, 100, MEM_RESET, PAGE_READWRITE);
    printf("reset unaligned ret=%s gle=%lu\n", v == p + 49152 ? "page" : v == p + 49152 + 100 ? "addr" : v ? "other" : "null", GetLastError());
    SetLastError(0);
    v = VirtualAlloc(p + 65536 * 2, 4096, MEM_RESET, PAGE_READWRITE);
    printf("reset reserved ret=%s gle=%lu\n", v ? "nonnull" : "null", GetLastError());

    memset(p + 65536, 0x77, 65536);
    r = VirtualFree(p + 65536, 8192, MEM_DECOMMIT);
    printf("decommit ret=%lu\n", r);
    show_page("decommit", p + 65536);
    v = VirtualAlloc(p + 65536, 8192, MEM_COMMIT, PAGE_READWRITE);
    printf("recommit ret=%s\n", v == p + 65536 ? "addr" : "other");
    show_page("recommit", p + 65536);
    v = VirtualAlloc(p + 65536 + 8192, 4096, MEM_COMMIT, PAGE_READWRITE);
    printf("commit-again ret=%s byte=%02x\n", v == p + 65536 + 8192 ? "addr" : "other", p[65536 + 8192]);
}

static void suspend_part(void)
{
    HANDLE t = CreateThread(NULL, 0, spin, NULL, 0, NULL), s;
    CONTEXT a, b;
    int i, moved = 0, rip_moved = 0, bad = 0;
    DWORD r;
    Sleep(50);
    for (i = 0; i < 200; i++) {
        LONG64 c1, c2;
        r = SuspendThread(t);
        if (r != 0)
            bad++;
        memset(&a, 0, sizeof a);
        a.ContextFlags = CONTEXT_FULL;
        if (!GetThreadContext(t, &a))
            bad++;
        c1 = counter;
        Sleep(i % 10 == 0 ? 20 : 0);
        memset(&b, 0, sizeof b);
        b.ContextFlags = CONTEXT_FULL;
        GetThreadContext(t, &b);
        c2 = counter;
        if (c1 != c2)
            moved++;
#ifdef _WIN64
        if (a.Rip != b.Rip)
            rip_moved++;
#else
        if (a.Eip != b.Eip)
            rip_moved++;
#endif
        r = ResumeThread(t);
        if (r != 1)
            bad++;
        Sleep(1);
    }
    printf("suspend running x200 bad=%d counter-moved=%d ip-moved=%d\n", bad, moved, rip_moved);
    printf("suspend first=%lu second=%lu\n", SuspendThread(t), SuspendThread(t));
    printf("resume first=%lu second=%lu third=%lu\n", ResumeThread(t), ResumeThread(t), ResumeThread(t));
    s = CreateThread(NULL, 0, sleeper, NULL, 0, NULL);
    Sleep(20);
    printf("suspend sleeping=%lu resume=%lu\n", SuspendThread(s), ResumeThread(s));
    stop = 1;
    WaitForSingleObject(t, 5000);
    WaitForSingleObject(s, 5000);
    SetLastError(0);
    r = SuspendThread(t);
    printf("suspend exited ret=%ld gle=%lu\n", (LONG)r, GetLastError());
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    discard_part();
    suspend_part();
    return 0;
}
