/* The DLLs of exit2620.c (#2620): each says every call of its DllMain and
 * of its TLS callback, and does in one of them what the environment asks.
 * One source, built once for each DLL (exit2620.yml):
 *
 *  NAME      its name;
 *  WITH_TLS  it has a TLS callback and __declspec(thread) data.
 *
 * NAME_attach, NAME_free, NAME_exit, NAME_in, NAME_out: what DllMain does
 * at its attach, at a FreeLibrary's detach, at the detach of a process that
 * ends, as a thread begins and as one ends (`act`). */
#include <windows.h>
#include <string.h>
#include "exit2620.h"
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "winmm.lib")

#define TEXT2(a) #a
#define TEXT1(a) TEXT2(a)
#define ME TEXT1(NAME)

static struct Share *share;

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

__declspec(dllexport) void give(struct Share *given) { share = given; }

static const char *thread(void)
{
    char text[16];
    int id = 0, i;
    if (!GetEnvironmentVariableA("first", text, sizeof text)) return "?";
    for (i = 0; text[i]; i++) id = id * 10 + text[i] - '0';
    return (DWORD)id == GetCurrentThreadId() ? "first" : "other";
}

static DWORD WINAPI nothing(void *unused) { return 0; }
static void NTAPI work(PTP_CALLBACK_INSTANCE instance, void *context, PTP_WORK item) { say("      work ran\n"); }
static void NTAPI tick(void *context, BOOLEAN fired) { }

