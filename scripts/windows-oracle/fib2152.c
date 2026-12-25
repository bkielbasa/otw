/* What Windows answers for the functions VS Code's copilot-runtime addon
 * (runtime.node, a Rust Node addon) imports and OTW lacked (#2152): the
 * fibers, GetBinaryTypeW, HeapValidate and HeapCompact, ReOpenFile,
 * NtTerminateProcess, NtCreateNamedPipeFile (as Rust's std makes its
 * child pipes), SetSecurityDescriptorControl, CertVerifyTimeValidity,
 * RtlDllShutdownInProgress and the PEB lock, VirtualAlloc2FromApp and
 * NtAllocateVirtualMemoryEx, and the facilities OTW has not got: D3D12,
 * ETW consumers (OpenTraceW, ProcessTrace, CloseTrace, TDH), process
 * snapshots (Pss*), CryptoAPI and CNG signatures.
 *
 * Each line is `section case: values`; pointers are printed only as how
 * they relate (equal, null, small values raw), never as addresses.
 *
 * cl /nologo /W3 /MT fib2152.c   (x64 and x86)
 * `fib2152 child-sleep`, `child-null`, `child-self` are the children it
 * starts.
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <intrin.h>
#include <float.h>
#include <xmmintrin.h>
#include <wincrypt.h>
#include <bcrypt.h>
#include <ncrypt.h>
#include <evntrace.h>
#include <evntcons.h>
#include <tdh.h>
#include <processsnapshot.h>

#pragma comment(lib, "advapi32.lib")
#pragma comment(lib, "crypt32.lib")
#pragma comment(lib, "bcrypt.lib")
#pragma comment(lib, "ncrypt.lib")
#pragma comment(lib, "tdh.lib")

#ifdef _WIN64
#define DEALLOC_OFF 0x1478
#define SAMETEB_OFF 0x17EE
#define FLS_OFF 0x17C8
#define GUARANTEE_OFF 0x1748
#define PEB_OFF 0x60
#define FASTPEBLOCK_OFF 0x38
#define BITS "x64"
#else
#define DEALLOC_OFF 0xE0C
#define SAMETEB_OFF 0xFCA
#define FLS_OFF 0xFB4
#define GUARANTEE_OFF 0xF78
#define PEB_OFF 0x30
#define FASTPEBLOCK_OFF 0x1C
#define BITS "x86"
#endif

#define FILE_SUPERSEDE 0
#define FILE_OPEN 1
#define FILE_CREATE 2
#define FILE_OPEN_IF 3
#define FILE_OVERWRITE_IF 5
#define FILE_DIRECTORY_FILE 0x1
#define FILE_SYNCHRONOUS_IO_NONALERT 0x20
#define FILE_NON_DIRECTORY_FILE 0x40

typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE RootDirectory; USTR *ObjectName; ULONG Attributes; PVOID SecurityDescriptor; PVOID SecurityQualityOfService; } OBJATTR;
typedef struct { union { LONG Status; PVOID Pointer; }; ULONG_PTR Information; } IOSB;
typedef LONG (NTAPI *nt_open_file_fn)(PHANDLE, ACCESS_MASK, OBJATTR *, IOSB *, ULONG, ULONG);
typedef LONG (NTAPI *nt_create_pipe_fn)(PHANDLE, ULONG, OBJATTR *, IOSB *, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, ULONG, PLARGE_INTEGER);
typedef LONG (NTAPI *nt_terminate_fn)(HANDLE, LONG);
typedef BOOLEAN (NTAPI *rtl_shutdown_fn)(void);
typedef void (NTAPI *rtl_peb_lock_fn)(void);
typedef LONG (NTAPI *nt_alloc_ex_fn)(HANDLE, PVOID *, SIZE_T *, ULONG, ULONG, MEM_EXTENDED_PARAMETER *, ULONG);
typedef PVOID (WINAPI *va2_app_fn)(HANDLE, PVOID, SIZE_T, ULONG, ULONG, MEM_EXTENDED_PARAMETER *, ULONG);
typedef HRESULT (WINAPI *d3d12_create_fn)(void *, int, REFIID, void **);

static HMODULE ntdll;

static const char *where(const void *p)
{
    static char name[MAX_PATH];
    HMODULE m = NULL;
    char *slash;
    if (!p)
        return "null";
    if (!GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)p, &m))
        return "no-module";
    GetModuleFileNameA(m, name, sizeof name);
    slash = strrchr(name, '\\');
    return slash ? slash + 1 : name;
}

/* A value printed raw when it is small (no address), else "ptr". */
static void small(char *out, ULONG_PTR v)
{
    if (v < 0x10000)
        sprintf(out, "0x%Ix", v);
    else
        strcpy(out, "ptr");
}

/* ── fibers ──────────────────────────────────────────────────────────── */

static void *fib_main, *fib_b;
static DWORD fls_index;
static int fls_calls;

static void WINAPI fls_cb(void *value)
{
    fls_calls++;
    printf("fiber fls-callback: value 0x%Ix calls %d\n", (ULONG_PTR)value, fls_calls);
}

static void teb_line(const char *who, void *fiber)
{
    NT_TIB *tib = (NT_TIB *)NtCurrentTeb();
    char *teb = (char *)tib;
    ULONG_PTR dealloc = *(ULONG_PTR *)(teb + DEALLOC_OFF);
    USHORT same = *(USHORT *)(teb + SAMETEB_OFF);
    void *fls = *(void **)(teb + FLS_OFF);
    ULONG guarantee = *(ULONG *)(teb + GUARANTEE_OFF);
    char fd[32], ex[32];
    small(fd, (ULONG_PTR)tib->FiberData);
    small(ex, (ULONG_PTR)tib->ExceptionList);
    printf("fiber %s: fiberdata %s (is fiber %d) current==fiberdata %d isfiber %d hasfiberdata %d sametebflags 0x%x"
           " base-limit 0x%Ix base-dealloc 0x%Ix guarantee 0x%lx exlist %s fls %s\n",
           who, fd, tib->FiberData == fiber, GetCurrentFiber() == tib->FiberData, IsThreadAFiber(),
           (same >> 2) & 1, same, (ULONG_PTR)tib->StackBase - (ULONG_PTR)tib->StackLimit,
           (ULONG_PTR)tib->StackBase - dealloc, guarantee, ex, fls ? "set" : "null");
}

static void WINAPI fiber_b(void *param)
{
    void **ret = (void **)_AddressOfReturnAddress();
    printf("fiber b-start: param 0x%Ix fiberdata==param %d first-field==param %d ret-slot%%16 %d ret-in %s\n",
           (ULONG_PTR)param, GetFiberData() == param, *(void **)fib_b == param,
           (int)((ULONG_PTR)ret % 16), where(*ret));
    teb_line("b", fib_b);
    printf("fiber b-fls: get 0x%Ix\n", (ULONG_PTR)FlsGetValue(fls_index));
    FlsSetValue(fls_index, (void *)0xB2);
    printf("fiber b-mxcsr: 0x%x\n", _mm_getcsr() & 0xFFC0);
    _mm_setcsr((_mm_getcsr() & ~0x6000) | 0x4000);
    SwitchToFiber(fib_main);
    printf("fiber b-again: param 0x%Ix\n", (ULONG_PTR)param);
    SwitchToFiber(fib_main);
}

static void WINAPI fiber_float(void *param)
{
    printf("fiber float-start: flags %Iu mxcsr 0x%x\n", (ULONG_PTR)param, _mm_getcsr() & 0xFFC0);
    _mm_setcsr((_mm_getcsr() & ~0x6000) | 0x4000);
    SwitchToFiber(fib_main);
}

static void WINAPI fiber_stack(void *param)
{
    teb_line((const char *)param, GetCurrentFiber());
    SwitchToFiber(fib_main);
}

static void WINAPI fiber_returns(void *param)
{
    (void)param;
    /* Its routine returns: the thread ends. */
}

static DWORD (WINAPI *as_dword)(void *);
static DWORD WINAPI fiber_returns7(void *param)
{
    (void)param;
    return 7;
}

static DWORD WINAPI thread_fiber_returns(void *param)
{
    void *f;
    ConvertThreadToFiber(NULL);
    f = CreateFiber(0, param == NULL ? fiber_returns : (LPFIBER_START_ROUTINE)fiber_returns7, NULL);
    SwitchToFiber(f);
    printf("fiber thread-return: came back\n");
    return 99;
}

static DWORD WINAPI thread_delete_current(void *param)
{
    void *f = ConvertThreadToFiber(NULL);
    (void)param;
    DeleteFiber(f);
    printf("fiber thread-delete: came back\n");
    return 99;
}

static DWORD WINAPI thread_delete_created(void *param)
{
    void *f;
    (void)param;
    ConvertThreadToFiber(NULL);
    f = CreateFiber(0, fiber_returns, NULL);
    DeleteFiber(f);
    printf("fiber thread-delete-created: came back\n");
    return 98;
}

static DWORD WINAPI thread_convert_back(void *param)
{
    BOOL ok;
    (void)param;
    ConvertThreadToFiber((void *)0x55);
    FlsSetValue(fls_index, (void *)0xC3);
    ok = ConvertFiberToThread();
    printf("fiber convert-back: ret %d err %lu isfiber %d fls 0x%Ix\n", ok, GetLastError(), IsThreadAFiber(), (ULONG_PTR)FlsGetValue(fls_index));
    teb_line("after-convert-back", NULL);
    return 0;
}

static void exit_of(const char *name, LPTHREAD_START_ROUTINE routine, void *param)
{
    DWORD code = 0;
    HANDLE t = CreateThread(NULL, 0, routine, param, 0, NULL);
    WaitForSingleObject(t, 10000);
    GetExitCodeThread(t, &code);
    printf("fiber %s: thread exit 0x%lx\n", name, code);
    CloseHandle(t);
}

