/* DBGSTR.EXE (64-bit) and DBGSTR32.EXE (32-bit): OutputDebugString as
 * the process's vectored exception handlers see it, with no debugger
 * (#263), as Wine's tests of Windows 10 pin it down:
 *   OutputDebugStringA  raises DBG_PRINTEXCEPTION_C (0x40010006): two
 *                       parameters, the length with its NUL and the string
 *   OutputDebugStringW  raises DBG_PRINTEXCEPTION_WIDE_C (0x4001000A)
 *                       first: four, the wide length with its NUL, the
 *                       wide string, the ANSI length, the ANSI string; then
 *                       the A one with that ANSI copy, unless a handler
 *                       returned EXCEPTION_CONTINUE_EXECUTION
 * Either way the call returns and the last error is as it was; a handler
 * removed sees no more.
 * Then a CPU fault (a division by zero) as Windows' RtlDispatchException
 * hands it round (#284): the vectored exception handlers first, those
 * added First first, until one returns EXCEPTION_CONTINUE_EXECUTION; with
 * none doing so (and no frame handler of the program's) the top-level
 * filter; whichever continues, the vectored continue handlers after it,
 * in their own order, until one of them continues; the thread goes on at
 * the context as the handler mended it.
 * NTDLL's Rtl names of the vectored handler functions on the same lists
 * as KERNEL32's (#311). UnhandledExceptionFilter as the C runtime's
 * start-up frame asks it (#310): the top-level filter's answer, called
 * with the same pointers; EXCEPTION_EXECUTE_HANDLER when it searches on
 * or there is none (no debugger); SetErrorMode's mode kept.
 * MSVCRT's signal(), raise() and _XcptFilter (#332): an access violation
 * under the C runtime's frame calls the SIGSEGV handler (reset to SIG_DFL
 * first, *__pxcptinfoptrs() the exception's pointers) and goes on; an
 * integer division by zero raises no SIGFPE; raise() calls a handler
 * once, SIGSEGV's with no pointers.
 * It ends with 0 when every check passed, else
 * 100 * (the first failed check) + the number failed (tests/dbgstr_vm.rs). */
#include "win.h"

typedef unsigned short WCHAR;

typedef struct {
    DWORD ExceptionCode, ExceptionFlags;
    void *ExceptionRecord, *ExceptionAddress;
    DWORD NumberParameters;
    UINT_PTR ExceptionInformation[15];
} EXCEPTION_RECORD;

typedef struct {
    EXCEPTION_RECORD *ExceptionRecord;
    void *ContextRecord;
} EXCEPTION_POINTERS;

typedef LONG(WINAPI *VECTORED_HANDLER)(EXCEPTION_POINTERS *);

IMPORT void *WINAPI AddVectoredExceptionHandler(UINT, VECTORED_HANDLER);
IMPORT UINT WINAPI RemoveVectoredExceptionHandler(void *);
IMPORT void WINAPI OutputDebugStringA(const char *);
IMPORT void WINAPI OutputDebugStringW(const WCHAR *);
IMPORT void WINAPI SetLastError(DWORD);
IMPORT DWORD WINAPI GetLastError(void);
IMPORT void WINAPI ExitProcess(UINT);
IMPORT void *WINAPI AddVectoredContinueHandler(UINT, VECTORED_HANDLER);
IMPORT UINT WINAPI RemoveVectoredContinueHandler(void *);
IMPORT VECTORED_HANDLER WINAPI SetUnhandledExceptionFilter(VECTORED_HANDLER);
IMPORT LONG WINAPI UnhandledExceptionFilter(EXCEPTION_POINTERS *);
IMPORT UINT WINAPI SetErrorMode(UINT);
IMPORT UINT WINAPI GetErrorMode(void);
/* NTDLL */
IMPORT void *WINAPI RtlAddVectoredExceptionHandler(DWORD, VECTORED_HANDLER);
IMPORT DWORD WINAPI RtlRemoveVectoredExceptionHandler(void *);
IMPORT void *WINAPI RtlAddVectoredContinueHandler(DWORD, VECTORED_HANDLER);
IMPORT DWORD WINAPI RtlRemoveVectoredContinueHandler(void *);
/* MSVCRT: signal handlers and the C runtime's filter round `main` (#332) */
typedef void(__cdecl *SIGNAL_HANDLER)(int);
IMPORT SIGNAL_HANDLER __cdecl signal(int, SIGNAL_HANDLER);
IMPORT int __cdecl raise(int);
IMPORT void **__cdecl __pxcptinfoptrs(void);

