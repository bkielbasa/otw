/* peb1999.c: what a process finds in its PEB's FastPebLock and in its
 * RTL_USER_PROCESS_PARAMETERS, as the MSYS2 (Cygwin) runtime reads them
 * (#1999; winsup/cygwin/path.cc, cwdstuff): the lock's fields; every
 * field of the parameters (its size, flags, handles, strings and where
 * each string's buffer lies); the current directory's handle and the
 * block its path's buffer lies in; and how SetCurrentDirectory,
 * SetStdHandle and SetEnvironmentVariable change them. Then the same in
 * a child started with a STARTUPINFO that sets everything, and in one
 * started with none of it.
 *
 * Pointers are printed as where they lie (in the parameters' block, in
 * the PEB, in NTDLL, in the environment block, or another allocation),
 * handles as what they are; texts with the user's and the computer's
 * names replaced by <user> and <computer>.
 *
 * cl /nologo /W3 peb1999.c advapi32.lib
 * peb1999.exe              (the parent; it starts the children)
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <intrin.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <wchar.h>

typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } US;
typedef struct { US DosPath; HANDLE Handle; } CURDIR;
typedef struct { USHORT Flags, Length; ULONG TimeStamp; US DosPath; } DRIVE_CURDIR;
typedef struct {
    ULONG MaximumLength, Length, Flags, DebugFlags;
    HANDLE ConsoleHandle;
    ULONG ConsoleFlags;
    HANDLE StandardInput, StandardOutput, StandardError;
    CURDIR CurrentDirectory;
    US DllPath, ImagePathName, CommandLine;
    PVOID Environment;
    ULONG StartingX, StartingY, CountX, CountY, CountCharsX, CountCharsY, FillAttribute, WindowFlags, ShowWindowFlags;
    US WindowTitle, DesktopInfo, ShellInfo, RuntimeData;
    DRIVE_CURDIR CurrentDirectories[32];
    ULONG_PTR EnvironmentSize, EnvironmentVersion;
    PVOID PackageDependencyData;
    ULONG ProcessGroupId, LoaderThreads;
    US RedirectionDllName, HeapPartitionName;
    ULONG_PTR DefaultThreadpoolCpuSetMasks;
    ULONG DefaultThreadpoolCpuSetMaskCount, DefaultThreadpoolThreadMaximum, HeapMemoryTypeMask;
} PARAMS;

typedef struct { PVOID DebugInfo; LONG LockCount, RecursionCount; HANDLE OwningThread, LockSemaphore; ULONG_PTR SpinCount; } CS;
typedef struct { ULONG Attributes; ACCESS_MASK GrantedAccess; ULONG HandleCount, PointerCount; ULONG pad[10]; } OBI;
typedef LONG (WINAPI *query_object_t)(HANDLE, int, PVOID, ULONG, PULONG);

static WCHAR user[256], computer[256];
static BYTE *peb;
static PARAMS *pp;
static BYTE *ntdll_base;
static SIZE_T ntdll_size;
static query_object_t query_object;

#ifdef _WIN64
#define PEB_PARAMS 0x20
#define PEB_HEAP 0x30
#define PEB_FASTPEBLOCK 0x38
#define PEB_LOADERLOCK 0x110
#else
#define PEB_PARAMS 0x10
#define PEB_HEAP 0x18
#define PEB_FASTPEBLOCK 0x1C
#define PEB_LOADERLOCK 0xA0
#endif
#define PEBP(off) (*(void **)(peb + (off)))

static void censored(const WCHAR *text, size_t n)
{
    size_t un = wcslen(user), cn = wcslen(computer), i = 0;
    while (i < n) {
        const WCHAR *p = text + i;
        if (un && n - i >= un && _wcsnicmp(p, user, un) == 0) {
            printf("<user>");
            i += un;
        } else if (cn && n - i >= cn && _wcsnicmp(p, computer, cn) == 0) {
            printf("<computer>");
            i += cn;
        } else {
            if (*p >= 32 && *p < 127 && *p != '"' && *p != '\\') putchar((char)*p);
            else if (*p == '\\') printf("\\\\");
            else if (*p == '"') printf("\\\"");
            else printf("\\u%04x", *p);
            i++;
        }
    }
}

static size_t env_bytes(const WCHAR *env)
{
    const WCHAR *p = env;
    if (!env) return 0;
    while (*p) p += wcslen(p) + 1;
    return (size_t)(p - env + 1) * 2;
}

/* Where `p` lies. */
static void where(const void *p)
{
    const BYTE *b = (const BYTE *)p;
    MEMORY_BASIC_INFORMATION mine, its;
    size_t eb = env_bytes((const WCHAR *)pp->Environment);
    if (!p) {
        printf("NULL");
        return;
    }
    if (b >= (BYTE *)pp && b < (BYTE *)pp + pp->MaximumLength) {
        printf("params+0x%x", (unsigned)(b - (BYTE *)pp));
        return;
    }
    if (pp->Environment && b >= (BYTE *)pp->Environment && b < (BYTE *)pp->Environment + eb) {
        printf("env+0x%x", (unsigned)(b - (BYTE *)pp->Environment));
        return;
    }
    if (b >= peb && b < peb + 0x1000) {
        printf("peb+0x%x", (unsigned)(b - peb));
        return;
    }
    if (b >= ntdll_base && b < ntdll_base + ntdll_size) {
        printf("ntdll");
        return;
    }
    VirtualQuery(pp, &mine, sizeof mine);
    if (VirtualQuery(p, &its, sizeof its) == 0) {
        printf("unmapped");
        return;
    }
    if (its.AllocationBase == mine.AllocationBase) {
        printf("params%+ld (same allocation)", (long)(b - (BYTE *)pp));
        return;
    }
    printf("other allocation (type 0x%lx)", its.Type);
}

