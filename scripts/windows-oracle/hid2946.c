// What the functions of HID.DLL that PPSSPP imports answer for a handle
// that is no HID device's (#2946): HidD_GetHidGuid's class, and result,
// last error and what is written for the others, with each kind of handle,
// a null handle and null pointers.
//
//   cl /MT hid2946.c hid.lib setupapi.lib
#include <windows.h>
#include <hidsdi.h>
#include <hidpi.h>
#include <setupapi.h>
#include <stdio.h>
#include <string.h>

#define SENT 0x1234
#define NOWHERE ((void *)0x77)

static void dump(const char *what, const unsigned char *p, int n)
{
    int i, same = 1;
    for (i = 0; i < n; i++) if (p[i] != 0xCC) same = 0;
    if (same) { printf(" %s unwritten", what); return; }
    printf(" %s", what);
    for (i = 0; i < n; i++) printf("%c%02x", i ? '.' : ' ', p[i]);
}

#define GUARD(call) __try { call; } __except (1) { printf(" raised %08lx", GetExceptionCode()); }

static void attributes(HANDLE h, int null_out)
{
    unsigned char a[24];
    BOOLEAN r = 9;
    DWORD e;
    memset(a, 0xCC, sizeof a);
    printf("  attributes%s:", null_out ? " null" : "");
    SetLastError(SENT);
    GUARD((r = HidD_GetAttributes(h, null_out ? NULL : (PHIDD_ATTRIBUTES)a), e = GetLastError(), printf(" r %d error %lu", r, e)));
    if (!null_out) dump("out", a, 16);
    printf("\n");
}
static void preparsed(HANDLE h, int null_out)
{
    void *p = NOWHERE;
    BOOLEAN r;
    DWORD e;
    printf("  preparsed%s:", null_out ? " null" : "");
    SetLastError(SENT);
    GUARD((r = HidD_GetPreparsedData(h, null_out ? NULL : (PHIDP_PREPARSED_DATA *)&p), e = GetLastError(), printf(" r %d error %lu", r, e)));
    if (!null_out) printf(" out %s", p == NOWHERE ? "unwritten" : p ? "some" : "null");
    printf("\n");
}
static void report(HANDLE h, const char *what, void *buf, ULONG len)
{
    BOOLEAN r;
    DWORD e;
    printf("  report %s:", what);
    SetLastError(SENT);
    GUARD((r = HidD_SetOutputReport(h, buf, len), e = GetLastError(), printf(" r %d error %lu", r, e)));
    printf("\n");
}
static void handle(const char *what, HANDLE h)
{
    unsigned char data[64] = {0};
    printf("handle %s\n", what);
    attributes(h, 0);
    attributes(h, 1);
    preparsed(h, 0);
    preparsed(h, 1);
    report(h, "8", data, 8);
    report(h, "0", data, 0);
    report(h, "null 0", NULL, 0);
    report(h, "null 8", NULL, 8);
}

static void freed(const char *what, void *p)
{
    BOOLEAN r;
    DWORD e;
    printf("free %s:", what);
    SetLastError(SENT);
    GUARD((r = HidD_FreePreparsedData((PHIDP_PREPARSED_DATA)p), e = GetLastError(), printf(" r %d error %lu", r, e)));
    printf("\n");
}
static void caps(const char *what, void *p, int null_out)
{
    unsigned char c[sizeof(HIDP_CAPS) + 8];
    NTSTATUS s;
    DWORD e;
    memset(c, 0xCC, sizeof c);
    printf("caps %s%s:", what, null_out ? " null out" : "");
    SetLastError(SENT);
    GUARD((s = HidP_GetCaps((PHIDP_PREPARSED_DATA)p, null_out ? NULL : (PHIDP_CAPS)c), e = GetLastError(), printf(" status %08lx error %lu", s, e)));
    if (!null_out) dump("out", c, sizeof c);
    printf("\n");
}

