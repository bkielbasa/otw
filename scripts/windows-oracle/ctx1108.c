/* ctx1108.c: GetThreadContext, SetThreadContext, SuspendThread and
 * ResumeThread on a thread of ANOTHER process (#1108): the first thread
 * of a child created suspended (its initial context: which registers
 * hold the entry point, the PEB, where the stack and the PC are), each
 * ContextFlags part alone, SetThreadContext of its entry (Rcx/Eax) or PC
 * before it first runs, a child's thread suspended in its own code and
 * in a wait (Sleep), NtSuspendProcess/NtResumeProcess against the
 * thread's own count, the access each call needs, and from a 64-bit
 * parent the WOW64 calls on a 32-bit child.
 *
 * cl /nologo /W3 /MT ctx1108.c, built x64 and x86 into one folder as
 * ctx1108-x64.exe and ctx1108-x86.exe (the x64 build finds the x86 one
 * by its name). Prints relations, not addresses: a register is named by
 * what it equals ("entry", "peb", "stack", "ntdll", "image", "0") or
 * printed when small. */
#include <winsock2.h>
#include <windows.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "ws2_32.lib")

#ifdef _WIN64
#define ARCH "x64"
#define PC(c) ((c)->Rip)
#define SP(c) ((c)->Rsp)
#else
#define ARCH "x86"
#define PC(c) ((c)->Eip)
#define SP(c) ((c)->Esp)
#endif

typedef LONG(NTAPI *QIP)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *QIT)(HANDLE, ULONG, PVOID, ULONG, PULONG);
typedef LONG(NTAPI *SUSP)(HANDLE);

static QIP query_process;
static QIT query_thread;
static SUSP suspend_process, resume_process;

static volatile LONG spins;

static void alt42(void) { ExitProcess(42); }
static void alt43(void) { ExitProcess(43); }
static void alt44(void) { ExitProcess(44); }
static void alt45(void) { ExitProcess(45); }
static void alt46(void) { ExitProcess(46); }

/* What a child is: its PEB, image, entry point, first thread's TEB and
 * stack. */
static ULONG_PTR c_peb, c_base, c_size, c_entry, c_teb, c_stack_base, c_stack_limit;
static ULONG_PTR nt_base, nt_size, nt_start;

static ULONG_PTR rd(HANDLE process, ULONG_PTR at, SIZE_T size) {
    ULONG_PTR value = 0;
    SIZE_T done = 0;
    ReadProcessMemory(process, (LPCVOID)at, &value, size, &done);
    return value;
}

static void learn(HANDLE process, HANDLE thread) {
    ULONG_PTR info[6] = {0};
    /* THREAD_BASIC_INFORMATION's size: 28 bytes for x86, 48 for x64. */
    ULONG_PTR tbi[7] = {0};
    ULONG nt;
    query_process(process, 0, info, sizeof info, NULL);
    c_peb = info[1];
    c_base = rd(process, c_peb + 2 * sizeof(ULONG_PTR), sizeof(ULONG_PTR));
    nt = (ULONG)rd(process, c_base + 0x3C, 4);
    c_entry = c_base + (ULONG)rd(process, c_base + nt + 0x28, 4);
    c_size = (ULONG)rd(process, c_base + nt + 0x50, 4);
    /* THREAD_BASIC_INFORMATION: ExitStatus, TebBaseAddress, ... */
    query_thread(thread, 0, tbi, sizeof(ULONG_PTR) == 8 ? 48 : 28, NULL);
    c_teb = tbi[1];
    c_stack_base = rd(process, c_teb + sizeof(ULONG_PTR), sizeof(ULONG_PTR));
    c_stack_limit = rd(process, c_teb + 2 * sizeof(ULONG_PTR), sizeof(ULONG_PTR));
}

static const char *cls(ULONG_PTR v, char *buf) {
    if (v == 0) return "0";
    if (v == c_entry) return "entry";
    if (v == c_peb) return "peb";
    if (v == c_teb) return "teb";
    if (v == nt_start) return "RtlUserThreadStart";
    if (v >= c_stack_limit && v <= c_stack_base) return "stack";
    if (v >= c_stack_base - 0x100000 && v <= c_stack_base) return "stack-reserve";
    if (v >= nt_base && v < nt_base + nt_size) return "ntdll";
    if (v >= c_base && v < c_base + c_size) return "image";
    if (v < 0x10000) {
        sprintf(buf, "0x%lx", (unsigned long)v);
        return buf;
    }
    return "other";
}

static ULONG_PTR theirs_at(ULONG_PTR at) { return c_base + (at - (ULONG_PTR)GetModuleHandleW(NULL)); }
#define theirs(fn) theirs_at((ULONG_PTR)(fn))

static PROCESS_INFORMATION start(const wchar_t *exe, const wchar_t *mode, DWORD flags) {
    wchar_t line[MAX_PATH + 32];
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi = {0};
    swprintf(line, MAX_PATH + 32, L"\"%s\" %s", exe, mode);
    if (!CreateProcessW(exe, line, NULL, NULL, FALSE, flags, NULL, NULL, &si, &pi)) printf("CreateProcess %ls failed %lu\n", mode, GetLastError());
    return pi;
}

static DWORD finish(PROCESS_INFORMATION *pi, DWORD wait) {
    DWORD code = 0, w = WaitForSingleObject(pi->hProcess, wait);
    if (w != WAIT_OBJECT_0) {
        TerminateProcess(pi->hProcess, 1);
        WaitForSingleObject(pi->hProcess, 5000);
        code = 0xFFFFFFFF;
    } else {
        GetExitCodeProcess(pi->hProcess, &code);
    }
    CloseHandle(pi->hThread);
    CloseHandle(pi->hProcess);
    return code;
}

static void say_context(const char *what, CONTEXT *c) {
    char b[16][24];
#ifdef _WIN64
    printf("%s: flags 0x%lx pc %s sp %s base-sp 0x%llx sp&15 %llu rax %s rbx %s rcx %s rdx %s rsi %s rdi %s rbp %s r8 %s r9 %s r10 %s r11 %s r12 %s r15 %s\n", what,
           c->ContextFlags, cls(c->Rip, b[0]), cls(c->Rsp, b[1]), (unsigned long long)(c_stack_base - c->Rsp), (unsigned long long)(c->Rsp & 15),
           cls(c->Rax, b[2]), cls(c->Rbx, b[3]), cls(c->Rcx, b[4]), cls(c->Rdx, b[5]), cls(c->Rsi, b[6]), cls(c->Rdi, b[7]), cls(c->Rbp, b[8]),
           cls(c->R8, b[9]), cls(c->R9, b[10]), cls(c->R10, b[11]), cls(c->R11, b[12]), cls(c->R12, b[13]), cls(c->R15, b[14]));
    printf("%s: cs 0x%x ds 0x%x es 0x%x fs 0x%x gs 0x%x ss 0x%x eflags 0x%lx mxcsr 0x%lx fltcw 0x%x fltmx 0x%lx dr0 %llx dr6 %llx dr7 %llx\n", what,
           c->SegCs, c->SegDs, c->SegEs, c->SegFs, c->SegGs, c->SegSs, c->EFlags, c->MxCsr, c->FltSave.ControlWord, c->FltSave.MxCsr,
           (unsigned long long)c->Dr0, (unsigned long long)c->Dr6, (unsigned long long)c->Dr7);
#else
    printf("%s: flags 0x%lx pc %s sp %s base-sp 0x%lx sp&15 %lu eax %s ebx %s ecx %s edx %s esi %s edi %s ebp %s\n", what, c->ContextFlags,
           cls(c->Eip, b[0]), cls(c->Esp, b[1]), (unsigned long)(c_stack_base - c->Esp), (unsigned long)(c->Esp & 15), cls(c->Eax, b[2]),
           cls(c->Ebx, b[3]), cls(c->Ecx, b[4]), cls(c->Edx, b[5]), cls(c->Esi, b[6]), cls(c->Edi, b[7]), cls(c->Ebp, b[8]));
    printf("%s: cs 0x%lx ds 0x%lx es 0x%lx fs 0x%lx gs 0x%lx ss 0x%lx eflags 0x%lx fcw 0x%lx ftag 0x%lx extmx 0x%lx dr0 %lx dr6 %lx dr7 %lx\n", what,
           c->SegCs, c->SegDs, c->SegEs, c->SegFs, c->SegGs, c->SegSs, c->EFlags, c->FloatSave.ControlWord, c->FloatSave.TagWord,
           *(DWORD *)(c->ExtendedRegisters + 24), c->Dr0, c->Dr6, c->Dr7);
#endif
}

static void say_stack(HANDLE process, ULONG_PTR sp) {
    char b[4][24];
    printf("stack words: %s %s %s %s\n", cls(rd(process, sp, sizeof(ULONG_PTR)), b[0]), cls(rd(process, sp + sizeof(ULONG_PTR), sizeof(ULONG_PTR)), b[1]),
           cls(rd(process, sp + 2 * sizeof(ULONG_PTR), sizeof(ULONG_PTR)), b[2]), cls(rd(process, sp + 3 * sizeof(ULONG_PTR), sizeof(ULONG_PTR)), b[3]));
}

static CONTEXT *fresh(DWORD flags) {
    static CONTEXT *c;
    if (!c) c = (CONTEXT *)_aligned_malloc(sizeof(CONTEXT), 16);
    memset(c, 0xCC, sizeof *c);
    c->ContextFlags = flags;
    return c;
}

static void created_suspended(const wchar_t *exe) {
    static const struct { const char *name; DWORD flags; } parts[] = {
        {"CONTROL", CONTEXT_CONTROL}, {"INTEGER", CONTEXT_INTEGER}, {"SEGMENTS", CONTEXT_SEGMENTS},
        {"FLOATING_POINT", CONTEXT_FLOATING_POINT}, {"DEBUG_REGISTERS", CONTEXT_DEBUG_REGISTERS}, {"FULL", CONTEXT_FULL}, {"ALL", CONTEXT_ALL},
    };
    PROCESS_INFORMATION pi = start(exe, L"child", CREATE_SUSPENDED);
    CONTEXT *c;
    BOOL ok;
    DWORD r;
    int i;
    learn(pi.hProcess, pi.hThread);
    printf("suspended child: entry in image %d, teb %d, stack %d\n", c_entry > c_base && c_entry < c_base + c_size, c_teb != 0, c_stack_base > c_stack_limit);
    c = fresh(CONTEXT_ALL);
    ok = GetThreadContext(pi.hThread, c);
    printf("get ALL -> %d error %lu\n", ok, ok ? 0 : GetLastError());
    say_context("initial", c);
    say_stack(pi.hProcess, SP(c));
    for (i = 0; i < (int)(sizeof parts / sizeof parts[0]); i++) {
        char b[2][24];
        c = fresh(parts[i].flags);
        ok = GetThreadContext(pi.hThread, c);
        printf("get %s -> %d flags 0x%lx pc %s sp %s\n", parts[i].name, ok, c->ContextFlags, cls(PC(c), b[0]), cls(SP(c), b[1]));
    }
    c = fresh(0);
    ok = GetThreadContext(pi.hThread, c);
    printf("get 0 -> %d error %lu flags 0x%lx\n", ok, ok ? 0 : GetLastError(), c->ContextFlags);
    r = SuspendThread(pi.hThread);
    printf("created suspended: suspend -> %ld\n", (long)r);
    r = ResumeThread(pi.hThread);
    printf("created suspended: resume -> %ld\n", (long)r);
    /* The launcher's pattern: the entry changed before the first resume. */
    c = fresh(CONTEXT_FULL);
    GetThreadContext(pi.hThread, c);
#ifdef _WIN64
    c->Rcx = theirs(alt42);
#else
    c->Eax = theirs(alt42);
#endif
    c->ContextFlags = CONTEXT_INTEGER;
    ok = SetThreadContext(pi.hThread, c);
    printf("set INTEGER entry -> %d error %lu\n", ok, ok ? 0 : GetLastError());
    {
        char b[2][24];
        c = fresh(CONTEXT_FULL);
        GetThreadContext(pi.hThread, c);
#ifdef _WIN64
        printf("read back: pc %s rcx is alt %d\n", cls(c->Rip, b[0]), c->Rcx == theirs(alt42));
#else
        printf("read back: pc %s eax is alt %d\n", cls(c->Eip, b[0]), c->Eax == theirs(alt42));
#endif
    }
    r = ResumeThread(pi.hThread);
    printf("resume -> %ld exit %lu\n", (long)r, finish(&pi, 10000));

    pi = start(exe, L"child", CREATE_SUSPENDED);
    learn(pi.hProcess, pi.hThread);
    c = fresh(CONTEXT_FULL);
    GetThreadContext(pi.hThread, c);
#ifdef _WIN64
    c->Rcx = theirs(alt44);
#else
    c->Eax = theirs(alt44);
#endif
    ok = SetThreadContext(pi.hThread, c);
    printf("set FULL entry -> %d\n", ok);
    r = ResumeThread(pi.hThread);
    printf("resume -> %ld exit %lu\n", (long)r, finish(&pi, 10000));

    /* The PC changed instead (the entry left). */
    pi = start(exe, L"child", CREATE_SUSPENDED);
    learn(pi.hProcess, pi.hThread);
    c = fresh(CONTEXT_CONTROL);
    GetThreadContext(pi.hThread, c);
    PC(c) = theirs(alt43);
    ok = SetThreadContext(pi.hThread, c);
    printf("set CONTROL pc -> %d\n", ok);
    r = ResumeThread(pi.hThread);
    printf("resume -> %ld exit %lu\n", (long)r, finish(&pi, 10000));
}

