/* Messages sent between threads (#846, #847).
 *
 *     cl /nologo /W3 sendmsg.c user32.lib         (x64 and x86)
 *     sendmsg.exe > sendmsg.txt 2> ms.txt
 *
 * stdout: the lines kept (crates/otw-win32-core/src/win32/testdata/
 * sendmsg-windows.txt, compared in user/sendmsg_tests.rs); stderr: the
 * milliseconds. It starts itself once more (`sendmsg.exe child HWND`) for
 * the messages from another process.
 *
 *     sendmsg.exe process > sendmsg-process.txt 2> ms.txt
 *
 * (#857) only the cases of another process's window, more of them (kept as
 * testdata/sendmsg-process-windows.txt): SendMessageTimeout's flags to a
 * receiver in another process that does not look, is not responding, has
 * begun the message, sends back, and whose thread or whole process ends
 * (`sendmsg.exe victim`: a process of its own with the window, started
 * for each such case); wParam, lParam and results wider than 32 bits.
 *
 *     sendmsg.exe broadcast > sendmsg-broadcast.txt 2> ms.txt
 *
 * (#871) a registered message of its own to HWND_BROADCAST with each way
 * of sending (kept as testdata/sendmsg-broadcast-windows.txt): which
 * top-level windows get it, on which thread, how often, and what each
 * call returns and waits for when a thread of the sender's process or of
 * another one (`sendmsg.exe bpeer`) does not look or is not responding.
 * On a desktop of the program's own (CreateDesktop), so that no other
 * program's window gets the message; `sendmsg.exe broadcast shared` is
 * the same on the desktop the program was started on (not kept: every
 * call there leaves the last error of some other program's window).
 *
 * The main thread ("the sender") has a window and sends to the window of
 * a second thread ("the receiver"), which is idle, does not look for
 * messages for a while (in its loop, or inside a window procedure), is
 * "not responding" (5 s without looking), leaves, or destroys its window:
 *
 * - SendMessageTimeout's return value, GetLastError, *lpdwResult and when
 *   it came back, for each SMTO flag;
 * - what becomes of a message whose sender gave up;
 * - InSendMessage, InSendMessageEx and ReplyMessage inside the procedure
 *   for each way a message arrives (SendMessage, SendMessageTimeout,
 *   SendNotifyMessage, SendMessageCallback, PostMessage; same thread,
 *   another thread, another process), before and after ReplyMessage,
 *   and in messages nested in a sent one.
 *
 * Times are printed as what they were close to ("at once", "at the
 * timeout", "when the receiver was free", "after about 5 s"), the
 * milliseconds themselves on stderr.
 */
#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define M_PROBE (WM_APP + 10)  /* print InSendMessage(Ex) */
#define M_REPLY (WM_APP + 11)  /* ReplyMessage twice; wParam 1: wait to see the sender released */
#define M_SLOW (WM_APP + 12)   /* a procedure that takes wParam ms */
#define M_NEST (WM_APP + 13)   /* a sent and a posted message inside this one */
#define M_BACK (WM_APP + 14)   /* send to the sender's window from inside */
#define M_EXITTHREAD (WM_APP + 15)
#define M_DESTROY (WM_APP + 16)
#define M_BUSY (WM_APP + 17)   /* posted: a procedure busy for wParam ms */
#define M_WIDE (WM_APP + 18)   /* print wParam and lParam whole */
#define M_EXITPROCESS (WM_APP + 19)
#define TM_BUSY (WM_APP + 20)  /* thread message: no looking for messages for wParam ms */
#define TM_LEAVE (WM_APP + 21) /* after wParam ms: lParam 0 return, 1 destroy the window, wait, return, 2 ExitProcess */
#define TM_QUIT (WM_APP + 22)
#define TM_ASK (WM_APP + 23)   /* after lParam ms: SendMessageTimeout to the windows wParam names */

#ifdef _WIN64
#define HIGH ((LRESULT)1 << 32)
#else
#define HIGH 0
#endif

static CRITICAL_SECTION lock;
static UINT bmsg; /* the broadcasts' registered message (#871) */
static HWND ws; /* the sender's window */
static HWND quiet; /* another process's receiver: its lines come before the sender's own */
static HANDLE started, handled, after_reply;
static const wchar_t *title = L"receiver";

/* One line, written whole (two processes write to one stdout). */
static void out(const char *format, ...)
{
    char line[400];
    DWORD written;
    int length;
    va_list list;
    va_start(list, format);
    length = vsnprintf(line, sizeof line - 2, format, list);
    va_end(list);
    if (length < 0 || length > (int)sizeof line - 2)
        length = (int)sizeof line - 2;
    line[length++] = '\n';
    EnterCriticalSection(&lock);
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), line, (DWORD)length, &written, 0);
    LeaveCriticalSection(&lock);
}

static const char *state(void)
{
    static char text[4][64];
    static LONG next;
    char *at = text[InterlockedIncrement(&next) & 3];
    sprintf(at, "InSendMessage=%d InSendMessageEx=%#lx", (int)InSendMessage(), (unsigned long)InSendMessageEx(NULL));
    return at;
}

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam)
{
    const char *who = hwnd == ws ? "sender's window" : "receiver";
    switch (message) {
    case M_PROBE:
        out("  %s: M_PROBE %s", who, state());
        SetEvent(handled);
        return 0x1111 | HIGH;
    case M_REPLY: {
        BOOL first, second;
        out("  %s: M_REPLY %s", who, state());
        first = ReplyMessage(0x2222 | HIGH);
        out("  %s: ReplyMessage=%d, then %s", who, (int)first, state());
        second = ReplyMessage(0x3333 | HIGH);
        out("  %s: second ReplyMessage=%d, then %s", who, (int)second, state());
        if (wparam == 1)
            out("  %s: the sender came back before the procedure returned: %s", who,
                WaitForSingleObject(after_reply, 3000) == WAIT_OBJECT_0 ? "yes" : "no");
        SetEvent(handled);
        return 0x4444 | HIGH;
    }
    case M_SLOW: {
        BOOL replied;
        SetEvent(started);
        Sleep((DWORD)wparam);
        out("  %s: M_SLOW's end %s", who, state());
        replied = ReplyMessage(0x5555);
        out("  %s: ReplyMessage=%d, then %s", who, (int)replied, state());
        SetEvent(handled);
        return 0x6666;
    }
    case M_NEST: {
        MSG msg;
        out("  %s: M_NEST %s", who, state());
        out("  %s: sends itself M_PROBE", who);
        SendMessageW(hwnd, M_PROBE, 0, 0);
        out("  %s: posts itself M_PROBE and dispatches it", who);
        PostMessageW(hwnd, M_PROBE, 0, 0);
        while (PeekMessageW(&msg, hwnd, M_PROBE, M_PROBE, PM_REMOVE))
            DispatchMessageW(&msg);
        out("  %s: M_NEST's end %s", who, state());
        return 0x7777;
    }
    case M_BACK: {
        DWORD_PTR result = 0xBAD;
        LRESULT sent;
        DWORD error;
        SetLastError(0xDEAD);
        /* (wParam: the window of another process to send back to.) */
        sent = SendMessageTimeoutW(wparam ? (HWND)wparam : ws, M_PROBE, 0, 0, SMTO_NORMAL, 500, &result);
        error = GetLastError();
        out("  %s: sending back returned %d, error %lu, result %#Ix", who, (int)sent, (unsigned long)error, result);
        return 0x7777;
    }
    case M_EXITTHREAD:
        out("  %s: M_EXITTHREAD %s, leaves", who, state());
        ExitThread(3);
    case M_DESTROY:
        out("  %s: M_DESTROY %s, destroys its window", who, state());
        DestroyWindow(hwnd);
        return 0x8888;
    case M_BUSY:
        SetEvent(started);
        Sleep((DWORD)wparam);
        return 0;
    case M_WIDE:
        out("  %s: M_WIDE wParam %#Ix lParam %#Ix %s", who, (DWORD_PTR)wparam, (DWORD_PTR)lparam, state());
        return 0x1111 | HIGH;
    case M_EXITPROCESS:
        out("  %s: M_EXITPROCESS %s, its process ends", who, state());
        ExitProcess(5);
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

struct receiver {
    HANDLE thread, ready;
    DWORD id;
    HWND hwnd;
};

/* More style for the receiver's window (#880: WS_VISIBLE, shown at once
 * by a thread that is not the process's first). */
static DWORD receiver_style;

static DWORD WINAPI receiver_thread(void *param)
{
    struct receiver *r = param;
    MSG msg;
    r->hwnd = CreateWindowExW(0, L"otw-sendmsg", title, WS_OVERLAPPEDWINDOW | receiver_style, 0, 0, 100, 100, 0, 0, GetModuleHandleW(0), 0);
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    if (receiver_style)
        out("  receiving process: the receiver's window visible=%d foreground=%d active=%d", (int)IsWindowVisible(r->hwnd), (int)(GetForegroundWindow() == r->hwnd), (int)(GetActiveWindow() == r->hwnd));
    SetEvent(r->ready);
    while (GetMessageW(&msg, 0, 0, 0) > 0) {
        if (!msg.hwnd && msg.message == TM_BUSY) {
            SetEvent(started);
            Sleep((DWORD)msg.wParam);
            continue;
        }
        if (!msg.hwnd && msg.message == TM_LEAVE) {
            SetEvent(started);
            Sleep((DWORD)msg.wParam);
            if (msg.lParam == 2) {
                out("  receiver: its process ends without looking for messages");
                ExitProcess(5);
            }
            if (msg.lParam == 1) {
                DestroyWindow(r->hwnd);
                out("  receiver: destroyed its window without looking for messages");
                Sleep(700);
            }
            out("  receiver: leaves without looking for messages");
            return 0;
        }
        if (!msg.hwnd && msg.message == TM_QUIT)
            break;
        DispatchMessageW(&msg);
    }
    return 0;
}

static void start(struct receiver *r)
{
    r->ready = CreateEventW(0, FALSE, FALSE, 0);
    r->thread = CreateThread(0, 0, receiver_thread, r, 0, &r->id);
    WaitForSingleObject(r->ready, INFINITE);
}

static void stop(struct receiver *r)
{
    PostThreadMessageW(r->id, TM_QUIT, 0, 0);
    WaitForSingleObject(r->thread, 5000);
    CloseHandle(r->thread);
    CloseHandle(r->ready);
}

/* The receiver stops looking for messages for `ms`. */
static void busy(struct receiver *r, DWORD ms)
{
    ResetEvent(started);
    PostThreadMessageW(r->id, TM_BUSY, ms, 0);
    WaitForSingleObject(started, INFINITE);
}

static void busy_in_procedure(struct receiver *r, DWORD ms)
{
    ResetEvent(started);
    PostMessageW(r->hwnd, M_BUSY, ms, 0);
    WaitForSingleObject(started, INFINITE);
}

/* The sender's own messages and callbacks. */
static void pump(void)
{
    MSG msg;
    while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE))
        DispatchMessageW(&msg);
}