static void ustr(const char *name, const US *s)
{
    printf("%s: Length=%u MaximumLength=%u Buffer=", name, s->Length, s->MaximumLength);
    where(s->Buffer);
    if (s->Buffer) {
        printf(" nul=%s text=\"", s->MaximumLength > s->Length && s->Buffer[s->Length / 2] == 0 ? "yes" : "no");
        censored(s->Buffer, s->Length / 2);
        printf("\"");
    }
    printf("\n");
}

static const char *std_name(HANDLE h, DWORD which)
{
    static char buf[64];
    if (h == NULL) return "NULL";
    if (h == GetStdHandle(which)) return "=GetStdHandle";
    sprintf(buf, "other(type %lu)", GetFileType(h));
    return buf;
}

static void handle_info(const char *name, HANDLE h)
{
    DWORD flags = 0;
    OBI obi;
    ULONG got = 0;
    printf("%s: ", name);
    if (h == NULL) {
        printf("NULL\n");
        return;
    }
    printf("value=%s", ((ULONG_PTR)h & 3) ? "odd" : "multiple-of-4");
    if (GetHandleInformation(h, &flags)) printf(" flags=0x%lx", flags);
    else printf(" GetHandleInformation-error=%lu", GetLastError());
    printf(" type=%lu", GetFileType(h));
    memset(&obi, 0, sizeof obi);
    if (query_object && query_object(h, 0, &obi, sizeof obi, &got) == 0) printf(" access=0x%lx attributes=0x%lx", obi.GrantedAccess, obi.Attributes);
    {
        WCHAR path[1024];
        DWORD n = GetFinalPathNameByHandleW(h, path, 1024, 0);
        if (n && n < 1024) {
            printf(" final=\"");
            censored(path, n);
            printf("\"");
        }
    }
    printf("\n");
}

/* The words before the current directory's buffer (where Cygwin takes a
 * FAST_CWD to be), each as what it is. */
