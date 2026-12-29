/* What DispatchMessage takes of an exception raised in a timer's
 * procedure (#2625), beyond what msg2392.c's `timers` measured (an access
 * violation and a program's own code, raised by RaiseException):
 *
 *   CASE          the timer's procedure does CASE; DispatchMessage calls it
 *                 inside a __try/__except whose filter notes that it was
 *                 asked. `CASE off` first turns the suppression off,
 *                 `CASE bare off` has no __try/__except round it.
 *   uoi           Set- and GetUserObjectInformation of
 *                 UOI_TIMERPROC_EXCEPTION_SUPPRESSION (7).
 *
 * Each line is `CASE: ret R caught C chain S trail T`: DispatchMessage's
 * answer, the code the __except round it got, whether the 32-bit chain of
 * registration records is as before, and in order
 *   v:CODE/FLAGS  the vectored exception handler
 *   c:CODE        the vectored continue handler
 *   u:CODE        the top-level filter
 *   o:CODE        the filter round DispatchMessage
 *   i:CODE        a filter inside the procedure
 *   f, d, x       a __finally, a destructor, an __except block inside it
 * The process's exit code is printed by the workflow.
 *
 * cl /nologo /W3 /MT /TP /EHsc timer2625.c   (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <intrin.h>
#include <stdio.h>
#include <string.h>
#include <setjmp.h>

#pragma comment(lib, "user32.lib")
#pragma warning(disable: 4717 4702 4297)

#define UOI_SUPPRESSION 7
#define OWN 0xE0002625
#define OWN2 0xE0012625

static char trail[4096];
static const char *what = "";
static jmp_buf jump;
static HWND window;

static void note(const char *text)
{
    if (strlen(trail) + strlen(text) + 2 < sizeof trail) { strcat(trail, " "); strcat(trail, text); }
}

static void note_code(const char *who, EXCEPTION_POINTERS *e, int flags)
{
    char text[64];
    if (flags) sprintf(text, "%s:%08lx/%lx", who, (unsigned long)e->ExceptionRecord->ExceptionCode, (unsigned long)e->ExceptionRecord->ExceptionFlags);
    else sprintf(text, "%s:%08lx", who, (unsigned long)e->ExceptionRecord->ExceptionCode);
    note(text);
}

static LONG CALLBACK vectored(EXCEPTION_POINTERS *e) { note_code("v", e, 1); return EXCEPTION_CONTINUE_SEARCH; }
static LONG CALLBACK continued(EXCEPTION_POINTERS *e) { note_code("c", e, 0); return EXCEPTION_CONTINUE_SEARCH; }
static LONG inside(EXCEPTION_POINTERS *e, LONG answer) { note_code("i", e, 0); return answer; }
static LONG outside(EXCEPTION_POINTERS *e) { note_code("o", e, 0); return EXCEPTION_EXECUTE_HANDLER; }

static LONG WINAPI top(EXCEPTION_POINTERS *e)
{
    note_code("u", e, 0);
    printf("%s: top-level filter, trail%s\n", what, trail);
    fflush(stdout);
    return EXCEPTION_CONTINUE_SEARCH;
}

struct Noted { ~Noted() { note("d"); } };

static void throws(void) { Noted n; throw 5; }
static void throws_caught(void) { try { throws(); } catch (int) { note("x"); } }
static void throws_noexcept(void) noexcept { throws(); }
static LONG raising_filter(void) { RaiseException(OWN2, 0, 0, NULL); return EXCEPTION_EXECUTE_HANDLER; }

static volatile int deep;
static int __declspec(noinline) overflow(int n)
{
    volatile char block[2048];
    block[0] = (char)n;
    return overflow(n + 1) + block[0] + deep;
}

static volatile int *volatile nowhere;
static volatile int zero;

static void CALLBACK timer_proc(HWND w, UINT m, UINT_PTR id, DWORD now);

/* DispatchMessage calls the procedure of a timer there is alone (run
 * 52429961839: without SetTimer it answers 0 and calls nothing). */
static LRESULT send_timer(TIMERPROC proc, UINT_PTR id)
{
    MSG msg;
    if (strcmp(what, "no_timer")) SetTimer(window, id, 1000000, proc);
    memset(&msg, 0, sizeof msg);
    msg.hwnd = window; msg.message = WM_TIMER; msg.wParam = id; msg.lParam = (LPARAM)proc;
    return DispatchMessageA(&msg);
}

static void CALLBACK inner_proc(HWND w, UINT m, UINT_PTR id, DWORD now)
{
    (void)w; (void)m; (void)id; (void)now;
    RaiseException(OWN2, 0, 0, NULL);
}

static LRESULT CALLBACK window_proc(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    if (m == WM_USER) RaiseException(OWN, 0, 0, NULL);
    return DefWindowProcA(w, m, wp, lp);
}

