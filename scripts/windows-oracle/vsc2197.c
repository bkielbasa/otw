/* What Windows answers for the functions VS Code 1.151's Code.exe (and
 * its vk_swiftshader.dll and dxcompiler.dll) import and OTW lacked
 * (#2197): HeapLock, HeapUnlock, HeapWalk, VirtualLock, VirtualUnlock,
 * GetProcessIoCounters, K32QueryWorkingSetEx, PowerCreateRequest,
 * PowerSetRequest, PowerClearRequest, GetPackagePathByFullName,
 * GetPackagesByPackageFamily, GetCurrencyFormatEx, LdrLockLoaderLock,
 * LdrUnlockLoaderLock, NtDeleteKey, WSASetServiceW,
 * CertCompareCertificateName, CertGetIntendedKeyUsage,
 * CryptVerifyCertificateSignatureEx, CreateRemoteThreadEx, the MIDI
 * functions, and powrprof's PowerRegisterSuspendResumeNotification.
 *
 * Each line is `section case: values`; pointers are printed only as how
 * they relate (equal, null, offsets), never as addresses.
 *
 * cl /nologo /W3 /MT vsc2197.c   (x64 and x86)
 * `vsc2197 SECTION` prints one section.
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <psapi.h>
#include <wincrypt.h>
#include <mmsystem.h>
#include <appmodel.h>
#include <powrprof.h>

#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "crypt32.lib")
#pragma comment(lib, "winmm.lib")
#pragma comment(lib, "ws2_32.lib")
#pragma comment(lib, "user32.lib")

static HMODULE ntdll;

/* The values first (into a buffer), then the last error: MSVC evaluates
 * a call's arguments right to left, so a GetLastError() among them would
 * be read before the call it is about. */
#define LAST(fmt, ...)                                                                                                 \
    do {                                                                                                               \
        char b_[512];                                                                                                  \
        DWORD e_;                                                                                                      \
        _snprintf(b_, sizeof b_ - 1, fmt, __VA_ARGS__);                                                                \
        b_[sizeof b_ - 1] = 0;                                                                                         \
        e_ = GetLastError();                                                                                           \
        printf("%s err %lu\n", b_, e_);                                                                                \
    } while (0)

/* A call that may fault on Windows: `var` is FAULTED then, and the
 * exception code is printed first. */
#define FAULTED 0xFA017
#define SAFE(var, expr)                                                                                                \
    __try {                                                                                                            \
        var = (expr);                                                                                                  \
    } __except (EXCEPTION_EXECUTE_HANDLER) {                                                                           \
        printf("(fault %#lx) ", GetExceptionCode());                                                                   \
        var = FAULTED;                                                                                                 \
    }

/* ---- HeapLock, HeapUnlock, HeapWalk ---- */
static void walk(HANDLE heap, const char *what, void **blocks, int nblocks) {
    PROCESS_HEAP_ENTRY e;
    int n = 0, busy = 0, region = 0, uncommitted = 0, other = 0, found = 0;
    memset(&e, 0, sizeof e);
    SetLastError(0);
    while (HeapWalk(heap, &e)) {
        int i;
        if (n < 12) {
            int which = -1;
            for (i = 0; i < nblocks; i++)
                if (e.lpData == blocks[i]) which = i;
            printf("heap %s entry %d: flags %#x cbData %lu overhead %u region %u block %d", what, n, e.wFlags,
                   (unsigned long)e.cbData, e.cbOverhead, e.iRegionIndex, which);
            if (e.wFlags & PROCESS_HEAP_REGION)
                printf(" committed %lu uncommitted %lu first-is-data %d", e.Region.dwCommittedSize,
                       e.Region.dwUnCommittedSize, e.Region.lpFirstBlock == e.lpData);
            printf("\n");
        }
        for (i = 0; i < nblocks; i++)
            if (e.lpData == blocks[i]) found++;
        if (e.wFlags & PROCESS_HEAP_REGION) region++;
        else if (e.wFlags & PROCESS_HEAP_UNCOMMITTED_RANGE) uncommitted++;
        else if (e.wFlags & PROCESS_HEAP_ENTRY_BUSY) busy++;
        else other++;
        n++;
        if (n > 100000) break;
    }
    printf("heap %s end: entries %d region %d uncommitted %d busy %d free %d found %d/%d err %lu\n", what, n, region,
           uncommitted, busy, other, found, nblocks, GetLastError());
    /* again after the end: */
    SetLastError(0);
    LAST("heap %s past-end: ret %d", what, HeapWalk(heap, &e));
}

static void heap(void) {
    HANDLE h = HeapCreate(0, 0, 0), ns = HeapCreate(HEAP_NO_SERIALIZE, 0, 0);
    void *blocks[3];
    PROCESS_HEAP_ENTRY e;
    SetLastError(0);
    LAST("heap lock-process: ret %d", HeapLock(GetProcessHeap()));
    SetLastError(0);
    LAST("heap unlock-process: ret %d", HeapUnlock(GetProcessHeap()));
    SetLastError(0);
    LAST("heap unlock-unlocked: ret %d", HeapUnlock(h));
    SetLastError(0);
    LAST("heap lock-twice-1: ret %d", HeapLock(h));
    SetLastError(0);
    LAST("heap lock-twice-2: ret %d", HeapLock(h));
    SetLastError(0);
    LAST("heap unlock-twice-1: ret %d", HeapUnlock(h));
    SetLastError(0);
    LAST("heap unlock-twice-2: ret %d", HeapUnlock(h));
    SetLastError(0);
    LAST("heap lock-noserialize: ret %d", HeapLock(ns));
    SetLastError(0);
    LAST("heap unlock-noserialize: ret %d", HeapUnlock(ns));
    blocks[0] = HeapAlloc(h, 0, 16);
    blocks[1] = HeapAlloc(h, 0, 100);
    blocks[2] = HeapAlloc(h, 0, 4000);
    walk(h, "three", blocks, 3);
    HeapFree(h, 0, blocks[1]);
    walk(h, "freed-middle", blocks, 3);
    {
        HANDLE empty = HeapCreate(0, 0, 0);
        walk(empty, "empty", NULL, 0);
        HeapDestroy(empty);
    }
    {
        void *big = HeapAlloc(h, 0, 2 * 1024 * 1024);
        void *b[1];
        b[0] = big;
        walk(h, "big", b, 1);
    }
    {
        BOOL r;
        memset(&e, 0, sizeof e);
        SetLastError(0);
        SAFE(r, HeapWalk(NULL, &e));
        LAST("heap walk-null-heap: ret %d", r);
        memset(&e, 0, sizeof e);
        e.lpData = (void *)0x1234;
        SetLastError(0);
        SAFE(r, HeapWalk(h, &e));
        LAST("heap walk-bad-start: ret %d", r);
    }
    {
        int n = 0;
        memset(&e, 0, sizeof e);
        while (HeapWalk(GetProcessHeap(), &e) && n < 100000) n++;
        printf("heap process-heap: entries-nonzero %d err %lu\n", n > 0, GetLastError());
    }
    HeapDestroy(h);
    HeapDestroy(ns);
}

/* ---- VirtualLock, VirtualUnlock ---- */
static void vlock(void) {
    SYSTEM_INFO si;
    char *p = VirtualAlloc(NULL, 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    char *r = VirtualAlloc(NULL, 0x10000, MEM_RESERVE, PAGE_READWRITE);
    char *ro = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READONLY);
    char *na = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_NOACCESS);
    char *guard = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE | PAGE_GUARD);
    SIZE_T mn = 0, mx = 0;
    GetSystemInfo(&si);
    GetProcessWorkingSetSize(GetCurrentProcess(), &mn, &mx);
    printf("vlock ws: min-pages %lu max-pages %lu\n", (unsigned long)(mn / 4096), (unsigned long)(mx / 4096));
    SetLastError(0);
    LAST("vlock unlock-never-locked: ret %d", VirtualUnlock(p, 0x1000));
    SetLastError(0);
    LAST("vlock lock-page: ret %d", VirtualLock(p, 0x1000));
    SetLastError(0);
    LAST("vlock lock-again: ret %d", VirtualLock(p, 0x1000));
    SetLastError(0);
    LAST("vlock unlock: ret %d", VirtualUnlock(p, 0x1000));
    SetLastError(0);
    LAST("vlock unlock-again: ret %d", VirtualUnlock(p, 0x1000));
    SetLastError(0);
    LAST("vlock lock-unaligned: ret %d", VirtualLock(p + 0x10, 0x10));
    SetLastError(0);
    LAST("vlock unlock-unaligned-other: ret %d", VirtualUnlock(p + 0x800, 1));
    SetLastError(0);
    LAST("vlock lock-two-pages: ret %d", VirtualLock(p + 0x2000, 0x2000));
    SetLastError(0);
    LAST("vlock unlock-first-of-two: ret %d", VirtualUnlock(p + 0x2000, 0x1000));
    SetLastError(0);
    LAST("vlock unlock-second-of-two: ret %d", VirtualUnlock(p + 0x3000, 0x1000));
    SetLastError(0);
    LAST("vlock unlock-span-partly-locked: ret %d", (VirtualLock(p + 0x5000, 0x1000), VirtualUnlock(p + 0x5000, 0x2000)));
    SetLastError(0);
    LAST("vlock unlock-after-span: ret %d", VirtualUnlock(p + 0x5000, 0x1000));
    SetLastError(0);
    LAST("vlock lock-size0: ret %d", VirtualLock(p, 0));
    SetLastError(0);
    LAST("vlock unlock-size0: ret %d", VirtualUnlock(p, 0));
    SetLastError(0);
    LAST("vlock lock-reserved: ret %d", VirtualLock(r, 0x1000));
    SetLastError(0);
    LAST("vlock lock-readonly: ret %d", VirtualLock(ro, 0x1000));
    SetLastError(0);
    LAST("vlock unlock-readonly: ret %d", VirtualUnlock(ro, 0x1000));
    SetLastError(0);
    LAST("vlock lock-noaccess: ret %d", VirtualLock(na, 0x1000));
    SetLastError(0);
    LAST("vlock lock-guard: ret %d", VirtualLock(guard, 0x1000));
    SetLastError(0);
    LAST("vlock lock-null: ret %d", VirtualLock(NULL, 0x1000));
    SetLastError(0);
    LAST("vlock lock-past-commit: ret %d", VirtualLock(p + 0xF000, 0x2000));
    {
        char *big = VirtualAlloc(NULL, 64 * 1024 * 1024, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        SetLastError(0);
        LAST("vlock lock-64mib: ret %d", VirtualLock(big, 64 * 1024 * 1024));
        VirtualUnlock(big, 64 * 1024 * 1024);
        VirtualFree(big, 0, MEM_RELEASE);
    }
    /* A locked page freed, then the region again. */
    VirtualLock(p + 0x8000, 0x1000);
    SetLastError(0);
    LAST("vlock decommit-locked: ret %d", VirtualFree(p + 0x8000, 0x1000, MEM_DECOMMIT));
    SetLastError(0);
    LAST("vlock unlock-decommitted: ret %d", VirtualUnlock(p + 0x8000, 0x1000));
    {
        MEMORY_BASIC_INFORMATION mbi;
        VirtualLock(p + 0x9000, 0x1000);
        VirtualQuery(p + 0x9000, &mbi, sizeof mbi);
        printf("vlock query-locked: state %#lx protect %#lx type %#lx\n", mbi.State, mbi.Protect, mbi.Type);
        VirtualUnlock(p + 0x9000, 0x1000);
    }
    VirtualFree(p, 0, MEM_RELEASE);
    VirtualFree(r, 0, MEM_RELEASE);
}

