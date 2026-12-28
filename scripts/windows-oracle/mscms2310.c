/* What mscms.dll answers a program that looks for its display's colour
 * profile (#2310): WcsGetUsePerUserProfiles, WcsGetDefaultColorProfileSize,
 * WcsGetDefaultColorProfile, GetStandardColorSpaceProfile and
 * GetColorDirectory, for the display and its monitor as EnumDisplayDevices
 * names them, for names there are not, for NULL and for buffers too short.
 *
 * cl /nologo /W3 /MT mscms2310.c mscms.lib user32.lib
 *
 * Every line: WHAT CASE: result error=N and what was written (an out value
 * starts as 0xCCCCCCCC, a buffer as 0xCC bytes). */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <icm.h>
#include <stdio.h>

static const WCHAR *tail(const WCHAR *path)
{
    const WCHAR *last = wcsrchr(path, L'\\');
    return last ? last + 1 : path;
}

static void per_user(const char *what, const WCHAR *device, DWORD class, BOOL out)
{
    BOOL value = 0xCCCCCCCC, ok;
    SetLastError(0xdead);
    __try {
        ok = WcsGetUsePerUserProfiles(device, class, out ? &value : NULL);
        printf("peruser %s: %d error=%lu value=0x%x\n", what, ok, GetLastError(), value);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("peruser %s: exception 0x%lx\n", what, GetExceptionCode());
    }
}

static void size_of(const char *what, WCS_PROFILE_MANAGEMENT_SCOPE scope, const WCHAR *device, COLORPROFILETYPE type, COLORPROFILESUBTYPE sub, DWORD id, BOOL out)
{
    DWORD value = 0xCCCCCCCC;
    BOOL ok;
    SetLastError(0xdead);
    __try {
        ok = WcsGetDefaultColorProfileSize(scope, device, type, sub, id, out ? &value : NULL);
        printf("size %s: %d error=%lu value=0x%lx\n", what, ok, GetLastError(), value);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("size %s: exception 0x%lx\n", what, GetExceptionCode());
    }
}

static void name_of(const char *what, WCS_PROFILE_MANAGEMENT_SCOPE scope, const WCHAR *device, COLORPROFILETYPE type, COLORPROFILESUBTYPE sub, DWORD bytes, BOOL out)
{
    WCHAR name[300];
    BOOL ok;
    DWORD error;
    memset(name, 0xCC, sizeof name);
    SetLastError(0xdead);
    __try {
        ok = WcsGetDefaultColorProfile(scope, device, type, sub, 0, bytes, out ? name : NULL);
        error = GetLastError();
        name[299] = 0;
        if (name[0] == 0xCCCC)
            printf("name %s: %d error=%lu untouched\n", what, ok, error);
        else
            printf("name %s: %d error=%lu \"%ls\"\n", what, ok, error, tail(name));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("name %s: exception 0x%lx\n", what, GetExceptionCode());
    }
}

/* `bytes` -1: no size pointer. `extra` is added to the size the first call
 * asked for when `bytes` is -2. */
static void standard_w(const char *what, const WCHAR *machine, DWORD space, BOOL buffer, int bytes, int extra)
{
    WCHAR name[400];
    DWORD size = (DWORD)bytes, error;
    BOOL ok;
    memset(name, 0xCC, sizeof name);
    if (bytes == -2) {
        size = 0;
        GetStandardColorSpaceProfileW(NULL, LCS_sRGB, NULL, &size);
        size += extra;
    }
    SetLastError(0xdead);
    __try {
        ok = GetStandardColorSpaceProfileW(machine, space, buffer ? name : NULL, bytes == -1 ? NULL : &size);
        error = GetLastError();
        name[399] = 0;
        printf("standardW %s: %d error=%lu size=%lu", what, ok, error, size);
        if (name[0] == 0xCCCC)
            printf(" untouched\n");
        else
            printf(" length=%u path=%d \"%ls\"\n", (unsigned)wcslen(name), wcschr(name, L'\\') != NULL, tail(name));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("standardW %s: exception 0x%lx\n", what, GetExceptionCode());
    }
}