/* The pointers of the exception an __except filter runs for. */
void *_exception_info(void);
#define GetExceptionInformation() ((EXCEPTION_POINTERS *)_exception_info())
#define SEM_NOGPFAULTERRORBOX 0x0002
#define EXCEPTION_EXECUTE_HANDLER 1

#define DBG_PRINTEXCEPTION_C 0x40010006
#define DBG_PRINTEXCEPTION_WIDE_C 0x4001000A
#define EXCEPTION_CONTINUE_EXECUTION (-1)
#define EXCEPTION_CONTINUE_SEARCH 0

static int failed, first_failed, checks;

static void check(int ok) {
    checks++;
    if (!ok) {
        failed++;
        if (!first_failed) first_failed = checks;
    }
}

static int same(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return *a == *b;
}

static int same_wide(const WCHAR *a, const char *b) {
    while (*a && *a == (WCHAR)*b) a++, b++;
    return *a == (WCHAR)*b;
}

/* What the handler saw: the order of the codes ('A', 'W'), and whether
 * each exception's parameters were right. */
static unsigned order;
static int ansi_ok = 1, wide_ok = 1, others;
static LONG verdict = EXCEPTION_CONTINUE_SEARCH;
static const char *want = "Hello World";

static LONG WINAPI handler(EXCEPTION_POINTERS *pointers) {
    EXCEPTION_RECORD *record = pointers->ExceptionRecord;
    UINT_PTR *info = record->ExceptionInformation;
    switch (record->ExceptionCode) {
    case DBG_PRINTEXCEPTION_C:
        order = order << 8 | 'A';
        ansi_ok &= record->NumberParameters == 2 && info[0] == 12 && same((const char *)info[1], want);
        ansi_ok &= pointers->ContextRecord != 0;
        break;
    case DBG_PRINTEXCEPTION_WIDE_C:
        order = order << 8 | 'W';
        wide_ok &= record->NumberParameters == 4 && info[0] == 12 && same_wide((const WCHAR *)info[1], want);
        wide_ok &= info[2] == 12 && same((const char *)info[3], want);
        break;
    default:
        others++;
        break;
    }
    // (Its own last error goes away again.)
    SetLastError(1);
    return verdict;
}

static const WCHAR hello_wide[] = {'H', 'e', 'l', 'l', 'o', ' ', 'W', 'o', 'r', 'l', 'd', 0};

/* OutputDebugString`wide` with the handler returning `answer`: the
 * exceptions it saw, in order; the last error as it was. */
static unsigned output(int wide, LONG answer) {
    order = 0;
    verdict = answer;
    SetLastError(0xDEADBEEF);
    if (wide)
        OutputDebugStringW(hello_wide);
    else
        OutputDebugStringA("Hello World");
    check(GetLastError() == 0xDEADBEEF);
    return order;
}

#define STATUS_INTEGER_DIVIDE_BY_ZERO 0xC0000094

/* `n / d` by the CPU's own division (a fault when `d` is 0). */
static unsigned divide_now(unsigned n, unsigned d) {
    unsigned q;
    __asm__ volatile("xorl %%edx, %%edx\n\tdivl %%ecx" : "=a"(q) : "a"(n), "c"(d) : "edx");
    return q;
}

/* Called through a pointer the compiler cannot see through, so that a
 * call of it in a __try may raise (the __except covers it). */
static unsigned (*volatile divide)(unsigned, unsigned) = divide_now;

/* The fault's handlers: each notes its letter; the one named in `mender`
 * sets the divisor (ECX, RCX, in the CONTEXT) to 1 and continues. */