static LONG their_spins(HANDLE process) { return (LONG)rd(process, theirs(&spins), 4); }

static int spinning(HANDLE process) {
    int i;
    for (i = 0; i < 500 && their_spins(process) == 0; i++) Sleep(10);
    return their_spins(process) != 0;
}

static int frozen(HANDLE process) {
    LONG a = their_spins(process), b;
    Sleep(150);
    b = their_spins(process);
    return a == b;
}

static void running(const wchar_t *exe) {
    PROCESS_INFORMATION pi = start(exe, L"spin", 0);
    CONTEXT *c;
    char b[2][24];
    BOOL ok;
    DWORD r1, r2;
    LONG status;
    learn(pi.hProcess, pi.hThread);
    printf("spinning %d\n", spinning(pi.hProcess));
    r1 = SuspendThread(pi.hThread);
    r2 = SuspendThread(pi.hThread);
    printf("spin: suspend -> %ld, again -> %ld, frozen %d\n", (long)r1, (long)r2, frozen(pi.hProcess));
    c = fresh(CONTEXT_ALL);
    ok = GetThreadContext(pi.hThread, c);
    printf("spin: get -> %d flags 0x%lx pc %s sp %s\n", ok, c->ContextFlags, cls(PC(c), b[0]), cls(SP(c), b[1]));
    r1 = ResumeThread(pi.hThread);
    printf("spin: resume -> %ld, frozen %d\n", (long)r1, frozen(pi.hProcess));
    r1 = ResumeThread(pi.hThread);
    printf("spin: resume -> %ld, frozen %d\n", (long)r1, frozen(pi.hProcess));
    r1 = ResumeThread(pi.hThread);
    printf("spin: resume not suspended -> %ld\n", (long)r1);
    /* Running (not suspended): read anyway. */
    c = fresh(CONTEXT_CONTROL);
    ok = GetThreadContext(pi.hThread, c);
    printf("spin running: get -> %d pc %s\n", ok, cls(PC(c), b[0]));
    /* NtSuspendProcess against the thread's own count. */
    status = suspend_process(pi.hProcess);
    printf("NtSuspendProcess -> 0x%lx frozen %d\n", status, frozen(pi.hProcess));
    r1 = SuspendThread(pi.hThread);
    printf("after NtSuspendProcess: suspend -> %ld\n", (long)r1);
    r1 = ResumeThread(pi.hThread);
    printf("after NtSuspendProcess: resume -> %ld frozen %d\n", (long)r1, frozen(pi.hProcess));
    status = suspend_process(pi.hProcess);
    printf("NtSuspendProcess again -> 0x%lx\n", status);
    status = resume_process(pi.hProcess);
    printf("NtResumeProcess -> 0x%lx frozen %d\n", status, frozen(pi.hProcess));
    status = resume_process(pi.hProcess);
    printf("NtResumeProcess -> 0x%lx frozen %d\n", status, frozen(pi.hProcess));
    status = resume_process(pi.hProcess);
    printf("NtResumeProcess not suspended -> 0x%lx\n", status);
    r1 = SuspendThread(pi.hThread);
    printf("then suspend -> %ld\n", (long)r1);
    status = resume_process(pi.hProcess);
    printf("NtResumeProcess of a suspended thread -> 0x%lx frozen %d\n", status, frozen(pi.hProcess));
    r1 = ResumeThread(pi.hThread);
    printf("then resume -> %ld\n", (long)r1);
    /* Moved elsewhere while suspended. */
    SuspendThread(pi.hThread);
    c = fresh(CONTEXT_CONTROL);
    GetThreadContext(pi.hThread, c);
    PC(c) = theirs(alt45);
    ok = SetThreadContext(pi.hThread, c);
    printf("spin: set CONTROL pc -> %d\n", ok);
    r1 = ResumeThread(pi.hThread);
    printf("spin: resume -> %ld exit %lu\n", (long)r1, finish(&pi, 10000));
}

static void waiting(const wchar_t *exe) {
    PROCESS_INFORMATION pi = start(exe, L"sleep", 0);
    CONTEXT *c;
    BOOL ok;
    DWORD r;
    ULONG_PTR delay = (ULONG_PTR)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtDelayExecution");
    learn(pi.hProcess, pi.hThread);
    Sleep(500);
    r = SuspendThread(pi.hThread);
    printf("sleep: suspend -> %ld\n", (long)r);
    c = fresh(CONTEXT_ALL);
    ok = GetThreadContext(pi.hThread, c);
    printf("sleep: get -> %d pc-NtDelayExecution 0x%lx\n", ok, (unsigned long)(PC(c) - delay));
    say_context("sleep", c);
    PC(c) = theirs(alt46);
    c->ContextFlags = CONTEXT_CONTROL;
    ok = SetThreadContext(pi.hThread, c);
    printf("sleep: set CONTROL pc -> %d error %lu\n", ok, ok ? 0 : GetLastError());
    r = ResumeThread(pi.hThread);
    printf("sleep: resume -> %ld exit %lu\n", (long)r, finish(&pi, 2000));
}

static void rights(const wchar_t *exe) {
    static const struct { const char *name; DWORD access; } as[] = {
        {"QUERY_INFORMATION", THREAD_QUERY_INFORMATION}, {"QUERY_LIMITED", THREAD_QUERY_LIMITED_INFORMATION},
        {"GET_CONTEXT", THREAD_GET_CONTEXT}, {"SET_CONTEXT", THREAD_SET_CONTEXT}, {"SUSPEND_RESUME", THREAD_SUSPEND_RESUME},
        {"GET_CONTEXT|SUSPEND_RESUME", THREAD_GET_CONTEXT | THREAD_SUSPEND_RESUME}, {"SET_INFORMATION", THREAD_SET_INFORMATION},
    };
    PROCESS_INFORMATION pi = start(exe, L"spin", 0);
    CONTEXT *full = (CONTEXT *)_aligned_malloc(sizeof(CONTEXT), 16);
    int i;
    learn(pi.hProcess, pi.hThread);
    spinning(pi.hProcess);
    SuspendThread(pi.hThread);
    memset(full, 0, sizeof *full);
    full->ContextFlags = CONTEXT_CONTROL;
    GetThreadContext(pi.hThread, full);
    for (i = 0; i < (int)(sizeof as / sizeof as[0]); i++) {
        HANDLE h = OpenThread(as[i].access, FALSE, pi.dwThreadId);
        CONTEXT *c = fresh(CONTEXT_CONTROL);
        BOOL got, set;
        DWORD eg, es, s, ss, r, rs;
        got = GetThreadContext(h, c);
        eg = got ? 0 : GetLastError();
        set = SetThreadContext(h, full);
        es = set ? 0 : GetLastError();
        s = SuspendThread(h);
        ss = s == (DWORD)-1 ? GetLastError() : 0;
        r = ResumeThread(h);
        rs = r == (DWORD)-1 ? GetLastError() : 0;
        printf("access %s: open %d get %d/%lu set %d/%lu suspend %ld/%lu resume %ld/%lu\n", as[i].name, h != NULL, got, eg, set, es, (long)s, ss, (long)r, rs);
        if (h) CloseHandle(h);
    }
    finish(&pi, 0);
}

#ifdef _WIN64
typedef struct { ULONG_PTR peb32, base, size, entry, teb32, stack_base, stack_limit; } Child32;

static Child32 learn32(HANDLE process) {
    Child32 k = {0};
    ULONG nt;
    query_process(process, 26 /* ProcessWow64Information */, &k.peb32, sizeof k.peb32, NULL);
    k.base = (ULONG)rd(process, k.peb32 + 8, 4);
    nt = (ULONG)rd(process, k.base + 0x3C, 4);
    k.entry = k.base + (ULONG)rd(process, k.base + nt + 0x28, 4);
    k.size = (ULONG)rd(process, k.base + nt + 0x50, 4);
    return k;
}

static const char *cls32(DWORD v, Child32 *k, DWORD start32, DWORD stack_base, char *buf) {
    if (v == 0) return "0";
    if (v == k->entry) return "entry";
    if (v == k->peb32) return "peb";
    if (v == start32) return "RtlUserThreadStart";
    if (v <= stack_base && v >= stack_base - 0x100000) return "stack";
    if (v >= k->base && v < k->base + k->size) return "image";
    if (v < 0x10000) {
        sprintf(buf, "0x%lx", (unsigned long)v);
        return buf;
    }
    return "other";
}