/* ---- GetProcessIoCounters ---- */
static void ioc(void) {
    IO_COUNTERS a, b;
    HANDLE f;
    char buf[8192];
    DWORD n;
    memset(buf, 'x', sizeof buf);
    memset(&a, 0xCC, sizeof a);
    SetLastError(0);
    LAST("ioc self: ret %d", GetProcessIoCounters(GetCurrentProcess(), &a));
    printf("ioc self-fields: reads %d writes %d others %d readbytes %d writebytes %d otherbytes %d\n",
           a.ReadOperationCount != 0, a.WriteOperationCount != 0, a.OtherOperationCount != 0,
           a.ReadTransferCount != 0, a.WriteTransferCount != 0, a.OtherTransferCount != 0);
    f = CreateFileA("vsc2197-io.tmp", GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS,
                    FILE_FLAG_DELETE_ON_CLOSE, NULL);
    WriteFile(f, buf, 4096, &n, NULL);
    WriteFile(f, buf, 100, &n, NULL);
    SetFilePointer(f, 0, NULL, FILE_BEGIN);
    ReadFile(f, buf, 8192, &n, NULL);
    ReadFile(f, buf, 8192, &n, NULL); /* at the end: 0 bytes */
    GetFileSize(f, NULL);
    GetProcessIoCounters(GetCurrentProcess(), &b);
    printf("ioc after-file: reads +%llu writes +%llu readbytes +%llu writebytes +%llu others-grew %d\n",
           b.ReadOperationCount - a.ReadOperationCount, b.WriteOperationCount - a.WriteOperationCount,
           b.ReadTransferCount - a.ReadTransferCount, b.WriteTransferCount - a.WriteTransferCount,
           b.OtherOperationCount > a.OtherOperationCount);
    CloseHandle(f);
    GetProcessIoCounters(GetCurrentProcess(), &a);
    GetProcessIoCounters(GetCurrentProcess(), &b);
    printf("ioc twice: reads +%llu writes +%llu others +%llu\n", b.ReadOperationCount - a.ReadOperationCount,
           b.WriteOperationCount - a.WriteOperationCount, b.OtherOperationCount - a.OtherOperationCount);
    {
        HANDLE e = CreateEventA(NULL, FALSE, FALSE, NULL);
        SetLastError(0);
        LAST("ioc event: ret %d", GetProcessIoCounters(e, &a));
        CloseHandle(e);
    }
    SetLastError(0);
    LAST("ioc null-handle: ret %d", GetProcessIoCounters(NULL, &a));
    {
        HANDLE q = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
        SetLastError(0);
        LAST("ioc limited: ret %d", GetProcessIoCounters(q, &a));
        CloseHandle(q);
        q = OpenProcess(SYNCHRONIZE, FALSE, GetCurrentProcessId());
        SetLastError(0);
        LAST("ioc synchronize-only: ret %d", GetProcessIoCounters(q, &a));
        CloseHandle(q);
    }
    printf("ioc size: %u\n", (unsigned)sizeof(IO_COUNTERS));
}

/* ---- K32QueryWorkingSetEx ---- */
static void qws(void) {
    PSAPI_WORKING_SET_EX_INFORMATION w[8];
    char *p = VirtualAlloc(NULL, 0x4000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    char *r = VirtualAlloc(NULL, 0x1000, MEM_RESERVE, PAGE_READWRITE);
    char *ro = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_READONLY);
    char *x = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    int i;
    BOOL ok;
    p[0] = 1;
    p[0x2000] = 1;
    x[0] = 1;
    (void)ro[0];
    VirtualLock(p + 0x2000, 0x1000);
    memset(w, 0xCC, sizeof w);
    w[0].VirtualAddress = p;              /* touched */
    w[1].VirtualAddress = p + 0x1000;     /* committed, never touched */
    w[2].VirtualAddress = p + 0x2000;     /* touched, locked */
    w[3].VirtualAddress = r;              /* reserved */
    w[4].VirtualAddress = (void *)0x10000;/* free (usually) */
    w[5].VirtualAddress = ro;             /* read-only, read */
    w[6].VirtualAddress = x;              /* execute-read-write, written */
    w[7].VirtualAddress = (char *)GetModuleHandleA(NULL); /* the image's header */
    SetLastError(0);
    ok = QueryWorkingSetEx(GetCurrentProcess(), w, sizeof w);
    printf("qws call: ret %d err %lu\n", ok, GetLastError());
    for (i = 0; i < 8; i++) {
        ULONG_PTR f = w[i].VirtualAttributes.Flags;
        printf("qws entry %d: valid %lu sharecount %lu protect %#lx shared %lu node %lu locked %lu large %lu bad %lu"
               " addr-kept %d\n",
               i, (unsigned long)(f & 1), (unsigned long)((f >> 1) & 7), (unsigned long)((f >> 4) & 0x7FF),
               (unsigned long)((f >> 15) & 1), (unsigned long)((f >> 16) & 0x3F), (unsigned long)((f >> 22) & 1),
               (unsigned long)((f >> 23) & 1), (unsigned long)((f >> 31) & 1),
               w[i].VirtualAddress == (i == 0 ? (void *)p : w[i].VirtualAddress));
        printf("qws entry %d raw-low32: %#lx\n", i, (unsigned long)(f & 0xFFFFFFFF));
    }
    /* Not page-aligned: */
    w[0].VirtualAddress = p + 0x10;
    QueryWorkingSetEx(GetCurrentProcess(), w, sizeof w[0]);
    printf("qws unaligned: valid %lu addr-kept %d\n", (unsigned long)(w[0].VirtualAttributes.Flags & 1),
           w[0].VirtualAddress == p + 0x10);
    SetLastError(0);
    LAST("qws size-small: ret %d", QueryWorkingSetEx(GetCurrentProcess(), w, sizeof w[0] - 1));
    SetLastError(0);
    LAST("qws size-0: ret %d", QueryWorkingSetEx(GetCurrentProcess(), w, 0));
    SetLastError(0);
    LAST("qws size-one-and-half: ret %d", QueryWorkingSetEx(GetCurrentProcess(), w, sizeof w[0] * 3 / 2));
    SetLastError(0);
    LAST("qws null-handle: ret %d", QueryWorkingSetEx(NULL, w, sizeof w[0]));
    {
        HANDLE q = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
        SetLastError(0);
        LAST("qws limited: ret %d", QueryWorkingSetEx(q, w, sizeof w[0]));
        CloseHandle(q);
    }
    printf("qws entry-size: %u\n", (unsigned)sizeof w[0]);
}