static void fibers(void)
{
    void *f, *again, *g;
    unsigned int fpcw;
    char fd[32];
    small(fd, (ULONG_PTR)((NT_TIB *)NtCurrentTeb())->FiberData);
    printf("fiber before: fiberdata %s isfiber %d\n", fd, IsThreadAFiber());
    SetLastError(0);
    {
        /* (The call before GetLastError: MSVC passes printf's arguments
           right to left.) */
        BOOL back = ConvertFiberToThread();
        DWORD error = GetLastError();
        printf("fiber convert-back-not-fiber: ret %d err %lu\n", back, error);
    }
    SetLastError(0);
    f = ConvertThreadToFiberEx((void *)0x77, 2);
    printf("fiber convert-ex-flags2: ret %s err %lu\n", f ? "fiber" : "null", GetLastError());
    SetLastError(0);
    f = ConvertThreadToFiberEx((void *)0x77, 0x10);
    printf("fiber convert-ex-flags10: ret %s err %lu\n", f ? "fiber" : "null", GetLastError());
    if (f)
        ConvertFiberToThread();
    fls_index = FlsAlloc(fls_cb);
    FlsSetValue(fls_index, (void *)0xA1);
    SetLastError(0);
    fib_main = ConvertThreadToFiber((void *)0x1234);
    printf("fiber convert: ret %s err %lu fiberdata 0x%Ix first-field 0x%Ix fls-after 0x%Ix\n", fib_main ? "fiber" : "null", GetLastError(),
           (ULONG_PTR)GetFiberData(), (ULONG_PTR)*(void **)fib_main, (ULONG_PTR)FlsGetValue(fls_index));
    teb_line("main", fib_main);
    SetLastError(0);
    again = ConvertThreadToFiber((void *)0x99);
    printf("fiber convert-again: ret %s err %lu same %d\n", again ? "fiber" : "null", GetLastError(), again == fib_main);
    SetLastError(0);
    g = CreateFiberEx(0, 0, 2, fiber_returns, NULL);
    printf("fiber create-ex-flags2: ret %s err %lu\n", g ? "fiber" : "null", GetLastError());
    SetLastError(0);
    g = CreateFiber(0, NULL, (void *)0x5);
    printf("fiber create-null-routine: ret %s err %lu first-field 0x%Ix\n", g ? "fiber" : "null", GetLastError(), g ? (ULONG_PTR)*(void **)g : 0);
    if (g)
        DeleteFiber(g);
    SetLastError(0);
    fib_b = CreateFiber(0, fiber_b, (void *)0xB0);
    printf("fiber create: ret %s err %lu first-field 0x%Ix isfiber-still %d\n", fib_b ? "fiber" : "null", GetLastError(),
           (ULONG_PTR)*(void **)fib_b, IsThreadAFiber());
    _mm_setcsr((_mm_getcsr() & ~0x6000) | 0x2000);
    SwitchToFiber(fib_b);
    printf("fiber back-in-main: fiberdata 0x%Ix current==main %d fls 0x%Ix mxcsr 0x%x\n", (ULONG_PTR)GetFiberData(),
           GetCurrentFiber() == fib_main, (ULONG_PTR)FlsGetValue(fls_index), _mm_getcsr() & 0xFFC0);
    _mm_setcsr(_mm_getcsr() & ~0x6000);
    teb_line("main-after", fib_main);
    SwitchToFiber(fib_b);
    printf("fiber back-in-main-2: ok\n");
    SwitchToFiber(GetCurrentFiber());
    printf("fiber switch-to-self: ok\n");
    printf("fiber delete-b: calls-before %d\n", fls_calls);
    DeleteFiber(fib_b);
    printf("fiber delete-b-done: calls %d\n", fls_calls);

    /* The float state with and without FIBER_FLAG_FLOAT_SWITCH. */
    _mm_setcsr((_mm_getcsr() & ~0x6000) | 0x2000);
    g = CreateFiberEx(0, 0, 0, fiber_float, (void *)0);
    SwitchToFiber(g);
    printf("fiber float-back: flags 0 mxcsr 0x%x\n", _mm_getcsr() & 0xFFC0);
    DeleteFiber(g);
    _mm_setcsr((_mm_getcsr() & ~0x6000) | 0x2000);
    g = CreateFiberEx(0, 0, FIBER_FLAG_FLOAT_SWITCH, fiber_float, (void *)1);
    SwitchToFiber(g);
    printf("fiber float-back: flags 1 mxcsr 0x%x\n", _mm_getcsr() & 0xFFC0);
    DeleteFiber(g);
    _mm_setcsr(_mm_getcsr() & ~0x6000);
#ifndef _WIN64
    _controlfp_s(&fpcw, _RC_DOWN, _MCW_RC);
    g = CreateFiberEx(0, 0, 0, fiber_float, (void *)0);
    SwitchToFiber(g);
    _controlfp_s(&fpcw, 0, 0);
    printf("fiber x87-back: flags 0 rc 0x%x\n", fpcw & _MCW_RC);
    DeleteFiber(g);
    _controlfp_s(&fpcw, _RC_NEAR, _MCW_RC);
#else
    (void)fpcw;
#endif

    /* Stacks. */
    g = CreateFiber(0, fiber_stack, "stack-default");
    SwitchToFiber(g);
    DeleteFiber(g);
    g = CreateFiber(0x10000, fiber_stack, "stack-10000");
    SwitchToFiber(g);
    DeleteFiber(g);
    g = CreateFiberEx(0x3000, 0x40000, 0, fiber_stack, "stack-ex-3000-40000");
    SwitchToFiber(g);
    DeleteFiber(g);
    g = CreateFiberEx(0x50000, 0x20000, 0, fiber_stack, "stack-ex-50000-20000");
    SwitchToFiber(g);
    DeleteFiber(g);
    g = CreateFiberEx(0x1234, 0x12345, 0, fiber_stack, "stack-ex-1234-12345");
    SwitchToFiber(g);
    DeleteFiber(g);

    exit_of("routine-returns", thread_fiber_returns, NULL);
    exit_of("routine-returns-7", thread_fiber_returns, (void *)1);
    exit_of("delete-current", thread_delete_current, NULL);
    exit_of("delete-created", thread_delete_created, NULL);
    exit_of("convert-back", thread_convert_back, NULL);

    printf("fiber main-convert-back: calls-before %d\n", fls_calls);
    SetLastError(0);
    {
        BOOL back = ConvertFiberToThread();
        DWORD error = GetLastError();
        printf("fiber main-convert-back: ret %d err %lu calls %d fls 0x%Ix\n", back, error, fls_calls, (ULONG_PTR)FlsGetValue(fls_index));
    }
    small(fd, (ULONG_PTR)((NT_TIB *)NtCurrentTeb())->FiberData);
    printf("fiber main-after-back: fiberdata %s isfiber %d\n", fd, IsThreadAFiber());
    /* A fiber made by a thread that is not one. */
    g = CreateFiber(0, fiber_returns, NULL);
    printf("fiber create-not-fiber: ret %s err %lu\n", g ? "fiber" : "null", GetLastError());
    if (g)
        DeleteFiber(g);
    (void)as_dword;
}

/* ── GetBinaryTypeW ──────────────────────────────────────────────────── */

static void put_file(const wchar_t *path, const void *bytes, DWORD size)
{
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    DWORD done;
    WriteFile(h, bytes, size, &done, NULL);
    CloseHandle(h);
}

static void bintype_of(const char *name, const wchar_t *path)
{
    DWORD type = 0xDEAD;
    BOOL ok;
    SetLastError(0);
    ok = GetBinaryTypeW(path, &type);
    printf("bintype %s: ret %d type 0x%lx err %lu\n", name, ok, type, GetLastError());
}

