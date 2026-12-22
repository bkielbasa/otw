/* Where a tooltip's lpszText points in what it gives back, the flag 0x200
 * of the tools added through the A messages, a 32-bit TTM_GETCURRENTTOOL
 * without a TTTOOLINFO, and TTM_TRACKACTIVATE after one refused (#1310,
 * #1311).
 *
 * Part 1: a tooltip (TTS_ALWAYSTIP) with tools of every kind, each a
 * rect of the top window 30 wide, TTF_SUBCLASS: W and A strings, a
 * callback, a resource, NULL, an empty string, the parent answering
 * WM_NOTIFYFORMAT with NFR_UNICODE or NFR_ANSI; then texts changed
 * through the other character set. For each: its flags as
 * TTM_GETTOOLINFOW and A give them, and what TTM_HITTESTW/A (with a
 * buffer and with lpszText NULL), TTM_ENUMTOOLSW, TTM_GETTOOLINFOW/A and
 * TTM_GETCURRENTTOOLW (lpszText NULL) put in lpszText: the program's
 * buffer (and what was copied in), NULL, the callback, a small number,
 * or a pointer of the tooltip's own ("own", the text there read as W or
 * A, "same" when it is the pointer TTM_HITTESTW gave), and how many
 * TTN_GETDISPINFO the call sent. Then TTM_GETCURRENTTOOL(0, NULL) with
 * the pointer on the tool, and (32-bit) what is at the pointer it gives.
 * Then how long the tooltip's copy lives: across TTM_UPDATETIPTEXT,
 * TTM_SETTOOLINFO and TTM_DELTOOL.
 *
 * Part 2: TTM_TRACKACTIVATE sequences on fresh tooltips with tools 5
 * ("bee") and 6 ("longer sea"), TTF_TRACK | TTF_ABSOLUTE: after each
 * step its answer, the TTN_SHOW / TTN_POP the parent got, whether the
 * tip shows and how wide it is.
 *
 * Part 3: what TTM_HITTESTW and A give back (cbSize, flags, lpszText)
 * for a tool added with A, a resource whose string is not there, empty
 * A and W strings, and the empty W one while another tool's tip shows.
 *
 *   rc /nologo tip1310.rc
 *   cl /nologo /W3 tip1310.c tip1310.res user32.lib comctl32.lib
 *   cl /nologo /W3 /DTB_V6 /Fetip1310v6.exe tip1310.c tip1310.res user32.lib comctl32.lib
 *
 * (x64 and x86.) Without TB_V6 no manifest: comctl32 version 5. */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef TB_V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#define V2W ((UINT)TTTOOLINFOW_V2_SIZE)
#define V2A ((UINT)TTTOOLINFOA_V2_SIZE)
#define V3 ((UINT)sizeof(TTTOOLINFOW))

static HWND top, tt;
static int ansi_format, asks, log_notes;
static WCHAR bufw[128];
static char bufa[256];