/* ---- PowerCreateRequest, PowerSetRequest, PowerClearRequest ---- */
static void power(void) {
    REASON_CONTEXT rc;
    HANDLE h, h2;
    DWORD flags = 0;
    memset(&rc, 0, sizeof rc);
    rc.Version = POWER_REQUEST_CONTEXT_VERSION;
    rc.Flags = POWER_REQUEST_CONTEXT_SIMPLE_STRING;
    rc.Reason.SimpleReasonString = L"vsc2197";
    SetLastError(0);
    h = PowerCreateRequest(&rc);
    printf("power create: ret %s err %lu aligned4 %d\n", h == INVALID_HANDLE_VALUE ? "invalid" : h ? "handle" : "null",
           GetLastError(), ((ULONG_PTR)h & 3) == 0);
    SetLastError(0);
    LAST("power handle-info: ret %d", GetHandleInformation(h, &flags));
    printf("power handle-flags: %#lx\n", flags);
    SetLastError(0);
    LAST("power wait: ret %#lx", WaitForSingleObject(h, 0));
    SetLastError(0);
    LAST("power clear-unset: ret %d", PowerClearRequest(h, PowerRequestDisplayRequired));
    SetLastError(0);
    LAST("power set-display: ret %d", PowerSetRequest(h, PowerRequestDisplayRequired));
    SetLastError(0);
    LAST("power set-display-again: ret %d", PowerSetRequest(h, PowerRequestDisplayRequired));
    SetLastError(0);
    LAST("power clear-display: ret %d", PowerClearRequest(h, PowerRequestDisplayRequired));
    SetLastError(0);
    LAST("power clear-display-2: ret %d", PowerClearRequest(h, PowerRequestDisplayRequired));
    SetLastError(0);
    LAST("power clear-display-3: ret %d", PowerClearRequest(h, PowerRequestDisplayRequired));
    SetLastError(0);
    LAST("power set-system: ret %d", PowerSetRequest(h, PowerRequestSystemRequired));
    SetLastError(0);
    LAST("power set-awaymode: ret %d", PowerSetRequest(h, PowerRequestAwayModeRequired));
    SetLastError(0);
    LAST("power set-execution: ret %d", PowerSetRequest(h, PowerRequestExecutionRequired));
    SetLastError(0);
    LAST("power set-4: ret %d", PowerSetRequest(h, (POWER_REQUEST_TYPE)4));
    SetLastError(0);
    LAST("power set-5: ret %d", PowerSetRequest(h, (POWER_REQUEST_TYPE)5));
    SetLastError(0);
    LAST("power clear-4: ret %d", PowerClearRequest(h, (POWER_REQUEST_TYPE)4));
    SetLastError(0);
    LAST("power set-null: ret %d", PowerSetRequest(NULL, PowerRequestDisplayRequired));
    SetLastError(0);
    LAST("power clear-null: ret %d", PowerClearRequest(NULL, PowerRequestDisplayRequired));
    {
        HANDLE e = CreateEventA(NULL, FALSE, FALSE, NULL);
        SetLastError(0);
        LAST("power set-event: ret %d", PowerSetRequest(e, PowerRequestDisplayRequired));
        CloseHandle(e);
    }
    SetLastError(0);
    LAST("power dup: ret %d", DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &h2, 0, FALSE,
                                              DUPLICATE_SAME_ACCESS));
    SetLastError(0);
    LAST("power set-dup: ret %d", PowerSetRequest(h2, PowerRequestDisplayRequired));
    CloseHandle(h2);
    SetLastError(0);
    LAST("power close: ret %d", CloseHandle(h));
    SetLastError(0);
    LAST("power set-closed: ret %d", PowerSetRequest(h, PowerRequestDisplayRequired));
    /* The context's checks. */
    rc.Version = 1;
    SetLastError(0);
    h = PowerCreateRequest(&rc);
    LAST("power create-version1: ret %s", h == INVALID_HANDLE_VALUE ? "invalid" : h ? "handle" : "null");
    if (h != INVALID_HANDLE_VALUE && h) CloseHandle(h);
    rc.Version = 0;
    rc.Flags = 0;
    SetLastError(0);
    h = PowerCreateRequest(&rc);
    LAST("power create-flags0: ret %s", h == INVALID_HANDLE_VALUE ? "invalid" : h ? "handle" : "null");
    if (h != INVALID_HANDLE_VALUE && h) CloseHandle(h);
    rc.Flags = POWER_REQUEST_CONTEXT_SIMPLE_STRING | POWER_REQUEST_CONTEXT_DETAILED_STRING;
    SetLastError(0);
    h = PowerCreateRequest(&rc);
    LAST("power create-flags-both: ret %s", h == INVALID_HANDLE_VALUE ? "invalid" : h ? "handle" : "null");
    if (h != INVALID_HANDLE_VALUE && h) CloseHandle(h);
    rc.Flags = 0x80000000 | POWER_REQUEST_CONTEXT_SIMPLE_STRING;
    SetLastError(0);
    h = PowerCreateRequest(&rc);
    LAST("power create-flags-high: ret %s", h == INVALID_HANDLE_VALUE ? "invalid" : h ? "handle" : "null");
    if (h != INVALID_HANDLE_VALUE && h) CloseHandle(h);
    rc.Flags = POWER_REQUEST_CONTEXT_SIMPLE_STRING;
    rc.Reason.SimpleReasonString = NULL;
    SetLastError(0);
    h = PowerCreateRequest(&rc);
    LAST("power create-null-string: ret %s", h == INVALID_HANDLE_VALUE ? "invalid" : h ? "handle" : "null");
    if (h != INVALID_HANDLE_VALUE && h) CloseHandle(h);
    rc.Reason.SimpleReasonString = L"";
    SetLastError(0);
    h = PowerCreateRequest(&rc);
    LAST("power create-empty-string: ret %s", h == INVALID_HANDLE_VALUE ? "invalid" : h ? "handle" : "null");
    if (h != INVALID_HANDLE_VALUE && h) CloseHandle(h);
    SetLastError(0);
    SAFE(h, PowerCreateRequest(NULL));
    LAST("power create-null: ret %s", h == INVALID_HANDLE_VALUE ? "invalid" : h == (HANDLE)FAULTED ? "fault" : h ? "handle" : "null");
    if (h != INVALID_HANDLE_VALUE && h) CloseHandle(h);
}

