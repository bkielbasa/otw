/* LEFTCB.EXE (64-bit) and LEFTCB32.EXE (32-bit): a thread leaves a
 * callback the system called without returning from it, then waits for
 * the thread that started it (#459).
 *
 * CoreCLR goes on after a catch by restoring the catching frame's
 * registers itself, from inside the exception handler the system called;
 * a program can longjmp out of its window procedure. Either way the
 * thread then runs in a frame above the system call that made the
 * callback. Here a second thread does so twice, once out of a vectored
 * exception handler (RaiseException) and once out of its window procedure
 * (SendMessage), and then sets an event and waits for the first thread to
 * answer with another. On Windows the answer comes at once. On OTW the
 * first thread runs under the second one on the host stack while it
 * waits: the second thread has to come off the CPU for it to go on, which
 * it could not while it was still counted inside the callback it had
 * left; its wait timed out.
 *
 * Exit code 0 when both went as on Windows, else 10 * the first's result
 * + the second's: 2 the second thread's wait for the answer timed out, 3
 * the callback returned, 4 or 5 the first thread's waits timed out. */
#include "win.h"

typedef struct {
    DWORD ExceptionCode, ExceptionFlags;
    void *ExceptionRecord, *ExceptionAddress;
    DWORD NumberParameters;
    UINT_PTR ExceptionInformation[15];
} EXCEPTION_RECORD;

typedef struct {
    EXCEPTION_RECORD *ExceptionRecord;
    void *ContextRecord;
} EXCEPTION_POINTERS;

typedef DWORD(WINAPI *THREAD_START)(void *);
typedef LONG(WINAPI *VECTORED_HANDLER)(EXCEPTION_POINTERS *);

IMPORT HANDLE WINAPI CreateThread(void *, UINT_PTR, THREAD_START, void *, DWORD, DWORD *);
IMPORT HANDLE WINAPI CreateEventA(void *, BOOL, BOOL, LPCSTR);
IMPORT BOOL WINAPI SetEvent(HANDLE);
IMPORT DWORD WINAPI WaitForSingleObject(HANDLE, DWORD);
IMPORT BOOL WINAPI GetExitCodeThread(HANDLE, DWORD *);
IMPORT BOOL WINAPI CloseHandle(HANDLE);
IMPORT void *WINAPI AddVectoredExceptionHandler(DWORD, VECTORED_HANDLER);
IMPORT DWORD WINAPI RemoveVectoredExceptionHandler(void *);
IMPORT void WINAPI RaiseException(DWORD, DWORD, DWORD, const UINT_PTR *);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI DestroyWindow(HWND);

#define WM_USER 0x0400
#define LEAVE_CODE 0xE0000459u

static void *jump[5];
static HANDLE answered, go_on;

/* The callbacks: each leaves by a jump into the thread's outer frame. */
static LONG WINAPI vectored(EXCEPTION_POINTERS *pointers) {
    if (pointers->ExceptionRecord->ExceptionCode == LEAVE_CODE) __builtin_longjmp(jump, 1);
    return 0; /* EXCEPTION_CONTINUE_SEARCH */
}

static LRESULT WINAPI window_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_USER) __builtin_longjmp(jump, 1);
    return DefWindowProcA(window, message, wparam, lparam);
}

/* Out of the callback: tell the first thread, then wait for its answer. */
static DWORD answer(void) {
    SetEvent(answered);
    return WaitForSingleObject(go_on, 5000) == 0 ? 1 : 2;
}

static DWORD WINAPI out_of_an_exception_handler(void *unused) {
    (void)unused;
    static void *handler;
    if (__builtin_setjmp(jump) == 0) {
        handler = AddVectoredExceptionHandler(1, vectored);
        RaiseException(LEAVE_CODE, 0, 0, 0);
        return 3;
    }
    RemoveVectoredExceptionHandler(handler);
    return answer();
}

static DWORD WINAPI out_of_a_window_procedure(void *unused) {
    (void)unused;
    static WNDCLASSA class;
    static HWND window;
    class.lpfnWndProc = window_proc;
    class.lpszClassName = "leftcb";
    RegisterClassA(&class);
    window = CreateWindowExA(0, "leftcb", "leftcb", 0, 0, 0, 100, 100, 0, 0, 0, 0);
    if (__builtin_setjmp(jump) == 0) {
        SendMessageA(window, WM_USER, 0, 0);
        return 3;
    }
    DWORD result = answer();
    DestroyWindow(window);
    return result;
}

static DWORD run(THREAD_START thread) {
    answered = CreateEventA(0, 0, 0, 0);
    go_on = CreateEventA(0, 0, 0, 0);
    HANDLE handle = CreateThread(0, 0, thread, 0, 0, 0);
    if (WaitForSingleObject(answered, 20000) != 0) return 4;
    SetEvent(go_on);
    if (WaitForSingleObject(handle, 20000) != 0) return 5;
    DWORD code = 6;
    GetExitCodeThread(handle, &code);
    CloseHandle(handle);
    CloseHandle(answered);
    CloseHandle(go_on);
    return code;
}

void start(void) {
    DWORD first = run(out_of_an_exception_handler);
    DWORD second = run(out_of_a_window_procedure);
    ExitProcess(first == 1 && second == 1 ? 0 : first * 10 + second);
}
