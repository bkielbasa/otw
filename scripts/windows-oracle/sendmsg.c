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

#ifdef _WIN64
#define HIGH ((LRESULT)1 << 32)
#else
#define HIGH 0
#endif

static CRITICAL_SECTION lock;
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

static DWORD WINAPI receiver_thread(void *param)
{
    struct receiver *r = param;
    MSG msg;
    r->hwnd = CreateWindowExW(0, L"otw-sendmsg", title, WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, 0, 0, GetModuleHandleW(0), 0);
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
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

/* #857: to the window `hwnd` (thread `tid`) of the process that started
 * this one, and to victims' windows. */
static int child2(HWND hwnd, DWORD tid)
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

    out("# from another process: the receiver has not looked for messages for 6 s (of 12 s)");
    busy_from_afar(tid, 12000);
    Sleep(6000);
    out("not responding: IsHungAppWindow=%d", (int)IsHungAppWindow(hwnd));
    /* (No waiting for the receiver after each call here.) */
    quiet = 0;
    timed("not responding", hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 1000, 5850);
    timed("not responding", hwnd, M_PROBE, 0, SMTO_NORMAL, 300, 4850);
    timed("not responding", hwnd, M_PROBE, 0, SMTO_NOTIMEOUTIFNOTHUNG, 300, 4550);
    timed("not responding", hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG | SMTO_NOTIMEOUTIFNOTHUNG, 300, 4250);
    timed("not responding", hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 1000, 3950);
    out("not responding: IsHungAppWindow=%d", (int)IsHungAppWindow(hwnd));
    timed("not responding", hwnd, M_PROBE, 0, SMTO_ABORTIFHUNG, 0, 2950);
    quiet = hwnd;
    settle(&none);
    out("not responding: the receiver looks again");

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
    if (argc == 4 && !strcmp(argv[1], "child2"))
        return child2((HWND)(ULONG_PTR)_strtoui64(argv[2], NULL, 16), (DWORD)strtoul(argv[3], NULL, 10));
    if (argc == 2 && !strcmp(argv[1], "victim"))
        return victim();
    if (argc == 2 && !strcmp(argv[1], "process")) {
        STARTUPINFOA si = {sizeof si};
        PROCESS_INFORMATION pi;
        char path[MAX_PATH], command[MAX_PATH + 60];
        /* (As in the other mode: the first thread has a window and looks
         * for messages, so the process is past its start for Windows.) */
        ws = CreateWindowExW(0, L"otw-sendmsg", L"sender", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, 0, 0, cls.hInstance, 0);
        start(&r);
        pump();
        GetModuleFileNameA(0, path, MAX_PATH);
        sprintf(command, "\"%s\" child2 %Ix %lu", path, (ULONG_PTR)r.hwnd, (unsigned long)r.id);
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