/* ---- powrprof's PowerRegisterSuspendResumeNotification ---- */
typedef DWORD(WINAPI *preg_fn)(DWORD, HANDLE, PHANDLE);
typedef DWORD(WINAPI *punreg_fn)(HANDLE);
static ULONG CALLBACK suspend_cb(PVOID context, ULONG type, PVOID setting) {
    (void)context; (void)type; (void)setting;
    return 0;
}
static void ppow(void) {
    HMODULE pp = LoadLibraryA("powrprof.dll");
    preg_fn reg = (preg_fn)GetProcAddress(pp, "PowerRegisterSuspendResumeNotification");
    punreg_fn unreg = (punreg_fn)GetProcAddress(pp, "PowerUnregisterSuspendResumeNotification");
    DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS params;
    HANDLE h = (HANDLE)0x1234, h2 = (HANDLE)0x1234;
    HWND wnd = CreateWindowA("STATIC", "x", 0, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    printf("ppow exports: reg %d unreg %d\n", reg != NULL, unreg != NULL);
    if (!reg || !unreg) return;
    DWORD r;
    params.Callback = suspend_cb;
    params.Context = NULL;
    SetLastError(0);
    r = reg(DEVICE_NOTIFY_CALLBACK, &params, &h);
    LAST("ppow callback: ret %lu handle-set %d aligned8 %d", r, h != (HANDLE)0x1234 && h, ((ULONG_PTR)h & 7) == 0);
    SetLastError(0);
    r = reg(DEVICE_NOTIFY_CALLBACK, &params, &h2);
    LAST("ppow callback-2: ret %lu differs %d", r, h2 != h);
    SetLastError(0);
    LAST("ppow unreg: ret %lu", unreg(h));
    SetLastError(0);
    LAST("ppow unreg-again: ret %lu", unreg(h));
    SetLastError(0);
    LAST("ppow unreg-null: ret %lu", unreg(NULL));
    SetLastError(0);
    LAST("ppow unreg-2: ret %lu", unreg(h2));
    h = (HANDLE)0x1234;
    SetLastError(0);
    r = reg(DEVICE_NOTIFY_WINDOW_HANDLE, wnd, &h);
    LAST("ppow window: ret %lu handle-set %d", r, h != (HANDLE)0x1234 && h);
    if (r == 0 && h && h != (HANDLE)0x1234) unreg(h);
    h = (HANDLE)0x1234;
    SetLastError(0);
    r = reg(1, &params, &h);
    LAST("ppow flags-1: ret %lu handle-kept %d", r, h == (HANDLE)0x1234);
    h = (HANDLE)0x1234;
    SetLastError(0);
    r = reg(4, &params, &h);
    LAST("ppow flags-4: ret %lu handle-kept %d", r, h == (HANDLE)0x1234);
    h = (HANDLE)0x1234;
    SetLastError(0);
    SAFE(r, reg(DEVICE_NOTIFY_CALLBACK, NULL, &h));
    LAST("ppow null-params: ret %lu handle-kept %d", r, h == (HANDLE)0x1234);
    SetLastError(0);
    SAFE(r, reg(DEVICE_NOTIFY_CALLBACK, &params, NULL));
    LAST("ppow null-out: ret %lu", r);
    params.Callback = NULL;
    h = (HANDLE)0x1234;
    SetLastError(0);
    r = reg(DEVICE_NOTIFY_CALLBACK, &params, &h);
    LAST("ppow null-callback: ret %lu handle-set %d", r, h != (HANDLE)0x1234 && h);
    if (r == 0 && h && h != (HANDLE)0x1234) unreg(h);
    {
        /* USER32's handle given to powrprof's Unregister, and back. */
        HPOWERNOTIFY u = RegisterSuspendResumeNotification(wnd, DEVICE_NOTIFY_WINDOW_HANDLE);
        SetLastError(0);
        LAST("ppow unreg-user32-handle: ret %lu", unreg((HANDLE)u));
        params.Callback = suspend_cb;
        reg(DEVICE_NOTIFY_CALLBACK, &params, &h);
        SetLastError(0);
        LAST("ppow user32-unreg-powrprof-handle: ret %d", UnregisterSuspendResumeNotification((HPOWERNOTIFY)h));
        SetLastError(0);
        LAST("ppow unreg-after-user32: ret %lu", unreg(h));
    }
    DestroyWindow(wnd);
}

/* ---- GetPackagePathByFullName, GetPackagesByPackageFamily ---- */
static void pkg(void) {
    WCHAR buf[512];
    UINT32 len, count, blen;
    PWSTR names[16];
    WCHAR nb[4096];
    LONG r;
    len = 512;
    SetLastError(0);
    r = GetPackagePathByFullName(L"Otw.Probe_1.0.0.0_x64__8wekyb3d8bbwe", &len, buf);
    LAST("pkg path-absent: ret %ld len %u", r, len);
    len = 512;
    SetLastError(0);
    r = GetPackagePathByFullName(L"not a package name", &len, buf);
    LAST("pkg path-malformed: ret %ld len %u", r, len);
    len = 512;
    SetLastError(0);
    r = GetPackagePathByFullName(L"", &len, buf);
    LAST("pkg path-empty: ret %ld len %u", r, len);
    len = 512;
    SetLastError(0);
    SAFE(r, GetPackagePathByFullName(NULL, &len, buf));
    LAST("pkg path-null: ret %ld len %u", r, len);
    SetLastError(0);
    SAFE(r, GetPackagePathByFullName(L"Otw.Probe_1.0.0.0_x64__8wekyb3d8bbwe", NULL, buf));
    LAST("pkg path-null-len: ret %ld", r);
    len = 0;
    SetLastError(0);
    r = GetPackagePathByFullName(L"Otw.Probe_1.0.0.0_x64__8wekyb3d8bbwe", &len, NULL);
    LAST("pkg path-len0: ret %ld len %u", r, len);
    count = 99; blen = 99;
    SetLastError(0);
    r = GetPackagesByPackageFamily(L"Otw.Probe_8wekyb3d8bbwe", &count, NULL, &blen, NULL);
    LAST("pkg family-absent-size: ret %ld count %u blen %u", r, count, blen);
    count = 16; blen = 4096;
    SetLastError(0);
    r = GetPackagesByPackageFamily(L"Otw.Probe_8wekyb3d8bbwe", &count, names, &blen, nb);
    LAST("pkg family-absent: ret %ld count %u blen %u", r, count, blen);
    count = 16; blen = 4096;
    SetLastError(0);
    r = GetPackagesByPackageFamily(L"not a family", &count, names, &blen, nb);
    LAST("pkg family-malformed: ret %ld count %u blen %u", r, count, blen);
    count = 16; blen = 4096;
    SetLastError(0);
    r = GetPackagesByPackageFamily(L"", &count, names, &blen, nb);
    LAST("pkg family-empty: ret %ld count %u blen %u", r, count, blen);
    count = 16; blen = 4096;
    SetLastError(0);
    SAFE(r, GetPackagesByPackageFamily(NULL, &count, names, &blen, nb));
    LAST("pkg family-null: ret %ld count %u blen %u", r, count, blen);
    blen = 4096;
    SetLastError(0);
    SAFE(r, GetPackagesByPackageFamily(L"Otw.Probe_8wekyb3d8bbwe", NULL, names, &blen, nb));
    LAST("pkg family-null-count: ret %ld", r);
    count = 16;
    SetLastError(0);
    SAFE(r, GetPackagesByPackageFamily(L"Otw.Probe_8wekyb3d8bbwe", &count, names, NULL, nb));
    LAST("pkg family-null-blen: ret %ld count %u", r, count);
    /* A family that is there on a desktop (the runner may not have it). */
    count = 16; blen = 4096;
    SetLastError(0);
    r = GetPackagesByPackageFamily(L"Microsoft.DesktopAppInstaller_8wekyb3d8bbwe", &count, names, &blen, nb);
    LAST("pkg family-appinstaller: ret %ld count %u", r, count);
    if (r == 0 && count > 0) {
        len = 512;
        r = GetPackagePathByFullName(names[0], &len, buf);
        printf("pkg path-appinstaller: ret %ld len-is-wcslen+1 %d\n", r, r == 0 && len == wcslen(buf) + 1);
        len = 3;
        r = GetPackagePathByFullName(names[0], &len, buf);
        printf("pkg path-short: ret %ld len-grew %d\n", r, len > 3);
    }
}

/* ---- GetCurrencyFormatEx ---- */
static void cur1(const WCHAR *loc, DWORD flags, const WCHAR *v, const CURRENCYFMTW *fmt, int size, const char *what) {
    WCHAR out[128];
    char narrow[256];
    int r;
    memset(out, 0, sizeof out);
    SetLastError(0);
    r = GetCurrencyFormatEx(loc, flags, v, fmt, size ? out : NULL, size);
    WideCharToMultiByte(CP_UTF8, 0, out, -1, narrow, sizeof narrow, NULL, NULL);
    printf("cur %s: ret %d err %lu out [%s]\n", what, r, GetLastError(), size ? narrow : "");
}
static void cur(void) {
    CURRENCYFMTW f;
    WCHAR dec[] = L".", thou[] = L",", sym[] = L"EUR";
    cur1(L"en-US", 0, L"1234.5", NULL, 128, "en-us");
    cur1(L"en-US", 0, L"-1234.5", NULL, 128, "en-us-neg");
    cur1(L"en-US", 0, L"0", NULL, 128, "en-us-zero");
    cur1(L"en-US", 0, L"-0", NULL, 128, "en-us-neg-zero");
    cur1(L"en-US", 0, L"0.005", NULL, 128, "en-us-round-down");
    cur1(L"en-US", 0, L"0.995", NULL, 128, "en-us-round-up");
    cur1(L"en-US", 0, L"1234567890123.456", NULL, 128, "en-us-long");
    cur1(L"en-US", 0, L".5", NULL, 128, "en-us-leading-dot");
    cur1(L"en-US", 0, L"5.", NULL, 128, "en-us-trailing-dot");
    cur1(L"en-US", 0, L"00012", NULL, 128, "en-us-leading-zeros");
    cur1(L"en-US", 0, L"12a", NULL, 128, "en-us-bad");
    cur1(L"en-US", 0, L"1,234", NULL, 128, "en-us-comma");
    cur1(L"en-US", 0, L" 12", NULL, 128, "en-us-space");
    cur1(L"en-US", 0, L"+12", NULL, 128, "en-us-plus");
    cur1(L"en-US", 0, L"1e3", NULL, 128, "en-us-exp");
    cur1(L"en-US", 0, L"", NULL, 128, "en-us-empty");
    cur1(L"en-US", 0, L"1234.5", NULL, 0, "en-us-size0");
    cur1(L"en-US", 0, L"1234.5", NULL, 5, "en-us-short");
    cur1(L"en-US", 0, L"1234.5", NULL, 9, "en-us-exact-no-nul");
    cur1(L"en-US", 0, L"1234.5", NULL, 10, "en-us-exact");
    cur1(L"en-US", LOCALE_NOUSEROVERRIDE, L"1234.5", NULL, 128, "en-us-nouseroverride");
    cur1(L"en-US", 0x10, L"1234.5", NULL, 128, "en-us-flag10");
    cur1(L"en-GB", 0, L"-1234.5", NULL, 128, "en-gb-neg");
    cur1(L"pl-PL", 0, L"-1234.5", NULL, 128, "pl-pl-neg");
    cur1(L"de-DE", 0, L"-1234.5", NULL, 128, "de-de-neg");
    cur1(L"fr-FR", 0, L"1234.5", NULL, 128, "fr-fr");
    cur1(L"ja-JP", 0, L"1234.5", NULL, 128, "ja-jp");
    cur1(L"xx-XX", 0, L"1234.5", NULL, 128, "bad-locale");
    cur1(NULL, 0, L"1234.5", NULL, 128, "null-locale");
    cur1(LOCALE_NAME_INVARIANT, 0, L"-1234.5", NULL, 128, "invariant-neg");
    cur1(L"en-US", 0, NULL, NULL, 128, "null-value");
    f.NumDigits = 3; f.LeadingZero = 0; f.Grouping = 32; f.lpDecimalSep = dec; f.lpThousandSep = thou;
    f.NegativeOrder = 8; f.PositiveOrder = 3; f.lpCurrencySymbol = sym;
    cur1(L"en-US", 0, L"-1234567.5", &f, 128, "fmt-neg8-grp32");
    cur1(L"en-US", 0, L"0.25", &f, 128, "fmt-noleadingzero");
    f.Grouping = 0; f.NegativeOrder = 15; f.PositiveOrder = 2;
    cur1(L"en-US", 0, L"-1234567.5", &f, 128, "fmt-neg15-grp0");
    cur1(L"en-US", 0, L"1234567.5", &f, 128, "fmt-pos2");
    f.NegativeOrder = 16;
    cur1(L"en-US", 0, L"-1", &f, 128, "fmt-neg16");
    f.NegativeOrder = 0; f.PositiveOrder = 4;
    cur1(L"en-US", 0, L"1", &f, 128, "fmt-pos4");
    f.PositiveOrder = 0; f.NumDigits = 10;
    cur1(L"en-US", 0, L"1", &f, 128, "fmt-digits10");
    f.NumDigits = 0; f.Grouping = 3;
    cur1(L"en-US", 0, L"-1234.5", &f, 128, "fmt-digits0");
    cur1(L"en-US", 0, L"-1234.4", &f, 128, "fmt-digits0-down");
    f.Grouping = 30;
    cur1(L"en-US", 0, L"1234567", &f, 128, "fmt-grp30");
    f.Grouping = 321;
    cur1(L"en-US", 0, L"1234567890", &f, 128, "fmt-grp321");
    f.Grouping = 3;
    cur1(L"en-US", LOCALE_NOUSEROVERRIDE, L"1", &f, 128, "fmt-with-flags");
    f.lpDecimalSep = NULL;
    cur1(L"en-US", 0, L"1", &f, 128, "fmt-null-sep");
    {
        int i;
        char line[64];
        WCHAR v[] = L"-1234.5";
        f.lpDecimalSep = dec; f.NumDigits = 2; f.Grouping = 3; f.PositiveOrder = 0;
        for (i = 0; i <= 15; i++) {
            f.NegativeOrder = i;
            sprintf(line, "fmt-neg%d", i);
            cur1(L"en-US", 0, v, &f, 128, line);
        }
        for (i = 0; i <= 3; i++) {
            f.PositiveOrder = i;
            sprintf(line, "fmt-pos%d", i);
            cur1(L"en-US", 0, L"1234.5", &f, 128, line);
        }
    }
    {
        char out[64];
        int r;
        SetLastError(0);
        r = GetCurrencyFormatA(0x0409, 0, "-1234.5", NULL, out, sizeof out);
        printf("cur a-0409: ret %d err %lu out [%s]\n", r, GetLastError(), r ? out : "");
        SetLastError(0);
        r = GetCurrencyFormatW(0x0409, 0, L"-1234.5", NULL, NULL, 0);
        printf("cur w-0409-size: ret %d err %lu\n", r, GetLastError());
    }
}

/* ---- LdrLockLoaderLock, LdrUnlockLoaderLock ---- */
typedef LONG(NTAPI *ldr_lock_fn)(ULONG, ULONG *, ULONG_PTR *);
typedef LONG(NTAPI *ldr_unlock_fn)(ULONG, ULONG_PTR);
static ldr_lock_fn ldr_lock;
static ldr_unlock_fn ldr_unlock;
static DWORD WINAPI ldr_thread(void *arg) {
    ULONG state = 77;
    ULONG_PTR cookie = 0x55;
    LONG s = ldr_lock(2, &state, &cookie); /* try only, while the main thread holds it */
    printf("ldr other-thread-try: status %#lx state %lu cookie-zero %d\n", s, state, cookie == 0);
    if (s == 0 && state == 1) ldr_unlock(0, cookie);
    (void)arg;
    return 0;
}
static void ldr(void) {
    ULONG state = 77;
    ULONG_PTR c1 = 0x55, c2 = 0x55, c3;
    LONG s;
    DWORD tid = GetCurrentThreadId();
    ldr_lock = (ldr_lock_fn)GetProcAddress(ntdll, "LdrLockLoaderLock");
    ldr_unlock = (ldr_unlock_fn)GetProcAddress(ntdll, "LdrUnlockLoaderLock");
    s = ldr_lock(0, &state, &c1);
    printf("ldr lock: status %#lx state %lu cookie-nonzero %d tid-bits %d low16 %#lx\n", s, state, c1 != 0,
           ((c1 >> 16) & 0xFFF) == (tid & 0xFFF), (unsigned long)(c1 & 0xFFFF));
    printf("ldr cookie-high: %#lx\n", (unsigned long)((c1 >> 28) & 0xF));
    s = ldr_lock(0, NULL, &c2);
    printf("ldr lock-nested-no-state: status %#lx differs %d low16 %#lx\n", s, c2 != c1, (unsigned long)(c2 & 0xFFFF));
    state = 77;
    s = ldr_lock(2, &state, &c3);
    printf("ldr lock-try-owned: status %#lx state %lu low16 %#lx\n", s, state, (unsigned long)(c3 & 0xFFFF));
    if (s == 0 && state == 1) ldr_unlock(0, c3);
    {
        HANDLE t = CreateThread(NULL, 0, ldr_thread, NULL, 0, NULL);
        WaitForSingleObject(t, 5000);
        CloseHandle(t);
    }
    printf("ldr unlock-bad-cookie: status %#lx\n", ldr_unlock(0, c1 ^ 0x10000));
    printf("ldr unlock-zero-cookie: status %#lx\n", ldr_unlock(0, 0));
    printf("ldr unlock-out-of-order: status %#lx\n", ldr_unlock(0, c1));
    printf("ldr unlock-inner: status %#lx\n", ldr_unlock(0, c2));
    printf("ldr unlock-again: status %#lx\n", ldr_unlock(0, c2));
    printf("ldr unlock-bad-flags: status %#lx\n", ldr_unlock(4, c2));
    state = 77;
    s = ldr_lock(4, &state, &c1);
    printf("ldr lock-bad-flags: status %#lx state %lu\n", s, state);
    SAFE(s, ldr_lock(2, NULL, &c1));
    printf("ldr lock-try-null-state: status %#lx\n", s);
    if (s == 0) ldr_unlock(0, c1);
    state = 77;
    SAFE(s, ldr_lock(0, &state, NULL));
    printf("ldr lock-null-cookie: status %#lx state %lu\n", s, state);
    state = 77;
    s = ldr_lock(1, &state, &c1); /* LDR_LOCK_LOADER_LOCK_FLAG_RAISE_ON_ERRORS */
    printf("ldr lock-raise: status %#lx state %lu\n", s, state);
    if (s == 0) ldr_unlock(1, c1);
    {
        /* Cookies of successive locks: their low 16 bits count. */
        ULONG_PTR a, b;
        ldr_lock(0, NULL, &a);
        ldr_unlock(0, a);
        ldr_lock(0, NULL, &b);
        ldr_unlock(0, b);
        printf("ldr successive: low16-step %ld\n", (long)((b & 0xFFFF) - (a & 0xFFFF)));
    }
}

/* ---- NtDeleteKey ---- */
typedef LONG(NTAPI *nt_delete_key_fn)(HANDLE);
static void ntdel(void) {
    nt_delete_key_fn del = (nt_delete_key_fn)GetProcAddress(ntdll, "NtDeleteKey");
    HKEY k, sub, ro, again;
    DWORD n;
    LONG r;
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\otw-vsc2197");
    RegCreateKeyExA(HKEY_CURRENT_USER, "Software\\otw-vsc2197", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL);
    RegCreateKeyExA(k, "child", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL);
    RegSetValueExA(k, "v", 0, REG_DWORD, (const BYTE *)"\1\0\0\0", 4);
    printf("ntdel with-subkey: status %#lx\n", del(k));
    printf("ntdel subkey: status %#lx\n", del(sub));
    r = RegQueryInfoKeyA(sub, NULL, NULL, NULL, &n, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
    printf("ntdel query-deleted: ret %ld\n", r);
    printf("ntdel subkey-again: status %#lx\n", del(sub));
    r = RegSetValueExA(sub, "x", 0, REG_DWORD, (const BYTE *)"\1\0\0\0", 4);
    printf("ntdel set-value-deleted: ret %ld\n", r);
    r = RegCreateKeyExA(sub, "grandchild", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &again, NULL);
    printf("ntdel create-under-deleted: ret %ld\n", r);
    r = RegOpenKeyExA(k, "child", 0, KEY_READ, &again);
    printf("ntdel open-deleted-by-name: ret %ld\n", r);
    RegCloseKey(sub);
    RegCreateKeyExA(k, "child", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL);
    RegOpenKeyExA(k, "child", 0, KEY_READ, &ro);
    printf("ntdel no-delete-access: status %#lx\n", del(ro));
    RegCloseKey(ro);
    RegOpenKeyExA(k, "child", 0, DELETE, &ro);
    printf("ntdel delete-access-only: status %#lx\n", del(ro));
    r = RegQueryInfoKeyA(sub, NULL, NULL, NULL, &n, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
    printf("ntdel other-handle-after: ret %ld\n", r);
    RegCloseKey(ro);
    RegCloseKey(sub);
    r = RegQueryInfoKeyA(k, NULL, NULL, NULL, &n, NULL, NULL, NULL, NULL, NULL, NULL, NULL);
    printf("ntdel parent-subkeys: ret %ld subkeys %lu\n", r, n);
    printf("ntdel parent-with-value: status %#lx\n", del(k));
    RegCloseKey(k);
    printf("ntdel null: status %#lx\n", del(NULL));
    printf("ntdel predefined-hkcu: status %#lx\n", del((HANDLE)HKEY_CURRENT_USER));
    {
        HANDLE e = CreateEventA(NULL, FALSE, FALSE, NULL);
        printf("ntdel event: status %#lx\n", del(e));
        CloseHandle(e);
    }
    RegOpenKeyExA(HKEY_LOCAL_MACHINE, "SOFTWARE", 0, KEY_ALL_ACCESS, &ro);
    r = RegOpenKeyExA(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft", 0, KEY_READ | DELETE, &ro);
    printf("ntdel hklm-open: ret %ld\n", r);
    RegDeleteTreeA(HKEY_CURRENT_USER, "Software\\otw-vsc2197");
}

/* ---- WSASetServiceW ---- */
static void wsasvc(void) {
    WSADATA d;
    WSAQUERYSETW q;
    GUID g = {0x12345678, 0x1234, 0x1234, {1, 2, 3, 4, 5, 6, 7, 8}};
    int r;
    memset(&q, 0, sizeof q);
    q.dwSize = sizeof q;
    q.lpszServiceInstanceName = L"otw-vsc2197";
    q.lpServiceClassId = &g;
    q.dwNameSpace = NS_DNS;
    r = WSASetServiceW(&q, RNRSERVICE_REGISTER, 0);
    printf("wsasvc before-startup: ret %d err %d\n", r, WSAGetLastError());
    WSAStartup(MAKEWORD(2, 2), &d);
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_REGISTER, 0);
    printf("wsasvc register-dns: ret %d err %d\n", r, WSAGetLastError());
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_DEREGISTER, 0);
    printf("wsasvc deregister-dns: ret %d err %d\n", r, WSAGetLastError());
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_DELETE, 0);
    printf("wsasvc delete-dns: ret %d err %d\n", r, WSAGetLastError());
    WSASetLastError(0);
    r = WSASetServiceW(&q, (WSAESETSERVICEOP)7, 0);
    printf("wsasvc op7: ret %d err %d\n", r, WSAGetLastError());
    q.dwNameSpace = NS_ALL;
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_REGISTER, 0);
    printf("wsasvc register-all: ret %d err %d\n", r, WSAGetLastError());
    q.dwNameSpace = NS_NLA;
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_REGISTER, 0);
    printf("wsasvc register-nla: ret %d err %d\n", r, WSAGetLastError());
    q.dwNameSpace = 9999;
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_REGISTER, 0);
    printf("wsasvc register-ns9999: ret %d err %d\n", r, WSAGetLastError());
    q.dwNameSpace = NS_DNS;
    q.dwSize = 8;
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_REGISTER, 0);
    printf("wsasvc size8: ret %d err %d\n", r, WSAGetLastError());
    q.dwSize = sizeof q;
    q.lpServiceClassId = NULL;
    WSASetLastError(0);
    r = WSASetServiceW(&q, RNRSERVICE_REGISTER, 0);
    printf("wsasvc no-class: ret %d err %d\n", r, WSAGetLastError());
    WSASetLastError(0);
    r = WSASetServiceW(NULL, RNRSERVICE_REGISTER, 0);
    printf("wsasvc null: ret %d err %d\n", r, WSAGetLastError());
    WSACleanup();
}