static void wow64(const wchar_t *exe64) {
    wchar_t exe[MAX_PATH];
    wchar_t *at;
    PROCESS_INFORMATION pi;
    WOW64_CONTEXT w;
    CONTEXT *c;
    Child32 k;
    DWORD start32, alt_rva, spins_rva, r, stack_base, teb32;
    ULONG_PTR tbi[6] = {0};
    char b[12][24];
    BOOL ok;
    wcscpy(exe, exe64);
    at = wcsstr(exe, L"x64");
    if (!at) {
        printf("wow64: no x86 build\n");
        return;
    }
    memcpy(at, L"x86", 3 * sizeof(wchar_t));
    pi = start(exe, L"tell", 0);
    start32 = finish(&pi, 10000);
    pi = start(exe, L"rva", 0);
    alt_rva = finish(&pi, 10000);
    pi = start(exe, L"spinsrva", 0);
    spins_rva = finish(&pi, 10000);

    pi = start(exe, L"child", CREATE_SUSPENDED);
    k = learn32(pi.hProcess);
    query_thread(pi.hThread, 0, tbi, sizeof tbi, NULL);
    /* The 32-bit TEB follows the 64-bit one by two pages. */
    teb32 = (DWORD)(tbi[1] + 0x2000);
    stack_base = (DWORD)rd(pi.hProcess, teb32 + 4, 4);
    memset(&w, 0xCC, sizeof w);
    w.ContextFlags = WOW64_CONTEXT_ALL;
    ok = Wow64GetThreadContext(pi.hThread, &w);
    printf("wow64 get ALL -> %d error %lu flags 0x%lx pc %s sp %s base-sp 0x%lx eax %s ebx %s ecx %s edx %s esi %s edi %s ebp %s\n", ok, ok ? 0 : GetLastError(),
           w.ContextFlags, cls32(w.Eip, &k, start32, stack_base, b[0]), cls32(w.Esp, &k, start32, stack_base, b[1]), (unsigned long)(stack_base - w.Esp),
           cls32(w.Eax, &k, start32, stack_base, b[2]), cls32(w.Ebx, &k, start32, stack_base, b[3]), cls32(w.Ecx, &k, start32, stack_base, b[4]),
           cls32(w.Edx, &k, start32, stack_base, b[5]), cls32(w.Esi, &k, start32, stack_base, b[6]), cls32(w.Edi, &k, start32, stack_base, b[7]),
           cls32(w.Ebp, &k, start32, stack_base, b[8]));
    printf("wow64: cs 0x%lx ds 0x%lx es 0x%lx fs 0x%lx gs 0x%lx ss 0x%lx eflags 0x%lx fcw 0x%lx extmx 0x%lx teb32 is teb64+0x2000 %d\n", w.SegCs, w.SegDs, w.SegEs,
           w.SegFs, w.SegGs, w.SegSs, w.EFlags, w.FloatSave.ControlWord, *(DWORD *)(w.ExtendedRegisters + 24), (DWORD)rd(pi.hProcess, teb32 + 0x18, 4) == teb32);
    memset(&w, 0xCC, sizeof w);
    w.ContextFlags = WOW64_CONTEXT_CONTROL;
    ok = Wow64GetThreadContext(pi.hThread, &w);
    printf("wow64 get CONTROL -> %d flags 0x%lx eax untouched %d\n", ok, w.ContextFlags, w.Eax == 0xCCCCCCCC);
    c = fresh(CONTEXT_FULL);
    ok = GetThreadContext(pi.hThread, c);
    printf("native get of a wow64 child -> %d flags 0x%lx cs 0x%x\n", ok, c->ContextFlags, c->SegCs);
    r = Wow64SuspendThread(pi.hThread);
    printf("wow64 created suspended: suspend -> %ld\n", (long)r);
    r = ResumeThread(pi.hThread);
    printf("wow64 created suspended: resume -> %ld\n", (long)r);
    memset(&w, 0, sizeof w);
    w.ContextFlags = WOW64_CONTEXT_FULL;
    Wow64GetThreadContext(pi.hThread, &w);
    w.Eax = (DWORD)(k.base + alt_rva);
    w.ContextFlags = WOW64_CONTEXT_INTEGER;
    ok = Wow64SetThreadContext(pi.hThread, &w);
    printf("wow64 set INTEGER entry -> %d\n", ok);
    r = ResumeThread(pi.hThread);
    printf("wow64 resume -> %ld exit %lu\n", (long)r, finish(&pi, 10000));

    pi = start(exe, L"spin", 0);
    k = learn32(pi.hProcess);
    for (r = 0; r < 500 && rd(pi.hProcess, k.base + spins_rva, 4) == 0; r++) Sleep(10);
    r = Wow64SuspendThread(pi.hThread);
    printf("wow64 spin: suspend -> %ld\n", (long)r);
    r = Wow64SuspendThread(pi.hThread);
    printf("wow64 spin: again -> %ld\n", (long)r);
    memset(&w, 0, sizeof w);
    w.ContextFlags = WOW64_CONTEXT_FULL;
    ok = Wow64GetThreadContext(pi.hThread, &w);
    printf("wow64 spin: get -> %d pc %s\n", ok, cls32(w.Eip, &k, start32, 0, b[0]));
    r = ResumeThread(pi.hThread);
    printf("wow64 spin: resume -> %ld\n", (long)r);
    r = ResumeThread(pi.hThread);
    printf("wow64 spin: resume -> %ld\n", (long)r);
    finish(&pi, 0);

    /* The WOW64 calls on a 64-bit process's thread (round 1108b). */
    pi = start(exe64, L"child", CREATE_SUSPENDED);
    memset(&w, 0xCC, sizeof w);
    w.ContextFlags = WOW64_CONTEXT_FULL;
    ok = Wow64GetThreadContext(pi.hThread, &w);
    printf("wow64 get of a 64-bit thread -> %d error %lu flags 0x%lx\n", ok, ok ? 0 : GetLastError(), w.ContextFlags);
    ok = Wow64SetThreadContext(pi.hThread, &w);
    printf("wow64 set of a 64-bit thread -> %d error %lu\n", ok, ok ? 0 : GetLastError());
    r = Wow64SuspendThread(pi.hThread);
    printf("wow64 suspend of a 64-bit thread -> %ld error %lu\n", (long)r, r == (DWORD)-1 ? GetLastError() : 0);
    r = ResumeThread(pi.hThread);
    printf("then resume -> %ld\n", (long)r);
    finish(&pi, 0);
}
#endif

/* Round 1570 (#1570): a thread asleep in a wait. Which module its PC is
 * in for each kind of wait (the function the PC is in, the module of the
 * return address at its stack pointer), and SetThreadContext of its PC to
 * a stub planted in its process (which stores Rax, Rcx, Rsp, Rbx, Rdx and
 * a flag, then spins): whether the thread runs the stub at once or when
 * the wait ends, with what in Rax, and whether the object the abandoned
 * wait waited on is taken (an auto-reset event); CONTEXT_CONTROL alone
 * against CONTEXT_INTEGER too, the context set unchanged, and the same of
 * a thread in the probe's own process. */
#pragma comment(lib, "user32.lib")

static VOID CALLBACK apc_nop(ULONG_PTR p) { (void)p; }

#define MODULES 7
static ULONG_PTR m_lo[MODULES], m_hi[MODULES];
static const char *m_name[MODULES] = {"ntdll", "win32u", "KERNELBASE", "KERNEL32", "USER32", "mswsock", "WS2_32"};

static void learn_modules(void) {
    static const wchar_t *names[MODULES] = {L"ntdll.dll", L"win32u.dll", L"kernelbase.dll", L"kernel32.dll", L"user32.dll", L"mswsock.dll", L"ws2_32.dll"};
    int i;
    LoadLibraryW(L"user32.dll");
    LoadLibraryW(L"ws2_32.dll");
    LoadLibraryW(L"mswsock.dll");
    for (i = 0; i < MODULES; i++) {
        HMODULE h = GetModuleHandleW(names[i]);
        if (!h) continue;
        m_lo[i] = (ULONG_PTR)h;
        m_hi[i] = m_lo[i] + ((IMAGE_NT_HEADERS *)(m_lo[i] + ((IMAGE_DOS_HEADER *)h)->e_lfanew))->OptionalHeader.SizeOfImage;
    }
}

static const char *module_of(ULONG_PTR v) {
    int i;
    for (i = 0; i < MODULES; i++)
        if (v >= m_lo[i] && v < m_hi[i]) return m_name[i];
    if (v >= c_base && v < c_base + c_size) return "image";
    return v ? "other" : "0";
}

#define SLOTS 6
static ULONG_PTR stub_at, data_at;

static int put(unsigned char *code, int n, const void *bytes, int len) {
    memcpy(code + n, bytes, len);
    return n + len;
}

/* mov [data_at + slot], rax (x86: eax) */
static int store(unsigned char *code, int n, int slot) {
    ULONG_PTR at = data_at + slot * sizeof(ULONG_PTR);
#ifdef _WIN64
    code[n++] = 0x48;
#endif
    code[n++] = 0xA3;
    return put(code, n, &at, sizeof at);
}

static void plant(HANDLE process) {
    /* mov rax, rcx / rsp / rbx / rdx (x86 without the 0x48) */
    static const unsigned char from[4][3] = {{0x48, 0x89, 0xC8}, {0x48, 0x89, 0xE0}, {0x48, 0x89, 0xD8}, {0x48, 0x89, 0xD0}};
    unsigned char code[160];
    ULONG_PTR zero[SLOTS] = {0};
    int n = 0, i, w = sizeof(ULONG_PTR) == 8 ? 0 : 1;
    stub_at = (ULONG_PTR)VirtualAllocEx(process, NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    data_at = stub_at + 0x800;
    n = store(code, n, 0);
    for (i = 0; i < 4; i++) {
        n = put(code, n, from[i] + w, 3 - w);
        n = store(code, n, i + 1);
    }
#ifdef _WIN64
    n = put(code, n, "\x48\xC7\xC0\x01\x00\x00\x00", 7);
#else
    n = put(code, n, "\xB8\x01\x00\x00\x00", 5);
#endif
    n = store(code, n, 5);
    n = put(code, n, "\xEB\xFE", 2);
    WriteProcessMemory(process, (LPVOID)stub_at, code, n, NULL);
    WriteProcessMemory(process, (LPVOID)data_at, zero, sizeof zero, NULL);
    FlushInstructionCache(process, (LPCVOID)stub_at, n);
}

static int landed(HANDLE process, DWORD ms, ULONG_PTR *seen) {
    DWORD t;
    for (t = 0;; t += 20) {
        memset(seen, 0, SLOTS * sizeof(ULONG_PTR));
        ReadProcessMemory(process, (LPCVOID)data_at, seen, SLOTS * sizeof(ULONG_PTR), NULL);
        if (seen[5] == 1) return 1;
        if (t >= ms) return 0;
        Sleep(20);
    }
}

static const wchar_t *ev_name(void) {
    static wchar_t b[64];
    static int k;
    swprintf(b, 64, L"Local\\ctx1570-%lu-%d", GetCurrentProcessId(), ++k);
    return b;
}

static PROCESS_INFORMATION start_waiting(const wchar_t *exe, const wchar_t *mode, const wchar_t *name) {
    wchar_t m[96];
    PROCESS_INFORMATION pi;
    swprintf(m, 96, L"%s %s", mode, name ? name : L"-");
    pi = start(exe, m, 0);
    learn(pi.hProcess, pi.hThread);
    Sleep(500);
    return pi;
}

static void wait_kind(const wchar_t *exe, const char *tag, const wchar_t *mode, const char *dll, const char *fn) {
    const wchar_t *name = ev_name();
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, name);
    PROCESS_INFORMATION pi = start_waiting(exe, mode, name);
    ULONG_PTR f = (ULONG_PTR)GetProcAddress(GetModuleHandleA(dll), fn), off;
    CONTEXT *c = fresh(CONTEXT_ALL);
    DWORD r = SuspendThread(pi.hThread);
    BOOL ok = GetThreadContext(pi.hThread, c);
    off = PC(c) - f;
    printf("%s: suspend -> %ld get -> %d pc %s", tag, (long)r, ok, module_of(PC(c)));
    if (f && off < 0x40)
        printf(" %s+0x%lx", fn, (unsigned long)off);
    else
        printf(" not-in-%s", fn);
    printf(" [sp] %s\n", module_of(rd(pi.hProcess, SP(c), sizeof(ULONG_PTR))));
    say_context(tag, c);
    finish(&pi, 0);
    CloseHandle(ev);
}

/* How SetThreadContext is made: */
enum { PC_CONTROL = 1, PC_INTEGER, PC_SUSPENDED_SIGNAL, UNCHANGED_FULL, RAX_ONLY, PC_SLEEP, PC_ALERT };

static void say_seen(const char *tag, CONTEXT *c, int early, int l, ULONG_PTR *seen) {
    char b[4][24];
    printf("%s: early %d landed %d", tag, early, l);
    if (l)
        printf(" rax %s rcx %s sp-same %d rbx-same %d rbx %s rdx %s", cls(seen[0], b[0]), cls(seen[1], b[1]), seen[2] == SP(c),
#ifdef _WIN64
               seen[3] == c->Rbx,
#else
               seen[3] == c->Ebx,
#endif
               cls(seen[3], b[2]), cls(seen[4], b[3]));
}

/* SetThreadContext of a thread of `process` waiting on `ev` (or asleep). */
static void set_waiting(const char *tag, HANDLE process, HANDLE thread, HANDLE ev, int how) {
    CONTEXT *c = fresh(CONTEXT_FULL);
    ULONG_PTR seen[SLOTS] = {0};
    BOOL ok;
    DWORD r;
    int early = 0, l;
    plant(process);
    r = SuspendThread(thread);
    GetThreadContext(thread, c);
    c->ContextFlags = CONTEXT_CONTROL;
    if (how != UNCHANGED_FULL && how != RAX_ONLY) PC(c) = stub_at;
    if (how == UNCHANGED_FULL) c->ContextFlags = CONTEXT_FULL;
    if (how == PC_INTEGER || how == RAX_ONLY) {
        c->ContextFlags = how == RAX_ONLY ? CONTEXT_INTEGER : CONTEXT_CONTROL | CONTEXT_INTEGER;
#ifdef _WIN64
        c->Rax = 0x55;
        if (how == PC_INTEGER) c->Rcx = 0x1111, c->Rbx = 0x3333, c->Rdx = 0x4444;
#else
        c->Eax = 0x55;
        if (how == PC_INTEGER) c->Ecx = 0x1111, c->Ebx = 0x3333, c->Edx = 0x4444;
#endif
    }
    ok = SetThreadContext(thread, c);
    printf("%s: suspend -> %ld set -> %d error %lu", tag, (long)r, ok, ok ? 0 : GetLastError());
    if (how == PC_SUSPENDED_SIGNAL) {
        SetEvent(ev);
        Sleep(300);
        printf(" landed while suspended %d", landed(process, 0, seen));
    }
    r = ResumeThread(thread);
    printf(" resume -> %ld\n", (long)r);
    if (how == PC_ALERT) {
        early = landed(process, 500, seen);
        /* (The routine at its place in the thread's process.) */
        QueueUserAPC((PAPCFUNC)theirs(apc_nop), thread, 0);
    } else if (how != PC_SUSPENDED_SIGNAL && how != PC_SLEEP) {
        early = landed(process, 500, seen);
        SetEvent(ev);
    }
    l = landed(process, how == PC_SLEEP ? 1000 : 3000, seen);
    say_seen(tag, c, early, l, seen);
    if (ev) printf(" event %s", WaitForSingleObject(ev, 0) == WAIT_OBJECT_0 ? "unconsumed" : "consumed");
}