/* Until the receiver has taken everything sent so far. */
static void settle(struct receiver *r)
{
    SendMessageW(r->hwnd, WM_NULL, 0, 0);
    pump();
}

static const char *when(DWORD elapsed, DWORD timeout, DWORD free_after)
{
    static char text[40];
    fprintf(stderr, "    %lu ms (timeout %lu, receiver free after %lu)\n", (unsigned long)elapsed, (unsigned long)timeout, (unsigned long)free_after);
    fflush(stderr);
    if (elapsed < 150)
        return "at once";
    if (timeout && elapsed + 20 >= timeout && elapsed < timeout + 300)
        return "at the timeout";
    if (free_after && elapsed + 150 >= free_after && elapsed < free_after + 500)
        return "when the receiver was free";
    if (elapsed >= 4500 && elapsed < 6500)
        return "after about 5 s";
    sprintf(text, "after about %lu00 ms", (unsigned long)(elapsed + 50) / 100);
    return text;
}

static const char *flag_names(UINT flags)
{
    static char text[120];
    text[0] = 0;
    if (!flags)
        return "SMTO_NORMAL";
    if (flags & SMTO_BLOCK)
        strcat(text, "|SMTO_BLOCK");
    if (flags & SMTO_ABORTIFHUNG)
        strcat(text, "|SMTO_ABORTIFHUNG");
    if (flags & SMTO_NOTIMEOUTIFNOTHUNG)
        strcat(text, "|SMTO_NOTIMEOUTIFNOTHUNG");
    if (flags & SMTO_ERRORONEXIT)
        strcat(text, "|SMTO_ERRORONEXIT");
    return text + 1;
}

static void timed(const char *name, HWND hwnd, UINT message, WPARAM wparam, UINT flags, UINT timeout, DWORD free_after)
{
    DWORD_PTR result = 0xBAD;
    DWORD error, begun;
    LRESULT sent;
    char text[40];
    out("%s: SendMessageTimeout %s %u ms", name, flag_names(flags), timeout);
    SetLastError(0xDEAD);
    begun = GetTickCount();
    sent = SendMessageTimeoutW(hwnd, message, wparam, 0, flags, timeout, &result);
    error = GetLastError();
    begun = GetTickCount() - begun;
    if (quiet)
        SendMessageW(quiet, WM_NULL, 0, 0);
    if (result == 0xBAD)
        strcpy(text, "untouched");
    else
        sprintf(text, "%#Ix", result);
    out("%s: returned %d, error %lu, result %s, %s", name, (int)sent, (unsigned long)error, text, when(begun, timeout, free_after));
}

static void plain(const char *name, HWND hwnd, UINT message, WPARAM wparam, DWORD free_after)
{
    DWORD error, begun;
    LRESULT result;
    out("%s: SendMessage", name);
    SetLastError(0xDEAD);
    begun = GetTickCount();
    result = SendMessageW(hwnd, message, wparam, 0);
    error = GetLastError();
    begun = GetTickCount() - begun;
    if (quiet)
        SendMessageW(quiet, WM_NULL, 0, 0);
    out("%s: returned %#Ix, error %lu, %s", name, (DWORD_PTR)result, (unsigned long)error, when(begun, 0, free_after));
}

static void CALLBACK callback(HWND hwnd, UINT message, ULONG_PTR data, LRESULT result)
{
    (void)hwnd;
    out("  callback: message %#x data %#Ix result %#Ix %s", message - WM_APP, data, (DWORD_PTR)result, state());
}

/* Each way of sending `message` to `hwnd` that does not wait. */
static void unwaited(const char *name, HWND hwnd, UINT message, struct receiver *r)
{
    BOOL sent;
    out("%s: SendNotifyMessage", name);
    ResetEvent(handled);
    sent = SendNotifyMessageW(hwnd, message, 0, 0);
    WaitForSingleObject(handled, 5000);
    out("%s: returned %d", name, (int)sent);
    settle(r);
    out("%s: SendMessageCallback", name);
    ResetEvent(handled);
    sent = SendMessageCallbackW(hwnd, message, 0, 0, callback, 0x1234 | HIGH);
    WaitForSingleObject(handled, 5000);
    out("%s: returned %d; the sender looks for messages", name, (int)sent);
    settle(r);
    Sleep(100);
    pump();
    out("%s: PostMessage", name);
    ResetEvent(handled);
    sent = PostMessageW(hwnd, message, 0, 0);
    WaitForSingleObject(handled, 5000);
    out("%s: returned %d", name, (int)sent);
    settle(r);
}

static int child(HWND hwnd)
{
    struct receiver none = {0};
    BOOL sent;
    MSG msg;
    none.hwnd = quiet = hwnd;
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    plain("another process, M_PROBE", hwnd, M_PROBE, 0, 0);
    timed("another process, M_PROBE", hwnd, M_PROBE, 0, SMTO_NORMAL, 2000, 0);
    /* (`handled` is the parent's event: wait by sending instead.) */
    out("another process, M_PROBE: SendNotifyMessage");
    sent = SendNotifyMessageW(hwnd, M_PROBE, 0, 0);
    settle(&none);
    out("another process, M_PROBE: returned %d", (int)sent);
    out("another process, M_PROBE: SendMessageCallback");
    sent = SendMessageCallbackW(hwnd, M_PROBE, 0, 0, callback, 0x1234 | HIGH);
    settle(&none);
    out("another process, M_PROBE: returned %d; the sender looks for messages", (int)sent);
    Sleep(200);
    pump();
    out("another process, M_PROBE: PostMessage");
    sent = PostMessageW(hwnd, M_PROBE, 0, 0);
    Sleep(200);
    settle(&none);
    out("another process, M_PROBE: returned %d", (int)sent);
    plain("another process, M_REPLY", hwnd, M_REPLY, 0, 0);
    out("another process, M_REPLY: SendNotifyMessage");
    sent = SendNotifyMessageW(hwnd, M_REPLY, 0, 0);
    settle(&none);
    out("another process, M_REPLY: returned %d", (int)sent);
    out("another process, M_REPLY: SendMessageCallback");
    sent = SendMessageCallbackW(hwnd, M_REPLY, 0, 0, callback, 0x1234 | HIGH);
    settle(&none);
    out("another process, M_REPLY: returned %d; the sender looks for messages", (int)sent);
    Sleep(200);
    pump();
    plain("another process, M_NEST", hwnd, M_NEST, 0, 0);
    return 0;
}

