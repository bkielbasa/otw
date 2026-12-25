/* What the version resource of the system's own DLLs says, measured for
 * #2046 (Chromium's base::win::OSInfo reads kernel32.dll's, falling back
 * to kernelbase.dll's, and CHECKs that one is there).
 *
 * For each name: `NAME size=N err=E` (GetFileVersionInfoSizeW, the last
 * error 0 before), `NAME get=R err=E`, then VerQueryValueW of "\" as
 * `NAME fixed sig=0x.. struc=0x.. file=A.B.C.D product=A.B.C.D mask=0x..
 * flags=0x.. os=0x.. type=N subtype=N date=0x..:0x..`, the translations,
 * and which of the usual string names each translation has (only whether
 * they are there, `has=` with the names found). Last, RtlGetVersion's
 * version and the UBR the registry gives, to compare with.
 *
 * cl /nologo /W3 /MT ver2046.c version.lib advapi32.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#pragma comment(lib, "version.lib")
#pragma comment(lib, "advapi32.lib")

typedef LONG (WINAPI *rtl_get_version)(OSVERSIONINFOW *);

static const wchar_t *strings[] = {L"CompanyName", L"FileDescription", L"FileVersion", L"InternalName", L"LegalCopyright",
                                   L"OriginalFilename", L"ProductName", L"ProductVersion"};

static void one(const char *label, const wchar_t *name) {
    DWORD handle = 0;
    SetLastError(0);
    DWORD size = GetFileVersionInfoSizeW(name, &handle);
    printf("%s size=%s err=%lu handle=%lu\n", label, size ? "nonzero" : "0", GetLastError(), handle);
    if (!size)
        return;
    BYTE *data = (BYTE *)malloc(size);
    SetLastError(0);
    BOOL got = GetFileVersionInfoW(name, 0, size, data);
    printf("%s get=%d err=%lu\n", label, got, GetLastError());
    VS_FIXEDFILEINFO *fixed = NULL;
    UINT length = 0;
    if (VerQueryValueW(data, L"\\", (void **)&fixed, &length) && fixed) {
        printf("%s fixed length=%u sig=0x%lx struc=0x%lx file=%lu.%lu.%lu.%lu product=%lu.%lu.%lu.%lu mask=0x%lx flags=0x%lx os=0x%lx type=%lu subtype=%lu date=0x%lx:0x%lx\n",
               label, length, fixed->dwSignature, fixed->dwStrucVersion, HIWORD(fixed->dwFileVersionMS), LOWORD(fixed->dwFileVersionMS),
               HIWORD(fixed->dwFileVersionLS), LOWORD(fixed->dwFileVersionLS), HIWORD(fixed->dwProductVersionMS),
               LOWORD(fixed->dwProductVersionMS), HIWORD(fixed->dwProductVersionLS), LOWORD(fixed->dwProductVersionLS),
               fixed->dwFileFlagsMask, fixed->dwFileFlags, fixed->dwFileOS, fixed->dwFileType, fixed->dwFileSubtype,
               fixed->dwFileDateMS, fixed->dwFileDateLS);
    } else {
        printf("%s fixed none err=%lu\n", label, GetLastError());
    }
    WORD *translations = NULL;
    if (VerQueryValueW(data, L"\\VarFileInfo\\Translation", (void **)&translations, &length) && translations) {
        for (UINT i = 0; i < length / 4; i++) {
            printf("%s translation %04x%04x has=", label, translations[2 * i], translations[2 * i + 1]);
            for (int s = 0; s < 8; s++) {
                wchar_t path[128];
                swprintf(path, 128, L"\\StringFileInfo\\%04x%04x\\%s", translations[2 * i], translations[2 * i + 1], strings[s]);
                void *value = NULL;
                UINT chars = 0;
                if (VerQueryValueW(data, path, &value, &chars))
                    printf("%ls,", strings[s]);
            }
            printf("\n");
        }
    } else {
        printf("%s translation none\n", label);
    }
    free(data);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    one("kernel32", L"kernel32.dll");
    one("kernelbase", L"kernelbase.dll");
    one("ntdll", L"ntdll.dll");
    one("user32", L"user32.dll");
    one("kernel32-path", L"C:\\Windows\\System32\\kernel32.dll");
    one("missing", L"nosuch2046.dll");
    OSVERSIONINFOW os = {sizeof(os)};
    ((rtl_get_version)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlGetVersion"))(&os);
    DWORD ubr = 0, ubr_size = sizeof(ubr);
    RegGetValueW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", L"UBR", RRF_RT_REG_DWORD, NULL, &ubr, &ubr_size);
    printf("os %lu.%lu.%lu ubr=%lu\n", os.dwMajorVersion, os.dwMinorVersion, os.dwBuildNumber, ubr);
    return 0;
}
