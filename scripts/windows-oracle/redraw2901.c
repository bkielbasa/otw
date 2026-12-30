/*
 * Painting while WM_SETREDRAW is off (#2901).
 *
 * A popup `t` holds a child `p`, which holds a child `c` (all shown, all of
 * one window class that counts its WM_PAINTs). For each of `t`, `p` and `c`
 * as the window told WM_SETREDRAW FALSE (`off=`), in two orders:
 *
 *  - `after`: redraw off, then InvalidateRect(c); what is pending, and what
 *    UpdateWindow, RedrawWindow(RDW_UPDATENOW) and a message loop paint;
 *    then redraw on, what is pending and what UpdateWindow paints.
 *  - `before`: InvalidateRect(c), then redraw off; the same questions.
 *
 * `hide` is the same with ShowWindow(SW_HIDE) and SW_SHOWNA, to compare.
 * Each line prints the WM_PAINTs `c` got during the step, the step's result
 * and whether `c` has an update rectangle afterwards.
 */
#include <windows.h>
#include <stdio.h>

static int paints;
static HWND watched;

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wp, LPARAM lp) {
    if (message == WM_PAINT) {
        PAINTSTRUCT ps;
        if (hwnd == watched)
            paints++;
        BeginPaint(hwnd, &ps);
        EndPaint(hwnd, &ps);
        return 0;
    }
    return DefWindowProcA(hwnd, message, wp, lp);
}

static void pump(void) {
    MSG msg;
    int i;
    for (i = 0; i < 200 && PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE); i++)
        DispatchMessageA(&msg);
}

static void say(const char *step, long result) {
    printf("  %-22s paints=%d result=%ld pending=%d\n", step, paints, result, GetUpdateRect(watched, NULL, FALSE) != 0);
    paints = 0;
}

static void ask(const char *when) {
    char step[40];
    BOOL ok;
    sprintf(step, "%s UpdateWindow", when);
    ok = UpdateWindow(watched);
    say(step, ok);
    sprintf(step, "%s RedrawWindow", when);
    ok = RedrawWindow(watched, NULL, NULL, RDW_INVALIDATE | RDW_UPDATENOW);
    say(step, ok);
    sprintf(step, "%s pump", when);
    pump();
    say(step, 0);
}

static void run(const char *name, int target, int hide, int before) {
    HWND w[3];
    HWND off;
    w[0] = CreateWindowExA(WS_EX_TOPMOST, "redraw2901", "t", WS_POPUP | WS_VISIBLE, 0, 0, 200, 200, NULL, NULL, NULL, NULL);
    w[1] = CreateWindowExA(0, "redraw2901", "p", WS_CHILD | WS_VISIBLE, 0, 0, 150, 150, w[0], NULL, NULL, NULL);
    w[2] = CreateWindowExA(0, "redraw2901", "c", WS_CHILD | WS_VISIBLE, 0, 0, 100, 100, w[1], NULL, NULL, NULL);
    watched = w[2];
    off = w[target];
    pump();
    UpdateWindow(watched);
    paints = 0;
    printf("%s off=%c %s\n", name, "tpc"[target], before ? "before" : "after");
    if (before) {
        InvalidateRect(watched, NULL, TRUE);
        say("InvalidateRect", 0);
    }
    if (hide)
        ShowWindow(off, SW_HIDE);
    else
        SendMessageA(off, WM_SETREDRAW, FALSE, 0);
    say("off", IsWindowVisible(watched));
    if (!before) {
        InvalidateRect(watched, NULL, TRUE);
        say("InvalidateRect", 0);
    }
    ask("off");
    if (hide)
        ShowWindow(off, SW_SHOWNA);
    else
        SendMessageA(off, WM_SETREDRAW, TRUE, 0);
    say("on", IsWindowVisible(watched));
    ask("on");
    DestroyWindow(w[0]);
    pump();
}

int main(void) {
    WNDCLASSA wc = {0};
    int target, before, hide;
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(NULL);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = "redraw2901";
    RegisterClassA(&wc);
    for (hide = 0; hide < 2; hide++)
        for (target = 0; target < 3; target++)
            for (before = 0; before < 2; before++)
                run(hide ? "hide" : "redraw", target, hide, before);
    return 0;
}