static void set_child(const wchar_t *exe, const char *tag, const wchar_t *mode, int how) {
    const wchar_t *name = ev_name();
    HANDLE ev = how == PC_SLEEP || how == PC_ALERT ? NULL : CreateEventW(NULL, FALSE, FALSE, name);
    PROCESS_INFORMATION pi = start_waiting(exe, mode, name);
    set_waiting(tag, pi.hProcess, pi.hThread, ev, how);
    printf(" exit %lu\n", finish(&pi, 2000));
    if (ev) CloseHandle(ev);
}

static DWORD WINAPI own_waiter(LPVOID ev) { return 100 + WaitForSingleObject((HANDLE)ev, INFINITE); }

static void set_own(int how) {
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE t = CreateThread(NULL, 0, own_waiter, ev, 0, NULL);
    DWORD code = 0;
    learn(GetCurrentProcess(), t);
    c_base = (ULONG_PTR)GetModuleHandleW(NULL);
    Sleep(500);
    set_waiting(how == PC_CONTROL ? "own control" : how == PC_INTEGER ? "own integer" : "own unchanged", GetCurrentProcess(), t, ev, how);
    if (WaitForSingleObject(t, 1000) != WAIT_OBJECT_0) TerminateThread(t, 7);
    WaitForSingleObject(t, 1000);
    GetExitCodeThread(t, &code);
    printf(" exit %lu\n", code);
    CloseHandle(t);
    CloseHandle(ev);
}

static void asleep(const wchar_t *exe) {
    learn_modules();
    wait_kind(exe, "kind event", L"event", "ntdll.dll", "NtWaitForSingleObject");
    wait_kind(exe, "kind multi", L"multi", "ntdll.dll", "NtWaitForMultipleObjects");
    wait_kind(exe, "kind alert", L"alert", "ntdll.dll", "NtDelayExecution");
    wait_kind(exe, "kind message", L"message", "win32u.dll", "NtUserGetMessage");
    wait_kind(exe, "kind read", L"read", "ntdll.dll", "NtReadFile");
    set_child(exe, "set control", L"event", PC_CONTROL);
    set_child(exe, "set integer", L"event", PC_INTEGER);
    set_child(exe, "set suspended-signal", L"event", PC_SUSPENDED_SIGNAL);
    set_child(exe, "set unchanged", L"event", UNCHANGED_FULL);
    set_child(exe, "set rax-only", L"event", RAX_ONLY);
    set_child(exe, "set sleep", L"sleep", PC_SLEEP);
    set_child(exe, "set alert", L"alert", PC_ALERT);
    set_own(PC_CONTROL);
    set_own(PC_INTEGER);
    set_own(UNCHANGED_FULL);
}

/* Round 1603 (#1603): the same of a thread in a wait that was NOT
 * suspended first (GetThreadContext and SetThreadContext alone, as a
 * sampling profiler or a hang monitor may): where its PC is, whether it
 * is left suspended, whether the wait goes on, and where a PC set lands
 * and when. `ctx1108.exe round1603`. */
static void get_unsuspended(const char *tag, HANDLE process, HANDLE thread, const char *dll, const char *fn) {
    ULONG_PTR f = (ULONG_PTR)GetProcAddress(GetModuleHandleA(dll), fn), off;
    CONTEXT *c = fresh(CONTEXT_ALL);
    BOOL ok = GetThreadContext(thread, c);
    DWORD r;
    off = PC(c) - f;
    printf("%s: get -> %d pc %s", tag, ok, module_of(PC(c)));
    if (f && off < 0x40)
        printf(" %s+0x%lx", fn, (unsigned long)off);
    else
        printf(" not-in-%s", fn);
    printf(" [sp] %s", module_of(rd(process, SP(c), sizeof(ULONG_PTR))));
    r = SuspendThread(thread);
    printf(" then suspend -> %ld", (long)r);
    r = ResumeThread(thread);
    printf(" resume -> %ld\n", (long)r);
    say_context(tag, c);
}

static void get_child(const wchar_t *exe, const char *tag, const wchar_t *mode, const char *dll, const char *fn) {
    const wchar_t *name = ev_name();
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, name);
    PROCESS_INFORMATION pi = start_waiting(exe, mode, name);
    get_unsuspended(tag, pi.hProcess, pi.hThread, dll, fn);
    /* (Still in its wait: the event ends an event wait, exit 100.) */
    SetEvent(ev);
    printf("%s: exit %lu\n", tag, finish(&pi, 2000));
    CloseHandle(ev);
}

static void set_unsuspended(const char *tag, HANDLE process, HANDLE thread, HANDLE ev, int how) {
    CONTEXT *c = fresh(CONTEXT_FULL);
    ULONG_PTR seen[SLOTS] = {0};
    BOOL ok;
    int early, l;
    plant(process);
    GetThreadContext(thread, c);
    c->ContextFlags = how == UNCHANGED_FULL ? CONTEXT_FULL : how == PC_INTEGER ? CONTEXT_CONTROL | CONTEXT_INTEGER : CONTEXT_CONTROL;
    if (how != UNCHANGED_FULL) PC(c) = stub_at;
    if (how == PC_INTEGER) {
#ifdef _WIN64
        c->Rax = 0x55, c->Rcx = 0x1111, c->Rbx = 0x3333, c->Rdx = 0x4444;
#else
        c->Eax = 0x55, c->Ecx = 0x1111, c->Ebx = 0x3333, c->Edx = 0x4444;
#endif
    }
    ok = SetThreadContext(thread, c);
    printf("%s: set -> %d error %lu", tag, ok, ok ? 0 : GetLastError());
    printf(" suspend -> %ld", (long)SuspendThread(thread));
    printf(" resume -> %ld\n", (long)ResumeThread(thread));
    early = landed(process, 500, seen);
    SetEvent(ev);
    l = early || landed(process, 3000, seen);
    say_seen(tag, c, early, l, seen);
    printf(" event %s", WaitForSingleObject(ev, 0) == WAIT_OBJECT_0 ? "unconsumed" : "consumed");
}

static void set_child_unsuspended(const wchar_t *exe, const char *tag, int how) {
    const wchar_t *name = ev_name();
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, name);
    PROCESS_INFORMATION pi = start_waiting(exe, L"event", name);
    set_unsuspended(tag, pi.hProcess, pi.hThread, ev, how);
    printf(" exit %lu\n", finish(&pi, 2000));
    CloseHandle(ev);
}

static void own_unsuspended(int set) {
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE t = CreateThread(NULL, 0, own_waiter, ev, 0, NULL);
    DWORD code = 0;
    learn(GetCurrentProcess(), t);
    c_base = (ULONG_PTR)GetModuleHandleW(NULL);
    Sleep(500);
    if (set) {
        set_unsuspended("nosusp own control", GetCurrentProcess(), t, ev, PC_CONTROL);
    } else {
        get_unsuspended("nosusp own event", GetCurrentProcess(), t, "ntdll.dll", "NtWaitForSingleObject");
        SetEvent(ev);
        printf("nosusp own event:");
    }
    if (WaitForSingleObject(t, 1000) != WAIT_OBJECT_0) TerminateThread(t, 7);
    WaitForSingleObject(t, 1000);
    GetExitCodeThread(t, &code);
    printf(" exit %lu\n", code);
    CloseHandle(t);
    CloseHandle(ev);
}

static void round1603(const wchar_t *exe) {
    learn_modules();
    get_child(exe, "nosusp event", L"event", "ntdll.dll", "NtWaitForSingleObject");
    get_child(exe, "nosusp multi", L"multi", "ntdll.dll", "NtWaitForMultipleObjects");
    get_child(exe, "nosusp alert", L"alert", "ntdll.dll", "NtDelayExecution");
    get_child(exe, "nosusp message", L"message", "win32u.dll", "NtUserGetMessage");
    get_child(exe, "nosusp read", L"read", "ntdll.dll", "NtReadFile");
    own_unsuspended(0);
    set_child_unsuspended(exe, "nosusp set control", PC_CONTROL);
    set_child_unsuspended(exe, "nosusp set integer", PC_INTEGER);
    set_child_unsuspended(exe, "nosusp set unchanged", UNCHANGED_FULL);
    own_unsuspended(1);
}

/* Round 1602 (#1602): the other waits a UI or I/O thread sleeps in,
 * read without SuspendThread as round 1603's: MsgWaitForMultipleObjectsEx
 * with a handle and with none, MsgWaitForMultipleObjects, WaitMessage,
 * GetMessage again; a blocking ReadFile of a pipe, of a console's input
 * (and ReadConsoleW), of a socket, and recv. For each the PC's module and
 * the export it is in (the nearest one at or below it), what is at the
 * stack pointer (its module and nearest export); x64: for a thread of
 * the probe's own process suspended in each, whether its PC has a
 * function table entry and the modules a virtual unwind from its context
 * goes through to the image. `ctx1108.exe round1602`. */
static const char *nearest(ULONG_PTR pc, ULONG_PTR *off) {
    int i;
    for (i = 0; i < MODULES; i++) {
        BYTE *base = (BYTE *)m_lo[i];
        IMAGE_NT_HEADERS *nt;
        IMAGE_DATA_DIRECTORY *d;
        IMAGE_EXPORT_DIRECTORY *ex;
        DWORD *fns, *names, best = 0, k, rva = (DWORD)(pc - m_lo[i]);
        WORD *ords;
        const char *name = NULL;
        if (!base || pc < m_lo[i] || pc >= m_hi[i]) continue;
        nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
        d = &nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT];
        if (!d->VirtualAddress) return NULL;
        ex = (IMAGE_EXPORT_DIRECTORY *)(base + d->VirtualAddress);
        fns = (DWORD *)(base + ex->AddressOfFunctions);
        names = (DWORD *)(base + ex->AddressOfNames);
        ords = (WORD *)(base + ex->AddressOfNameOrdinals);
        for (k = 0; k < ex->NumberOfNames; k++) {
            DWORD f = fns[ords[k]];
            /* (Not a forwarder; of two names at one address the first, Nt before Zw.) */
            if (f >= d->VirtualAddress && f < d->VirtualAddress + d->Size) continue;
            if (f <= rva && (f > best || !name)) {
                best = f;
                name = (const char *)(base + names[k]);
            }
        }
        *off = rva - best;
        return name;
    }
    return NULL;
}

static void say_where(const char *tag, HANDLE process, CONTEXT *c) {
    ULONG_PTR off = 0, at = rd(process, SP(c), sizeof(ULONG_PTR));
    const char *fn = nearest(PC(c), &off);
    printf("%s: pc %s", tag, module_of(PC(c)));
    if (fn) printf(" %s+0x%lx", fn, (unsigned long)off);
    printf(" [sp] %s", module_of(at));
    fn = nearest(at, &off);
    if (fn) printf(" after %s", fn);
    printf("\n");
}

static void where_child(const wchar_t *exe, const char *tag, const wchar_t *mode) {
    const wchar_t *name = ev_name();
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, name);
    PROCESS_INFORMATION pi = start_waiting(exe, mode, name);
    CONTEXT *c = fresh(CONTEXT_ALL);
    BOOL ok = GetThreadContext(pi.hThread, c);
    printf("%s: get -> %d\n", tag, ok);
    say_where(tag, pi.hProcess, c);
    say_context(tag, c);
    SetEvent(ev);
    printf("%s: exit %lu\n", tag, finish(&pi, 2000));
    CloseHandle(ev);
}

/* A connected TCP socket on the loopback (the accepting end), or
 * INVALID_SOCKET. */
static SOCKET sock_pair(void) {
    WSADATA w;
    SOCKET l, c;
    struct sockaddr_in a;
    int len = sizeof a;
    if (WSAStartup(MAKEWORD(2, 2), &w)) return INVALID_SOCKET;
    memset(&a, 0, sizeof a);
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    l = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (bind(l, (struct sockaddr *)&a, sizeof a) || listen(l, 1) || getsockname(l, (struct sockaddr *)&a, &len)) return INVALID_SOCKET;
    c = socket(AF_INET, SOCK_STREAM, IPPROTO_TCP);
    if (connect(c, (struct sockaddr *)&a, sizeof a)) return INVALID_SOCKET;
    return accept(l, NULL, NULL);
}

