/* qs2204.c: what GetQueueStatus and GetInputState answer (#2204).
 *
 * GTK 3's Win32 backend (GDK) takes its window messages only when
 * GetQueueStatus(QS_ALLINPUT) is not 0. Each step prints the call's
 * flags and its answer split in its high word (the kinds in the queue)
 * and its low word (the kinds that came since the last look):
 *
 *   STEP flags=0xFFFF -> hi=0xHHHH lo=0xLLLL
 *
 * The steps run in order on one thread with a visible top-level window
 * of its own (a second thread sends it a message in `sent`).
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static HWND window;

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_PAINT) {
        /* Left unvalidated on purpose: the step validates it. */
        return 0;
    }
    return DefWindowProcW(h, m, w, l);
}

static void qs(const char *step, UINT flags) {
    DWORD s = GetQueueStatus(flags);
    printf("%s flags=0x%04X -> hi=0x%04lX lo=0x%04lX\n", step, flags, s >> 16, s & 0xFFFF);
}

static void drain(void) {
    MSG m;
    ValidateRect(window, NULL);
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
        DispatchMessageW(&m);
        ValidateRect(window, NULL);
    }
    GetQueueStatus(QS_ALLINPUT);
}

static void send_mouse(DWORD flags, int x, int y) {
    INPUT in = {0};
    in.type = INPUT_MOUSE;
    in.mi.dx = x * 65535 / (GetSystemMetrics(SM_CXSCREEN) - 1);
    in.mi.dy = y * 65535 / (GetSystemMetrics(SM_CYSCREEN) - 1);
    in.mi.dwFlags = flags | MOUSEEVENTF_ABSOLUTE;
    SendInput(1, &in, sizeof in);
}

static void send_key(WORD vk, DWORD flags) {
    INPUT in = {0};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.dwFlags = flags;
    SendInput(1, &in, sizeof in);
}

static DWORD WINAPI sender(LPVOID unused) {
    DWORD_PTR result;
    (void)unused;
    SendMessageTimeoutW(window, WM_APP + 7, 0, 0, SMTO_BLOCK, 3000, &result);
    return 0;
}

int main(void) {
    WNDCLASSW wc = {0};
    MSG m;
    RECT r;
    int cx, cy;
    HANDLE t;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"qs2204";
    wc.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    RegisterClassW(&wc);
    window = CreateWindowExW(WS_EX_TOPMOST, L"qs2204", L"qs2204", WS_POPUP | WS_VISIBLE, 100, 100, 300, 200, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(window);
    GetWindowRect(window, &r);
    cx = (r.left + r.right) / 2;
    cy = (r.top + r.bottom) / 2;
    /* Move the pointer away and let everything settle. */
    send_mouse(MOUSEEVENTF_MOVE, 600, 600);
    Sleep(200);
    drain();

    qs("empty", QS_ALLINPUT);

    PostMessageW(window, WM_APP, 0, 0);
    qs("posted", QS_ALLINPUT);
    qs("posted-again", QS_ALLINPUT);
    qs("posted-key-only", QS_KEY);
    qs("posted-postmessage-only", QS_POSTMESSAGE);
    PeekMessageW(&m, NULL, 0, 0, PM_NOREMOVE);
    qs("posted-after-peek-noremove", QS_ALLINPUT);
    PostMessageW(window, WM_APP + 1, 0, 0);
    qs("posted-second", QS_ALLINPUT);
    PeekMessageW(&m, NULL, 0, 0, PM_REMOVE);
    qs("posted-after-one-removed", QS_ALLINPUT);
    PeekMessageW(&m, NULL, 0, 0, PM_REMOVE);
    qs("posted-after-both-removed", QS_ALLINPUT);
    drain();

    PostMessageW(window, WM_APP, 0, 0);
    PeekMessageW(&m, NULL, WM_APP + 5, WM_APP + 5, PM_NOREMOVE);
    qs("posted-after-peek-other-range", QS_ALLINPUT);
    drain();

    PostThreadMessageW(GetCurrentThreadId(), WM_APP + 2, 0, 0);
    qs("thread-posted", QS_ALLINPUT);
    qs("thread-posted-allpost", QS_ALLPOSTMESSAGE);
    drain();

    InvalidateRect(window, NULL, FALSE);
    qs("paint", QS_ALLINPUT);
    qs("paint-again", QS_ALLINPUT);
    ValidateRect(window, NULL);
    qs("paint-validated", QS_ALLINPUT);
    drain();

    SetTimer(window, 1, 10, NULL);
    qs("timer-set", QS_ALLINPUT);
    Sleep(100);
    qs("timer-due", QS_ALLINPUT);
    KillTimer(window, 1);
    qs("timer-killed", QS_ALLINPUT);
    drain();

    send_mouse(MOUSEEVENTF_MOVE, cx, cy);
    Sleep(200);
    qs("mouse-move", QS_ALLINPUT);
    printf("mouse-move-input-state %d\n", GetInputState());
    qs("mouse-move-again", QS_ALLINPUT);
    qs("mouse-move-input-only", QS_INPUT);
    qs("mouse-move-button-only", QS_MOUSEBUTTON);
    drain();

    send_mouse(MOUSEEVENTF_LEFTDOWN, cx, cy);
    Sleep(200);
    printf("button-down-input-state %d\n", GetInputState());
    qs("button-down", QS_ALLINPUT);
    send_mouse(MOUSEEVENTF_LEFTUP, cx, cy);
    Sleep(200);
    qs("button-up", QS_ALLINPUT);
    while (PeekMessageW(&m, NULL, WM_MOUSEFIRST, WM_MOUSELAST, PM_REMOVE)) {
        printf("button-message 0x%04X\n", m.message);
        qs("button-after-one", QS_ALLINPUT);
    }
    drain();

    send_key('A', 0);
    Sleep(200);
    printf("key-input-state %d\n", GetInputState());
    qs("key-down", QS_ALLINPUT);
    send_key('A', KEYEVENTF_KEYUP);
    Sleep(200);
    qs("key-up", QS_ALLINPUT);
    drain();
    printf("empty-input-state %d\n", GetInputState());

    t = CreateThread(NULL, 0, sender, NULL, 0, NULL);
    Sleep(300);
    qs("sent", QS_ALLINPUT);
    qs("sent-sendmessage-only", QS_SENDMESSAGE);
    drain();
    WaitForSingleObject(t, 5000);
    qs("end", QS_ALLINPUT);
    DestroyWindow(window);
    return 0;
}