int main(void)
{
    GUID g;
    DWORD e, n;
    HANDLE h, h2;
    static unsigned char zeros[4096], noise[4096];
    HDEVINFO set;

    setvbuf(stdout, NULL, _IONBF, 0);
    memset(noise, 0x5A, sizeof noise);
    printf("sizes attributes %u caps %u\n", (unsigned)sizeof(HIDD_ATTRIBUTES), (unsigned)sizeof(HIDP_CAPS));

    memset(&g, 0xCC, sizeof g);
    SetLastError(SENT);
    HidD_GetHidGuid(&g);
    e = GetLastError();
    printf("guid %08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x error %lu\n", g.Data1, g.Data2, g.Data3,
           g.Data4[0], g.Data4[1], g.Data4[2], g.Data4[3], g.Data4[4], g.Data4[5], g.Data4[6], g.Data4[7], e);
    printf("guid null:");
    SetLastError(SENT);
    GUARD((HidD_GetHidGuid(NULL), e = GetLastError(), printf(" returned error %lu", e)));
    printf("\n");

    handle("null", NULL);
    handle("invalid", INVALID_HANDLE_VALUE);
    handle("nonsense", (HANDLE)(ULONG_PTR)0x12345678);
    h = CreateEventW(NULL, TRUE, FALSE, NULL);
    CloseHandle(h);
    handle("closed", h);
    h = CreateEventW(NULL, TRUE, FALSE, NULL);
    handle("event", h);
    CloseHandle(h);
    h = CreateMutexW(NULL, FALSE, NULL);
    handle("mutex", h);
    CloseHandle(h);
    h = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, 4096, NULL);
    handle("mapping", h);
    CloseHandle(h);
    handle("thread", GetCurrentThread());
    h = CreateFileW(L"hid2946.tmp", GENERIC_READ | GENERIC_WRITE, 3, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, "abc", 3, &n, NULL);
    handle("file read write", h);
    CloseHandle(h);
    h = CreateFileW(L"hid2946.tmp", GENERIC_READ, 3, NULL, OPEN_EXISTING, 0, NULL);
    handle("file read", h);
    CloseHandle(h);
    h = CreateFileW(L"hid2946.tmp", GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    handle("file write", h);
    CloseHandle(h);
    h = CreateFileW(L"hid2946.tmp", 0, 3, NULL, OPEN_EXISTING, 0, NULL);
    handle("file no access", h);
    CloseHandle(h);
    h = CreateFileW(L"hid2946.tmp", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, NULL);
    handle("file overlapped", h);
    CloseHandle(h);
    h = CreateFileW(L".", GENERIC_READ, 3, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    handle("directory", h);
    CloseHandle(h);
    h = CreateFileW(L"NUL", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    handle("nul", h);
    CloseHandle(h);
    CreatePipe(&h, &h2, NULL, 0);
    handle("pipe read", h);
    handle("pipe write", h2);
    CloseHandle(h);
    CloseHandle(h2);

    freed("null", NULL);
    freed("nowhere", NOWHERE);
    freed("zeros", zeros);
    freed("noise", noise);
    h = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, 64);
    freed("heap zeros", h);
    printf("  still the heap's %d\n", HeapValidate(GetProcessHeap(), 0, h) && HeapSize(GetProcessHeap(), 0, h) == 64);
    freed("local", &g);

    caps("null", NULL, 0);
    caps("null", NULL, 1);
    caps("nowhere", NOWHERE, 0);
    caps("zeros", zeros, 0);
    caps("zeros", zeros, 1);
    caps("noise", noise, 0);

    HidD_GetHidGuid(&g);
    SetLastError(SENT);
    set = SetupDiGetClassDevsW(&g, NULL, NULL, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
    e = GetLastError();
    printf("class devices valid %d error %lu\n", set != INVALID_HANDLE_VALUE, e);
    if (set != INVALID_HANDLE_VALUE) {
        SP_DEVICE_INTERFACE_DATA d;
        DWORD i = 0;
        d.cbSize = sizeof d;
        while (i < 64 && SetupDiEnumDeviceInterfaces(set, NULL, &g, i, &d)) i++;
        e = GetLastError();
        printf("interfaces %lu error %lu\n", i, e);
        SetupDiDestroyDeviceInfoList(set);
    }
    printf("done\n");
    return 0;
}
