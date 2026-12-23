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
#include <windows.h>
#include <stdio.h>
#include <string.h>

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

static ULONG_PTR m_lo[5], m_hi[5];
static const char *m_name[5] = {"ntdll", "win32u", "KERNELBASE", "KERNEL32", "USER32"};

static void learn_modules(void) {
    static const wchar_t *names[5] = {L"ntdll.dll", L"win32u.dll", L"kernelbase.dll", L"kernel32.dll", L"user32.dll"};
    int i;
    LoadLibraryW(L"user32.dll");
    for (i = 0; i < 5; i++) {
        HMODULE h = GetModuleHandleW(names[i]);
        if (!h) continue;
        m_lo[i] = (ULONG_PTR)h;
        m_hi[i] = m_lo[i] + ((IMAGE_NT_HEADERS *)(m_lo[i] + ((IMAGE_DOS_HEADER *)h)->e_lfanew))->OptionalHeader.SizeOfImage;
    }
}

static const char *module_of(ULONG_PTR v) {
    int i;
    for (i = 0; i < 5; i++)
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

int wmain(int argc, wchar_t **argv) {
    wchar_t exe[MAX_PATH];
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    if (argc > 1 && !wcscmp(argv[1], L"child")) return 0;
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
    created_suspended(exe);
    running(exe);
    waiting(exe);
    rights(exe);
#ifdef _WIN64
    wow64(exe);
#endif
    asleep(exe);
    printf("done\n");
    return 0;
}
