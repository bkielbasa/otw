/* ARGV32.EXE: a 32-bit program of msvcrt.dll (as MinGW and older Visual
 * C++ build `main` and `wmain`) takes its arguments from the C run-time,
 * split as its start-up code splits the command line (#756):
 * __getmainargs, __wgetmainargs and the variables __argc, __argv and
 * __wargv. tests/argv_guest.rs starts it with
 *   "C:\OTW\ARGV32.EXE" "a b" c\"d e\\ Żółw.txt
 * It ends with 0 when every check passed, else 100 * (the first failed
 * check) + the number failed.
 *
 * #782: wcstombs and printf's %ls convert in the C locale (setlocale): in
 * "C" a character past U+00FF fails (-1), in ".ACP" it is its best fit in
 * Windows-1252, in ".1250" Polish's own bytes. #783: _putenv's text in
 * the code page reaches getenv as it was, _wgetenv and
 * GetEnvironmentVariableW whole. #785: mbstowcs and swprintf's %hs
 * convert the other way in the locale too: in "C" a byte is the
 * character of the same number (0x80 is U+0080), in ".ACP" Windows-1252's
 * (the euro sign), in ".1250" Polish's, in ".OCP" code page 437's. #786:
 * sprintf, _snprintf and vsprintf format as printf does (%ls in the
 * locale, %.2f, %I64d). */
#include "win.h"

typedef unsigned short WCHAR;
typedef struct { int newmode; } STARTUPINFO_CRT;

IMPORT void WINAPI ExitProcess(UINT);
IMPORT int __cdecl __getmainargs(int *, char ***, char ***, int, STARTUPINFO_CRT *);
IMPORT int __cdecl __wgetmainargs(int *, WCHAR ***, WCHAR ***, int, STARTUPINFO_CRT *);
IMPORT extern int __argc;
IMPORT extern char **__argv;
IMPORT extern WCHAR **__wargv;
IMPORT char *__cdecl setlocale(int, const char *);
IMPORT unsigned int __cdecl wcstombs(char *, const WCHAR *, unsigned int);
IMPORT int __cdecl printf(const char *, ...);
IMPORT unsigned int __cdecl mbstowcs(WCHAR *, const char *, unsigned int);
IMPORT int __cdecl swprintf(WCHAR *, const WCHAR *, ...);
IMPORT int __cdecl sprintf(char *, const char *, ...);
IMPORT int __cdecl _snprintf(char *, unsigned int, const char *, ...);
IMPORT int __cdecl _putenv(const char *);
IMPORT char *__cdecl getenv(const char *);
IMPORT WCHAR *__cdecl _wgetenv(const WCHAR *);
IMPORT DWORD WINAPI GetEnvironmentVariableW(const WCHAR *, WCHAR *, DWORD);

static int failed, first, number;

/* What the compiler references when a program uses floating point (the
   C run-time's own, which this program does not link). */
int _fltused;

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

/* "café" */
static const WCHAR CAFE[] = {'c', 'a', 'f', 0xE9, 0};

static void locale(void) {
    char out[32];
    check(same(setlocale(0, 0), "C"));                        /* 23 */
    /* "C": Ż is past U+00FF. */
    check(wcstombs(out, TURTLE, sizeof out) == (unsigned int)-1);
    check(printf("%ls\n", TURTLE) == -1);
    check(wcstombs(out, CAFE, sizeof out) == 4 && same(out, "caf\xE9"));
    /* The ANSI code page: best fits. */
    check(same(setlocale(0, ".ACP"), "English_United States.1252"));
    check(wcstombs(out, TURTLE, sizeof out) == 8 && same(out, "Z\xF3lw.txt"));
    check(printf("%ls\n", TURTLE) == 9);
    /* Polish's code page. */
    check(same(setlocale(0, ".1250"), "English_United States.1250"));
    check(wcstombs(out, TURTLE, sizeof out) == 8 && same(out, "\xAF\xF3\xB3w.txt"));
    check(same(setlocale(0, "C"), "C"));                      /* 32 */
}

/* "[%hs]" */
static const WCHAR HS[] = {'[', '%', 'h', 's', ']', 0};

/* #785, #786: narrow to wide in the locale; the buffer printf functions
   as printf. */
static void widen(void) {
    WCHAR w[32];
    char out[32];
    /* "C": 0x80 is U+0080, 0xB3 U+00B3; Ż does not convert. */
    check(mbstowcs(w, "\x80\xB3", 32) == 2 && w[0] == 0x80 && w[1] == 0xB3); /* 37 */
    check(swprintf(w, HS, "\x80") == 3 && w[1] == 0x80);
    check(sprintf(out, "[%ls]", TURTLE) == -1);
    check(sprintf(out, "%.2f|%I64d", 3.14159, (long long)1 << 40) == 18 && same(out, "3.14|1099511627776"));
    check(_snprintf(out, 3, "%d", 12345) == -1 && out[0] == '1' && out[2] == '3');
    /* The ANSI code page: 0x80 is the euro sign, Ż's best fit. */
    check(same(setlocale(0, ".ACP"), "English_United States.1252"));
    check(mbstowcs(w, "\x80", 32) == 1 && w[0] == 0x20AC);
    check(swprintf(w, HS, "\x80") == 3 && w[1] == 0x20AC);
    check(sprintf(out, "[%ls]", TURTLE) == 10 && same(out, "[Z\xF3lw.txt]"));
    /* Polish's code page: 0xB3 is l with a stroke. */
    check(same(setlocale(0, ".1250"), "English_United States.1250"));
    check(mbstowcs(w, "\xB3", 32) == 1 && w[0] == 0x142);
    /* The OEM code page: 0x82 is e acute, 0xC9 a box corner. */
    check(same(setlocale(0, ".OCP"), "English_United States.437"));
    check(mbstowcs(w, "\x82\xC9", 32) == 2 && w[0] == 0xE9 && w[1] == 0x2554);
    check(same(setlocale(0, "C"), "C"));                      /* 50 */
}

static void environment(void) {
    static const WCHAR name[] = {'O', 'T', 'W', 'C', 'A', 'F', 'E', 0};
    static WCHAR value[16];
    check(_putenv("OTWCAFE=caf\xE9") == 0);                 /* 33 */
    check(same(getenv("OTWCAFE"), "caf\xE9"));
    check(same_w(_wgetenv(name), CAFE));
    check(GetEnvironmentVariableW(name, value, 16) == 4 && same_w(value, CAFE)); /* 36 */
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
    locale();
    environment();
    widen();
    ExitProcess(failed ? 100 * first + failed : 0);
}
