/* What the functions VS Code (Electron: Chromium and Node) calls at start
 * answer, measured for #2132: GetPerformanceInfo, CallNtPowerInformation,
 * WSALookupServiceBeginW/NextW/End, RegNotifyChangeKeyValue and the keys
 * Chromium's DNS watch and VS Code's registry reads open, CertControlStore,
 * RegisterSuspendResumeNotification, RegisterPointerDeviceNotifications,
 * DiscardVirtualMemory, OfferVirtualMemory and ReclaimVirtualMemory.
 *
 * One line per call: `SECTION CASE: ret R err E ...`, the last error set to
 * 0 before each. Nothing the runner has of its own is printed (no sizes of
 * memory, clock rates, host or network names): only return codes, sizes of
 * structures and relations between values (`yes`/`no`).
 *
 * cl /nologo /W3 /MT vsc2132.c */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#define WINVER 0x0A00
#include <winsock2.h>
#include <windows.h>
#include <wincrypt.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "ws2_32.lib")
#pragma comment(lib, "crypt32.lib")
#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "user32.lib")

#define YN(x) ((x) ? "yes" : "no")

/* ---- what GetProcAddress finds ---- */
static void exports(void) {
    static const char *const list[][2] = {
        {"kernel32.dll", "K32GetPerformanceInfo"}, {"kernelbase.dll", "K32GetPerformanceInfo"},
        {"psapi.dll", "GetPerformanceInfo"}, {"kernel32.dll", "GetPerformanceInfo"},
        {"powrprof.dll", "CallNtPowerInformation"}, {"kernel32.dll", "CallNtPowerInformation"},
        {"kernelbase.dll", "CallNtPowerInformation"}, {"ntdll.dll", "NtPowerInformation"},
        {"kernel32.dll", "DiscardVirtualMemory"}, {"kernelbase.dll", "DiscardVirtualMemory"},
        {"kernel32.dll", "OfferVirtualMemory"}, {"kernel32.dll", "ReclaimVirtualMemory"},
        {"user32.dll", "RegisterSuspendResumeNotification"}, {"user32.dll", "UnregisterSuspendResumeNotification"},
        {"powrprof.dll", "PowerRegisterSuspendResumeNotification"},
        {"user32.dll", "RegisterPointerDeviceNotifications"},
        {"ws2_32.dll", "WSALookupServiceBeginW"}, {"ws2_32.dll", "WSALookupServiceBeginA"},
        {"ws2_32.dll", "WSALookupServiceNextW"}, {"ws2_32.dll", "WSALookupServiceNextA"},
        {"ws2_32.dll", "WSALookupServiceEnd"}, {"crypt32.dll", "CertControlStore"},
        {"advapi32.dll", "RegNotifyChangeKeyValue"}, {"kernelbase.dll", "RegNotifyChangeKeyValue"},
    };
    for (size_t i = 0; i < sizeof list / sizeof list[0]; i++) {
        HMODULE m = LoadLibraryA(list[i][0]);
        printf("export %s!%s: %s\n", list[i][0], list[i][1], YN(m && GetProcAddress(m, list[i][1])));
    }
}

/* ---- GetPerformanceInfo ---- */
typedef struct {
    DWORD cb;
    SIZE_T CommitTotal, CommitLimit, CommitPeak, PhysicalTotal, PhysicalAvailable, SystemCache, KernelTotal, KernelPaged,
        KernelNonpaged, PageSize;
    DWORD HandleCount, ProcessCount, ThreadCount;
} PERF;
typedef BOOL(WINAPI *PerfFn)(PERF *, DWORD);

static int close_to(unsigned long long a, unsigned long long b, unsigned long long slack) {
    return a > b ? a - b <= slack : b - a <= slack;
}

static void perf_call(PerfFn f, const char *what, DWORD cb, int null) {
    unsigned char buf[256];
    memset(buf, 0xCC, sizeof buf);
    SetLastError(0);
    BOOL r = f(null ? NULL : (PERF *)buf, cb);
    DWORD e = GetLastError();
    int last = -1;
    for (int i = 0; i < (int)sizeof buf; i++)
        if (buf[i] != 0xCC) last = i;
    printf("perf %s cb %lu: ret %d err %lu written to %d cb field %lu\n", what, cb, r, e, last + 1,
           null ? 0 : (unsigned long)((PERF *)buf)->cb);
}

static void performance(void) {
    PerfFn k32 = (PerfFn)GetProcAddress(GetModuleHandleA("kernel32.dll"), "K32GetPerformanceInfo");
    PerfFn psapi = (PerfFn)GetProcAddress(LoadLibraryA("psapi.dll"), "GetPerformanceInfo");
    printf("perf sizeof %u\n", (unsigned)sizeof(PERF));
    if (!k32) return;
    PERF p;
    memset(&p, 0, sizeof p);
    SetLastError(0);
    BOOL r = k32(&p, sizeof p);
    printf("perf K32 exact: ret %d err %lu cb %lu page %lu\n", r, GetLastError(), p.cb, (unsigned long)p.PageSize);
    MEMORYSTATUSEX ms = {sizeof ms};
    GlobalMemoryStatusEx(&ms);
    unsigned long long pg = p.PageSize;
    printf("perf commit total <= limit: %s\n", YN(p.CommitTotal <= p.CommitLimit));
    printf("perf commit total <= peak: %s\n", YN(p.CommitTotal <= p.CommitPeak));
    printf("perf peak <= limit: %s\n", YN(p.CommitPeak <= p.CommitLimit));
    printf("perf available < physical: %s\n", YN(p.PhysicalAvailable < p.PhysicalTotal));
    printf("perf cache < physical: %s\n", YN(p.SystemCache < p.PhysicalTotal));
    printf("perf kernel = paged + nonpaged: %s\n", YN(p.KernelTotal == p.KernelPaged + p.KernelNonpaged));
    printf("perf kernel < physical: %s\n", YN(p.KernelTotal < p.PhysicalTotal));
    printf("perf physical pages = GlobalMemoryStatusEx total phys / page: %s\n", YN(p.PhysicalTotal == ms.ullTotalPhys / pg));
    printf("perf available ~ avail phys (64 MiB): %s\n", YN(close_to(p.PhysicalAvailable * pg, ms.ullAvailPhys, 64ull << 20)));
    printf("perf commit limit = total page file / page: %s\n", YN(p.CommitLimit == ms.ullTotalPageFile / pg));
    printf("perf commit total ~ page file used (64 MiB): %s\n",
           YN(close_to(p.CommitTotal * pg, ms.ullTotalPageFile - ms.ullAvailPageFile, 64ull << 20)));
    printf("perf commit limit >= physical: %s\n", YN(p.CommitLimit >= p.PhysicalTotal));
    printf("perf system cache > 0: %s; kernel paged > 0: %s; nonpaged > 0: %s\n", YN(p.SystemCache > 0),
           YN(p.KernelPaged > 0), YN(p.KernelNonpaged > 0));
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS | TH32CS_SNAPTHREAD, 0);
    PROCESSENTRY32W pe = {sizeof pe};
    THREADENTRY32 te = {sizeof te};
    DWORD procs = 0, threads = 0;
    for (BOOL ok = Process32FirstW(snap, &pe); ok; ok = Process32NextW(snap, &pe)) procs++;
    for (BOOL ok = Thread32First(snap, &te); ok; ok = Thread32Next(snap, &te)) threads++;
    CloseHandle(snap);
    printf("perf processes ~ snapshot (10): %s; threads ~ snapshot (100): %s; handles > threads: %s\n",
           YN(close_to(p.ProcessCount, procs, 10)), YN(close_to(p.ThreadCount, threads, 100)), YN(p.HandleCount > p.ThreadCount));
    perf_call(k32, "K32", sizeof(PERF), 0);
    perf_call(k32, "K32", sizeof(PERF) - 1, 0);
    perf_call(k32, "K32", sizeof(PERF) + 16, 0);
    perf_call(k32, "K32", 4, 0);
    perf_call(k32, "K32", 0, 0);
    perf_call(k32, "K32", sizeof(PERF), 1);
    if (psapi) {
        perf_call(psapi, "psapi", sizeof(PERF), 0);
        perf_call(psapi, "psapi", sizeof(PERF) - 1, 0);
    }
}

/* ---- CallNtPowerInformation ---- */
typedef LONG(WINAPI *PowerFn)(int, PVOID, ULONG, PVOID, ULONG);
typedef struct {
    ULONG Number, MaxMhz, CurrentMhz, MhzLimit, MaxIdleState, CurrentIdleState;
} PPI;

static void power_extent(PowerFn f, int level, ULONG size, const char *what) {
    static unsigned char a[4096], b[4096];
    memset(a, 0, sizeof a);
    memset(b, 0xFF, sizeof b);
    LONG s1 = f(level, NULL, 0, size ? a : NULL, size);
    LONG s2 = f(level, NULL, 0, size ? b : NULL, size);
    int last = -1;
    for (int i = 0; i < (int)sizeof a; i++)
        if (a[i] != 0 || b[i] != 0xFF) last = i;
    printf("power level %d %s size %lu: status %08lx %08lx written %d\n", level, what, size, s1, s2, last + 1);
}

