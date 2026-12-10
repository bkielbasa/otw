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
static unsigned divide(unsigned n, unsigned d) {
    unsigned q;
    __asm__ volatile("xorl %%edx, %%edx\n\tdivl %%ecx" : "=a"(q) : "a"(n), "c"(d) : "edx");
    return q;
}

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
    check(fault_ok);
    ExitProcess(failed ? first_failed * 100 + (failed > 99 ? 99 : failed) : 0);
}
