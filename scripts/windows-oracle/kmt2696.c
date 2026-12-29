/* What GDI32's D3DKMT adapter functions answer (#2696):
 * D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
 * D3DKMTSetProcessSchedulingPriorityClass, and beside them
 * D3DKMTCloseAdapter and D3DKMTEnumAdapters2. For the adapters DXGI
 * lists, a LUID nobody has, wrong sizes, NULL and query types the adapter
 * does not serve.
 *
 * Each line is `section case: values`. Handles, pointers and LUIDs are
 * never printed, only whether they were set or equal another. A call that
 * faults prints `fault CODE`.
 *
 * cl /nologo /W3 /MT kmt2696.c   (x64 and x86); kmt2696 SECTION
 */
#define _CRT_SECURE_NO_WARNINGS
#define COBJMACROS
#define INITGUID
#include <windows.h>
#include <dxgi.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "dxguid.lib")
#pragma comment(lib, "advapi32.lib")

typedef struct {
    LUID luid;
    UINT handle;
} OpenByLuid;

typedef struct {
    UINT handle;
    UINT type;
    void *data;
    UINT size;
} Query;

typedef struct {
    UINT handle;
    LUID luid;
    ULONG sources;
    BOOL precise;
} AdapterInfo;

typedef struct {
    ULONG count;
    AdapterInfo *adapters;
} Enum2;

typedef struct {
    WCHAR name[32];
    UINT handle;
    LUID luid;
    UINT source;
} OpenByName;

typedef LONG (WINAPI *Call1)(void *);
typedef LONG (WINAPI *Call2)(HANDLE, UINT_PTR);

static Call1 open_luid, open_name, close_it, query_it, enum2;
static Call2 set_class, get_class;
static LUID luids[8];
static int adapters;

/* The status, or the fault's code with `fault` set. */
static int fault;
static LONG call(Call1 f, void *p)
{
    LONG st;
    fault = 0;
    __try {
        st = f(p);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = 1;
        st = (LONG)GetExceptionCode();
    }
    return st;
}

static const char *shown(LONG st)
{
    static char text[4][32];
    static int at;
    char *t = text[at++ & 3];
    sprintf(t, "%s%08lx", fault ? "fault " : "", st);
    return t;
}

static void find_adapters(void)
{
    IDXGIFactory1 *factory = NULL;
    IDXGIAdapter1 *adapter;
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)))
        return;
    while (adapters < 8 && IDXGIFactory1_EnumAdapters1(factory, adapters, &adapter) == S_OK) {
        DXGI_ADAPTER_DESC1 d;
        IDXGIAdapter1_GetDesc1(adapter, &d);
        luids[adapters++] = d.AdapterLuid;
        IDXGIAdapter1_Release(adapter);
    }
    IDXGIFactory1_Release(factory);
}

static int same(LUID a, LUID b)
{
    return a.LowPart == b.LowPart && a.HighPart == b.HighPart;
}

static int which(LUID l)
{
    int i;
    for (i = 0; i < adapters; i++)
        if (same(l, luids[i]))
            return i;
    return -1;
}

static const char *handle_text(UINT h)
{
    return h == 0x55555555 ? "untouched" : h ? "set" : "zero";
}

static UINT opened(int index)
{
    OpenByLuid o;
    memset(&o, 0x55, sizeof o);
    o.luid = luids[index];
    return call(open_luid, &o) == 0 ? o.handle : 0;
}

static void close_handle(UINT h)
{
    call(close_it, &h);
}

