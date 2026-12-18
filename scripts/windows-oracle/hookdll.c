/* The hook DLL of hookmod.c (#835): one hook procedure that hands on.
 *
 *     cl /nologo /W3 /LD hookdll.c user32.lib
 */
#include <windows.h>

__declspec(dllexport) LRESULT CALLBACK HookProc(int code, WPARAM wparam, LPARAM lparam)
{
    return CallNextHookEx(0, code, wparam, lparam);
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, void *reserved)
{
    (void)instance;
    (void)reason;
    (void)reserved;
    return TRUE;
}