/* The receiver (thread `tid` of another process) stops looking for `ms`. */
static void busy_from_afar(DWORD tid, DWORD ms)
{
    PostThreadMessageW(tid, TM_BUSY, ms, 0);
    Sleep(150);
}

/* A process of its own with a receiver: its window and thread. */
static HANDLE spawn_victim(HWND *hwnd, DWORD *tid)
{
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    char path[MAX_PATH], command[MAX_PATH + 40];
    HANDLE up = CreateEventA(0, TRUE, FALSE, "otw-sendmsg-victim");
    ResetEvent(up);
    GetModuleFileNameA(0, path, MAX_PATH);
    sprintf(command, "\"%s\" victim", path);
    *hwnd = 0;
    *tid = 0;
    if (!CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
        out("victim: not started, error %lu", (unsigned long)GetLastError());
        CloseHandle(up);
        return 0;
    }
    WaitForSingleObject(up, 10000);
    CloseHandle(up);
    CloseHandle(pi.hThread);
    *hwnd = FindWindowW(L"otw-sendmsg", L"victim");
    *tid = GetWindowThreadProcessId(*hwnd, 0);
    return pi.hProcess;
}

static void end_victim(HANDLE process)
{
    if (!process)
        return;
    TerminateProcess(process, 0);
    WaitForSingleObject(process, 5000);
    CloseHandle(process);
}

static int victim(void)
{
    struct receiver r = {0};
    HANDLE up;
    title = L"victim";
    start(&r);
    up = OpenEventA(EVENT_MODIFY_STATE, FALSE, "otw-sendmsg-victim");
    SetEvent(up);
    /* (The process outlives its receiver's thread by a while.) */
    WaitForSingleObject(r.thread, 30000);
    Sleep(1500);
    return 0;
}

/* The receiver (thread `tid` of another process) has not looked for
 * messages for 6 s (of 12 s). */
static void not_responding(HWND hwnd, DWORD tid, UINT message, UINT limit)
{
    struct receiver none = {0};
    none.hwnd = hwnd;
    out("# from another process: the receiver has not looked for messages for 6 s (of 12 s)");
    busy_from_afar(tid, 12000);
    Sleep(6000);
    out("not responding: IsHungAppWindow=%d", (int)IsHungAppWindow(hwnd));
    /* (No waiting for the receiver after each call here.) */
    quiet = 0;
    timed("not responding", hwnd, message, 0, SMTO_ABORTIFHUNG, limit, 5850);
    timed("not responding", hwnd, message, 0, SMTO_NORMAL, 300, 4850);
    timed("not responding", hwnd, message, 0, SMTO_NOTIMEOUTIFNOTHUNG, 300, 4550);
    timed("not responding", hwnd, message, 0, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 300, 4250);
    timed("not responding", hwnd, message, 0, SMTO_ABORTIFHUNG, limit, 3950);
    out("not responding: IsHungAppWindow=%d", (int)IsHungAppWindow(hwnd));
    timed("not responding", hwnd, message, 0, SMTO_ABORTIFHUNG, 0, 2950);
    quiet = hwnd;
    settle(&none);
    out("not responding: the receiver looks again");
}

/* #857: to the window `hwnd` (thread `tid`) of the process that started
 * this one, and to victims' windows. `variant` (#871, to find what the
 * "not responding" lines depend on; 0 is the run that is kept): 1 that
 * section alone, 2 with a registered message, 4 with 300 ms, 32 after
 * the "slow procedure" section, 64 after the "not looking" one; 16 this
 * process has a window and has looked for messages; and in the
 * receiving process (main): 8 it has shown its first thread's window,
 * 128 its first thread has waited in GetMessage, 256 the receiver's
 * window is shown, 512 its first thread has made a window that is shown
 * at once and waited in GetMessage for any message; and to tell those
 * three apart (#880): 1024 its first thread has waited in GetMessage
 * for any message, 2048 it has made a window that is shown at once,
 * 4096 and brought it to the front, 8192 a window shown without being
 * activated; here: 16384 what WaitForInputIdle says of the receiving
 * process, 32768 30 s pass first, bits 16 to 23 so many seconds pass
 * first (0x1000000: the receiver takes a message every half second
 * meanwhile); in the receiving process again: 0x2000000 the receiver's
 * window (not its first thread's) is shown at once, 0x4000000 its first
 * thread's window is activated and brought to the front, hidden,
 * 0x8000000 activated alone (SetActiveWindow). */