/* ---- CertCompareCertificateName, CertGetIntendedKeyUsage,
 *      CryptVerifyCertificateSignatureEx ---- */
static void hex(const BYTE *b, DWORD n) {
    DWORD i;
    for (i = 0; i < n; i++) printf("%02x", b[i]);
}
static void usage_case(const char *what, BYTE *ku, DWORD kun, int cb, int other_ext) {
    CERT_INFO ci;
    CERT_EXTENSION ext[2];
    BYTE enc[64], out[8];
    DWORD encn = sizeof enc;
    CRYPT_BIT_BLOB bits;
    BOOL r;
    int n = 0;
    memset(&ci, 0, sizeof ci);
    memset(out, 0xCC, sizeof out);
    if (other_ext) {
        ext[n].pszObjId = szOID_BASIC_CONSTRAINTS2;
        ext[n].fCritical = FALSE;
        ext[n].Value.cbData = 2;
        ext[n].Value.pbData = (BYTE *)"\x30\x00";
        n++;
    }
    if (ku) {
        bits.cbData = kun;
        bits.pbData = ku;
        bits.cUnusedBits = 0;
        CryptEncodeObject(X509_ASN_ENCODING, X509_KEY_USAGE, &bits, enc, &encn);
        ext[n].pszObjId = szOID_KEY_USAGE;
        ext[n].fCritical = TRUE;
        ext[n].Value.cbData = encn;
        ext[n].Value.pbData = enc;
        n++;
    }
    ci.cExtension = n;
    ci.rgExtension = n ? ext : NULL;
    SetLastError(0x1234);
    r = CertGetIntendedKeyUsage(X509_ASN_ENCODING, &ci, cb ? out : NULL, cb);
    printf("cert usage %s: ret %d err %#lx out ", what, r, GetLastError());
    hex(out, sizeof out);
    printf("\n");
}
static void cert(void) {
    BYTE n1[] = {0x30, 0x0f, 0x31, 0x0d, 0x30, 0x0b, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x04, 'o', 't', 'w', '1'};
    BYTE n2[] = {0x30, 0x0f, 0x31, 0x0d, 0x30, 0x0b, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x04, 'o', 't', 'w', '2'};
    BYTE n1p[] = {0x30, 0x0f, 0x31, 0x0d, 0x30, 0x0b, 0x06, 0x03, 0x55, 0x04, 0x03, 0x13, 0x04, 'o', 't', 'w', '1'};
    BYTE n1u[] = {0x30, 0x0f, 0x31, 0x0d, 0x30, 0x0b, 0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, 0x04, 'O', 'T', 'W', '1'};
    CERT_NAME_BLOB a, b;
    BYTE ku1[] = {0xA0}, ku2[] = {0x86, 0x80}, ku0[] = {0x00};
    a.cbData = sizeof n1; a.pbData = n1;
    b.cbData = sizeof n1; b.pbData = n1;
    SetLastError(0x1234);
    LAST("cert compare-same: ret %d", CertCompareCertificateName(X509_ASN_ENCODING, &a, &b));
    b.pbData = n2;
    SetLastError(0x1234);
    LAST("cert compare-other: ret %d", CertCompareCertificateName(X509_ASN_ENCODING, &a, &b));
    b.pbData = n1p;
    SetLastError(0x1234);
    LAST("cert compare-printable-vs-utf8: ret %d", CertCompareCertificateName(X509_ASN_ENCODING, &a, &b));
    b.pbData = n1u;
    SetLastError(0x1234);
    LAST("cert compare-case: ret %d", CertCompareCertificateName(X509_ASN_ENCODING, &a, &b));
    b.pbData = n1; b.cbData = sizeof n1 - 1;
    SetLastError(0x1234);
    LAST("cert compare-shorter: ret %d", CertCompareCertificateName(X509_ASN_ENCODING, &a, &b));
    a.cbData = 0; b.cbData = 0;
    SetLastError(0x1234);
    LAST("cert compare-empty: ret %d", CertCompareCertificateName(X509_ASN_ENCODING, &a, &b));
    a.cbData = 3; a.pbData = (BYTE *)"abc"; b.cbData = 3; b.pbData = (BYTE *)"abc";
    SetLastError(0x1234);
    LAST("cert compare-not-der: ret %d", CertCompareCertificateName(X509_ASN_ENCODING, &a, &b));
    SetLastError(0x1234);
    LAST("cert compare-enc0: ret %d", CertCompareCertificateName(0, &a, &b));
    usage_case("none", NULL, 0, 2, 0);
    usage_case("none-other-ext", NULL, 0, 2, 1);
    usage_case("a0", ku1, 1, 2, 0);
    usage_case("a0-after-other", ku1, 1, 2, 1);
    usage_case("a0-cb1", ku1, 1, 1, 0);
    usage_case("a0-cb8", ku1, 1, 8, 0);
    usage_case("a0-cb0", ku1, 1, 0, 0);
    usage_case("8680", ku2, 2, 2, 0);
    usage_case("8680-cb1", ku2, 2, 1, 0);
    usage_case("zero", ku0, 1, 2, 0);
    {
        CERT_INFO ci;
        CERT_EXTENSION ext;
        BYTE out[2] = {0xCC, 0xCC};
        BOOL r;
        memset(&ci, 0, sizeof ci);
        ext.pszObjId = szOID_KEY_USAGE;
        ext.fCritical = TRUE;
        ext.Value.cbData = 3;
        ext.Value.pbData = (BYTE *)"\x04\x01\x00";
        ci.cExtension = 1;
        ci.rgExtension = &ext;
        SetLastError(0x1234);
        r = CertGetIntendedKeyUsage(X509_ASN_ENCODING, &ci, out, 2);
        printf("cert usage bad-encoding: ret %d err %#lx out %02x%02x\n", r, GetLastError(), out[0], out[1]);
    }
    /* CryptVerifyCertificateSignatureEx on a self-signed root of the
     * machine's store (its own key), and on that root changed by a bit. */
    {
        HCERTSTORE root = CertOpenSystemStoreA(0, "ROOT");
        PCCERT_CONTEXT c = NULL, rsa = NULL, ec = NULL;
        while ((c = CertEnumCertificatesInStore(root, c)) != NULL) {
            if (!CertCompareCertificateName(X509_ASN_ENCODING, &c->pCertInfo->Subject, &c->pCertInfo->Issuer))
                continue;
            if (!rsa && !strcmp(c->pCertInfo->SubjectPublicKeyInfo.Algorithm.pszObjId, szOID_RSA_RSA) &&
                !strcmp(c->pCertInfo->SignatureAlgorithm.pszObjId, szOID_RSA_SHA256RSA))
                rsa = CertDuplicateCertificateContext(c);
            if (!ec && !strcmp(c->pCertInfo->SubjectPublicKeyInfo.Algorithm.pszObjId, szOID_ECC_PUBLIC_KEY))
                ec = CertDuplicateCertificateContext(c);
        }
        printf("cert roots: rsa-sha256 %d ec %d\n", rsa != NULL, ec != NULL);
        if (rsa) {
            CRYPT_DATA_BLOB blob;
            BYTE *copy = malloc(rsa->cbCertEncoded);
            BOOL r;
            blob.cbData = rsa->cbCertEncoded;
            blob.pbData = rsa->pbCertEncoded;
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                  CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-rsa-blob-pubkey: ret %d", r);
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_CERT,
                                                  (void *)rsa, CRYPT_VERIFY_CERT_SIGN_ISSUER_CERT, (void *)rsa, 0,
                                                  NULL);
            LAST("cert verify-rsa-cert-cert: ret %d", r);
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_CERT,
                                                  (void *)rsa, CRYPT_VERIFY_CERT_SIGN_ISSUER_NULL, NULL, 0, NULL);
            LAST("cert verify-rsa-issuer-null: ret %d", r);
            memcpy(copy, rsa->pbCertEncoded, rsa->cbCertEncoded);
            copy[rsa->cbCertEncoded - 1] ^= 1; /* in the signature */
            blob.pbData = copy;
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                  CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-rsa-bad-signature: ret %d", r);
            memcpy(copy, rsa->pbCertEncoded, rsa->cbCertEncoded);
            /* A byte of the to-be-signed part: past the outer and the
             * tbs headers, in the serial number. */
            copy[15] ^= 1;
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                  CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-rsa-bad-tbs: ret %d", r);
            blob.cbData = 5;
            blob.pbData = (BYTE *)"\x30\x03\x02\x01\x00";
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                  CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-garbage: ret %d", r);
            blob.cbData = rsa->cbCertEncoded;
            blob.pbData = rsa->pbCertEncoded;
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, 9, &blob, CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-subject-type9: ret %d", r);
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob, 9,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-issuer-type9: ret %d", r);
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, 0, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                  CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-encoding0: ret %d", r);
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                  CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo, 0x80, NULL);
            LAST("cert verify-flags80: ret %d", r);
            if (ec) {
                SetLastError(0x1234);
                r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                      CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                      &ec->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
                LAST("cert verify-rsa-with-ec-key: ret %d", r);
            }
            {
                /* The other RSA-SHA256 root's key. */
                PCCERT_CONTEXT o = NULL;
                while ((o = CertEnumCertificatesInStore(root, o)) != NULL) {
                    if (!strcmp(o->pCertInfo->SubjectPublicKeyInfo.Algorithm.pszObjId, szOID_RSA_RSA) &&
                        !CertComparePublicKeyInfo(X509_ASN_ENCODING, &o->pCertInfo->SubjectPublicKeyInfo,
                                                  &rsa->pCertInfo->SubjectPublicKeyInfo))
                        break;
                }
                if (o) {
                    SetLastError(0x1234);
                    r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB,
                                                          &blob, CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                          &o->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
                    LAST("cert verify-rsa-other-key: ret %d", r);
                    CertFreeCertificateContext(o);
                }
            }
            printf("cert rsa-root: %u bytes, b64 follows\n", rsa->cbCertEncoded);
            {
                char b64[8192];
                DWORD bn = sizeof b64;
                if (CryptBinaryToStringA(rsa->pbCertEncoded, rsa->cbCertEncoded, CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
                                         b64, &bn))
                    printf("cert rsa-root-b64: %s\n", b64);
            }
            free(copy);
        }
        if (ec) {
            CRYPT_DATA_BLOB blob;
            BOOL r;
            blob.cbData = ec->cbCertEncoded;
            blob.pbData = ec->pbCertEncoded;
            SetLastError(0x1234);
            r = CryptVerifyCertificateSignatureEx(0, X509_ASN_ENCODING, CRYPT_VERIFY_CERT_SIGN_SUBJECT_BLOB, &blob,
                                                  CRYPT_VERIFY_CERT_SIGN_ISSUER_PUBKEY,
                                                  &ec->pCertInfo->SubjectPublicKeyInfo, 0, NULL);
            LAST("cert verify-ec-blob-pubkey: ret %d", r);
            printf("cert ec-sigalg: %s\n", ec->pCertInfo->SignatureAlgorithm.pszObjId);
            {
                char b64[8192];
                DWORD bn = sizeof b64;
                if (CryptBinaryToStringA(ec->pbCertEncoded, ec->cbCertEncoded, CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
                                         b64, &bn))
                    printf("cert ec-root-b64: %s\n", b64);
            }
        }
    }
}

