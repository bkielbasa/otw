/* The DLLs unload2599.c loads (#2599): each says every call of its DllMain
 * and of its TLS callback, and what the environment variable NAME_do asks
 * of it. One source, built once for each DLL (unload2599.yml):
 *
 *  NAME     its name;
 *  NEEDS    the DLL it imports `NEEDS_value` from;
 *  NEEDS2   a second one;
 *  VERSION_ what its `value` answers;
 *  WITH_TLS it has a TLS callback and __declspec(thread) data.
 *
 * NAME_do, letters: `f` DllMain answers FALSE to an attach, `d` FALSE to a
 * detach, `i` loads low.dll in its attach and frees it in its detach, `I`
 * frees it in a detach at the process's end too, `s` loads itself in its
 * detach, `S` frees itself there, `q` DisableThreadLibraryCalls. */
#include <windows.h>
#include <psapi.h>
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "psapi.lib")

#define TEXT2(a) #a
#define TEXT1(a) TEXT2(a)
#define JOIN2(a, b) a##b
#define JOIN1(a, b) JOIN2(a, b)
#define ME TEXT1(NAME)

#ifndef VERSION_
#define VERSION_ 1
#endif

#ifdef NEEDS
__declspec(dllimport) int JOIN1(NEEDS, _value)(void);
#endif
#ifdef NEEDS2
__declspec(dllimport) int JOIN1(NEEDS2, _value)(void);
#endif

static HMODULE inner;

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

__declspec(dllexport) int JOIN1(NAME, _value)(void)
{
    int value = VERSION_;
#ifdef NEEDS
    if (GetEnvironmentVariableA("never", NULL, 0)) value += JOIN1(NEEDS, _value)();
#endif
#ifdef NEEDS2
    if (GetEnvironmentVariableA("never", NULL, 0)) value += JOIN1(NEEDS2, _value)();
#endif
    return value;
}

__declspec(dllexport) LRESULT CALLBACK procedure(int code, WPARAM w, LPARAM l)
{
    say("    " ME " hook called\n");
    return CallNextHookEx(NULL, code, w, l);
}

__declspec(dllexport) LRESULT CALLBACK window(HWND hwnd, UINT message, WPARAM w, LPARAM l)
{
    return DefWindowProcA(hwnd, message, w, l);
}

#ifndef _WIN64
#pragma comment(linker, "/export:procedure=_procedure@12")
#pragma comment(linker, "/export:window=_window@16")
#pragma comment(linker, "/export:leave=_leave@4")
#endif

/* The DLL ends the thread of the program that called it. */
__declspec(dllexport) DWORD WINAPI leave(void *module)
{
    FreeLibraryAndExitThread((HMODULE)module, 7);
}

static BOOL asked(char letter)
{
    char text[32];
    int i;
    if (!GetEnvironmentVariableA(ME "_do", text, sizeof text)) return FALSE;
    for (i = 0; text[i]; i++) if (text[i] == letter) return TRUE;
    return FALSE;
}

/* What of a DLL is there: found by its name, its path told, one of its
 * functions found, found by an address in it, among the process's modules,
 * its memory mapped. `base` as the program left it in the environment. */
static void there(const char *name)
{
    char text[64], path[MAX_PATH], file[32], value[32];
    HMODULE base, found = NULL, list[256];
    MEMORY_BASIC_INFORMATION info;
    DWORD size = 0, i;
    BOOL listed = FALSE;
    wsprintfA(file, "%s_at", name);
    if (!GetEnvironmentVariableA(file, text, sizeof text)) return;
    {
        ULONG_PTR at = 0;
        for (i = 0; text[i]; i++) at = at * 16 + (text[i] <= '9' ? text[i] - '0' : (text[i] | 32) - 'a' + 10);
        base = (HMODULE)at;
    }
    wsprintfA(file, "%s.dll", name);
    wsprintfA(value, "%s_value", name);
    if (EnumProcessModules(GetCurrentProcess(), list, sizeof list, &size))
        for (i = 0; i < size / sizeof list[0] && i < 256; i++) listed |= list[i] == base;
    ZeroMemory(&info, sizeof info);
    VirtualQuery(base, &info, sizeof info);
    say("      %s: named %d, path %d, function %d, address %d, listed %d, mapped %d\n", name,
        GetModuleHandleA(file) == base, GetModuleFileNameA(base, path, MAX_PATH) != 0, GetProcAddress(base, value) != NULL,
        GetModuleHandleExA(6, (LPCSTR)((char *)base + 0x1000), &found) && found == base, listed, info.State == MEM_COMMIT);
}

static void state(void)
{
    if (!GetEnvironmentVariableA("detail", NULL, 0)) return;
    there("top");
    there("low");
    there("low2");
}

static const char *reasons[] = { "detach", "attach", "thread attach", "thread detach" };

static const char *thread(void)
{
    char text[16];
    int id = 0, i;
    if (!GetEnvironmentVariableA("first", text, sizeof text)) return "?";
    for (i = 0; text[i]; i++) id = id * 10 + text[i] - '0';
    return (DWORD)id == GetCurrentThreadId() ? "first" : "other";
}

#ifdef WITH_TLS
__declspec(thread) int thread_data = 42;

static void NTAPI callback(void *module, DWORD reason, void *reserved)
{
    say("    " ME " tls %s, reserved %d, %s thread\n", reasons[reason], reserved != NULL, thread());
}

#ifdef _WIN64
#pragma comment(linker, "/INCLUDE:_tls_used")
#pragma comment(linker, "/INCLUDE:tls_callback")
#pragma const_seg(".CRT$XLB")
EXTERN_C const PIMAGE_TLS_CALLBACK tls_callback = callback;
#pragma const_seg()
#else
#pragma comment(linker, "/INCLUDE:__tls_used")
#pragma comment(linker, "/INCLUDE:_tls_callback")
#pragma data_seg(".CRT$XLB")
EXTERN_C PIMAGE_TLS_CALLBACK tls_callback = callback;
#pragma data_seg()
#endif

__declspec(dllexport) int data(void)
{
    return thread_data++;
}
#endif

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, void *reserved)
{
    say("    " ME " main %s, reserved %d, %s thread\n", reasons[reason], reserved != NULL, thread());
    if (reason == DLL_PROCESS_ATTACH) {
        char text[32];
        wsprintfA(text, "%p", (void *)module);
        SetEnvironmentVariableA(ME "_at", text);
        if (asked('q')) DisableThreadLibraryCalls(module);
        if (asked('i') || asked('I')) {
            inner = LoadLibraryA("low.dll");
            say("    " ME " loaded low in its attach: %d\n", inner != NULL);
        }
        return !asked('f');
    }
    if (reason == DLL_PROCESS_DETACH) {
        state();
        if (reserved ? asked('I') : asked('i') || asked('I')) {
            BOOL freed = FreeLibrary(inner);
            say("    " ME " freed low in its detach: %d\n", freed);
        }
        if (asked('s')) {
            HMODULE again;
            SetLastError(1234);
            again = LoadLibraryA(ME ".dll");
            say("    " ME " loaded itself in its detach: %s, error %lu\n", again == module ? "the same" : again ? "another" : "none", GetLastError());
        }
        if (asked('S')) {
            BOOL freed;
            SetLastError(1234);
            freed = FreeLibrary(module);
            say("    " ME " freed itself in its detach: %d, error %lu\n", freed, GetLastError());
        }
        return !asked('d');
    }
    return TRUE;
}