/* Round 1602's waits in a child: the result + 100 (300, 400...) as the exit code. */
static int wait1602(const wchar_t *mode, const wchar_t *name) {
    HANDLE ev = OpenEventW(SYNCHRONIZE, FALSE, name);
    char b[4];
    wchar_t wb[4];
    DWORD n;
    MSG m;
    if (!wcscmp(mode, L"msgwait")) return 100 + MsgWaitForMultipleObjectsEx(1, &ev, INFINITE, QS_ALLINPUT, 0);
    if (!wcscmp(mode, L"msgwait0")) return 100 + MsgWaitForMultipleObjectsEx(0, NULL, INFINITE, QS_ALLINPUT, 0);
    if (!wcscmp(mode, L"msgwaitold")) return 100 + MsgWaitForMultipleObjects(1, &ev, FALSE, INFINITE, QS_ALLINPUT);
    if (!wcscmp(mode, L"waitmessage")) {
        WaitMessage();
        return 300;
    }
    if (!wcscmp(mode, L"getmessage")) {
        GetMessageW(&m, NULL, 0, 0);
        return 300;
    }
    if (!wcscmp(mode, L"conread") || !wcscmp(mode, L"conreadw")) {
        HANDLE in;
        FreeConsole();
        if (!AllocConsole()) return 501;
        in = CreateFileW(L"CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        if (in == INVALID_HANDLE_VALUE) return 502;
        if (!wcscmp(mode, L"conreadw")) return ReadConsoleW(in, wb, 1, &n, NULL) ? 400 : 410;
        return ReadFile(in, b, 1, &n, NULL) ? 400 : 410;
    }
    if (!wcscmp(mode, L"sockread") || !wcscmp(mode, L"recv")) {
        SOCKET s = sock_pair();
        if (s == INVALID_SOCKET) return 503;
        if (!wcscmp(mode, L"recv")) return recv(s, b, 1, 0) == 1 ? 420 : 430;
        return ReadFile((HANDLE)s, b, 1, &n, NULL) ? 400 : 410;
    }
    return 99;
}

#ifdef _WIN64
static HANDLE own_pipe, own_pipe_w;

static DWORD WINAPI own_kind(LPVOID p) {
    int k = (int)(ULONG_PTR)p;
    MSG m;
    char b[4];
    DWORD n;
    if (k == 0) {
        GetMessageW(&m, NULL, 0, 0);
        return 300;
    }
    if (k == 1) return 100 + MsgWaitForMultipleObjectsEx(0, NULL, INFINITE, QS_ALLINPUT, 0);
    if (k == 2) {
        WaitMessage();
        return 300;
    }
    ReadFile(own_pipe, b, 1, &n, NULL);
    return 400;
}

/* A thread of the probe's own process waiting in kind `k` (GetMessage,
 * MsgWaitForMultipleObjectsEx, WaitMessage, a pipe's ReadFile),
 * suspended: its PC, and a virtual unwind from its context to the image
 * ("leaf" a frame with no function table entry, its return address at
 * the stack pointer). */
static void own_walk(const char *tag, int k) {
    HANDLE t;
    DWORD id, code = 0, n;
    CONTEXT *c = fresh(CONTEXT_ALL);
    ULONG64 base, frame;
    ULONG_PTR off;
    PRUNTIME_FUNCTION f;
    PVOID data;
    const char *fn;
    int i;
    if (k == 3) CreatePipe(&own_pipe, &own_pipe_w, NULL, 0);
    t = CreateThread(NULL, 0, own_kind, (LPVOID)(ULONG_PTR)k, 0, &id);
    learn(GetCurrentProcess(), t);
    Sleep(500);
    SuspendThread(t);
    GetThreadContext(t, c);
    fn = nearest(c->Rip, &off);
    printf("%s: pc %s", tag, module_of(c->Rip));
    if (fn) printf(" %s+0x%lx", fn, (unsigned long)off);
    printf(" pdata %d walk", RtlLookupFunctionEntry(c->Rip, &base, NULL) != NULL);
    for (i = 0; i < 8; i++) {
        f = RtlLookupFunctionEntry(c->Rip, &base, NULL);
        if (f) {
            RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, c->Rip, f, c, &data, &frame, NULL);
        } else {
            c->Rip = *(ULONG64 *)c->Rsp;
            c->Rsp += 8;
        }
        printf(" %s%s", f ? "" : "leaf>", module_of(c->Rip));
        if (!strcmp(module_of(c->Rip), "image") || !c->Rip) break;
    }
    printf("\n");
    ResumeThread(t);
    if (k == 3)
        WriteFile(own_pipe_w, "x", 1, &n, NULL);
    else
        PostThreadMessageW(id, WM_USER, 0, 0);
    if (WaitForSingleObject(t, 2000) != WAIT_OBJECT_0) TerminateThread(t, 7);
    WaitForSingleObject(t, 1000);
    GetExitCodeThread(t, &code);
    printf("%s: exit %lu\n", tag, code);
    CloseHandle(t);
}
#endif

static void round1602(const wchar_t *exe) {
    learn_modules();
    where_child(exe, "r1602 message", L"getmessage");
    where_child(exe, "r1602 msgwait", L"msgwait");
    where_child(exe, "r1602 msgwait0", L"msgwait0");
    where_child(exe, "r1602 msgwaitold", L"msgwaitold");
    where_child(exe, "r1602 waitmessage", L"waitmessage");
    where_child(exe, "r1602 read", L"read");
    where_child(exe, "r1602 conread", L"conread");
    where_child(exe, "r1602 conreadw", L"conreadw");
    where_child(exe, "r1602 sockread", L"sockread");
    where_child(exe, "r1602 recv", L"recv");
#ifdef _WIN64
    own_walk("r1602 walk message", 0);
    own_walk("r1602 walk msgwait0", 1);
    own_walk("r1602 walk waitmessage", 2);
    own_walk("r1602 walk read", 3);
#endif
}

/* Round 1105 (#1105, #1106): SetThreadContext of the calling thread (a
 * child of the probe does it to itself and a recording stub, or its own
 * code, stores the registers it then has: CONTEXT_CONTROL, with
 * CONTEXT_INTEGER, CONTEXT_INTEGER alone, and the context GetThreadContext
 * gave the thread itself set back); ContextFlags without the processor's
 * bit, CONTEXT_XSTATE in a plain CONTEXT and from InitializeContext,
 * CONTEXT_EXCEPTION_REQUEST, segment selectors, EFlags and the debug
 * registers set and read back on a suspended thread; hardware breakpoints
 * (execute, write, read/write) set through Dr7 on a thread created
 * suspended and by a thread on itself, what the exception says and
 * whether it comes back; a thread's x87 and SSE state after
 * fninit/fld1/fldpi/fldz (FloatSave and ExtendedRegisters for x86,
 * FltSave for x64) and set through each view. */
static volatile ULONG_PTR rec[16], rec2[4];
static volatile LONG passes, hw_var;
static CONTEXT *gc;

static int mov_rax_from(unsigned char *code, int n, int reg) {
#ifdef _WIN64
    code[n++] = reg >= 8 ? 0x4C : 0x48;
#endif
    code[n++] = 0x89;
    code[n++] = (unsigned char)(0xC0 | ((reg & 7) << 3));
    return n;
}

/* mov [at], rax (x86: eax) */
static int store_at(unsigned char *code, int n, ULONG_PTR at) {
#ifdef _WIN64
    code[n++] = 0x48;
#endif
    code[n++] = 0xA3;
    return put(code, n, &at, sizeof at);
}

/* mov reg, imm (pointer-sized) */
static int mov_imm(unsigned char *code, int n, int reg, ULONG_PTR v) {
#ifdef _WIN64
    code[n++] = reg >= 8 ? 0x49 : 0x48;
#endif
    code[n++] = (unsigned char)(0xB8 + (reg & 7));
    return put(code, n, &v, sizeof v);
}

#ifdef _WIN64
static const int rec_regs[] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 12};
#else
static const int rec_regs[] = {0, 1, 2, 3, 4, 5, 6, 7};
#endif
#define NREC ((int)(sizeof rec_regs / sizeof rec_regs[0]))

/* Stores the registers into rec[0..] (rax first). */
static int record(unsigned char *code, int n) {
    int i;
    n = store_at(code, n, (ULONG_PTR)&rec[0]);
    for (i = 1; i < NREC; i++) {
        n = mov_rax_from(code, n, rec_regs[i]);
        n = store_at(code, n, (ULONG_PTR)&rec[i]);
    }
#ifdef _WIN64
    /* (Round 1105b: r9, r10, r11.) */
    for (i = 0; i < 3; i++) {
        n = mov_rax_from(code, n, 9 + i);
        n = store_at(code, n, (ULONG_PTR)&rec2[i]);
    }
#endif
    return n;
}

static void set_integers(CONTEXT *c) {
#ifdef _WIN64
    c->Rax = 0x55, c->Rcx = 0x1111, c->Rdx = 0x4444, c->Rbx = 0x3333, c->Rbp = 0x5555, c->Rsi = 0x6666, c->Rdi = 0x7777, c->R8 = 0x8888, c->R12 = 0xCCCC;
#else
    c->Eax = 0x55, c->Ecx = 0x1111, c->Edx = 0x4444, c->Ebx = 0x3333, c->Ebp = 0x5555, c->Esi = 0x6666, c->Edi = 0x7777;
#endif
}

/* The child's side of round 1105: `how` 1 CONTEXT_CONTROL to a recording
 * stub, 2 CONTROL|INTEGER to it, 3 INTEGER alone from a stub that calls
 * SetThreadContext and records what it has after, 4 and 5 the context
 * GetThreadContext gave the thread set back (CONTROL; FULL). */
