/* What EM_SETSEL selects and answers in an EDIT control (#1606): a start
 * of -1 (and other negative ones), an end of -1, a start past the end,
 * positions past the text's end; where the caret goes, and how far the
 * control scrolls, in a single-line and a multiline EDIT, focused and
 * not. Built x64 and x86 by edit1606.yml:
 *
 *     cl /nologo /W3 edit1606.c user32.lib gdi32.lib
 *     edit1606.exe > edit1606.txt
 *
 * Lines, for each KIND (single, multi), FOCUS (1 focused, 0 not) and
 * pair of a selection set before (PA,PB) and the one asked (WP,LP):
 *   KIND f=FOCUS pre=PA,PB WP,LP: res=R sel=S..E first=F0>F1>F2 caret=X,Y
 *       at=I dsel=D
 * R      what EM_SETSEL answered
 * S..E   EM_GETSEL after it
 * F0     EM_GETFIRSTVISIBLELINE after the selection set before (the
 *        control scrolled back to its start first), F1 after the one
 *        asked, F2 after EM_SCROLLCARET then
 * X,Y    GetCaretPos after the one asked (before EM_SCROLLCARET)
 * I      the character whose EM_POSFROMCHAR is the caret's position
 *        (-1 none of 0..len)
 * D      EM_GETSEL after a further EM_SETSEL(-1, 0): where the caret
 *        was left, if -1 leaves the caret where it is
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static HWND top, button;
static HINSTANCE inst;

static void spin(int ms) {
    DWORD until = GetTickCount() + ms;
    MSG msg;
    do {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(5);
    } while ((int)(until - GetTickCount()) > 0);
}

static void getsel(HWND edit, DWORD *s, DWORD *e) {
    *s = *e = 0xDEAD;
    SendMessageW(edit, EM_GETSEL, (WPARAM)s, (LPARAM)e);
}

/* The character 0..len at the caret's position, else -1. */
static int caret_char(HWND edit, int len, POINT pt) {
    for (int i = 0; i <= len; i++) {
        LRESULT p = SendMessageW(edit, EM_POSFROMCHAR, i, 0);
        if (p == -1) continue;
        if ((short)LOWORD(p) == pt.x && (short)HIWORD(p) == pt.y) return i;
    }
    /* The end of the text has no position of its own in some
     * versions: past the last character, on its line. */
    return -1;
}

struct pair { LONG_PTR a, b; };

static void run(const char *kind, DWORD style, const wchar_t *text, int focus) {
    HWND edit = CreateWindowExW(WS_EX_CLIENTEDGE, L"EDIT", text,
        WS_CHILD | WS_VISIBLE | style, 10, 10, 120, 60, top, 0, inst, 0);
    int len = (int)SendMessageW(edit, WM_GETTEXTLENGTH, 0, 0);
    printf("%s style=%lx len=%d\n", kind, style, len);
    struct pair pre[] = { {2, 5}, {5, 2}, {0, 0}, {40, 50}, {50, 40}, {len, len} };
    struct pair set[] = {
        {-1, 0}, {-1, -1}, {-1, 3}, {-1, 100}, {-1, 60}, {0, -1}, {3, -1},
        {5, 2}, {2, 100}, {100, 200}, {60, 60}, {-2, 3}, {-2, -2},
        {(LONG_PTR)(DWORD)0xFFFFFFFF, 0}, {(LONG_PTR)(DWORD)0x80000000, 4},
        {-100, 4}, {4, -100}, {1, 1},
    };
    for (int i = 0; i < sizeof pre / sizeof pre[0]; i++) {
        for (int j = 0; j < sizeof set / sizeof set[0]; j++) {
            if (focus) SetFocus(edit); else SetFocus(button);
            SendMessageW(edit, EM_SETSEL, 0, 0);
            SendMessageW(edit, EM_SCROLLCARET, 0, 0);
            SendMessageW(edit, WM_HSCROLL, SB_LEFT, 0);
            SendMessageW(edit, WM_VSCROLL, SB_TOP, 0);
            spin(10);
            SendMessageW(edit, EM_SETSEL, pre[i].a, pre[i].b);
            spin(10);
            LRESULT f0 = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            LRESULT r = SendMessageW(edit, EM_SETSEL, set[j].a, set[j].b);
            spin(10);
            LRESULT f1 = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            DWORD s, e;
            getsel(edit, &s, &e);
            POINT pt = { -9999, -9999 };
            GetCaretPos(&pt);
            int at = focus ? caret_char(edit, len, pt) : -2;
            SendMessageW(edit, EM_SCROLLCARET, 0, 0);
            spin(10);
            LRESULT f2 = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
            SendMessageW(edit, EM_SETSEL, (WPARAM)-1, 0);
            DWORD ds, de;
            getsel(edit, &ds, &de);
            printf("%s f=%d pre=%Id,%Id %Id,%Id: res=%Id sel=%lu..%lu first=%Id>%Id>%Id caret=%ld,%ld at=%d dsel=%lu..%lu\n",
                kind, focus, pre[i].a, pre[i].b, set[j].a, set[j].b, r, s, e, f0, f1, f2,
                pt.x, pt.y, at, ds, de);
        }
    }
    DestroyWindow(edit);
}

