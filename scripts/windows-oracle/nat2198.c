/* What Windows answers for the functions a native DLL diagnosis found the
 * Windows 11 comctl32 v6, uxtheme and Double Commander calling and OTW
 * lacking (#2198): QISearch (shlwapi ordinal 219), ntdll's EtwEvent*
 * (the provider side of event tracing), shell32's plain SHGetFileInfo
 * export and user32's IsTopLevelWindow.
 *
 * Each line is `section case: values`; pointers are printed only as how
 * they relate (equal, null, offsets), never as addresses.
 *
 * cl /nologo /W3 /MT nat2198.c   (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <objbase.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "ole32.lib")

/* ── QISearch ─────────────────────────────────────────────────────── */

typedef struct {
    const IID *piid;
    DWORD dwOffset;
} QITAB_;

typedef HRESULT(WINAPI *QISearchFn)(void *, const QITAB_ *, REFIID, void **);

/* An object with three interface pointers, each its own vtable, and a
 * count of AddRef calls per interface. */
typedef struct Obj Obj;
typedef struct {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(void *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(void *);
    ULONG(STDMETHODCALLTYPE *Release)(void *);
} Vtbl;
struct Obj {
    const Vtbl *a;
    const Vtbl *b;
    const Vtbl *c;
    int addrefs[3];
    int releases;
};

static Obj obj;

static int which(void *self)
{
    return (int)(((char *)self - (char *)&obj) / sizeof(void *));
}
static HRESULT STDMETHODCALLTYPE qi(void *self, REFIID riid, void **ppv)
{
    (void)self; (void)riid;
    *ppv = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE addref(void *self)
{
    obj.addrefs[which(self)]++;
    return 2;
}
static ULONG STDMETHODCALLTYPE release(void *self)
{
    (void)self;
    obj.releases++;
    return 1;
}
static const Vtbl vt = {qi, addref, release};

static const IID IID_A = {0x11111111, 0x1111, 0x1111, {1, 1, 1, 1, 1, 1, 1, 1}};
static const IID IID_B = {0x22222222, 0x2222, 0x2222, {2, 2, 2, 2, 2, 2, 2, 2}};
static const IID IID_C = {0x33333333, 0x3333, 0x3333, {3, 3, 3, 3, 3, 3, 3, 3}};
static const IID IID_X = {0x44444444, 0x4444, 0x4444, {4, 4, 4, 4, 4, 4, 4, 4}};

static void show(const char *name, HRESULT hr, void *got)
{
    if (got == NULL)
        printf("qisearch %s: hr 0x%08lx ppv null", name, (unsigned long)hr);
    else if (got == (void *)0x1234)
        printf("qisearch %s: hr 0x%08lx ppv untouched", name, (unsigned long)hr);
    else
        printf("qisearch %s: hr 0x%08lx ppv offset %d", name, (unsigned long)hr, (int)((char *)got - (char *)&obj));
    printf(" addrefs %d %d %d releases %d\n", obj.addrefs[0], obj.addrefs[1], obj.addrefs[2], obj.releases);
    memset(obj.addrefs, 0, sizeof obj.addrefs);
    obj.releases = 0;
}

static void qisearch(void)
{
    HMODULE shlwapi = LoadLibraryA("shlwapi.dll");
    QISearchFn search = (QISearchFn)GetProcAddress(shlwapi, (LPCSTR)219);
    QISearchFn named = (QISearchFn)GetProcAddress(shlwapi, "QISearch");
    /* B first, then C: the IUnknown case shows whether the first entry
     * (B, offset one pointer) answers. */
    QITAB_ table[] = {
        {&IID_B, (DWORD)(sizeof(void *))},
        {&IID_C, (DWORD)(2 * sizeof(void *))},
        {NULL, 0},
    };
    QITAB_ empty[] = {{NULL, 0}};
    void *ppv;
    HRESULT hr;
    obj.a = obj.b = obj.c = &vt;
    printf("qisearch ordinal-219: %s, named %s\n", search ? "found" : "missing", named == NULL ? "missing" : named == search ? "same" : "other");
    if (!search)
        return;
    ppv = (void *)0x1234; hr = search(&obj, table, &IID_B, &ppv); show("first-listed", hr, ppv);
    ppv = (void *)0x1234; hr = search(&obj, table, &IID_C, &ppv); show("second-listed", hr, ppv);
    ppv = (void *)0x1234; hr = search(&obj, table, &IID_IUnknown, &ppv); show("iunknown", hr, ppv);
    ppv = (void *)0x1234; hr = search(&obj, table, &IID_X, &ppv); show("unlisted", hr, ppv);
    ppv = (void *)0x1234; hr = search(&obj, table, &IID_A, &ppv); show("unlisted-a", hr, ppv);
    ppv = (void *)0x1234; hr = search(&obj, empty, &IID_IUnknown, &ppv); show("empty-iunknown", hr, ppv);
    ppv = (void *)0x1234; hr = search(&obj, empty, &IID_B, &ppv); show("empty-listed", hr, ppv);
    hr = search(&obj, table, &IID_B, NULL); show("null-ppv", hr, (void *)0x1234);
}

/* ── ntdll's EtwEvent* ────────────────────────────────────────────── */

typedef ULONG(NTAPI *EtwRegisterFn)(const GUID *, void *, void *, ULONGLONG *);
typedef ULONG(NTAPI *EtwUnregisterFn)(ULONGLONG);
typedef ULONG(NTAPI *EtwSetInformationFn)(ULONGLONG, int, void *, ULONG);
typedef ULONG(NTAPI *EtwWriteTransferFn)(ULONGLONG, const void *, const GUID *, const GUID *, ULONG, void *);
typedef BOOLEAN(NTAPI *EtwEnabledFn)(ULONGLONG, const void *);

typedef struct {
    USHORT Id;
    UCHAR Version, Channel, Level, Opcode;
    USHORT Task;
    ULONGLONG Keyword;
} Descriptor;

static void etw(int bad)
{
    HMODULE ntdll = GetModuleHandleA("ntdll.dll");
    HMODULE advapi = LoadLibraryA("advapi32.dll");
    static const char *names[][2] = {
        {"EtwEventRegister", "EventRegister"},
        {"EtwEventUnregister", "EventUnregister"},
        {"EtwEventSetInformation", "EventSetInformation"},
        {"EtwEventWriteTransfer", "EventWriteTransfer"},
        {"EtwEventEnabled", "EventEnabled"},
        {"EtwEventWrite", "EventWrite"},
    };
    EtwRegisterFn reg = (EtwRegisterFn)GetProcAddress(ntdll, "EtwEventRegister");
    EtwUnregisterFn unreg = (EtwUnregisterFn)GetProcAddress(ntdll, "EtwEventUnregister");
    EtwSetInformationFn setinfo = (EtwSetInformationFn)GetProcAddress(ntdll, "EtwEventSetInformation");
    EtwWriteTransferFn write = (EtwWriteTransferFn)GetProcAddress(ntdll, "EtwEventWriteTransfer");
    EtwEnabledFn enabled = (EtwEnabledFn)GetProcAddress(ntdll, "EtwEventEnabled");
    static const GUID provider = {0x5a5a5a5a, 0x2198, 0x2198, {0x21, 0x98, 0x21, 0x98, 0x21, 0x98, 0x21, 0x98}};
    Descriptor d = {1, 0, 0, 4, 0, 0, 0};
    ULONGLONG h = 0x1234, h2 = 0;
    UCHAR traits[] = {3, 0, 0};
    ULONG r;
    int i;
    for (i = 0; i < 6; i++) {
        FARPROC n = GetProcAddress(ntdll, names[i][0]);
        FARPROC a = GetProcAddress(advapi, names[i][1]);
        printf("etw export %s: %s, advapi32 %s %s\n", names[i][0], n ? "found" : "missing", names[i][1],
               a == NULL ? "missing" : a == n ? "same address" : "other address");
    }
    if (!reg || !unreg || !setinfo || !write || !enabled)
        return;
    SetLastError(0xabcd);
    r = reg(&provider, NULL, NULL, &h);
    printf("etw register: %lu handle %s err 0x%lx\n", r, h == 0 ? "zero" : h == 0x1234 ? "untouched" : "set", GetLastError());
    r = reg(&provider, NULL, NULL, &h2);
    printf("etw register-again: %lu handle %s, %s the first\n", r, h2 == 0 ? "zero" : "set", h2 == h ? "same as" : "not");
    printf("etw register-null-guid: %lu\n", reg(NULL, NULL, NULL, &h2));
    printf("etw register-null-handle: %lu\n", reg(&provider, NULL, NULL, NULL));
    printf("etw enabled: %u\n", enabled(h, &d));
    printf("etw enabled-zero-handle: %u\n", enabled(0, &d));
    printf("etw write-transfer: %lu\n", write(h, &d, NULL, NULL, 0, NULL));
    printf("etw write-transfer-zero-handle: %lu\n", write(0, &d, NULL, NULL, 0, NULL));
    /* EventProviderSetTraits (2), EventProviderBinaryTrackInfo (0),
     * EventProviderSetReserved1 (1), an unknown class (99). */
    printf("etw set-information-traits: %lu\n", setinfo(h, 2, traits, sizeof traits));
    printf("etw set-information-class-0: %lu\n", setinfo(h, 0, NULL, 0));
    printf("etw set-information-class-99: %lu\n", setinfo(h, 99, traits, sizeof traits));
    printf("etw set-information-zero-handle: %lu\n", setinfo(0, 2, traits, sizeof traits));
    printf("etw unregister: %lu\n", unreg(h));
    printf("etw unregister-again: %lu\n", unreg(h));
    printf("etw unregister-second: %lu\n", unreg(h2));
    printf("etw unregister-zero: %lu\n", unreg(0));
    if (bad) {
        /* Handles that were never given: in a process of their own, in
         * case they fault. */
        fflush(stdout);
        printf("etw unregister-bogus: %lu\n", unreg(0x1234));
        fflush(stdout);
        printf("etw write-transfer-after-unregister: %lu\n", write(h, &d, NULL, NULL, 0, NULL));
        fflush(stdout);
        printf("etw write-transfer-bogus-handle: %lu\n", write(0x1234, &d, NULL, NULL, 0, NULL));
    }
}

/* ── shell32's plain SHGetFileInfo ────────────────────────────────── */

static void shgfi(void)
{
    HMODULE shell32 = LoadLibraryA("shell32.dll");
    FARPROC plain = GetProcAddress(shell32, "SHGetFileInfo");
    FARPROC a = GetProcAddress(shell32, "SHGetFileInfoA");
    FARPROC w = GetProcAddress(shell32, "SHGetFileInfoW");
    printf("shgfi plain: %s, %s\n", plain ? "found" : "missing",
           plain == NULL ? "-" : plain == a ? "same as SHGetFileInfoA" : plain == w ? "same as SHGetFileInfoW" : "its own");
}

/* ── user32's IsTopLevelWindow ────────────────────────────────────── */

typedef BOOL(WINAPI *IsTopFn)(HWND);

static void toplevel(void)
{
    IsTopFn is_top = (IsTopFn)GetProcAddress(GetModuleHandleA("user32.dll"), "IsTopLevelWindow");
    HWND top, child, owned, message, popup;
    printf("toplevel export: %s\n", is_top ? "found" : "missing");
    if (!is_top)
        return;
    top = CreateWindowExA(0, "STATIC", "top", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    child = CreateWindowExA(0, "STATIC", "child", WS_CHILD, 0, 0, 10, 10, top, NULL, NULL, NULL);
    owned = CreateWindowExA(0, "STATIC", "owned", WS_OVERLAPPED, 0, 0, 10, 10, top, NULL, NULL, NULL);
    popup = CreateWindowExA(0, "STATIC", "popup", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    message = CreateWindowExA(0, "STATIC", "message", 0, 0, 0, 10, 10, HWND_MESSAGE, NULL, NULL, NULL);
    SetLastError(0);
    printf("toplevel top: %d err %lu\n", is_top(top), GetLastError());
    SetLastError(0);
    printf("toplevel child: %d err %lu\n", is_top(child), GetLastError());
    printf("toplevel owned: %d\n", is_top(owned));
    printf("toplevel popup: %d\n", is_top(popup));
    printf("toplevel message-only: %d\n", is_top(message));
    printf("toplevel desktop: %d\n", is_top(GetDesktopWindow()));
    SetLastError(0);
    printf("toplevel null: %d err %lu\n", is_top(NULL), GetLastError());
    SetLastError(0);
    printf("toplevel bogus: %d err %lu\n", is_top((HWND)(ULONG_PTR)0x1234), GetLastError());
    DestroyWindow(child);
    SetLastError(0);
    printf("toplevel destroyed-child: %d err %lu\n", is_top(child), GetLastError());
    DestroyWindow(owned);
    DestroyWindow(popup);
    DestroyWindow(message);
    DestroyWindow(top);
}

int main(int argc, char **argv)
{
    const char *s = argc > 1 ? argv[1] : "all";
    if (!strcmp(s, "qisearch") || !strcmp(s, "all")) qisearch();
    if (!strcmp(s, "etw") || !strcmp(s, "all")) etw(0);
    if (!strcmp(s, "etwbad")) etw(1);
    if (!strcmp(s, "shgfi") || !strcmp(s, "all")) shgfi();
    if (!strcmp(s, "toplevel") || !strcmp(s, "all")) toplevel();
    return 0;
}