/* ---- MIDI ---- */
static void CALLBACK midi_cb(HMIDIIN h, UINT m, DWORD_PTR i, DWORD_PTR a, DWORD_PTR b) {
    (void)h; (void)m; (void)i; (void)a; (void)b;
}
static void midi(void) {
    UINT ni = midiInGetNumDevs(), no = midiOutGetNumDevs();
    HMIDIIN hi = (HMIDIIN)0x1234;
    HMIDIOUT ho = (HMIDIOUT)0x1234;
    MIDIINCAPSW ic;
    MIDIHDR hdr;
    char data[16];
    memset(&hdr, 0, sizeof hdr);
    hdr.lpData = data;
    hdr.dwBufferLength = sizeof data;
    MMRESULT m;
    printf("midi devices: in %u out %u\n", ni, no);
    m = midiInOpen(&hi, ni + 5, 0, 0, CALLBACK_NULL);
    printf("midi in-open-bad-id: ret %u handle %s\n", m, hi == (HMIDIIN)0x1234 ? "kept" : hi ? "set" : "null");
    hi = (HMIDIIN)0x1234;
    m = midiInOpen(&hi, ni, 0, 0, CALLBACK_NULL);
    printf("midi in-open-numdevs: ret %u handle %s\n", m, hi == (HMIDIIN)0x1234 ? "kept" : hi ? "set" : "null");
    hi = (HMIDIIN)0x1234;
    m = midiInOpen(&hi, (UINT)-1, 0, 0, CALLBACK_NULL);
    printf("midi in-open-mapper: ret %u handle %s\n", m, hi == (HMIDIIN)0x1234 ? "kept" : hi ? "set" : "null");
    if (m == 0) midiInClose(hi);
    hi = (HMIDIIN)0x1234;
    m = midiInOpen(&hi, 0, (DWORD_PTR)midi_cb, 0, 0x70000);
    printf("midi in-open-bad-flags: ret %u\n", m);
    if (m == 0) midiInClose(hi);
    SAFE(m, midiInOpen(NULL, 0, 0, 0, CALLBACK_NULL));
    printf("midi in-open-null-out: ret %u\n", m);
    printf("midi in-caps-bad-id: ret %u\n", midiInGetDevCapsW(ni + 5, &ic, sizeof ic));
    printf("midi in-caps-numdevs: ret %u\n", midiInGetDevCapsW(ni, &ic, sizeof ic));
    printf("midi in-caps-size0: ret %u\n", midiInGetDevCapsW(0, &ic, 0));
    SAFE(m, midiInGetDevCapsW(0, NULL, sizeof ic));
    printf("midi in-caps-null: ret %u\n", m);
    printf("midi in-caps-mapper: ret %u\n", midiInGetDevCapsW((UINT_PTR)-1, &ic, sizeof ic));
    printf("midi in-caps-bad-id-size0: ret %u\n", midiInGetDevCapsW(ni + 5, &ic, 0));
    printf("midi in-close-null: ret %u\n", midiInClose(NULL));
    printf("midi in-close-bad: ret %u\n", midiInClose((HMIDIIN)0x1234));
    printf("midi in-start-null: ret %u\n", midiInStart(NULL));
    printf("midi in-reset-null: ret %u\n", midiInReset(NULL));
    printf("midi in-prepare-null: ret %u\n", midiInPrepareHeader(NULL, &hdr, sizeof hdr));
    printf("midi in-unprepare-null: ret %u\n", midiInUnprepareHeader(NULL, &hdr, sizeof hdr));
    printf("midi in-addbuffer-null: ret %u\n", midiInAddBuffer(NULL, &hdr, sizeof hdr));
    SAFE(m, midiInPrepareHeader(NULL, NULL, sizeof hdr));
    printf("midi in-prepare-null-hdr: ret %u\n", m);
    printf("midi in-prepare-small: ret %u\n", midiInPrepareHeader(NULL, &hdr, 4));
    printf("midi out-close-null: ret %u\n", midiOutClose(NULL));
    printf("midi out-close-bad: ret %u\n", midiOutClose((HMIDIOUT)0x1234));
    printf("midi out-reset-null: ret %u\n", midiOutReset(NULL));
    printf("midi out-shortmsg-null: ret %u\n", midiOutShortMsg(NULL, 0x90));
    printf("midi out-longmsg-null: ret %u\n", midiOutLongMsg(NULL, &hdr, sizeof hdr));
    printf("midi out-prepare-null: ret %u\n", midiOutPrepareHeader(NULL, &hdr, sizeof hdr));
    printf("midi out-unprepare-null: ret %u\n", midiOutUnprepareHeader(NULL, &hdr, sizeof hdr));
    SAFE(m, midiOutPrepareHeader(NULL, NULL, sizeof hdr));
    printf("midi out-prepare-null-hdr: ret %u\n", m);
    printf("midi hdr-flags-after: %#lx\n", hdr.dwFlags);
    m = midiOutOpen(&ho, no + 5, 0, 0, CALLBACK_NULL);
    printf("midi out-open-bad-id: ret %u handle %s\n", m, ho == (HMIDIOUT)0x1234 ? "kept" : ho ? "set" : "null");
    printf("midi out-caps-bad-id: ret %u\n", midiOutGetDevCapsW(no + 5, NULL, 0));
    printf("midi in-num-again: %u\n", midiInGetNumDevs());
    if (no > 0) {
        /* The device the runner has (Microsoft GS Wavetable Synth on a
         * desktop): a handle's answers. */
        MMRESULT r = midiOutOpen(&ho, 0, 0, 0, CALLBACK_NULL);
        printf("midi out-open-0: ret %u\n", r);
        if (r == 0) {
            printf("midi out-longmsg-unprepared: ret %u\n", midiOutLongMsg(ho, &hdr, sizeof hdr));
            printf("midi out-unprepare-unprepared: ret %u\n", midiOutUnprepareHeader(ho, &hdr, sizeof hdr));
            printf("midi out-prepare: ret %u flags %#lx\n", midiOutPrepareHeader(ho, &hdr, sizeof hdr), hdr.dwFlags);
            printf("midi out-prepare-small: ret %u\n", midiOutPrepareHeader(ho, &hdr, 4));
            printf("midi out-shortmsg: ret %u\n", midiOutShortMsg(ho, 0x00403C90));
            printf("midi out-reset: ret %u\n", midiOutReset(ho));
            printf("midi out-unprepare: ret %u flags %#lx\n", midiOutUnprepareHeader(ho, &hdr, sizeof hdr), hdr.dwFlags);
            printf("midi out-close: ret %u\n", midiOutClose(ho));
            printf("midi out-close-again: ret %u\n", midiOutClose(ho));
        }
    }
}

