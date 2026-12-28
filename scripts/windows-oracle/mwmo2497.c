/* mwmo2497.c: which input ends MsgWaitForMultipleObjects(Ex) (#2497).

   One visible top-level window, the foreground one, on the first thread.
   Every wait is one with no time (0 ms) unless its line says otherwise;
   what it says is decided by what waits, never by how long anything took:
   each case is made again until two runs in a row said the same (at most
   six; a case that never settles ends in "unsettled").

   Lines:

     SCRIPT KIND MASK,MASK,... = A B C ... got=X/Y
        KIND of input made, then the letters of SCRIPT carried out in
        order, each with its answer (the masks with the same answers in
        one line):
          w  MsgWaitForMultipleObjectsEx(0, NULL, 0, MASK, 0)
          a  the same with MWMO_INPUTAVAILABLE
          s  GetQueueStatus(0x1DFF), as 8 hexadecimal digits
          p  PeekMessage(any, PM_NOREMOVE): the message's number (hex), 0
          l  PeekMessage(WM_APP+5 alone, PM_NOREMOVE), likewise
          k  PeekMessage(WM_KEYFIRST to WM_KEYLAST, PM_NOREMOVE)
          y  PeekMessage(any, PM_NOREMOVE | PM_QS_INPUT)
          z  PeekMessage(any, PM_NOREMOVE | PM_QS_POSTMESSAGE)
          h  PeekMessage(any for the window, PM_NOREMOVE)
          r  PeekMessage(any, PM_REMOVE)
          g  GetMessage(any)
          t  TranslateMessage of the last message taken
          v  ValidateRect
          m  the input of KIND made once more (a timer's: its next period
             passes)
        got: how many sent messages the window's procedure had before the
        first s, a slash, and at the end.

     objects FORM timeout=T handles=H input=I apc=N FLAGS/MASK,... -> R err=E left=L ran=M got=G
        FORM plain (MsgWaitForMultipleObjects, FLAGS its fWaitAll) or ex.
        H: a letter each: s a set manual-reset event, u one not set,
        A a set auto-reset event, - none. L: the same events after the
        call (s set, u not). M: how many of the N user APCs ran.

     refused FORM what -> R err=E

     asleep ACTION FLAGS/MASK,... -> R got=N
        A wait (30 s at most) on an event not set; another thread does
        ACTION and then sets the event: 0 is the event, 1 is the input.

   cl /MT mwmo2497.c user32.lib */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define ALL 0x1DFF
#define NEVER 0x12345

static HWND window;
static volatile LONG got;
static HANDLE sender_thread;
static HANDLE begun;
static int moved;
static int registered_hot, registered_raw;

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_APP + 7) {
        InterlockedIncrement(&got);
        return 0;
    }
    if (m == WM_PAINT)
        return 0;
    return DefWindowProcW(h, m, w, l);
}

/* Cases of one line's start, those with the same answer printed together. */
static struct {
    char label[16];
    char answer[160];
} cases[40];
static int cases_made;

static void add_case(const char *label, const char *answer) {
    strcpy(cases[cases_made].label, label);
    strcpy(cases[cases_made++].answer, answer);
}

static void print_cases(const char *start) {
    int i, k;
    for (i = 0; i < cases_made; i++) {
        if (!cases[i].label[0])
            continue;
        printf("%s %s", start, cases[i].label);
        for (k = i + 1; k < cases_made; k++)
            if (cases[k].label[0] && !strcmp(cases[i].answer, cases[k].answer)) {
                printf(",%s", cases[k].label);
                cases[k].label[0] = 0;
            }
        printf(" %s\n", cases[i].answer);
    }
    cases_made = 0;
}