static void before_buffer(void)
{
    const BYTE *buf = (const BYTE *)pp->CurrentDirectory.DosPath.Buffer;
    int i, n = (int)(0x40 / sizeof(void *));
    if (!buf) return;
    printf("before-buffer:");
    for (i = n; i >= 1; i--) {
        const BYTE *at = buf - i * sizeof(void *);
        ULONG_PTR v;
        MEMORY_BASIC_INFORMATION m;
        if (VirtualQuery(at, &m, sizeof m) == 0 || m.State != MEM_COMMIT) {
            printf(" [-0x%x unmapped]", (unsigned)(i * sizeof(void *)));
            continue;
        }
        v = *(const ULONG_PTR *)at;
        printf(" [-0x%x ", (unsigned)(i * sizeof(void *)));
        if (v == 0) printf("0");
        else if ((HANDLE)v == pp->CurrentDirectory.Handle) printf("=Handle");
        else if ((const BYTE *)v == buf) printf("=Buffer");
        else if (v < 0x10000) printf("0x%lx", (unsigned long)v);
        else where((const void *)v);
        printf("]");
    }
    printf("\n");
    /* The same as 32-bit words / 16-bit halves near it. */
    printf("before-buffer-u16:");
    for (i = 0x30; i >= 2; i -= 2) printf(" %x", *(const USHORT *)(buf - i));
    printf("\n");
}

static void cwd(const char *when)
{
    WCHAR here[1024];
    DWORD n = GetCurrentDirectoryW(1024, here);
    printf("== cwd %s\n", when);
    ustr("CurrentDirectory.DosPath", &pp->CurrentDirectory.DosPath);
    printf("GetCurrentDirectoryW: \"");
    censored(here, n);
    printf("\" length=%lu same-buffer=%s\n", n, pp->CurrentDirectory.DosPath.Buffer && memcmp(here, pp->CurrentDirectory.DosPath.Buffer, n * 2) == 0 ? "text-equal" : "differs");
    handle_info("CurrentDirectory.Handle", pp->CurrentDirectory.Handle);
    before_buffer();
}

static void lock(const char *name, const CS *cs)
{
    printf("%s: at=", name);
    where(cs);
    if (!cs) {
        printf("\n");
        return;
    }
    printf(" DebugInfo=%s", cs->DebugInfo ? (cs->DebugInfo == (PVOID)-1 ? "-1" : "nonnull") : "NULL");
    if (cs->DebugInfo && cs->DebugInfo != (PVOID)-1) {
        printf("(");
        where(cs->DebugInfo);
        printf(")");
    }
    printf(" LockCount=%ld RecursionCount=%ld OwningThread=%s LockSemaphore=%s SpinCount=0x%lx\n", cs->LockCount, cs->RecursionCount,
           cs->OwningThread ? "nonnull" : "NULL", cs->LockSemaphore ? "nonnull" : "NULL", (unsigned long)cs->SpinCount);
}

