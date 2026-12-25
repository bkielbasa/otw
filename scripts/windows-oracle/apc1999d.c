/* apc1999d.c: the DLL of apc1999.c (#1999). Its DllMain, on
 * DLL_PROCESS_ATTACH, queues a user APC to the current thread; the APC
 * counts that it ran.
 *
 * cl /nologo /W3 /LD apc1999d.c /Feapc1999d.dll
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>

static volatile LONG ran, queued;

static void CALLBACK routine(ULONG_PTR argument)
{
    (void)argument;
    InterlockedIncrement(&ran);
}

__declspec(dllexport) LONG apc1999_ran(void)
{
    return ran;
}

__declspec(dllexport) LONG apc1999_queued(void)
{
    return queued;
}

/* What DllMain(DLL_PROCESS_ATTACH)'s third argument was: [0] 1 if NULL,
 * [1] 1 if inside this thread's stack, [2] its first DWORD read as a
 * CONTEXT's ContextFlags, [3] 1 if that CONTEXT's instruction pointer is
 * ntdll's RtlUserThreadStart, [4] 1 if its first-argument register (Rcx /
 * Eax) is the program's entry point. */
static LONG reserved_seen[5];

__declspec(dllexport) LONG apc1999_reserved(int what)
{
    return reserved_seen[what];
}

static void look_at(LPVOID reserved)
{
    NT_TIB *tib = (NT_TIB *)NtCurrentTeb();
    CONTEXT *context = (CONTEXT *)reserved;
    BYTE *exe = (BYTE *)GetModuleHandleA(NULL);
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(exe + ((IMAGE_DOS_HEADER *)exe)->e_lfanew);
    ULONG_PTR entry = (ULONG_PTR)exe + nt->OptionalHeader.AddressOfEntryPoint;
    ULONG_PTR start = (ULONG_PTR)GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlUserThreadStart");
    reserved_seen[0] = reserved == NULL;
    if (!reserved) return;
    reserved_seen[1] = (BYTE *)reserved >= (BYTE *)tib->StackLimit && (BYTE *)reserved < (BYTE *)tib->StackBase;
    reserved_seen[2] = (LONG)context->ContextFlags;
#ifdef _WIN64
    reserved_seen[3] = context->Rip == start;
    reserved_seen[4] = context->Rcx == entry;
#else
    reserved_seen[3] = context->Eip == start;
    reserved_seen[4] = context->Eax == entry;
#endif
}

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID reserved)
{
    (void)instance;
    if (reason == DLL_PROCESS_ATTACH) look_at(reserved);
    if (reason == DLL_PROCESS_ATTACH && QueueUserAPC(routine, GetCurrentThread(), 0)) queued = 1;
    return TRUE;
}