/* ---- CreateRemoteThreadEx ---- */
static DWORD WINAPI crt_thread(void *arg) {
    return (DWORD)(ULONG_PTR)arg + 1;
}
static void crt(void) {
    DWORD tid = 0, code = 0;
    HANDLE t;
    SIZE_T size = 0;
    LPPROC_THREAD_ATTRIBUTE_LIST list;
    GROUP_AFFINITY ga;
    SetLastError(0);
    t = CreateRemoteThreadEx(GetCurrentProcess(), NULL, 0, crt_thread, (void *)41, 0, NULL, &tid);
    LAST("crt self: handle %d tid-set %d", t != NULL, tid != 0);
    if (t) {
        WaitForSingleObject(t, 5000);
        GetExitCodeThread(t, &code);
        printf("crt self-exit: %lu same-tid %d\n", code, GetThreadId(t) == tid);
        CloseHandle(t);
    }
    InitializeProcThreadAttributeList(NULL, 1, 0, &size);
    list = HeapAlloc(GetProcessHeap(), 0, size);
    InitializeProcThreadAttributeList(list, 1, 0, &size);
    memset(&ga, 0, sizeof ga);
    ga.Mask = 1;
    ga.Group = 0;
    UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_GROUP_AFFINITY, &ga, sizeof ga, NULL, NULL);
    tid = 0;
    SetLastError(0);
    t = CreateRemoteThreadEx(GetCurrentProcess(), NULL, 0, crt_thread, (void *)1, 0, list, &tid);
    LAST("crt group-affinity: handle %d tid-set %d", t != NULL, tid != 0);
    if (t) {
        WaitForSingleObject(t, 5000);
        GetExitCodeThread(t, &code);
        printf("crt group-affinity-exit: %lu\n", code);
        CloseHandle(t);
    }
    tid = 0;
    SetLastError(0);
    t = CreateRemoteThreadEx(GetCurrentProcess(), NULL, 0, crt_thread, (void *)1, CREATE_SUSPENDED, NULL, &tid);
    LAST("crt suspended: handle %d", t != NULL);
    if (t) {
        printf("crt suspended-wait: %#lx\n", WaitForSingleObject(t, 100));
        printf("crt resume: %lu\n", ResumeThread(t));
        WaitForSingleObject(t, 5000);
        CloseHandle(t);
    }
    SetLastError(0);
    t = CreateRemoteThreadEx(GetCurrentProcess(), NULL, 0, crt_thread, NULL, 0, NULL, NULL);
    LAST("crt null-tid: handle %d", t != NULL);
    if (t) { WaitForSingleObject(t, 5000); CloseHandle(t); }
    SetLastError(0);
    t = CreateRemoteThreadEx(NULL, NULL, 0, crt_thread, NULL, 0, NULL, NULL);
    LAST("crt null-process: handle %d", t != NULL);
    if (t) CloseHandle(t);
    {
        HANDLE q = OpenProcess(PROCESS_QUERY_INFORMATION, FALSE, GetCurrentProcessId());
        SetLastError(0);
        t = CreateRemoteThreadEx(q, NULL, 0, crt_thread, NULL, 0, NULL, NULL);
        LAST("crt query-only-handle: handle %d", t != NULL);
        if (t) { WaitForSingleObject(t, 5000); CloseHandle(t); }
        CloseHandle(q);
        q = OpenProcess(PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION |
                            PROCESS_VM_WRITE | PROCESS_VM_READ, FALSE, GetCurrentProcessId());
        SetLastError(0);
        t = CreateRemoteThreadEx(q, NULL, 0, crt_thread, NULL, 0, NULL, NULL);
        LAST("crt opened-self: handle %d", t != NULL);
        if (t) { WaitForSingleObject(t, 5000); CloseHandle(t); }
        CloseHandle(q);
    }
    SetLastError(0);
    t = CreateRemoteThreadEx(GetCurrentProcess(), NULL, 0, crt_thread, NULL, 0x80000000, NULL, NULL);
    LAST("crt bad-flags: handle %d", t != NULL);
    if (t) { WaitForSingleObject(t, 5000); CloseHandle(t); }
    SetLastError(0);
    t = CreateRemoteThread(GetCurrentProcess(), NULL, 0, crt_thread, (void *)6, 0, &tid);
    LAST("crt plain-self: handle %d", t != NULL);
    if (t) {
        WaitForSingleObject(t, 5000);
        GetExitCodeThread(t, &code);
        printf("crt plain-self-exit: %lu\n", code);
        CloseHandle(t);
    }
}