/* Round g1608 (#1608): EM_GETSEL and CB_GETEDITSEL sent by a sender of
 * the window's own form (SendMessageW to a window CreateWindowExW made,
 * SendMessageA to one CreateWindowExA made) with wParam, lParam or both
 * 0, to an EDIT and a COMBOBOX (CBS_DROPDOWN) subclassed in that form.
 * Lines:
 *   g FORM CTRL MSG MODE wp=SW lp=SL: sub wp=K lp=K d=D in=X,Y out=X,Y
 *       ret=R res=R s=S e=E
 * SW, SL  what the sender gave: 0 or p (its own DWORDs, 0xDEAD each)
 * K       what the subclass got: 0, own (the sender's DWORD), p (other)
 * D       lParam - wParam when both are given and not the sender's
 * in      what they held when the subclass got them, out after
 * ret     what the procedure under it answered (MODE pass) or what the
 *         subclass answered itself after writing 7 and 9 (MODE own)
 * res     what the sender got; S, E its DWORDs after
 * Then `big` lines: an EDIT (and a combo box's) with 70000 characters
 * and a selection past 65535, EM_GETSEL / CB_GETEDITSEL's answer. */
static WNDPROC g_orig;
static int g_wide, g_own;
static DWORD g_sw, g_sl;
static char g_log[256];

static const char *g_kind(WPARAM p) {
    if (!p) return "0";
    if (p == (WPARAM)&g_sw || p == (WPARAM)&g_sl) return "own";
    return "p";
}

static LRESULT CALLBACK g_sub(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m != EM_GETSEL && m != CB_GETEDITSEL && m != SBM_GETRANGE)
        return g_wide ? CallWindowProcW(g_orig, h, m, w, l) : CallWindowProcA(g_orig, h, m, w, l);
    DWORD iw = w ? *(DWORD *)w : 0, il = l ? *(DWORD *)l : 0;
    LRESULT r;
    if (g_own) {
        if (w) *(DWORD *)w = 7;
        if (l) *(DWORD *)l = 9;
        r = 0x12345678;
    } else {
        r = g_wide ? CallWindowProcW(g_orig, h, m, w, l) : CallWindowProcA(g_orig, h, m, w, l);
    }
    LONG_PTR d = (w && l && strcmp(g_kind(w), "p") == 0 && strcmp(g_kind((WPARAM)l), "p") == 0) ? (LONG_PTR)(l - (LPARAM)w) : 0;
    sprintf(g_log, "sub wp=%s lp=%s d=%Id in=%08lx,%08lx out=%08lx,%08lx ret=%Ix", g_kind(w), g_kind((WPARAM)l), d, iw, il,
        w ? *(DWORD *)w : 0, l ? *(DWORD *)l : 0, (ULONG_PTR)r);
    return r;
}

static HWND g_make(int wide, int combo, const char *text) {
    HWND h;
    wchar_t wt[64];
    MultiByteToWideChar(CP_ACP, 0, text, -1, wt, 64);
    if (wide)
        h = CreateWindowExW(0, combo ? L"COMBOBOX" : L"EDIT", combo ? L"" : wt,
            WS_CHILD | WS_VISIBLE | (combo ? CBS_DROPDOWN | CBS_AUTOHSCROLL : ES_AUTOHSCROLL), 10, 80, 160, 100, top, 0, inst, 0);
    else
        h = CreateWindowExA(0, combo ? "COMBOBOX" : "EDIT", combo ? "" : text,
            WS_CHILD | WS_VISIBLE | (combo ? CBS_DROPDOWN | CBS_AUTOHSCROLL : ES_AUTOHSCROLL), 10, 80, 160, 100, top, 0, inst, 0);
    if (combo) {
        if (wide) SetWindowTextW(h, wt); else SetWindowTextA(h, text);
    }
    return h;
}