static void dump(const char *who)
{
    int i;
    size_t eb;
    printf("=== %s (%u-bit)\n", who, (unsigned)(sizeof(void *) * 8));
    printf("peb.ProcessParameters: ");
    where(pp);
    printf(" (params mod 0x1000 = 0x%x)\n", (unsigned)((ULONG_PTR)pp & 0xFFF));
    printf("peb.ProcessHeap=GetProcessHeap: %s\n", PEBP(PEB_HEAP) == GetProcessHeap() ? "yes" : "no");
    lock("peb.FastPebLock", (const CS *)PEBP(PEB_FASTPEBLOCK));
    lock("peb.LoaderLock", (const CS *)PEBP(PEB_LOADERLOCK));
    printf("sizeof(PARAMS)=0x%x\n", (unsigned)sizeof(PARAMS));
    printf("MaximumLength=0x%lx Length=0x%lx Flags=0x%lx DebugFlags=0x%lx\n", pp->MaximumLength, pp->Length, pp->Flags, pp->DebugFlags);
    printf("ConsoleHandle=");
    if (pp->ConsoleHandle == NULL) printf("NULL");
    else if ((LONG_PTR)pp->ConsoleHandle < 0) printf("%ld", (long)(LONG_PTR)pp->ConsoleHandle);
    else printf("handle");
    printf(" ConsoleFlags=0x%lx\n", pp->ConsoleFlags);
    printf("StandardInput=%s StandardOutput=%s StandardError=%s\n", std_name(pp->StandardInput, STD_INPUT_HANDLE),
           std_name(pp->StandardOutput, STD_OUTPUT_HANDLE), std_name(pp->StandardError, STD_ERROR_HANDLE));
    ustr("CurrentDirectory.DosPath", &pp->CurrentDirectory.DosPath);
    handle_info("CurrentDirectory.Handle", pp->CurrentDirectory.Handle);
    ustr("DllPath", &pp->DllPath);
    ustr("ImagePathName", &pp->ImagePathName);
    {
        WCHAR file[1024];
        DWORD n = GetModuleFileNameW(NULL, file, 1024);
        printf("ImagePathName=GetModuleFileNameW: %s\n", n * 2 == pp->ImagePathName.Length && memcmp(file, pp->ImagePathName.Buffer, n * 2) == 0 ? "yes" : "no");
    }
    ustr("CommandLine", &pp->CommandLine);
    printf("CommandLine.Buffer=GetCommandLineW: %s\n", pp->CommandLine.Buffer == GetCommandLineW() ? "yes" : "no");
    eb = env_bytes((const WCHAR *)pp->Environment);
    printf("Environment: ");
    where(pp->Environment);
    if (pp->Environment) {
        MEMORY_BASIC_INFORMATION m, mp;
        VirtualQuery(pp->Environment, &m, sizeof m);
        VirtualQuery(pp, &mp, sizeof mp);
        printf(" mod0x1000=0x%x bytes=0x%x EnvironmentSize=0x%lx allocation-base=%s offset-in-allocation=0x%x region-size>=bytes=%s",
               (unsigned)((ULONG_PTR)pp->Environment & 0xFFF), (unsigned)eb, (unsigned long)pp->EnvironmentSize,
               m.AllocationBase == mp.AllocationBase ? "params'" : "own", (unsigned)((BYTE *)pp->Environment - (BYTE *)m.AllocationBase),
               m.RegionSize >= eb ? "yes" : "no");
        {
            LPWCH copy = GetEnvironmentStringsW();
            printf(" GetEnvironmentStringsW=%s", (PVOID)copy == pp->Environment ? "same pointer" : (env_bytes(copy) == eb && memcmp(copy, pp->Environment, eb) == 0 ? "equal copy" : "differs"));
            FreeEnvironmentStringsW(copy);
        }
    }
    printf(" EnvironmentVersion=0x%lx\n", (unsigned long)pp->EnvironmentVersion);
    printf("StartingX=%lu StartingY=%lu CountX=%lu CountY=%lu CountCharsX=%lu CountCharsY=%lu FillAttribute=0x%lx WindowFlags=0x%lx ShowWindowFlags=%lu\n",
           pp->StartingX, pp->StartingY, pp->CountX, pp->CountY, pp->CountCharsX, pp->CountCharsY, pp->FillAttribute, pp->WindowFlags,
           pp->ShowWindowFlags);
    ustr("WindowTitle", &pp->WindowTitle);
    ustr("DesktopInfo", &pp->DesktopInfo);
    ustr("ShellInfo", &pp->ShellInfo);
    printf("RuntimeData: Length=%u MaximumLength=%u Buffer=", pp->RuntimeData.Length, pp->RuntimeData.MaximumLength);
    where(pp->RuntimeData.Buffer);
    printf("\n");
    for (i = 0; i < 32; i++) {
        const DRIVE_CURDIR *d = &pp->CurrentDirectories[i];
        if (d->Flags || d->Length || d->TimeStamp || d->DosPath.Buffer) printf("CurrentDirectories[%d]: Flags=0x%x Length=%u set\n", i, d->Flags, d->Length);
    }
    printf("PackageDependencyData=%s ProcessGroupId=%s LoaderThreads=%lu\n", pp->PackageDependencyData ? "nonnull" : "NULL",
           pp->ProcessGroupId ? "nonzero" : "0", pp->LoaderThreads);
    ustr("RedirectionDllName", &pp->RedirectionDllName);
    ustr("HeapPartitionName", &pp->HeapPartitionName);
    printf("DefaultThreadpoolCpuSetMasks=%s Count=%lu ThreadMaximum=%lu HeapMemoryTypeMask=0x%lx\n",
           pp->DefaultThreadpoolCpuSetMasks ? "nonnull" : "NULL", pp->DefaultThreadpoolCpuSetMaskCount, pp->DefaultThreadpoolThreadMaximum,
           pp->HeapMemoryTypeMask);
    printf("strings in params order:");
    {
        const US *all[] = { &pp->CurrentDirectory.DosPath, &pp->DllPath, &pp->ImagePathName, &pp->CommandLine, &pp->WindowTitle,
                            &pp->DesktopInfo, &pp->ShellInfo, &pp->RuntimeData, &pp->RedirectionDllName, &pp->HeapPartitionName };
        const char *names[] = { "CurrentDirectory", "DllPath", "ImagePathName", "CommandLine", "WindowTitle", "DesktopInfo", "ShellInfo",
                                "RuntimeData", "RedirectionDllName", "HeapPartitionName" };
        for (i = 0; i < 10; i++) {
            if (all[i]->Buffer) {
                printf(" %s=", names[i]);
                where(all[i]->Buffer);
                printf("..+0x%x", all[i]->MaximumLength);
            }
        }
    }
    printf("\n");
    before_buffer();
}