static void bintypes(void)
{
    wchar_t dir[MAX_PATH], path[MAX_PATH], sys[MAX_PATH], self[MAX_PATH];
    unsigned char mz[256];
    GetTempPathW(MAX_PATH, dir);
    wcscat(dir, L"bin2152");
    CreateDirectoryW(dir, NULL);
    GetSystemDirectoryW(sys, MAX_PATH);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    bintype_of("self", self);
    swprintf(path, MAX_PATH, L"%s\\cmd.exe", sys);
    bintype_of("system-cmd", path);
    swprintf(path, MAX_PATH, L"%s\\kernel32.dll", sys);
    bintype_of("system-kernel32-dll", path);
    bintype_of("syswow64-cmd", L"C:\\Windows\\SysWOW64\\cmd.exe");
    bintype_of("sysnative-cmd", L"C:\\Windows\\Sysnative\\cmd.exe");
    bintype_of("missing", L"C:\\no-such-2152.exe");
    bintype_of("directory", L"C:\\Windows");
    memset(mz, 0, sizeof mz);
    swprintf(path, MAX_PATH, L"%s\\text.txt", dir);
    put_file(path, "hello there\r\n", 13);
    bintype_of("text-txt", path);
    swprintf(path, MAX_PATH, L"%s\\text.exe", dir);
    put_file(path, "hello there\r\n", 13);
    bintype_of("text-exe", path);
    swprintf(path, MAX_PATH, L"%s\\text.com", dir);
    put_file(path, "hello there\r\n", 13);
    bintype_of("text-com", path);
    swprintf(path, MAX_PATH, L"%s\\text.bat", dir);
    put_file(path, "@echo hi\r\n", 10);
    bintype_of("text-bat", path);
    swprintf(path, MAX_PATH, L"%s\\text.cmd", dir);
    put_file(path, "@echo hi\r\n", 10);
    bintype_of("text-cmd", path);
    swprintf(path, MAX_PATH, L"%s\\text.pif", dir);
    put_file(path, "hello there\r\n", 13);
    bintype_of("text-pif", path);
    swprintf(path, MAX_PATH, L"%s\\empty.exe", dir);
    put_file(path, "", 0);
    bintype_of("empty-exe", path);
    /* An MZ header alone (e_lfanew 0), then with NE, LE and PE signatures
       and nothing behind them. */
    mz[0] = 'M'; mz[1] = 'Z';
    mz[0x18] = 0x40; /* e_lfarlc */
    swprintf(path, MAX_PATH, L"%s\\mz.exe", dir);
    put_file(path, mz, 128);
    bintype_of("mz-only", path);
    mz[0x3C] = 0x80;
    mz[0x80] = 'N'; mz[0x81] = 'E';
    swprintf(path, MAX_PATH, L"%s\\ne.exe", dir);
    put_file(path, mz, 256);
    bintype_of("mz-ne", path);
    mz[0x80] = 'L'; mz[0x81] = 'E';
    swprintf(path, MAX_PATH, L"%s\\le.exe", dir);
    put_file(path, mz, 256);
    bintype_of("mz-le", path);
    mz[0x80] = 'L'; mz[0x81] = 'X';
    swprintf(path, MAX_PATH, L"%s\\lx.exe", dir);
    put_file(path, mz, 256);
    bintype_of("mz-lx", path);
    mz[0x80] = 'P'; mz[0x81] = 'E';
    swprintf(path, MAX_PATH, L"%s\\pe-broken.exe", dir);
    put_file(path, mz, 256);
    bintype_of("mz-pe-broken", path);
    swprintf(path, MAX_PATH, L"%s\\mz.com", dir);
    put_file(path, mz, 128);
    bintype_of("mz-com", path);
    {
        /* A copy of the probe itself named .dat and .com. */
        swprintf(path, MAX_PATH, L"%s\\self.dat", dir);
        CopyFileW(self, path, FALSE);
        bintype_of("self-as-dat", path);
        swprintf(path, MAX_PATH, L"%s\\self.com", dir);
        CopyFileW(self, path, FALSE);
        bintype_of("self-as-com", path);
    }
    bintype_of("relative-name", L"cmd.exe");
}

/* ── HeapValidate, HeapCompact ───────────────────────────────────────── */

static void heap_validate(const char *name, HANDLE heap, DWORD flags, void *block)
{
    BOOL ok = 2;
    DWORD code = 0;
    SetLastError(0);
    __try {
        ok = HeapValidate(heap, flags, block);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
    }
    printf("heap validate-%s: ret %d err %lu exception 0x%lx\n", name, ok, GetLastError(), code);
}

static void heap_compact(const char *name, HANDLE heap, DWORD flags)
{
    SIZE_T size = 0xDEAD;
    DWORD code = 0;
    SetLastError(0xBEEF);
    __try {
        size = HeapCompact(heap, flags);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
    }
    printf("heap compact-%s: zero %d size%%8 %Iu err %lu exception 0x%lx\n", name, size == 0, size % 8, GetLastError(), code);
}

static void heaps(void)
{
    HANDLE heap = HeapCreate(0, 0, 0), fixed = HeapCreate(0, 0x10000, 0x10000);
    char *block = (char *)HeapAlloc(heap, 0, 64), *big;
    heap_validate("process-whole", GetProcessHeap(), 0, NULL);
    heap_validate("private-whole", heap, 0, NULL);
    heap_validate("block", heap, 0, block);
    heap_validate("block-noserialize", heap, HEAP_NO_SERIALIZE, block);
    heap_validate("block-flags-ff", heap, 0xFF, block);
    heap_validate("inside-block", heap, 0, block + 8);
    heap_validate("other-heap-block", GetProcessHeap(), 0, block);
    big = (char *)HeapAlloc(heap, 0, 0x100000);
    heap_validate("large-block", heap, 0, big);
    HeapFree(heap, 0, big);
    HeapFree(heap, 0, block);
    heap_validate("freed-block", heap, 0, block);
    heap_validate("null-heap", NULL, 0, NULL);
    heap_compact("process", GetProcessHeap(), 0);
    heap_compact("private", heap, 0);
    heap_compact("private-noserialize", heap, HEAP_NO_SERIALIZE);
    heap_compact("fixed", fixed, 0);
    block = (char *)HeapAlloc(fixed, 0, 0x8000);
    heap_compact("fixed-half", fixed, 0);
    {
        SIZE_T size = HeapCompact(fixed, 0);
        printf("heap compact-fixed-half-size: 0x%Ix\n", size);
        HeapFree(fixed, 0, block);
        size = HeapCompact(fixed, 0);
        printf("heap compact-fixed-empty-size: 0x%Ix\n", size);
    }
    heap_compact("null-heap", NULL, 0);
    HeapDestroy(heap);
    HeapDestroy(fixed);
}

/* ── ReOpenFile ──────────────────────────────────────────────────────── */

static void reopen_of(const char *name, HANDLE h, DWORD access, DWORD share, DWORD flags)
{
    HANDLE r;
    char buf[16] = { 0 };
    DWORD got = 0;
    BOOL read_ok = 0;
    SetLastError(0);
    r = ReOpenFile(h, access, share, flags);
    printf("reopen %s: ret %s err %lu", name, r == INVALID_HANDLE_VALUE ? "invalid" : r ? "handle" : "null", GetLastError());
    if (r != INVALID_HANDLE_VALUE && r) {
        LARGE_INTEGER pos = { 0 }, now;
        SetFilePointerEx(r, pos, &now, FILE_CURRENT);
        if (!(flags & FILE_FLAG_OVERLAPPED) && (access & GENERIC_READ))
            read_ok = ReadFile(r, buf, 5, &got, NULL);
        printf(" type %lu pos %lld read %d got %lu text %.5s same %d", GetFileType(r), now.QuadPart, read_ok, got, buf, r == h);
        CloseHandle(r);
    }
    printf("\n");
}

