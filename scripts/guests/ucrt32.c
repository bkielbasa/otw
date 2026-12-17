/* UCRT32.EXE: a 32-bit program on the universal C runtime (#153, #160).
 *
 * Built by scripts/build-ucrt-guest.sh with llvm-mingw for i686, whose C
 * library imports ucrtbase through the api-ms-win-crt-* API sets, as
 * programs built with Visual Studio 2015 and later (32-bit Firefox) do.
 * Each check that fails sets one bit of the exit code and prints a line;
 * 0 is all passed. What it checks is what the 32-bit calling convention
 * makes different from a 64-bit caller of the same functions: doubles
 * returned on the x87 stack, doubles and 64-bit integers taking two stack
 * slots, `va_list` with 4-byte slots, callbacks into the program (start-up
 * initialisers, atexit, qsort), errno per thread from a failed open, and
 * RegisterWaitForSingleObject's callback on a thread of its own (#237),
 * and system() starting the command prompt %ComSpec% names: the 32-bit one,
 * through the redirector (#659), and `cmd.exe` found on PATH, whose first
 * folder is %SystemRoot%\system32: the 32-bit one as well (#671).
 */
#include <errno.h>
#include <math.h>
#include <process.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

static int failed;

static void check(int bit, int ok, const char *what) {
    if (!ok) {
        failed |= 1 << bit;
        printf("FAIL %d: %s\n", bit, what);
    }
}

static int compare(const void *a, const void *b) {
    return *(const int *)a - *(const int *)b;
}

static void at_exit(void) {
    printf("atexit ran\n");
}

static int initialised;

/* A C++-style initialiser in the program's .CRT$XCU table: _initterm runs it
 * before main. */
static void initialiser(void) {
    initialised = 1;
}
__attribute__((section(".CRT$XCU"), used)) static void (*const run_initialiser)(void) = initialiser;

static DWORD WINAPI thread(void *argument) {
    (void)argument;
    errno = EACCES;
    return errno == EACCES ? 0 : 1;
}

/* A registered wait: the object waited on, an event its callback sets,
 * how often it ran and how often because the wait timed out. */
struct waited {
    HANDLE object, called;
    volatile LONG calls, timed_out;
};

static VOID CALLBACK waited_callback(PVOID context, BOOLEAN fired) {
    struct waited *w = context;
    InterlockedIncrement(&w->calls);
    if (fired) {
        InterlockedIncrement(&w->timed_out);
    }
    SetEvent(w->called);
}

