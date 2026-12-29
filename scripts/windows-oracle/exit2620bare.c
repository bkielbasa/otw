/* A program without a C run-time that imports one.dll and has a TLS
 * callback of its own (#2620): it starts a thread, then returns from its
 * entry point.
 *
 * cl /nologo /W3 /GS- /c exit2620bare.c
 * link /nologo /subsystem:console /entry:begin exit2620bare.obj one.lib
 *      kernel32.lib user32.lib libcmt.lib (for _tls_used) */
#include <windows.h>
#include "exit2620.h"

__declspec(dllimport) void give(struct Share *given);
__declspec(thread) int thread_data = 42;

static void say(const char *format, ...)
{
    char text[200];
    DWORD done;
    va_list list;
    va_start(list, format);
    wvsprintfA(text, format, list);
    va_end(list);
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, lstrlenA(text), &done, NULL);
}

static void NTAPI callback(void *module, DWORD reason, void *reserved)
{
    thread_data++;
    say("    program tls %lu, reserved %d\n", reason, reserved != NULL);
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

static DWORD WINAPI nothing(void *unused) { return 3; }

int WINAPI begin(void *peb)
{
    HANDLE thread;
    say("  begins\n");
    give(NULL);
    thread = CreateThread(NULL, 0, nothing, NULL, 0, NULL);
    WaitForSingleObject(thread, 5000);
    if (lstrlenA(GetCommandLineA()) > 10) {
        say("  exits\n");
        ExitProcess(9);
    }
    say("  returns\n");
    return 9;
}