static char called[16];
static int count_called, fault_ok = 1;
static char mender;

static LONG note(EXCEPTION_POINTERS *pointers, char letter) {
    if (pointers->ExceptionRecord->ExceptionCode != STATUS_INTEGER_DIVIDE_BY_ZERO) {
        fault_ok = 0;
        return EXCEPTION_CONTINUE_SEARCH;
    }
    if (count_called < 15) called[count_called++] = letter;
    if (letter != mender) return EXCEPTION_CONTINUE_SEARCH;
#ifdef _WIN64
    *(unsigned long long *)((char *)pointers->ContextRecord + 0x80) = 1; /* Rcx */
#else
    *(DWORD *)((char *)pointers->ContextRecord + 0xAC) = 1; /* Ecx */
#endif
    return EXCEPTION_CONTINUE_EXECUTION;
}

static LONG WINAPI handler_a(EXCEPTION_POINTERS *p) { return note(p, 'a'); }
static LONG WINAPI handler_b(EXCEPTION_POINTERS *p) { return note(p, 'b'); }
static LONG WINAPI continue_c(EXCEPTION_POINTERS *p) { return note(p, 'c'); }
static LONG WINAPI continue_d(EXCEPTION_POINTERS *p) { return note(p, 'd'); }
static LONG WINAPI filter_f(EXCEPTION_POINTERS *p) { return note(p, 'f'); }
static LONG WINAPI handler_r(EXCEPTION_POINTERS *p) { return note(p, 'r'); }
static LONG WINAPI continue_s(EXCEPTION_POINTERS *p) { return note(p, 's'); }

/* A top-level filter that notes the pointers it was given and answers
 * `answer`. */
static EXCEPTION_POINTERS *filter_saw;
static LONG answer;
static LONG WINAPI filter_g(EXCEPTION_POINTERS *p) {
    filter_saw = p;
    return answer;
}

/* 42 / 0 with `by` mending it: whether the handlers called were `want`,
 * in that order, and the division came out 42. */
static int fault(char by, const char *want) {
    static volatile unsigned zero;
    count_called = 0;
    mender = by;
    unsigned q = divide(42, zero);
    called[count_called] = 0;
    return q == 42 && same(called, want);
}

/* As the C runtime's start-up code round `main`: an __except whose filter
 * is UnhandledExceptionFilter. 1 when the division went on (the filter
 * continued it), 2 when the __except block ran; either only with the
 * handlers called `want`. */
static int crt_frame(char by, const char *want) {
    volatile int result = 0;
    __try {
        result = fault(by, want);
    } __except (UnhandledExceptionFilter(GetExceptionInformation())) {
        called[count_called] = 0;
        result = same(called, want) ? 2 : 0;
    }
    return result;
}

/* MSVCRT's _XcptFilter (declared after the structures it takes). */
IMPORT int __cdecl _XcptFilter(DWORD, EXCEPTION_POINTERS *);

#define SIGSEGV 11
#define SIGFPE 8
#define SIGTERM 15
#define SIGBREAK 21
#define SIGABRT 22
#define SIG_DFL ((SIGNAL_HANDLER)0)
#define SIG_IGN ((SIGNAL_HANDLER)1)
#define STATUS_ACCESS_VIOLATION 0xC0000005

/* *p by the CPU's own load, through ECX/RCX (a fault when p is bad). */
static int load_now(volatile int *p) {
    int v;
    __asm__ volatile("movl (%1), %0" : "=r"(v) : "c"(p) : "memory");
    return v;
}

static int (*volatile load)(volatile int *) = load_now;
static volatile int good = 42;

/* A SIGSEGV handler as a program's: the exception it runs for from
 * *__pxcptinfoptrs(); it points ECX/RCX at a good int, so the load goes on. */
