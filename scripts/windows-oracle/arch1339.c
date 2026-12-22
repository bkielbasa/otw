/* What a program is told about the machine (#1339): built for x86, x64 and
 * ARM64 and run on Windows on ARM (and on x64 Windows for comparison), so
 * an x86 or x64 program under Windows' own emulation is measured beside a
 * native one. Prints KEY=VALUE lines, one fact per line.
 *
 *   cl /nologo /W3 arch1339.c advapi32.lib
 *   arch1339.exe            (prints everything)
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#if defined(_M_IX86) || defined(_M_X64)
#include <intrin.h>
#endif

#ifndef IMAGE_FILE_MACHINE_ARM64
#define IMAGE_FILE_MACHINE_ARM64 0xAA64
#endif

typedef BOOL(WINAPI *IsWow64Process2_t)(HANDLE, USHORT *, USHORT *);
typedef HRESULT(WINAPI *GetMachineTypeAttributes_t)(USHORT, int *);
typedef HRESULT(WINAPI *IsWow64GuestMachineSupported_t)(USHORT, BOOL *);
typedef UINT(WINAPI *GetSystemWow64Directory2W_t)(LPWSTR, UINT, WORD);
typedef LONG(NTAPI *NtQSI_t)(ULONG, PVOID, ULONG, PULONG);

static FARPROC find(const char *name)
{
    FARPROC p = GetProcAddress(GetModuleHandleA("kernel32.dll"), name);
    if (!p) {
        HMODULE kb = GetModuleHandleA("kernelbase.dll");
        if (kb)
            p = GetProcAddress(kb, name);
    }
    return p;
}

static void print_si(const char *tag, SYSTEM_INFO *si)
{
    printf("%s.wProcessorArchitecture=%u\n", tag, si->wProcessorArchitecture);
    printf("%s.dwPageSize=%lu\n", tag, si->dwPageSize);
    printf("%s.lpMinimumApplicationAddress=%p\n", tag, si->lpMinimumApplicationAddress);
    printf("%s.lpMaximumApplicationAddress=%p\n", tag, si->lpMaximumApplicationAddress);
    printf("%s.dwActiveProcessorMaskNonzero=%d\n", tag, si->dwActiveProcessorMask != 0);
    printf("%s.dwNumberOfProcessorsNonzero=%d\n", tag, si->dwNumberOfProcessors != 0);
    printf("%s.dwProcessorType=%lu\n", tag, si->dwProcessorType);
    printf("%s.dwAllocationGranularity=%lu\n", tag, si->dwAllocationGranularity);
    printf("%s.wProcessorLevel=%u\n", tag, si->wProcessorLevel);
    printf("%s.wProcessorRevision=0x%04x\n", tag, si->wProcessorRevision);
}

static void print_env(const char *name)
{
    char buf[1024];
    DWORD n = GetEnvironmentVariableA(name, buf, sizeof buf);
    if (n == 0)
        printf("env.%s=<unset err=%lu>\n", name, GetLastError());
    else
        printf("env.%s=%s\n", name, buf);
}

static void print_machine_of(const char *tag, const char *path)
{
    HANDLE f = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    unsigned char hdr[4096];
    DWORD got = 0;
    if (f == INVALID_HANDLE_VALUE) {
        printf("%s=<open err=%lu>\n", tag, GetLastError());
        return;
    }
    ReadFile(f, hdr, sizeof hdr, &got, NULL);
    CloseHandle(f);
    if (got > 0x40) {
        DWORD pe = *(DWORD *)(hdr + 0x3C);
        if (pe + 6 <= got)
            printf("%s=0x%04x\n", tag, *(WORD *)(hdr + pe + 4));
        else
            printf("%s=<short>\n", tag);
    } else {
        printf("%s=<short>\n", tag);
    }
}

/* Runs CMDLINE with stdout to a pipe; prints its output, its exit code and
 * what IsWow64Process2 says of the child. */