static void s_open(void)
{
    OpenByLuid o, p;
    OpenByName n;
    DISPLAY_DEVICEW dd;
    UINT h;
    LONG st;
    int i;
    printf("open sizes: luid=%u query=%u info=%u enum2=%u\n", (unsigned)sizeof(OpenByLuid), (unsigned)sizeof(Query), (unsigned)sizeof(AdapterInfo), (unsigned)sizeof(Enum2));
    printf("open adapters: %d\n", adapters);
    for (i = 0; i < adapters; i++) {
        memset(&o, 0x55, sizeof o);
        o.luid = luids[i];
        st = call(open_luid, &o);
        printf("open adapter%d: %s handle=%s same-luid=%d\n", i, shown(st), handle_text(o.handle), same(o.luid, luids[i]));
        memset(&p, 0x55, sizeof p);
        p.luid = luids[i];
        st = call(open_luid, &p);
        printf("open adapter%d again: %s same-handle=%d\n", i, shown(st), p.handle == o.handle);
        h = p.handle;
        st = call(close_it, &h);
        printf("open adapter%d close second: %s\n", i, shown(st));
        h = o.handle;
        st = call(close_it, &h);
        printf("open adapter%d close: %s\n", i, shown(st));
        st = call(close_it, &h);
        printf("open adapter%d close twice: %s\n", i, shown(st));
    }
    memset(&o, 0x55, sizeof o);
    o.luid.LowPart = 0x12345678;
    o.luid.HighPart = 0x1234;
    st = call(open_luid, &o);
    printf("open nobody: %s handle=%s\n", shown(st), handle_text(o.handle));
    memset(&o, 0x55, sizeof o);
    o.luid.LowPart = 0;
    o.luid.HighPart = 0;
    st = call(open_luid, &o);
    printf("open zero: %s handle=%s\n", shown(st), handle_text(o.handle));
    memset(&o, 0x55, sizeof o);
    o.luid = luids[0];
    o.luid.HighPart++;
    st = call(open_luid, &o);
    printf("open other high part: %s handle=%s\n", shown(st), handle_text(o.handle));
    st = call(open_luid, NULL);
    printf("open null: %s\n", shown(st));
    st = call(open_luid, (void *)0x1000);
    printf("open unreadable: %s\n", shown(st));
    memset(&dd, 0, sizeof dd);
    dd.cb = sizeof dd;
    EnumDisplayDevicesW(NULL, 0, &dd, 0);
    memset(&n, 0x55, sizeof n);
    lstrcpyW(n.name, dd.DeviceName);
    st = call(open_name, &n);
    printf("open by name: %s adapter=%d\n", shown(st), which(n.luid));
}

static void s_enum(void)
{
    AdapterInfo a[16];
    Enum2 e;
    LONG st;
    ULONG i, all;
    e.count = 0;
    e.adapters = NULL;
    st = call(enum2, &e);
    all = e.count;
    printf("enum no array: %s count=%lu\n", shown(st), e.count);
    e.count = 55;
    e.adapters = NULL;
    st = call(enum2, &e);
    printf("enum no array count 55: %s count=%lu\n", shown(st), e.count);
    memset(a, 0x55, sizeof a);
    e.count = 16;
    e.adapters = a;
    st = call(enum2, &e);
    printf("enum 16: %s count=%lu\n", shown(st), e.count);
    for (i = 0; i < e.count && i < 16; i++)
        printf("enum entry%lu: adapter=%d handle=%s sources=%lu precise=%d\n", i, which(a[i].luid), handle_text(a[i].handle), a[i].sources, a[i].precise);
    memset(a, 0x55, sizeof a);
    e.count = all ? all - 1 : 0;
    e.adapters = a;
    st = call(enum2, &e);
    printf("enum one too few: %s count=%lu first=%s\n", shown(st), e.count, handle_text(a[0].handle));
    memset(a, 0x55, sizeof a);
    e.count = 0;
    e.adapters = a;
    st = call(enum2, &e);
    printf("enum none: %s count=%lu first=%s\n", shown(st), e.count, handle_text(a[0].handle));
    st = call(enum2, NULL);
    printf("enum null: %s\n", shown(st));
}

static LONG ask(UINT handle, UINT type, void *data, UINT size)
{
    Query q;
    memset(&q, 0, sizeof q);
    q.handle = handle;
    q.type = type;
    q.data = data;
    q.size = size;
    return call(query_it, &q);
}

/* Every type 0 to 100, at every size to 1024 in steps of 4, the buffer
 * zeroed and then filled with 0x55: the statuses met, the sizes taken,
 * what was written. */
