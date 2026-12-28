// resenum2450's DLL: one export and nothing else. Linked without
// resources it is the file the probe fills through UpdateResource
// (`base2450-ARCH.dll`); linked with resenum2450.rc's language-neutral
// half it is the file with a `.mui` satellite (`mui2450-ARCH.dll`).
#include <windows.h>

__declspec(dllexport) int resenum2450_answer(void) {
    return 2450;
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved) {
    (void)instance;
    (void)reason;
    (void)reserved;
    return TRUE;
}
