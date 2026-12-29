/* leave2655.c's DLL: counts what it is told; as leave2655two.dll (TWO) its
 * DllMain ends the thread that loads (leave2655_in set) or frees it
 * (leave2655_out).
 *
 * cl /nologo /W3 /LD leave2655dll.c [/DTWO] */
#include <windows.h>

static LONG counts[4];

__declspec(dllexport) LONG told(LONG reason) { return InterlockedExchange(&counts[reason & 3], 0); }

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, void *reserved)
{
    InterlockedIncrement(&counts[reason & 3]);
#ifdef TWO
    if (reason == DLL_PROCESS_ATTACH && GetEnvironmentVariableA("leave2655_in", NULL, 0)) ExitThread(4);
    if (reason == DLL_PROCESS_DETACH && !reserved && GetEnvironmentVariableA("leave2655_out", NULL, 0)) ExitThread(4);
#endif
    return TRUE;
}