static void s_types(void)
{
    static BYTE b[2048], z[2048];
    int i;
    UINT type;
    for (i = 0; i < adapters; i++) {
        UINT h = opened(i);
        for (type = 0; type <= 100; type++) {
            UINT size, first = 0, last = 0, taken = 0, k, zero_changed = 0, end = 0;
            LONG first_fail = 0, at_four = 0;
            for (size = 4; size <= 1024; size += 4) {
                LONG st;
                memset(z, 0, sizeof z);
                st = ask(h, type, z, size);
                if (size == 4)
                    at_four = st;
                if (st == 0) {
                    if (!taken)
                        first = size;
                    last = size;
                    taken++;
                } else {
                    first_fail = st;
                }
            }
            printf("type adapter%d %u: size4=%08lx", i, type, at_four);
            if (!taken) {
                printf(" none lastfail=%08lx\n", first_fail);
                continue;
            }
            printf(" first=%u last=%u taken=%u", first, last, taken);
            memset(z, 0, sizeof z);
            ask(h, type, z, first);
            memset(b, 0x55, sizeof b);
            printf(" zeroed: words=");
            for (k = 0; k < first / 4 && k < 12; k++)
                printf("%s%08lx", k ? "," : "", ((ULONG *)z)[k]);
            for (k = 0; k < first; k++)
                if (z[k])
                    zero_changed++;
            printf(" nonzero=%u filled: ", zero_changed);
            printf("%08lx", ask(h, type, b, first));
            for (k = 0; k < sizeof b; k++)
                if (b[k] != 0x55)
                    end = k + 1;
            printf(" end=%u words=", end);
            for (k = 0; k < first / 4 && k < 12; k++)
                printf("%s%08lx", k ? "," : "", ((ULONG *)b)[k]);
            printf("\n");
        }
        close_handle(h);
    }
}

static void s_query(void)
{
    /* DRIVERVERSION 13, ADAPTERTYPE 15, WDDM_2_7_CAPS 70 */
    static const UINT types[] = {13, 15, 70};
    static const UINT sizes[] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 12, 16, 64};
    BYTE b[128];
    int i, k, n;
    LONG st;
    for (i = 0; i < adapters; i++) {
        UINT h = opened(i);
        for (k = 0; k < 3; k++) {
            for (n = 0; n < sizeof sizes / sizeof *sizes; n++) {
                memset(b, 0x55, sizeof b);
                st = ask(h, types[k], b, sizes[n]);
                printf("query adapter%d type%u size%u: %s word=%08lx\n", i, types[k], sizes[n], shown(st), *(ULONG *)b);
            }
            st = ask(h, types[k], NULL, 4);
            printf("query adapter%d type%u no data: %s\n", i, types[k], shown(st));
            st = ask(h, types[k], NULL, 0);
            printf("query adapter%d type%u no data no size: %s\n", i, types[k], shown(st));
            st = ask(h, types[k], (void *)0x1000, 4);
            printf("query adapter%d type%u unwritable: %s\n", i, types[k], shown(st));
        }
        st = ask(h, 0xFFFF, b, 4);
        printf("query adapter%d type65535: %s\n", i, shown(st));
        st = ask(h, 0xFFFFFFFF, b, 4);
        printf("query adapter%d type-1: %s\n", i, shown(st));
        close_handle(h);
        st = ask(h, 15, b, 4);
        printf("query adapter%d closed: %s\n", i, shown(st));
    }
    st = ask(0, 15, b, 4);
    printf("query no adapter: %s\n", shown(st));
    st = ask(0x12345678, 15, b, 4);
    printf("query unknown adapter: %s\n", shown(st));
    st = ask(0, 0xFFFF, b, 4);
    printf("query no adapter type65535: %s\n", shown(st));
    st = ask(0, 15, NULL, 0);
    printf("query no adapter no data: %s\n", shown(st));
    st = call(query_it, NULL);
    printf("query null: %s\n", shown(st));
    st = call(query_it, (void *)0x1000);
    printf("query unreadable: %s\n", shown(st));
}