int main(void) {
    volatile double two = 2.0, ten = 10.0, nine = 9.0;
    volatile float quarter = 0.25f;

    check(0, initialised, "the program's initialiser did not run");

    /* Doubles and floats returned on the x87 stack. */
    check(1, pow(two, ten) == 1024.0, "pow(2, 10)");
    check(2, sqrt(nine) == 3.0, "sqrt(9)");
    check(3, sqrtf(quarter) == 0.5f, "sqrtf(0.25)");
    check(4, ldexp(3.0, (int)two) == 12.0, "ldexp(3, 2)");
    char *end = NULL;
    check(5, strtod("2.5e1x", &end) == 25.0 && *end == 'x', "strtod");
    check(6, atan2(1.0, 1.0) > 0.785 && atan2(1.0, 1.0) < 0.786, "atan2(1, 1)");

    /* va_list with 4-byte slots: a double and a 64-bit integer take two. */
    char text[64];
    snprintf(text, sizeof text, "%d %.2f %lld %s", 7, 1.5, -1234567890123LL, "end");
    check(7, strcmp(text, "7 1.50 -1234567890123 end") == 0, text);

    /* 64-bit integers in two stack slots, and returned in EDX:EAX. */
    check(8, _strtoi64("-9876543210", NULL, 10) == -9876543210LL, "_strtoi64");
    char digits[32];
    _i64toa(-1234567890123LL, digits, 10);
    check(9, strcmp(digits, "-1234567890123") == 0, digits);
    lldiv_t division = lldiv(10000000007LL, 10LL);
    check(10, division.quot == 1000000000LL && division.rem == 7, "lldiv");

    /* A callback with arguments: qsort's comparison. */
    int numbers[5] = {5, 3, 4, 1, 2};
    qsort(numbers, 5, sizeof numbers[0], compare);
    check(11, numbers[0] == 1 && numbers[4] == 5, "qsort");

    /* _wsplitpath_s. */
    wchar_t drive[8], dir[64], name[32], ext[16];
    int split = _wsplitpath_s(L"C:\\Program Files\\App\\app.exe", drive, 8, dir, 64, name, 32, ext, 16);
    check(12, split == 0 && wcscmp(drive, L"C:") == 0 && wcscmp(dir, L"\\Program Files\\App\\") == 0
                  && wcscmp(name, L"app") == 0 && wcscmp(ext, L".exe") == 0,
          "_wsplitpath_s");

    /* A failed open sets errno and _doserrno (#160). */
    errno = 0;
    FILE *missing = fopen("C:\\ucrt32-missing.txt", "r");
    check(13, missing == NULL && errno == ENOENT, "fopen of a missing file: errno");
    check(14, _doserrno == ERROR_FILE_NOT_FOUND, "fopen of a missing file: _doserrno");

    /* errno is per thread. */
    errno = ERANGE;
    HANDLE other = CreateThread(NULL, 0, thread, NULL, 0, NULL);
    DWORD code = 1;
    WaitForSingleObject(other, INFINITE);
    GetExitCodeThread(other, &code);
    check(15, code == 0 && errno == ERANGE, "errno is per thread");

    /* A 64-bit file position in two stack slots. */
    /* In %TEMP%: a standard user may not create files in C:\'s root. */
    char path[300];
    const char *temp = getenv("TEMP");
    snprintf(path, sizeof path, "%s\\ucrt32.tmp", temp && *temp ? temp : "C:");
    FILE *file = fopen(path, "w+b");
    check(16, file != NULL, "fopen for writing");
    if (file) {
        fputs("0123456789", file);
        check(17, _fseeki64(file, 4LL, SEEK_SET) == 0 && _ftelli64(file) == 4LL && fgetc(file) == '4',
              "_fseeki64 and _ftelli64");
        fclose(file);
        remove(path);
    }

    /* RegisterWaitForSingleObject's callback runs, on a thread of its own,
     * each time the object is signalled and once its wait times out
     * (#237); UnregisterWaitEx with INVALID_HANDLE_VALUE returns once no
     * callback is under way. */
    struct waited signalled = {CreateEventW(NULL, FALSE, FALSE, NULL), CreateEventW(NULL, FALSE, FALSE, NULL), 0, 0};
    HANDLE wait = NULL;
    BOOL registered = RegisterWaitForSingleObject(&wait, signalled.object, waited_callback, &signalled, INFINITE, WT_EXECUTEDEFAULT);
    check(18, registered && wait != NULL, "RegisterWaitForSingleObject");
    if (registered) {
        SetEvent(signalled.object);
        BOOL first = WaitForSingleObject(signalled.called, 5000) == WAIT_OBJECT_0;
        SetEvent(signalled.object);
        BOOL second = WaitForSingleObject(signalled.called, 5000) == WAIT_OBJECT_0;
        check(19, first && second && signalled.calls == 2 && signalled.timed_out == 0, "the wait's callback, twice");
        check(20, UnregisterWaitEx(wait, INVALID_HANDLE_VALUE), "UnregisterWaitEx");
    }
    struct waited timer = {CreateEventW(NULL, FALSE, FALSE, NULL), CreateEventW(NULL, FALSE, FALSE, NULL), 0, 0};
    registered = RegisterWaitForSingleObject(&wait, timer.object, waited_callback, &timer, 50, WT_EXECUTEONLYONCE);
    if (registered) {
        BOOL called = WaitForSingleObject(timer.called, 5000) == WAIT_OBJECT_0;
        Sleep(200);
        check(21, called && timer.calls == 1 && timer.timed_out == 1, "a wait that times out, once");
        HANDLE done = CreateEventW(NULL, TRUE, FALSE, NULL);
        check(22, UnregisterWaitEx(wait, done) && WaitForSingleObject(done, 5000) == WAIT_OBJECT_0,
              "UnregisterWaitEx sets its event");
    } else {
        check(21, 0, "RegisterWaitForSingleObject with a timeout");
    }

    /* %ComSpec% (#659): 64-bit Windows names System32's cmd, which a 32-bit
     * program's file system redirector makes SysWOW64's, the 32-bit one;
     * system() runs that, which says it runs on x86. */
    const char *comspec = getenv("ComSpec");
    check(23, comspec && _stricmp(comspec, "C:\\WINDOWS\\system32\\cmd.exe") == 0, "ComSpec is System32's cmd");
    check(24, system("if %PROCESSOR_ARCHITECTURE%==x86 exit 32") == 32, "system() starts the 32-bit command prompt");

    /* PATH (#671): 64-bit Windows' starts with %SystemRoot%\system32, which
     * the redirector makes SysWOW64 for this program; cmd.exe found on it
     * by name is the 32-bit command prompt. */
    const char *search = getenv("PATH");
    check(25, search && _strnicmp(search, "C:\\WINDOWS\\system32;", 20) == 0, search ? search : "no PATH");
    check(26, _spawnlp(_P_WAIT, "cmd.exe", "cmd.exe", "/c", "if %PROCESSOR_ARCHITECTURE%==x86 exit 33", NULL) == 33,
          "cmd.exe on PATH is the 32-bit command prompt");

    atexit(at_exit);
    printf("ucrt32 done: %d\n", failed);
    return failed;
}