static void g_select(HWND h, int combo, DWORD a, DWORD b) {
    if (combo) {
        HWND e = GetWindow(h, GW_CHILD);
        SendMessageW(e, EM_SETSEL, a, b);
    } else {
        SendMessageW(h, EM_SETSEL, a, b);
    }
}

static void g_case(int wide, int combo, int own) {
    UINT msg = combo ? CB_GETEDITSEL : EM_GETSEL;
    for (int k = 0; k < 4; k++) {
        HWND h = g_make(wide, combo, "Hello 1608 world");
        g_select(h, combo, 2, 5);
        g_wide = wide;
        g_own = own;
        g_orig = wide ? (WNDPROC)SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)g_sub)
                      : (WNDPROC)SetWindowLongPtrA(h, GWLP_WNDPROC, (LONG_PTR)g_sub);
        g_sw = g_sl = 0xDEAD;
        strcpy(g_log, "sub none");
        WPARAM w = (k & 1) ? (WPARAM)&g_sw : 0;
        LPARAM l = (k & 2) ? (LPARAM)&g_sl : 0;
        LRESULT r = wide ? SendMessageW(h, msg, w, l) : SendMessageA(h, msg, w, l);
        printf("g %s %s %s %s wp=%s lp=%s: %s res=%Ix s=%08lx e=%08lx\n", wide ? "W" : "A", combo ? "combo" : "edit",
            combo ? "CB_GETEDITSEL" : "EM_GETSEL", own ? "own" : "pass", w ? "p" : "0", l ? "p" : "0", g_log, (ULONG_PTR)r, g_sw, g_sl);
        DestroyWindow(h);
    }
}

static void g_big(int wide, int combo) {
    static char big[70001];
    static wchar_t wbig[70001];
    static const DWORD pairs[][2] = { {2, 5}, {10, 70000}, {65535, 65535}, {65534, 65535}, {65535, 65536}, {65536, 65536},
        {65536, 65537}, {66000, 70000}, {70000, 10}, {131072, 131073}, {0, 65536} };
    for (int i = 0; i < 70000; i++) big[i] = (char)('a' + i % 26), wbig[i] = (wchar_t)('a' + i % 26);
    HWND h = g_make(wide, combo, "");
    if (combo) SendMessageW(h, CB_LIMITTEXT, 0, 0); else SendMessageW(h, EM_SETLIMITTEXT, 0, 0);
    if (wide) SetWindowTextW(h, wbig); else SetWindowTextA(h, big);
    LRESULT len = wide ? SendMessageW(h, WM_GETTEXTLENGTH, 0, 0) : SendMessageA(h, WM_GETTEXTLENGTH, 0, 0);
    UINT msg = combo ? CB_GETEDITSEL : EM_GETSEL;
    for (int i = 0; i < sizeof pairs / sizeof pairs[0]; i++) {
        g_select(h, combo, pairs[i][0], pairs[i][1]);
        DWORD s = 0xDEAD, e = 0xDEAD;
        LRESULT r = wide ? SendMessageW(h, msg, (WPARAM)&s, (LPARAM)&e) : SendMessageA(h, msg, (WPARAM)&s, (LPARAM)&e);
        LRESULT r0 = wide ? SendMessageW(h, msg, 0, 0) : SendMessageA(h, msg, 0, 0);
        printf("big %s %s len=%Id %lu,%lu: res=%Ix res0=%Ix s=%lu e=%lu\n", wide ? "W" : "A", combo ? "combo" : "edit", len,
            pairs[i][0], pairs[i][1], (ULONG_PTR)r, (ULONG_PTR)r0, s, e);
    }
    DestroyWindow(h);
}

static void round1608(void) {
    for (int wide = 1; wide >= 0; wide--)
        for (int combo = 0; combo < 2; combo++)
            for (int own = 0; own < 2; own++)
                g_case(wide, combo, own);
    for (int wide = 1; wide >= 0; wide--)
        for (int combo = 0; combo < 2; combo++)
            g_big(wide, combo);
}