static int child2(HWND hwnd, DWORD tid, int variant)
{
    static const UINT flags[] = {SMTO_NORMAL, SMTO_BLOCK, SMTO_ABORTIFHUNG, SMTO_NOTIMEOUTIFNOTHUNG, SMTO_ERRORONEXIT};
    struct receiver none = {0};
    DWORD_PTR result;
    LRESULT answer;
    BOOL sent;
    MSG msg;
    int i, kind;
    none.hwnd = quiet = hwnd;
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    ws = CreateWindowExW(0, L"otw-sendmsg", L"sender", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, 0, 0, GetModuleHandleW(0), 0);

    out("pointer size %d", (int)sizeof(void *));
    if (variant) {
        out("variant %d", variant);
        if (variant & 16) {
            MSG msg;
            HWND own = CreateWindowExW(0, L"otw-sendmsg", L"asker", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 100, 100, 0, 0, GetModuleHandleW(0), 0);
            SetTimer(own, 1, 50, 0);
            GetMessageW(&msg, 0, WM_TIMER, WM_TIMER);
            KillTimer(own, 1);
            pump();
        }
        if (variant & 64) {
            busy_from_afar(tid, 1500);
            timed("not looking", hwnd, M_PROBE, 0, SMTO_NORMAL, 300, 1350);
            settle(&none);
        }
        if (variant & 32) {
            timed("slow procedure", hwnd, M_SLOW, 1500, SMTO_NORMAL, 300, 1500);
            settle(&none);
            timed("slow procedure", hwnd, M_SLOW, 1500, SMTO_NOTIMEOUTIFNOTHUNG, 300, 1500);
            settle(&none);
        }
        if (variant & 32768) {
            /* Whether the start ends by itself: nothing but time. */
            Sleep(30000);
            out("30 s later");
        }
        if (variant >> 16 & 0xFF) {
            /* The same after so many seconds (0x1000000: with a message
             * to the receiver every half second meanwhile). */
            int seconds = variant >> 16 & 0xFF, half;
            for (half = 0; half < seconds * 2; half++) {
                Sleep(500);
                if (variant & 0x1000000)
                    SendMessageW(hwnd, WM_NULL, 0, 0);
            }
            out("%d s later%s", seconds, variant & 0x1000000 ? ", a message taken every half second" : "");
        }
        if (variant & 16384) {
            /* What WaitForInputIdle says of the receiving process. */
            DWORD pid = 0, waited;
            HANDLE process;
            GetWindowThreadProcessId(hwnd, &pid);
            process = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_INFORMATION, FALSE, pid);
            SetLastError(0);
            waited = WaitForInputIdle(process, 0);
            out("WaitForInputIdle(the receiving process, 0)=%#lx error %lu", (unsigned long)waited, (unsigned long)GetLastError());
            {
                /* (To stderr, with the times: how long ago the receiving
                 * process began; the first call below is 6150 ms on.) */
                FILETIME made, ended, kernel, user, now;
                if (GetProcessTimes(process, &made, &ended, &kernel, &user)) {
                    ULONGLONG a = ((ULONGLONG)made.dwHighDateTime << 32) | made.dwLowDateTime, b;
                    GetSystemTimeAsFileTime(&now);
                    b = ((ULONGLONG)now.dwHighDateTime << 32) | now.dwLowDateTime;
                    fprintf(stderr, "    the receiving process began %lu ms ago\n", (unsigned long)((b - a) / 10000));
                    fflush(stderr);
                }
            }
            CloseHandle(process);
        }
        not_responding(hwnd, tid, variant & 2 ? bmsg : M_PROBE, variant & 4 ? 300 : 1000);
        out("done");
        return 0;
    }
    out("# from another process: the receiver does not look for messages for 1500 ms");
    for (i = 0; i < 5; i++) {
        busy_from_afar(tid, 1500);
        timed("not looking", hwnd, M_PROBE, 0, flags[i], 300, 1350);
        settle(&none);
        out("not looking: the receiver looks again");
    }
    busy_from_afar(tid, 1500);
    timed("not looking", hwnd, M_PROBE, 0, SMTO_NORMAL, 0, 1350);
    settle(&none);
    out("not looking: the receiver looks again");

    out("# from another process: the receiver takes the message and its procedure takes 1500 ms");
    timed("slow procedure", hwnd, M_SLOW, 1500, SMTO_NORMAL, 300, 1500);
    settle(&none);
    timed("slow procedure", hwnd, M_SLOW, 1500, SMTO_NOTIMEOUTIFNOTHUNG, 300, 1500);
    settle(&none);

    not_responding(hwnd, tid, M_PROBE, 1000);

    out("# from another process: the receiver sends back to the sender's window while the sender waits");
    plain("sending back", hwnd, M_BACK, (WPARAM)ws, 0);
    timed("sending back", hwnd, M_BACK, (WPARAM)ws, SMTO_NORMAL, 3000, 0);
    timed("sending back", hwnd, M_BACK, (WPARAM)ws, SMTO_BLOCK, 3000, 0);
    out("sending back: the sender looks for messages");
    pump();
    settle(&none);

    out("# from another process: values wider than 32 bits");
    out("wide: SendMessage");
    answer = SendMessageW(hwnd, M_WIDE, (WPARAM)(0x5 | HIGH), (LPARAM)(0x6 | HIGH));
    out("wide: returned %#Ix", (DWORD_PTR)answer);
    out("wide: SendMessageTimeout");
    result = 0xBAD;
    answer = SendMessageTimeoutW(hwnd, M_WIDE, (WPARAM)(0x5 | HIGH), (LPARAM)(0x6 | HIGH), SMTO_NORMAL, 2000, &result);
    out("wide: returned %d, result %#Ix", (int)answer, result);
    out("wide: SendNotifyMessage");
    sent = SendNotifyMessageW(hwnd, M_WIDE, (WPARAM)(0x5 | HIGH), (LPARAM)(0x6 | HIGH));
    settle(&none);
    out("wide: returned %d", (int)sent);
    out("wide: SendMessageCallback");
    sent = SendMessageCallbackW(hwnd, M_WIDE, (WPARAM)(0x5 | HIGH), (LPARAM)(0x6 | HIGH), callback, 0x1234 | HIGH);
    settle(&none);
    out("wide: returned %d; the sender looks for messages", (int)sent);
    Sleep(200);
    pump();
    out("wide: PostMessage");
    sent = PostMessageW(hwnd, M_WIDE, (WPARAM)(0x5 | HIGH), (LPARAM)(0x6 | HIGH));
    Sleep(200);
    settle(&none);
    out("wide: returned %d", (int)sent);

    quiet = 0;
    out("# from another process: the receiver's thread or process ends inside the procedure");
    for (kind = 0; kind < 2; kind++) {
        const char *name = kind ? "process ends inside" : "thread leaves inside";
        UINT message = kind ? M_EXITPROCESS : M_EXITTHREAD;
        for (i = 0; i < 3; i++) {
            HWND window;
            DWORD thread;
            HANDLE process = spawn_victim(&window, &thread);
            if (i == 0)
                plain(name, window, message, 0, 0);
            else
                timed(name, window, message, 0, i == 1 ? SMTO_NORMAL : SMTO_ERRORONEXIT, 3000, 0);
            out("%s: IsWindow=%d", name, (int)IsWindow(window));
            end_victim(process);
        }
    }
    out("# from another process: the receiver's thread or process ends 800 ms later without looking for messages");
    for (kind = 0; kind < 2; kind++) {
        const char *name = kind ? "process ends" : "thread leaves";
        for (i = 0; i < 3; i++) {
            HWND window;
            DWORD thread;
            HANDLE process = spawn_victim(&window, &thread);
            PostThreadMessageW(thread, TM_LEAVE, 800, kind ? 2 : 0);
            Sleep(150);
            if (i == 0)
                plain(name, window, M_PROBE, 0, 650);
            else
                timed(name, window, M_PROBE, 0, i == 1 ? SMTO_NORMAL : SMTO_ERRORONEXIT, 3000, 650);
            out("%s: IsWindow=%d", name, (int)IsWindow(window));
            end_victim(process);
        }
    }
    out("# from another process: a window that is no more");
    {
        HWND window;
        DWORD thread;
        HANDLE process = spawn_victim(&window, &thread);
        end_victim(process);
        plain("gone", window, M_PROBE, 0, 0);
        timed("gone", window, M_PROBE, 0, SMTO_NORMAL, 1000, 0);
        SetLastError(0xDEAD);
        sent = SendNotifyMessageW(window, M_PROBE, 0, 0);
        out("gone: SendNotifyMessage returned %d, error %lu", (int)sent, (unsigned long)GetLastError());
        SetLastError(0xDEAD);
        sent = SendMessageCallbackW(window, M_PROBE, 0, 0, callback, 0);
        out("gone: SendMessageCallback returned %d, error %lu", (int)sent, (unsigned long)GetLastError());
        SetLastError(0xDEAD);
        sent = PostMessageW(window, M_PROBE, 0, 0);
        out("gone: PostMessage returned %d, error %lu", (int)sent, (unsigned long)GetLastError());
    }
    out("done");
    return 0;
}

/* ---- #871: broadcasts (`sendmsg.exe broadcast`) ----
 *
 * A message of its own (RegisterWindowMessage: no other program knows it)
 * to HWND_BROADCAST with each way of sending. The windows that count how
 * often they got it, on which thread and how InSendMessageEx described
 * it, on a board both processes share:
 *
 *   S   the sender's own (its thread makes the calls)
 *   of another thread of the sender's process:
 *   RV  visible          RI  never shown       RD  disabled
 *   RP  RV's popup       RQ  RV's popup, never shown
 *   RU  a popup nobody owns                    RT  a tool window
 *   RC  RV's child       RM  message-only
 *   of another process (`sendmsg.exe bpeer`):
 *   QV  visible  QI  never shown  QP  QV's popup  QC  QV's child
 *   QM  message-only
 *   of that process's second thread:
 *   QW  visible  QX  never shown
 */
#define BSLOTS 17
enum { BS, BRV, BRI, BRD, BRP, BRQ, BRU, BRT, BRC, BRM, BQV, BQI, BQP, BQC, BQM, BQW, BQX };
static const char *const bnames[BSLOTS] = {"S", "RV", "RI", "RD", "RP", "RQ", "RU", "RT", "RC", "RM", "QV", "QI", "QP", "QC", "QM", "QW", "QX"};
/* Who asks about whose thread (the last part of the broadcast mode). */
static const char *const asks[] = {
    "the sender asks about another thread of its own process",
    "the sender asks about the other process's first thread",
    "the sender asks about the other process's second thread",
    "the other process asks about the sender's process's second thread",
    "the other process asks about the sender's process's first thread",
};
static HANDLE asked;

struct seen {
    LONG count, elsewhere, inside, how, order;
};
struct board {
    LONG next;
    LONG64 hwnd[BSLOTS];
    struct seen seen[BSLOTS];
};
static struct board *board;
/* The desktop of the program's own that the broadcasts stay on. */
static HDESK bdesk;
#define BDESK "otw-sendmsg-871"
static struct {
    int count;
    DWORD_PTR result, data;
    BOOL inside;
    DWORD how;
} called[BSLOTS];
static DWORD free_at;

static LRESULT CALLBACK bproc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam)
{
    if (message == bmsg && board) {
        int slot = (int)GetWindowLongPtrW(hwnd, GWLP_USERDATA) - 1;
        if (slot >= 0 && slot < BSLOTS) {
            struct seen *seen = &board->seen[slot];
            seen->inside = (LONG)InSendMessage();
            seen->how = (LONG)InSendMessageEx(NULL);
            seen->order = InterlockedIncrement(&board->next);
            if (GetCurrentThreadId() != GetWindowThreadProcessId(hwnd, NULL))
                InterlockedIncrement(&seen->elsewhere);
            InterlockedIncrement(&seen->count);
            return 0x100 + slot;
        }
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

static HWND bmake(int slot, DWORD ex, DWORD style, HWND parent)
{
    HWND hwnd = CreateWindowExW(ex, L"otw-sendmsg-b", L"b", style, 40, 40, 160, 120, parent, 0, GetModuleHandleW(0), 0);
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, slot + 1);
    board->hwnd[slot] = (LONG64)(ULONG_PTR)hwnd;
    return hwnd;
}

static void bopen(void)
{
    HANDLE mapping = CreateFileMappingA(INVALID_HANDLE_VALUE, 0, PAGE_READWRITE, 0, sizeof(struct board), "otw-sendmsg-board");
    board = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(struct board));
}

static HWND bwindow(int slot)
{
    return (HWND)(ULONG_PTR)board->hwnd[slot];
}

/* Whether Windows calls the window's thread not responding, and what
 * SendMessageTimeout to that window alone does about it. */