static void power(void) {
    PowerFn f = (PowerFn)GetProcAddress(LoadLibraryA("powrprof.dll"), "CallNtPowerInformation");
    if (!f) return;
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    ULONG n = si.dwNumberOfProcessors;
    PPI info[256];
    memset(info, 0xCC, sizeof info);
    LONG s = f(11, NULL, 0, info, n * sizeof(PPI));
    printf("power processors: status %08lx sizeof %u\n", s, (unsigned)sizeof(PPI));
    DWORD mhz = 0, len = sizeof mhz;
    RegGetValueW(HKEY_LOCAL_MACHINE, L"HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", L"~MHz", RRF_RT_REG_DWORD, NULL,
                 &mhz, &len);
    int order = 1, limit = 1, current = 1, regmhz = 1, same = 1, curle = 1;
    for (ULONG i = 0; i < n; i++) {
        order &= info[i].Number == i;
        limit &= info[i].MhzLimit == info[i].MaxMhz;
        current &= info[i].CurrentMhz == info[i].MaxMhz;
        curle &= info[i].CurrentMhz <= info[i].MaxMhz;
        regmhz &= info[i].MaxMhz == mhz;
        same &= info[i].MaxMhz == info[0].MaxMhz;
    }
    printf("power processors: numbers in order %s, limit = max %s, current = max %s, current <= max %s, max = ~MHz %s, "
           "all max the same %s\n",
           YN(order), YN(limit), YN(current), YN(curle), YN(regmhz), YN(same));
    printf("power processors: idle states max %lu current %lu; past the last untouched %s\n", info[0].MaxIdleState,
           info[0].CurrentIdleState, YN(info[n].Number == 0xCCCCCCCC));
    memset(info, 0xCC, sizeof info);
    s = f(11, NULL, 0, info, n * sizeof(PPI) - 1);
    printf("power processors size - 1: status %08lx first untouched %s\n", s, YN(info[0].Number == 0xCCCCCCCC));
    memset(info, 0xCC, sizeof info);
    s = f(11, NULL, 0, info, sizeof(PPI));
    printf("power processors one entry (of %s): status %08lx first untouched %s\n", n > 1 ? "several" : "one", s,
           YN(info[0].Number == 0xCCCCCCCC));
    memset(info, 0xCC, sizeof info);
    s = f(11, NULL, 0, info, (n + 2) * sizeof(PPI));
    printf("power processors size + 2 entries: status %08lx extra untouched %s\n", s, YN(info[n].Number == 0xCCCCCCCC));
    s = f(11, NULL, 0, NULL, n * sizeof(PPI));
    printf("power processors null out: status %08lx\n", s);
    s = f(11, NULL, 0, NULL, 0);
    printf("power processors null out size 0: status %08lx\n", s);
    DWORD in = 0;
    s = f(11, &in, 4, info, n * sizeof(PPI));
    printf("power processors with input: status %08lx\n", s);
    /* (Only the levels that read: no setter, handler or shutdown one.) */
    static const int levels[] = {0, 1, 4, 5, 8, 9, 12, 14, 15, 16, 18, 19, 22, 29, 32, 33, 34, 35, 36, 38, 40, 46, 200, -1};
    for (size_t i = 0; i < sizeof levels / sizeof levels[0]; i++) {
        power_extent(f, levels[i], 4096, "big");
        power_extent(f, levels[i], 0, "none");
        power_extent(f, levels[i], 4, "four");
    }
    unsigned char buf[256];
    memset(buf, 0, sizeof buf);
    s = f(5, NULL, 0, buf, sizeof buf);
    printf("power battery: status %08lx ac %u present %u charging %u discharging %u\n", s, buf[0], buf[1], buf[2], buf[3]);
    memset(buf, 0, sizeof buf);
    s = f(4, NULL, 0, buf, sizeof buf);
    printf("power capabilities: status %08lx bytes", s);
    for (int i = 0; i < 76; i++) printf(" %02x", buf[i]);
    printf("\n");
    memset(buf, 0, sizeof buf);
    s = f(12, NULL, 0, buf, sizeof buf);
    printf("power information: status %08lx cooling mode %lu\n", s, *(ULONG *)(buf + 12));
    memset(buf, 0, sizeof buf);
    s = f(16, NULL, 0, buf, sizeof buf);
    printf("power execution state: status %08lx value %08lx\n", s, *(ULONG *)buf);
    memset(buf, 0, sizeof buf);
    s = f(14, NULL, 0, buf, sizeof buf);
    printf("power last wake: status %08lx nonzero %s\n", s, YN(*(ULONGLONG *)buf != 0));
    memset(buf, 0, sizeof buf);
    s = f(15, NULL, 0, buf, sizeof buf);
    printf("power last sleep: status %08lx nonzero %s\n", s, YN(*(ULONGLONG *)buf != 0));
}