/* Round h1608 (#1608): the same with wParam and lParam 0 (and wParam
 * only), but by each sender: SendMessage, SendMessageTimeout (SMTO_NORMAL,
 * 5 s), SendDlgItemMessage, in the window's form, to a subclassed EDIT
 * and COMBOBOX (MODE pass) and to a window of a class of the program's
 * own whose procedure is the subclass (MODE own: it writes 7 and 9 and
 * answers 0x12345678). Lines as round g1608's with the sender first:
 *   h SENDER FORM CTRL MSG MODE wp=SW lp=SL: ...
 * Then `sign` lines: EM_GETSEL's answer of an EDIT selecting past 32767
 * (its sign in a 64-bit LRESULT). */
static HWND h_make(int wide, int what) {
    static int registered;
    if (!registered) {
        WNDCLASSW cw = {0};
        WNDCLASSA ca = {0};
        cw.lpfnWndProc = g_sub;
        cw.hInstance = inst;
        cw.lpszClassName = L"H1608W";
        RegisterClassW(&cw);
        ca.lpfnWndProc = g_sub;
        ca.hInstance = inst;
        ca.lpszClassName = "H1608A";
        RegisterClassA(&ca);
        registered = 1;
    }
    if (what < 2) {
        HWND h = g_make(wide, what, "Hello 1608 world");
        g_select(h, what, 2, 5);
        SetWindowLongPtrW(h, GWLP_ID, 1608);
        g_orig = wide ? (WNDPROC)SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)g_sub)
                      : (WNDPROC)SetWindowLongPtrA(h, GWLP_WNDPROC, (LONG_PTR)g_sub);
        return h;
    }
    g_orig = wide ? DefWindowProcW : DefWindowProcA;
    return wide ? CreateWindowExW(0, L"H1608W", L"", WS_CHILD, 0, 0, 10, 10, top, (HMENU)1608, inst, 0)
                : CreateWindowExA(0, "H1608A", "", WS_CHILD, 0, 0, 10, 10, top, (HMENU)1608, inst, 0);
}

static void h_case(int sender, int wide, int what) {
    static const char *const senders[] = { "SendMessage", "SendMessageTimeout", "SendDlgItemMessage" };
    static const char *const whats[] = { "edit", "combo", "plain" };
    UINT msg = what == 1 ? CB_GETEDITSEL : EM_GETSEL;
    for (int k = 0; k < 2; k++) {
        g_wide = wide;
        g_own = what == 2;
        HWND h = h_make(wide, what);
        g_sw = g_sl = 0xDEAD;
        strcpy(g_log, "sub none");
        WPARAM w = k ? (WPARAM)&g_sw : 0;
        LRESULT r = 0;
        DWORD_PTR out = 0;
        if (sender == 0)
            r = wide ? SendMessageW(h, msg, w, 0) : SendMessageA(h, msg, w, 0);
        else if (sender == 1) {
            LRESULT ok = wide ? SendMessageTimeoutW(h, msg, w, 0, SMTO_NORMAL, 5000, &out) : SendMessageTimeoutA(h, msg, w, 0, SMTO_NORMAL, 5000, &out);
            r = ok ? (LRESULT)out : -999;
        } else
            r = wide ? SendDlgItemMessageW(top, 1608, msg, w, 0) : SendDlgItemMessageA(top, 1608, msg, w, 0);
        printf("h %s %s %s %s %s wp=%s lp=0: %s res=%Ix s=%08lx e=%08lx\n", senders[sender], wide ? "W" : "A", whats[what],
            msg == CB_GETEDITSEL ? "CB_GETEDITSEL" : "EM_GETSEL", g_own ? "own" : "pass", w ? "p" : "0", g_log, (ULONG_PTR)r, g_sw, g_sl);
        DestroyWindow(h);
    }
}

static void h_sign(void) {
    static wchar_t wbig[70001];
    static const DWORD pairs[][2] = { {2, 40000}, {32767, 32768}, {40000, 40001}, {2, 32767}, {2, 32768} };
    for (int i = 0; i < 70000; i++) wbig[i] = (wchar_t)('a' + i % 26);
    HWND h = g_make(1, 0, "");
    SendMessageW(h, EM_SETLIMITTEXT, 0, 0);
    SetWindowTextW(h, wbig);
    for (int i = 0; i < sizeof pairs / sizeof pairs[0]; i++) {
        SendMessageW(h, EM_SETSEL, pairs[i][0], pairs[i][1]);
        LRESULT r = SendMessageW(h, EM_GETSEL, 0, 0);
        printf("sign %lu,%lu: res=%Ix\n", pairs[i][0], pairs[i][1], (ULONG_PTR)r);
    }
    DestroyWindow(h);
}

