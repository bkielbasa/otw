/* hung2005.c: when IsHungAppWindow says a window does not respond
 * (#2005), for what its thread does meanwhile.
 *
 * Each case: a thread makes a top-level window, shows it, takes its
 * messages for a second (GetMessage), then does one thing for 8 s (the
 * case), then takes its messages again. The first thread asks
 * IsHungAppWindow about the window every 250 ms and prints, in half
 * seconds after the case began, when the answer first was TRUE (never:
 * -) and whether it was FALSE again within 2 s of the case's end.
 *
 *   busy            a loop without calls
 *   busy-posted     the same, a message posted to it before
 *   sleep           Sleep(8000)
 *   wait            WaitForSingleObject(an event never set, 8000)
 *   msgwait         MsgWaitForMultipleObjects(0, -, 8000, QS_ALLINPUT)
 *   msgwait-posted  the same, a message posted to it before (returns at
 *                   once; then a loop without calls)
 *   peek-noremove   PeekMessage(PM_NOREMOVE) every 10 ms, queue empty
 *   peek-noremove-posted  the same, a message waiting in the queue
 *   peek-filter     PeekMessage(PM_REMOVE) for WM_APP+5 only every 10 ms,
 *                   another message waiting
 *   peek-filter-empty  the same, the queue empty
 *   peek-filter-match  PeekMessage(PM_NOREMOVE) for WM_APP only, one
 *                   waiting
 *   peek-posted-kind  PeekMessage(PM_REMOVE | PM_QS_POSTMESSAGE), empty
 *   peek-input-kind  PeekMessage(PM_REMOVE | PM_QS_INPUT), empty
 *   peek-hwnd       PeekMessage(the window, PM_NOREMOVE), empty
 *   peek-remove     PeekMessage(PM_REMOVE), empty
 *   peek-sent       PeekMessage(PM_REMOVE | PM_QS_SENDMESSAGE) every 10 ms
 *   peek-once       one PeekMessage at 4 s, otherwise a loop without calls
 *   getqueuestatus  GetQueueStatus(QS_ALLINPUT) every 10 ms
 *   sending         SendMessageTimeout(8000) to a window of a third thread
 *                   that does not look for messages
 *   waitmessage     WaitMessage (nothing comes)
 *   busy-input      a loop without calls; at 1 s the probe clicks the
 *                   window (SendInput) and looks for a "Ghost" window at
 *                   6.5 s
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define CASE_MS 8000

static volatile LONG phase; /* 0 setup, 1 pumping, 2 in the case, 3 after */
static HWND window;
static HWND other; /* the third thread's window (sending) */
static const char *current;
static HANDLE never;

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    return DefWindowProcW(h, m, w, l);
}

static void spin_ms(DWORD ms) {
    DWORD start = GetTickCount();
    while (GetTickCount() - start < ms) {
        /* no calls but the clock */
    }
}

static void pump_ms(DWORD ms) {
    DWORD start = GetTickCount();
    MSG msg;
    while (GetTickCount() - start < ms) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        MsgWaitForMultipleObjects(0, NULL, FALSE, 10, QS_ALLINPUT);
    }
}

static void peek_loop(UINT min, UINT max, UINT flags) {
    DWORD start = GetTickCount();
    MSG msg;
    while (GetTickCount() - start < CASE_MS) {
        PeekMessageW(&msg, NULL, min, max, flags);
        spin_ms(10);
    }
}

static DWORD WINAPI other_thread(LPVOID unused) {
    (void)unused;
    other = CreateWindowExW(0, L"hung2005", L"other", WS_OVERLAPPEDWINDOW, 0, 0, 100, 100, NULL, NULL, NULL, NULL);
    for (;;) {
        Sleep(INFINITE);
    }
}