static void child(const char *tag, const char *cmdline)
{
    SECURITY_ATTRIBUTES sa = {sizeof sa, NULL, TRUE};
    HANDLE rd, wr;
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    char cl[512], out[4096];
    DWORD got = 0, total = 0, code = 0;
    IsWow64Process2_t iw2 = (IsWow64Process2_t)find("IsWow64Process2");
    CreatePipe(&rd, &wr, &sa, 0);
    SetHandleInformation(rd, HANDLE_FLAG_INHERIT, 0);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = wr;
    si.hStdError = wr;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    strcpy(cl, cmdline);
    if (!CreateProcessA(NULL, cl, NULL, NULL, TRUE, CREATE_SUSPENDED, NULL, NULL, &si, &pi)) {
        printf("%s=<CreateProcess err=%lu>\n", tag, GetLastError());
        CloseHandle(rd);
        CloseHandle(wr);
        return;
    }
    if (iw2) {
        USHORT pm = 0xFFFF, nm = 0xFFFF;
        BOOL ok = iw2(pi.hProcess, &pm, &nm);
        printf("%s.IsWow64Process2=%d process=0x%04x native=0x%04x\n", tag, ok, pm, nm);
    }
    {
        char img[MAX_PATH];
        DWORD n = sizeof img;
        if (QueryFullProcessImageNameA(pi.hProcess, 0, img, &n))
            printf("%s.image=%s\n", tag, img);
    }
    ResumeThread(pi.hThread);
    CloseHandle(wr);
    while (total < sizeof out - 1 && ReadFile(rd, out + total, sizeof out - 1 - total, &got, NULL) && got)
        total += got;
    out[total] = 0;
    WaitForSingleObject(pi.hProcess, 20000);
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    CloseHandle(rd);
    {
        char *p = out, *nl;
        while (*p) {
            nl = strpbrk(p, "\r\n");
            if (nl)
                *nl = 0;
            if (*p)
                printf("%s.out=%s\n", tag, p);
            if (!nl)
                break;
            p = nl + 1;
        }
    }
    printf("%s.exit=%lu\n", tag, code);
}

static void registry(const char *tag, REGSAM extra)
{
    HKEY k;
    LONG r = RegOpenKeyExA(HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", 0,
                           KEY_READ | extra, &k);
    DWORD i;
    if (r) {
        printf("%s=<open err=%ld>\n", tag, r);
        return;
    }
    for (i = 0;; i++) {
        char name[256];
        BYTE data[1024];
        DWORD nl = sizeof name, dl = sizeof data, type = 0;
        r = RegEnumValueA(k, i, name, &nl, NULL, &type, data, &dl);
        if (r)
            break;
        if (type == REG_SZ || type == REG_EXPAND_SZ)
            printf("%s.%s=REG_SZ:%s\n", tag, name, (char *)data);
        else if (type == REG_DWORD)
            printf("%s.%s=REG_DWORD:0x%08lx\n", tag, name, *(DWORD *)data);
        else if (type == REG_QWORD)
            printf("%s.%s=REG_QWORD:0x%016llx\n", tag, name, *(unsigned long long *)data);
        else {
            DWORD j;
            printf("%s.%s=type%lu:", tag, name, type);
            for (j = 0; j < dl && j < 96; j++)
                printf("%02x", data[j]);
            printf("\n");
        }
    }
    RegCloseKey(k);
}