static void ask(int which, int slot, UINT flags)
{
    char text[160];
    if (flags == SMTO_ABORTIFHUNG)
        out("%s: IsHungAppWindow(%s)=%d", asks[which], bnames[slot], (int)IsHungAppWindow(bwindow(slot)));
    sprintf(text, "%s, to %s alone", asks[which], bnames[slot]);
    timed(text, bwindow(slot), bmsg, 0, flags, 300, 0);
}

static void ask_all(int which, int first, int second)
{
    ask(which, first, SMTO_ABORTIFHUNG);
    if (second != first)
        ask(which, second, SMTO_ABORTIFHUNG);
    ask(which, first, SMTO_NOTIMEOUTIFNOTHUNG);
}

/* Messages until TM_QUIT; TM_BUSY: no looking for wParam ms. */
static void bloop(void)
{
    MSG msg;
    while (GetMessageW(&msg, 0, 0, 0) > 0) {
        if (!msg.hwnd && msg.message == TM_BUSY) {
            SetEvent(started);
            Sleep((DWORD)msg.wParam);
            continue;
        }
        if (!msg.hwnd && msg.message == TM_ASK) {
            Sleep((DWORD)msg.lParam);
            ask_all((int)(msg.wParam >> 16), (int)(msg.wParam & 0xFF), (int)((msg.wParam >> 8) & 0xFF));
            SetEvent(asked);
            continue;
        }
        if (!msg.hwnd && msg.message == TM_QUIT)
            break;
        DispatchMessageW(&msg);
    }
}

