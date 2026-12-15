/* COLLIDED.EXE (64-bit): an exception raised inside a __finally while an
 * earlier exception unwinds through it, a "collided unwind" (#437).
 *
 * On Windows x64 RtlUnwindEx calls each termination handler through
 * RtlpExecuteHandlerForUnwind, whose own handler answers
 * ExceptionCollidedUnwind when an exception reaches its frame: the
 * dispatch of the new exception (and the unwind that follows it) goes on
 * from the frame the first unwind was in, with that unwind's dispatcher
 * context (its ScopeIndex: the __finally that raised is not run again),
 * and never visits the frames the first unwind had already left. The
 * first unwind is abandoned.
 *
 * The last scenario leaves a handler by a jump instead (as CoreCLR
 * resumes after a catch): the dispatch that called it is abandoned too.
 *
 * Each scenario notes what ran, in order, as letters:
 *   r     the first exception (E1) raised
 *   A     the __finally that raises E2
 *   B, C  __finally blocks further out
 *   iN mN the inner / outer __except filter, for EN
 *   X, Y  the outer / inner __except block; N the code it saw
 *   n, k  code after the inner / outer __try
 * and prints "name: letters" (the Windows run, scripts/windows-oracle).
 * It ends with 0 when each matched what Windows does, else 100 * (the
 * first that did not) + the number that did not (tests/collided_vm.rs).
 *
 * Built by scripts/build-collided-guest.sh with llvm-mingw's clang
 * (__try/__finally as MSVC has them, through ntdll's
 * __C_specific_handler), without a C library. */
#include <windows.h>

#define E1 0xE0000001u
#define E2 0xE0000002u

static char trace[64];
static int length;

static void note(char c) {
    if (length < (int)sizeof trace - 1) trace[length++] = c;
    trace[length] = 0;
}

/* Through a pointer, so that the compiler sees no noreturn call it could
 * move the __finally round. */
static void raise_now(DWORD code) {
    RaiseException(code, 0, 0, NULL);
}
static void (*volatile raise_it)(DWORD) = raise_now;

static char digit(DWORD code) {
    return (char)('0' + (code & 0xF));
}

/* An __except filter: notes who asked for which; the outer one takes
 * every exception, the inner one only E2. */
static LONG filter(char who, DWORD code) {
    note(who);
    note(digit(code));
    if (who == 'm') return EXCEPTION_EXECUTE_HANDLER;
    return code == E2 ? EXCEPTION_EXECUTE_HANDLER : EXCEPTION_CONTINUE_SEARCH;
}

static volatile DWORD seen;

/* 1: the outer __except takes E2; the finally blocks between run once. */
static void one_inner(void) {
    __try {
        __try {
            note('r');
            raise_it(E1);
        } __finally {
            note('A');
            raise_it(E2);
        }
    } __finally {
        note('B');
    }
}

static void one_middle(void) {
    __try {
        one_inner();
    } __finally {
        note('C');
    }
}

static void one(void) {
    __try {
        one_middle();
    } __except (filter('m', seen = GetExceptionCode())) {
        note('X');
        note(digit(seen));
    }
}

/* 2: an __except round the raising frame's own __finally blocks takes
 * E2; E1's unwind to the outer __except never ends; the program goes on
 * after the inner __try, and the outer one returns normally. */
static void two_inner(void) {
    __try {
        __try {
            __try {
                note('r');
                raise_it(E1);
            } __finally {
                note('A');
                raise_it(E2);
            }
        } __finally {
            note('B');
        }
    } __except (filter('i', seen = GetExceptionCode())) {
        note('Y');
        note(digit(seen));
    }
    note('n');
}

static void two(void) {
    __try {
        two_inner();
        note('k');
    } __except (filter('m', seen = GetExceptionCode())) {
        note('X');
        note(digit(seen));
    }
}

/* 3: E2 raised in a __finally of a frame further out than the raising
 * one: the frames E1's unwind left (the raising one, with its own
 * __finally) are not visited again. */
static void three_raiser(void) {
    __try {
        note('r');
        raise_it(E1);
    } __finally {
        note('B');
    }
}

static void three_middle(void) {
    __try {
        three_raiser();
    } __finally {
        note('A');
        raise_it(E2);
    }
}

static void three(void) {
    __try {
        __try {
            three_middle();
        } __finally {
            note('C');
        }
    } __except (filter('m', seen = GetExceptionCode())) {
        note('X');
        note(digit(seen));
    }
}

/* 4: E2 raised and taken inside the __finally (its own __try): the
 * nested dispatch and unwind stay in the __finally, and E1's unwind goes
 * on to the outer __except. */
static void four_inner(void) {
    __try {
        note('r');
        raise_it(E1);
    } __finally {
        note('A');
        __try {
            raise_it(E2);
        } __except (filter('i', seen = GetExceptionCode())) {
            note('Y');
            note(digit(seen));
        }
        note('B');
    }
}

static void four(void) {
    __try {
        four_inner();
    } __except (filter('m', seen = GetExceptionCode())) {
        note('X');
        note(digit(seen));
    }
}

/* 5: a handler leaves the exception dispatch that called it by a jump
 * (no unwinding: as CoreCLR goes on after a catch, restoring a context
 * itself) into an outer handler, which then returns. The vectored handler
 * for E3 raises E4; its call for E4 jumps back into the first call, which
 * returns EXCEPTION_CONTINUE_EXECUTION for E3. */
#define E3 0xE0000003u
#define E4 0xE0000004u

static void *jump[5];

static LONG WINAPI vectored(EXCEPTION_POINTERS *pointers) {
    DWORD code = pointers->ExceptionRecord->ExceptionCode;
    if (code == E4) {
        note('4');
        __builtin_longjmp(jump, 1);
    }
    if (code != E3) return EXCEPTION_CONTINUE_SEARCH;
    note('3');
    if (__builtin_setjmp(jump) == 0) {
        raise_it(E4);
        note('?'); /* never: E4's handler jumped past this */
    } else {
        note('j');
    }
    return EXCEPTION_CONTINUE_EXECUTION;
}

static void five(void) {
    void *handler = AddVectoredExceptionHandler(1, vectored);
    raise_it(E3);
    note('k');
    RemoveVectoredExceptionHandler(handler);
}

static const struct {
    const char *name;
    void (*run)(void);
    const char *want;
} scenarios[] = {
    {"one", one, "rm1Am2BCX2"},
    {"two", two, "ri1m1Ai2BY2nk"},
    {"three", three, "rm1BAm2CX2"},
    {"four", four, "rm1Ai2Y2BX2"},
    {"five", five, "34jk"},
};

static int same(const char *a, const char *b) {
    while (*a && *a == *b) a++, b++;
    return *a == *b;
}

static void print(const char *text) {
    DWORD written, n = 0;
    while (text[n]) n++;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, n, &written, NULL);
}

void start(void) {
    int failed = 0, first_failed = 0;
    for (int i = 0; i < (int)(sizeof scenarios / sizeof scenarios[0]); i++) {
        length = 0;
        trace[0] = 0;
        scenarios[i].run();
        print(scenarios[i].name);
        print(": ");
        print(trace);
        print("\r\n");
        if (!same(trace, scenarios[i].want)) {
            failed++;
            if (!first_failed) first_failed = i + 1;
        }
    }
    ExitProcess(failed ? first_failed * 100 + failed : 0);
}