static DWORD WINAPI worker(LPVOID unused) {
    (void)unused;
    MSG msg;
    window = CreateWindowExW(0, L"hung2005", L"hung2005 window", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 300, 200, NULL, NULL, NULL, NULL);
    UpdateWindow(window);
    InterlockedExchange(&phase, 1);
    pump_ms(1000);
    const char *c = current;
    if (strstr(c, "-posted") || !strcmp(c, "peek-filter") || !strcmp(c, "peek-filter-match")) {
        PostMessageW(window, WM_APP, 0, 0);
    }
    InterlockedExchange(&phase, 2);
    if (!strcmp(c, "busy") || !strcmp(c, "busy-posted") || !strcmp(c, "busy-input")) {
        spin_ms(CASE_MS);
    } else if (!strcmp(c, "sleep")) {
        Sleep(CASE_MS);
    } else if (!strcmp(c, "wait")) {
        WaitForSingleObject(never, CASE_MS);
    } else if (!strcmp(c, "msgwait")) {
        MsgWaitForMultipleObjects(0, NULL, FALSE, CASE_MS, QS_ALLINPUT);
    } else if (!strcmp(c, "msgwait-posted")) {
        DWORD start = GetTickCount();
        MsgWaitForMultipleObjects(0, NULL, FALSE, CASE_MS, QS_ALLINPUT);
        spin_ms(CASE_MS - (GetTickCount() - start));
    } else if (!strcmp(c, "peek-noremove") || !strcmp(c, "peek-noremove-posted")) {
        peek_loop(0, 0, PM_NOREMOVE);
    } else if (!strcmp(c, "peek-filter") || !strcmp(c, "peek-filter-empty")) {
        peek_loop(WM_APP + 5, WM_APP + 5, PM_REMOVE);
    } else if (!strcmp(c, "peek-filter-match")) {
        peek_loop(WM_APP, WM_APP, PM_NOREMOVE);
    } else if (!strcmp(c, "peek-posted-kind")) {
        peek_loop(0, 0, PM_REMOVE | PM_QS_POSTMESSAGE);
    } else if (!strcmp(c, "peek-input-kind")) {
        peek_loop(0, 0, PM_REMOVE | PM_QS_INPUT);
    } else if (!strcmp(c, "peek-hwnd")) {
        DWORD start = GetTickCount();
        while (GetTickCount() - start < CASE_MS) {
            PeekMessageW(&msg, window, 0, 0, PM_NOREMOVE);
            spin_ms(10);
        }
    } else if (!strcmp(c, "peek-remove")) {
        peek_loop(0, 0, PM_REMOVE);
    } else if (!strcmp(c, "peek-sent")) {
        peek_loop(0, 0, PM_REMOVE | PM_QS_SENDMESSAGE);
    } else if (!strcmp(c, "peek-once")) {
        spin_ms(4000);
        PeekMessageW(&msg, NULL, 0, 0, PM_NOREMOVE);
        spin_ms(CASE_MS - 4000);
    } else if (!strcmp(c, "getqueuestatus")) {
        DWORD start = GetTickCount();
        while (GetTickCount() - start < CASE_MS) {
            GetQueueStatus(QS_ALLINPUT);
            spin_ms(10);
        }
    } else if (!strcmp(c, "sending")) {
        DWORD_PTR result = 0;
        SendMessageTimeoutW(other, WM_USER, 0, 0, SMTO_NORMAL, CASE_MS, &result);
    } else if (!strcmp(c, "waitmessage")) {
        /* A timer ends the wait: WaitMessage returns at its WM_TIMER. */
        SetTimer(window, 1, CASE_MS, NULL);
        WaitMessage();
        KillTimer(window, 1);
    }
    InterlockedExchange(&phase, 3);
    pump_ms(2500);
    DestroyWindow(window);
    return 0;
}

static void click(HWND h) {
    RECT r;
    GetWindowRect(h, &r);
    SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    INPUT in[2];
    ZeroMemory(in, sizeof in);
    in[0].type = INPUT_MOUSE;
    in[0].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[1].type = INPUT_MOUSE;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    UINT sent = SendInput(2, in, sizeof(INPUT));
    printf("  click sent=%u\n", sent);
}

static void ghost_look(void) {
    HWND g = FindWindowW(L"Ghost", NULL);
    wchar_t title[128] = L"";
    if (g) {
        GetWindowTextW(g, title, 128);
    }
    printf("  ghost %s title=\"%ls\" visible=%d\n", g ? "present" : "absent", title, g ? IsWindowVisible(g) : 0);
}

static void run(const char *name) {
    current = name;
    InterlockedExchange(&phase, 0);
    HANDLE t = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    while (InterlockedCompareExchange(&phase, 0, 0) < 2) {
        Sleep(1);
    }
    DWORD began = GetTickCount();
    int first_true = -1, before_true = 0, clicked = 0, ghosted = 0;
    while (InterlockedCompareExchange(&phase, 0, 0) == 2) {
        DWORD at = GetTickCount() - began;
        if (!strcmp(name, "busy-input") && !clicked && at >= 1000) {
            click(window);
            clicked = 1;
        }
        if (!strcmp(name, "busy-input") && !ghosted && at >= 6500) {
            ghost_look();
            ghosted = 1;
        }
        BOOL hung = IsHungAppWindow(window);
        if (hung && first_true < 0) {
            first_true = (int)(at / 500);
        }
        if (hung && at < 4000) {
            before_true = 1;
        }
        Sleep(250);
    }
    DWORD ended = GetTickCount();
    int answered = -1;
    while (GetTickCount() - ended < 2000) {
        if (!IsHungAppWindow(window)) {
            answered = 1;
            break;
        }
        Sleep(50);
    }
    if (first_true < 0) {
        printf("%-22s hung=never before4s=%d after=%s\n", name, before_true, answered == 1 ? "answers" : "still-hung");
    } else {
        /* Half-second steps: 9 is 4.5 to 5.0 s, 10 is 5.0 to 5.5 s. */
        printf("%-22s hung=from-step-%d before4s=%d after=%s\n", name, first_true, before_true, answered == 1 ? "answers" : "still-hung");
    }
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    fflush(stdout);
}

int main(int argc, char **argv) {
    WNDCLASSW wc;
    ZeroMemory(&wc, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.lpszClassName = L"hung2005";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassW(&wc);
    never = CreateEventW(NULL, TRUE, FALSE, NULL);
    CreateThread(NULL, 0, other_thread, NULL, 0, NULL);
    while (!other) {
        Sleep(1);
    }
    static const char *cases[] = {
        "busy", "busy-posted", "sleep", "wait", "msgwait", "msgwait-posted", "peek-noremove", "peek-noremove-posted",
        "peek-filter", "peek-filter-empty", "peek-filter-match", "peek-posted-kind", "peek-input-kind", "peek-hwnd", "peek-remove",
        "peek-sent", "peek-once", "getqueuestatus", "sending", "waitmessage", "busy-input",
    };
    printf("hung2005: IsHungAppWindow by what the window's thread does (steps of 0.5 s from the case's start)\n");
    for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        if (argc > 1 && strcmp(argv[1], cases[i])) {
            continue;
        }
        run(cases[i]);
    }
    return 0;
}