static void round1608h(void) {
    for (int sender = 0; sender < 3; sender++)
        for (int wide = 1; wide >= 0; wide--)
            for (int what = 0; what < 3; what++)
                h_case(sender, wide, what);
    h_sign();
}

/* Round i1678 (#1678): EM_GETSEL, CB_GETEDITSEL and SBM_GETRANGE with
 * wParam, lParam, both or neither 0, by SendMessage and
 * SendMessageTimeout (SMTO_NORMAL, 5 s), to a window of the sender's own
 * thread (THREAD same) and of another thread of the process (THREAD
 * other, whose loop is GetMessageW), each in the window's form: a
 * subclassed EDIT and COMBOBOX (MODE pass), a window of the program's own
 * class (MODE own, as in round h1608) and a subclassed SCROLLBAR whose
 * subclass answers SBM_GETRANGE itself (MODE own: it writes 7 and 9 and
 * answers 0x12345678, never calling the control with a NULL pointer).
 * Lines as round g1608's with the thread and sender first:
 *   i THREAD SENDER FORM CTRL MSG MODE wp=SW lp=SL: ...
 * Run alone by `edit1606.exe i1678`. */
#define I_MAKE (WM_APP + 1)
#define I_KILL (WM_APP + 2)
static HANDLE i_done;
static HWND i_win, i_top;
static DWORD i_tid;

static HWND i_make(HWND parent, int wide, int what) {
    HWND h;
    if (what == 2) {
        g_orig = wide ? DefWindowProcW : DefWindowProcA;
        return wide ? CreateWindowExW(0, L"H1608W", L"", WS_CHILD, 0, 0, 10, 10, parent, 0, inst, 0)
                    : CreateWindowExA(0, "H1608A", "", WS_CHILD, 0, 0, 10, 10, parent, 0, inst, 0);
    }
    if (what == 3) {
        h = wide ? CreateWindowExW(0, L"SCROLLBAR", L"", WS_CHILD | WS_VISIBLE | SBS_HORZ, 10, 200, 160, 16, parent, 0, inst, 0)
                 : CreateWindowExA(0, "SCROLLBAR", "", WS_CHILD | WS_VISIBLE | SBS_HORZ, 10, 200, 160, 16, parent, 0, inst, 0);
        SendMessageW(h, SBM_SETRANGE, 3, 77);
    } else {
        wchar_t wt[] = L"Hello 1608 world";
        h = wide ? CreateWindowExW(0, what ? L"COMBOBOX" : L"EDIT", what ? L"" : wt,
                       WS_CHILD | WS_VISIBLE | (what ? CBS_DROPDOWN | CBS_AUTOHSCROLL : ES_AUTOHSCROLL), 10, 80, 160, 100, parent, 0, inst, 0)
                 : CreateWindowExA(0, what ? "COMBOBOX" : "EDIT", what ? "" : "Hello 1608 world",
                       WS_CHILD | WS_VISIBLE | (what ? CBS_DROPDOWN | CBS_AUTOHSCROLL : ES_AUTOHSCROLL), 10, 80, 160, 100, parent, 0, inst, 0);
        if (what) {
            if (wide) SetWindowTextW(h, wt); else SetWindowTextA(h, "Hello 1608 world");
        }
        g_select(h, what, 2, 5);
    }
    g_orig = wide ? (WNDPROC)SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)g_sub)
                  : (WNDPROC)SetWindowLongPtrA(h, GWLP_WNDPROC, (LONG_PTR)g_sub);
    return h;
}