static void act(const char *when, HINSTANCE module)
{
    char name[40], what[40];
    DWORD code = 99, result;
    wsprintfA(name, ME "_%s", when);
    if (!GetEnvironmentVariableA(name, what, sizeof what)) return;
    say("      does %s\n", what);
    SetLastError(1234);
    if (!strcmp(what, "exitprocess")) ExitProcess(14);
    else if (!strcmp(what, "terminate")) TerminateProcess(GetCurrentProcess(), 15);
    else if (!strcmp(what, "exitthread")) ExitThread(16);
    else if (!strcmp(what, "raise")) RaiseException(0xE1234567, 0, 0, NULL);
    else if (!strcmp(what, "fault")) *(volatile int *)16 = 1;
    else if (!strcmp(what, "quiet")) {
        result = DisableThreadLibraryCalls(module);
        say("      quiet %lu, error %lu\n", result, result ? 0 : GetLastError());
    } else if (!strcmp(what, "thread")) {
        result = WaitForSingleObject(share->thread, 3000);
        GetExitCodeThread(share->thread, &code);
        say("      waited %lx, its code %lu\n", result, code);
    } else if (!strcmp(what, "runs")) {
        LONG before = share->counter;
        Sleep(100);
        say("      it runs %d\n", share->counter != before);
    } else if (!strcmp(what, "try")) {
        say("      section %d\n", TryEnterCriticalSection(&share->section));
        say("      srw %d\n", TryAcquireSRWLockExclusive(&share->lock));
    } else if (!strcmp(what, "section")) EnterCriticalSection(&share->section);
    else if (!strcmp(what, "srw")) AcquireSRWLockExclusive(&share->lock);
    else if (!strcmp(what, "srw-shared")) AcquireSRWLockShared(&share->lock);
    else if (!strcmp(what, "mutex")) say("      waited %lx\n", WaitForSingleObject(share->mutex, INFINITE));
    else if (!strcmp(what, "event")) say("      waited %lx\n", WaitForSingleObject(share->never, INFINITE));
    else if (!strcmp(what, "event-timed")) say("      waited %lx\n", WaitForSingleObject(share->never, 200));
    else if (!strcmp(what, "condition")) {
        CRITICAL_SECTION own;
        InitializeCriticalSection(&own);
        EnterCriticalSection(&own);
        result = SleepConditionVariableCS(&share->condition, &own, INFINITE);
        say("      slept %lu, error %lu\n", result, GetLastError());
    } else if (!strcmp(what, "address")) {
        LONG zero = 0;
        result = WaitOnAddress(&share->word, &zero, sizeof zero, INFINITE);
        say("      waited %lu, error %lu\n", result, GetLastError());
    } else if (!strcmp(what, "create")) {
        HANDLE handle = CreateThread(NULL, 0, nothing, NULL, 0, NULL);
        say("      created %d, error %lu\n", handle != NULL, GetLastError());
        if (handle) say("      waited %lx\n", WaitForSingleObject(handle, 500));
    } else if (!strcmp(what, "load")) {
        HMODULE late = LoadLibraryA("late.dll");
        say("      loaded %d, error %lu\n", late != NULL, late ? 0 : GetLastError());
        SetLastError(1234);
        late = LoadLibraryA("two.dll");
        say("      loaded again %d, error %lu\n", late != NULL, late ? 0 : GetLastError());
    } else if (!strcmp(what, "heap")) {
        void *block = HeapAlloc(share->heap, 0, 16);
        say("      block %d\n", block != NULL);
    } else if (!strcmp(what, "pool")) {
        PTP_WORK item = CreateThreadpoolWork(work, NULL, NULL);
        say("      item %d, error %lu\n", item != NULL, item ? 0 : GetLastError());
        if (item) {
            SubmitThreadpoolWork(item);
            WaitForThreadpoolWorkCallbacks(item, FALSE);
        }
    } else if (!strcmp(what, "timer")) {
        say("      deleted %d\n", DeleteTimerQueueTimer(NULL, share->timer, INVALID_HANDLE_VALUE));
    } else if (!strcmp(what, "item-wait")) {
        WaitForThreadpoolWorkCallbacks(share->item, TRUE);
    } else if (!strcmp(what, "item-submit")) {
        SubmitThreadpoolWork(share->item);
        say("      submitted\n");
    } else if (!strcmp(what, "item-close")) {
        CloseThreadpoolWork(share->item);
    } else if (!strcmp(what, "pool-timer")) {
        SetThreadpoolTimer(share->pool_timer, NULL, 0, 0);
        say("      set\n");
        WaitForThreadpoolTimerCallbacks(share->pool_timer, TRUE);
        say("      waited\n");
        CloseThreadpoolTimer(share->pool_timer);
    } else if (!strcmp(what, "wait")) {
        result = UnregisterWaitEx(share->wait, INVALID_HANDLE_VALUE);
        say("      unregistered %lu, error %lu\n", result, result ? 0 : GetLastError());
    } else if (!strcmp(what, "busy-timer")) {
        result = DeleteTimerQueueTimer(share->queue, share->busy_timer, INVALID_HANDLE_VALUE);
        say("      deleted %lu, error %lu\n", result, result ? 0 : GetLastError());
    } else if (!strcmp(what, "queue")) {
        result = DeleteTimerQueueEx(share->queue, INVALID_HANDLE_VALUE);
        say("      deleted %lu, error %lu\n", result, result ? 0 : GetLastError());
    } else if (!strcmp(what, "media-timer")) {
        say("      killed %u\n", timeKillEvent(share->media_timer));
    } else if (!strcmp(what, "others-window")) {
        say("      window there %d\n", IsWindow(share->others_window));
        say("      answered %ld, error %lu\n", (long)SendMessageA(share->others_window, WM_APP, 0, 0), GetLastError());
    } else if (!strcmp(what, "once")) {
        BOOL pending = FALSE;
        result = InitOnceBeginInitialize(&share->once, 0, &pending, NULL);
        say("      begun %lu, pending %d\n", result, pending);
    } else if (!strcmp(what, "child")) {
        char line[] = "child.exe";
        STARTUPINFOA info;
        PROCESS_INFORMATION process;
        ZeroMemory(&info, sizeof info);
        info.cb = sizeof info;
        result = CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &info, &process);
        say("      started %lu, error %lu\n", result, result ? 0 : GetLastError());
        if (result) say("      waited %lx\n", WaitForSingleObject(process.hProcess, 5000));
    } else if (!strcmp(what, "window")) {
        say("      window there %d\n", IsWindow(share->window));
        say("      answered %ld\n", (long)SendMessageA(share->window, WM_APP, 0, 0));
    } else if (!strcmp(what, "file")) {
        WIN32_FILE_ATTRIBUTE_DATA data;
        ZeroMemory(&data, sizeof data);
        GetFileAttributesExA("stream.txt", GetFileExInfoStandard, &data);
        say("      its size %lu\n", data.nFileSizeLow);
    } else if (!strcmp(what, "state")) {
        BOOLEAN (NTAPI *shut)(void) = (BOOLEAN (NTAPI *)(void))GetProcAddress(GetModuleHandleA("ntdll.dll"), "RtlDllShutdownInProgress");
        GetExitCodeProcess(GetCurrentProcess(), &code);
        say("      shutdown %d, exit code %lu\n", shut(), code);
    } else if (!strcmp(what, "slow")) Sleep(700);
    else if (!strcmp(what, "stuck")) Sleep(INFINITE);
    say("      done %s\n", what);
}

static const char *reasons[] = { "detach", "attach", "thread attach", "thread detach" };
/* (A 700 ms attach and the rest go on at once: whole lines are written.) */

#ifdef WITH_TLS
__declspec(thread) int thread_data = 42;

static void NTAPI callback(void *module, DWORD reason, void *reserved)
{
    thread_data++;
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
#endif

BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, void *reserved)
{
    say("    " ME " main %s, reserved %d, %s thread\n", reasons[reason], reserved != NULL, thread());
    if (reason == DLL_PROCESS_ATTACH) act("attach", module);
    else if (reason == DLL_PROCESS_DETACH) act(reserved ? "exit" : "free", module);
    else act(reason == DLL_THREAD_ATTACH ? "in" : "out", module);
    return TRUE;
}