static int self_child(int how) {
    unsigned char *code = (unsigned char *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    int n = 0;
    BOOL ok;
    gc = (CONTEXT *)_aligned_malloc(sizeof(CONTEXT), 16);
    memset(gc, 0, sizeof *gc);
    if (how == 1 || how == 2) {
        n = record(code, n);
        n = mov_imm(code, n, 0, 1);
        n = store_at(code, n, (ULONG_PTR)&rec[15]);
        n = put(code, n, "\xEB\xFE", 2);
        gc->ContextFlags = CONTEXT_FULL;
        rec[12] = GetThreadContext(GetCurrentThread(), gc);
        PC(gc) = (ULONG_PTR)code;
#ifdef _WIN64
        SP(gc) = ((SP(gc) - 0x1000) & ~(ULONG_PTR)15) - 8;
#else
        SP(gc) = (SP(gc) - 0x1000) & ~(ULONG_PTR)15;
#endif
        rec[11] = SP(gc);
        rec[10] = (ULONG_PTR)code;
        /* (Round 1105c: R11 against the EFlags set, 0x2C7 here.) */
        gc->EFlags = 0x2C7;
        rec2[3] = gc->EFlags;
        set_integers(gc);
        gc->ContextFlags = how == 1 ? CONTEXT_CONTROL : CONTEXT_CONTROL | CONTEXT_INTEGER;
        ok = SetThreadContext(GetCurrentThread(), gc);
        rec[13] = 0x100 + ok;
        rec[14] = ok ? 0 : GetLastError();
        rec[15] = 2;
        Sleep(INFINITE);
    }
    if (how == 3) {
#ifdef _WIN64
        /* push rbx rbp rsi rdi r12 r13 r14 r15; sub rsp, 0x28 */
        n = put(code, n, "\x53\x55\x56\x57\x41\x54\x41\x55\x41\x56\x41\x57\x48\x83\xEC\x28", 16);
        n = mov_imm(code, n, 3, 1), n = mov_imm(code, n, 5, 2), n = mov_imm(code, n, 6, 3), n = mov_imm(code, n, 7, 4), n = mov_imm(code, n, 12, 5);
        n = mov_imm(code, n, 1, (ULONG_PTR)-2);
        n = mov_imm(code, n, 2, (ULONG_PTR)gc);
        n = mov_imm(code, n, 0, (ULONG_PTR)SetThreadContext);
        n = put(code, n, "\xFF\xD0", 2);
        n = record(code, n);
        n = put(code, n, "\x48\x83\xC4\x28\x41\x5F\x41\x5E\x41\x5D\x41\x5C\x5F\x5E\x5D\x5B\xC3", 17);
#else
        n = put(code, n, "\x53\x55\x56\x57", 4);
        n = mov_imm(code, n, 3, 1), n = mov_imm(code, n, 5, 2), n = mov_imm(code, n, 6, 3), n = mov_imm(code, n, 7, 4);
        code[n++] = 0x68;
        n = put(code, n, &gc, 4);
        n = put(code, n, "\x68\xFE\xFF\xFF\xFF", 5);
        n = mov_imm(code, n, 0, (ULONG_PTR)SetThreadContext);
        n = put(code, n, "\xFF\xD0", 2);
        n = record(code, n);
        n = put(code, n, "\x5F\x5E\x5D\x5B\xC3", 5);
#endif
        gc->ContextFlags = CONTEXT_FULL;
        rec[12] = GetThreadContext(GetCurrentThread(), gc);
        set_integers(gc);
        gc->ContextFlags = CONTEXT_INTEGER;
        ((void (*)(void))code)();
        rec[15] = 1;
        Sleep(INFINITE);
    }
    if (how == 4 || how == 5) {
        LONG p;
        gc->ContextFlags = CONTEXT_FULL;
        ok = GetThreadContext(GetCurrentThread(), gc);
        p = ++passes;
        if (p > 3) ExitProcess(9);
        rec[p] = 0x100 + ok;
        rec[5 + p] = ok ? 0 : GetLastError();
        if (p == 1) {
            rec[9] = PC(gc);
            rec[10] = SP(gc);
            gc->ContextFlags = how == 4 ? CONTEXT_CONTROL : CONTEXT_FULL;
            ok = SetThreadContext(GetCurrentThread(), gc);
            rec[13] = 0x100 + ok;
            rec[14] = ok ? 0 : GetLastError();
        }
        rec[0] = passes;
        rec[15] = 1;
        Sleep(INFINITE);
    }
    return 1;
}

static void self_round(const wchar_t *exe, const char *tag, int how) {
    wchar_t m[32];
    PROCESS_INFORMATION pi;
    ULONG_PTR r[16];
    char b[12][24];
    int t;
    swprintf(m, 32, L"self1105 %d", how);
    pi = start(exe, m, 0);
    learn(pi.hProcess, pi.hThread);
    for (t = 0; t < 150; t++) {
        memset(r, 0, sizeof r);
        ReadProcessMemory(pi.hProcess, (LPCVOID)theirs(rec), r, sizeof r, NULL);
        if (r[15] || WaitForSingleObject(pi.hProcess, 20) == WAIT_OBJECT_0) break;
    }
    if (how <= 3) {
        printf("%s: get %lu returned %lx error %lu state %lu", tag, (unsigned long)r[12], (unsigned long)r[13], (unsigned long)r[14], (unsigned long)r[15]);
        if (r[15] == 1) {
#ifdef _WIN64
            printf(" rax %s rcx %s rdx %s rbx %s sp %s sp-same %d rbp %s rsi %s rdi %s r8 %s r12 %s", cls(r[0], b[0]), cls(r[1], b[1]), cls(r[2], b[2]), cls(r[3], b[3]),
                   cls(r[4], b[4]), r[4] == r[11], cls(r[5], b[5]), cls(r[6], b[6]), cls(r[7], b[7]), cls(r[8], b[8]), cls(r[9], b[9]));
#else
            printf(" eax %s ecx %s edx %s ebx %s sp %s sp-same %d ebp %s esi %s edi %s", cls(r[0], b[0]), cls(r[1], b[1]), cls(r[2], b[2]), cls(r[3], b[3]), cls(r[4], b[4]),
                   r[4] == r[11], cls(r[5], b[5]), cls(r[6], b[6]), cls(r[7], b[7]));
#endif
        }
    } else {
        ULONG_PTR f = (ULONG_PTR)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtGetContextThread");
        printf("%s: passes %lu get %lx %lx %lx error %lu %lu set %lx error %lu pc %s", tag, (unsigned long)r[0], (unsigned long)r[1], (unsigned long)r[2], (unsigned long)r[3],
               (unsigned long)r[6], (unsigned long)r[7], (unsigned long)r[13], (unsigned long)r[14], module_of(r[9]));
        if (r[9] - f < 0x40) printf(" NtGetContextThread+0x%lx", (unsigned long)(r[9] - f));
        printf(" sp %s", cls(r[10], b[0]));
    }
    printf(" exit %lu\n", finish(&pi, 0));
}

static CONTEXT *buf1105(DWORD flags) {
    static CONTEXT *c;
    if (!c) c = (CONTEXT *)_aligned_malloc(0x4000, 64);
    memset(c, 0, 0x4000);
    memset(c, 0xCC, sizeof *c);
    c->ContextFlags = flags;
    return c;
}

static DWORD WINAPI spinner(LPVOID p) {
    (void)p;
    for (;;) InterlockedIncrement(&spins);
}

static HANDLE own_spinner(void) {
    LONG before = spins;
    HANDLE t = CreateThread(NULL, 0, spinner, NULL, 0, NULL);
    int i;
    for (i = 0; i < 200 && spins == before; i++) Sleep(10);
    SuspendThread(t);
    return t;
}

static void say_get(const char *tag, HANDLE t, DWORD flags) {
    CONTEXT *c = buf1105(flags);
    BOOL ok = GetThreadContext(t, c);
    printf("%s 0x%lx: get %d error %lu flags 0x%lx\n", tag, flags, ok, ok ? 0 : GetLastError(), c->ContextFlags);
}

#ifdef _WIN64
#define ARCHBIT CONTEXT_AMD64
#define DR_HIGH 0xFFFF800000001000ull
#else
#define ARCHBIT CONTEXT_i386
#define DR_HIGH 0x80001000ul
#endif

static void flags_round(void) {
    HANDLE t = own_spinner(), ev = CreateEventW(NULL, FALSE, FALSE, NULL), w;
    CONTEXT *c;
    BOOL ok;
    DWORD len = 0;
    void *xbuf;
    CONTEXT *xc = NULL;
    say_get("flags spin", t, CONTEXT_CONTROL & ~ARCHBIT);
    say_get("flags spin", t, CONTEXT_INTEGER & ~ARCHBIT);
    say_get("flags spin", t, ARCHBIT | 0x40);
    say_get("flags spin", t, CONTEXT_CONTROL | 0x40);
    say_get("flags spin", t, CONTEXT_CONTROL | CONTEXT_EXCEPTION_REQUEST);
    say_get("flags spin", t, CONTEXT_CONTROL | 0x80);
    say_get("flags spin", t, CONTEXT_CONTROL | 0x01000000);
    say_get("flags self", GetCurrentThread(), CONTEXT_CONTROL | CONTEXT_EXCEPTION_REQUEST);
    say_get("flags self", GetCurrentThread(), CONTEXT_CONTROL & ~ARCHBIT);
    w = CreateThread(NULL, 0, own_waiter, ev, 0, NULL);
    Sleep(300);
    SuspendThread(w);
    say_get("flags waiting", w, CONTEXT_CONTROL | CONTEXT_EXCEPTION_REQUEST);
    ResumeThread(w);
    SetEvent(ev);
    WaitForSingleObject(w, 2000);
    CloseHandle(w);
    /* SetThreadContext of the suspended spinner. */
    c = buf1105(CONTEXT_FULL);
    GetThreadContext(t, c);
    c->ContextFlags = CONTEXT_CONTROL & ~ARCHBIT;
    ok = SetThreadContext(t, c);
    printf("flags set 0x%lx: set %d error %lu\n", c->ContextFlags, ok, ok ? 0 : GetLastError());
    c->ContextFlags = ARCHBIT | 0x40;
    ok = SetThreadContext(t, c);
    printf("flags set 0x%lx: set %d error %lu\n", (unsigned long)(ARCHBIT | 0x40), ok, ok ? 0 : GetLastError());
    c->ContextFlags = CONTEXT_CONTROL | 0x40;
    ok = SetThreadContext(t, c);
    printf("flags set 0x%lx: set %d error %lu\n", (unsigned long)(CONTEXT_CONTROL | 0x40), ok, ok ? 0 : GetLastError());
    c->ContextFlags = ARCHBIT;
    ok = SetThreadContext(GetCurrentThread(), c);
    printf("flags set self 0x%lx: set %d error %lu\n", (unsigned long)ARCHBIT, ok, ok ? 0 : GetLastError());
    /* InitializeContext with CONTEXT_XSTATE. */
    InitializeContext(NULL, CONTEXT_ALL | CONTEXT_XSTATE, NULL, &len);
    xbuf = malloc(len);
    ok = InitializeContext(xbuf, CONTEXT_ALL | CONTEXT_XSTATE, &xc, &len);
    printf("xstate init: ok %d len-nonzero %d", ok, len != 0);
    if (ok) {
        DWORD64 mask = 0;
        ok = GetThreadContext(t, xc);
        GetXStateFeaturesMask(xc, &mask);
        printf(" get %d error %lu flags 0x%lx mask-legacy 0x%llx", ok, ok ? 0 : GetLastError(), xc->ContextFlags, (unsigned long long)(mask & 3));
        xc->ContextFlags = CONTEXT_CONTROL | CONTEXT_XSTATE;
        ok = SetThreadContext(t, xc);
        printf(" set %d error %lu", ok, ok ? 0 : GetLastError());
    }
    printf("\n");
    free(xbuf);
    /* Segments, EFlags (the thread is never resumed after these). */
    c = buf1105(CONTEXT_FULL | CONTEXT_SEGMENTS);
    GetThreadContext(t, c);
#ifdef _WIN64
    c->SegDs = 0x23, c->SegEs = 0, c->SegFs = 0x2B, c->SegGs = 0x53, c->SegCs = 0x23, c->SegSs = 0x23;
#else
    c->SegDs = 0x53, c->SegEs = 0, c->SegFs = 0x2B, c->SegGs = 0x23, c->SegCs = 0x1B, c->SegSs = 0x53;
#endif
    c->EFlags = 0xFFFFFFFF;
    c->ContextFlags = CONTEXT_CONTROL | CONTEXT_SEGMENTS;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_CONTROL | CONTEXT_SEGMENTS);
    GetThreadContext(t, c);
    printf("segments set %d: cs 0x%x ds 0x%x es 0x%x fs 0x%x gs 0x%x ss 0x%x eflags 0x%lx\n", ok, (unsigned)c->SegCs, (unsigned)c->SegDs, (unsigned)c->SegEs, (unsigned)c->SegFs,
           (unsigned)c->SegGs, (unsigned)c->SegSs, (unsigned long)c->EFlags);
    TerminateThread(t, 0);
    CloseHandle(t);
    CloseHandle(ev);
}

static void dr_round(void) {
    static const ULONG_PTR pairs[][2] = {
        {0, 0x55}, {0xF, 0xAA}, {0x4000, 0x300}, {0x2000, 0x2000}, {0xFFFF0FF0, 0xFFFF0000}, {0, 0xD0001}, {0, 0x400},
#ifdef _WIN64
        {0, 0xFFFFFFFF00000001ull},
#endif
    };
    HANDLE t = own_spinner();
    CONTEXT *c = buf1105(CONTEXT_DEBUG_REGISTERS);
    BOOL ok;
    int i;
    c->Dr0 = 0x1001, c->Dr1 = (ULONG_PTR)&spins, c->Dr2 = DR_HIGH, c->Dr3 = 0x7FFE0000, c->Dr6 = (ULONG_PTR)-1, c->Dr7 = (ULONG_PTR)-1;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_DEBUG_REGISTERS);
    GetThreadContext(t, c);
    printf("dr all-ones set %d: dr0 0x%llx dr1-same %d dr2 0x%llx dr3 0x%llx dr6 0x%llx dr7 0x%llx\n", ok, (unsigned long long)c->Dr0, c->Dr1 == (ULONG_PTR)&spins,
           (unsigned long long)c->Dr2, (unsigned long long)c->Dr3, (unsigned long long)c->Dr6, (unsigned long long)c->Dr7);
    for (i = 0; i < (int)(sizeof pairs / sizeof pairs[0]); i++) {
        c = buf1105(CONTEXT_DEBUG_REGISTERS);
        c->Dr0 = 0x1000, c->Dr1 = 0x2000, c->Dr2 = 0x3000, c->Dr3 = 0x4000, c->Dr6 = pairs[i][0], c->Dr7 = pairs[i][1];
        ok = SetThreadContext(t, c);
        c = buf1105(CONTEXT_DEBUG_REGISTERS);
        GetThreadContext(t, c);
        printf("dr set dr6 0x%llx dr7 0x%llx -> %d: dr0 0x%llx dr3 0x%llx dr6 0x%llx dr7 0x%llx\n", (unsigned long long)pairs[i][0], (unsigned long long)pairs[i][1], ok,
               (unsigned long long)c->Dr0, (unsigned long long)c->Dr3, (unsigned long long)c->Dr6, (unsigned long long)c->Dr7);
    }
    /* CONTEXT_CONTROL alone leaves them. */
    c = buf1105(CONTEXT_CONTROL);
    GetThreadContext(t, c);
    c->Dr7 = 0;
    SetThreadContext(t, c);
    c = buf1105(CONTEXT_DEBUG_REGISTERS);
    GetThreadContext(t, c);
    printf("dr after a CONTROL set: dr0 0x%llx dr7 0x%llx\n", (unsigned long long)c->Dr0, (unsigned long long)c->Dr7);
    /* (Round 1105b.) Set, then the thread runs a while and is read again. */
    c = buf1105(CONTEXT_DEBUG_REGISTERS);
    c->Dr0 = (ULONG_PTR)&spins, c->Dr1 = c->Dr2 = c->Dr3 = c->Dr6 = 0, c->Dr7 = 0x55;
    SetThreadContext(t, c);
    ResumeThread(t);
    Sleep(100);
    SuspendThread(t);
    c = buf1105(CONTEXT_DEBUG_REGISTERS);
    GetThreadContext(t, c);
    printf("dr after running: dr0-same %d dr6 0x%llx dr7 0x%llx\n", c->Dr0 == (ULONG_PTR)&spins, (unsigned long long)c->Dr6, (unsigned long long)c->Dr7);
    TerminateThread(t, 0);
    CloseHandle(t);
}