int main(void)
{
    SYSTEM_INFO si;
    BOOL wow = FALSE;
    DWORD i;
    char path[MAX_PATH];
    char sys[MAX_PATH];

    setvbuf(stdout, NULL, _IONBF, 0);
#if defined(_M_IX86)
    printf("build=x86\n");
#elif defined(_M_X64)
    printf("build=x64\n");
#elif defined(_M_ARM64)
    printf("build=arm64\n");
#endif
    {
        OSVERSIONINFOA v = {sizeof v};
#pragma warning(suppress : 4996)
        GetVersionExA(&v);
        printf("version=%lu.%lu.%lu\n", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber);
    }

    GetSystemInfo(&si);
    print_si("GetSystemInfo", &si);
    GetNativeSystemInfo(&si);
    print_si("GetNativeSystemInfo", &si);

    printf("IsWow64Process=%d", IsWow64Process(GetCurrentProcess(), &wow));
    printf(" wow64=%d\n", wow);
    {
        IsWow64Process2_t f = (IsWow64Process2_t)find("IsWow64Process2");
        if (f) {
            USHORT pm = 0xFFFF, nm = 0xFFFF;
            BOOL ok = f(GetCurrentProcess(), &pm, &nm);
            printf("IsWow64Process2=%d process=0x%04x native=0x%04x\n", ok, pm, nm);
            pm = 0xFFFF;
            ok = f(GetCurrentProcess(), &pm, NULL);
            printf("IsWow64Process2.nullNative=%d process=0x%04x\n", ok, pm);
        } else {
            printf("IsWow64Process2=<absent>\n");
        }
    }
    {
        static const USHORT ms[] = {0x014C, 0x01C4, 0x8664, 0xAA64, 0xA641};
        GetMachineTypeAttributes_t g = (GetMachineTypeAttributes_t)find("GetMachineTypeAttributes");
        IsWow64GuestMachineSupported_t w = (IsWow64GuestMachineSupported_t)find("IsWow64GuestMachineSupported");
        for (i = 0; i < sizeof ms / sizeof ms[0]; i++) {
            if (g) {
                int a = -1;
                HRESULT hr = g(ms[i], &a);
                printf("GetMachineTypeAttributes(0x%04x)=0x%08lx attrs=0x%x\n", ms[i], hr, a);
            } else {
                printf("GetMachineTypeAttributes(0x%04x)=<absent>\n", ms[i]);
            }
            if (w) {
                BOOL s = -1;
                HRESULT hr = w(ms[i], &s);
                printf("IsWow64GuestMachineSupported(0x%04x)=0x%08lx supported=%d\n", ms[i], hr, s);
            } else {
                printf("IsWow64GuestMachineSupported(0x%04x)=<absent>\n", ms[i]);
            }
        }
    }

    for (i = 0; i < 96; i++)
        printf("IsProcessorFeaturePresent(%lu)=%d\n", i, IsProcessorFeaturePresent(i));

    {
        /* KUSER_SHARED_DATA as the process maps it. */
        const volatile unsigned char *k = (const volatile unsigned char *)0x7FFE0000;
        printf("KUSER.NativeProcessorArchitecture=%u\n", *(const volatile USHORT *)(k + 0x26A));
        printf("KUSER.NtMajorVersion=%lu\n", *(const volatile ULONG *)(k + 0x26C));
        printf("KUSER.ProcessorFeatures=");
        for (i = 0; i < 64; i++)
            printf("%u", k[0x274 + i]);
        printf("\n");
    }

    {
        static const char *names[] = {
            "PROCESSOR_ARCHITECTURE", "PROCESSOR_ARCHITEW6432", "PROCESSOR_IDENTIFIER",
            "PROCESSOR_LEVEL",        "PROCESSOR_REVISION",
            "ProgramFiles",           "ProgramFiles(x86)",      "ProgramFiles(Arm)",
            "ProgramW6432",           "CommonProgramFiles",     "CommonProgramFiles(x86)",
            "CommonProgramFiles(Arm)", "CommonProgramW6432",    "ComSpec",
            "windir",                 "SystemRoot"};
        for (i = 0; i < sizeof names / sizeof names[0]; i++)
            print_env(names[i]);
        printf("env.NUMBER_OF_PROCESSORS_set=%d\n", GetEnvironmentVariableA("NUMBER_OF_PROCESSORS", path, sizeof path) != 0);
    }

    GetSystemDirectoryA(sys, sizeof sys);
    printf("GetSystemDirectory=%s\n", sys);
    GetWindowsDirectoryA(path, sizeof path);
    printf("GetWindowsDirectory=%s\n", path);
    {
        WCHAR w[MAX_PATH];
        UINT n = GetSystemWow64DirectoryW(w, MAX_PATH);
        if (n)
            printf("GetSystemWow64Directory=%ls\n", w);
        else
            printf("GetSystemWow64Directory=<0 err=%lu>\n", GetLastError());
    }
    {
        static const WORD ms[] = {0x014C, 0x01C4, 0x8664, 0xAA64};
        GetSystemWow64Directory2W_t f = (GetSystemWow64Directory2W_t)find("GetSystemWow64Directory2W");
        for (i = 0; i < sizeof ms / sizeof ms[0]; i++) {
            WCHAR w[MAX_PATH];
            UINT n;
            if (!f) {
                printf("GetSystemWow64Directory2(0x%04x)=<absent>\n", ms[i]);
                continue;
            }
            n = f(w, MAX_PATH, ms[i]);
            if (n)
                printf("GetSystemWow64Directory2(0x%04x)=%ls\n", ms[i], w);
            else
                printf("GetSystemWow64Directory2(0x%04x)=<0 err=%lu>\n", ms[i], GetLastError());
        }
    }

    {
        HMODULE nt = GetModuleHandleA("ntdll.dll");
        NtQSI_t q = (NtQSI_t)GetProcAddress(nt, "NtQuerySystemInformation");
        NtQSI_t rn = (NtQSI_t)GetProcAddress(nt, "RtlGetNativeSystemInformation");
        struct {
            USHORT arch, level, rev, maxp;
            ULONG features;
        } p;
        ULONG len = 0;
        LONG st;
        if (q) {
            memset(&p, 0xCC, sizeof p);
            st = q(1, &p, sizeof p, &len);
            printf("NtQuerySystemInformation(1)=0x%08lx len=%lu arch=%u level=%u rev=0x%04x features=0x%08lx\n",
                   st, len, p.arch, p.level, p.rev, p.features);
        }
        if (rn) {
            memset(&p, 0xCC, sizeof p);
            st = rn(1, &p, sizeof p, &len);
            printf("RtlGetNativeSystemInformation(1)=0x%08lx len=%lu arch=%u level=%u rev=0x%04x features=0x%08lx\n",
                   st, len, p.arch, p.level, p.rev, p.features);
        } else {
            printf("RtlGetNativeSystemInformation=<absent>\n");
        }
    }

    registry("reg", 0);
    registry("reg64", KEY_WOW64_64KEY);

#if defined(_M_IX86) || defined(_M_X64)
    {
        static const unsigned leaves[] = {0, 1, 7, 0x80000000, 0x80000001, 0x80000002, 0x80000003, 0x80000004};
        int r[4];
        char vendor[13];
        char brand[49];
        for (i = 0; i < sizeof leaves / sizeof leaves[0]; i++) {
            __cpuidex(r, leaves[i], 0);
            printf("cpuid(0x%08x)=%08x %08x %08x %08x\n", leaves[i], r[0], r[1], r[2], r[3]);
        }
        __cpuid(r, 0);
        memcpy(vendor, &r[1], 4);
        memcpy(vendor + 4, &r[3], 4);
        memcpy(vendor + 8, &r[2], 4);
        vendor[12] = 0;
        printf("cpuid.vendor=%s\n", vendor);
        for (i = 0; i < 3; i++) {
            __cpuid(r, 0x80000002 + i);
            memcpy(brand + 16 * i, r, 16);
        }
        brand[48] = 0;
        printf("cpuid.brand=%s\n", brand);
    }
#endif

    sprintf(path, "%s\\cmd.exe", sys);
    print_machine_of("machine.GetSystemDirectory\\cmd.exe", path);
    print_machine_of("machine.C:\\Windows\\System32\\cmd.exe", "C:\\Windows\\System32\\cmd.exe");
    print_machine_of("machine.C:\\Windows\\SysWOW64\\cmd.exe", "C:\\Windows\\SysWOW64\\cmd.exe");
    print_machine_of("machine.C:\\Windows\\Sysnative\\cmd.exe", "C:\\Windows\\Sysnative\\cmd.exe");
    print_machine_of("machine.C:\\Windows\\SysArm32\\cmd.exe", "C:\\Windows\\SysArm32\\cmd.exe");
    print_machine_of("machine.C:\\Windows\\SyChpe32\\kernel32.dll", "C:\\Windows\\SyChpe32\\kernel32.dll");

    child("child.cmd", "cmd.exe /c echo %PROCESSOR_ARCHITECTURE% %PROCESSOR_ARCHITEW6432% %PROCESSOR_IDENTIFIER%");
    child("child.cmdx86", "cmd.exe /c if %PROCESSOR_ARCHITECTURE%==x86 exit 32");
    child("child.sysnative", "C:\\Windows\\Sysnative\\cmd.exe /c echo %PROCESSOR_ARCHITECTURE% %PROCESSOR_ARCHITEW6432%");
    child("child.system32", "C:\\Windows\\System32\\cmd.exe /c echo %PROCESSOR_ARCHITECTURE% %PROCESSOR_ARCHITEW6432%");
    child("child.set", "cmd.exe /c set PROCESSOR & set ProgramFiles & set CommonProgramFiles");
    return 0;
}