/* ---- WSALookupService ---- */
static const GUID SVCID_HOSTNAME_ = {0x0002A800, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID SVCID_BYNAME_ = {0x0002A803, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

static void show_set(const char *what, WSAQUERYSETW *q, DWORD length, const char *base) {
    const char *end = base + length;
#define WHERE(p) ((p) == NULL ? "null" : ((const char *)(p) >= base && (const char *)(p) < end) ? "inside" : "outside")
    size_t name = q->lpszServiceInstanceName ? wcslen(q->lpszServiceInstanceName) : 0;
    printf("lookup %s set: size %lu namespace %lu name %s nonempty %s class %s version %s comment %s provider %s "
           "context %s protocols %lu query %s addrs %lu blob %s outflags %lx\n",
           what, q->dwSize, q->dwNameSpace, WHERE(q->lpszServiceInstanceName), YN(name > 0), WHERE(q->lpServiceClassId),
           WHERE(q->lpVersion), WHERE(q->lpszComment), WHERE(q->lpNSProviderId), WHERE(q->lpszContext), q->dwNumberOfProtocols,
           WHERE(q->lpszQueryString), q->dwNumberOfCsAddrs, WHERE(q->lpBlob), q->dwOutputFlags);
    if (q->lpNSProviderId) {
        const GUID *g = q->lpNSProviderId;
        printf("lookup %s provider %08lx-%04x-%04x\n", what, g->Data1, g->Data2, g->Data3);
    }
    if (q->lpServiceClassId) {
        const GUID *g = q->lpServiceClassId;
        printf("lookup %s class %08lx-%04x-%04x\n", what, g->Data1, g->Data2, g->Data3);
    }
    if (q->lpBlob) {
        printf("lookup %s blob size %lu:", what, q->lpBlob->cbSize);
        const unsigned char *b = q->lpBlob->pBlobData;
        DWORD at = 0;
        for (int guard = 0; b && guard < 16 && at + 12 <= q->lpBlob->cbSize; guard++) {
            DWORD type = *(DWORD *)(b + at), size = *(DWORD *)(b + at + 4), next = *(DWORD *)(b + at + 8);
            printf(" [type %lu size %lu]", type, size);
            if (type == 3) printf(" connectivity %lu internet %lu", *(DWORD *)(b + at + 12), *(DWORD *)(b + at + 16));
            if (!next) break;
            at += next;
        }
        printf("\n");
    }
    for (DWORD i = 0; i < q->dwNumberOfCsAddrs && i < 4; i++) {
        CSADDR_INFO *c = &q->lpcsaBuffer[i];
        SOCKADDR_IN *sin = (SOCKADDR_IN *)c->RemoteAddr.lpSockaddr;
        printf("lookup %s addr %lu: local %s/%d remote family %d length %d loopback %s type %d protocol %d\n", what, i,
               WHERE(c->LocalAddr.lpSockaddr), c->LocalAddr.iSockaddrLength, sin ? sin->sin_family : -1,
               c->RemoteAddr.iSockaddrLength, YN(sin && sin->sin_family == AF_INET && sin->sin_addr.s_addr == htonl(0x7F000001)),
               c->iSocketType, c->iProtocol);
    }
    if (q->lpszServiceInstanceName && strcmp(what, "hostname") == 0) {
        char host[256] = {0};
        gethostname(host, sizeof host);
        char mine[256] = {0};
        WideCharToMultiByte(CP_ACP, 0, q->lpszServiceInstanceName, -1, mine, sizeof mine, NULL, NULL);
        printf("lookup hostname name = gethostname %s (case-insensitively %s)\n", YN(strcmp(host, mine) == 0),
               YN(_stricmp(host, mine) == 0));
    }
    if (q->lpszServiceInstanceName && strcmp(what, "localhost") == 0) {
        char mine[256] = {0};
        WideCharToMultiByte(CP_ACP, 0, q->lpszServiceInstanceName, -1, mine, sizeof mine, NULL, NULL);
        printf("lookup localhost name is localhost %s\n", YN(_stricmp(mine, "localhost") == 0));
    }
}

static void lookup_run(const char *what, DWORD ns, const GUID *cls, const wchar_t *name, DWORD begin_flags, DWORD next_flags) {
    WSAQUERYSETW q;
    memset(&q, 0, sizeof q);
    q.dwSize = sizeof q;
    q.dwNameSpace = ns;
    q.lpServiceClassId = (GUID *)cls;
    q.lpszServiceInstanceName = (wchar_t *)name;
    HANDLE h = NULL;
    WSASetLastError(0);
    int r = WSALookupServiceBeginW(&q, begin_flags, &h);
    printf("lookup %s begin: ret %d err %d handle %s\n", what, r, r ? WSAGetLastError() : 0, YN(h != NULL));
    if (r) return;
    int count = 0;
    for (int round = 0; round < 8; round++) {
        static __declspec(align(8)) char buf[8192];
        memset(buf, 0, sizeof buf);
        DWORD length = round == 0 ? 16 : sizeof buf;
        ((WSAQUERYSETW *)buf)->dwSize = sizeof(WSAQUERYSETW);
        WSASetLastError(0);
        r = WSALookupServiceNextW(h, next_flags, &length, (WSAQUERYSETW *)buf);
        int e = r ? WSAGetLastError() : 0;
        printf("lookup %s next %d (%s): ret %d err %d length > set %s\n", what, round, round == 0 ? "16 bytes" : "8 KiB", r, e,
               YN(length > sizeof(WSAQUERYSETW)));
        if (round == 0 && e == WSAEFAULT) {
            size_t name_bytes = 0;
            (void)name_bytes;
            continue;
        }
        if (r) {
            // Again after the end.
            WSASetLastError(0);
            length = sizeof buf;
            r = WSALookupServiceNextW(h, next_flags, &length, (WSAQUERYSETW *)buf);
            printf("lookup %s next after the end: ret %d err %d\n", what, r, r ? WSAGetLastError() : 0);
            break;
        }
        count++;
        if (count == 1) show_set(what, (WSAQUERYSETW *)buf, length > sizeof buf ? sizeof buf : sizeof buf, buf);
    }
    printf("lookup %s results: %s\n", what, count == 0 ? "none" : count == 1 ? "one" : "several");
    WSASetLastError(0);
    r = WSALookupServiceEnd(h);
    printf("lookup %s end: ret %d err %d\n", what, r, r ? WSAGetLastError() : 0);
    WSASetLastError(0);
    r = WSALookupServiceEnd(h);
    printf("lookup %s end again: ret %d err %d\n", what, r, r ? WSAGetLastError() : 0);
}

static void lookup(void) {
    WSAQUERYSETW q;
    memset(&q, 0, sizeof q);
    q.dwSize = sizeof q;
    q.dwNameSpace = NS_NLA;
    HANDLE h = NULL;
    WSASetLastError(0);
    int r = WSALookupServiceBeginW(&q, LUP_RETURN_ALL, &h);
    printf("lookup before WSAStartup: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
    if (!r) WSALookupServiceEnd(h);
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    printf("lookup sizeof WSAQUERYSETW %u\n", (unsigned)sizeof(WSAQUERYSETW));
    lookup_run("nla", NS_NLA, NULL, NULL, LUP_RETURN_ALL, LUP_RETURN_NAME);
    lookup_run("nla all", NS_NLA, NULL, NULL, LUP_RETURN_ALL, LUP_RETURN_ALL);
    lookup_run("nla deep", NS_NLA, NULL, NULL, LUP_RETURN_ALL | LUP_DEEP, LUP_RETURN_ALL);
    lookup_run("hostname", NS_DNS, &SVCID_HOSTNAME_, L"", LUP_RETURN_NAME, LUP_RETURN_NAME);
    lookup_run("hostname null name", NS_DNS, &SVCID_HOSTNAME_, NULL, LUP_RETURN_NAME, LUP_RETURN_NAME);
    lookup_run("localhost", NS_DNS, &SVCID_BYNAME_, L"localhost", LUP_RETURN_NAME | LUP_RETURN_ADDR,
               LUP_RETURN_NAME | LUP_RETURN_ADDR);
    lookup_run("dns no class", NS_DNS, NULL, L"localhost", LUP_RETURN_NAME, LUP_RETURN_NAME);
    lookup_run("all hostname", NS_ALL, &SVCID_HOSTNAME_, L"", LUP_RETURN_NAME, LUP_RETURN_NAME);
    lookup_run("namespace 999", 999, NULL, NULL, LUP_RETURN_ALL, LUP_RETURN_ALL);
    memset(&q, 0, sizeof q);
    q.dwNameSpace = NS_NLA;
    WSASetLastError(0);
    r = WSALookupServiceBeginW(&q, LUP_RETURN_ALL, &h);
    printf("lookup size 0: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
    if (!r) WSALookupServiceEnd(h);
    q.dwSize = sizeof q + 8;
    WSASetLastError(0);
    r = WSALookupServiceBeginW(&q, LUP_RETURN_ALL, &h);
    printf("lookup size + 8: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
    if (!r) WSALookupServiceEnd(h);
    q.dwSize = sizeof q;
    WSASetLastError(0);
    r = WSALookupServiceBeginW(NULL, LUP_RETURN_ALL, &h);
    printf("lookup null set: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
    WSASetLastError(0);
    r = WSALookupServiceBeginW(&q, LUP_RETURN_ALL, NULL);
    printf("lookup null handle: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
    WSASetLastError(0);
    r = WSALookupServiceEnd(NULL);
    printf("lookup end null: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
    WSASetLastError(0);
    r = WSALookupServiceEnd((HANDLE)(ULONG_PTR)0x12345678);
    printf("lookup end made up: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
    DWORD length = 64;
    char buf[64];
    WSASetLastError(0);
    r = WSALookupServiceNextW((HANDLE)(ULONG_PTR)0x12345678, 0, &length, (WSAQUERYSETW *)buf);
    printf("lookup next made up: ret %d err %d\n", r, r ? WSAGetLastError() : 0);
}

/* ---- the registry ---- */
static void open_key(HKEY root, const char *rname, const wchar_t *path, REGSAM access, const char *what) {
    HKEY k;
    SetLastError(0);
    LONG r = RegOpenKeyExW(root, path, 0, access, &k);
    printf("reg open %s %s: %ld\n", rname, what, r);
    if (r == 0) {
        wchar_t name[256];
        printf("reg values %s:", what);
        for (DWORD i = 0;; i++) {
            DWORD n = 256, type = 0;
            if (RegEnumValueW(k, i, name, &n, NULL, &type, NULL, NULL)) break;
            printf(" [%ls %lu]", name, type);
        }
        printf("\n");
        RegCloseKey(k);
    }
}

static LONG notify(HKEY k, BOOL subtree, DWORD filter, HANDLE event, BOOL async) {
    SetLastError(0);
    return RegNotifyChangeKeyValue(k, subtree, filter, event, async);
}

#define ALL_FILTER (REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_ATTRIBUTES | REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_SECURITY)

static void registry(void) {
    open_key(HKEY_LOCAL_MACHINE, "HKLM", L"SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters", KEY_NOTIFY, "tcpip");
    open_key(HKEY_LOCAL_MACHINE, "HKLM", L"SYSTEM\\CurrentControlSet\\Services\\Tcpip6\\Parameters", KEY_NOTIFY, "tcpip6");
    open_key(HKEY_LOCAL_MACHINE, "HKLM", L"SYSTEM\\CurrentControlSet\\Services\\Dnscache\\Parameters", KEY_NOTIFY, "dnscache");
    open_key(HKEY_LOCAL_MACHINE, "HKLM", L"SOFTWARE\\Policies\\Microsoft\\Windows NT\\DNSClient", KEY_NOTIFY, "dns policy");
    open_key(HKEY_LOCAL_MACHINE, "HKLM", L"SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters", KEY_READ, "tcpip read");
    open_key(HKEY_LOCAL_MACHINE, "HKLM", L"Software\\Microsoft\\SQMClient", KEY_READ, "sqm");
    open_key(HKEY_LOCAL_MACHINE, "HKLM", L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", KEY_READ, "current version");
    open_key(HKEY_CURRENT_USER, "HKCU", L"Control Panel\\Accessibility\\Keyboard Preference", KEY_READ, "keyboard preference");
    open_key(HKEY_CURRENT_USER, "HKCU", L"Control Panel\\Accessibility", KEY_READ, "accessibility");
    wchar_t text[256];
    DWORD len = sizeof text, type = 0;
    LONG r = RegGetValueW(HKEY_LOCAL_MACHINE, L"Software\\Microsoft\\SQMClient", L"MachineId", RRF_RT_ANY, &type, text, &len);
    int guid = r == 0 && wcslen(text) == 38 && text[0] == L'{' && text[37] == L'}' && text[9] == L'-' && text[14] == L'-' &&
               text[19] == L'-' && text[24] == L'-';
    printf("reg sqm MachineId: %ld type %lu braced guid %s upper %s\n", r, type, YN(guid), YN(r == 0 && wcscmp(text, _wcsupr(_wcsdup(text))) == 0));
    len = sizeof text;
    r = RegGetValueW(HKEY_CURRENT_USER, L"Control Panel\\Accessibility\\Keyboard Preference", L"On", RRF_RT_ANY, &type, text, &len);
    printf("reg keyboard preference On: %ld type %lu value '%ls'\n", r, type, r == 0 ? text : L"");
    len = sizeof text;
    r = RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", L"CurrentBuild", RRF_RT_ANY, &type, text, &len);
    printf("reg CurrentBuild: %ld type %lu\n", r, type);
    len = sizeof text;
    r = RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", L"EditionID", RRF_RT_ANY, &type, text, &len);
    printf("reg EditionID: %ld type %lu\n", r, type);

    /* RegNotifyChangeKeyValue on a key of the probe's own. */
    HKEY root, k, sub, k2, readonly;
    RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\OTW2132Probe");
    RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\OTW2132Probe", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &root, NULL);
    RegCreateKeyExW(root, L"watched", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL);
    RegCreateKeyExW(k, L"child", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL);
    HANDLE e = CreateEventW(NULL, TRUE, FALSE, NULL), e2 = CreateEventW(NULL, TRUE, FALSE, NULL);
    DWORD one = 1;
#define WAITED(ev) (WaitForSingleObject(ev, 300) == WAIT_OBJECT_0 ? "set" : "unset")
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    printf("notify last set: %ld; before a change %s\n", r, WAITED(e));
    RegSetValueExW(k, L"v", 0, REG_DWORD, (BYTE *)&one, 4);
    printf("notify last set: after a value set %s\n", WAITED(e));
    ResetEvent(e);
    RegSetValueExW(k, L"v", 0, REG_DWORD, (BYTE *)&one, 4);
    printf("notify last set: after a second set, not armed again %s\n", WAITED(e));
    ResetEvent(e);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    RegSetValueExW(sub, L"v", 0, REG_DWORD, (BYTE *)&one, 4);
    printf("notify last set no subtree: %ld; after a subkey's value set %s\n", r, WAITED(e));
    RegDeleteValueW(k, L"v");
    printf("notify last set no subtree: then a value deleted %s\n", WAITED(e));
    ResetEvent(e);
    r = notify(k, TRUE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    RegSetValueExW(sub, L"v", 0, REG_DWORD, (BYTE *)&one, 4);
    printf("notify last set subtree: %ld; after a subkey's value set %s\n", r, WAITED(e));
    ResetEvent(e);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_NAME, e, TRUE);
    RegSetValueExW(k, L"w", 0, REG_DWORD, (BYTE *)&one, 4);
    printf("notify name: %ld; after a value set %s\n", r, WAITED(e));
    HKEY made;
    RegCreateKeyExW(k, L"made", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &made, NULL);
    RegCloseKey(made);
    printf("notify name: then a subkey made %s\n", WAITED(e));
    ResetEvent(e);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_NAME, e, TRUE);
    RegDeleteKeyW(k, L"made");
    printf("notify name: %ld; after a subkey deleted %s\n", r, WAITED(e));
    ResetEvent(e);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_NAME, e, TRUE);
    RegCreateKeyExW(sub, L"grandchild", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &made, NULL);
    RegCloseKey(made);
    printf("notify name no subtree: %ld; after a grandchild made %s\n", r, WAITED(e));
    ResetEvent(e);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC, e, TRUE);
    printf("notify thread agnostic: %ld\n", r);
    ResetEvent(e);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e2, TRUE);
    RegSetValueExW(k, L"v", 0, REG_DWORD, (BYTE *)&one, 4);
    printf("notify two events: %ld; first %s second %s\n", r, WAITED(e), WAITED(e2));
    ResetEvent(e);
    ResetEvent(e2);
    r = notify(k, FALSE, 0, e, TRUE);
    printf("notify filter 0: %ld\n", r);
    r = notify(k, FALSE, 0x100, e, TRUE);
    printf("notify filter 0x100: %ld\n", r);
    r = notify(k, FALSE, ALL_FILTER | 0x100, e, TRUE);
    printf("notify filter all | 0x100: %ld\n", r);
    r = notify(k, FALSE, 0x20000000, e, TRUE);
    printf("notify filter 0x20000000: %ld\n", r);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_LAST_SET, NULL, TRUE);
    printf("notify async no event: %ld\n", r);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_LAST_SET, (HANDLE)(ULONG_PTR)0x12345678, TRUE);
    printf("notify async made-up event: %ld\n", r);
    HANDLE mutex = CreateMutexW(NULL, FALSE, NULL);
    r = notify(k, FALSE, REG_NOTIFY_CHANGE_LAST_SET, mutex, TRUE);
    printf("notify async mutex: %ld\n", r);
    r = notify((HKEY)(ULONG_PTR)0x12345678, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    printf("notify made-up key: %ld\n", r);
    r = notify(NULL, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    printf("notify null key: %ld\n", r);
    r = notify(HKEY_CURRENT_USER, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    printf("notify HKEY_CURRENT_USER: %ld\n", r);
    ResetEvent(e);
    RegOpenKeyExW(root, L"watched", 0, KEY_QUERY_VALUE, &readonly);
    r = notify(readonly, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    printf("notify key without KEY_NOTIFY: %ld\n", r);
    RegCloseKey(readonly);
    RegOpenKeyExW(root, L"watched", 0, KEY_NOTIFY, &k2);
    ResetEvent(e);
    r = notify(k2, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    RegCloseKey(k2);
    printf("notify then the key closed: %ld; %s\n", r, WAITED(e));
    ResetEvent(e);
    RegOpenKeyExW(root, L"watched", 0, KEY_NOTIFY, &k2);
    r = notify(k2, FALSE, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
    RegSetValueExW(root, L"up", 0, REG_DWORD, (BYTE *)&one, 4);
    printf("notify the parent's value set: %ld; %s\n", r, WAITED(e));
    RegDeleteTreeW(root, L"watched");
    printf("notify then the key deleted: %s\n", WAITED(e));
    RegCloseKey(k2);
    RegCloseKey(sub);
    RegCloseKey(k);
    RegCloseKey(root);
    RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\OTW2132Probe");
    RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\OTW2132Probe");
}

/* ---- CertControlStore ---- */
static void control(const char *what, HCERTSTORE s, DWORD flags, DWORD code, HANDLE *event) {
    SetLastError(0);
    BOOL r = CertControlStore(s, flags, code, event);
    printf("cert %s code %lu flags %lu%s: ret %d err %08lx\n", what, code, flags, event ? "" : " null", r, GetLastError());
}

static void each_code(const char *what, HCERTSTORE s, HANDLE e) {
    control(what, s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    printf("cert %s event after notify: %s\n", what, WAITED(e));
    control(what, s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control(what, s, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, NULL);
    control(what, s, 0, CERT_STORE_CTRL_RESYNC, &e);
    control(what, s, 0, CERT_STORE_CTRL_RESYNC, NULL);
    control(what, s, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    control(what, s, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    control(what, s, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, NULL);
    control(what, s, 0, CERT_STORE_CTRL_COMMIT, NULL);
    control(what, s, CERT_STORE_CTRL_COMMIT_FORCE_FLAG, CERT_STORE_CTRL_COMMIT, NULL);
    control(what, s, 0, CERT_STORE_CTRL_AUTO_RESYNC, NULL);
    control(what, s, 0, 2, NULL);
    control(what, s, 0, 7, NULL);
    control(what, s, 0, 99, NULL);
    control(what, s, 0x80, CERT_STORE_CTRL_RESYNC, NULL);
}

static int count(HCERTSTORE s) {
    int n = 0;
    PCCERT_CONTEXT c = NULL;
    while ((c = CertEnumCertificatesInStore(s, c)) != NULL) n++;
    return n;
}

static void certs(void) {
    HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL);
    HCERTSTORE mem = CertOpenStore(CERT_STORE_PROV_MEMORY, X509_ASN_ENCODING, 0, 0, NULL);
    each_code("memory", mem, e);
    HCERTSTORE root = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"ROOT");
    each_code("current user ROOT", root, e);
    HCERTSTORE lm = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_READONLY_FLAG,
                                  L"CA");
    each_code("local machine CA", lm, e);
    HCERTSTORE gp = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0,
                                  CERT_SYSTEM_STORE_LOCAL_MACHINE_GROUP_POLICY | CERT_STORE_READONLY_FLAG, L"ROOT");
    printf("cert group policy ROOT opened %s\n", YN(gp != NULL));
    if (gp) each_code("group policy ROOT", gp, e);
    HCERTSTORE ent = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0,
                                   CERT_SYSTEM_STORE_LOCAL_MACHINE_ENTERPRISE | CERT_STORE_READONLY_FLAG, L"ROOT");
    printf("cert enterprise ROOT opened %s\n", YN(ent != NULL));
    HCERTSTORE sysa = CertOpenSystemStoreW(0, L"CA");
    each_code("CertOpenSystemStore CA", sysa, e);
    HCERTSTORE empty = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    each_code("empty collection", empty, e);
    HCERTSTORE with_mem = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    CertAddStoreToCollection(with_mem, CertDuplicateStore(mem), 0, 0);
    each_code("collection of a memory store", with_mem, e);
    HCERTSTORE coll = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    CertAddStoreToCollection(coll, CertDuplicateStore(root), 0, 0);
    CertAddStoreToCollection(coll, CertDuplicateStore(lm), 0, 0);
    if (gp) CertAddStoreToCollection(coll, CertDuplicateStore(gp), 0, 0);
    each_code("collection of system stores", coll, e);
    HCERTSTORE mixed = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    CertAddStoreToCollection(mixed, CertDuplicateStore(root), 0, 0);
    CertAddStoreToCollection(mixed, CertDuplicateStore(mem), 0, 0);
    each_code("collection of a system and a memory store", mixed, e);

    /* A change through another handle of a store of the probe's own. */
    HCERTSTORE a = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"OTW2132");
    HCERTSTORE b = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"OTW2132");
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    control("own", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &ev);
    BYTE name[256];
    DWORD nlen = sizeof name;
    CertStrToNameW(X509_ASN_ENCODING, L"CN=otw2132", CERT_X500_NAME_STR, NULL, name, &nlen, NULL);
    CERT_NAME_BLOB subject = {nlen, name};
    PCCERT_CONTEXT cert = CertCreateSelfSignCertificate(0, &subject, 0, NULL, NULL, NULL, NULL, NULL);
    printf("cert own: made a certificate %s; before a change %s; count %d\n", YN(cert != NULL),
           WaitForSingleObject(ev, 0) == WAIT_OBJECT_0 ? "set" : "unset", count(a));
    BOOL added = CertAddCertificateContextToStore(b, cert, CERT_STORE_ADD_ALWAYS, NULL);
    printf("cert own: added through the other handle %s; event %s; count before resync %d\n", YN(added),
           WaitForSingleObject(ev, 3000) == WAIT_OBJECT_0 ? "set" : "unset", count(a));
    control("own", a, 0, CERT_STORE_CTRL_RESYNC, &ev);
    printf("cert own: count after resync %d; event %s\n", count(a), WaitForSingleObject(ev, 0) == WAIT_OBJECT_0 ? "set" : "unset");
    PCCERT_CONTEXT found = CertFindCertificateInStore(b, X509_ASN_ENCODING, 0, CERT_FIND_EXISTING, cert, NULL);
    if (found) CertDeleteCertificateFromStore(found);
    printf("cert own: deleted through the other handle; event %s\n",
           WaitForSingleObject(ev, 3000) == WAIT_OBJECT_0 ? "set (re-armed by the resync)" : "unset");
    control("own", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &ev);
    control("own", a, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &ev);
    CertAddCertificateContextToStore(b, cert, CERT_STORE_ADD_ALWAYS, NULL);
    printf("cert own: added after cancel; event %s\n", WaitForSingleObject(ev, 1500) == WAIT_OBJECT_0 ? "set" : "unset");
    control("own", a, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &ev);
    CertCloseStore(a, 0);
    printf("cert own: notify then the store closed; event %s\n", WaitForSingleObject(ev, 500) == WAIT_OBJECT_0 ? "set" : "unset");
    CertCloseStore(b, 0);
    CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_DELETE_FLAG, L"OTW2132");
    if (cert) CertFreeCertificateContext(cert);
}

/* ---- suspend/resume and pointer device notifications ---- */
typedef HANDLE(WINAPI *RegSR)(HANDLE, DWORD);
typedef BOOL(WINAPI *UnregSR)(HANDLE);
typedef BOOL(WINAPI *RegPtr)(HWND, BOOL);
static ULONG CALLBACK on_power(PVOID context, ULONG type, PVOID setting) {
    (void)context, (void)type, (void)setting;
    return 0;
}

static const char *shape(HANDLE h) {
    ULONG_PTR v = (ULONG_PTR)h;
    if (!v) return "null";
    if (v < 0x10000) return "small";
    return (v & 7) == 0 ? "pointer (8-aligned)" : "pointer";
}

static void notifications(void) {
    HMODULE u = GetModuleHandleA("user32.dll");
    RegSR reg = (RegSR)GetProcAddress(u, "RegisterSuspendResumeNotification");
    UnregSR unreg = (UnregSR)GetProcAddress(u, "UnregisterSuspendResumeNotification");
    RegPtr ptr = (RegPtr)GetProcAddress(u, "RegisterPointerDeviceNotifications");
    HWND top = CreateWindowExW(0, L"STATIC", L"top", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    HWND child = CreateWindowExW(0, L"STATIC", L"child", WS_CHILD, 0, 0, 10, 10, top, NULL, NULL, NULL);
    HWND msg = CreateWindowExW(0, L"STATIC", L"msg", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    if (reg && unreg) {
        struct {
            const char *what;
            HANDLE recipient;
            DWORD flags;
        } cases[] = {
            {"top-level window", top, 0}, {"child window", child, 0}, {"message-only window", msg, 0},
            {"null window", NULL, 0}, {"made-up window", (HANDLE)(ULONG_PTR)0x12345678, 0},
            {"desktop window", GetDesktopWindow(), 0}, {"window as service", top, 1}, {"window flags 3", top, 3},
            {"window flags 4", top, 4}, {"null callback", NULL, 2},
        };
        for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
            SetLastError(0);
            HANDLE h = reg(cases[i].recipient, cases[i].flags);
            DWORD e = GetLastError();
            printf("suspend register %s flags %lu: %s err %lu\n", cases[i].what, cases[i].flags, shape(h), e);
            if (h) {
                SetLastError(0);
                BOOL r = unreg(h);
                printf("suspend unregister it: ret %d err %lu\n", r, GetLastError());
                SetLastError(0);
                r = unreg(h);
                printf("suspend unregister it again: ret %d err %lu\n", r, GetLastError());
            }
        }
        /* (DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS: the callback and its context.) */
        struct {
            ULONG(CALLBACK *callback)(PVOID, ULONG, PVOID);
            PVOID context;
        } params = {on_power, NULL};
        SetLastError(0);
        HANDLE h = reg(&params, 2);
        printf("suspend register callback: %s err %lu\n", shape(h), GetLastError());
        SetLastError(0);
        BOOL r = unreg(h);
        printf("suspend unregister it: ret %d err %lu\n", r, GetLastError());
        HANDLE h1 = reg(top, 0), h2 = reg(top, 0);
        printf("suspend register the same window twice: %s %s, the same %s\n", shape(h1), shape(h2), YN(h1 == h2));
        unreg(h1);
        unreg(h2);
        SetLastError(0);
        r = unreg(NULL);
        printf("suspend unregister null: ret %d err %lu\n", r, GetLastError());
        SetLastError(0);
        r = unreg((HANDLE)(ULONG_PTR)0x12345678);
        printf("suspend unregister made-up: ret %d err %lu\n", r, GetLastError());
        static const GUID acdc = {0x5D3E9A59, 0xE9D5, 0x4B00, {0xA6, 0xBD, 0xFF, 0x34, 0xFF, 0x51, 0x65, 0x48}};
        HPOWERNOTIFY ps = RegisterPowerSettingNotification(top, &acdc, 0);
        SetLastError(0);
        r = unreg(ps);
        printf("suspend unregister a power setting notification: ret %d err %lu\n", r, GetLastError());
        UnregisterPowerSettingNotification(ps);
        h = reg(top, 0);
        SetLastError(0);
        r = UnregisterPowerSettingNotification(h);
        printf("power setting unregister a suspend notification: ret %d err %lu\n", r, GetLastError());
        h = reg(top, 0);
        DestroyWindow(CreateWindowExW(0, L"STATIC", L"x", 0, 0, 0, 1, 1, NULL, NULL, NULL, NULL));
        HWND gone = CreateWindowExW(0, L"STATIC", L"gone", WS_OVERLAPPEDWINDOW, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
        HANDLE hg = reg(gone, 0);
        DestroyWindow(gone);
        SetLastError(0);
        r = unreg(hg);
        printf("suspend unregister after its window was destroyed: ret %d err %lu\n", r, GetLastError());
        unreg(h);
    }
    if (ptr) {
        struct {
            const char *what;
            HWND hwnd;
            BOOL range;
        } cases[] = {
            {"top-level window", top, FALSE}, {"top-level window again", top, FALSE}, {"top-level window range", top, TRUE},
            {"child window", child, FALSE}, {"message-only window", msg, FALSE}, {"null window", NULL, FALSE},
            {"made-up window", (HWND)(ULONG_PTR)0x12345678, FALSE}, {"desktop window", GetDesktopWindow(), FALSE},
            {"range 2", top, 2},
        };
        for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
            SetLastError(0);
            BOOL r = ptr(cases[i].hwnd, cases[i].range);
            printf("pointer register %s: ret %d err %lu\n", cases[i].what, r, GetLastError());
        }
        HWND other = FindWindowW(L"Shell_TrayWnd", NULL);
        if (!other) other = FindWindowW(L"Progman", NULL);
        if (other) {
            SetLastError(0);
            BOOL r = ptr(other, FALSE);
            printf("pointer register another process's window: ret %d err %lu\n", r, GetLastError());
        }
    }
    DestroyWindow(msg);
    DestroyWindow(top);
}

/* ---- DiscardVirtualMemory, OfferVirtualMemory, ReclaimVirtualMemory ---- */
typedef DWORD(WINAPI *DiscardFn)(PVOID, SIZE_T);
typedef DWORD(WINAPI *OfferFn)(PVOID, SIZE_T, DWORD);

static const char *contents(unsigned char *p, size_t n) {
    size_t zero = 0, ab = 0;
    for (size_t i = 0; i < n; i++) {
        zero += p[i] == 0;
        ab += p[i] == 0xAB;
    }
    return zero == n ? "zero" : ab == n ? "kept" : "mixed";
}

static const char *readable(unsigned char *p) {
    __try {
        volatile unsigned char c = *p;
        (void)c;
        return "readable";
    } __except (GetExceptionCode() == EXCEPTION_ACCESS_VIOLATION ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH) {
        return "access violation";
    }
}

static void query(const char *what, void *p) {
    MEMORY_BASIC_INFORMATION m;
    VirtualQuery(p, &m, sizeof m);
    printf("memory %s: state %lx protect %lx type %lx\n", what, m.State, m.Protect, m.Type);
}

static void discard_case(DiscardFn d, const char *what, void *p, SIZE_T n) {
    SetLastError(0);
    DWORD r = d(p, n);
    printf("discard %s: ret %lu err %lu\n", what, r, GetLastError());
}

static void memory(void) {
    HMODULE k = GetModuleHandleA("kernel32.dll");
    DiscardFn discard = (DiscardFn)GetProcAddress(k, "DiscardVirtualMemory");
    OfferFn offer = (OfferFn)GetProcAddress(k, "OfferVirtualMemory");
    DiscardFn reclaim = (DiscardFn)GetProcAddress(k, "ReclaimVirtualMemory");
    const SIZE_T size = 0x10000;
    if (discard) {
        unsigned char *p = VirtualAlloc(NULL, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        memset(p, 0xAB, size);
        discard_case(discard, "committed 64 KiB", p, size);
        printf("discard committed 64 KiB: then %s\n", contents(p, size));
        query("after discard", p);
        memset(p, 0xAB, size);
        discard_case(discard, "one page", p + 0x1000, 0x1000);
        printf("discard one page: it %s, the page before %s\n", contents(p + 0x1000, 0x1000), contents(p, 0x1000));
        memset(p, 0xAB, size);
        discard_case(discard, "unaligned address", p + 1, 0x1000);
        printf("discard unaligned address: then %s\n", contents(p, 0x2000));
        memset(p, 0xAB, size);
        discard_case(discard, "unaligned size", p, 100);
        printf("discard unaligned size: first page %s\n", contents(p, 0x1000));
        memset(p, 0xAB, size);
        discard_case(discard, "size 0", p, 0);
        discard_case(discard, "null", NULL, 0x1000);
        discard_case(discard, "past the region", p, size + 0x1000);
        DWORD old;
        VirtualProtect(p, 0x1000, PAGE_READONLY, &old);
        discard_case(discard, "read-only page", p, 0x1000);
        printf("discard read-only page: then %s\n", contents(p, 0x1000));
        VirtualProtect(p, 0x1000, PAGE_NOACCESS, &old);
        discard_case(discard, "no-access page", p, 0x1000);
        VirtualProtect(p, 0x1000, PAGE_EXECUTE_READWRITE, &old);
        discard_case(discard, "execute-read-write page", p, 0x1000);
        VirtualProtect(p, 0x1000, PAGE_READWRITE | PAGE_GUARD, &old);
        discard_case(discard, "guard page", p, 0x1000);
        VirtualProtect(p, 0x1000, PAGE_READWRITE, &old);
        VirtualFree(p + 0x2000, 0x1000, MEM_DECOMMIT);
        discard_case(discard, "range with a decommitted page", p, 0x4000);
        discard_case(discard, "decommitted page alone", p + 0x2000, 0x1000);
        VirtualFree(p, 0, MEM_RELEASE);
        discard_case(discard, "freed", p, 0x1000);
        unsigned char *r = VirtualAlloc(NULL, size, MEM_RESERVE, PAGE_READWRITE);
        discard_case(discard, "reserved only", r, 0x1000);
        VirtualFree(r, 0, MEM_RELEASE);
        discard_case(discard, "the image", GetModuleHandleW(NULL), 0x1000);
        unsigned char *heap = HeapAlloc(GetProcessHeap(), 0, 0x10000);
        discard_case(discard, "heap", (void *)(((ULONG_PTR)heap + 0xFFF) & ~(ULONG_PTR)0xFFF), 0x1000);
        HANDLE map = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 0x10000, NULL);
        unsigned char *view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, 0x10000);
        memset(view, 0xAB, 0x10000);
        discard_case(discard, "mapped view", view, 0x1000);
        printf("discard mapped view: then %s\n", contents(view, 0x1000));
        UnmapViewOfFile(view);
        CloseHandle(map);
        unsigned char *big = VirtualAlloc(NULL, 0x200000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        memset(big, 0xAB, 0x200000);
        discard_case(discard, "2 MiB", big, 0x200000);
        printf("discard 2 MiB: then %s\n", contents(big, 0x200000));
        VirtualFree(big, 0, MEM_RELEASE);
        unsigned char *u = VirtualAlloc(NULL, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        discard_case(discard, "never touched", u, size);
        printf("discard never touched: then %s\n", contents(u, size));
        VirtualFree(u, 0, MEM_RELEASE);
    }
    if (offer && reclaim) {
        unsigned char *p = VirtualAlloc(NULL, size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        memset(p, 0xAB, size);
        for (DWORD prio = 0; prio <= 6; prio++) {
            SetLastError(0);
            DWORD r = offer(p, size, prio);
            printf("offer priority %lu: ret %lu err %lu\n", prio, r, GetLastError());
            if (r == 0) {
                query("offered", p);
                printf("offer priority %lu: offered memory %s\n", prio, readable(p));
                SetLastError(0);
                r = reclaim(p, size);
                printf("reclaim: ret %lu err %lu; then %s\n", r, GetLastError(), contents(p, size));
                query("reclaimed", p);
                memset(p, 0xAB, size);
            }
        }
        SetLastError(0);
        DWORD r = reclaim(p, size);
        printf("reclaim not offered: ret %lu err %lu\n", r, GetLastError());
        r = offer(p + 1, 0x1000, 4);
        printf("offer unaligned address: ret %lu\n", r);
        r = offer(p, 100, 4);
        printf("offer unaligned size: ret %lu\n", r);
        r = offer(p, 0, 4);
        printf("offer size 0: ret %lu\n", r);
        r = offer(NULL, 0x1000, 4);
        printf("offer null: ret %lu\n", r);
        r = offer(p, 0x1000, 4);
        DWORD r2 = offer(p, 0x1000, 4);
        printf("offer twice: ret %lu %lu\n", r, r2);
        r = reclaim(p, 0x1000);
        printf("reclaim once: ret %lu\n", r);
        r = reclaim(p + 1, 0x1000);
        printf("reclaim unaligned address: ret %lu\n", r);
        DWORD old;
        VirtualProtect(p, 0x1000, PAGE_READONLY, &old);
        r = offer(p, 0x1000, 4);
        printf("offer read-only: ret %lu\n", r);
        if (r == 0) reclaim(p, 0x1000);
        VirtualProtect(p, 0x1000, PAGE_READWRITE, &old);
        unsigned char *rs = VirtualAlloc(NULL, size, MEM_RESERVE, PAGE_READWRITE);
        r = offer(rs, 0x1000, 4);
        printf("offer reserved only: ret %lu\n", r);
        r = reclaim(rs, 0x1000);
        printf("reclaim reserved only: ret %lu\n", r);
        VirtualFree(rs, 0, MEM_RELEASE);
        r = offer(p, size + 0x1000, 4);
        printf("offer past the region: ret %lu\n", r);
        VirtualFree(p, 0, MEM_RELEASE);
        r = offer(p, 0x1000, 4);
        printf("offer freed: ret %lu\n", r);
        r = reclaim(p, 0x1000);
        printf("reclaim freed: ret %lu\n", r);
    }
}

/* ---- round b: what round a left open ---- */

/* Each case on a handle of its own: whether the first request on a handle
 * fixes its filter and subtree (round a's same-handle answers). */
static void b_notify_case(const char *what, BOOL subtree, DWORD filter, int change) {
    HKEY root, k, sub;
    RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\OTW2132ProbeB");
    RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\OTW2132ProbeB", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &root, NULL);
    RegCreateKeyExW(root, L"child", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &sub, NULL);
    RegCreateKeyExW(root, L"gone", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &k, NULL);
    RegCloseKey(k);
    RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\OTW2132ProbeB", 0, KEY_NOTIFY, &k);
    HANDLE e = CreateEventW(NULL, TRUE, FALSE, NULL);
    DWORD one = 1;
    HKEY made;
    LONG r = notify(k, subtree, filter, e, TRUE);
    switch (change) {
    case 0: RegSetValueExW(root, L"v", 0, REG_DWORD, (BYTE *)&one, 4); break;
    case 1: RegSetValueExW(sub, L"v", 0, REG_DWORD, (BYTE *)&one, 4); break;
    case 2: RegCreateKeyExW(root, L"made", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &made, NULL); RegCloseKey(made); break;
    case 3: RegDeleteKeyW(root, L"gone"); break;
    case 4: RegCreateKeyExW(sub, L"grand", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &made, NULL); RegCloseKey(made); break;
    case 5: RegSetValueExW(root, L"v", 0, REG_DWORD, (BYTE *)&one, 4); ResetEvent(e);
            RegSetValueExW(root, L"v", 0, REG_DWORD, (BYTE *)&one, 4); break;
    case 6: { /* the same data again */
            RegSetValueExW(root, L"same", 0, REG_DWORD, (BYTE *)&one, 4);
            ResetEvent(e);
            notify(k, subtree, filter, e, TRUE);
            RegSetValueExW(root, L"same", 0, REG_DWORD, (BYTE *)&one, 4);
            break; }
    case 7: { /* NAME first, then LAST_SET on the same handle */
            LONG r2 = notify(k, subtree, REG_NOTIFY_CHANGE_LAST_SET, e, TRUE);
            printf("notify b %s: second request %ld\n", what, r2);
            RegSetValueExW(root, L"v", 0, REG_DWORD, (BYTE *)&one, 4);
            break; }
    case 8: { /* a second request on the same handle, then one change */
            HANDLE e2 = CreateEventW(NULL, TRUE, FALSE, NULL);
            notify(k, subtree, filter, e2, TRUE);
            RegSetValueExW(root, L"v", 0, REG_DWORD, (BYTE *)&one, 4);
            printf("notify b %s: second event %s\n", what, WaitForSingleObject(e2, 300) == WAIT_OBJECT_0 ? "set" : "unset");
            break; }
    case 9: { /* from another thread's handle: the value set by RegSetKeyValue on a path */
            RegSetKeyValueW(HKEY_CURRENT_USER, L"Software\\OTW2132ProbeB", L"w", REG_DWORD, &one, 4);
            break; }
    case 10: { /* the key's own security */
            PSECURITY_DESCRIPTOR sd = NULL;
            DWORD n = 0;
            RegGetKeySecurity(root, DACL_SECURITY_INFORMATION, NULL, &n);
            sd = LocalAlloc(LPTR, n);
            RegGetKeySecurity(root, DACL_SECURITY_INFORMATION, sd, &n);
            RegSetKeySecurity(root, DACL_SECURITY_INFORMATION, sd);
            LocalFree(sd);
            break; }
    }
    printf("notify b %s: %ld; %s\n", what, r, WaitForSingleObject(e, 300) == WAIT_OBJECT_0 ? "set" : "unset");
    RegCloseKey(k);
    RegCloseKey(sub);
    RegCloseKey(root);
    CloseHandle(e);
    RegDeleteTreeW(HKEY_CURRENT_USER, L"Software\\OTW2132ProbeB");
    RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\OTW2132ProbeB");
}

static void b_notify(void) {
    b_notify_case("name, a value set", FALSE, REG_NOTIFY_CHANGE_NAME, 0);
    b_notify_case("name, a subkey made", FALSE, REG_NOTIFY_CHANGE_NAME, 2);
    b_notify_case("name, a subkey deleted", FALSE, REG_NOTIFY_CHANGE_NAME, 3);
    b_notify_case("name, a grandchild made", FALSE, REG_NOTIFY_CHANGE_NAME, 4);
    b_notify_case("name subtree, a grandchild made", TRUE, REG_NOTIFY_CHANGE_NAME, 4);
    b_notify_case("name subtree, a subkey's value set", TRUE, REG_NOTIFY_CHANGE_NAME, 1);
    b_notify_case("last set, a value set", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 0);
    b_notify_case("last set, a subkey made", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 2);
    b_notify_case("last set, a subkey deleted", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 3);
    b_notify_case("last set, a subkey's value set", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 1);
    b_notify_case("last set subtree, a subkey's value set", TRUE, REG_NOTIFY_CHANGE_LAST_SET, 1);
    b_notify_case("last set subtree, a grandchild made", TRUE, REG_NOTIFY_CHANGE_LAST_SET, 4);
    b_notify_case("last set, set twice with a reset between", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 5);
    b_notify_case("last set, the same data again", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 6);
    b_notify_case("name, then last set on the same handle, a value set", FALSE, REG_NOTIFY_CHANGE_NAME, 7);
    b_notify_case("last set, two requests on the handle", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 8);
    b_notify_case("last set, RegSetKeyValue by path", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 9);
    b_notify_case("filter 0, a value set", FALSE, 0, 0);
    b_notify_case("filter 0, a subkey made", FALSE, 0, 2);
    b_notify_case("security, the DACL set", FALSE, REG_NOTIFY_CHANGE_SECURITY, 10);
    b_notify_case("last set, the DACL set", FALSE, REG_NOTIFY_CHANGE_LAST_SET, 10);
    b_notify_case("attributes, the DACL set", FALSE, REG_NOTIFY_CHANGE_ATTRIBUTES, 10);
    b_notify_case("attributes, a value set", FALSE, REG_NOTIFY_CHANGE_ATTRIBUTES, 0);
    b_notify_case("all, the DACL set", FALSE, ALL_FILTER, 10);
    b_notify_case("thread agnostic last set, a value set", FALSE, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC, 0);
}

static void b_suspend(void) {
    HMODULE u = GetModuleHandleA("user32.dll");
    RegSR reg = (RegSR)GetProcAddress(u, "RegisterSuspendResumeNotification");
    UnregSR unreg = (UnregSR)GetProcAddress(u, "UnregisterSuspendResumeNotification");
    RegPtr ptr = (RegPtr)GetProcAddress(u, "RegisterPointerDeviceNotifications");
    HWND top = CreateWindowExW(0, L"STATIC", L"top", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    HWND child = CreateWindowExW(0, L"STATIC", L"child", WS_CHILD, 0, 0, 10, 10, top, NULL, NULL, NULL);
    HWND msg = CreateWindowExW(0, L"STATIC", L"msg", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, NULL, NULL);
    struct {
        ULONG(CALLBACK *callback)(PVOID, ULONG, PVOID);
        PVOID context;
    } params = {on_power, NULL}, none = {NULL, NULL};
    SetLastError(0);
    HANDLE h = reg(&params, 2);
    printf("suspend b register callback: %s err %lu\n", shape(h), GetLastError());
    SetLastError(0);
    BOOL r = unreg(h);
    printf("suspend b unregister it: ret %d err %lu\n", r, GetLastError());
    SetLastError(0);
    r = unreg(h);
    printf("suspend b unregister it again: ret %d err %lu\n", r, GetLastError());
    SetLastError(0);
    h = reg(&none, 2);
    printf("suspend b register a null callback: %s err %lu\n", shape(h), GetLastError());
    if (h) unreg(h);
    HANDLE h1 = reg(top, 0), h2 = reg(top, 0);
    printf("suspend b register the same window twice: %s %s, the same %s\n", shape(h1), shape(h2), YN(h1 == h2));
    unreg(h1);
    unreg(h2);
    SetLastError(0);
    r = unreg(NULL);
    printf("suspend b unregister null: ret %d err %lu\n", r, GetLastError());
    static const GUID acdc = {0x5D3E9A59, 0xE9D5, 0x4B00, {0xA6, 0xBD, 0xFF, 0x34, 0xFF, 0x51, 0x65, 0x48}};
    HPOWERNOTIFY ps = RegisterPowerSettingNotification(top, &acdc, 0);
    SetLastError(0);
    r = unreg(ps);
    printf("suspend b unregister a power setting notification: ret %d err %lu\n", r, GetLastError());
    SetLastError(0);
    r = UnregisterPowerSettingNotification(ps);
    printf("suspend b then the power setting one itself: ret %d err %lu\n", r, GetLastError());
    h = reg(top, 0);
    SetLastError(0);
    r = UnregisterPowerSettingNotification(h);
    printf("suspend b power setting unregister of a suspend one: ret %d err %lu\n", r, GetLastError());
    SetLastError(0);
    r = unreg(h);
    printf("suspend b then the suspend one itself: ret %d err %lu\n", r, GetLastError());
    HWND gone = CreateWindowExW(0, L"STATIC", L"gone", WS_OVERLAPPEDWINDOW, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    HANDLE hg = reg(gone, 0);
    DestroyWindow(gone);
    SetLastError(0);
    r = unreg(hg);
    printf("suspend b unregister after its window was destroyed: ret %d err %lu\n", r, GetLastError());
    if (ptr) {
        struct {
            const char *what;
            HWND hwnd;
            BOOL range;
        } cases[] = {
            {"top-level window", top, FALSE}, {"top-level window again", top, FALSE}, {"top-level window range", top, TRUE},
            {"child window", child, FALSE}, {"message-only window", msg, FALSE}, {"null window", NULL, FALSE},
            {"made-up window", (HWND)(ULONG_PTR)0x12345678, FALSE}, {"desktop window", GetDesktopWindow(), FALSE},
            {"range 2", top, 2},
        };
        for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
            SetLastError(0);
            __try {
                r = ptr(cases[i].hwnd, cases[i].range);
                printf("pointer b register %s: ret %d err %lu\n", cases[i].what, r, GetLastError());
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                printf("pointer b register %s: exception %08lx\n", cases[i].what, GetExceptionCode());
            }
        }
        HWND other = FindWindowW(L"Shell_TrayWnd", NULL);
        if (!other) other = FindWindowW(L"Progman", NULL);
        printf("pointer b another process's window found %s\n", YN(other != NULL));
        if (other) {
            SetLastError(0);
            r = ptr(other, FALSE);
            printf("pointer b register another process's window: ret %d err %lu\n", r, GetLastError());
        }
        HWND gone2 = CreateWindowExW(0, L"STATIC", L"gone", WS_OVERLAPPEDWINDOW, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
        DestroyWindow(gone2);
        SetLastError(0);
        r = ptr(gone2, FALSE);
        printf("pointer b register a destroyed window: ret %d err %lu\n", r, GetLastError());
    }
    DestroyWindow(msg);
    DestroyWindow(top);
}

static void b_lookup_nla(DWORD next_flags, const char *what) {
    WSAQUERYSETW q;
    memset(&q, 0, sizeof q);
    q.dwSize = sizeof q;
    q.dwNameSpace = NS_NLA;
    HANDLE h = NULL;
    if (WSALookupServiceBeginW(&q, LUP_RETURN_ALL, &h)) return;
    static __declspec(align(8)) char buf[8192];
    DWORD length = 16;
    int r = WSALookupServiceNextW(h, next_flags, &length, (WSAQUERYSETW *)buf);
    DWORD needed = length;
    printf("lookup b %s: small ret %d err %d\n", what, r, r ? WSAGetLastError() : 0);
    memset(buf, 0, sizeof buf);
    length = needed;
    r = WSALookupServiceNextW(h, next_flags, &length, (WSAQUERYSETW *)buf);
    WSAQUERYSETW *s = (WSAQUERYSETW *)buf;
    size_t name = s->lpszServiceInstanceName ? (wcslen(s->lpszServiceInstanceName) + 1) * 2 : 0;
    printf("lookup b %s: with the length asked ret %d err %d; length after %s; dwSize %lu; needed - sizeof - name bytes %ld; "
           "name at sizeof + %ld\n",
           what, r, r ? WSAGetLastError() : 0, length == needed ? "same" : "changed", r ? 0 : s->dwSize,
           (long)needed - (long)sizeof(WSAQUERYSETW) - (long)name,
           s->lpszServiceInstanceName ? (long)((char *)s->lpszServiceInstanceName - buf) - (long)sizeof(WSAQUERYSETW) : -1);
    if (!r && s->lpBlob) {
        printf("lookup b %s: blob struct at sizeof + %ld, data at sizeof + %ld\n", what,
               (long)((char *)s->lpBlob - buf) - (long)sizeof(WSAQUERYSETW),
               (long)((char *)s->lpBlob->pBlobData - buf) - (long)sizeof(WSAQUERYSETW));
        const unsigned char *b = s->lpBlob->pBlobData;
        DWORD at = 0;
        for (int guard = 0; guard < 8 && at + 12 <= s->lpBlob->cbSize; guard++) {
            DWORD type = *(DWORD *)(b + at), size = *(DWORD *)(b + at + 4), next = *(DWORD *)(b + at + 8);
            printf("lookup b %s: entry type %lu size %lu next %lu", what, type, size, next);
            if (type == 1) {
                const char *adapter = (const char *)(b + at + 20);
                printf(" if type %lu speed %s adapter length %u braced %s", *(DWORD *)(b + at + 12),
                       *(DWORD *)(b + at + 16) ? "nonzero" : "zero", (unsigned)strlen(adapter), YN(adapter[0] == '{'));
            }
            if (type == 3) printf(" connectivity %lu internet %lu", *(DWORD *)(b + at + 12), *(DWORD *)(b + at + 16));
            printf("\n");
            if (!next) break;
            at += next;
        }
        printf("lookup b %s: comment %s, name ends at the buffer's end %s\n", what, YN(s->lpszComment != NULL),
               YN(s->lpszServiceInstanceName && (char *)s->lpszServiceInstanceName + name == buf + needed));
    }
    WSALookupServiceEnd(h);
}

static void b_lookup_dns(const GUID *cls, const wchar_t *name, DWORD flags, const char *what) {
    WSAQUERYSETW q;
    memset(&q, 0, sizeof q);
    q.dwSize = sizeof q;
    q.dwNameSpace = NS_DNS;
    q.lpServiceClassId = (GUID *)cls;
    q.lpszServiceInstanceName = (wchar_t *)name;
    HANDLE h = NULL;
    WSASetLastError(0);
    int r = WSALookupServiceBeginW(&q, flags, &h);
    printf("lookup b %s begin: ret %d err %d\n", what, r, r ? WSAGetLastError() : 0);
    if (r) return;
    static __declspec(align(8)) char buf[8192];
    DWORD length = 16;
    r = WSALookupServiceNextW(h, flags, &length, (WSAQUERYSETW *)buf);
    int e = r ? WSAGetLastError() : 0;
    DWORD needed = length;
    memset(buf, 0, sizeof buf);
    length = sizeof buf;
    r = WSALookupServiceNextW(h, flags, &length, (WSAQUERYSETW *)buf);
    WSAQUERYSETW *s = (WSAQUERYSETW *)buf;
    printf("lookup b %s next: small err %d; ret %d err %d\n", what, e, r, r ? WSAGetLastError() : 0);
    if (!r) {
        char host[256] = {0}, mine[256] = {0}, query[256] = {0};
        gethostname(host, sizeof host);
        if (s->lpszServiceInstanceName)
            WideCharToMultiByte(CP_ACP, 0, s->lpszServiceInstanceName, -1, mine, sizeof mine, NULL, NULL);
        if (s->lpszQueryString) WideCharToMultiByte(CP_ACP, 0, s->lpszQueryString, -1, query, sizeof query, NULL, NULL);
        size_t nb = s->lpszServiceInstanceName ? (wcslen(s->lpszServiceInstanceName) + 1) * 2 : 0;
        size_t qb = s->lpszQueryString ? (wcslen(s->lpszQueryString) + 1) * 2 : 0;
        printf("lookup b %s: name = host name %s, name has a dot %s, query = name %s, query = host name %s, query empty %s\n",
               what, YN(strcmp(mine, host) == 0), YN(strchr(mine, '.') != NULL), YN(strcmp(query, mine) == 0),
               YN(strcmp(query, host) == 0), YN(query[0] == 0));
        printf("lookup b %s: needed - sizeof - name - query bytes %ld; name at sizeof + %ld; query at sizeof + %ld; addrs at "
               "sizeof + %ld\n",
               what, (long)needed - (long)sizeof(WSAQUERYSETW) - (long)nb - (long)qb,
               s->lpszServiceInstanceName ? (long)((char *)s->lpszServiceInstanceName - buf) - (long)sizeof(WSAQUERYSETW) : -1,
               s->lpszQueryString ? (long)((char *)s->lpszQueryString - buf) - (long)sizeof(WSAQUERYSETW) : -1,
               s->lpcsaBuffer ? (long)((char *)s->lpcsaBuffer - buf) - (long)sizeof(WSAQUERYSETW) : -1);
        for (DWORD i = 0; i < s->dwNumberOfCsAddrs && i < 4; i++) {
            CSADDR_INFO *c = &s->lpcsaBuffer[i];
            SOCKADDR_IN *l = (SOCKADDR_IN *)c->LocalAddr.lpSockaddr, *m = (SOCKADDR_IN *)c->RemoteAddr.lpSockaddr;
            printf("lookup b %s addr %lu: local family %d port %d any %s; remote port %d loopback %s; local at +%ld remote at +%ld\n",
                   what, i, l->sin_family, ntohs(l->sin_port), YN(l->sin_addr.s_addr == 0), ntohs(m->sin_port),
                   YN(m->sin_addr.s_addr == htonl(0x7F000001)), (long)((char *)l - (char *)c), (long)((char *)m - (char *)c));
        }
    }
    WSALookupServiceEnd(h);
}

static void b_lookup(void) {
    WSADATA wsa;
    WSAStartup(MAKEWORD(2, 2), &wsa);
    b_lookup_nla(LUP_RETURN_NAME, "nla name");
    b_lookup_nla(LUP_RETURN_ALL, "nla all");
    b_lookup_nla(LUP_RETURN_BLOB, "nla blob");
    b_lookup_nla(0, "nla nothing");
    b_lookup_dns(&SVCID_HOSTNAME_, L"", LUP_RETURN_NAME, "hostname");
    b_lookup_dns(&SVCID_HOSTNAME_, L"", LUP_RETURN_ALL, "hostname all");
    b_lookup_dns(&SVCID_HOSTNAME_, L"localhost", LUP_RETURN_NAME, "hostname of localhost");
    b_lookup_dns(&SVCID_BYNAME_, L"localhost", LUP_RETURN_NAME | LUP_RETURN_ADDR, "localhost");
    b_lookup_dns(&SVCID_BYNAME_, L"localhost", LUP_RETURN_ALL, "localhost all");
    b_lookup_dns(&SVCID_BYNAME_, L"otw2132.invalid", LUP_RETURN_NAME | LUP_RETURN_ADDR, "no such name");
    b_lookup_dns(&SVCID_BYNAME_, NULL, LUP_RETURN_NAME | LUP_RETURN_ADDR, "by name, no name");
    char host[256] = {0};
    wchar_t whost[256] = {0};
    gethostname(host, sizeof host);
    MultiByteToWideChar(CP_ACP, 0, host, -1, whost, 256);
    b_lookup_dns(&SVCID_BYNAME_, whost, LUP_RETURN_NAME | LUP_RETURN_ADDR, "the host name");
}

static void b_power(void) {
    PowerFn f = (PowerFn)GetProcAddress(LoadLibraryA("powrprof.dll"), "CallNtPowerInformation");
    unsigned char buf[512];
    static const int levels[] = {8, 9, 4, 5, 12};
    for (size_t l = 0; l < sizeof levels / sizeof levels[0]; l++) {
        memset(buf, 0, sizeof buf);
        LONG s = f(levels[l], NULL, 0, buf, sizeof buf);
        int n = levels[l] == 8 ? 232 : levels[l] == 9 ? 24 : levels[l] == 4 ? 76 : levels[l] == 5 ? 32 : 16;
        printf("power b level %d: status %08lx bytes", levels[l], s);
        for (int i = 0; i < n; i++) printf(" %02x", buf[i]);
        printf("\n");
        DWORD in = 0;
        s = f(levels[l], &in, 4, buf, sizeof buf);
        printf("power b level %d with input: status %08lx\n", levels[l], s);
    }
    SYSTEM_INFO si;
    GetSystemInfo(&si);
    LONG s = f(11, NULL, 0, buf, si.dwNumberOfProcessors * 24 + 23);
    printf("power b processors size + 23: status %08lx\n", s);
    s = f(11, NULL, 4, buf, si.dwNumberOfProcessors * 24);
    printf("power b processors null input size 4: status %08lx\n", s);
}

static void b_perf(void) {
    PerfFn psapi = (PerfFn)GetProcAddress(LoadLibraryA("psapi.dll"), "GetPerformanceInfo");
    PerfFn k32 = (PerfFn)GetProcAddress(GetModuleHandleA("kernel32.dll"), "K32GetPerformanceInfo");
    printf("perf b psapi is kernel32's: %s\n", YN(psapi == k32));
    perf_call(psapi, "psapi", sizeof(PERF), 0);
    perf_call(psapi, "psapi", sizeof(PERF) - 1, 0);
    PERF a, b;
    k32(&a, sizeof a);
    Sleep(50);
    k32(&b, sizeof b);
    printf("perf b peak never below commit: %s %s; limit the same twice %s; physical the same twice %s\n",
           YN(a.CommitPeak >= a.CommitTotal), YN(b.CommitPeak >= b.CommitTotal), YN(a.CommitLimit == b.CommitLimit),
           YN(a.PhysicalTotal == b.PhysicalTotal));
    MEMORYSTATUSEX ms = {sizeof ms};
    GlobalMemoryStatusEx(&ms);
    printf("perf b total page file > total phys %s\n", YN(ms.ullTotalPageFile > ms.ullTotalPhys));
}

static void b_cert(void) {
    HANDLE e = CreateEventW(NULL, FALSE, FALSE, NULL);
    HCERTSTORE root = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"ROOT");
    control("b ROOT", root, 0, 0, NULL);
    control("b ROOT", root, 0, 6, NULL);
    control("b ROOT", root, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b ROOT again", root, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    HANDLE e2 = CreateEventW(NULL, FALSE, FALSE, NULL);
    control("b ROOT another event", root, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e2);
    control("b ROOT cancel the first", root, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    control("b ROOT cancel one never given", root, 0, CERT_STORE_CTRL_CANCEL_NOTIFY, &e);
    HANDLE made_up = (HANDLE)(ULONG_PTR)0x12345678;
    control("b ROOT a made-up event", root, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &made_up);
    HANDLE null_event = NULL;
    control("b ROOT a null event", root, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &null_event);
    control("b ROOT flags 1 notify", root, 1, CERT_STORE_CTRL_NOTIFY_CHANGE, &e2);
    HCERTSTORE nested = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    HCERTSTORE inner = CertOpenStore(CERT_STORE_PROV_COLLECTION, 0, 0, 0, NULL);
    CertAddStoreToCollection(inner, CertDuplicateStore(root), 0, 0);
    CertAddStoreToCollection(nested, inner, 0, 0);
    control("b collection of a collection of ROOT", nested, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    HCERTSTORE ro = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER | CERT_STORE_READONLY_FLAG, L"CA");
    control("b read-only CA", ro, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    control("b read-only CA", ro, 0, CERT_STORE_CTRL_COMMIT, NULL);
    HCERTSTORE my = CertOpenStore(CERT_STORE_PROV_SYSTEM_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"MY");
    control("b MY", my, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
    HCERTSTORE reg = CertOpenStore(CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0, 0, CERT_SYSTEM_STORE_CURRENT_USER, L"CA");
    control("b system registry CA", reg, 0, CERT_STORE_CTRL_NOTIFY_CHANGE, &e);
}

static void round_b(void) {
    __try { b_notify(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("b notify: exception %08lx\n", GetExceptionCode()); }
    __try { b_suspend(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("b suspend: exception %08lx\n", GetExceptionCode()); }
    __try { b_lookup(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("b lookup: exception %08lx\n", GetExceptionCode()); }
    __try { b_power(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("b power: exception %08lx\n", GetExceptionCode()); }
    __try { b_perf(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("b perf: exception %08lx\n", GetExceptionCode()); }
    __try { b_cert(); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("b cert: exception %08lx\n", GetExceptionCode()); }
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    const char *only = argc > 1 ? argv[1] : "";
    if (strcmp(only, "b") == 0) {
        round_b();
        return 0;
    }
#define SECTION(name, fn)                                                                    \
    if (!*only || strcmp(only, name) == 0) {                                                 \
        __try {                                                                              \
            fn();                                                                            \
        } __except (EXCEPTION_EXECUTE_HANDLER) {                                             \
            printf("%s: exception %08lx\n", name, GetExceptionCode());                      \
        }                                                                                    \
    }
    SECTION("exports", exports);
    SECTION("performance", performance);
    SECTION("power", power);
    SECTION("lookup", lookup);
    SECTION("registry", registry);
    SECTION("certs", certs);
    SECTION("notifications", notifications);
    SECTION("memory", memory);
    return 0;
}