static void standard_a(const char *what, const char *machine, DWORD space, BOOL buffer, DWORD size)
{
    char name[400];
    DWORD error;
    BOOL ok;
    memset(name, 0xCC, sizeof name);
    SetLastError(0xdead);
    ok = GetStandardColorSpaceProfileA(machine, space, buffer ? name : NULL, &size);
    error = GetLastError();
    name[399] = 0;
    printf("standardA %s: %d error=%lu size=%lu", what, ok, error, size);
    if ((unsigned char)name[0] == 0xCC)
        printf(" untouched\n");
    else
        printf(" length=%u \"%s\"\n", (unsigned)strlen(name), strrchr(name, '\\') ? strrchr(name, '\\') + 1 : name);
}

static void directory(const char *what, const WCHAR *machine, BOOL buffer, DWORD size, BOOL out)
{
    WCHAR name[400];
    char ansi[400];
    DWORD error, given = size;
    BOOL ok;
    memset(name, 0xCC, sizeof name);
    memset(ansi, 0xCC, sizeof ansi);
    SetLastError(0xdead);
    __try {
        ok = GetColorDirectoryW(machine, buffer ? name : NULL, out ? &size : NULL);
        error = GetLastError();
        name[399] = 0;
        printf("directoryW %s: %d error=%lu size=%lu ", what, ok, error, size);
        if (name[0] == 0xCCCC) printf("untouched\n"); else printf("\"%ls\"\n", name);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("directoryW %s: exception 0x%lx\n", what, GetExceptionCode());
    }
    if (machine || !out)
        return;
    SetLastError(0xdead);
    ok = GetColorDirectoryA(NULL, buffer ? ansi : NULL, &given);
    error = GetLastError();
    ansi[399] = 0;
    printf("directoryA %s: %d error=%lu size=%lu ", what, ok, error, given);
    if ((unsigned char)ansi[0] == 0xCC) printf("untouched\n"); else printf("\"%s\"\n", ansi);
}

