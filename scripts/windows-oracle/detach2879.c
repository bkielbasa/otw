/* FreeLibrary and LoadLibrary while a process ends (#2879): what a DLL
 * freed in another DLL's DLL_PROCESS_DETACH, in a function given to atexit
 * or with a thread still in it is told, whether its pages stay, and when
 * the functions a DLL and the program gave to atexit run.
 *
 * One source (detach2879.yml): the program without NAME, each DLL (`a`,
 * which imports `b`; `c`, `d`, `s`, `t`) with NAME, and IMPORTS_B for
 * `a`; with STATIC the program imports `s` and `t` (detach2879s.exe). The
 * program runs each case in a process of its own, a copy of itself or
 * detach2879s.exe, with the case's name in the environment variable
 * `detach2879`; a case that does not end in 20 s is ended.
 *
 * Every DLL says each call of its DllMain and of the function it gave to
 * atexit in its attach. `a` keeps the DLL `a_keep` loads and, in its
 * detach, does what the case asks:
 *
 *  late, early, early-exitprocess, thread, atexit  frees what it kept,
 *      twice;
 *  self   frees itself and `b`, which it imports;
 *  load   loads `d` and frees it.
 *
 * In `in-attach-NAME` the DLL NAME loads `c` in its attach, and frees it,
 * twice, in its detach.
 *
 * It prints codes, booleans and the order of calls to its own DLLs only. */
#include <windows.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "user32.lib")

static void say(const char *format, ...)
{
    char text[400];
    DWORD done;
    va_list list;
    va_start(list, format);
    wvsprintfA(text, format, list);
    va_end(list);
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, lstrlenA(text), &done, NULL);
}

/* Whether the pages at `module` are an image's still. */
static int mapped(HMODULE module)
{
    MEMORY_BASIC_INFORMATION info;
    if (!VirtualQuery(module, &info, sizeof info)) return 0;
    return info.State == MEM_COMMIT && info.Type == MEM_IMAGE;
}

static int shutting(void)
{
    typedef BOOLEAN (NTAPI *Shutdown)(void);
    Shutdown shutdown = (Shutdown)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlDllShutdownInProgress");
    return shutdown ? shutdown() : -1;
}

/* `who` says of the DLL `name`, once at `module`: its pages, whether it is
 * found by name, whether the process is ending. */
static void there(const char *who, const char *name, HMODULE module)
{
    char file[32];
    wsprintfA(file, "%s.dll", name);
    say("    %s: %s mapped %d, found %d, ending %d\n", who, name, mapped(module), GetModuleHandleA(file) != NULL, shutting());
}

static void release(const char *who, const char *name, HMODULE module)
{
    BOOL freed;
    SetLastError(1234);
    freed = FreeLibrary(module);
    say("    %s: frees %s: %d, error %lu\n", who, name, freed, GetLastError());
    there(who, name, module);
}

#ifdef NAME

#define TEXT2(a) #a
#define TEXT1(a) TEXT2(a)
#define JOIN2(a, b) a##b
#define JOIN1(a, b) JOIN2(a, b)
#define ME TEXT1(NAME)

#ifdef IMPORTS_B
__declspec(dllimport) int b_value(void);
#endif

static HMODULE kept;
static char kept_name[16];
static volatile LONG spinning;

__declspec(dllexport) int JOIN1(NAME, _value)(void)
{
#ifdef IMPORTS_B
    if (GetEnvironmentVariableA("never", NULL, 0)) return b_value();
#endif
    return 1;
}

__declspec(dllexport) int JOIN1(NAME, _keep)(const char *name)
{
    char file[32];
    wsprintfA(file, "%s.dll", name);
    lstrcpynA(kept_name, name, sizeof kept_name);
    kept = LoadLibraryA(file);
    return kept != NULL;
}

/* What a thread does: it stays in this DLL. */
__declspec(dllexport) void JOIN1(NAME, _spin)(void)
{
    for (;;) {
        InterlockedIncrement(&spinning);
        Sleep(5);
    }
}

__declspec(dllexport) LONG JOIN1(NAME, _spun)(void)
{
    return spinning;
}

static void at_exit(void)
{
    say("    " ME ": its atexit function, ending %d\n", shutting());
}

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, void *reserved)
{
    char what[32] = "";
    if (reason != DLL_PROCESS_ATTACH && reason != DLL_PROCESS_DETACH) return TRUE;
    say("    " ME ": %s, reserved %d\n", reason ? "attach" : "detach", reserved != NULL);
    GetEnvironmentVariableA("detach2879", what, sizeof what);
    if (reason == DLL_PROCESS_ATTACH) {
        atexit(at_exit);
        if (!lstrcmpA(what, "in-attach-" ME)) {
            lstrcpynA(kept_name, "c", sizeof kept_name);
            kept = LoadLibraryA("c.dll");
            say("    " ME ": loaded c in its attach: %d\n", kept != NULL);
        }
        return TRUE;
    }
    if (!lstrcmpA(what, "self") && !lstrcmpA(ME, "a")) {
        HMODULE b = GetModuleHandleA("b.dll");
        release(ME, "a", module);
        release(ME, "b", b);
        release(ME, "b", b);
    } else if (!lstrcmpA(what, "load") && !lstrcmpA(ME, "a")) {
        HMODULE d;
        SetLastError(1234);
        d = LoadLibraryA("d.dll");
        say("    " ME ": loads d: %d, error %lu\n", d != NULL, GetLastError());
        if (d) {
            there(ME, "d", d);
            release(ME, "d", d);
        }
    } else if (kept) {
        release(ME, kept_name, kept);
        release(ME, kept_name, kept);
    }
    return TRUE;
}

