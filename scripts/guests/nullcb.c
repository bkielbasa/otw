/* NULLCB.EXE (64-bit) and NULLCB32.EXE (32-bit): the system calls back
 * into the program through a function pointer of 0 (#543, #541).
 *
 * EnumThreadWindows(thread, NULL, 0) calls its enumeration procedure for
 * each of the thread's windows without looking at it first. On Windows
 * the call faults: an EXCEPTION_ACCESS_VIOLATION at address 0 (an
 * instruction fetch: ExceptionInformation[1] is 0), raised in the
 * program's context with the stack as the call left it (the return
 * address into the system at the stack pointer), so the program's own
 * handlers see it like any fault of its own:
 *   1  a vectored handler that mends the context as a `ret` from the
 *      procedure would (the return address popped, the arguments of the
 *      32-bit stdcall one with it, 0 returned): the enumeration ends and
 *      EnumThreadWindows returns to the program;
 *   2  an __except round the call takes it, after the vectored handler
 *      saw it; a __finally between them runs on the way;
 *   3  the same while the vectored handler and the __except filter each
 *      raise and catch an exception of their own first (a handler that
 *      runs during the dispatch, its target frame below the fault: the
 *      unwind that ended LibreOffice in terminate() on bare metal, #541).
 * It ends with 0 when every check passed, else 100 * (the first failed
 * check) + the number failed (tests/nullcb_vm.rs).
 *
 * With the argument `crash` nothing handles it: the system's crash report
 * (#28) and the exit code 0xC0000005.
 *
 * Built by scripts/build-nullcb-guests.sh (clang, lld-link, no C library;
 * __try through MSVCRT's frame handlers). The ARM64 NULLCB.EXE (#560) is
 * built by scripts/build-arm64-guests.sh with llvm-mingw: the return
 * address into the system is in LR there, not on the stack. */
#include "win.h"

typedef struct {
    DWORD ExceptionCode, ExceptionFlags;
    void *ExceptionRecord, *ExceptionAddress;
    DWORD NumberParameters;
    UINT_PTR ExceptionInformation[15];
} EXCEPTION_RECORD;

typedef struct {
    EXCEPTION_RECORD *ExceptionRecord;
    BYTE *ContextRecord;
} EXCEPTION_POINTERS;

typedef LONG(WINAPI *VECTORED_HANDLER)(EXCEPTION_POINTERS *);
typedef BOOL(WINAPI *WNDENUMPROC)(HWND, LPARAM);

IMPORT void *WINAPI AddVectoredExceptionHandler(UINT, VECTORED_HANDLER);
IMPORT UINT WINAPI RemoveVectoredExceptionHandler(void *);
IMPORT void WINAPI RaiseException(DWORD, DWORD, DWORD, const UINT_PTR *);
IMPORT DWORD WINAPI GetCurrentThreadId(void);
IMPORT LPCSTR WINAPI GetCommandLineA(void);
IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT BOOL WINAPI EnumThreadWindows(DWORD, WNDENUMPROC, LPARAM);
IMPORT BOOL WINAPI DestroyWindow(HWND);

void *_exception_info(void);
#define GetExceptionInformation() ((EXCEPTION_POINTERS *)_exception_info())
#define EXCEPTION_EXECUTE_HANDLER 1
#define EXCEPTION_CONTINUE_SEARCH 0
#define EXCEPTION_CONTINUE_EXECUTION (-1)
#define STATUS_ACCESS_VIOLATION 0xC0000005u
#define E_MINE 0xE0000042u

static int failed, first_failed, checks;

static void say(const char *text) {
    DWORD written, length = 0;
    while (text[length]) length++;
    WriteFile(GetStdHandle((DWORD)-11), text, length, &written, 0);
}

static void check(int ok) {
    checks++;
    say(ok ? "ok\n" : "FAILED\n");
    if (!ok) {
        failed++;
        if (!first_failed) first_failed = checks;
    }
}

/* Through a volatile pointer: the compiler sees no NULL argument. */
static WNDENUMPROC volatile nothing = 0;

static int is_null_call(EXCEPTION_RECORD *record) {
    return record->ExceptionCode == STATUS_ACCESS_VIOLATION && record->ExceptionAddress == 0 &&
           record->NumberParameters == 2 && record->ExceptionInformation[1] == 0;
}

/* Raise E_MINE and catch it here: a frame of a handler that runs during
 * another exception's dispatch, the unwind's target. */
static volatile int caught_mine;
__attribute__((noinline)) static void raise_and_catch(void) {
    __try {
        RaiseException(E_MINE, 0, 0, 0);
    } __except (GetExceptionInformation()->ExceptionRecord->ExceptionCode == E_MINE ? EXCEPTION_EXECUTE_HANDLER
                                                                                    : EXCEPTION_CONTINUE_SEARCH) {
        caught_mine++;
    }
}