static LONG set(HANDLE process, UINT_PTR kind)
{
    LONG st;
    fault = 0;
    __try {
        st = set_class(process, kind);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        fault = 1;
        st = (LONG)GetExceptionCode();
    }
    return st;
}

static void now(HANDLE process)
{
    UINT kind = 0x55555555;
    LONG st = get_class(process, (UINT_PTR)&kind);
    printf(" now=%08lx,%x\n", st, kind);
}

static void classes(const char *what)
{
    static const UINT order[] = {0, 1, 2, 3, 4, 5, 6, 0xFFFFFFFF};
    HANDLE me = GetCurrentProcess();
    int i;
    printf("class %s start:", what);
    now(me);
    for (i = 0; i < sizeof order / sizeof *order; i++) {
        LONG st;
        set(me, 2);
        st = set(me, order[i]);
        printf("class %s set%d: %s", what, (int)order[i], shown(st));
        now(me);
    }
    set(me, 2);
}

static int privilege(DWORD attributes)
{
    HANDLE token;
    TOKEN_PRIVILEGES tp;
    int ok;
    OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &token);
    tp.PrivilegeCount = 1;
    LookupPrivilegeValueW(NULL, L"SeIncreaseBasePriorityPrivilege", &tp.Privileges[0].Luid);
    tp.Privileges[0].Attributes = attributes;
    ok = AdjustTokenPrivileges(token, FALSE, &tp, 0, NULL, NULL) && GetLastError() == 0;
    CloseHandle(token);
    return ok;
}

static void s_class(void)
{
    HANDLE limited;
    LONG st;
    classes("as started");
    printf("class privilege enabled: %d\n", privilege(SE_PRIVILEGE_ENABLED));
    classes("enabled");
    printf("class privilege removed: %d\n", privilege(SE_PRIVILEGE_REMOVED));
    classes("removed");
    st = set(NULL, 2);
    printf("class no process: %s\n", shown(st));
    st = set((HANDLE)(UINT_PTR)0x12344, 2);
    printf("class unknown process: %s\n", shown(st));
    st = set(NULL, 6);
    printf("class no process set6: %s\n", shown(st));
    st = set(GetCurrentThread(), 2);
    printf("class a thread: %s\n", shown(st));
    limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
    st = set(limited, 2);
    printf("class limited handle: %s\n", shown(st));
    CloseHandle(limited);
    limited = OpenProcess(PROCESS_SET_INFORMATION, FALSE, GetCurrentProcessId());
    st = set(limited, 2);
    printf("class set-information handle: %s\n", shown(st));
    CloseHandle(limited);
}

int main(int argc, char **argv)
{
    HMODULE gdi32 = LoadLibraryW(L"gdi32.dll");
    const char *s = argc > 1 ? argv[1] : "open";
    setvbuf(stdout, NULL, _IONBF, 0);
    open_luid = (Call1)GetProcAddress(gdi32, "D3DKMTOpenAdapterFromLuid");
    open_name = (Call1)GetProcAddress(gdi32, "D3DKMTOpenAdapterFromGdiDisplayName");
    close_it = (Call1)GetProcAddress(gdi32, "D3DKMTCloseAdapter");
    query_it = (Call1)GetProcAddress(gdi32, "D3DKMTQueryAdapterInfo");
    enum2 = (Call1)GetProcAddress(gdi32, "D3DKMTEnumAdapters2");
    set_class = (Call2)GetProcAddress(gdi32, "D3DKMTSetProcessSchedulingPriorityClass");
    get_class = (Call2)GetProcAddress(gdi32, "D3DKMTGetProcessSchedulingPriorityClass");
    if (!open_luid || !open_name || !close_it || !query_it || !enum2 || !set_class || !get_class) {
        printf("%s: exports missing\n", s);
        return 2;
    }
    find_adapters();
    if (!strcmp(s, "open"))
        s_open();
    else if (!strcmp(s, "enum"))
        s_enum();
    else if (!strcmp(s, "types"))
        s_types();
    else if (!strcmp(s, "query"))
        s_query();
    else if (!strcmp(s, "class"))
        s_class();
    return 0;
}