/* ---- What the DLLs export ---- */
static void exports(void) {
    static const char *const list[][2] = {
        {"kernel32.dll", "HeapLock"}, {"kernel32.dll", "HeapWalk"}, {"kernel32.dll", "VirtualLock"},
        {"kernel32.dll", "GetProcessIoCounters"}, {"kernel32.dll", "K32QueryWorkingSetEx"},
        {"kernel32.dll", "PowerCreateRequest"}, {"kernel32.dll", "GetPackagePathByFullName"},
        {"kernel32.dll", "GetPackagesByPackageFamily"}, {"kernel32.dll", "GetCurrencyFormatEx"},
        {"kernel32.dll", "CreateRemoteThreadEx"}, {"kernelbase.dll", "CreateRemoteThreadEx"},
        {"kernelbase.dll", "GetFileInformationByName"}, {"kernel32.dll", "GetFileInformationByName"},
        {"kernelbase.dll", "MapViewOfFile3"}, {"ntdll.dll", "LdrLockLoaderLock"}, {"ntdll.dll", "NtDeleteKey"},
        {"ntdll.dll", "ZwDeleteKey"}, {"ws2_32.dll", "WSASetServiceW"}, {"ws2_32.dll", "WSASetServiceA"},
        {"crypt32.dll", "CertCompareCertificateName"}, {"crypt32.dll", "CertGetIntendedKeyUsage"},
        {"crypt32.dll", "CryptVerifyCertificateSignatureEx"}, {"powrprof.dll", "PowerRegisterSuspendResumeNotification"},
        {"powrprof.dll", "PowerUnregisterSuspendResumeNotification"}, {"winmm.dll", "midiInOpen"},
    };
    size_t i;
    for (i = 0; i < sizeof list / sizeof list[0]; i++) {
        HMODULE m = LoadLibraryA(list[i][0]);
        printf("export %s!%s: %s\n", list[i][0], list[i][1], m && GetProcAddress(m, list[i][1]) ? "yes" : "no");
    }
}

int main(int argc, char **argv) {
    const char *s = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    ntdll = GetModuleHandleA("ntdll.dll");
    if (!strcmp(s, "heap")) heap();
    else if (!strcmp(s, "vlock")) vlock();
    else if (!strcmp(s, "ioc")) ioc();
    else if (!strcmp(s, "qws")) qws();
    else if (!strcmp(s, "power")) power();
    else if (!strcmp(s, "ppow")) ppow();
    else if (!strcmp(s, "pkg")) pkg();
    else if (!strcmp(s, "cur")) cur();
    else if (!strcmp(s, "ldr")) ldr();
    else if (!strcmp(s, "ntdel")) ntdel();
    else if (!strcmp(s, "wsasvc")) wsasvc();
    else if (!strcmp(s, "cert")) cert();
    else if (!strcmp(s, "midi")) midi();
    else if (!strcmp(s, "crt")) crt();
    else if (!strcmp(s, "exports")) exports();
    else {
        printf("usage: vsc2197 SECTION\n");
        return 2;
    }
    return 0;
}
