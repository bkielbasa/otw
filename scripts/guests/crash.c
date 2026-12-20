/* CRASH.EXE (64-bit) and CRASH32.EXE (32-bit): a program that crashes, for OTW's crash reports
 * (#28): an access violation nobody handles, which Windows Error
 * Reporting shows as "CRASH.EXE has stopped working" and keeps a
 * minidump of.
 *
 * Its argument says how:
 *   (none)   a write to address 0x10: no handler, no filter;
 *   filter   the same with a top-level filter (SetUnhandledExceptionFilter)
 *            that takes it (EXCEPTION_EXECUTE_HANDLER): the program's own
 *            report, so none from the system; it prints "filtered";
 *   nobox    the same after SetErrorMode(SEM_NOGPFAULTERRORBOX): no report;
 *   threads  the same after starting three threads that wait for an event
 *            nobody sets (two calls deep: waiter -> wait_here), so that the
 *            dump has every thread's context and stack (#508);
 *   spinner  the same after starting a thread that spins in its own code
 *            (no calls): on a CPU of its own (OTW_PARALLEL_THREADS=1) it
 *            is suspended for the dump and is in it with its context and
 *            stack (#642).
 * The process ends with the exception's code (0xC0000005) each time.
 *
 * The write is two calls deep (start -> outer -> crash_here), so that a
 * minidump's stack has frames to walk past the faulting one (#487;
 * built with frame pointers, so a walker needs no unwind data); the
 * image carries a CodeView record (--build-id), as a debugger matches
 * symbols by.
 *
 * Built by scripts/build-crash-guest.sh with llvm-mingw's clang, without
 * a C library (no __except round `start`). */
#include <windows.h>

static void say(const char *text) {
    DWORD written;
    DWORD length = 0;
    while (text[length]) length++;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length, &written, NULL);
}

static LONG WINAPI filter(EXCEPTION_POINTERS *pointers) {
    say(pointers->ExceptionRecord->ExceptionCode == EXCEPTION_ACCESS_VIOLATION ? "filtered\n" : "filtered another\n");
    return EXCEPTION_EXECUTE_HANDLER;
}

static int has(const char *line, const char *word) {
    for (; *line; line++) {
        const char *a = line, *b = word;
        while (*b && *a == *b) a++, b++;
        if (!*b) return 1;
    }
    return 0;
}

/* Through a volatile pointer: the compiler cannot see the write is to
 * nowhere. */
static int *volatile nowhere = (int *)0x10;

/* Not inlined, and with work after each call: a real frame each. */
__attribute__((noinline)) static void crash_here(int value) {
    *nowhere = value;
    say("still here\n");
}

__attribute__((noinline)) static void outer(int value) {
    crash_here(value + 1);
    say("back in outer\n");
}

static HANDLE never;

__attribute__((noinline)) static void wait_here(void) {
    WaitForSingleObject(never, INFINITE);
    say("woke\n");
}

static DWORD WINAPI waiter(LPVOID parameter) {
    (void)parameter;
    wait_here();
    return 0;
}

static volatile LONG spins;

__attribute__((noinline)) static DWORD WINAPI spinner(LPVOID parameter) {
    (void)parameter;
    for (;;) InterlockedIncrement(&spins);
}

void start(void) {
    const char *line = GetCommandLineA();
    if (has(line, " filter")) SetUnhandledExceptionFilter(filter);
    if (has(line, " nobox")) SetErrorMode(SEM_NOGPFAULTERRORBOX);
    if (has(line, " threads")) {
        never = CreateEventA(NULL, TRUE, FALSE, NULL);
        for (int i = 0; i < 3; i++) CreateThread(NULL, 0, waiter, NULL, 0, NULL);
        /* Each starts and waits. */
        Sleep(200);
    }
    if (has(line, " spinner")) {
        CreateThread(NULL, 0, spinner, NULL, 0, NULL);
        for (int i = 0; i < 5000 && spins == 0; i++) Sleep(1);
    }
    say("crashing\n");
    outer(0);
    say("still here\n");
    ExitProcess(1);
}