static void act(void)
{
    if (!strcmp(what, "raise")) RaiseException(OWN, 0, 0, NULL);
    else if (!strcmp(what, "noncontinuable")) RaiseException(OWN, EXCEPTION_NONCONTINUABLE, 0, NULL);
    else if (!strcmp(what, "access")) *nowhere = 1;
    else if (!strcmp(what, "divide")) zero = 1 / zero;
    else if (!strcmp(what, "break")) DebugBreak();
    else if (!strcmp(what, "int3")) __debugbreak();
    else if (!strcmp(what, "illegal")) __ud2();
    else if (!strncmp(what, "overflow", 8)) deep = overflow(0);
    else if (!strcmp(what, "no_timer")) note("called");
    else if (!strcmp(what, "cxx")) throws();
    else if (!strcmp(what, "cxx_caught")) throws_caught();
    else if (!strcmp(what, "cxx_noexcept")) throws_noexcept();
    else if (!strcmp(what, "handled")) {
        __try { RaiseException(OWN, 0, 0, NULL); } __except (inside(GetExceptionInformation(), EXCEPTION_EXECUTE_HANDLER)) { note("x"); }
    } else if (!strcmp(what, "continued")) {
        __try { RaiseException(OWN, 0, 0, NULL); } __except (inside(GetExceptionInformation(), EXCEPTION_CONTINUE_EXECUTION)) { note("x"); }
    } else if (!strcmp(what, "in_except")) {
        __try { RaiseException(OWN, 0, 0, NULL); } __except (inside(GetExceptionInformation(), EXCEPTION_EXECUTE_HANDLER)) { note("x"); RaiseException(OWN2, 0, 0, NULL); }
    } else if (!strcmp(what, "in_filter")) {
        __try { RaiseException(OWN, 0, 0, NULL); } __except (raising_filter()) { note("x"); }
    } else if (!strcmp(what, "in_finally")) {
        __try { RaiseException(OWN, 0, 0, NULL); } __finally { note("f"); RaiseException(OWN2, 0, 0, NULL); }
    } else if (!strcmp(what, "inner_timer")) {
        LRESULT ret = send_timer(inner_proc, 6);
        note(ret == 0 ? "inner=0" : "inner=other");
        RaiseException(OWN, 0, 0, NULL);
    } else if (!strcmp(what, "sent")) SendMessageA(window, WM_USER, 0, 0);
    else if (!strcmp(what, "longjmp")) longjmp(jump, 1);
}

static void CALLBACK timer_proc(HWND w, UINT m, UINT_PTR id, DWORD now)
{
    (void)w; (void)m; (void)id; (void)now;
    __try { act(); } __finally { note("f"); }
}

static ULONG_PTR chain(void)
{
#ifdef _M_IX86
    return __readfsdword(0);
#else
    return 0;
#endif
}

static void once(int bare)
{
    LRESULT ret = -1;
    DWORD caught = 0;
    ULONG_PTR before, after;
    trail[0] = 0;
    SetLastError(0x1234);
    before = after = chain();
    if (bare) {
        ret = send_timer(timer_proc, 5);
        after = chain();
    } else {
        __try {
            before = chain();
            ret = send_timer(timer_proc, 5);
            after = chain();
        } __except (outside(GetExceptionInformation())) {
            caught = GetExceptionCode();
        }
    }
    printf("%s: ret %ld caught %08lx chain %s err %lu trail%s\n", what, (long)ret, (unsigned long)caught, before == after || caught ? "same" : "other", (unsigned long)GetLastError(), trail);
    fflush(stdout);
}

/* A window's message dispatched, its procedure raising. */
static void window_message(void)
{
    MSG msg;
    LRESULT ret = -1;
    DWORD caught = 0;
    memset(&msg, 0, sizeof msg);
    msg.hwnd = window; msg.message = WM_USER;
    trail[0] = 0;
    __try { ret = DispatchMessageA(&msg); } __except (outside(GetExceptionInformation())) { caught = GetExceptionCode(); }
    printf("%s: ret %ld caught %08lx trail%s\n", what, (long)ret, (unsigned long)caught, trail);
    fflush(stdout);
}

/* The thread's own timer, got from its queue. */
static void queued(void)
{
    MSG msg;
    int n = 0;
    LRESULT ret;
    what = "raise";
    SetTimer(NULL, 0, 10, timer_proc);
    while (n < 2 && GetMessageA(&msg, NULL, 0, 0) > 0) {
        if (msg.message != WM_TIMER) { DispatchMessageA(&msg); continue; }
        trail[0] = 0;
        ret = DispatchMessageA(&msg);
        printf("queued %d: ret %ld trail%s\n", ++n, (long)ret, trail);
        fflush(stdout);
    }
}