/* Hardware breakpoints. */
static unsigned char *hw_code;
static volatile LONG hw_hits, hw_mode;
static ULONG_PTR hw_addr[4], hw_dr6[4], hw_dr7[4], hw_ef[4], hw_pc[4];
static DWORD hw_np[4], hw_cf[4];
enum { HW_KEEP, HW_RF, HW_CLEAR };

static LONG CALLBACK hw_veh(EXCEPTION_POINTERS *e) {
    LONG i;
    if (e->ExceptionRecord->ExceptionCode != EXCEPTION_SINGLE_STEP) return EXCEPTION_CONTINUE_SEARCH;
    i = InterlockedIncrement(&hw_hits) - 1;
    if (i < 4) {
        hw_addr[i] = (ULONG_PTR)e->ExceptionRecord->ExceptionAddress;
        hw_pc[i] = PC(e->ContextRecord);
        hw_dr6[i] = e->ContextRecord->Dr6;
        hw_dr7[i] = e->ContextRecord->Dr7;
        hw_ef[i] = e->ContextRecord->EFlags;
        hw_np[i] = e->ExceptionRecord->NumberParameters;
        hw_cf[i] = e->ContextRecord->ContextFlags;
    }
    if (i >= 2 || hw_mode == HW_CLEAR) {
        e->ContextRecord->Dr7 = 0;
        e->ContextRecord->EFlags |= 0x10000;
    } else if (hw_mode == HW_RF) {
        e->ContextRecord->EFlags |= 0x10000;
    }
    return EXCEPTION_CONTINUE_EXECUTION;
}

static void say_hits(const char *tag, ULONG_PTR base) {
    LONG i;
    printf("%s: hits %ld", tag, hw_hits);
    for (i = 0; i < hw_hits && i < 4; i++)
        printf(" [addr +0x%lx pc +0x%lx dr6 0x%llx dr7 0x%llx rf %d tf %d params %lu flags 0x%lx]", (unsigned long)(hw_addr[i] - base), (unsigned long)(hw_pc[i] - base),
               (unsigned long long)hw_dr6[i], (unsigned long long)hw_dr7[i], (hw_ef[i] & 0x10000) != 0, (hw_ef[i] & 0x100) != 0, hw_np[i], hw_cf[i]);
    printf("\n");
}

static DWORD WINAPI hw_caller(LPVOID p) {
    int (*f)(void) = (int (*)(void))hw_code;
    (void)p;
    return f() + f();
}

/* The thread sets its own debug registers (dr0..dr3 at `which`, Dr7
 * `dr7`) and calls the stub at `off` twice. */
static ULONG_PTR self_which, self_at, self_dr7, self_off;
static DWORD self_set, self_back7, self_back_same;
static DWORD WINAPI hw_self(LPVOID p) {
    CONTEXT *c = (CONTEXT *)_aligned_malloc(sizeof(CONTEXT), 16);
    void (*f)(void) = (void (*)(void))(hw_code + self_off);
    (void)p;
    memset(c, 0, sizeof *c);
    c->ContextFlags = CONTEXT_DEBUG_REGISTERS;
    (&c->Dr0)[self_which] = self_at;
    c->Dr7 = self_dr7;
    self_set = SetThreadContext(GetCurrentThread(), c);
    memset(c, 0, sizeof *c);
    c->ContextFlags = CONTEXT_DEBUG_REGISTERS;
    GetThreadContext(GetCurrentThread(), c);
    self_back7 = (DWORD)c->Dr7;
    self_back_same = (&c->Dr0)[self_which] == self_at;
    f();
    f();
    return 0;
}

static void hw_self_run(const char *tag, int mode, int which, ULONG_PTR at, ULONG_PTR dr7, ULONG_PTR off) {
    HANDLE t;
    DWORD w;
    hw_hits = 0, hw_mode = mode;
    self_which = which, self_at = at, self_dr7 = dr7, self_off = off;
    t = CreateThread(NULL, 0, hw_self, NULL, 0, NULL);
    w = WaitForSingleObject(t, 5000);
    printf("%s: wait %lu set %lu back dr7 0x%lx same %lu ", tag, w, self_set, self_back7, self_back_same);
    say_hits("", (ULONG_PTR)hw_code + off);
    CloseHandle(t);
}

static void hw_round(void) {
    HANDLE t;
    CONTEXT *c;
    BOOL ok;
    DWORD code;
    int n;
    PVOID veh = AddVectoredExceptionHandler(1, hw_veh);
    hw_code = (unsigned char *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    /* +0: mov eax, 7; nop; ret.  +0x40: write hw_var.  +0x80: read it. */
    put(hw_code, 0, "\xB8\x07\x00\x00\x00\x90\xC3", 7);
#ifdef _WIN64
    n = mov_imm(hw_code, 0x40, 0, (ULONG_PTR)&hw_var);
    put(hw_code, n, "\xC7\x00\x05\x00\x00\x00\x90\xC3", 8);
    n = mov_imm(hw_code, 0x80, 0, (ULONG_PTR)&hw_var);
    put(hw_code, n, "\x8B\x00\x90\xC3", 4);
#else
    {
        ULONG_PTR at = (ULONG_PTR)&hw_var;
        n = put(hw_code, 0x40, "\xC7\x05", 2);
        n = put(hw_code, n, &at, 4);
        put(hw_code, n, "\x05\x00\x00\x00\x90\xC3", 6);
        n = put(hw_code, 0x80, "\xA1", 1);
        n = put(hw_code, n, &at, 4);
        put(hw_code, n, "\x90\xC3", 2);
    }
#endif
    FlushInstructionCache(GetCurrentProcess(), hw_code, 0x100);
    /* Set on a thread created suspended; the exception left as it is. */
    hw_hits = 0, hw_mode = HW_KEEP;
    t = CreateThread(NULL, 0, hw_caller, NULL, CREATE_SUSPENDED, NULL);
    c = buf1105(CONTEXT_DEBUG_REGISTERS);
    c->Dr0 = (ULONG_PTR)hw_code, c->Dr1 = c->Dr2 = c->Dr3 = c->Dr6 = 0, c->Dr7 = 1;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_DEBUG_REGISTERS);
    GetThreadContext(t, c);
    printf("hw exec other: set %d dr0-same %d dr7 0x%llx dr6 0x%llx", ok, c->Dr0 == (ULONG_PTR)hw_code, (unsigned long long)c->Dr7, (unsigned long long)c->Dr6);
    ResumeThread(t);
    WaitForSingleObject(t, 5000);
    GetExitCodeThread(t, &code);
    printf(" exit %lu ", code);
    say_hits("", (ULONG_PTR)hw_code);
    CloseHandle(t);
    /* RF set by the handler; then Dr7 cleared by it. */
    hw_self_run("hw exec self rf", HW_RF, 0, (ULONG_PTR)hw_code, 1, 0);
    hw_self_run("hw exec self clear", HW_CLEAR, 0, (ULONG_PTR)hw_code, 1, 0);
    hw_self_run("hw exec self global", HW_CLEAR, 3, (ULONG_PTR)hw_code, 0x80, 0);
    hw_self_run("hw exec self off-start", HW_CLEAR, 0, (ULONG_PTR)hw_code + 5, 1, 0);
    hw_self_run("hw write", HW_CLEAR, 1, (ULONG_PTR)&hw_var, 0x4 | (1 << 20) | (3 << 22), 0x40);
    hw_self_run("hw write keep", HW_KEEP, 1, (ULONG_PTR)&hw_var, 0x4 | (1 << 20) | (3 << 22), 0x40);
    hw_self_run("hw read", HW_CLEAR, 2, (ULONG_PTR)&hw_var, 0x10 | (3 << 24) | (3 << 26), 0x80);
    hw_self_run("hw read on write-only", HW_CLEAR, 2, (ULONG_PTR)&hw_var, 0x10 | (1 << 24) | (3 << 26), 0x80);
    hw_self_run("hw write on rw", HW_CLEAR, 2, (ULONG_PTR)&hw_var, 0x10 | (3 << 24) | (3 << 26), 0x40);
    RemoveVectoredExceptionHandler(veh);
}

/* x87 and SSE. */
static void say_x87(const char *tag, CONTEXT *c, ULONG_PTR stub) {
    int i;
#ifdef _WIN64
    XMM_SAVE_AREA32 *f = &c->FltSave;
    printf("%s: fcw 0x%x fsw 0x%x ftw 0x%x fop 0x%x fip-lo stub+0x%lx fip-sel 0x%x fdp 0x%lx fds 0x%x mxcsr 0x%lx mask 0x%lx ctx-mxcsr 0x%lx st0", tag, f->ControlWord,
           f->StatusWord, f->TagWord, f->ErrorOpcode, (unsigned long)(f->ErrorOffset - (DWORD)stub), f->ErrorSelector, (unsigned long)f->DataOffset, f->DataSelector,
           (unsigned long)f->MxCsr, (unsigned long)f->MxCsr_Mask, (unsigned long)c->MxCsr);
    for (i = 0; i < 16; i++) printf(" %02x", ((unsigned char *)&f->FloatRegisters[0])[i]);
    printf(" st1");
    for (i = 0; i < 10; i++) printf(" %02x", ((unsigned char *)&f->FloatRegisters[1])[i]);
    printf(" xmm0 %08lx\n", (unsigned long)c->Xmm0.Low);
#else
    FLOATING_SAVE_AREA *f = &c->FloatSave;
    unsigned char *x = c->ExtendedRegisters;
    printf("%s: float cw 0x%lx sw 0x%lx tw 0x%lx eoff stub+0x%lx esel 0x%lx doff 0x%lx dsel 0x%lx cr0npx 0x%lx area", tag, f->ControlWord, f->StatusWord, f->TagWord,
           (unsigned long)(f->ErrorOffset - stub), f->ErrorSelector, f->DataOffset, f->DataSelector, *(DWORD *)((BYTE *)f + 108));
    for (i = 0; i < 30; i++) printf(" %02x", f->RegisterArea[i]);
    printf("\n%s: ext", tag);
    for (i = 0; i < 8; i++) printf(" %02x", x[i]);
    printf(" fip stub+0x%lx fcs 0x%x", (unsigned long)(*(DWORD *)(x + 8) - stub), *(WORD *)(x + 12));
    for (i = 14; i < 32; i++) printf(" %02x", x[i]);
    printf(" st0");
    for (i = 32; i < 48; i++) printf(" %02x", x[i]);
    printf(" xmm0 %08lx\n", *(DWORD *)(x + 160));
#endif
}