#else

#ifdef STATIC
__declspec(dllimport) int s_value(void);
__declspec(dllimport) int t_value(void);
#endif

typedef int (*Keep)(const char *);
typedef LONG (*Spun)(void);

static HMODULE a_dll, c_dll;

static HMODULE load(const char *name)
{
    char file[32];
    HMODULE module;
    wsprintfA(file, "%s.dll", name);
    say("  load %s\n", name);
    module = LoadLibraryA(file);
    if (!module) say("  load %s failed: %lu\n", name, GetLastError());
    return module;
}

static void keep(const char *name)
{
    Keep a_keep = (Keep)GetProcAddress(a_dll, "a_keep");
    say("  a keeps %s\n", name);
    say("  a keeps %s: %d\n", name, a_keep(name));
}

static DWORD WINAPI spins(void *spin)
{
    ((void (*)(void))spin)();
    return 0;
}

static void program_at_exit(void)
{
    say("    program: its atexit function, ending %d\n", shutting());
}

static void frees_a(void)
{
    say("    program: its second atexit function\n");
    release("program", "a", a_dll);
    there("program", "c", c_dll);
    there("program", "b", GetModuleHandleA("b.dll"));
}

static int child(const char *name)
{
    atexit(program_at_exit);
    if (!strcmp(name, "late")) {
        /* `c` is initialised after `a`: told of the end before it. */
        a_dll = load("a");
        keep("c");
    } else if (!strcmp(name, "early") || !strcmp(name, "early-exitprocess") || !strcmp(name, "thread") || !strcmp(name, "atexit")) {
        /* `c` is initialised before `a`, and only `a` holds it. */
        c_dll = load("c");
        a_dll = load("a");
        keep("c");
        say("  program frees c: %d\n", FreeLibrary(c_dll));
        if (!strcmp(name, "thread")) {
            Spun c_spun = (Spun)GetProcAddress(c_dll, "c_spun");
            int i;
            void *c_spin = (void *)GetProcAddress(c_dll, "c_spin");
            if (c_spin) CreateThread(NULL, 0, spins, c_spin, 0, NULL);
            for (i = 0; i < 400 && c_spun() < 3; i++) Sleep(5);
            say("  a thread is in c: %d\n", c_spun() >= 3);
        }
        if (!strcmp(name, "atexit")) atexit(frees_a);
        if (!strcmp(name, "early-exitprocess")) {
            say("  ExitProcess\n");
            ExitProcess(7);
        }
    } else if (!strcmp(name, "self") || !strcmp(name, "load") || !strcmp(name, "in-attach-a")) {
        a_dll = load("a");
    } else if (!strcmp(name, "in-attach-s") || !strcmp(name, "in-attach-t")) {
        /* (The program imports `s` and `t`, STATIC.) */
    } else {
        return 99;
    }
    say("  return\n");
    return 5;
}

int main(int argc, char **argv)
{
    static const char *cases[] = { "late", "early", "early-exitprocess", "thread", "atexit", "self", "load", "in-attach-a", "in-attach-s", "in-attach-t" };
    char self[MAX_PATH], line[MAX_PATH + 64];
    int i;
#ifdef STATIC
    if (GetEnvironmentVariableA("never", NULL, 0)) return s_value() + t_value();
#endif
    if (argc > 1) return child(argv[1]);
    GetModuleFileNameA(NULL, self, sizeof self);
    for (i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        STARTUPINFOA start = { sizeof start };
        PROCESS_INFORMATION process;
        DWORD code = 0;
        say("%s\n", cases[i]);
        SetEnvironmentVariableA("detach2879", cases[i]);
        /* (Beside this one: the program that imports `s` and `t`.) */
        if (!strcmp(cases[i], "in-attach-s") || !strcmp(cases[i], "in-attach-t")) wsprintfA(line, "detach2879s.exe %s", cases[i]);
        else wsprintfA(line, "\"%s\" %s", self, cases[i]);
        if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &start, &process)) {
            say("  no process: %lu\n", GetLastError());
            continue;
        }
        if (WaitForSingleObject(process.hProcess, 20000) != WAIT_OBJECT_0) {
            TerminateProcess(process.hProcess, 0x4d);
            WaitForSingleObject(process.hProcess, 5000);
        }
        GetExitCodeProcess(process.hProcess, &code);
        say("  exit code %lx\n", code);
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    return 0;
}

#endif