static DWORD WINAPI i_thread(void *unused) {
    MSG msg;
    (void)unused;
    i_top = CreateWindowExW(0, L"Edit1606Top", L"edit1606 i", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 300, 260, 0, 0, inst, 0);
    PeekMessageW(&msg, 0, 0, 0, PM_NOREMOVE);
    SetEvent(i_done);
    while (GetMessageW(&msg, 0, 0, 0) > 0) {
        if (!msg.hwnd && msg.message == I_MAKE) {
            i_win = i_make(i_top, (int)msg.wParam, (int)msg.lParam);
            SetEvent(i_done);
        } else if (!msg.hwnd && msg.message == I_KILL) {
            DestroyWindow((HWND)msg.lParam);
            SetEvent(i_done);
        } else {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    DestroyWindow(i_top);
    return 0;
}

static void i_case(int other, int sender, int wide, int what) {
    static const char *const whats[] = { "edit", "combo", "plain", "scroll" };
    static const char *const msgs[] = { "EM_GETSEL", "CB_GETEDITSEL", "EM_GETSEL", "SBM_GETRANGE" };
    static const UINT ids[] = { EM_GETSEL, CB_GETEDITSEL, EM_GETSEL, SBM_GETRANGE };
    for (int k = 0; k < 4; k++) {
        HWND h;
        g_wide = wide;
        g_own = what >= 2;
        if (other) {
            PostThreadMessageW(i_tid, I_MAKE, wide, what);
            WaitForSingleObject(i_done, INFINITE);
            h = i_win;
        } else {
            h = i_make(top, wide, what);
        }
        g_sw = g_sl = 0xDEAD;
        strcpy(g_log, "sub none");
        WPARAM w = (k & 1) ? (WPARAM)&g_sw : 0;
        LPARAM l = (k & 2) ? (LPARAM)&g_sl : 0;
        LRESULT r;
        DWORD_PTR out = 0;
        if (sender == 0)
            r = wide ? SendMessageW(h, ids[what], w, l) : SendMessageA(h, ids[what], w, l);
        else {
            LRESULT ok = wide ? SendMessageTimeoutW(h, ids[what], w, l, SMTO_NORMAL, 5000, &out)
                              : SendMessageTimeoutA(h, ids[what], w, l, SMTO_NORMAL, 5000, &out);
            r = ok ? (LRESULT)out : -999;
        }
        printf("i %s %s %s %s %s %s wp=%s lp=%s: %s res=%Ix s=%08lx e=%08lx\n", other ? "other" : "same",
            sender ? "SendMessageTimeout" : "SendMessage", wide ? "W" : "A", whats[what], msgs[what], g_own ? "own" : "pass",
            w ? "p" : "0", l ? "p" : "0", g_log, (ULONG_PTR)r, g_sw, g_sl);
        if (other) {
            PostThreadMessageW(i_tid, I_KILL, 0, (LPARAM)h);
            WaitForSingleObject(i_done, INFINITE);
        } else {
            DestroyWindow(h);
        }
    }
}

static void round1678i(void) {
    h_make(1, 2);
    DestroyWindow(GetDlgItem(top, 1608));
    i_done = CreateEventW(0, FALSE, FALSE, 0);
    HANDLE t = CreateThread(0, 0, i_thread, 0, 0, &i_tid);
    WaitForSingleObject(i_done, INFINITE);
    for (int other = 0; other < 2; other++)
        for (int sender = 0; sender < 2; sender++)
            for (int wide = 1; wide >= 0; wide--)
                for (int what = 0; what < 4; what++)
                    i_case(other, sender, wide, what);
    PostThreadMessageW(i_tid, WM_QUIT, 0, 0);
    WaitForSingleObject(t, 5000);
}

int main(int argc, char **argv) {
    inst = GetModuleHandleW(0);
    setvbuf(stdout, 0, _IONBF, 0);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = inst;
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.lpszClassName = L"Edit1606Top";
    RegisterClassW(&wc);
    top = CreateWindowExW(0, L"Edit1606Top", L"edit1606", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 400, 300, 0, 0, inst, 0);
    button = CreateWindowExW(0, L"BUTTON", L"b", WS_CHILD | WS_VISIBLE, 200, 10, 40, 20, top, 0, inst, 0);
    SetForegroundWindow(top);
    spin(200);
    printf("foreground=%d\n", GetForegroundWindow() == top);
    if (argc > 1 && strcmp(argv[1], "i1678") == 0) {
        round1678i();
        printf("done1678i\n");
        return 0;
    }
    static wchar_t single[128], multi[1024];
    for (int i = 0; i < 72; i++) single[i] = L"abcdefghijklmnopqrstuvwxyz0123456789"[i % 36];
    wchar_t *p = multi;
    for (int i = 0; i < 30; i++) p += swprintf(p, 32, L"line %02d\r\n", i);
    p[-2] = 0;
    for (int focus = 1; focus >= 0; focus--) {
        run("single", ES_AUTOHSCROLL, single, focus);
        run("multi", ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL, multi, focus);
        run("multinoscroll", ES_MULTILINE, multi, focus);
    }
    printf("done\n");
    round1608();
    printf("done1608\n");
    round1608h();
    printf("done1608h\n");
    return 0;
}