static void spin(int ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    for (;;) {
        while (PeekMessageW(&msg, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if ((int)(end - GetTickCount()) <= 0)
            break;
        Sleep(5);
    }
}

/* The text at p, read as W when its second byte is 0, else as A. */
static void print_at(const void *p) {
    char out[64];
    int n = 0;
    const BYTE *b = p;
    __try {
        if (b[0] && !b[1]) {
            const WCHAR *w = p;
            while (n < 40 && w[n]) {
                out[n] = w[n] < 128 ? (char)w[n] : '?';
                n++;
            }
            out[n] = 0;
            printf("W'%s'", out);
        } else {
            while (n < 40 && b[n]) {
                out[n] = b[n] < 128 ? (char)b[n] : '?';
                n++;
            }
            out[n] = 0;
            printf("A'%s'", out);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unreadable");
    }
}

/* What lpszText is after a call that was given `given` (a buffer filled
 * with 0xAB, or NULL); `own` the pointer TTM_HITTESTW gave. */
static void describe(const void *text, const void *given, const void *own) {
    if (text == given) {
        if (!given) printf("NULL");
        else if (((const BYTE *)given)[0] == 0xAB && ((const BYTE *)given)[1] == 0xAB) printf("buffer untouched");
        else {
            printf("buffer ");
            print_at(given);
        }
    } else if (!text) printf("NULL");
    else if (text == LPSTR_TEXTCALLBACKW) printf("callback");
    else if ((ULONG_PTR)text < 0x10000) printf("%u", (unsigned)(ULONG_PTR)text);
    else if (text == bufw || text == (void *)bufa) printf("a buffer");
    else {
        printf("own%s ", own && text == own ? "(same)" : "");
        print_at(text);
    }
    if (asks) printf(" asks %d", asks);
}

static void fill(void) {
    memset(bufw, 0xAB, sizeof bufw);
    memset(bufa, 0xAB, sizeof bufa);
    asks = 0;
}

static RECT tool_rect(int k) {
    RECT r;
    SetRect(&r, 10 + 32 * (k - 1), 10, 40 + 32 * (k - 1), 40);
    return r;
}

/* Add tool k with W (or A) and its text (a W or A string, or a special
 * pointer). */
static LRESULT add(int k, int wide, UINT flags, const void *text, int format_ansi) {
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = wide ? V2W : V2A;
    ti.uFlags = flags | TTF_SUBCLASS;
    ti.hwnd = top;
    ti.uId = k;
    ti.rect = tool_rect(k);
    ti.hinst = GetModuleHandleW(0);
    ti.lpszText = (LPWSTR)text;
    ansi_format = format_ansi;
    return SendMessageW(tt, wide ? TTM_ADDTOOLW : TTM_ADDTOOLA, 0, (LPARAM)&ti);
}

/* TTM_SETTOOLINFO (`set`) or TTM_UPDATETIPTEXT of tool k. */
static void change(int k, int wide, int set, const void *text) {
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = wide ? V2W : V2A;
    ti.uFlags = TTF_SUBCLASS;
    ti.hwnd = top;
    ti.uId = k;
    ti.rect = tool_rect(k);
    ti.hinst = GetModuleHandleW(0);
    ti.lpszText = (LPWSTR)text;
    if (set) SendMessageW(tt, wide ? TTM_SETTOOLINFOW : TTM_SETTOOLINFOA, 0, (LPARAM)&ti);
    else SendMessageW(tt, wide ? TTM_UPDATETIPTEXTW : TTM_UPDATETIPTEXTA, 0, (LPARAM)&ti);
}

static UINT flags_of(int k, int wide) {
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = wide ? V2W : V2A;
    ti.hwnd = top;
    ti.uId = k;
    if (!SendMessageW(tt, wide ? TTM_GETTOOLINFOW : TTM_GETTOOLINFOA, 0, (LPARAM)&ti)) return 0xFFFFFFFF;
    return ti.uFlags;
}

/* TTM_HITTESTW/A at tool k's centre, lpszText a buffer or NULL. */
static const void *hit(int k, int wide, int buffer, const void *own) {
    TTHITTESTINFOW h;
    RECT r = tool_rect(k);
    LRESULT res;
    fill();
    memset(&h, 0, sizeof h);
    h.hwnd = top;
    h.pt.x = (r.left + r.right) / 2;
    h.pt.y = (r.top + r.bottom) / 2;
    h.ti.cbSize = wide ? V2W : V2A;
    h.ti.lpszText = buffer ? (wide ? bufw : (LPWSTR)bufa) : 0;
    res = SendMessageW(tt, wide ? TTM_HITTESTW : TTM_HITTESTA, 0, (LPARAM)&h);
    printf("%d ", (int)res);
    if (res && h.ti.uId != (UINT_PTR)k) printf("tool %d ", (int)h.ti.uId);
    describe(h.ti.lpszText, buffer ? (wide ? (void *)bufw : (void *)bufa) : 0, own);
    return h.ti.lpszText;
}

/* TTM_GETTOOLINFO (0), TTM_ENUMTOOLS (1) or TTM_GETCURRENTTOOL (2) of
 * tool k (index), lpszText NULL. */
static void get(int msg, int k, int index, int wide, const void *own) {
    static const UINT msgs[3][2] = {{TTM_GETTOOLINFOA, TTM_GETTOOLINFOW}, {TTM_ENUMTOOLSA, TTM_ENUMTOOLSW}, {TTM_GETCURRENTTOOLA, TTM_GETCURRENTTOOLW}};
    TTTOOLINFOW ti;
    LRESULT res;
    fill();
    memset(&ti, 0, sizeof ti);
    ti.cbSize = wide ? V2W : V2A;
    ti.hwnd = top;
    ti.uId = k;
    res = SendMessageW(tt, msgs[msg][wide], msg == 1 ? index : 0, (LPARAM)&ti);
    printf("%d ", (int)res);
    describe(ti.lpszText, 0, own);
}

/* The pointer on tool k (its window's subclass sees the move). */
static void point(int k) {
    RECT r = tool_rect(k);
    POINT s = {(r.left + r.right) / 2, (r.top + r.bottom) / 2};
    ClientToScreen(top, &s);
    SetCursorPos(s.x, s.y);
    spin(60);
}

static void away(void) {
    SetCursorPos(5, 5);
    spin(60);
}

/* What TTM_GETCURRENTTOOL(0, NULL) answers: 0, 1, or a pointer. */
static LRESULT current_raw(int wide) {
    return SendMessageW(tt, wide ? TTM_GETCURRENTTOOLW : TTM_GETCURRENTTOOLA, 0, 0);
}

static void print_answer(LRESULT r) {
    if ((ULONG_PTR)r < 0x10000) printf("%d", (int)r);
    else printf("pointer");
}

/* What is at the pointer TTM_GETCURRENTTOOL gave, a pointer-sized slot
 * at a time, named where it is a known value. */
static void dump(const void *at, int k, const void *own) {
    const ULONG_PTR *slot = at;
    RECT r = tool_rect(k);
    printf("   at it:");
    __try {
        for (int i = 0; i < 14; i++) {
            ULONG_PTR v = slot[i];
            printf(" ");
            if (v == (ULONG_PTR)top) printf("hwnd");
            else if (own && v == (ULONG_PTR)own) printf("text");
            else if (v == (ULONG_PTR)GetModuleHandleW(0)) printf("hinst");
            else if (v == (ULONG_PTR)tt) printf("tooltip");
            else if (v == (ULONG_PTR)r.left) printf("%u(left?)", (unsigned)v);
            else if (v < 0x10000) printf("%u", (unsigned)v);
            else if (v == (ULONG_PTR)0xFFFFFFFF || v == (ULONG_PTR)-1) printf("-1");
            else printf("ptr");
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf(" unreadable");
    }
    printf("\n");
}

static void tool_line(int k, const char *what) {
    const void *own;
    LRESULT a, b;
    printf("T%d %s: flags W %#x A %#x\n", k, what, flags_of(k, 1), flags_of(k, 0));
    printf("  hitW buffer ");
    own = hit(k, 1, 1, 0);
    if (own == bufw || (ULONG_PTR)own < 0x10000 || own == LPSTR_TEXTCALLBACKW) own = 0;
    printf("; again ");
    hit(k, 1, 1, own);
    printf("; NULL ");
    hit(k, 1, 0, own);
    printf("\n  hitA buffer ");
    hit(k, 0, 1, own);
    printf("; NULL ");
    hit(k, 0, 0, own);
    printf("\n  getW ");
    get(0, k, 0, 1, own);
    printf("; getA ");
    get(0, k, 0, 0, own);
    printf("; enumW ");
    get(1, k, k - 1, 1, own);
    printf("; enumA ");
    get(1, k, k - 1, 0, own);
    point(k);
    printf("; currentW ");
    get(2, k, 0, 1, own);
    printf("; currentA ");
    get(2, k, 0, 0, own);
    a = current_raw(1);
    b = current_raw(0);
    printf("\n  current(NULL) W ");
    print_answer(a);
    printf(" A ");
    print_answer(b);
    if ((ULONG_PTR)a >= 0x10000) {
        printf(", A %s W", a == b ? "same as" : "differs from");
        if (own) printf(", text at %+d", (int)((const BYTE *)own - (const BYTE *)a));
    }
    printf("\n");
    if ((ULONG_PTR)a >= 0x10000 && k <= 3) dump((const void *)a, k, own);
}

static void part1(void) {
    LRESULT prev = 0;
    const void *own, *own2;
    printf("part 1: lpszText given back\n");
    tt = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    SendMessageW(tt, TTM_SETDELAYTIME, TTDT_INITIAL, 5000);
    add(1, 1, 0, L"wide", 0);
    add(2, 0, 0, "ansi", 0);
    add(3, 0, 0, "ansi2", 1);
    add(4, 1, 0, LPSTR_TEXTCALLBACKW, 0);
    add(5, 0, 0, LPSTR_TEXTCALLBACKA, 1);
    add(6, 1, 0, MAKEINTRESOURCEW(101), 0);
    add(7, 0, 0, MAKEINTRESOURCEA(101), 1);
    add(8, 1, 0, 0, 0);
    add(9, 0, 0, 0, 1);
    add(10, 1, 0, L"", 0);
    add(11, 1, 0, L"w", 0);
    change(11, 0, 1, "seta");
    add(12, 0, 0, "a", 1);
    change(12, 1, 1, L"setw");
    add(13, 0, 0, "a", 1);
    change(13, 1, 0, L"updw");
    add(14, 1, 0, L"w", 0);
    change(14, 0, 0, "upda");
    add(15, 1, 0x200, L"flag", 0);
    add(16, 0, 0, "a", 1);
    change(16, 0, 0, LPSTR_TEXTCALLBACKA);
    add(17, 0, 0, "a", 1);
    change(17, 0, 1, LPSTR_TEXTCALLBACKA);
    add(18, 1, 0, L"w", 0);
    change(18, 1, 0, LPSTR_TEXTCALLBACKW);
    add(19, 0, 0, MAKEINTRESOURCEA(101), 1);
    change(19, 0, 0, "updr");
    {
        static const char *what[] = {"", "W 'wide'", "A 'ansi' (parent W)", "A 'ansi2' (parent A)", "W callback", "A callback (parent A)", "W resource 101", "A resource 101 (parent A)", "W NULL", "A NULL (parent A)", "W ''", "W 'w', SETTOOLINFOA 'seta'", "A 'a', SETTOOLINFOW 'setw'", "A 'a', UPDATETIPTEXTW 'updw'", "W 'w', UPDATETIPTEXTA 'upda'", "W 'flag' with flag 0x200", "A 'a', UPDATETIPTEXTA callback", "A 'a', SETTOOLINFOA callback", "W 'w', UPDATETIPTEXTW callback", "A resource, UPDATETIPTEXTA 'updr'"};
        for (int k = 1; k <= 19; k++) {
            tool_line(k, what[k]);
            prev = current_raw(1);
            away();
            printf("  away: current(NULL) ");
            print_answer(current_raw(1));
            printf("\n");
        }
    }
    (void)prev;

    printf("copy lifetime (T1):\n");
    point(1);
    own = hit(1, 1, 0, 0);
    printf("\n  current(NULL) twice: %s\n", current_raw(1) == current_raw(1) ? "same" : "differs");
    {
        LRESULT c1 = current_raw(1);
        point(2);
        printf("  current(NULL) on T2: %s T1's\n", current_raw(1) == c1 ? "same as" : "differs from");
        point(1);
    }
    change(1, 1, 0, L"wider text");
    printf("  UPDATETIPTEXTW 'wider text': hitW ");
    own2 = hit(1, 1, 0, own);
    printf("; old pointer now ");
    print_at(own);
    printf("\n");
    own = own2;
    change(1, 1, 0, L"wider text");
    printf("  same text again: hitW ");
    own2 = hit(1, 1, 0, own);
    printf("\n");
    own = own2;
    change(1, 0, 0, "wider text");
    printf("  same text through A: hitW ");
    own2 = hit(1, 1, 0, own);
    printf("; flags W %#x\n", flags_of(1, 1));
    own = own2;
    change(1, 1, 1, L"set");
    printf("  SETTOOLINFOW 'set': hitW ");
    own2 = hit(1, 1, 0, own);
    printf("; flags W %#x\n", flags_of(1, 1));
    own = own2;
    printf("  GETTOOLINFOW with a buffer leaves it: hitW ");
    {
        TTTOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = V2W;
        ti.hwnd = top;
        ti.uId = 1;
        ti.lpszText = bufw;
        SendMessageW(tt, TTM_GETTOOLINFOW, 0, (LPARAM)&ti);
    }
    hit(1, 1, 0, own);
    printf("\n");
    {
        TTTOOLINFOW ti;
        memset(&ti, 0, sizeof ti);
        ti.cbSize = V2W;
        ti.hwnd = top;
        ti.uId = 1;
        SendMessageW(tt, TTM_DELTOOLW, 0, (LPARAM)&ti);
    }
    printf("  DELTOOL: old pointer now ");
    print_at(own);
    printf("\n");
    away();
    DestroyWindow(tt);
}

/* Part 2. */
static void report(const char *step, LRESULT r) {
    RECT w;
    int shown = IsWindowVisible(tt);
    GetWindowRect(tt, &w);
    printf(" %s->%d", step, (int)r);
    if (shown) printf(" shown %d", (int)(w.right - w.left));
    else printf(" hidden");
    printf(";");
}

static LRESULT track(int on, UINT size, UINT_PTR id, int null) {
    TTTOOLINFOW ti;
    memset(&ti, 0, sizeof ti);
    ti.cbSize = size;
    ti.hwnd = top;
    ti.uId = id;
    return SendMessageW(tt, TTM_TRACKACTIVATE, on, null ? 0 : (LPARAM)&ti);
}

static void sequence(const char *ops) {
    char op[16];
    const char *p = ops;
    TTTOOLINFOW ti;
    int n;
    tt = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    for (int k = 5; k <= 6; k++) {
        memset(&ti, 0, sizeof ti);
        ti.cbSize = V2W;
        ti.uFlags = TTF_TRACK | TTF_ABSOLUTE;
        ti.hwnd = top;
        ti.uId = k;
        ti.lpszText = k == 5 ? L"bee" : L"longer sea";
        SendMessageW(tt, TTM_ADDTOOLW, 0, (LPARAM)&ti);
    }
    SendMessageW(tt, TTM_TRACKPOSITION, 0, MAKELPARAM(300, 300));
    printf("%s:", ops);
    log_notes = 1;
    while (sscanf(p, "%15s%n", op, &n) == 1) {
        LRESULT r = 0;
        p += n;
        if (!strcmp(op, "on5")) r = track(1, V2W, 5, 0);
        else if (!strcmp(op, "on6")) r = track(1, V2W, 6, 0);
        else if (!strcmp(op, "onX")) r = track(1, V3 + 4, 5, 0);
        else if (!strcmp(op, "on0")) r = track(1, 0, 5, 0);
        else if (!strcmp(op, "on99")) r = track(1, V2W, 99, 0);
        else if (!strcmp(op, "onN")) r = track(1, 0, 0, 1);
        else if (!strcmp(op, "off5")) r = track(0, V2W, 5, 0);
        else if (!strcmp(op, "off6")) r = track(0, V2W, 6, 0);
        else if (!strcmp(op, "offX")) r = track(0, V3 + 4, 5, 0);
        else if (!strcmp(op, "offN")) r = track(0, 0, 0, 1);
        else if (!strcmp(op, "pos")) r = SendMessageW(tt, TTM_TRACKPOSITION, 0, MAKELPARAM(320, 320));
        else if (!strcmp(op, "del5") || !strcmp(op, "del6")) {
            memset(&ti, 0, sizeof ti);
            ti.cbSize = V2W;
            ti.hwnd = top;
            ti.uId = op[3] - '0';
            r = SendMessageW(tt, TTM_DELTOOLW, 0, (LPARAM)&ti);
        } else if (!strcmp(op, "upd5")) {
            memset(&ti, 0, sizeof ti);
            ti.cbSize = V2W;
            ti.hwnd = top;
            ti.uId = 5;
            ti.lpszText = L"a much longer bee";
            r = SendMessageW(tt, TTM_UPDATETIPTEXTW, 0, (LPARAM)&ti);
        } else if (!strcmp(op, "act0")) r = SendMessageW(tt, TTM_ACTIVATE, 0, 0);
        else if (!strcmp(op, "act1")) r = SendMessageW(tt, TTM_ACTIVATE, 1, 0);
        spin(20);
        report(op, r);
    }
    log_notes = 0;
    printf("\n");
    DestroyWindow(tt);
}

static void part2(void) {
    static const char *seqs[] = {
        "on5 on6 off6 offN",
        "on5 on5 offN",
        "onX on5 offN on5 offN",
        "onX pos on5 offN",
        "onX offX on5 offN",
        "on99 on5 offN on5",
        "onN on5 offN on5",
        "on0 on5 offN on5",
        "on5 onX on6 offN on6 offN",
        "on5 on99 on6 offN",
        "on5 off6 offN",
        "on5 offX offN",
        "on5 off5 on6 offN",
        "on6 del6 on5 offN on5 offN",
        "on5 upd5 offN",
        "onX upd5 on5 offN",
        "on5 act0 on6 act1 on6 offN",
        "act0 on5 offN",
    };
    printf("part 2: TTM_TRACKACTIVATE\n");
    for (size_t i = 0; i < sizeof seqs / sizeof seqs[0]; i++)
        sequence(seqs[i]);
}

/* Part 3: the cbSize TTM_HITTEST gives back for a tool added with A, a
 * resource without its string, empty A and W strings, the empty W one
 * while a tip shows. */
static void hit_size(int k, int wide) {
    TTHITTESTINFOW h;
    RECT r = tool_rect(k);
    LRESULT res;
    fill();
    memset(&h, 0, sizeof h);
    h.hwnd = top;
    h.pt.x = (r.left + r.right) / 2;
    h.pt.y = (r.top + r.bottom) / 2;
    h.ti.cbSize = wide ? V2W : V2A;
    h.ti.lpszText = wide ? bufw : (LPWSTR)bufa;
    res = SendMessageW(tt, wide ? TTM_HITTESTW : TTM_HITTESTA, 0, (LPARAM)&h);
    printf(" hit%s %d", wide ? "W" : "A", (int)res);
    if (res) {
        printf(" id %d cbSize %u flags %#x ", (int)h.ti.uId, h.ti.cbSize, h.ti.uFlags);
        describe(h.ti.lpszText, wide ? (void *)bufw : (void *)bufa, 0);
    }
    printf(";");
}

static void part3(void) {
    static const char *what[] = {"", "A 'ansi' (parent W)", "W resource 999 (none)", "A '' (parent A)", "W ''", "A 'ansi' (parent A)"};
    printf("part 3: sizes, missing resources, empty strings\n");
    tt = CreateWindowExW(WS_EX_TOPMOST, TOOLTIPS_CLASSW, 0, WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, top, 0, 0, 0);
    SendMessageW(tt, TTM_SETDELAYTIME, TTDT_INITIAL, 10);
    add(1, 0, 0, "ansi", 0);
    add(2, 1, 0, MAKEINTRESOURCEW(999), 0);
    add(3, 0, 0, "", 1);
    add(4, 1, 0, L"", 0);
    add(5, 0, 0, "ansi", 1);
    for (int k = 1; k <= 5; k++) {
        printf("T%d %s: flags %#x;", k, what[k], flags_of(k, 1));
        hit_size(k, 1);
        hit_size(k, 0);
        printf("\n");
    }
    point(1);
    spin(400);
    printf("tip of T1 %s:", IsWindowVisible(tt) ? "shown" : "hidden");
    for (int k = 2; k <= 4; k++) {
        printf(" T%d", k);
        hit_size(k, 1);
    }
    printf("\n");
    away();
    DestroyWindow(tt);
}

static LRESULT CALLBACK top_proc(HWND h, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NOTIFYFORMAT && lp == NF_QUERY) return ansi_format ? NFR_ANSI : NFR_UNICODE;
    if (msg == WM_NOTIFY && tt && ((NMHDR *)lp)->hwndFrom == tt) {
        NMHDR *hdr = (NMHDR *)lp;
        if (hdr->code == TTN_GETDISPINFOW) {
            NMTTDISPINFOW *d = (NMTTDISPINFOW *)lp;
            asks++;
            wcscpy(d->szText, L"cbw");
            d->lpszText = d->szText;
        } else if (hdr->code == TTN_GETDISPINFOA) {
            NMTTDISPINFOA *d = (NMTTDISPINFOA *)lp;
            asks++;
            strcpy(d->szText, "cba");
            d->lpszText = d->szText;
        } else if (log_notes && hdr->code == TTN_SHOW) printf(" [show %d]", (int)hdr->idFrom);
        else if (log_notes && hdr->code == TTN_POP) printf(" [pop %d]", (int)hdr->idFrom);
        return 0;
    }
    if (msg == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcW(h, msg, wp, lp);
}

static DWORD WINAPI watchdog(LPVOID arg) {
    (void)arg;
    Sleep(240000);
    printf("watchdog\n");
    fflush(stdout);
    ExitProcess(3);
}

int wmain(void) {
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    WNDCLASSW wc = {0};
    CreateThread(0, 0, watchdog, 0, 0, 0);
    InitCommonControlsEx(&icc);
    wc.lpfnWndProc = top_proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.hCursor = LoadCursorW(0, IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"Tip1310";
    RegisterClassW(&wc);
    top = CreateWindowExW(WS_EX_TOPMOST, L"Tip1310", L"Tip1310", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 700, 300, 0, 0, 0, 0);
    SetForegroundWindow(top);
    printf("comctl32 %s, %d-bit\n",
#ifdef TB_V6
           "6",
#else
           "5",
#endif
           (int)(sizeof(void *) * 8));
    SetCursorPos(5, 5);
    spin(100);
    part1();
    part2();
    part3();
    printf("done\n");
    fflush(stdout);
    return 0;
}