static DWORD WINAPI watchdog(void *unused) {
    (void)unused;
    Sleep(1200000);
    printf("== watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

static void key(WORD vk, DWORD flags) {
    INPUT in = {0};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.dwFlags = flags;
    SendInput(1, &in, sizeof in);
}

static void mouse(DWORD flags, int x, int y) {
    INPUT in = {0};
    in.type = INPUT_MOUSE;
    in.mi.dx = x * 65535 / (GetSystemMetrics(SM_CXSCREEN) - 1);
    in.mi.dy = y * 65535 / (GetSystemMetrics(SM_CYSCREEN) - 1);
    in.mi.dwFlags = flags | MOUSEEVENTF_ABSOLUTE;
    SendInput(1, &in, sizeof in);
}

static DWORD WINAPI notifier(void *unused) {
    (void)unused;
    SendNotifyMessageW(window, WM_APP + 7, 0, 0);
    return 0;
}

static DWORD WINAPI sender(void *unused) {
    DWORD_PTR result;
    (void)unused;
    SetEvent(begun);
    SendMessageTimeoutW(window, WM_APP + 7, 0, 0, SMTO_BLOCK, 20000, &result);
    return 0;
}

static void raw(DWORD flags, HWND target) {
    RAWINPUTDEVICE d;
    d.usUsagePage = 1;
    d.usUsage = 6;
    d.dwFlags = flags;
    d.hwndTarget = target;
    RegisterRawInputDevices(&d, 1, sizeof d);
}

/* One kind of input, waiting when this returns. */
static void make(const char *kind) {
    if (!strcmp(kind, "none"))
        return;
    if (!strcmp(kind, "post"))
        PostMessageW(window, WM_APP, 0, 0);
    if (!strcmp(kind, "thread"))
        PostThreadMessageW(GetCurrentThreadId(), WM_APP + 2, 0, 0);
    if (!strcmp(kind, "quit"))
        PostQuitMessage(0);
    if (!strcmp(kind, "notify")) {
        HANDLE t = CreateThread(NULL, 0, notifier, NULL, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        CloseHandle(t);
    }
    if (!strcmp(kind, "sent")) {
        sender_thread = CreateThread(NULL, 0, sender, NULL, 0, NULL);
        WaitForSingleObject(begun, INFINITE);
        Sleep(20);
    }
    if (!strcmp(kind, "paint"))
        InvalidateRect(window, NULL, FALSE);
    if (!strcmp(kind, "timer")) {
        SetTimer(window, 1, 400, NULL);
        Sleep(440);
    }
    if (!strcmp(kind, "hotkey")) {
        registered_hot = RegisterHotKey(window, 1, 0, VK_F23);
        key(VK_F23, 0);
        Sleep(40);
    }
    if (!strcmp(kind, "key")) {
        key('A', 0);
        Sleep(40);
    }
    if (!strcmp(kind, "raw")) {
        raw(RIDEV_NOLEGACY, window);
        registered_raw = 1;
        key('A', 0);
        Sleep(40);
    }
    if (!strcmp(kind, "move")) {
        moved = !moved;
        mouse(MOUSEEVENTF_MOVE, 260 + 40 * moved, 260);
        Sleep(40);
    }
    if (!strcmp(kind, "button")) {
        mouse(MOUSEEVENTF_LEFTDOWN, 0, 0);
        Sleep(40);
    }
    if (!strcmp(kind, "oldpost")) {
        PostMessageW(window, WM_APP, 0, 0);
        GetQueueStatus(ALL);
    }
}

/* Nothing waits and nothing is new. */
static void drain(const char *kind) {
    MSG m;
    int quiet = 0, rounds;
    KillTimer(window, 1);
    if (!strcmp(kind, "hotkey"))
        key(VK_F23, KEYEVENTF_KEYUP);
    if (!strcmp(kind, "key") || !strcmp(kind, "raw"))
        key('A', KEYEVENTF_KEYUP);
    if (!strcmp(kind, "button"))
        mouse(MOUSEEVENTF_LEFTUP, 0, 0);
    if (!strcmp(kind, "hotkey") || !strcmp(kind, "key") || !strcmp(kind, "raw") || !strcmp(kind, "button"))
        Sleep(40);
    if (registered_hot)
        UnregisterHotKey(window, 1);
    if (registered_raw)
        raw(RIDEV_REMOVE, NULL);
    registered_hot = registered_raw = 0;
    for (rounds = 0; quiet < 2 && rounds < 200; rounds++) {
        int n = 0;
        ValidateRect(window, NULL);
        while (n++ < 200 && PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            if (m.message != WM_QUIT)
                DispatchMessageW(&m);
            ValidateRect(window, NULL);
        }
        if (sender_thread && WaitForSingleObject(sender_thread, 5) == WAIT_OBJECT_0) {
            CloseHandle(sender_thread);
            sender_thread = NULL;
        }
        quiet = !sender_thread && GetQueueStatus(ALL) == 0 ? quiet + 1 : 0;
    }
    got = 0;
}

static MSG last_message;

static unsigned peek_of(HWND h, UINT min, UINT max, UINT flags) {
    MSG m;
    if (!PeekMessageW(&m, h, min, max, flags))
        return 0;
    last_message = m;
    return m.message;
}

static unsigned peek(UINT min, UINT max, UINT flags) {
    return peek_of(NULL, min, max, flags);
}

static void script_once(const char *script, const char *kind, DWORD mask, char *out) {
    const char *s;
    long before = -1;
    drain("none");
    make(kind);
    *out = 0;
    for (s = script; *s; s++) {
        char *at = out + strlen(out);
        switch (*s) {
        case 'w': sprintf(at, " %lu", MsgWaitForMultipleObjectsEx(0, NULL, 0, mask, 0)); break;
        case 'a': sprintf(at, " %lu", MsgWaitForMultipleObjectsEx(0, NULL, 0, mask, MWMO_INPUTAVAILABLE)); break;
        case 's':
            if (before < 0)
                before = got;
            sprintf(at, " %08lX", GetQueueStatus(ALL));
            break;
        case 'p': sprintf(at, " %X", peek(0, 0, PM_NOREMOVE)); break;
        case 'l': sprintf(at, " %X", peek(WM_APP + 5, WM_APP + 5, PM_NOREMOVE)); break;
        case 'k': sprintf(at, " %X", peek(WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE)); break;
        case 'y': sprintf(at, " %X", peek(0, 0, PM_NOREMOVE | PM_QS_INPUT)); break;
        case 'z': sprintf(at, " %X", peek(0, 0, PM_NOREMOVE | PM_QS_POSTMESSAGE)); break;
        case 'h': sprintf(at, " %X", peek_of(window, 0, 0, PM_NOREMOVE)); break;
        case 'r': sprintf(at, " %X", peek(0, 0, PM_REMOVE)); break;
        case 'g':
            GetMessageW(&last_message, NULL, 0, 0);
            sprintf(at, " %X", last_message.message);
            break;
        case 't': sprintf(at, " %d", TranslateMessage(&last_message)); break;
        case 'v': sprintf(at, " %d", ValidateRect(window, NULL)); break;
        case 'm':
            if (!strcmp(kind, "timer"))
                Sleep(440);
            else
                make(kind);
            break;
        }
    }
    sprintf(out + strlen(out), " got=%ld/%ld", before, got);
    drain(kind);
}

static void script(const char *script, const char *kind, DWORD mask) {
    char now[160] = "=", last[160] = "", label[16];
    int i;
    for (i = 0; i < 6; i++) {
        script_once(script, kind, mask, now + 1);
        if (!strcmp(now, last))
            break;
        strcpy(last, now);
    }
    if (i == 6)
        strcat(now, " unsettled");
    sprintf(label, "%04lX", mask);
    add_case(label, now);
}

static void scripts(void) {
    static const char *const kinds[] = {"none", "post", "thread", "quit", "notify", "sent", "paint", "timer", "hotkey", "key", "raw", "move", "button"};
    static const char *const all[] = {"wwswas", "awas", "pwas", "lwas", "kwas", "ywas", "zwas", "hwas", "rwwsw", "gwwsw", "rrws", "srws", "smws", "rmws", "rtws", "svmws"};
    static const DWORD masks[] = {0, 1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x400, 0x7, 0x1CFF};
    int s, k, m;
    char start[64];
    for (s = 0; s < ARRAYSIZE(all); s++)
        for (k = 0; k < ARRAYSIZE(kinds); k++) {
            /* (GetMessage waits for good where nothing is given.) */
            if (strchr(all[s], 'g') && (k == 0 || k == 4 || k == 5))
                continue;
            /* (One sender at a time.) */
            if (strchr(all[s], 'm') && (k == 0 || k == 5 || k == 8))
                continue;
            if (strchr(all[s], 't') && strcmp(kinds[k], "key"))
                continue;
            if (strchr(all[s], 'v') && strcmp(kinds[k], "paint"))
                continue;
            for (m = 0; m < ARRAYSIZE(masks); m++)
                script(all[s], kinds[k], masks[m]);
            sprintf(start, "%s %s", all[s], kinds[k]);
            print_cases(start);
        }
}

static int ran;
static VOID CALLBACK apc(ULONG_PTR unused) {
    (void)unused;
    ran++;
}

static void objects_once(int ex, DWORD flags, DWORD mask, DWORD timeout, const char *handles, const char *input, int apcs, char *out) {
    HANDLE h[8];
    int n = 0, i;
    DWORD r, e;
    long g;
    char left[16] = "";
    drain("none");
    if (*handles != '-')
        for (n = 0; handles[n]; n++)
            h[n] = CreateEventW(NULL, handles[n] != 'A', handles[n] != 'u', NULL);
    make(input);
    ran = 0;
    for (i = 0; i < apcs; i++)
        QueueUserAPC(apc, GetCurrentThread(), 0);
    SetLastError(0);
    r = ex ? MsgWaitForMultipleObjectsEx(n, h, timeout, mask, flags) : MsgWaitForMultipleObjects(n, h, flags, timeout, mask);
    e = GetLastError();
    g = got;
    i = ran;
    SleepEx(0, TRUE);
    {
        int k;
        for (k = 0; k < n; k++) {
            left[k] = WaitForSingleObject(h[k], 0) == WAIT_OBJECT_0 ? 's' : 'u';
            CloseHandle(h[k]);
        }
        left[n] = 0;
    }
    sprintf(out, "%lu err=%lu left=%s ran=%d got=%ld", r, r == WAIT_FAILED ? e : 0, n ? left : "-", i, g);
    drain(input);
}

static void objects(int ex, DWORD flags, DWORD mask, DWORD timeout, const char *handles, const char *input, int apcs) {
    char now[160] = "-> ", last[160] = "", label[16];
    int i;
    for (i = 0; i < 6; i++) {
        objects_once(ex, flags, mask, timeout, handles, input, apcs, now + 3);
        if (!strcmp(now, last))
            break;
        strcpy(last, now);
    }
    if (i == 6)
        strcat(now, " unsettled");
    sprintf(label, "%lu/%04lX", flags, mask);
    add_case(label, now);
}

static void objects_done(int ex, DWORD timeout, const char *handles, const char *input, int apcs) {
    char start[100];
    sprintf(start, "objects %s timeout=%lu handles=%s input=%s apc=%d", ex ? "ex" : "plain", timeout, handles, input, apcs);
    print_cases(start);
}

static void all_objects(void) {
    static const char *const handles[] = {"-", "s", "u", "A", "us", "uu", "AA", "Au"};
    static const char *const inputs[] = {"none", "post", "oldpost", "notify"};
    static const DWORD masks[] = {0, 1, 0x1CFF};
    static const DWORD flags[] = {0, 1, 4, 5};
    static const DWORD alert[] = {0, 2, 3, 6, 7};
    int h, i, m, f;
    for (h = 0; h < ARRAYSIZE(handles); h++)
        for (i = 0; i < ARRAYSIZE(inputs); i++) {
            for (m = 0; m < ARRAYSIZE(masks); m++)
                for (f = 0; f < ARRAYSIZE(flags); f++)
                    objects(1, flags[f], masks[m], 0, handles[h], inputs[i], 0);
            objects_done(1, 0, handles[h], inputs[i], 0);
            for (m = 0; m < ARRAYSIZE(masks); m++)
                for (f = 0; f < 2; f++)
                    objects(0, flags[f], masks[m], 0, handles[h], inputs[i], 0);
            objects_done(0, 0, handles[h], inputs[i], 0);
        }
    for (h = 0; h < 4; h++)
        for (i = 0; i < 3; i++) {
            for (m = 0; m < ARRAYSIZE(masks); m++)
                for (f = 0; f < ARRAYSIZE(alert); f++)
                    objects(1, alert[f], masks[m], 0, handles[h], inputs[i], 2);
            objects_done(1, 0, handles[h], inputs[i], 2);
        }
    /* With time to wait. */
    for (h = 0; h < 4; h++)
        for (i = 1; i < 4; i++) {
            for (m = 1; m < ARRAYSIZE(masks); m++)
                for (f = 0; f < ARRAYSIZE(flags); f++)
                    objects(1, flags[f], masks[m], 50, handles[h], inputs[i], 0);
            objects_done(1, 50, handles[h], inputs[i], 0);
        }
}

static HANDLE many[70];

static void refused(const char *what, int ex, DWORD n, const HANDLE *h, DWORD mask, DWORD flags, int post) {
    DWORD r, e;
    drain("none");
    if (post)
        make("post");
    SetLastError(0);
    r = ex ? MsgWaitForMultipleObjectsEx(n, h, 0, mask, flags) : MsgWaitForMultipleObjects(n, h, flags, 0, mask);
    e = GetLastError();
    printf("refused %s %s -> %lu err=%lu\n", ex ? "ex" : "plain", what, r, r == WAIT_FAILED ? e : 0);
}

static void refusals(void) {
    static const DWORD counts[] = {62, 63, 64, 65, 0x7FFFFFFF, 0xFFFFFFFF};
    static const DWORD bits[] = {0x200, 0x800, 0x1000, 0x2000, 0x4000, 0x8000, 0x10000, 0x80000000, 0x1FFF, 0xFFFF, 0xFFFFFFFF};
    static const DWORD more[] = {8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x80000000, 0xFFFFFFFF};
    HANDLE two[2], set = CreateEventW(NULL, TRUE, TRUE, NULL), unset = CreateEventW(NULL, TRUE, FALSE, NULL);
    char what[80];
    int i, ex;
    for (i = 0; i < 70; i++)
        many[i] = CreateEventW(NULL, TRUE, FALSE, NULL);
    for (ex = 0; ex < 2; ex++) {
        for (i = 0; i < ARRAYSIZE(counts); i++) {
            sprintf(what, "count=%lu", counts[i]);
            refused(what, ex, counts[i], many, 0x1CFF, 0, 0);
            strcat(what, " post");
            refused(what, ex, counts[i], many, 0x1CFF, 0, 1);
        }
        for (i = 0; i < ARRAYSIZE(bits); i++) {
            sprintf(what, "mask=%08lX", bits[i]);
            refused(what, ex, 0, NULL, bits[i], 0, 0);
            strcat(what, " post");
            refused(what, ex, 0, NULL, bits[i], 0, 1);
        }
        refused("count=0 array", ex, 0, many, 0x1CFF, 0, 1);
        refused("count=1 no-array", ex, 1, NULL, 0x1CFF, 0, 0);
        refused("count=1 no-array post", ex, 1, NULL, 0x1CFF, 0, 1);
        two[0] = set, two[1] = (HANDLE)(ULONG_PTR)NEVER;
        refused("handles=set,bad", ex, 2, two, 0x1CFF, 0, 0);
        refused("handles=set,bad post", ex, 2, two, 0x1CFF, 0, 1);
        two[0] = unset;
        refused("handles=unset,bad post", ex, 2, two, 0x1CFF, 0, 1);
        two[1] = NULL;
        refused("handles=unset,null", ex, 2, two, 0x1CFF, 0, 0);
        two[0] = two[1] = set;
        refused("handles=set,set-again any", ex, 2, two, 0x1CFF, 0, 0);
        refused("handles=set,set-again all", ex, 2, two, 0x1CFF, 1, 0);
        two[0] = two[1] = unset;
        refused("handles=unset,unset-again any post", ex, 2, two, 0x1CFF, 0, 1);
        refused("handles=unset,unset-again all post", ex, 2, two, 0x1CFF, 1, 1);
    }
    for (i = 0; i < ARRAYSIZE(more); i++) {
        sprintf(what, "flags=%08lX", more[i]);
        refused(what, 1, 0, NULL, 0x1CFF, more[i], 0);
        strcat(what, " post");
        refused(what, 1, 0, NULL, 0x1CFF, more[i], 1);
    }
    refused("waitall=2 post", 0, 0, NULL, 0x1CFF, 2, 1);
    two[0] = set, two[1] = unset;
    refused("waitall=2 handles=set,unset post", 0, 2, two, 0x1CFF, 2, 1);
    drain("none");
}

static HANDLE event_of_wait;
static const char *action;
static DWORD first_thread;

static DWORD WINAPI actor(void *unused) {
    DWORD_PTR result;
    (void)unused;
    Sleep(40);
    if (!strcmp(action, "post"))
        PostMessageW(window, WM_APP, 0, 0);
    if (!strcmp(action, "thread"))
        PostThreadMessageW(first_thread, WM_APP + 2, 0, 0);
    if (!strcmp(action, "notify"))
        SendNotifyMessageW(window, WM_APP + 7, 0, 0);
    if (!strcmp(action, "sent"))
        SendMessageTimeoutW(window, WM_APP + 7, 0, 0, SMTO_BLOCK, 1000, &result);
    if (!strcmp(action, "paint"))
        InvalidateRect(window, NULL, FALSE);
    if (!strcmp(action, "key"))
        key('A', 0);
    if (!strcmp(action, "button"))
        mouse(MOUSEEVENTF_LEFTDOWN, 0, 0);
    if (!strcmp(action, "move"))
        moved = !moved, mouse(MOUSEEVENTF_MOVE, 260 + 40 * moved, 260);
    if (strcmp(action, "sent"))
        Sleep(strcmp(action, "timer") ? 60 : 200);
    SetEvent(event_of_wait);
    return 0;
}

static void asleep(const char *what, DWORD mask, DWORD flags) {
    char now[64], last[64] = "", label[16];
    int i;
    for (i = 0; i < 6; i++) {
        HANDLE t;
        DWORD r;
        long g;
        drain("none");
        ResetEvent(event_of_wait);
        action = what;
        if (!strcmp(what, "timer"))
            SetTimer(window, 1, 60, NULL);
        t = CreateThread(NULL, 0, actor, NULL, 0, NULL);
        r = MsgWaitForMultipleObjectsEx(1, &event_of_wait, 30000, mask, flags);
        g = got;
        while (WaitForSingleObject(t, 5) == WAIT_TIMEOUT)
            peek(WM_APP + 5, WM_APP + 5, PM_NOREMOVE);
        CloseHandle(t);
        drain(what);
        sprintf(now, "-> %lu got=%ld", r, g);
        if (!strcmp(now, last))
            break;
        strcpy(last, now);
    }
    if (i == 6)
        strcat(now, " unsettled");
    sprintf(label, "%lu/%04lX", flags, mask);
    add_case(label, now);
}

static void sleeps(void) {
    static const char *const actions[] = {"none", "post", "thread", "notify", "sent", "paint", "timer", "key", "button", "move"};
    static const DWORD masks[] = {0, 1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x1CFF};
    int a, m;
    char start[64];
    for (a = 0; a < ARRAYSIZE(actions); a++) {
        for (m = 0; m < ARRAYSIZE(masks); m++)
            asleep(actions[a], masks[m], 0);
        /* With MWMO_WAITALL the event and the input both. */
        if (a)
            asleep(actions[a], 0x1CFF, 1);
        sprintf(start, "asleep %s", actions[a]);
        print_cases(start);
    }
}

int main(void) {
    WNDCLASSW wc = {0};
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    first_thread = GetCurrentThreadId();
    begun = CreateEventW(NULL, FALSE, FALSE, NULL);
    event_of_wait = CreateEventW(NULL, TRUE, FALSE, NULL);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"mwmo2497";
    wc.hCursor = LoadCursorW(NULL, IDC_ARROW);
    RegisterClassW(&wc);
    window = CreateWindowExW(WS_EX_TOPMOST, L"mwmo2497", L"mwmo2497", WS_POPUP | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL, wc.hInstance, NULL);
    SetForegroundWindow(window);
    mouse(MOUSEEVENTF_MOVE, 260, 260);
    Sleep(500);
    drain("none");
    printf("== pointer size %d, foreground %s\n", (int)sizeof(void *), GetForegroundWindow() == window ? "ours" : "another");
    printf("== scripts\n");
    scripts();
    printf("== objects\n");
    all_objects();
    printf("== refused\n");
    refusals();
    printf("== asleep\n");
    sleeps();
    printf("== foreground %s\n", GetForegroundWindow() == window ? "ours" : "another");
    return 0;
}