static DWORD WINAPI breceiver_thread(void *param)
{
    struct receiver *r = param;
    MSG msg;
    HWND rv;
    if (bdesk && !SetThreadDesktop(bdesk))
        out("the receiver's thread: not on the program's desktop, error %lu", (unsigned long)GetLastError());
    rv = bmake(BRV, 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
    bmake(BRI, 0, WS_OVERLAPPEDWINDOW, 0);
    bmake(BRD, 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_DISABLED, 0);
    bmake(BRP, 0, WS_POPUP | WS_VISIBLE, rv);
    bmake(BRQ, 0, WS_POPUP, rv);
    bmake(BRU, 0, WS_POPUP | WS_VISIBLE, 0);
    bmake(BRT, WS_EX_TOOLWINDOW, WS_POPUP | WS_VISIBLE, 0);
    bmake(BRC, 0, WS_CHILD | WS_VISIBLE, rv);
    bmake(BRM, 0, 0, HWND_MESSAGE);
    r->hwnd = rv;
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    SetEvent(r->ready);
    bloop();
    return 0;
}

static DWORD WINAPI watchdog(void *param)
{
    Sleep((DWORD)(ULONG_PTR)param);
    out("watchdog: the program took too long");
    ExitProcess(9);
}

static DWORD WINAPI bpeer_second(void *param)
{
    MSG msg;
    bmake(BQW, 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
    bmake(BQX, 0, WS_OVERLAPPEDWINDOW, 0);
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    SetEvent((HANDLE)param);
    bloop();
    return 0;
}

static int bpeer(void)
{
    HANDLE up, second;
    HWND qv;
    MSG msg;
    CloseHandle(CreateThread(0, 0, watchdog, (void *)(ULONG_PTR)400000, 0, 0));
    bopen();
    asked = OpenEventA(EVENT_MODIFY_STATE, FALSE, "otw-sendmsg-asked");
    qv = bmake(BQV, 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
    bmake(BQI, 0, WS_OVERLAPPEDWINDOW, 0);
    bmake(BQP, 0, WS_POPUP | WS_VISIBLE, qv);
    bmake(BQC, 0, WS_CHILD | WS_VISIBLE, qv);
    bmake(BQM, 0, 0, HWND_MESSAGE);
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    second = CreateEventW(0, FALSE, FALSE, 0);
    CloseHandle(CreateThread(0, 0, bpeer_second, second, 0, 0));
    WaitForSingleObject(second, 10000);
    up = OpenEventA(EVENT_MODIFY_STATE, FALSE, "otw-sendmsg-bpeer");
    SetEvent(up);
    bloop();
    return 0;
}

static DWORD until_free(void)
{
    int left = (int)(free_at - GetTickCount());
    return left > 0 ? (DWORD)left : 0;
}

/* What each window got since the last report; `turns`: and in which
 * order (a waited-for broadcast goes to one window after another). */
static void breport(const char *name, const char *at, BOOL turns)
{
    struct seen seen[BSLOTS];
    char order[200];
    int i, j;
    memcpy(seen, board->seen, sizeof seen);
    memset(board->seen, 0, sizeof board->seen);
    out("%s: %s:", name, at);
    for (i = 0; i < BSLOTS; i++) {
        if (!seen[i].count)
            out("  %s: not at all", bnames[i]);
        else
            out("  %s: %ld time%s, %s, InSendMessage=%ld InSendMessageEx=%#lx", bnames[i], (long)seen[i].count, seen[i].count == 1 ? "" : "s",
                seen[i].elsewhere ? "NOT on its own thread" : "on its own thread", (long)seen[i].inside, (unsigned long)seen[i].how);
    }
    if (!turns)
        return;
    order[0] = 0;
    for (;;) {
        int first = -1;
        for (j = 0; j < BSLOTS; j++)
            if (seen[j].count && (first < 0 || seen[j].order < seen[first].order))
                first = j;
        if (first < 0)
            break;
        strcat(order, " ");
        strcat(order, bnames[first]);
        seen[first].count = 0;
    }
    out("  in turn:%s", order);
}

static void CALLBACK bcallback(HWND hwnd, UINT message, ULONG_PTR data, LRESULT result)
{
    int i;
    (void)message;
    for (i = 0; i < BSLOTS; i++)
        if (bwindow(i) == hwnd) {
            called[i].count++;
            called[i].result = (DWORD_PTR)result;
            called[i].data = data;
            called[i].inside = InSendMessage();
            called[i].how = InSendMessageEx(NULL);
        }
}

static void breport_callbacks(const char *name)
{
    int i;
    out("%s: the callbacks:", name);
    for (i = 0; i < BSLOTS; i++) {
        if (!called[i].count)
            out("  for %s: none", bnames[i]);
        else
            out("  for %s: %d time%s, result %#Ix data %#Ix InSendMessage=%d InSendMessageEx=%#lx", bnames[i], called[i].count, called[i].count == 1 ? "" : "s", called[i].result, called[i].data,
                (int)called[i].inside, (unsigned long)called[i].how);
    }
    memset(called, 0, sizeof called);
}

/* Until every thread has taken what was sent and posted so far. */
static void bsettle(void)
{
    int round;
    for (round = 0; round < 2; round++) {
        Sleep(150);
        SendMessageW(bwindow(BRV), WM_NULL, 0, 0);
        SendMessageW(bwindow(BQV), WM_NULL, 0, 0);
        pump();
    }
}

static void bsend(const char *name, HWND to, const char *to_name)
{
    DWORD error, begun, free_after = until_free();
    LRESULT result;
    out("%s: SendMessage(%s)", name, to_name);
    SetLastError(0xDEAD);
    begun = GetTickCount();
    result = SendMessageW(to, bmsg, 0, 0);
    error = GetLastError();
    begun = GetTickCount() - begun;
    out("%s: returned %#Ix, error %lu, %s", name, (DWORD_PTR)result, (unsigned long)error, when(begun, 0, free_after));
    breport(name, "as it returned", TRUE);
    bsettle();
    breport(name, "after every thread looked", FALSE);
}

static void btimed(const char *name, UINT flags, UINT timeout, BOOL settle_after)
{
    DWORD_PTR result = 0xBAD;
    DWORD error, begun, free_after = until_free();
    LRESULT sent;
    char text[40];
    out("%s: SendMessageTimeout(HWND_BROADCAST) %s %u ms", name, flag_names(flags), timeout);
    SetLastError(0xDEAD);
    begun = GetTickCount();
    sent = SendMessageTimeoutW(HWND_BROADCAST, bmsg, 0, 0, flags, timeout, &result);
    error = GetLastError();
    begun = GetTickCount() - begun;
    if (result == 0xBAD)
        strcpy(text, "untouched");
    else
        sprintf(text, "%#Ix", result);
    out("%s: returned %d, error %lu, result %s, %s", name, (int)sent, (unsigned long)error, text, when(begun, timeout, free_after));
    breport(name, "as it returned", TRUE);
    if (settle_after) {
        bsettle();
        breport(name, "after every thread looked", FALSE);
    }
}

/* kind 0: SendNotifyMessage, 1: SendMessageCallback, 2: PostMessage. */
static void bunwaited(const char *name, int kind, HWND to, const char *to_name)
{
    static const char *const calls[] = {"SendNotifyMessage", "SendMessageCallback", "PostMessage"};
    DWORD error, begun, free_after = until_free();
    BOOL sent;
    LONG own;
    int own_called;
    out("%s: %s(%s)", name, calls[kind], to_name);
    SetLastError(0xDEAD);
    begun = GetTickCount();
    if (kind == 0)
        sent = SendNotifyMessageW(to, bmsg, 0, 0);
    else if (kind == 1)
        sent = SendMessageCallbackW(to, bmsg, 0, 0, bcallback, 0x1234 | HIGH);
    else
        sent = PostMessageW(to, bmsg, 0, 0);
    error = GetLastError();
    begun = GetTickCount() - begun;
    own = board->seen[BS].count;
    own_called = called[BS].count;
    out("%s: returned %d, error %lu, %s", name, (int)sent, (unsigned long)error, when(begun, 0, free_after));
    if (kind == 1)
        out("%s: as it returned: S %ld times, called back for S %d times", name, (long)own, own_called);
    else
        out("%s: as it returned: S %ld times", name, (long)own);
    bsettle();
    breport(name, "after every thread looked", FALSE);
    if (kind == 1)
        breport_callbacks(name);
}

/* SendMessageTimeout to one window alone, beside the broadcasts. */
static void bdirect(const char *name, int slot, UINT flags, UINT timeout)
{
    char text[80];
    sprintf(text, "%s, to %s alone", name, bnames[slot]);
    timed(text, bwindow(slot), bmsg, 0, flags, timeout, until_free());
    memset(board->seen, 0, sizeof board->seen);
}

/* (The runner's desktop only: which of its windows refuse the message.) */
static BOOL CALLBACK probe_window(HWND hwnd, LPARAM lparam)
{
    int *counts = (int *)lparam;
    char cls[80] = "";
    DWORD pid = 0, error;
    GetWindowThreadProcessId(hwnd, &pid);
    counts[0]++;
    SetLastError(0xDEAD);
    if (!PostMessageW(hwnd, bmsg, 0, 0)) {
        error = GetLastError();
        GetClassNameA(hwnd, cls, sizeof cls);
        fprintf(stderr, "    refused: error %lu, process %lu%s, class %s\n", (unsigned long)error, (unsigned long)pid, pid == GetCurrentProcessId() ? " (this one)" : "", cls);
        counts[error == ERROR_ACCESS_DENIED ? 1 : 2]++;
    }
    return TRUE;
}

static void bbusy(struct receiver *r, DWORD qtid, BOOL peer, DWORD ms)
{
    if (peer)
        busy_from_afar(qtid, ms);
    else
        busy(r, ms);
    free_at = GetTickCount() + ms;
}

static int broadcasts(BOOL shared)
{
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    char path[MAX_PATH], command[MAX_PATH + 40], station[80] = "", desktop[200];
    struct receiver r = {0};
    HANDLE up;
    DWORD qtid, q2tid;
    int peer, kind, which;

    CloseHandle(CreateThread(0, 0, watchdog, (void *)(ULONG_PTR)300000, 0, 0));
    /* A desktop of the program's own: a broadcast reaches the top-level
     * windows of the caller's desktop, so no other program's window gets
     * these, and none of them answers for the calls' last errors. */
    if (!shared) {
        bdesk = CreateDesktopA(BDESK, 0, 0, 0, GENERIC_ALL, 0);
        if (!bdesk || !SetThreadDesktop(bdesk)) {
            out("the desktop: not the program's own, error %lu", (unsigned long)GetLastError());
            return 1;
        }
        GetUserObjectInformationA(GetProcessWindowStation(), UOI_NAME, station, sizeof station, 0);
        sprintf(desktop, "%s\\%s", station, BDESK);
        si.lpDesktop = desktop;
    }
    bopen();
    memset(board, 0, sizeof *board);
    bmake(BS, 0, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0);
    r.ready = CreateEventW(0, FALSE, FALSE, 0);
    r.thread = CreateThread(0, 0, breceiver_thread, &r, 0, &r.id);
    WaitForSingleObject(r.ready, INFINITE);
    up = CreateEventA(0, TRUE, FALSE, "otw-sendmsg-bpeer");
    asked = CreateEventA(0, FALSE, FALSE, "otw-sendmsg-asked");
    GetModuleFileNameA(0, path, MAX_PATH);
    sprintf(command, "\"%s\" bpeer", path);
    if (!CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
        out("the other process: not started, error %lu", (unsigned long)GetLastError());
        return 1;
    }
    WaitForSingleObject(up, 10000);
    qtid = GetWindowThreadProcessId(bwindow(BQV), 0);
    q2tid = GetWindowThreadProcessId(bwindow(BQW), 0);
    pump();
    bsettle();
    memset(board->seen, 0, sizeof board->seen);

    out("pointer size %d", (int)sizeof(void *));
    out("the desktop: %s", shared ? "the one the program was started on, with other programs' windows" : "the program's own");
    {
        int counts[3] = {0, 0, 0};
        EnumWindows(probe_window, (LPARAM)counts);
        fprintf(stderr, "    %d top-level windows on the desktop; a posted message refused by %d with error 5, by %d otherwise\n", counts[0], counts[1], counts[2]);
        out("the desktop: windows that refuse a posted message with ERROR_ACCESS_DENIED: %s", counts[1] ? "some" : "none");
        bsettle();
        memset(board->seen, 0, sizeof board->seen);
    }
    out("# broadcasts: every thread looks for messages");
    bsend("idle", HWND_BROADCAST, "HWND_BROADCAST");
    btimed("idle", SMTO_NORMAL, 1000, TRUE);
    btimed("idle", SMTO_NORMAL, 0, TRUE);
    btimed("idle", SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG | SMTO_ERRORONEXIT, 1000, TRUE);
    for (kind = 0; kind < 3; kind++)
        bunwaited("idle", kind, HWND_BROADCAST, "HWND_BROADCAST");

    out("# broadcasts: (HWND)-1");
    bsend("minus one", (HWND)(LONG_PTR)-1, "(HWND)-1");
    bunwaited("minus one", 2, (HWND)(LONG_PTR)-1, "(HWND)-1");

    for (peer = 0; peer < 2; peer++) {
        const char *name = peer ? "process not looking" : "thread not looking";
        out(peer ? "# broadcasts: the other process's thread does not look for messages" : "# broadcasts: the other thread of the sender's process does not look for messages");
        bbusy(&r, qtid, peer, 4000);
        btimed(name, SMTO_NORMAL, 300, TRUE);
        out("%s: it looks again", name);
        bbusy(&r, qtid, peer, 4000);
        btimed(name, SMTO_ABORTIFHUNG, 300, TRUE);
        out("%s: it looks again", name);
        bbusy(&r, qtid, peer, 2000);
        btimed(name, SMTO_NOTIMEOUTIFNOTHUNG, 300, TRUE);
        out("%s: it looks again", name);
        bbusy(&r, qtid, peer, 1500);
        bsend(name, HWND_BROADCAST, "HWND_BROADCAST");
        out("%s: it looks again", name);
        for (kind = 0; kind < 3; kind++) {
            bbusy(&r, qtid, peer, 1000);
            bunwaited(name, kind, HWND_BROADCAST, "HWND_BROADCAST");
            out("%s: it looks again", name);
        }
    }

    for (peer = 0; peer < 2; peer++) {
        const char *name = peer ? "process not responding" : "thread not responding";
        out(peer ? "# broadcasts: the other process's thread has not looked for messages for 6 s (of 18 s)" : "# broadcasts: the other thread of the sender's process has not looked for messages for 6 s (of 18 s)");
        bbusy(&r, qtid, peer, 18000);
        Sleep(6000);
        out("%s: IsHungAppWindow=%d", name, (int)IsHungAppWindow(bwindow(peer ? BQV : BRV)));
        bdirect(name, peer ? BQV : BRV, SMTO_ABORTIFHUNG, 300);
        btimed(name, SMTO_ABORTIFHUNG, 300, FALSE);
        btimed(name, SMTO_NORMAL, 300, FALSE);
        btimed(name, SMTO_NOTIMEOUTIFNOTHUNG, 300, FALSE);
        out("%s: IsHungAppWindow=%d", name, (int)IsHungAppWindow(bwindow(peer ? BQV : BRV)));
        bdirect(name, peer ? BQV : BRV, SMTO_NOTIMEOUTIFNOTHUNG, 300);
        bsend(name, HWND_BROADCAST, "HWND_BROADCAST");
        out("%s: it looks again", name);
    }

    /* Beside the broadcasts: for SendMessageTimeout to one window, which
     * thread that has not looked for messages for 6 s (of 8.5 s) is "not
     * responding": SMTO_ABORTIFHUNG gives up at once for one that is, and
     * SMTO_NOTIMEOUTIFNOTHUNG keeps the time limit. */
    out("# one window's SendMessageTimeout: a thread that has not looked for messages for 6 s");
    for (which = 0; which < 5; which++) {
        static const int windows[5][2] = {{BRV, BRI}, {BQV, BQI}, {BQW, BQX}, {BRV, BRI}, {BS, BS}};
        DWORD tid = which == 0 || which == 3 ? r.id : which == 1 ? qtid : which == 2 ? q2tid : 0;
        if (which < 3) {
            busy_from_afar(tid, 8500);
            Sleep(5850);
            ask_all(which, windows[which][0], windows[which][1]);
            SendMessageW(bwindow(windows[which][0]), WM_NULL, 0, 0);
        } else {
            ResetEvent(asked);
            PostThreadMessageW(qtid, TM_ASK, (WPARAM)(windows[which][0] | windows[which][1] << 8 | which << 16), 6000);
            if (tid)
                busy_from_afar(tid, 8500);
            else
                Sleep(8500);
            /* (Looking for messages, as the program's `process` mode waits.) */
            while (MsgWaitForMultipleObjects(1, &asked, FALSE, 20000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
                pump();
            if (tid)
                SendMessageW(r.hwnd, WM_NULL, 0, 0);
        }
        pump();
        out("%s: it looks again", asks[which]);
    }

    out("done");
    TerminateProcess(pi.hProcess, 0);
    return 0;
}

int main(int argc, char **argv)
{
    WNDCLASSW cls = {0};
    struct receiver r = {0};
    int i;

    InitializeCriticalSection(&lock);
    cls.lpfnWndProc = proc;
    cls.hInstance = GetModuleHandleW(0);
    cls.lpszClassName = L"otw-sendmsg";
    RegisterClassW(&cls);
    started = CreateEventW(0, FALSE, FALSE, 0);
    handled = CreateEventW(0, FALSE, FALSE, 0);
    after_reply = CreateEventW(0, FALSE, FALSE, 0);
    if (argc == 3 && !strcmp(argv[1], "child"))
        return child((HWND)(ULONG_PTR)_strtoui64(argv[2], NULL, 16));
    bmsg = RegisterWindowMessageW(L"otw-sendmsg-broadcast");
    if (argc == 5 && !strcmp(argv[1], "child2"))
        return child2((HWND)(ULONG_PTR)_strtoui64(argv[2], NULL, 16), (DWORD)strtoul(argv[3], NULL, 10), atoi(argv[4]));
    if (argc == 2 && !strcmp(argv[1], "victim"))
        return victim();
    cls.lpfnWndProc = bproc;
    cls.lpszClassName = L"otw-sendmsg-b";
    RegisterClassW(&cls);
    if (argc == 2 && !strcmp(argv[1], "bpeer"))
        return bpeer();
    if (argc == 2 && !strcmp(argv[1], "broadcast"))
        return broadcasts(FALSE);
    if (argc == 3 && !strcmp(argv[1], "broadcast") && !strcmp(argv[2], "shared"))
        return broadcasts(TRUE);
    if ((argc == 2 || argc == 3) && !strcmp(argv[1], "process")) {
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        char path[MAX_PATH], command[MAX_PATH + 60];
        /* (As in the other mode: the first thread has a window and looks
         * for messages, so the process is past its start for Windows.) */
        ws = CreateWindowExW(0, L"otw-sendmsg", L"sender", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, 0, 0, cls.hInstance, 0);
        if (argc == 3 && atoi(argv[2]) & 0x2000000)
            receiver_style = WS_VISIBLE;
        start(&r);
        pump();
        if (argc == 3 && atoi(argv[2]) & 0x4000000) {
            /* Its first thread's window activated and brought to the
             * front without being shown. */
            HWND was = SetActiveWindow(ws);
            BOOL front = SetForegroundWindow(ws);
            pump();
            out("  receiving process: hidden window SetActiveWindow=%p SetForegroundWindow=%d visible=%d foreground=%d active=%d", (void *)was, (int)front, (int)IsWindowVisible(ws), (int)(GetForegroundWindow() == ws), (int)(GetActiveWindow() == ws));
        }
        if (argc == 3 && atoi(argv[2]) & 0x8000000) {
            /* Its first thread's window activated, hidden, and not
             * brought to the front. */
            HWND was = SetActiveWindow(ws);
            pump();
            out("  receiving process: hidden window SetActiveWindow=%p visible=%d foreground=%d active=%d", (void *)was, (int)IsWindowVisible(ws), (int)(GetForegroundWindow() == ws), (int)(GetActiveWindow() == ws));
        }
        if (argc == 3 && atoi(argv[2]) & 8) {
            ShowWindow(ws, SW_SHOWNA);
            pump();
        }
        if (argc == 3 && atoi(argv[2]) & 512) {
            /* As a program with a window in front that waits for its
             * messages. */
            MSG msg;
            HWND front = CreateWindowExW(0, L"otw-sendmsg", L"front", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 100, 100, 0, 0, cls.hInstance, 0);
            SetForegroundWindow(front);
            pump();
            SetTimer(front, 1, 300, 0);
            while (GetMessageW(&msg, 0, 0, 0) > 0 && msg.message != WM_TIMER)
                DispatchMessageW(&msg);
            KillTimer(front, 1);
            pump();
        }
        /* #880, one thing at a time: 2048 the first thread makes a
         * window that is shown at once (4096: and brings it to the
         * front; 8192: makes it without activating it instead), 1024 it
         * waits in a GetMessage for any message (with no window shown
         * unless 2048 or 8 say so). */
        if (argc == 3 && atoi(argv[2]) & (2048 | 8192)) {
            int v = atoi(argv[2]);
            HWND front = CreateWindowExW(v & 8192 ? WS_EX_NOACTIVATE : 0, L"otw-sendmsg", L"front", WS_OVERLAPPEDWINDOW | (v & 2048 ? WS_VISIBLE : 0), 0, 0, 100, 100, 0, 0, cls.hInstance, 0);
            if (!(v & 2048))
                ShowWindow(front, SW_SHOWNOACTIVATE);
            if (v & 4096)
                SetForegroundWindow(front);
            pump();
            out("  receiving process: front window visible=%d foreground=%d active=%d", (int)IsWindowVisible(front), (int)(GetForegroundWindow() == front), (int)(GetActiveWindow() == front));
        }
        if (argc == 3 && atoi(argv[2]) & 1024) {
            MSG msg;
            SetTimer(ws, 1, 300, 0);
            while (GetMessageW(&msg, 0, 0, 0) > 0 && msg.message != WM_TIMER)
                DispatchMessageW(&msg);
            KillTimer(ws, 1);
            pump();
        }
        if (argc == 3 && atoi(argv[2]) & 256) {
            ShowWindow(r.hwnd, SW_SHOWNA);
            SendMessageW(r.hwnd, WM_NULL, 0, 0);
            pump();
        }
        if (argc == 3 && atoi(argv[2]) & 128) {
            MSG msg;
            SetTimer(ws, 1, 50, 0);
            GetMessageW(&msg, 0, WM_TIMER, WM_TIMER);
            KillTimer(ws, 1);
            pump();
        }
        GetModuleFileNameA(0, path, MAX_PATH);
        sprintf(command, "\"%s\" child2 %Ix %lu %d", path, (ULONG_PTR)r.hwnd, (unsigned long)r.id, argc == 3 ? atoi(argv[2]) : 0);
        if (CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
            while (MsgWaitForMultipleObjects(1, &pi.hProcess, FALSE, 180000, QS_ALLINPUT) == WAIT_OBJECT_0 + 1)
                pump();
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        } else {
            out("another process: not started, error %lu", (unsigned long)GetLastError());
        }
        return 0;
    }

    ws = CreateWindowExW(0, L"otw-sendmsg", L"sender", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, 0, 0, cls.hInstance, 0);
    start(&r);

    out("pointer size %d", (int)sizeof(void *));
    out("outside any message: %s ReplyMessage=%d", state(), (int)ReplyMessage(1));

    out("# the sender's own window");
    plain("same thread, M_PROBE", ws, M_PROBE, 0, 0);
    timed("same thread, M_PROBE", ws, M_PROBE, 0, SMTO_NORMAL, 1000, 0);
    unwaited("same thread, M_PROBE", ws, M_PROBE, &r);
    plain("same thread, M_REPLY", ws, M_REPLY, 0, 0);
    unwaited("same thread, M_REPLY", ws, M_REPLY, &r);

    out("# another thread's window, its thread idle");
    plain("another thread, M_PROBE", r.hwnd, M_PROBE, 0, 0);
    timed("another thread, M_PROBE", r.hwnd, M_PROBE, 0, SMTO_NORMAL, 1000, 0);
    timed("another thread, M_PROBE", r.hwnd, M_PROBE, 0, SMTO_NORMAL, 0, 0);
    timed("another thread, M_PROBE", r.hwnd, M_PROBE, 0, SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG | SMTO_ERRORONEXIT, 1000, 0);
    unwaited("another thread, M_PROBE", r.hwnd, M_PROBE, &r);
    plain("another thread, M_REPLY and wait", r.hwnd, M_REPLY, 1, 0);
    SetEvent(after_reply);
    settle(&r);
    ResetEvent(after_reply);
    timed("another thread, M_REPLY and wait", r.hwnd, M_REPLY, 1, SMTO_NORMAL, 2000, 0);
    SetEvent(after_reply);
    settle(&r);
    ResetEvent(after_reply);
    unwaited("another thread, M_REPLY", r.hwnd, M_REPLY, &r);
    plain("another thread, M_NEST", r.hwnd, M_NEST, 0, 0);
    out("another thread, M_NEST: SendNotifyMessage");
    SendNotifyMessageW(r.hwnd, M_NEST, 0, 0);
    Sleep(300); /* (M_NEST looks for messages itself: sending to it is no wait for its end) */
    settle(&r);

    out("# the receiver sends back to the sender's window while the sender waits");
    plain("sending back", r.hwnd, M_BACK, 0, 0);
    timed("sending back", r.hwnd, M_BACK, 0, SMTO_NORMAL, 3000, 0);
    timed("sending back", r.hwnd, M_BACK, 0, SMTO_BLOCK, 3000, 0);
    out("sending back: the sender looks for messages");
    pump();
    settle(&r);

    out("# the receiver does not look for messages for 1500 ms");
    for (i = 0; i < 5; i++) {
        static const UINT flags[] = {SMTO_NORMAL, SMTO_BLOCK, SMTO_ABORTIFHUNG, SMTO_NOTIMEOUTIFNOTHUNG, SMTO_ERRORONEXIT};
        busy(&r, 1500);
        timed("not looking", r.hwnd, M_PROBE, 0, flags[i], 300, 1500);
        settle(&r);
        out("not looking: the receiver looks again");
    }
    busy(&r, 1500);
    timed("not looking", r.hwnd, M_PROBE, 0, SMTO_NORMAL, 0, 1500);
    settle(&r);
    out("not looking: the receiver looks again");
    busy(&r, 1500);
    timed("not looking", r.hwnd, M_REPLY, 0, SMTO_NORMAL, 300, 1500);
    settle(&r);
    out("not looking: the receiver looks again");
    busy(&r, 1500);
    out("not looking: SendMessageTimeout twice, 300 ms each, then SendNotifyMessage and PostMessage");
    {
        DWORD_PTR result;
        SendMessageTimeoutW(r.hwnd, M_PROBE, 0, 0, SMTO_NORMAL, 300, &result);
        SendMessageTimeoutW(r.hwnd, M_SLOW, 0, 0, SMTO_NORMAL, 300, &result);
        SendNotifyMessageW(r.hwnd, M_PROBE, 0, 0);
        PostMessageW(r.hwnd, M_PROBE, 0, 0);
    }
    settle(&r);
    Sleep(200);
    settle(&r);
    out("not looking: the receiver looks again");

    out("# the receiver is busy inside a window procedure for 1500 ms");
    busy_in_procedure(&r, 1500);
    timed("busy procedure", r.hwnd, M_PROBE, 0, SMTO_NORMAL, 300, 1500);
    settle(&r);
    busy_in_procedure(&r, 1500);
    timed("busy procedure", r.hwnd, M_PROBE, 0, SMTO_NOTIMEOUTIFNOTHUNG, 300, 1500);
    settle(&r);

    out("# the receiver takes the message and its procedure takes 1500 ms");
    ResetEvent(handled);
    timed("slow procedure", r.hwnd, M_SLOW, 1500, SMTO_NORMAL, 300, 1500);
    WaitForSingleObject(handled, 5000);
    settle(&r);
    ResetEvent(handled);
    timed("slow procedure", r.hwnd, M_SLOW, 1500, SMTO_NOTIMEOUTIFNOTHUNG, 300, 1500);
    WaitForSingleObject(handled, 5000);
    settle(&r);

    out("# SendMessage waits for a receiver that does not look for 7 s");
    busy(&r, 7000);
    plain("not looking for 7 s", r.hwnd, M_PROBE, 0, 7000);

    out("# the receiver idle (in GetMessage) for 6 s");
    Sleep(6000);
    out("idle 6 s: IsHungAppWindow=%d", (int)IsHungAppWindow(r.hwnd));
    timed("idle 6 s", r.hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 1000, 0);

    out("# the receiver has not looked for messages for 6 s (of 10 s)");
    busy(&r, 10000);
    Sleep(6000);
    out("not responding: IsHungAppWindow=%d", (int)IsHungAppWindow(r.hwnd));
    timed("not responding", r.hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 1000, 4000);
    timed("not responding", r.hwnd, M_PROBE, 0, SMTO_NORMAL, 300, 4000);
    timed("not responding", r.hwnd, M_PROBE, 0, SMTO_NOTIMEOUTIFNOTHUNG, 300, 4000);
    timed("not responding", r.hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 300, 4000);
    timed("not responding", r.hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 0, 4000);
    settle(&r);
    out("not responding: the receiver looks again");

    out("# the receiver stops looking for 9 s as the message is sent");
    busy(&r, 9000);
    timed("stops responding", r.hwnd, M_PROBE, 0, SMTO_NOTIMEOUTIFNOTHUNG, 300, 9000);
    settle(&r);
    out("stops responding: the receiver looks again");
    busy(&r, 9000);
    timed("stops responding", r.hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 7000, 9000);
    settle(&r);
    out("stops responding: the receiver looks again");

    out("# the receiver busy inside a window procedure for 6 s (of 8 s)");
    busy_in_procedure(&r, 8000);
    Sleep(6000);
    out("procedure not responding: IsHungAppWindow=%d", (int)IsHungAppWindow(r.hwnd));
    timed("procedure not responding", r.hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 1000, 2000);
    settle(&r);

    out("# from another process");
    {
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        char path[MAX_PATH], command[MAX_PATH + 40];
        GetModuleFileNameA(0, path, MAX_PATH);
        sprintf(command, "\"%s\" child %Ix", path, (ULONG_PTR)r.hwnd);
        if (CreateProcessA(0, command, 0, 0, TRUE, 0, 0, 0, &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 60000);
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        } else {
            out("another process: not started, error %lu", (unsigned long)GetLastError());
        }
    }
    settle(&r);

    out("# the receiver's procedure destroys its window, or its thread leaves inside it");
    plain("destroys", r.hwnd, M_DESTROY, 0, 0);
    out("destroys: IsWindow=%d", (int)IsWindow(r.hwnd));
    plain("destroyed", r.hwnd, M_PROBE, 0, 0);
    timed("destroyed", r.hwnd, M_PROBE, 0, SMTO_NORMAL, 1000, 0);
    stop(&r);
    for (i = 0; i < 3; i++) {
        start(&r);
        if (i == 0)
            plain("leaves inside", r.hwnd, M_EXITTHREAD, 0, 0);
        else
            timed("leaves inside", r.hwnd, M_EXITTHREAD, 0, i == 1 ? SMTO_NORMAL : SMTO_ERRORONEXIT, 3000, 0);
        out("leaves inside: IsWindow=%d", (int)IsWindow(r.hwnd));
        stop(&r);
    }

    out("# the receiver leaves, or destroys its window, 800 ms later without looking for messages");
    for (i = 0; i < 6; i++) {
        const char *name = i < 3 ? "leaves" : "destroys unlooked";
        start(&r);
        ResetEvent(started);
        PostThreadMessageW(r.id, TM_LEAVE, 800, i < 3 ? 0 : 1);
        WaitForSingleObject(started, INFINITE);
        if (i % 3 == 0)
            plain(name, r.hwnd, M_PROBE, 0, 800);
        else
            timed(name, r.hwnd, M_PROBE, 0, i % 3 == 1 ? SMTO_NORMAL : SMTO_ERRORONEXIT, 3000, 800);
        WaitForSingleObject(r.thread, 5000);
        out("%s: IsWindow=%d", name, (int)IsWindow(r.hwnd));
        CloseHandle(r.thread);
        CloseHandle(r.ready);
    }
    out("done");
    return 0;
}