int main(void)
{
    DISPLAY_DEVICEW adapter = { sizeof adapter }, monitor = { sizeof monitor };
    const WCHAR *none = L"\\\\.\\NODISPLAY7";
    static const struct { const char *name; WCS_PROFILE_MANAGEMENT_SCOPE scope; } scopes[] = {
        { "system", WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE }, { "user", WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER }, { "scope7", (WCS_PROFILE_MANAGEMENT_SCOPE)7 },
    };
    static const DWORD spaces[] = { LCS_sRGB, LCS_WINDOWS_COLOR_SPACE, LCS_CALIBRATED_RGB, 1, 2, 0x12345678 };
    char what[100];
    int i, j;

    setvbuf(stdout, NULL, _IONBF, 0);
    printf("adapter %d", EnumDisplayDevicesW(NULL, 0, &adapter, 0));
    printf(" name=\"%ls\" key=%d\n", adapter.DeviceName, adapter.DeviceKey[0] != 0);
    printf("monitor %d", EnumDisplayDevicesW(adapter.DeviceName, 0, &monitor, 0));
    printf(" key=%d\n", monitor.DeviceKey[0] != 0);

    per_user("monitor-key", monitor.DeviceKey, CLASS_MONITOR, TRUE);
    per_user("adapter-key", adapter.DeviceKey, CLASS_MONITOR, TRUE);
    per_user("display-name", adapter.DeviceName, CLASS_MONITOR, TRUE);
    per_user("no-such", none, CLASS_MONITOR, TRUE);
    per_user("empty", L"", CLASS_MONITOR, TRUE);
    per_user("null", NULL, CLASS_MONITOR, TRUE);
    per_user("printer", none, CLASS_PRINTER, TRUE);
    per_user("scanner", none, CLASS_SCANNER, TRUE);
    per_user("class0", monitor.DeviceKey, 0, TRUE);
    per_user("no-out", monitor.DeviceKey, CLASS_MONITOR, FALSE);

    for (i = 0; i < 3; i++) {
        const struct { const char *name; const WCHAR *device; } devices[] = {
            { "monitor-key", monitor.DeviceKey }, { "display-name", adapter.DeviceName }, { "no-such", none }, { "null", NULL },
        };
        for (j = 0; j < 4; j++) {
            sprintf(what, "%s %s icc-none", scopes[i].name, devices[j].name);
            size_of(what, scopes[i].scope, devices[j].device, CPT_ICC, CPST_NONE, 0, TRUE);
            name_of(what, scopes[i].scope, devices[j].device, CPT_ICC, CPST_NONE, 600, TRUE);
        }
        sprintf(what, "%s null icc-rgb", scopes[i].name);
        size_of(what, scopes[i].scope, NULL, CPT_ICC, CPST_RGB_WORKING_SPACE, 0, TRUE);
        name_of(what, scopes[i].scope, NULL, CPT_ICC, CPST_RGB_WORKING_SPACE, 600, TRUE);
        sprintf(what, "%s null icc-custom", scopes[i].name);
        size_of(what, scopes[i].scope, NULL, CPT_ICC, CPST_CUSTOM_WORKING_SPACE, 0, TRUE);
        sprintf(what, "%s monitor-key icc-perceptual", scopes[i].name);
        size_of(what, scopes[i].scope, monitor.DeviceKey, CPT_ICC, CPST_PERCEPTUAL, 0, TRUE);
        sprintf(what, "%s monitor-key type9", scopes[i].name);
        size_of(what, scopes[i].scope, monitor.DeviceKey, (COLORPROFILETYPE)9, CPST_NONE, 0, TRUE);
        sprintf(what, "%s monitor-key no-out", scopes[i].name);
        size_of(what, scopes[i].scope, monitor.DeviceKey, CPT_ICC, CPST_NONE, 0, FALSE);
        name_of(what, scopes[i].scope, monitor.DeviceKey, CPT_ICC, CPST_NONE, 600, FALSE);
        sprintf(what, "%s monitor-key two-bytes", scopes[i].name);
        name_of(what, scopes[i].scope, monitor.DeviceKey, CPT_ICC, CPST_NONE, 2, TRUE);
    }

    for (i = 0; i < 6; i++) {
        sprintf(what, "0x%lx ask", spaces[i]);
        standard_w(what, NULL, spaces[i], FALSE, 0, 0);
        standard_a(what, NULL, spaces[i], FALSE, 0);
        sprintf(what, "0x%lx get", spaces[i]);
        standard_w(what, NULL, spaces[i], TRUE, 780, 0);
        standard_a(what, NULL, spaces[i], TRUE, 390);
    }
    standard_w("srgb ask-with-size", NULL, LCS_sRGB, FALSE, 780, 0);
    standard_w("srgb exact", NULL, LCS_sRGB, TRUE, -2, 0);
    standard_w("srgb exact-minus-1", NULL, LCS_sRGB, TRUE, -2, -1);
    standard_w("srgb exact-minus-2", NULL, LCS_sRGB, TRUE, -2, -2);
    standard_w("srgb zero", NULL, LCS_sRGB, TRUE, 0, 0);
    standard_w("srgb no-size", NULL, LCS_sRGB, TRUE, -1, 0);
    standard_w("srgb machine", L"\\\\nomachine", LCS_sRGB, TRUE, 780, 0);

    directory("ask", NULL, FALSE, 0, TRUE);
    directory("get", NULL, TRUE, 390, TRUE);
    directory("short", NULL, TRUE, 10, TRUE);
    directory("no-size", NULL, TRUE, 0, FALSE);
    directory("machine", L"\\\\nomachine", TRUE, 390, TRUE);
    return 0;
}
