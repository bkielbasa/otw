/* apc1999.c: when a user APC that a DLL's DllMain(DLL_PROCESS_ATTACH)
 * queues to the current thread runs (#1999): the MSYS2 (Cygwin) runtime
 * queues one so from msys-2.0.dll's DllMain and expects it to have run by
 * the time the program's own code does. With apc1999d.c (the DLL): for a
 * DLL the program imports, before the program's entry point (no C
 * runtime: /ENTRY), and for one LoadLibrary loads, after LoadLibrary
 * returns, after a non-alertable wait and after an alertable one. Also
 * what each DllMain(DLL_PROCESS_ATTACH) was given as its third argument
 * (NULL, or the first thread's CONTEXT), which the MSYS2 runtime tests.
 *
 * cl /nologo /W3 /LD apc1999d.c /Feapc1999d.dll
 * copy apc1999d.dll apc1999e.dll
 * cl /nologo /W3 /GS- apc1999.c apc1999d.lib kernel32.lib user32.lib /link /ENTRY:start /SUBSYSTEM:CONSOLE /NODEFAULTLIB
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

__declspec(dllimport) LONG apc1999_ran(void);
__declspec(dllimport) LONG apc1999_queued(void);
__declspec(dllimport) LONG apc1999_reserved(int what);

static void say(const char *text)
{
    DWORD written;
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, lstrlenA(text), &written, NULL);
}

static void say_number(const char *what, LONG value)
{
    char line[96];
    wsprintfA(line, "%s: %ld\r\n", what, value);
    say(line);
}

typedef LONG (*reserved_t)(int);

/* DllMain(DLL_PROCESS_ATTACH)'s third argument, as apc1999d.c saw it. */
static void reserved_lines(const char *dll, reserved_t seen)
{
    static const char *const what[5] = {
        "reserved is NULL", "reserved is in the stack", "reserved ContextFlags",
        "reserved pc is RtlUserThreadStart", "reserved first argument is the entry point",
    };
    char line[96];
    int i;
    for (i = 0; i < 5; i++) {
        wsprintfA(line, i == 2 ? "%s: %s: 0x%08lx\r\n" : "%s: %s: %ld\r\n", dll, what[i], seen(i));
        say(line);
    }
}

void start(void)
{
    typedef LONG (*count_t)(void);
    HMODULE loaded;
    count_t ran, queued;
    /* The imported DLL's: queued in its DllMain; ran yet? */
    say_number("imported: queued", apc1999_queued());
    say_number("imported: ran at the entry point", apc1999_ran());
    reserved_lines("imported", apc1999_reserved);
    loaded = LoadLibraryA("apc1999e.dll");
    if (!loaded) {
        say("LoadLibrary failed\r\n");
        ExitProcess(1);
    }
    ran = (count_t)GetProcAddress(loaded, "apc1999_ran");
    queued = (count_t)GetProcAddress(loaded, "apc1999_queued");
    say_number("loaded: queued", queued());
    say_number("loaded: ran after LoadLibrary", ran());
    reserved_lines("loaded", (reserved_t)GetProcAddress(loaded, "apc1999_reserved"));
    Sleep(0);
    say_number("loaded: ran after Sleep(0)", ran());
    WaitForSingleObject(GetCurrentProcess(), 0);
    say_number("loaded: ran after WaitForSingleObject(0)", ran());
    say_number("SleepEx(0, TRUE)", (LONG)SleepEx(0, TRUE));
    say_number("loaded: ran after SleepEx(0, TRUE)", ran());
    say_number("imported: ran at the end", apc1999_ran());
    ExitProcess(0);
}