static void get(const char *from, HANDLE h, DWORD size)
{
    BYTE out[16];
    DWORD needed = 0x5a5a5a5a;
    BOOL ret;
    memset(out, 0x5a, sizeof out);
    SetLastError(0x1234);
    ret = GetUserObjectInformationW(h, UOI_SUPPRESSION, out, size, &needed);
    printf("uoi get %s size %lu: ret %d err %lu needed %lx out %02x%02x%02x%02x%02x\n", from, (unsigned long)size, ret, (unsigned long)GetLastError(), (unsigned long)needed, out[0], out[1], out[2], out[3], out[4]);
}

static void set(const char *to, HANDLE h, DWORD value, DWORD size, int wide)
{
    ULONGLONG in = value;
    BOOL ret;
    SetLastError(0x1234);
    ret = wide ? SetUserObjectInformationW(h, UOI_SUPPRESSION, &in, size) : SetUserObjectInformationA(h, UOI_SUPPRESSION, &in, size);
    printf("uoi set%s %s value %lx size %lu: ret %d err %lu\n", wide ? "W" : "A", to, (unsigned long)value, (unsigned long)size, ret, (unsigned long)GetLastError());
    what = "raise";
    once(0);
}

static void uoi(void)
{
    HANDLE me = GetCurrentProcess(), real = OpenProcess(PROCESS_ALL_ACCESS, FALSE, GetCurrentProcessId());
    HANDLE little = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
    HANDLE station = GetProcessWindowStation(), desktop = GetThreadDesktop(GetCurrentThreadId());
    HANDLE event = CreateEventA(NULL, TRUE, FALSE, NULL);
    get("process", me, 4);
    get("process", me, 0);
    get("process", me, 1);
    get("process", me, 8);
    get("station", station, 4);
    get("desktop", desktop, 4);
    set("process", me, 0, 0, 1);
    set("process", me, 0, 1, 1);
    set("process", me, 0, 8, 1);
    set("station", station, 0, 4, 1);
    set("desktop", desktop, 0, 4, 1);
    set("event", event, 0, 4, 1);
    set("no handle", NULL, 0, 4, 1);
    set("thread", GetCurrentThread(), 0, 4, 1);
    set("process", me, 0, 4, 1);
    get("process", me, 4);
    set("process", me, 1, 4, 1);
    get("process", me, 4);
    set("process", me, 0, 4, 0);
    set("process", me, 2, 4, 1);
    set("real handle", real, 0, 4, 1);
    set("real handle", real, 1, 4, 1);
    set("query handle", little, 0, 4, 1);
    SetLastError(0x1234);
    printf("uoi set no buffer: ret %d", SetUserObjectInformationW(me, UOI_SUPPRESSION, NULL, 4));
    printf(" err %lu\n", (unsigned long)GetLastError());
}

static DWORD WINAPI watchdog(void *p)
{
    (void)p;
    Sleep(60000);
    printf("%s: watchdog, trail%s\n", what, trail);
    fflush(stdout);
    ExitProcess(3);
}

int main(int argc, char **argv)
{
    int i, bare = 0, off = 0;
    BOOL no = FALSE;
    WNDCLASSA wc;
    what = argc > 1 ? argv[1] : "";
    for (i = 2; i < argc; i++) {
        if (!strcmp(argv[i], "bare")) bare = 1;
        if (!strcmp(argv[i], "off")) off = 1;
    }
    SetErrorMode(SEM_NOGPFAULTERRORBOX | SEM_FAILCRITICALERRORS);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = window_proc; wc.lpszClassName = "timer2625";
    RegisterClassA(&wc);
    window = CreateWindowExA(0, "timer2625", "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    AddVectoredExceptionHandler(1, vectored);
    AddVectoredContinueHandler(1, continued);
    SetUnhandledExceptionFilter(top);
    if (off) printf("suppression off: ret %d\n", SetUserObjectInformationW(GetCurrentProcess(), UOI_SUPPRESSION, &no, sizeof no));
    fflush(stdout);
    if (!strcmp(what, "uoi")) uoi();
    else if (!strcmp(what, "queued")) queued();
    else if (!strcmp(what, "window")) window_message();
    else if (!strcmp(what, "ordinary")) {
        /* A timer's exception taken, then one in ordinary code. */
        what = "raise";
        once(1);
        what = "ordinary";
        trail[0] = 0;
        RaiseException(OWN2, 0, 0, NULL);
    } else if (setjmp(jump)) {
        printf("%s: jumped out, chain, trail%s\n", what, trail);
        what = "raise";
        once(0);
    } else {
        once(bare);
        /* Again: the thread goes on as before. */
        if (strcmp(what, "overflow")) { once(bare); }
        else { what = "raise"; once(bare); }
    }
    fflush(stdout);
    return 0;
}