static void reopens(void)
{
    wchar_t path[MAX_PATH];
    HANDLE h, ro, excl, rd, wr, dir;
    DWORD done;
    GetTempPathW(MAX_PATH, path);
    wcscat(path, L"reopen2152.txt");
    h = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, "hello world", 11, &done, NULL);
    reopen_of("read", h, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    reopen_of("read-share-read", h, GENERIC_READ, FILE_SHARE_READ, 0);
    reopen_of("read-share-none", h, GENERIC_READ, 0, 0);
    reopen_of("readwrite", h, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    reopen_of("overlapped", h, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_FLAG_OVERLAPPED);
    reopen_of("attribute-normal", h, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_ATTRIBUTE_NORMAL);
    reopen_of("attribute-hidden", h, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_ATTRIBUTE_HIDDEN);
    reopen_of("flag-sequential", h, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_FLAG_SEQUENTIAL_SCAN);
    reopen_of("flag-write-through", h, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_FLAG_WRITE_THROUGH);
    reopen_of("access-zero", h, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    reopen_of("security-flags", h, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION);
    CloseHandle(h);
    ro = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    reopen_of("readonly-for-write", ro, GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    reopen_of("readonly-for-read", ro, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    CloseHandle(ro);
    excl = CreateFileW(path, GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
    reopen_of("exclusive", excl, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    CloseHandle(excl);
    reopen_of("invalid-handle", INVALID_HANDLE_VALUE, GENERIC_READ, FILE_SHARE_READ, 0);
    reopen_of("null-handle", NULL, GENERIC_READ, FILE_SHARE_READ, 0);
    reopen_of("bogus-handle", (HANDLE)(ULONG_PTR)0x1230, GENERIC_READ, FILE_SHARE_READ, 0);
    CreatePipe(&rd, &wr, NULL, 0);
    reopen_of("pipe-read-end", rd, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0);
    CloseHandle(rd);
    CloseHandle(wr);
    reopen_of("event", CreateEventW(NULL, TRUE, FALSE, NULL), GENERIC_READ, FILE_SHARE_READ, 0);
    GetTempPathW(MAX_PATH, path);
    dir = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    reopen_of("directory", dir, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, 0);
    reopen_of("directory-backup", dir, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, FILE_FLAG_BACKUP_SEMANTICS);
    CloseHandle(dir);
}

/* ── NtTerminateProcess ──────────────────────────────────────────────── */

static HANDLE start_child(const char *what)
{
    char cmd[MAX_PATH + 64], self[MAX_PATH];
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    GetModuleFileNameA(NULL, self, MAX_PATH);
    sprintf(cmd, "\"%s\" %s", self, what);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi))
        return NULL;
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

static DWORD WINAPI sleeper(void *p)
{
    (void)p;
    Sleep(INFINITE);
    return 0;
}

static void terminates(void)
{
    nt_terminate_fn term = (nt_terminate_fn)GetProcAddress(ntdll, "NtTerminateProcess");
    HANDLE child = start_child("child-sleep"), limited;
    DWORD code = 0;
    LONG status;
    Sleep(300);
    limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetProcessId(child));
    status = term(limited, 3);
    printf("ntterm limited-handle: status 0x%08lx\n", status);
    CloseHandle(limited);
    status = term(child, 3);
    WaitForSingleObject(child, 10000);
    GetExitCodeProcess(child, &code);
    printf("ntterm child: status 0x%08lx exit 0x%lx\n", status, code);
    status = term(child, 4);
    GetExitCodeProcess(child, &code);
    printf("ntterm child-again: status 0x%08lx exit 0x%lx\n", status, code);
    CloseHandle(child);
    status = term((HANDLE)(ULONG_PTR)0x1230, 3);
    printf("ntterm bogus-handle: status 0x%08lx\n", status);
    status = term(CreateEventW(NULL, TRUE, FALSE, NULL), 3);
    printf("ntterm event-handle: status 0x%08lx\n", status);
    child = start_child("child-null");
    WaitForSingleObject(child, 10000);
    GetExitCodeProcess(child, &code);
    printf("ntterm child-null: exit 0x%lx\n", code);
    CloseHandle(child);
    child = start_child("child-self");
    WaitForSingleObject(child, 10000);
    GetExitCodeProcess(child, &code);
    printf("ntterm child-self: exit 0x%lx\n", code);
    CloseHandle(child);
}

static int child(const char *what)
{
    nt_terminate_fn term = (nt_terminate_fn)GetProcAddress(ntdll, "NtTerminateProcess");
    if (!strcmp(what, "child-sleep")) {
        Sleep(30000);
        return 1;
    }
    if (!strcmp(what, "child-null")) {
        HANDLE t = CreateThread(NULL, 0, sleeper, NULL, 0, NULL);
        DWORD code = 0;
        LONG status;
        Sleep(100);
        status = term(NULL, 9);
        Sleep(100);
        GetExitCodeThread(t, &code);
        printf("ntterm in-child-null: status 0x%08lx other-thread-exit 0x%lx\n", status, code);
        fflush(stdout);
        return 4;
    }
    if (!strcmp(what, "child-self")) {
        term(GetCurrentProcess(), 5);
        return 6;
    }
    return 2;
}

/* ── NtCreateNamedPipeFile ───────────────────────────────────────────── */

static void init_name(USTR *u, const wchar_t *text)
{
    u->Buffer = (PWSTR)text;
    u->Length = (USHORT)(text ? wcslen(text) * 2 : 0);
    u->MaximumLength = u->Length;
}

static void pipe_line(const char *name, LONG status, IOSB *io, HANDLE h)
{
    printf("ntpipe %s: status 0x%08lx info 0x%Ix", name, status, io->Information);
    if (status >= 0 && h) {
        DWORD flags = 0, out = 0, in = 0, max = 0, state = 0, inst = 0;
        BOOL info = GetNamedPipeInfo(h, &flags, &out, &in, &max);
        BOOL st = GetNamedPipeHandleStateW(h, &state, &inst, NULL, NULL, NULL, 0);
        printf(" type %lu info %d flags 0x%lx out %lu in %lu max %lu state %d 0x%lx instances %lu", GetFileType(h), info, flags, out, in, max, st, state, inst);
    }
    printf("\n");
}

static void ntpipes(void)
{
    nt_open_file_fn open = (nt_open_file_fn)GetProcAddress(ntdll, "NtOpenFile");
    nt_create_pipe_fn create = (nt_create_pipe_fn)GetProcAddress(ntdll, "NtCreateNamedPipeFile");
    OBJATTR oa;
    USTR name, empty = { 0, 0, NULL };
    IOSB io;
    HANDLE fs = NULL, ours = NULL, theirs = NULL, named = NULL, second = NULL, client;
    LONG status;
    LARGE_INTEGER timeout;
    DWORD done = 0;
    char buf[8] = { 0 };
    timeout.QuadPart = -500000;
    memset(&oa, 0, sizeof oa);
    oa.Length = sizeof oa;
    init_name(&name, L"\\Device\\NamedPipe\\");
    oa.ObjectName = &name;
    memset(&io, 0x5A, sizeof io);
    status = open(&fs, SYNCHRONIZE | GENERIC_READ, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_SYNCHRONOUS_IO_NONALERT);
    printf("ntpipe open-fs: status 0x%08lx info 0x%Ix type %lu\n", status, io.Information, status >= 0 ? GetFileType(fs) : 99);
    {
        HANDLE fs2 = NULL;
        init_name(&name, L"\\Device\\NamedPipe");
        memset(&io, 0x5A, sizeof io);
        status = open(&fs2, SYNCHRONIZE | GENERIC_READ, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_SYNCHRONOUS_IO_NONALERT);
        printf("ntpipe open-fs-no-slash: status 0x%08lx info 0x%Ix\n", status, io.Information);
        if (status >= 0)
            CloseHandle(fs2);
    }
    /* Rust's std (child_pipe): an unnamed pipe in the pipe file system. */
    oa.ObjectName = &empty;
    oa.RootDirectory = fs;
    memset(&io, 0x5A, sizeof io);
    status = create(&ours, SYNCHRONIZE | GENERIC_READ, &oa, &io, FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 1, 65536, 65536, &timeout);
    pipe_line("rust-ours", status, &io, ours);
    oa.RootDirectory = ours;
    memset(&io, 0x5A, sizeof io);
    status = open(&theirs, SYNCHRONIZE | GENERIC_WRITE | FILE_READ_ATTRIBUTES, &oa, &io, 0, FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT);
    pipe_line("rust-theirs", status, &io, theirs);
    if (status >= 0) {
        BOOL w = WriteFile(theirs, "abc", 3, &done, NULL);
        OVERLAPPED ov = { 0 };
        BOOL r;
        ov.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
        r = ReadFile(ours, buf, 3, NULL, &ov);
        GetOverlappedResult(ours, &ov, &done, TRUE);
        printf("ntpipe rust-io: write %d read %d err %lu got %lu text %.3s\n", w, r, r ? 0 : GetLastError(), done, buf);
        {
            HANDLE third = NULL;
            memset(&io, 0x5A, sizeof io);
            status = open(&third, SYNCHRONIZE | GENERIC_WRITE, &oa, &io, 0, FILE_NON_DIRECTORY_FILE | FILE_SYNCHRONOUS_IO_NONALERT);
            printf("ntpipe rust-third-open: status 0x%08lx info 0x%Ix\n", status, io.Information);
            if (status >= 0)
                CloseHandle(third);
        }
        CloseHandle(theirs);
        memset(&io, 0x5A, sizeof io);
        r = ReadFile(ours, buf, 3, NULL, &ov);
        printf("ntpipe rust-after-close: read %d err %lu\n", r, r ? 0 : GetLastError());
    }
    CloseHandle(ours);
    /* A second unnamed one: each is its own. */
    oa.RootDirectory = fs;
    ours = NULL;
    status = create(&ours, SYNCHRONIZE | GENERIC_WRITE, &oa, &io, FILE_SHARE_READ, FILE_CREATE, 0, 0, 0, 0, 1, 4096, 4096, &timeout);
    pipe_line("rust-ours-write", status, &io, ours);
    if (status >= 0)
        CloseHandle(ours);
    /* Named, through \??\pipe\. */
    oa.RootDirectory = NULL;
    init_name(&name, L"\\??\\pipe\\otw2152");
    oa.ObjectName = &name;
    memset(&io, 0x5A, sizeof io);
    status = create(&named, SYNCHRONIZE | GENERIC_READ | GENERIC_WRITE, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_CREATE, FILE_SYNCHRONOUS_IO_NONALERT, 1, 1, 0, 2, 1024, 2048, &timeout);
    pipe_line("named-message", status, &io, named);
    memset(&io, 0x5A, sizeof io);
    status = create(&second, SYNCHRONIZE | GENERIC_READ | GENERIC_WRITE, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_CREATE, FILE_SYNCHRONOUS_IO_NONALERT, 1, 1, 0, 2, 1024, 2048, &timeout);
    pipe_line("named-second-create", status, &io, second);
    if (status >= 0)
        CloseHandle(second);
    memset(&io, 0x5A, sizeof io);
    status = create(&second, SYNCHRONIZE | GENERIC_READ | GENERIC_WRITE, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN_IF, FILE_SYNCHRONOUS_IO_NONALERT, 1, 1, 0, 2, 1024, 2048, &timeout);
    pipe_line("named-second-open-if", status, &io, second);
    if (status >= 0)
        CloseHandle(second);
    memset(&io, 0x5A, sizeof io);
    status = create(&second, SYNCHRONIZE | GENERIC_READ | GENERIC_WRITE, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN_IF, FILE_SYNCHRONOUS_IO_NONALERT, 1, 1, 0, 2, 1024, 2048, &timeout);
    pipe_line("named-third-over-max", status, &io, second);
    if (status >= 0)
        CloseHandle(second);
    client = CreateFileW(L"\\\\.\\pipe\\otw2152", GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    printf("ntpipe named-client: %s err %lu\n", client == INVALID_HANDLE_VALUE ? "invalid" : "handle", GetLastError());
    if (client != INVALID_HANDLE_VALUE) {
        DWORD mode = PIPE_READMODE_MESSAGE;
        BOOL w = WriteFile(client, "xyz", 3, &done, NULL);
        BOOL r = ReadFile(named, buf, 8, &done, NULL);
        printf("ntpipe named-io: write %d read %d got %lu setmode %d\n", w, r, done, SetNamedPipeHandleState(client, &mode, NULL, NULL));
        CloseHandle(client);
    }
    CloseHandle(named);
    memset(&io, 0x5A, sizeof io);
    status = create(&second, SYNCHRONIZE | GENERIC_READ, &oa, &io, FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_OPEN, 0, 0, 0, 0, 1, 0, 0, &timeout);
    pipe_line("named-open-gone", status, &io, second);
    if (status >= 0)
        CloseHandle(second);
    /* Bad parameters. */
    init_name(&name, L"\\??\\pipe\\otw2152b");
#define BAD(label, share, disp, opts, type, rmode, cmode, max)                                                           \
    do {                                                                                                                 \
        HANDLE x = NULL;                                                                                                 \
        memset(&io, 0x5A, sizeof io);                                                                                    \
        status = create(&x, SYNCHRONIZE | GENERIC_READ, &oa, &io, share, disp, opts, type, rmode, cmode, max, 0, 0, &timeout); \
        pipe_line(label, status, &io, x);                                                                                \
        if (status >= 0)                                                                                                 \
            CloseHandle(x);                                                                                              \
    } while (0)
    BAD("bad-type-2", FILE_SHARE_WRITE, FILE_CREATE, 0, 2, 0, 0, 1);
    BAD("bad-readmode-message-of-bytes", FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 1, 0, 1);
    BAD("bad-readmode-2", FILE_SHARE_WRITE, FILE_CREATE, 0, 1, 2, 0, 1);
    BAD("bad-completion-2", FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 2, 1);
    BAD("max-0", FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 0);
    BAD("max-unlimited", FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 0xFFFFFFFF);
    BAD("disposition-supersede", FILE_SHARE_WRITE, FILE_SUPERSEDE, 0, 0, 0, 0, 1);
    BAD("disposition-overwrite", FILE_SHARE_WRITE, FILE_OVERWRITE_IF, 0, 0, 0, 0, 1);
    BAD("disposition-open-missing", FILE_SHARE_WRITE, FILE_OPEN, 0, 0, 0, 0, 1);
    BAD("share-0", 0, FILE_CREATE, 0, 0, 0, 0, 1);
    BAD("share-delete", FILE_SHARE_DELETE, FILE_CREATE, 0, 0, 0, 0, 1);
    BAD("share-read-write", FILE_SHARE_READ | FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 1);
    BAD("options-directory", FILE_SHARE_WRITE, FILE_CREATE, FILE_DIRECTORY_FILE, 0, 0, 0, 1);
    BAD("nonblocking", FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 1, 1);
    {
        HANDLE x = NULL;
        memset(&io, 0x5A, sizeof io);
        status = create(&x, SYNCHRONIZE | GENERIC_READ, &oa, &io, FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 1, 0, 0, NULL);
        pipe_line("timeout-null", status, &io, x);
        if (status >= 0)
            CloseHandle(x);
        init_name(&name, L"\\??\\C:\\otw2152pipe");
        memset(&io, 0x5A, sizeof io);
        status = create(&x, SYNCHRONIZE | GENERIC_READ, &oa, &io, FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 1, 0, 0, &timeout);
        pipe_line("not-pipe-fs", status, &io, x);
        if (status >= 0)
            CloseHandle(x);
        oa.ObjectName = NULL;
        memset(&io, 0x5A, sizeof io);
        status = create(&x, SYNCHRONIZE | GENERIC_READ, &oa, &io, FILE_SHARE_WRITE, FILE_CREATE, 0, 0, 0, 0, 1, 0, 0, &timeout);
        pipe_line("no-name-no-root", status, &io, x);
        if (status >= 0)
            CloseHandle(x);
    }
    CloseHandle(fs);
}

/* ── SetSecurityDescriptorControl ────────────────────────────────────── */

static void sdcontrol(void)
{
    SECURITY_DESCRIPTOR sd;
    SECURITY_DESCRIPTOR_CONTROL control;
    DWORD revision, bit;
    BOOL ok;
    for (bit = 0; bit < 16; bit++) {
        SECURITY_DESCRIPTOR_CONTROL m = (SECURITY_DESCRIPTOR_CONTROL)(1u << bit);
        InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION);
        SetLastError(0);
        ok = SetSecurityDescriptorControl(&sd, m, m);
        GetSecurityDescriptorControl(&sd, &control, &revision);
        printf("sdcontrol set-bit-%lu: ret %d err %lu control 0x%x\n", bit, ok, GetLastError(), control);
        SetLastError(0);
        ok = SetSecurityDescriptorControl(&sd, m, 0);
        GetSecurityDescriptorControl(&sd, &control, &revision);
        printf("sdcontrol clear-bit-%lu: ret %d err %lu control 0x%x\n", bit, ok, GetLastError(), control);
    }
    InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION);
    SetLastError(0);
    ok = SetSecurityDescriptorControl(&sd, SE_DACL_PROTECTED | SE_SACL_PROTECTED, SE_DACL_PROTECTED);
    GetSecurityDescriptorControl(&sd, &control, &revision);
    printf("sdcontrol mask-two-set-one: ret %d err %lu control 0x%x\n", ok, GetLastError(), control);
    SetLastError(0);
    ok = SetSecurityDescriptorControl(&sd, 0, SE_SACL_PROTECTED);
    GetSecurityDescriptorControl(&sd, &control, &revision);
    printf("sdcontrol mask-zero-bits-set: ret %d err %lu control 0x%x\n", ok, GetLastError(), control);
    SetLastError(0);
    ok = SetSecurityDescriptorControl(&sd, SE_DACL_PROTECTED | SE_DACL_PRESENT, SE_DACL_PROTECTED);
    GetSecurityDescriptorControl(&sd, &control, &revision);
    printf("sdcontrol mask-with-present: ret %d err %lu control 0x%x\n", ok, GetLastError(), control);
    SetLastError(0);
    ok = SetSecurityDescriptorControl(&sd, 0x7F00, 0x7F00);
    GetSecurityDescriptorControl(&sd, &control, &revision);
    printf("sdcontrol all-settable: ret %d err %lu control 0x%x\n", ok, GetLastError(), control);
    {
        BYTE rel[256];
        DWORD len = sizeof rel;
        InitializeSecurityDescriptor(&sd, SECURITY_DESCRIPTOR_REVISION);
        MakeSelfRelativeSD(&sd, rel, &len);
        SetLastError(0);
        ok = SetSecurityDescriptorControl(rel, SE_DACL_PROTECTED, SE_DACL_PROTECTED);
        GetSecurityDescriptorControl(rel, &control, &revision);
        printf("sdcontrol self-relative: ret %d err %lu control 0x%x\n", ok, GetLastError(), control);
    }
    memset(&sd, 0, sizeof sd);
    SetLastError(0);
    ok = SetSecurityDescriptorControl(&sd, SE_DACL_PROTECTED, SE_DACL_PROTECTED);
    printf("sdcontrol revision-0: ret %d err %lu control 0x%x\n", ok, GetLastError(), *(USHORT *)((BYTE *)&sd + 2));
    memset(&sd, 0, sizeof sd);
    sd.Revision = 2;
    SetLastError(0);
    ok = SetSecurityDescriptorControl(&sd, SE_DACL_PROTECTED, SE_DACL_PROTECTED);
    printf("sdcontrol revision-2: ret %d err %lu control 0x%x\n", ok, GetLastError(), *(USHORT *)((BYTE *)&sd + 2));
}

/* ── CertVerifyTimeValidity ──────────────────────────────────────────── */

static void certtime(void)
{
    CERT_INFO info;
    ULARGE_INTEGER t0, t1, t;
    FILETIME ft;
    static const LONGLONG deltas[] = { -1, 0, 1 };
    int i;
    memset(&info, 0, sizeof info);
    t0.QuadPart = 132000000000000000ULL;
    t1.QuadPart = 133000000000000000ULL;
    info.NotBefore.dwLowDateTime = t0.LowPart;
    info.NotBefore.dwHighDateTime = t0.HighPart;
    info.NotAfter.dwLowDateTime = t1.LowPart;
    info.NotAfter.dwHighDateTime = t1.HighPart;
    for (i = 0; i < 3; i++) {
        t.QuadPart = t0.QuadPart + deltas[i];
        ft.dwLowDateTime = t.LowPart;
        ft.dwHighDateTime = t.HighPart;
        SetLastError(0);
        printf("certtime notbefore%+lld: %ld err %lu\n", deltas[i], CertVerifyTimeValidity(&ft, &info), GetLastError());
        t.QuadPart = t1.QuadPart + deltas[i];
        ft.dwLowDateTime = t.LowPart;
        ft.dwHighDateTime = t.HighPart;
        printf("certtime notafter%+lld: %ld\n", deltas[i], CertVerifyTimeValidity(&ft, &info));
    }
    printf("certtime now-in-2019-2022: %ld\n", CertVerifyTimeValidity(NULL, &info));
    info.NotAfter.dwHighDateTime = 0x7FFFFFFF;
    printf("certtime now-before-far-end: %ld\n", CertVerifyTimeValidity(NULL, &info));
    info.NotBefore.dwHighDateTime = 0x7FFFFFF0;
    printf("certtime now-before-far-start: %ld\n", CertVerifyTimeValidity(NULL, &info));
    info.NotBefore = info.NotAfter;
    ft = info.NotBefore;
    printf("certtime equal-bounds-at: %ld\n", CertVerifyTimeValidity(&ft, &info));
    info.NotBefore.dwHighDateTime = 0x7FFFFFFF;
    info.NotAfter.dwHighDateTime = 0x10;
    ft.dwHighDateTime = 0x1000;
    printf("certtime reversed-bounds-between: %ld\n", CertVerifyTimeValidity(&ft, &info));
}

/* ── RtlDllShutdownInProgress, the PEB lock ──────────────────────────── */

static void cs_line(const char *name, RTL_CRITICAL_SECTION *cs)
{
    printf("rtl %s: lockcount %ld recursion %ld owner-is-me %d owner-null %d\n", name, cs->LockCount, cs->RecursionCount,
           (DWORD)(ULONG_PTR)cs->OwningThread == GetCurrentThreadId(), cs->OwningThread == NULL);
}

static void rtls(void)
{
    rtl_shutdown_fn shutdown = (rtl_shutdown_fn)GetProcAddress(ntdll, "RtlDllShutdownInProgress");
    rtl_peb_lock_fn acquire = (rtl_peb_lock_fn)GetProcAddress(ntdll, "RtlAcquirePebLock");
    rtl_peb_lock_fn release = (rtl_peb_lock_fn)GetProcAddress(ntdll, "RtlReleasePebLock");
    char *peb = *(char **)((char *)NtCurrentTeb() + PEB_OFF);
    RTL_CRITICAL_SECTION *lock = *(RTL_CRITICAL_SECTION **)(peb + FASTPEBLOCK_OFF);
    printf("rtl shutdown: %d\n", shutdown ? shutdown() : -1);
    printf("rtl fastpeblock: %s in %s inside-peb %d\n", lock ? "set" : "null", where(lock), (char *)lock >= peb && (char *)lock < peb + 0x1000);
    if (!lock || !acquire || !release)
        return;
    cs_line("before", lock);
    acquire();
    cs_line("held", lock);
    acquire();
    cs_line("held-twice", lock);
    release();
    release();
    cs_line("after", lock);
    printf("rtl tryenter: %d\n", TryEnterCriticalSection(lock));
    cs_line("tryentered", lock);
    LeaveCriticalSection(lock);
}

/* ── VirtualAlloc2FromApp, NtAllocateVirtualMemoryEx ─────────────────── */

static void va_line(const char *name, void *p, DWORD err)
{
    MEMORY_BASIC_INFORMATION mbi;
    memset(&mbi, 0, sizeof mbi);
    if (p)
        VirtualQuery(p, &mbi, sizeof mbi);
    printf("va2 %s: ret %s err %lu %%64k %Iu region 0x%Ix state 0x%lx protect 0x%lx\n", name, p ? "ptr" : "null", err,
           (ULONG_PTR)p % 0x10000, mbi.RegionSize, mbi.State, mbi.Protect);
}

static void va2s(void)
{
    va2_app_fn fromapp = (va2_app_fn)GetProcAddress(GetModuleHandleW(L"kernelbase.dll"), "VirtualAlloc2FromApp");
    nt_alloc_ex_fn ntex = (nt_alloc_ex_fn)GetProcAddress(ntdll, "NtAllocateVirtualMemoryEx");
    MEM_ADDRESS_REQUIREMENTS req;
    MEM_EXTENDED_PARAMETER param;
    void *p;
    SIZE_T size;
    LONG status;
    printf("va2 exports: fromapp %d kernel32-fromapp %d ntex %d\n", fromapp != NULL,
           GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "VirtualAlloc2FromApp") != NULL, ntex != NULL);
    if (fromapp) {
        SetLastError(0);
        p = fromapp(NULL, NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 0);
        va_line("fromapp-rw", p, GetLastError());
        SetLastError(0);
        p = fromapp(GetCurrentProcess(), NULL, 0x3000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 0);
        va_line("fromapp-current-process", p, GetLastError());
        SetLastError(0);
        p = fromapp(NULL, NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE, NULL, 0);
        va_line("fromapp-rwx", p, GetLastError());
        SetLastError(0);
        p = fromapp(NULL, NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READ, NULL, 0);
        va_line("fromapp-rx", p, GetLastError());
        SetLastError(0);
        p = fromapp(NULL, NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE, NULL, 0);
        va_line("fromapp-x", p, GetLastError());
        SetLastError(0);
        p = fromapp(NULL, NULL, 0, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 0);
        va_line("fromapp-size-0", p, GetLastError());
        memset(&req, 0, sizeof req);
        req.Alignment = 0x100000;
        memset(&param, 0, sizeof param);
        param.Type = MemExtendedParameterAddressRequirements;
        param.Pointer = &req;
        SetLastError(0);
        p = fromapp(NULL, NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, &param, 1);
        va_line("fromapp-aligned", p, GetLastError());
        printf("va2 fromapp-aligned-1m: %d\n", ((ULONG_PTR)p % 0x100000) == 0);
        p = fromapp((HANDLE)(ULONG_PTR)0x1230, NULL, 0x10000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 0);
        va_line("fromapp-bogus-process", p, GetLastError());
    }
    if (ntex) {
        p = NULL;
        size = 0x1234;
        status = ntex(GetCurrentProcess(), &p, &size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 0);
        printf("va2 ntex-rw: status 0x%08lx size 0x%Ix\n", status, size);
        va_line("ntex-rw", p, 0);
        p = NULL;
        size = 0x10000;
        req.Alignment = 0x100000;
        status = ntex(GetCurrentProcess(), &p, &size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, &param, 1);
        printf("va2 ntex-aligned: status 0x%08lx size 0x%Ix aligned %d\n", status, size, ((ULONG_PTR)p % 0x100000) == 0);
        p = NULL;
        size = 0;
        status = ntex(GetCurrentProcess(), &p, &size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 0);
        printf("va2 ntex-size-0: status 0x%08lx\n", status);
        p = NULL;
        size = 0x10000;
        status = ntex(GetCurrentProcess(), &p, &size, MEM_RESERVE | MEM_COMMIT, 0, NULL, 0);
        printf("va2 ntex-protect-0: status 0x%08lx\n", status);
        p = NULL;
        size = 0x10000;
        status = ntex(GetCurrentProcess(), &p, &size, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE, NULL, 0);
        printf("va2 ntex-rwx: status 0x%08lx\n", status);
        p = NULL;
        size = 0x10000;
        status = ntex((HANDLE)(ULONG_PTR)0x1230, &p, &size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 0);
        printf("va2 ntex-bogus-process: status 0x%08lx\n", status);
        p = NULL;
        size = 0x10000;
        status = ntex(GetCurrentProcess(), &p, &size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, &param, 0);
        printf("va2 ntex-params-count-0: status 0x%08lx\n", status);
        p = NULL;
        size = 0x10000;
        status = ntex(GetCurrentProcess(), &p, &size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE, NULL, 1);
        printf("va2 ntex-null-params-count-1: status 0x%08lx\n", status);
        p = NULL;
        size = 0x10000;
        status = ntex(GetCurrentProcess(), &p, &size, 0x80000000 | MEM_RESERVE, PAGE_READWRITE, NULL, 0);
        printf("va2 ntex-bad-type: status 0x%08lx\n", status);
    }
}

/* ── The facilities OTW has not got ──────────────────────────────────── */

static const GUID iid_device = { 0x189819f1, 0x1db6, 0x4b57, { 0xbe, 0x54, 0x18, 0x21, 0x33, 0x9b, 0x85, 0xf7 } };
static const GUID iid_bogus = { 0x12345678, 0x1234, 0x1234, { 1, 2, 3, 4, 5, 6, 7, 8 } };

static void d3d12(void)
{
    HMODULE m = LoadLibraryW(L"d3d12.dll");
    d3d12_create_fn create = m ? (d3d12_create_fn)GetProcAddress(m, "D3D12CreateDevice") : NULL;
    void *dev = (void *)1;
    printf("d3d12 load: %d %d\n", m != NULL, create != NULL);
    if (!create)
        return;
    printf("d3d12 check-11_0: 0x%08lx\n", create(NULL, 0xb000, &iid_device, NULL));
    printf("d3d12 create-11_0: 0x%08lx dev %s\n", create(NULL, 0xb000, &iid_device, &dev), dev == NULL ? "null" : dev == (void *)1 ? "untouched" : "set");
    dev = (void *)1;
    printf("d3d12 create-12_0: 0x%08lx dev %s\n", create(NULL, 0xc000, &iid_device, &dev), dev == NULL ? "null" : dev == (void *)1 ? "untouched" : "set");
    dev = (void *)1;
    printf("d3d12 create-9_1: 0x%08lx dev %s\n", create(NULL, 0x9100, &iid_device, &dev), dev == NULL ? "null" : dev == (void *)1 ? "untouched" : "set");
    dev = (void *)1;
    printf("d3d12 create-level-0: 0x%08lx dev %s\n", create(NULL, 0, &iid_device, &dev), dev == NULL ? "null" : dev == (void *)1 ? "untouched" : "set");
    dev = (void *)1;
    printf("d3d12 create-bogus-iid: 0x%08lx dev %s\n", create(NULL, 0xb000, &iid_bogus, &dev), dev == NULL ? "null" : dev == (void *)1 ? "untouched" : "set");
}

static void WINAPI on_event(PEVENT_RECORD r)
{
    (void)r;
}

static void etw(void)
{
    EVENT_TRACE_LOGFILEW log;
    TRACEHANDLE h;
    ULONG status;
    memset(&log, 0, sizeof log);
    log.LogFileName = L"C:\\no-such-2152.etl";
    log.ProcessTraceMode = PROCESS_TRACE_MODE_EVENT_RECORD;
    log.EventRecordCallback = on_event;
    SetLastError(0);
    h = OpenTraceW(&log);
    printf("etw open-missing-file: handle 0x%llx err %lu\n", (unsigned long long)h, GetLastError());
    memset(&log, 0, sizeof log);
    log.LoggerName = L"NoSuchSession2152";
    log.ProcessTraceMode = PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_REAL_TIME;
    log.EventRecordCallback = on_event;
    SetLastError(0);
    h = OpenTraceW(&log);
    printf("etw open-missing-session: handle %s err %lu\n", h == INVALID_PROCESSTRACE_HANDLE ? "invalid" : "valid", GetLastError());
    if (h != INVALID_PROCESSTRACE_HANDLE) {
        SetLastError(0);
        status = ProcessTrace(&h, 1, NULL, NULL);
        printf("etw process-missing-session: %lu err %lu\n", status, GetLastError());
        printf("etw close-missing-session: %lu\n", CloseTrace(h));
        printf("etw close-again: %lu\n", CloseTrace(h));
    }
    memset(&log, 0, sizeof log);
    SetLastError(0);
    h = OpenTraceW(&log);
    printf("etw open-no-name: handle %s err %lu\n", h == INVALID_PROCESSTRACE_HANDLE ? "invalid" : "valid", GetLastError());
    SetLastError(0);
    h = OpenTraceW(NULL);
    printf("etw open-null: handle %s err %lu\n", h == INVALID_PROCESSTRACE_HANDLE ? "invalid" : "valid", GetLastError());
    h = INVALID_PROCESSTRACE_HANDLE;
    SetLastError(0);
    status = ProcessTrace(&h, 1, NULL, NULL);
    printf("etw process-invalid: %lu err %lu\n", status, GetLastError());
    {
        /* A file that is there but no log; more handles than a call takes. */
        HANDLE f = CreateFileW(L"not-a-log-2152.etl", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        DWORD wrote = 0;
        TRACEHANDLE many[65];
        WriteFile(f, "not a log", 9, &wrote, NULL);
        CloseHandle(f);
        memset(&log, 0, sizeof log);
        log.LogFileName = L"not-a-log-2152.etl";
        log.ProcessTraceMode = PROCESS_TRACE_MODE_EVENT_RECORD;
        log.EventRecordCallback = on_event;
        SetLastError(0);
        h = OpenTraceW(&log);
        printf("etw open-not-a-log: handle %s err %lu\n", h == INVALID_PROCESSTRACE_HANDLE ? "invalid" : "valid", GetLastError());
        if (h != INVALID_PROCESSTRACE_HANDLE)
            CloseTrace(h);
        DeleteFileW(L"not-a-log-2152.etl");
        memset(many, 0x12, sizeof many);
        printf("etw process-count-65: %lu\n", ProcessTrace(many, 65, NULL, NULL));
        memset(&log, 0, sizeof log);
        log.LoggerName = L"NoSuchSession2152";
        log.ProcessTraceMode = PROCESS_TRACE_MODE_EVENT_RECORD;
        SetLastError(0);
        h = OpenTraceW(&log);
        printf("etw open-session-not-real-time: handle %s err %lu\n", h == INVALID_PROCESSTRACE_HANDLE ? "invalid" : "valid", GetLastError());
        if (h != INVALID_PROCESSTRACE_HANDLE)
            CloseTrace(h);
    }
    h = 0x1234;
    printf("etw process-bogus: %lu\n", ProcessTrace(&h, 1, NULL, NULL));
    printf("etw process-count-0: %lu\n", ProcessTrace(&h, 0, NULL, NULL));
    printf("etw process-null: %lu\n", ProcessTrace(NULL, 1, NULL, NULL));
    printf("etw close-invalid: %lu\n", CloseTrace(INVALID_PROCESSTRACE_HANDLE));
    printf("etw close-bogus: %lu\n", CloseTrace(0x1234));
    printf("etw close-zero: %lu\n", CloseTrace(0));
}

static void tdh(void)
{
    EVENT_RECORD r;
    ULONG size = 0x1234;
    BYTE buf[256];
    memset(&r, 0, sizeof r);
    printf("tdh zero-record-size: %lu size 0x%lx\n", TdhGetEventInformation(&r, 0, NULL, NULL, &size), size);
    size = sizeof buf;
    printf("tdh zero-record-buffer: %lu size 0x%lx\n", TdhGetEventInformation(&r, 0, NULL, (PTRACE_EVENT_INFO)buf, &size), size);
    size = 0x1234;
    printf("tdh null-record: %lu size 0x%lx\n", TdhGetEventInformation(NULL, 0, NULL, NULL, &size), size);
    printf("tdh null-size: %lu\n", TdhGetEventInformation(&r, 0, NULL, NULL, NULL));
    r.EventHeader.ProviderId = iid_bogus;
    r.EventHeader.EventDescriptor.Id = 1;
    size = 0;
    printf("tdh bogus-provider: %lu size 0x%lx\n", TdhGetEventInformation(&r, 0, NULL, NULL, &size), size);
    size = 0;
    printf("tdh context-count-1-null: %lu\n", TdhGetEventInformation(&r, 1, NULL, NULL, &size));
}

static void pss(void)
{
    HPSS snap = NULL, snap2 = NULL;
    HPSSWALK marker = NULL;
    DWORD r;
    BYTE buf[1024];
    int n = 0;
    r = PssCaptureSnapshot(GetCurrentProcess(), PSS_CAPTURE_NONE, 0, &snap);
    printf("pss capture-none: %lu snap %s\n", r, snap ? "set" : "null");
    r = PssWalkMarkerCreate(NULL, &marker);
    printf("pss marker-create: %lu marker %s\n", r, marker ? "set" : "null");
    r = PssWalkSnapshot(snap, PSS_WALK_THREADS, marker, buf, sizeof buf);
    printf("pss walk-threads-none: %lu\n", r);
    r = PssWalkSnapshot(snap, PSS_WALK_HANDLES, marker, buf, sizeof buf);
    printf("pss walk-handles-none: %lu\n", r);
    r = PssWalkSnapshot(snap, PSS_WALK_VA_SPACE, marker, buf, sizeof buf);
    printf("pss walk-va-none: %lu\n", r);
    r = PssWalkSnapshot(snap, PSS_WALK_AUXILIARY_PAGES, marker, buf, sizeof buf);
    printf("pss walk-aux-none: %lu\n", r);
    r = PssWalkSnapshot(snap, (PSS_WALK_INFORMATION_CLASS)9, marker, buf, sizeof buf);
    printf("pss walk-class-9: %lu\n", r);
    printf("pss sizes: aux 0x%Ix va 0x%Ix handle 0x%Ix thread 0x%Ix\n", sizeof(PSS_AUXILIARY_PAGE_ENTRY), sizeof(PSS_VA_SPACE_ENTRY),
           sizeof(PSS_HANDLE_ENTRY), sizeof(PSS_THREAD_ENTRY));
    printf("pss walk-threads-none-exact: %lu\n", PssWalkSnapshot(snap, PSS_WALK_THREADS, marker, buf, sizeof(PSS_THREAD_ENTRY)));
    printf("pss walk-handles-none-exact: %lu\n", PssWalkSnapshot(snap, PSS_WALK_HANDLES, marker, buf, sizeof(PSS_HANDLE_ENTRY)));
    printf("pss walk-va-none-exact: %lu\n", PssWalkSnapshot(snap, PSS_WALK_VA_SPACE, marker, buf, sizeof(PSS_VA_SPACE_ENTRY)));
    printf("pss walk-aux-none-exact: %lu\n", PssWalkSnapshot(snap, PSS_WALK_AUXILIARY_PAGES, marker, buf, sizeof(PSS_AUXILIARY_PAGE_ENTRY)));
    printf("pss walk-threads-none-bigger: %lu\n", PssWalkSnapshot(snap, PSS_WALK_THREADS, marker, buf, sizeof(PSS_THREAD_ENTRY) + 8));
    r = PssQuerySnapshot(snap, PSS_QUERY_PROCESS_INFORMATION, buf, sizeof(PSS_PROCESS_INFORMATION));
    printf("pss query-process-none: %lu pid-is-me %d\n", r, ((PSS_PROCESS_INFORMATION *)buf)->ProcessId == GetCurrentProcessId());
    r = PssQuerySnapshot(snap, PSS_QUERY_THREAD_INFORMATION, buf, sizeof(PSS_THREAD_INFORMATION));
    printf("pss query-thread-none: %lu\n", r);
    printf("pss free: %lu\n", PssFreeSnapshot(GetCurrentProcess(), snap));
    r = PssCaptureSnapshot(GetCurrentProcess(), PSS_CAPTURE_THREADS, 0, &snap2);
    printf("pss capture-threads: %lu\n", r);
    if (!r) {
        PssWalkMarkerSeekToBeginning(marker);
        while ((r = PssWalkSnapshot(snap2, PSS_WALK_THREADS, marker, buf, sizeof(PSS_THREAD_ENTRY))) == 0)
            n++;
        printf("pss walk-threads: entries %d end %lu\n", n, r);
        PssWalkMarkerSeekToBeginning(marker);
        r = PssWalkSnapshot(snap2, PSS_WALK_THREADS, marker, buf, 8);
        printf("pss walk-threads-small: %lu\n", r);
        /* (A NULL buffer faults: round 1.) */
        printf("pss free-threads: %lu\n", PssFreeSnapshot(GetCurrentProcess(), snap2));
    }
    printf("pss marker-free: %lu\n", PssWalkMarkerFree(marker));
    __try {
        printf("pss free-bogus: %lu\n", PssFreeSnapshot(GetCurrentProcess(), (HPSS)(ULONG_PTR)0x1230));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("pss free-bogus: exception 0x%08lx\n", GetExceptionCode());
    }
    __try {
        printf("pss marker-free-bogus: %lu\n", PssWalkMarkerFree((HPSSWALK)(ULONG_PTR)0x1230));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("pss marker-free-bogus: exception 0x%08lx\n", GetExceptionCode());
    }
    {
        HPSS s = NULL;
        r = PssCaptureSnapshot(GetCurrentProcess(), PSS_CAPTURE_HANDLES, 0, &s);
        printf("pss capture-handles: %lu\n", r);
        if (!r)
            PssFreeSnapshot(GetCurrentProcess(), s);
        r = PssCaptureSnapshot(GetCurrentProcess(), PSS_CAPTURE_VA_CLONE, 0, &s);
        printf("pss capture-va-clone: %lu\n", r);
        if (!r)
            PssFreeSnapshot(GetCurrentProcess(), s);
    }
    snap = NULL;
    r = PssCaptureSnapshot((HANDLE)(ULONG_PTR)0x1230, PSS_CAPTURE_NONE, 0, &snap);
    printf("pss capture-bogus-process: %lu snap %s\n", r, snap ? "set" : "null");
    r = PssCaptureSnapshot(GetCurrentProcess(), PSS_CAPTURE_NONE, 0, NULL);
    printf("pss capture-null-out: %lu\n", r);
    r = PssWalkMarkerCreate(NULL, NULL);
    printf("pss marker-create-null: %lu\n", r);
}

static void crypto(void)
{
    HCRYPTPROV prov = 0;
    HCRYPTHASH hash = 0, md5 = 0;
    BYTE value[64], back[64];
    DWORD len, i;
    BOOL ok;
    NTSTATUS st;
    BCRYPT_ALG_HANDLE aes = NULL, ecdh = NULL;
    BCRYPT_KEY_HANDLE key = NULL, pair = NULL;
    BYTE secret[16] = { 1 };
    SECURITY_STATUS ss;
    for (i = 0; i < 64; i++)
        value[i] = (BYTE)i;
    CryptAcquireContextW(&prov, NULL, NULL, PROV_RSA_AES, CRYPT_VERIFYCONTEXT);
    CryptCreateHash(prov, CALG_SHA_256, 0, 0, &hash);
    SetLastError(0);
    ok = CryptSetHashParam(hash, HP_HASHVAL, value, 0);
    printf("crypt sethash-hashval: ret %d err 0x%lx\n", ok, GetLastError());
    len = sizeof back;
    memset(back, 0, sizeof back);
    ok = CryptGetHashParam(hash, HP_HASHVAL, back, &len, 0);
    printf("crypt gethash-after-set: ret %d len %lu same %d\n", ok, len, !memcmp(back, value, 32));
    SetLastError(0);
    ok = CryptHashData(hash, value, 4, 0);
    printf("crypt hashdata-after-set: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(hash, HP_HASHVAL, value, 0);
    printf("crypt sethash-again: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(hash, 0x99, value, 0);
    printf("crypt sethash-param-99: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(hash, HP_HASHVAL, value, 1);
    printf("crypt sethash-flags-1: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(hash, HP_HMAC_INFO, value, 0);
    printf("crypt sethash-hmac-info: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(hash, HP_HASHSIZE, value, 0);
    printf("crypt sethash-hashsize: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(hash, HP_ALGID, value, 0);
    printf("crypt sethash-algid: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(0, HP_HASHVAL, value, 0);
    printf("crypt sethash-null-hash: ret %d err 0x%lx\n", ok, GetLastError());
    SetLastError(0);
    ok = CryptSetHashParam(hash, HP_HASHVAL, NULL, 0);
    printf("crypt sethash-null-data: ret %d err 0x%lx\n", ok, GetLastError());
    CryptCreateHash(prov, CALG_MD5, 0, 0, &md5);
    CryptHashData(md5, value, 4, 0);
    SetLastError(0);
    ok = CryptSetHashParam(md5, HP_HASHVAL, value, 0);
    len = sizeof back;
    CryptGetHashParam(md5, HP_HASHVAL, back, &len, 0);
    printf("crypt sethash-after-data: ret %d err 0x%lx len %lu same %d\n", ok, GetLastError(), len, !memcmp(back, value, 16));
    len = sizeof back;
    SetLastError(0);
    ok = CryptSignHashW(hash, AT_SIGNATURE, NULL, 0, NULL, &len);
    printf("crypt sign-signature: ret %d err 0x%lx len %lu\n", ok, GetLastError(), len);
    len = sizeof back;
    SetLastError(0);
    ok = CryptSignHashW(hash, AT_KEYEXCHANGE, NULL, 0, back, &len);
    printf("crypt sign-keyexchange: ret %d err 0x%lx len %lu\n", ok, GetLastError(), len);
    len = sizeof back;
    SetLastError(0);
    ok = CryptSignHashW(hash, 7, NULL, 0, back, &len);
    printf("crypt sign-spec-7: ret %d err 0x%lx\n", ok, GetLastError());
    len = sizeof back;
    SetLastError(0);
    ok = CryptSignHashW(hash, AT_SIGNATURE, L"desc", 0, back, &len);
    printf("crypt sign-description: ret %d err 0x%lx\n", ok, GetLastError());
    len = sizeof back;
    SetLastError(0);
    ok = CryptSignHashW(hash, AT_SIGNATURE, NULL, 0x80, back, &len);
    printf("crypt sign-flags-80: ret %d err 0x%lx\n", ok, GetLastError());
    len = sizeof back;
    SetLastError(0);
    ok = CryptSignHashW(0, AT_SIGNATURE, NULL, 0, back, &len);
    printf("crypt sign-null-hash: ret %d err 0x%lx\n", ok, GetLastError());
    CryptDestroyHash(hash);
    CryptDestroyHash(md5);
    CryptReleaseContext(prov, 0);
    {
        HCRYPTPROV p2 = 0;
        HCRYPTHASH h2 = 0;
        if (CryptAcquireContextW(&p2, NULL, NULL, PROV_RSA_FULL, CRYPT_VERIFYCONTEXT)) {
            CryptCreateHash(p2, CALG_SHA1, 0, 0, &h2);
            len = sizeof back;
            SetLastError(0);
            ok = CryptSignHashW(h2, AT_SIGNATURE, NULL, 0, back, &len);
            printf("crypt sign-rsa-full: ret %d err 0x%lx\n", ok, GetLastError());
            CryptDestroyHash(h2);
            CryptReleaseContext(p2, 0);
        }
    }
    __try {
        ss = NCryptFreeObject(0);
        printf("ncrypt free-zero: 0x%08lx\n", ss);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("ncrypt free-zero: exception 0x%08lx\n", GetExceptionCode());
    }
    __try {
        ss = NCryptFreeObject((NCRYPT_HANDLE)0x1234);
        printf("ncrypt free-bogus: 0x%08lx\n", ss);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("ncrypt free-bogus: exception 0x%08lx\n", GetExceptionCode());
    }
    __try {
        len = 0;
        ss = NCryptSignHash(0, NULL, value, 32, NULL, 0, &len, 0);
        printf("ncrypt sign-zero: 0x%08lx len %lu\n", ss, len);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("ncrypt sign-zero: exception 0x%08lx\n", GetExceptionCode());
    }
    __try {
        len = 0;
        ss = NCryptSignHash((NCRYPT_KEY_HANDLE)0x1234, NULL, value, 32, NULL, 0, &len, 0);
        printf("ncrypt sign-bogus: 0x%08lx len %lu\n", ss, len);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("ncrypt sign-bogus: exception 0x%08lx\n", GetExceptionCode());
    }
    {
        NCRYPT_PROV_HANDLE ksp = 0;
        ss = NCryptOpenStorageProvider(&ksp, MS_KEY_STORAGE_PROVIDER, 0);
        printf("ncrypt open-ksp: 0x%08lx\n", ss);
        if (!ss) {
            len = 0;
            ss = NCryptSignHash((NCRYPT_KEY_HANDLE)ksp, NULL, value, 32, NULL, 0, &len, 0);
            printf("ncrypt sign-provider-handle: 0x%08lx\n", ss);
            printf("ncrypt free-ksp: 0x%08lx\n", NCryptFreeObject(ksp));
        }
    }
    __try {
        st = BCryptVerifySignature(NULL, NULL, value, 32, value, 64, 0);
        printf("bcrypt verify-null-key: 0x%08lx\n", st);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("bcrypt verify-null-key: exception 0x%08lx\n", GetExceptionCode());
    }
    BCryptOpenAlgorithmProvider(&aes, BCRYPT_AES_ALGORITHM, NULL, 0);
    st = BCryptGenerateSymmetricKey(aes, &key, NULL, 0, secret, sizeof secret, 0);
    printf("bcrypt aes-key: 0x%08lx\n", st);
    st = BCryptVerifySignature(key, NULL, value, 32, value, 64, 0);
    printf("bcrypt verify-aes-key: 0x%08lx\n", st);
    st = BCryptVerifySignature(key, NULL, NULL, 0, NULL, 0, 0);
    printf("bcrypt verify-aes-key-nulls: 0x%08lx\n", st);
    BCryptDestroyKey(key);
    BCryptOpenAlgorithmProvider(&ecdh, BCRYPT_ECDH_P256_ALGORITHM, NULL, 0);
    BCryptGenerateKeyPair(ecdh, &pair, 256, 0);
    BCryptFinalizeKeyPair(pair, 0);
    st = BCryptVerifySignature(pair, NULL, value, 32, value, 64, 0);
    printf("bcrypt verify-ecdh-key: 0x%08lx\n", st);
    st = BCryptVerifySignature(pair, NULL, value, 32, value, 64, 0x2);
    printf("bcrypt verify-ecdh-key-pkcs1: 0x%08lx\n", st);
    BCryptDestroyKey(pair);
    BCryptCloseAlgorithmProvider(ecdh, 0);
    BCryptCloseAlgorithmProvider(aes, 0);
}

int main(int argc, char **argv)
{
    ntdll = GetModuleHandleW(L"ntdll.dll");
    if (argc > 1 && !strncmp(argv[1], "child-", 6))
        return child(argv[1]);
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("probe fib2152 %s\n", BITS);
    if (argc < 2 || !strcmp(argv[1], "fiber"))
        fibers();
    if (argc < 2 || !strcmp(argv[1], "bintype"))
        bintypes();
    if (argc < 2 || !strcmp(argv[1], "heap"))
        heaps();
    if (argc < 2 || !strcmp(argv[1], "reopen"))
        reopens();
    if (argc < 2 || !strcmp(argv[1], "ntterm"))
        terminates();
    if (argc < 2 || !strcmp(argv[1], "ntpipe"))
        ntpipes();
    if (argc < 2 || !strcmp(argv[1], "sdcontrol"))
        sdcontrol();
    if (argc < 2 || !strcmp(argv[1], "certtime"))
        certtime();
    if (argc < 2 || !strcmp(argv[1], "rtl"))
        rtls();
    if (argc < 2 || !strcmp(argv[1], "va2"))
        va2s();
    if (argc < 2 || !strcmp(argv[1], "d3d12"))
        d3d12();
    if (argc < 2 || !strcmp(argv[1], "etw"))
        etw();
    if (argc < 2 || !strcmp(argv[1], "tdh"))
        tdh();
    if (argc < 2 || !strcmp(argv[1], "pss"))
        pss();
    if (argc < 2 || !strcmp(argv[1], "crypto"))
        crypto();
    printf("done\n");
    return 0;
}