static void x87_round(void) {
    unsigned char *code = (unsigned char *)VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    LONG before = spins;
    HANDLE t;
    CONTEXT *c;
    BOOL ok;
    int n, i;
    /* mov eax, 0x12345678; movd xmm0, eax; fninit; fld1; fldpi; fldz; then spins++ forever */
    n = put(code, 0, "\xB8\x78\x56\x34\x12\x66\x0F\x6E\xC0\xDB\xE3\xD9\xE8\xD9\xEB\xD9\xEE", 17);
    n = mov_imm(code, n, 1, (ULONG_PTR)&spins);
    /* lock inc dword [rcx/ecx]; jmp back to it */
    n = put(code, n, "\xF0\xFF\x01\xEB\xFB", 5);
    FlushInstructionCache(GetCurrentProcess(), code, n);
    t = CreateThread(NULL, 0, (LPTHREAD_START_ROUTINE)code, NULL, 0, NULL);
    for (i = 0; i < 200 && spins == before; i++) Sleep(10);
    SuspendThread(t);
    c = buf1105(CONTEXT_ALL);
    ok = GetThreadContext(t, c);
    printf("x87 get %d flags 0x%lx\n", ok, c->ContextFlags);
    say_x87("x87", c, (ULONG_PTR)code);
#ifdef _WIN64
    c->ContextFlags = CONTEXT_FLOATING_POINT;
    c->FltSave.ControlWord = 0x0E7F, c->FltSave.MxCsr = 0x1FC0, c->MxCsr = 0x1F81;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    printf("x87 set float %d\n", ok);
    say_x87("x87 after float", c, (ULONG_PTR)code);
    c->ContextFlags = CONTEXT_FLOATING_POINT;
    c->FltSave.TagWord = 0, c->FltSave.StatusWord = 0x0001;
    memset(&c->FltSave.FloatRegisters[0], 0x11, 16);
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    printf("x87 set tags %d\n", ok);
    say_x87("x87 after tags", c, (ULONG_PTR)code);
#else
    c->ContextFlags = CONTEXT_FLOATING_POINT;
    c->FloatSave.ControlWord = 0x0E7F;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    printf("x87 set float %d\n", ok);
    say_x87("x87 after float", c, (ULONG_PTR)code);
    c->ContextFlags = CONTEXT_EXTENDED_REGISTERS;
    *(WORD *)c->ExtendedRegisters = 0x0C7F;
    *(DWORD *)(c->ExtendedRegisters + 24) = 0x1FC0;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    printf("x87 set ext %d\n", ok);
    say_x87("x87 after ext", c, (ULONG_PTR)code);
    c->ContextFlags = CONTEXT_FLOATING_POINT | CONTEXT_EXTENDED_REGISTERS;
    c->FloatSave.ControlWord = 0x0A7F;
    *(WORD *)c->ExtendedRegisters = 0x067F;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    printf("x87 set both %d\n", ok);
    say_x87("x87 after both", c, (ULONG_PTR)code);
    c->ContextFlags = CONTEXT_FLOATING_POINT;
    c->FloatSave.TagWord = 0xFFFF, c->FloatSave.StatusWord = 0x0001;
    memset(c->FloatSave.RegisterArea, 0x11, 10);
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    printf("x87 set tags %d\n", ok);
    say_x87("x87 after tags", c, (ULONG_PTR)code);
    c->ContextFlags = CONTEXT_FLOATING_POINT;
    c->FloatSave.TagWord = 0x0000;
    ok = SetThreadContext(t, c);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    printf("x87 set tags valid %d\n", ok);
    say_x87("x87 after tags valid", c, (ULONG_PTR)code);
#endif
    TerminateThread(t, 0);
    CloseHandle(t);
    /* A thread that never ran (no x87 used). */
    t = CreateThread(NULL, 0, spinner, NULL, CREATE_SUSPENDED, NULL);
    c = buf1105(CONTEXT_ALL);
    GetThreadContext(t, c);
    say_x87("x87 fresh", c, 0);
    TerminateThread(t, 0);
    CloseHandle(t);
}

/* Round 1105b: the registers the calling thread has where SetThreadContext
 * of CONTROL sent it, against the PC and stack pointer set; CONTEXT_EX as
 * InitializeContext and InitializeContext2 (legacy state only) lay it out,
 * and the XSAVE header GetThreadContext writes. */
static const char *rel(ULONG_PTR v, ULONG_PTR pc, ULONG_PTR sp, char *buf) {
    if (v == pc) return "pc";
    if (v == sp) return "sp";
    return cls(v, buf);
}

static void self_regs(const wchar_t *exe, const char *tag, int how) {
    wchar_t m[32];
    PROCESS_INFORMATION pi;
    ULONG_PTR r[16], r2[4];
    char b[8][24];
    int t;
    swprintf(m, 32, L"self1105 %d", how);
    pi = start(exe, m, 0);
    learn(pi.hProcess, pi.hThread);
    for (t = 0; t < 150; t++) {
        memset(r, 0, sizeof r);
        memset(r2, 0, sizeof r2);
        ReadProcessMemory(pi.hProcess, (LPCVOID)theirs(rec), r, sizeof r, NULL);
        ReadProcessMemory(pi.hProcess, (LPCVOID)theirs(rec2), r2, sizeof r2, NULL);
        if (r[15] || WaitForSingleObject(pi.hProcess, 20) == WAIT_OBJECT_0) break;
    }
#ifdef _WIN64
    printf("%s regs: state %lu rax %s rcx %s rdx %s r8 %s r9 %s r10 %s r11 %s", tag, (unsigned long)r[15], rel(r[0], r[10], r[11], b[0]), rel(r[1], r[10], r[11], b[1]),
           rel(r[2], r[10], r[11], b[2]), rel(r[8], r[10], r[11], b[3]), rel(r2[0], r[10], r[11], b[4]), rel(r2[1], r[10], r[11], b[5]), rel(r2[2], r[10], r[11], b[6]));
    printf(" (1105c: r11 0x%llx eflags set 0x%llx)", (unsigned long long)r2[2], (unsigned long long)r2[3]);
#else
    printf("%s regs: state %lu eax %s ecx %s edx %s", tag, (unsigned long)r[15], rel(r[0], r[10], r[11], b[0]), rel(r[1], r[10], r[11], b[1]), rel(r[2], r[10], r[11], b[2]));
#endif
    printf(" exit %lu\n", finish(&pi, 0));
}

typedef BOOL(WINAPI *INIT2)(PVOID, DWORD, PCONTEXT *, PDWORD, ULONG64);

static void say_ex(const char *tag, DWORD flags, BOOL ok, DWORD len, char *buffer, CONTEXT *c) {
    LONG *ex;
    printf("%s 0x%lx: ok %d len 0x%lx", tag, flags, ok, len);
    if (!ok || !c) {
        printf(" error %lu\n", GetLastError());
        return;
    }
    ex = (LONG *)((char *)c + sizeof(CONTEXT));
    printf(" at +0x%lx flags 0x%lx ex %ld 0x%lx %ld 0x%lx %ld 0x%lx\n", (unsigned long)((char *)c - buffer), c->ContextFlags, ex[0], (unsigned long)ex[1], ex[2],
           (unsigned long)ex[3], ex[4], (unsigned long)ex[5]);
}

static void context_ex(void) {
    static const DWORD sets[] = {CONTEXT_ALL | CONTEXT_XSTATE, CONTEXT_ALL, CONTEXT_CONTROL | CONTEXT_XSTATE};
    INIT2 init2 = (INIT2)GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "InitializeContext2");
    HANDLE t = own_spinner();
    int i, j;
    for (i = 0; i < 3; i++) {
        DWORD len = 0;
        char *buffer;
        CONTEXT *c = NULL;
        BOOL ok;
        InitializeContext(NULL, sets[i], NULL, &len);
        buffer = (char *)malloc(len);
        memset(buffer, 0xEE, len);
        ok = InitializeContext(buffer, sets[i], &c, &len);
        say_ex("context_ex", sets[i], ok, len, buffer, c);
        free(buffer);
        if (!init2) continue;
        len = 0;
        init2(NULL, sets[i], NULL, &len, 3);
        buffer = (char *)malloc(len);
        memset(buffer, 0xEE, len);
        c = NULL;
        ok = init2(buffer, sets[i], &c, &len, 3);
        say_ex("context_ex legacy", sets[i], ok, len, buffer, c);
        if (ok && (sets[i] & 0x40) == 0x40) {
            LONG *ex = (LONG *)((char *)c + sizeof(CONTEXT));
            unsigned char *x = (unsigned char *)ex + ex[4];
            DWORD64 mask = 0;
            BOOL got = GetThreadContext(t, c);
            GetXStateFeaturesMask(c, &mask);
            printf("context_ex legacy get %d error %lu flags 0x%lx mask 0x%llx header", got, got ? 0 : GetLastError(), c->ContextFlags, (unsigned long long)mask);
            for (j = 0; j < 24 && j < (int)ex[5]; j++) printf(" %02x", x[j]);
            printf("\n");
        }
        free(buffer);
    }
    TerminateThread(t, 0);
    CloseHandle(t);
}

static void round1105(const wchar_t *exe) {
    self_round(exe, "self control", 1);
    self_round(exe, "self control+integer", 2);
    self_round(exe, "self integer", 3);
    self_round(exe, "self again control", 4);
    self_round(exe, "self again full", 5);
    flags_round();
    dr_round();
    hw_round();
    x87_round();
    self_regs(exe, "self control", 1);
    self_regs(exe, "self control+integer", 2);
    context_ex();
}

int wmain(int argc, wchar_t **argv) {
    wchar_t exe[MAX_PATH];
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    if (argc > 1 && !wcscmp(argv[1], L"child")) return 0;
    if (argc > 2 && !wcscmp(argv[1], L"self1105")) return self_child(_wtoi(argv[2]));
    if (argc > 1 && !wcscmp(argv[1], L"spin")) {
        for (;;) InterlockedIncrement(&spins);
    }
    if (argc > 1 && !wcscmp(argv[1], L"sleep")) {
        Sleep(INFINITE);
        return 0;
    }
    /* Round 1570's waits: the result + 100 (200, 300, 400) as the exit code. */
    if (argc > 2 && !wcscmp(argv[1], L"event")) return 100 + WaitForSingleObject(OpenEventW(SYNCHRONIZE, FALSE, argv[2]), INFINITE);
    if (argc > 2 && !wcscmp(argv[1], L"multi")) {
        HANDLE two[2];
        two[0] = OpenEventW(SYNCHRONIZE, FALSE, argv[2]);
        two[1] = CreateEventW(NULL, FALSE, FALSE, NULL);
        return 100 + WaitForMultipleObjects(2, two, FALSE, INFINITE);
    }
    if (argc > 1 && !wcscmp(argv[1], L"alert")) return 200 + SleepEx(INFINITE, TRUE);
    if (argc > 1 && !wcscmp(argv[1], L"message")) {
        MSG m;
        GetMessageW(&m, NULL, 0, 0);
        return 300;
    }
    if (argc > 1 && !wcscmp(argv[1], L"read")) {
        HANDLE r, w;
        char b[4];
        DWORD n;
        CreatePipe(&r, &w, NULL, 0);
        ReadFile(r, b, 1, &n, NULL);
        return 400;
    }
    if (argc > 2 && (!wcscmp(argv[1], L"msgwait") || !wcscmp(argv[1], L"msgwait0") || !wcscmp(argv[1], L"msgwaitold") || !wcscmp(argv[1], L"waitmessage") ||
                     !wcscmp(argv[1], L"getmessage") || !wcscmp(argv[1], L"conread") || !wcscmp(argv[1], L"conreadw") || !wcscmp(argv[1], L"sockread") ||
                     !wcscmp(argv[1], L"recv")))
        return wait1602(argv[1], argv[2]);
    if (argc > 1 && !wcscmp(argv[1], L"tell")) return (int)(ULONG_PTR)GetProcAddress(ntdll, "RtlUserThreadStart");
    if (argc > 1 && !wcscmp(argv[1], L"rva")) return (int)((ULONG_PTR)alt42 - (ULONG_PTR)GetModuleHandleW(NULL));
    if (argc > 1 && !wcscmp(argv[1], L"spinsrva")) return (int)((ULONG_PTR)&spins - (ULONG_PTR)GetModuleHandleW(NULL));
    query_process = (QIP)GetProcAddress(ntdll, "NtQueryInformationProcess");
    query_thread = (QIT)GetProcAddress(ntdll, "NtQueryInformationThread");
    suspend_process = (SUSP)GetProcAddress(ntdll, "NtSuspendProcess");
    resume_process = (SUSP)GetProcAddress(ntdll, "NtResumeProcess");
    nt_base = (ULONG_PTR)ntdll;
    nt_size = ((IMAGE_NT_HEADERS *)(nt_base + ((IMAGE_DOS_HEADER *)ntdll)->e_lfanew))->OptionalHeader.SizeOfImage;
    nt_start = (ULONG_PTR)GetProcAddress(ntdll, "RtlUserThreadStart");
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("arch %s\n", ARCH);
    if (argc > 1 && !wcscmp(argv[1], L"round1603")) {
        round1603(exe);
        printf("done\n");
        return 0;
    }
    if (argc > 1 && !wcscmp(argv[1], L"round1602")) {
        round1602(exe);
        printf("done\n");
        return 0;
    }
    created_suspended(exe);
    running(exe);
    waiting(exe);
    rights(exe);
#ifdef _WIN64
    wow64(exe);
#endif
    asleep(exe);
    round1105(exe);
    printf("done\n");
    return 0;
}
