/* ARGV32.EXE: a 32-bit program of msvcrt.dll (as MinGW and older Visual
 * C++ build `main` and `wmain`) takes its arguments from the C run-time,
 * split as its start-up code splits the command line (#756):
 * __getmainargs, __wgetmainargs and the variables __argc, __argv and
 * __wargv. tests/argv_guest.rs starts it with
 *   "C:\OTW\ARGV32.EXE" "a b" c\"d e\\ Żółw.txt
 * It ends with 0 when every check passed, else 100 * (the first failed
 * check) + the number failed. */
#include "win.h"

typedef unsigned short WCHAR;
typedef struct { int newmode; } STARTUPINFO_CRT;

IMPORT void WINAPI ExitProcess(UINT);
IMPORT int __cdecl __getmainargs(int *, char ***, char ***, int, STARTUPINFO_CRT *);
IMPORT int __cdecl __wgetmainargs(int *, WCHAR ***, WCHAR ***, int, STARTUPINFO_CRT *);
IMPORT extern int __argc;
IMPORT extern char **__argv;
IMPORT extern WCHAR **__wargv;

static int failed, first, number;

static void check(int ok) {
    number++;
    if (!ok) {
        failed++;
        if (!first)
            first = number;
    }
}

static int same(const char *a, const char *b) {
    if (!a)
        return 0;
    while (*a && *a == *b)
        a++, b++;
    return *a == *b;
}

static int same_w(const WCHAR *a, const WCHAR *b) {
    if (!a)
        return 0;
    while (*a && *a == *b)
        a++, b++;
    return *a == *b;
}

/* "Żółw.txt" */
static const WCHAR TURTLE[] = {0x17B, 0xF3, 0x142, 'w', '.', 't', 'x', 't', 0};

static void narrow(int argc, char **argv) {
    check(argc == 5);                               /* 1, 7 */
    check(argc >= 1 && same(argv[0], "C:\\OTW\\ARGV32.EXE"));
    check(argc >= 2 && same(argv[1], "a b"));
    check(argc >= 4 && same(argv[2], "c\"d") && same(argv[3], "e\\\\"));
    check(argc == 5 && argv[5] == 0);
    /* In the code page as GetCommandLineA gives it, the best fits of what
       Windows-1252 lacks (#777): "Z\xF3lw.txt", not "?\xF3?w.txt". */
    check(argc >= 5 && same(argv[4], "Z\xF3lw.txt")); /* 6, 12 */
}

static void wide(int argc, WCHAR **argv) {
    static const WCHAR program[] = {'C', ':', '\\', 'O', 'T', 'W', '\\', 'A', 'R', 'G', 'V', '3', '2', '.', 'E', 'X', 'E', 0};
    static const WCHAR ab[] = {'a', ' ', 'b', 0};
    check(argc == 5);                               /* 13, 18 */
    check(argc >= 1 && same_w(argv[0], program));
    check(argc >= 2 && same_w(argv[1], ab));
    check(argc >= 5 && same_w(argv[4], TURTLE));
    check(argc == 5 && argv[5] == 0);
}

void start(void) {
    STARTUPINFO_CRT info = {0};
    int argc = 0;
    char **argv = 0, **env = 0;
    WCHAR **wargv = 0, **wenv = 0;
    __getmainargs(&argc, &argv, &env, 0, &info);
    narrow(argc, argv);
    __argc == argc ? narrow(__argc, __argv) : check(0);
    argc = 0;
    __wgetmainargs(&argc, &wargv, &wenv, 0, &info);
    wide(argc, wargv);
    wide(__argc, __wargv);
    ExitProcess(failed ? 100 * first + failed : 0);
}