static int segv_called, segv_ok = 1;
static void __cdecl on_segv(int number) {
    EXCEPTION_POINTERS *p = (EXCEPTION_POINTERS *)*__pxcptinfoptrs();
    segv_called++;
    if (number != SIGSEGV || !p || p->ExceptionRecord->ExceptionCode != STATUS_ACCESS_VIOLATION) {
        segv_ok = 0;
        return;
    }
#ifdef _WIN64
    *(unsigned long long *)((char *)p->ContextRecord + 0x80) = (unsigned long long)&good; /* Rcx */
#else
    *(DWORD *)((char *)p->ContextRecord + 0xAC) = (DWORD)&good; /* Ecx */
#endif
}

/* A handler that notes the signal and what *__pxcptinfoptrs() held. */
static int raised[8], count_raised;
static void *raised_saw[8];
static void __cdecl on_raise(int number) {
    if (count_raised < 8) {
        raised_saw[count_raised] = *__pxcptinfoptrs();
        raised[count_raised++] = number;
    }
}

static int fpe_called;
static void __cdecl on_fpe(int number) {
    (void)number;
    fpe_called++;
}

/* As MSVC's start-up code round `main`: an __except whose filter is
 * _XcptFilter. A bad load (`bad`) or 42 / 0 by the handlers named `by`
 * (the division): the value, or -2 when the __except block ran. */
static int xcpt_frame(volatile int *bad, char by) {
    volatile int result = 0;
    __try {
        result = bad ? load(bad) : (fault(by, "f") ? 42 : -1);
    } __except (_XcptFilter(GetExceptionInformation()->ExceptionRecord->ExceptionCode, GetExceptionInformation())) {
        result = -2;
    }
    return result;
}

/* signal(), raise() and _XcptFilter as MSVCRT has them (#332). */
static void signals(void) {
    void **pointers = __pxcptinfoptrs();
    check(pointers && *pointers == 0);
    // An access violation with a SIGSEGV handler: called with the
    // exception's pointers, reset to SIG_DFL, the load goes on.
    check(signal(SIGSEGV, on_segv) == SIG_DFL);
    check(xcpt_frame((volatile int *)8, 0) == 42);
    check(segv_called == 1 && segv_ok);
    check(*pointers == 0);
    check(signal(SIGSEGV, SIG_DFL) == SIG_DFL);
    // An integer division by zero raises no SIGFPE: the top-level filter
    // (filter_f) mends it.
    check(signal(SIGFPE, on_fpe) == SIG_DFL);
    check(xcpt_frame(0, 'f') == 42);
    check(fpe_called == 0);
    check(signal(SIGFPE, SIG_DFL) == on_fpe);
    // raise: the handler, reset; SIGSEGV's sees no exception's pointers,
    // SIGABRT's what was there (Wine's tests/signal.c).
    *pointers = (void *)0xDEADBEEF;
    check(signal(SIGBREAK, on_raise) == SIG_DFL);
    check(signal(SIGSEGV, on_raise) == SIG_DFL);
    check(signal(SIGABRT, on_raise) == SIG_DFL);
    check(raise(SIGBREAK) == 0 && raise(SIGSEGV) == 0 && raise(SIGABRT) == 0);
    check(count_raised == 3 && raised[0] == SIGBREAK && raised[1] == SIGSEGV && raised[2] == SIGABRT);
    check(raised_saw[0] == (void *)0xDEADBEEF && raised_saw[1] == 0 && raised_saw[2] == (void *)0xDEADBEEF);
    check(*pointers == (void *)0xDEADBEEF);
    check(signal(SIGBREAK, SIG_DFL) == SIG_DFL && signal(SIGSEGV, SIG_DFL) == SIG_DFL);
    *pointers = 0;
    check(signal(SIGTERM, SIG_IGN) == SIG_DFL && raise(SIGTERM) == 0);
    check(raise(99) == -1);
}