static void setup(void)
{
    DWORD n = 256;
    HMODULE nt = GetModuleHandleW(L"ntdll.dll");
    MEMORY_BASIC_INFORMATION m;
    BYTE *p;
    GetUserNameW(user, &n);
    n = 256;
    GetComputerNameW(computer, &n);
#ifdef _WIN64
    peb = (BYTE *)__readgsqword(0x60);
#else
    peb = (BYTE *)__readfsdword(0x30);
#endif
    pp = (PARAMS *)PEBP(PEB_PARAMS);
    ntdll_base = (BYTE *)nt;
    for (p = ntdll_base; VirtualQuery(p, &m, sizeof m) && m.AllocationBase == nt; p += m.RegionSize) ntdll_size = (SIZE_T)(p + m.RegionSize - ntdll_base);
    query_object = (query_object_t)GetProcAddress(nt, "NtQueryObject");
}

static int child(void)
{
    dump("child");
    return 0;
}

static void start_child(const WCHAR *self, int full)
{
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    WCHAR line[600];
    HANDLE out = NULL, in = NULL;
    SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    swprintf(line, 600, L"\"%s\" child", self);
    fflush(stdout);
    if (full) {
        DuplicateHandle(GetCurrentProcess(), GetStdHandle(STD_OUTPUT_HANDLE), GetCurrentProcess(), &out, 0, TRUE, DUPLICATE_SAME_ACCESS);
        in = CreateFileW(L"NUL", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, NULL);
        si.lpTitle = L"probe title";
        si.lpDesktop = L"WinSta0\\Default";
        si.dwX = 10;
        si.dwY = 20;
        si.dwXSize = 300;
        si.dwYSize = 200;
        si.dwXCountChars = 80;
        si.dwYCountChars = 25;
        si.dwFillAttribute = 0x1F;
        si.dwFlags = STARTF_USESHOWWINDOW | STARTF_USEPOSITION | STARTF_USESIZE | STARTF_USECOUNTCHARS | STARTF_USEFILLATTRIBUTE | STARTF_USESTDHANDLES;
        si.wShowWindow = SW_SHOWMINNOACTIVE;
        si.hStdInput = in;
        si.hStdOutput = out;
        si.hStdError = out;
    }
    if (!CreateProcessW(self, line, NULL, NULL, full, 0, NULL, full ? L"C:\\Windows" : NULL, &si, &pi)) {
        printf("CreateProcessW error %lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(pi.hProcess, 30000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    if (out) CloseHandle(out);
    if (in) CloseHandle(in);
}

int main(int argc, char **argv)
{
    WCHAR self[1024];
    HANDLE before, file;
    PVOID env_before;
    ULONG_PTR size_before;
    setup();
    if (argc > 1 && strcmp(argv[1], "child") == 0) return child();
    dump("start");
    cwd("at start");
    before = pp->CurrentDirectory.Handle;
    {
        PWSTR buffer = pp->CurrentDirectory.DosPath.Buffer;
        DWORD flags = 0;
        SetCurrentDirectoryW(L"C:\\Windows\\System32");
        cwd("after SetCurrentDirectoryW(C:\\Windows\\System32)");
        printf("buffer-moved=%s handle-changed=%s old-handle-valid=%s\n", buffer == pp->CurrentDirectory.DosPath.Buffer ? "no" : "yes",
               before == pp->CurrentDirectory.Handle ? "no" : "yes", GetHandleInformation(before, &flags) ? "yes" : "no");
        SetCurrentDirectoryW(L"C:\\Windows\\System32\\drivers\\etc\\");
        cwd("after SetCurrentDirectoryW(C:\\Windows\\System32\\drivers\\etc\\) (trailing backslash)");
        SetCurrentDirectoryW(L"C:\\");
        cwd("after SetCurrentDirectoryW(C:\\)");
        printf("SetCurrentDirectoryW(missing)=%d error=%lu\n", SetCurrentDirectoryW(L"C:\\no such folder 1999"), GetLastError());
        cwd("after a failed SetCurrentDirectoryW");
    }
    printf("== std\n");
    file = CreateFileW(L"NUL", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    {
        HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE), err = GetStdHandle(STD_ERROR_HANDLE);
        SetStdHandle(STD_ERROR_HANDLE, file);
        printf("after SetStdHandle(STD_ERROR_HANDLE, file): StandardError=%s StandardOutput=%s\n", pp->StandardError == file ? "=file" : "other",
               pp->StandardOutput == out ? "unchanged" : "changed");
        SetStdHandle(STD_ERROR_HANDLE, NULL);
        printf("after SetStdHandle(STD_ERROR_HANDLE, NULL): StandardError=%s\n", pp->StandardError == NULL ? "NULL" : "other");
        SetStdHandle(STD_ERROR_HANDLE, err);
    }
    printf("== environment\n");
    env_before = pp->Environment;
    size_before = pp->EnvironmentSize;
    SetEnvironmentVariableW(L"OTW_PROBE_1999", L"x");
    printf("after SetEnvironmentVariableW(new): Environment-moved=%s EnvironmentSize-changed=%s holds-it=%s EnvironmentVersion=0x%lx\n",
           env_before == pp->Environment ? "no" : "yes", size_before == pp->EnvironmentSize ? "no" : "yes",
           wcsstr((const WCHAR *)pp->Environment, L"OTW_PROBE_1999=x") || GetEnvironmentVariableW(L"OTW_PROBE_1999", NULL, 0) ? "see-below" : "no",
           (unsigned long)pp->EnvironmentVersion);
    {
        const WCHAR *p = (const WCHAR *)pp->Environment;
        int found = 0;
        while (*p) {
            if (wcscmp(p, L"OTW_PROBE_1999=x") == 0) found = 1;
            p += wcslen(p) + 1;
        }
        printf("params' block holds OTW_PROBE_1999=x: %s; EnvironmentSize>=bytes: %s\n", found ? "yes" : "no",
               pp->EnvironmentSize >= env_bytes((const WCHAR *)pp->Environment) ? "yes" : "no");
        printf("Environment: ");
        where(pp->Environment);
        printf("\n");
    }
    SetEnvironmentVariableW(L"OTW_PROBE_1999", NULL);
    SetCurrentDirectoryW(L"C:\\Windows\\Temp");
    GetModuleFileNameW(NULL, self, 1024);
    printf("== child with a full STARTUPINFO, cwd C:\\Windows, handles inherited\n");
    start_child(self, 1);
    printf("== child with no STARTUPINFO fields, the parent's cwd (C:\\Windows\\Temp)\n");
    start_child(self, 0);
    return 0;
}