/* What the vectored handler does with a null call. */
enum { MEND, SEARCH, SEARCH_AFTER_RAISING };
static volatile int mode, seen, seen_right, others;

static LONG WINAPI vectored(EXCEPTION_POINTERS *pointers) {
    EXCEPTION_RECORD *record = pointers->ExceptionRecord;
    if (!is_null_call(record)) {
        if (record->ExceptionCode != E_MINE) others++;
        return EXCEPTION_CONTINUE_SEARCH;
    }
    seen++;
    BYTE *context = pointers->ContextRecord;
#if defined(__aarch64__)
    // ARM64's CONTEXT: X0 at 0x08, LR 0xF8, SP 0x100, PC 0x108. The
    // return address into the system is in LR.
    UINT_PTR *x0 = (UINT_PTR *)(context + 0x08), *lr = (UINT_PTR *)(context + 0xF8),
             *sp = (UINT_PTR *)(context + 0x100), *pc = (UINT_PTR *)(context + 0x108);
    seen_right += *pc == 0 && *sp != 0 && *lr != 0;
#elif defined(_WIN64)
    UINT_PTR *rax = (UINT_PTR *)(context + 0x78), *rsp = (UINT_PTR *)(context + 0x98), *rip = (UINT_PTR *)(context + 0xF8);
    seen_right += *rip == 0 && *rsp != 0 && *(UINT_PTR *)*rsp != 0;
#else
    DWORD *eax = (DWORD *)(context + 0xB0), *esp = (DWORD *)(context + 0xC4), *eip = (DWORD *)(context + 0xB8);
    seen_right += *eip == 0 && *esp != 0 && *(DWORD *)*esp != 0;
#endif
    if (mode == SEARCH_AFTER_RAISING) raise_and_catch();
    if (mode != MEND) return EXCEPTION_CONTINUE_SEARCH;
    // Return from the procedure that was not there: FALSE, which ends the
    // enumeration.
#if defined(__aarch64__)
    *pc = *lr;
    *x0 = 0;
#elif defined(_WIN64)
    *rip = *(UINT_PTR *)*rsp;
    *rsp += 8;
    *rax = 0;
#else
    *eip = *(DWORD *)*esp;
    *esp += 4 + 2 * 4;
    *eax = 0;
#endif
    return EXCEPTION_CONTINUE_EXECUTION;
}

static volatile int filtered, finally_ran, after_call, in_except;

static int filter(EXCEPTION_POINTERS *pointers) {
    if (!is_null_call(pointers->ExceptionRecord)) return EXCEPTION_CONTINUE_SEARCH;
    filtered++;
    if (mode == SEARCH_AFTER_RAISING) raise_and_catch();
    return EXCEPTION_EXECUTE_HANDLER;
}

__attribute__((noinline)) static void enumerate_inside_finally(DWORD thread) {
    __try {
        EnumThreadWindows(thread, nothing, 0);
        after_call++;
    } __finally {
        finally_ran++;
    }
}

__attribute__((noinline)) static int guarded(DWORD thread) {
    __try {
        enumerate_inside_finally(thread);
        return 1;
    } __except (filter(GetExceptionInformation())) {
        in_except++;
    }
    return 2;
}

static int has(const char *line, const char *word) {
    for (; *line; line++) {
        const char *a = line, *b = word;
        while (*b && *a == *b) a++, b++;
        if (!*b) return 1;
    }
    return 0;
}

void start(void) {
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = DefWindowProcA;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "NullCallback";
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "NullCallback", "null callback", 0, 0, 0, 100, 100, 0, 0, wc.hInstance, 0);
    DWORD thread = GetCurrentThreadId();

    if (has(GetCommandLineA(), "crash")) {
        // Nobody handles it: the process ends with the fault's code.
        EnumThreadWindows(thread, nothing, 0);
        say("still here\n");
        ExitProcess(1);
    }

    check(window != 0);
    void *added = AddVectoredExceptionHandler(1, vectored);
    check(added != 0);

    // 1: the vectored handler returns from the procedure for it.
    mode = MEND;
    check(EnumThreadWindows(thread, nothing, 0) != 0);
    check(seen == 1 && seen_right == 1);

    // 2: an __except two frames up takes it; the __finally between runs.
    mode = SEARCH;
    check(guarded(thread) == 2);
    check(seen == 2 && seen_right == 2 && filtered == 1 && in_except == 1);
    check(finally_ran == 1 && after_call == 0);

    // 3: as 2, the handler and the filter each catching an exception of
    // their own on the way (#541).
    mode = SEARCH_AFTER_RAISING;
    check(guarded(thread) == 2);
    check(seen == 3 && filtered == 2 && in_except == 2 && finally_ran == 2 && after_call == 0);
    check(caught_mine == 2);

    check(others == 0);
    check(RemoveVectoredExceptionHandler(added) != 0);
    DestroyWindow(window);
    ExitProcess(failed ? first_failed * 100 + (failed > 99 ? 99 : failed) : 0);
}