void start(void) {
    // No vectored handler: nothing to see, the call returns.
    OutputDebugStringA("before\n");
    void *added = AddVectoredExceptionHandler(1, handler);
    check(added != 0);
    check(output(0, EXCEPTION_CONTINUE_SEARCH) == 'A');
    check(output(1, EXCEPTION_CONTINUE_SEARCH) == ('W' << 8 | 'A'));
    check(output(0, EXCEPTION_CONTINUE_EXECUTION) == 'A');
    check(output(1, EXCEPTION_CONTINUE_EXECUTION) == 'W');
    check(ansi_ok);
    check(wide_ok);
    check(others == 0);
    check(RemoveVectoredExceptionHandler(added) != 0);
    check(output(0, EXCEPTION_CONTINUE_SEARCH) == 0);
    check(output(1, EXCEPTION_CONTINUE_SEARCH) == 0);

    // A fault: b (added First) before a; the continue handlers d (First)
    // before c; none after the one that continues, in either list.
    void *a = AddVectoredExceptionHandler(0, handler_a);
    void *b = AddVectoredExceptionHandler(1, handler_b);
    void *c = AddVectoredContinueHandler(0, continue_c);
    void *d = AddVectoredContinueHandler(1, continue_d);
    check(a && b && c && d);
    check(fault('b', "bdc"));
    check(fault('a', "badc"));
    // None of them mends it: the top-level filter does, then the continue
    // handlers see it.
    SetUnhandledExceptionFilter(filter_f);
    check(fault('f', "bafdc"));
    // Each removed from its own list only.
    check(RemoveVectoredContinueHandler(a) == 0);
    check(RemoveVectoredExceptionHandler(d) == 0);
    check(RemoveVectoredContinueHandler(d) != 0);
    check(RemoveVectoredExceptionHandler(b) != 0);
    check(fault('a', "ac"));

    // NTDLL's names, on KERNEL32's lists (#311): r (First) before a, the
    // continue handler s (First) before c.
    void *r = RtlAddVectoredExceptionHandler(1, handler_r);
    void *s = RtlAddVectoredContinueHandler(1, continue_s);
    check(r && s);
    check(fault('r', "rsc"));
    check(RemoveVectoredExceptionHandler(r) != 0);
    check(RtlRemoveVectoredExceptionHandler(a) != 0);
    check(RtlRemoveVectoredExceptionHandler(s) == 0);
    check(RtlRemoveVectoredContinueHandler(s) != 0);
    check(fault('f', "fc"));
    check(RtlRemoveVectoredContinueHandler(c) != 0);
    check(RtlRemoveVectoredContinueHandler(c) == 0);

    // UnhandledExceptionFilter (#310), as a crash reporter's caller sees
    // it: the top-level filter's answer, with the same pointers.
    static EXCEPTION_RECORD record = {0xE0000001};
    static UINT_PTR context[160];
    EXCEPTION_POINTERS pointers = {&record, context};
    UINT mode = SetErrorMode(SEM_NOGPFAULTERRORBOX);
    check(GetErrorMode() == SEM_NOGPFAULTERRORBOX);
    SetUnhandledExceptionFilter(filter_g);
    answer = EXCEPTION_CONTINUE_EXECUTION;
    check(UnhandledExceptionFilter(&pointers) == EXCEPTION_CONTINUE_EXECUTION && filter_saw == &pointers);
    answer = EXCEPTION_EXECUTE_HANDLER;
    check(UnhandledExceptionFilter(&pointers) == EXCEPTION_EXECUTE_HANDLER);
    // Searching on, with no debugger to take it: the handler runs.
    answer = EXCEPTION_CONTINUE_SEARCH;
    filter_saw = 0;
    check(UnhandledExceptionFilter(&pointers) == EXCEPTION_EXECUTE_HANDLER && filter_saw == &pointers);
    // No filter: the same.
    SetUnhandledExceptionFilter(0);
    check(UnhandledExceptionFilter(&pointers) == EXCEPTION_EXECUTE_HANDLER);
    check(SetErrorMode(mode) == SEM_NOGPFAULTERRORBOX);
    // A fault the C runtime's frame takes: the filter mends it and the
    // division goes on; one that searches on, and the __except block runs
    // (a crash reported, the process would end).
    SetUnhandledExceptionFilter(filter_f);
    check(crt_frame('f', "f") == 1);
    check(crt_frame('x', "f") == 2);
    signals();
    check(fault_ok);
    ExitProcess(failed ? first_failed * 100 + (failed > 99 ? 99 : failed) : 0);
}
