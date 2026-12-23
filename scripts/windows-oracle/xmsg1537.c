/* xmsg1537: what Windows copies for a message whose wParam or lParam points
 * at something when it is sent to a window of ANOTHER process (#1537, #1536).
 *
 *   xmsg1537.exe [CHILD_EXE]
 *
 * starts CHILD_EXE (default: itself; the other bitness's build for the
 * 32<->64-bit runs) with the argument `child`. The child makes a Unicode
 * (`pw`) and an ANSI (`pa`) window of a class of its own that log what each
 * probed message brings (a text's units, a structure's first 16 dwords,
 * whether the pointer is the sender's own value: `same`, or a copy: `other`)
 * and answer (an out text "Rply\xe9 1537", structures overwritten with
 * 5a5a00NN), and real controls (LISTBOX, owner-drawn ones without and with
 * LBS_HASSTRINGS, a multi-select one, COMBOBOX, an owner-drawn CBS one
 * without CBS_HASSTRINGS, EDIT, BUTTON, STATIC, SCROLLBAR, a list view).
 * The parent sends every probed message with SendMessageTimeoutW and
 * SendMessageTimeoutA to both plain windows, posts it to `pw`, then drives
 * the real controls (the child dumps their state with its own calls after
 * each group), and last reads a list view item with the VirtualAllocEx +
 * WriteProcessMemory trick.
 *
 * Build: cl /nologo /W3 /MT xmsg1537.c user32.lib gdi32.lib comctl32.lib shell32.lib
 */
#include <windows.h>
#include <commctrl.h>
#include <shellapi.h>
#include <shlobj.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>

#ifndef EM_SETCUEBANNER
#define EM_SETCUEBANNER 0x1501
#endif

enum { TIN, TOUT, TLEN, ST, TWO, VAL };

typedef struct {
    UINT msg;
    const char *name;
    int kind;
} Probe;

static const Probe probes[] = {
    {WM_SETTEXT, "WM_SETTEXT", TIN},
    {LB_ADDSTRING, "LB_ADDSTRING", TIN},
    {LB_INSERTSTRING, "LB_INSERTSTRING", TIN},
    {LB_FINDSTRING, "LB_FINDSTRING", TIN},
    {LB_FINDSTRINGEXACT, "LB_FINDSTRINGEXACT", TIN},
    {LB_SELECTSTRING, "LB_SELECTSTRING", TIN},
    {LB_DIR, "LB_DIR", TIN},
    {LB_ADDFILE, "LB_ADDFILE", TIN},
    {CB_ADDSTRING, "CB_ADDSTRING", TIN},
    {CB_INSERTSTRING, "CB_INSERTSTRING", TIN},
    {CB_FINDSTRING, "CB_FINDSTRING", TIN},
    {CB_FINDSTRINGEXACT, "CB_FINDSTRINGEXACT", TIN},
    {CB_SELECTSTRING, "CB_SELECTSTRING", TIN},
    {CB_DIR, "CB_DIR", TIN},
    {EM_REPLACESEL, "EM_REPLACESEL", TIN},
    {EM_SETCUEBANNER, "EM_SETCUEBANNER", TIN},
    {WM_SETTINGCHANGE, "WM_SETTINGCHANGE", TIN},
    {WM_GETTEXT, "WM_GETTEXT", TOUT},
    {WM_GETTEXTLENGTH, "WM_GETTEXTLENGTH", TLEN},
    {LB_GETTEXT, "LB_GETTEXT", TOUT},
    {LB_GETTEXTLEN, "LB_GETTEXTLEN", TLEN},
    {CB_GETLBTEXT, "CB_GETLBTEXT", TOUT},
    {CB_GETLBTEXTLEN, "CB_GETLBTEXTLEN", TLEN},
    {EM_GETLINE, "EM_GETLINE", TOUT},
    {WM_ASKCBFORMATNAME, "WM_ASKCBFORMATNAME", TOUT},
    {LB_GETITEMRECT, "LB_GETITEMRECT", ST},
    {LB_GETSELITEMS, "LB_GETSELITEMS", ST},
    {LB_SETTABSTOPS, "LB_SETTABSTOPS", ST},
    {CB_GETDROPPEDCONTROLRECT, "CB_GETDROPPEDCONTROLRECT", ST},
    {EM_GETRECT, "EM_GETRECT", ST},
    {EM_SETRECT, "EM_SETRECT", ST},
    {EM_SETRECTNP, "EM_SETRECTNP", ST},
    {EM_SETTABSTOPS, "EM_SETTABSTOPS", ST},
    {SBM_GETSCROLLINFO, "SBM_GETSCROLLINFO", ST},
    {SBM_SETSCROLLINFO, "SBM_SETSCROLLINFO", ST},
    {WM_GETMINMAXINFO, "WM_GETMINMAXINFO", ST},
    {WM_WINDOWPOSCHANGING, "WM_WINDOWPOSCHANGING", ST},
    {WM_WINDOWPOSCHANGED, "WM_WINDOWPOSCHANGED", ST},
    {WM_NCCALCSIZE, "WM_NCCALCSIZE", ST},
    {WM_STYLECHANGING, "WM_STYLECHANGING", ST},
    {WM_STYLECHANGED, "WM_STYLECHANGED", ST},
    {WM_HELP, "WM_HELP", ST},
    {WM_COPYDATA, "WM_COPYDATA", ST},
    {WM_MDICREATE, "WM_MDICREATE", ST},
    {WM_CREATE, "WM_CREATE", ST},
    {WM_NCCREATE, "WM_NCCREATE", ST},
    {WM_DRAWITEM, "WM_DRAWITEM", ST},
    {WM_MEASUREITEM, "WM_MEASUREITEM", ST},
    {WM_COMPAREITEM, "WM_COMPAREITEM", ST},
    {WM_DELETEITEM, "WM_DELETEITEM", ST},
    {EM_GETSEL, "EM_GETSEL", TWO},
    {SBM_GETRANGE, "SBM_GETRANGE", TWO},
    {WM_DROPFILES, "WM_DROPFILES", VAL},
    {WM_PAINT, "WM_PAINT", VAL},
    {WM_ERASEBKGND, "WM_ERASEBKGND", VAL},
    {LVM_GETITEMTEXTW, "LVM_GETITEMTEXTW", VAL},
    {TVM_GETITEMW, "TVM_GETITEMW", VAL},
    {TB_GETBUTTON, "TB_GETBUTTON", VAL},
};
#define PROBES ((int)(sizeof probes / sizeof *probes))

/* What the parent and the child share: the child's windows, and the values
 * the parent is sending (to tell a copy from the sender's own pointer). */
typedef struct {
    DWORD hwnd[32];
    DWORD child_pid;
    LONG child_x64;
    LONG armed;
    unsigned __int64 wp, lp;
    /* The sender's block (and second block) as it sent them. */
    DWORD block[64], block2[64];
} Shared;

enum { PW, PA, LBW, LBA, LBO, LBOS, LBM, CBW, CBA, CBO, EDW, EDA, BTN, STC, SB, LV, HOST, WINDOWS };
static const char *names[WINDOWS] = {"pw", "pa", "lbw", "lba", "lbo", "lbos", "lbm", "cbw", "cba", "cbo", "edw", "eda", "btn", "stc", "sb", "lv", "host"};

static Shared *shared;
static HANDLE out_lock;

static void say(const char *fmt, ...)
{
    va_list ap;
    WaitForSingleObject(out_lock, INFINITE);
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    fflush(stdout);
    ReleaseMutex(out_lock);
}

/* `n` units of a text, ASCII as it is, the rest as \xNN or \uNNNN, a zero
 * as \0 (all `n` when `all`, else up to the first zero). */
static void units(char *buf, size_t size, const void *p, BOOL wide, int n, BOOL all)
{
    size_t at = 0;
    buf[0] = 0;
    __try {
        for (int i = 0; i < n && at + 10 < size; i++) {
            unsigned u = wide ? ((const unsigned short *)p)[i] : ((const unsigned char *)p)[i];
            int k;
            if (!u && !all)
                break;
            if (u >= 0x20 && u < 0x7F && u != '\\') {
                buf[at++] = (char)u;
                buf[at] = 0;
                continue;
            }
            if (!u)
                k = _snprintf_s(buf + at, size - at, _TRUNCATE, "\\0");
            else
                k = _snprintf_s(buf + at, size - at, _TRUNCATE, wide ? "\\u%04x" : "\\x%02x", u);
            if (k > 0)
                at += (size_t)k;
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        _snprintf_s(buf, size, _TRUNCATE, "(not readable)");
    }
}

static int readable(const void *p)
{
    volatile int x = 0;
    __try {
        x = *(const volatile unsigned char *)p;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return 0;
    }
    return 1;
}

static const Probe *probe_of(UINT msg)
{
    for (int i = 0; i < PROBES; i++)
        if (probes[i].msg == msg)
            return &probes[i];
    return NULL;
}

/* Whether a value the window got is the one the sender gave (a 32-bit
 * receiver sees the low half of a 64-bit sender's). */
static const char *same(unsigned __int64 got, unsigned __int64 sent)
{
    if (sizeof(void *) == 4)
        return (DWORD)got == (DWORD)sent ? "same" : "other";
    return got == sent ? "same" : "other";
}

static const char reply_a[] = "Rply\xe9 1537";
static const wchar_t reply_w[] = L"Rply\x00e9 1537";

static void dump(int i);

/* ---------------- the child ---------------- */

/* `n` dwords, each read on its own (one past the copy's end may not be). */
static void dwords(char *buf, size_t size, const DWORD *d, int n)
{
    int at = 0;
    buf[0] = 0;
    for (int i = 0; i < n; i++) {
        DWORD v = 0;
        int ok = 1;
        __try {
            v = d[i];
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            ok = 0;
        }
        if (ok)
            at += _snprintf_s(buf + at, size - at, _TRUNCATE, i ? " %08lx" : "%08lx", v);
        else
            at += _snprintf_s(buf + at, size - at, _TRUNCATE, i ? " ????????" : "????????");
    }
}

/* Overwrite the dwords that are the sender's (`ref`): those the copy has
 * (past it is the receiver's own stack). */
static void overwrite(DWORD *d, int n, const DWORD *ref)
{
    for (int i = 0; i < n; i++) {
        __try {
            if (d[i] == ref[i])
                d[i] = 0x5A5A0000u + i;
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            return;
        }
    }
}

static LONG drop_round; /* round 1565, at the end */
static LRESULT drop_recv(const char *who, UINT m, WPARAM w);
static void drops_1565(void);

static LRESULT logrecv(const char *who, HWND h, UINT m, WPARAM w, LPARAM l, BOOL wide)
{
    if (m == WM_APP + 15 || (m == WM_DROPFILES && drop_round))
        return drop_recv(who, m, w);
    if (m == WM_APP + 7 && shared->armed) {
        dump((int)w);
        return 1;
    }
    const Probe *p = probe_of(m);
    if (!p || !shared->armed)
        return wide ? DefWindowProcW(h, m, w, l) : DefWindowProcA(h, m, w, l);
    char text[1200], t[400];
    DWORD send = InSendMessageEx(NULL);
    const char *lsame = same((unsigned __int64)l, shared->lp);
    const char *wsame = same((unsigned __int64)w, shared->wp);
    LRESULT result = 0;
    text[0] = 0;
    switch (p->kind) {
    case TIN:
        if (!l)
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=0");
        else {
            units(t, sizeof t, (void *)l, wide, 40, FALSE);
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=%s \"%s\"", lsame, t);
        }
        result = 0x31;
        break;
    case TLEN:
        _snprintf_s(text, sizeof text, _TRUNCATE, "lp=%Ix", l);
        result = 10;
        break;
    case TOUT: {
        int cap = m == EM_GETLINE ? -1 : (m == LB_GETTEXT || m == CB_GETLBTEXT) ? 11 : (int)w;
        if (!l || !strcmp(lsame, "same")) {
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=%s readable=%d", l ? lsame : "0", l ? readable((void *)l) : 0);
            break;
        }
        __try {
            if (m == EM_GETLINE)
                cap = *(WORD *)l;
            units(t, sizeof t, (void *)l, wide, 4, TRUE);
            int n = cap - 1 < 10 ? cap - 1 : 10;
            if (n < 0)
                n = 0;
            if (cap > 0) {
                if (wide) {
                    memcpy((void *)l, reply_w, n * 2);
                    ((wchar_t *)l)[n] = 0;
                } else {
                    memcpy((void *)l, reply_a, n);
                    ((char *)l)[n] = 0;
                }
            }
            result = n;
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=other cap=%d before=\"%s\"", cap, t);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=other (not writable)");
        }
        break;
    }
    case ST:
        if (!l) {
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=0");
            break;
        }
        if (!strcmp(lsame, "same")) {
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=same readable=%d", readable((void *)l));
            break;
        }
        __try {
            DWORD *d = (DWORD *)l;
            char inner[600];
            inner[0] = 0;
            if (m == WM_COPYDATA) {
                COPYDATASTRUCT *c = (COPYDATASTRUCT *)l;
                units(t, sizeof t, c->lpData, FALSE, 16, FALSE);
                _snprintf_s(inner, sizeof inner, _TRUNCATE, " data=\"%s\"", t);
            } else if (m == WM_MDICREATE) {
                char a[200], b[200];
                MDICREATESTRUCTW *c = (MDICREATESTRUCTW *)l;
                units(a, sizeof a, c->szClass, wide, 20, FALSE);
                units(b, sizeof b, c->szTitle, wide, 20, FALSE);
                _snprintf_s(inner, sizeof inner, _TRUNCATE, " class=\"%s\" title=\"%s\"", a, b);
            } else if (m == WM_CREATE || m == WM_NCCREATE) {
                char a[200], b[200];
                CREATESTRUCTW *c = (CREATESTRUCTW *)l;
                units(a, sizeof a, c->lpszName, wide, 20, FALSE);
                units(b, sizeof b, c->lpszClass, wide, 20, FALSE);
                _snprintf_s(inner, sizeof inner, _TRUNCATE, " name=\"%s\" class=\"%s\" params=%Ix", a, b, (ULONG_PTR)c->lpCreateParams);
            } else if (m == WM_NCCALCSIZE && w) {
                NCCALCSIZE_PARAMS *c = (NCCALCSIZE_PARAMS *)l;
                if (c->lppos && readable(c->lppos)) {
                    DWORD *q = (DWORD *)c->lppos;
                    _snprintf_s(inner, sizeof inner, _TRUNCATE, " pos=[%08lx %08lx %08lx %08lx %08lx %08lx %08lx %08lx %08lx %08lx]", q[0], q[1], q[2], q[3], q[4], q[5], q[6], q[7], q[8], q[9]);
                    overwrite(q, 10, shared->block2);
                } else
                    _snprintf_s(inner, sizeof inner, _TRUNCATE, " pos=%Ix not readable", (ULONG_PTR)c->lppos);
            }
            char dw[300];
            dwords(dw, sizeof dw, d, 16);
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=other [%s]%s", dw, inner);
            if (m != WM_COPYDATA && m != WM_MDICREATE && m != WM_CREATE && m != WM_NCCREATE && !(m == WM_NCCALCSIZE && w))
                overwrite(d, 16, shared->block);
            else if (m == WM_NCCALCSIZE)
                overwrite(d, 12, shared->block);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            _snprintf_s(text, sizeof text, _TRUNCATE, "lp=other (not readable)");
        }
        result = 0x77;
        break;
    case TWO: {
        char a[80], b[80];
        _snprintf_s(a, sizeof a, _TRUNCATE, "%s", wsame);
        _snprintf_s(b, sizeof b, _TRUNCATE, "%s", lsame);
        if (w && !strcmp(wsame, "other") && readable((void *)w)) {
            _snprintf_s(a, sizeof a, _TRUNCATE, "other %08lx", *(DWORD *)w);
            *(DWORD *)w = 0x5A5A0001;
        }
        if (l && !strcmp(lsame, "other") && readable((void *)l)) {
            _snprintf_s(b, sizeof b, _TRUNCATE, "other %08lx", *(DWORD *)l);
            *(DWORD *)l = 0x5A5A0002;
        }
        _snprintf_s(text, sizeof text, _TRUNCATE, "wp=%s lp=%s", w ? a : "0", l ? b : "0");
        result = 0x77;
        break;
    }
    case VAL:
        _snprintf_s(text, sizeof text, _TRUNCATE, "wp=%s lp=%s readable=%d", wsame, lsame, l ? readable((void *)l) : 0);
        if (m == WM_DROPFILES) {
            UINT n = DragQueryFileW((HDROP)w, 0xFFFFFFFF, NULL, 0);
            _snprintf_s(t, sizeof t, _TRUNCATE, " files=%u", n);
            strcat_s(text, sizeof text, t);
        } else if (m == WM_PAINT || m == WM_ERASEBKGND) {
            _snprintf_s(t, sizeof t, _TRUNCATE, " objtype=%lu", GetObjectType((HGDIOBJ)w));
            strcat_s(text, sizeof text, t);
        }
        result = 0x55;
        break;
    }
    if (p->kind != TWO && p->kind != VAL) {
        char wv[40];
        _snprintf_s(wv, sizeof wv, _TRUNCATE, " wp=%Ix", w);
        strcat_s(text, sizeof text, wv);
    }
    say("  %s got %s %s send=%#lx\n", who, p->name, text, send);
    return result;
}

static LRESULT CALLBACK proc_w(HWND h, UINT m, WPARAM w, LPARAM l) { return logrecv("pw", h, m, w, l, TRUE); }
static LRESULT CALLBACK proc_a(HWND h, UINT m, WPARAM w, LPARAM l) { return logrecv("pa", h, m, w, l, FALSE); }

static HWND child_windows[WINDOWS];

static void dump(int i)
{
    HWND h = child_windows[i];
    char t[400];
    wchar_t buf[200];
    if (i >= LBW && i <= LBM) {
        LRESULT n = SendMessageW(h, LB_GETCOUNT, 0, 0);
        say("  dump %s count=%Id sel=%Id\n", names[i], n, SendMessageW(h, LB_GETCURSEL, 0, 0));
        for (int k = 0; k < n && k < 12; k++) {
            if (i == LBO) {
                say("    %d data=%Ix\n", k, (ULONG_PTR)SendMessageW(h, LB_GETITEMDATA, k, 0));
                continue;
            }
            buf[0] = 0;
            SendMessageW(h, LB_GETTEXT, k, (LPARAM)buf);
            units(t, sizeof t, buf, TRUE, 60, FALSE);
            say("    %d \"%s\"\n", k, t);
        }
    } else if (i >= CBW && i <= CBO) {
        LRESULT n = SendMessageW(h, CB_GETCOUNT, 0, 0);
        buf[0] = 0;
        GetWindowTextW(h, buf, 200);
        units(t, sizeof t, buf, TRUE, 60, FALSE);
        say("  dump %s count=%Id sel=%Id text=\"%s\"\n", names[i], n, SendMessageW(h, CB_GETCURSEL, 0, 0), t);
        for (int k = 0; k < n && k < 12; k++) {
            if (i == CBO) {
                say("    %d data=%Ix\n", k, (ULONG_PTR)SendMessageW(h, CB_GETITEMDATA, k, 0));
                continue;
            }
            buf[0] = 0;
            SendMessageW(h, CB_GETLBTEXT, k, (LPARAM)buf);
            units(t, sizeof t, buf, TRUE, 60, FALSE);
            say("    %d \"%s\"\n", k, t);
        }
    } else if (i == SB) {
        SCROLLINFO si = {sizeof si, SIF_ALL};
        GetScrollInfo(h, SB_CTL, &si);
        say("  dump sb min=%d max=%d page=%u pos=%d\n", si.nMin, si.nMax, si.nPage, si.nPos);
    } else {
        DWORD s = 0, e = 0;
        buf[0] = 0;
        GetWindowTextW(h, buf, 200);
        units(t, sizeof t, buf, TRUE, 80, FALSE);
        if (i == EDW || i == EDA) {
            RECT r;
            SendMessageW(h, EM_GETSEL, (WPARAM)&s, (LPARAM)&e);
            SendMessageW(h, EM_GETRECT, 0, (LPARAM)&r);
            say("  dump %s text=\"%s\" sel=%lu..%lu rect=%ld %ld %ld %ld\n", names[i], t, s, e, r.left, r.top, r.right, r.bottom);
        } else
            say("  dump %s text=\"%s\"\n", names[i], t);
    }
}

static void r67_make(int in_child);
static void r67_round(void);
static void r89_round(void);
static void r85_round(void);

static int child(void)
{
    out_lock = CreateMutexW(NULL, FALSE, L"Local\\x1537out");
    HANDLE map = OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, L"Local\\x1537map");
    shared = (Shared *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(Shared));
    HANDLE go = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"Local\\x1537ready");
    HANDLE end = OpenEventW(EVENT_ALL_ACCESS, FALSE, L"Local\\x1537stop");
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES};
    InitCommonControlsEx(&icc);
    HINSTANCE inst = GetModuleHandleW(NULL);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc_w;
    wc.hInstance = inst;
    wc.lpszClassName = L"x1537w";
    RegisterClassW(&wc);
    WNDCLASSA wca = {0};
    wca.lpfnWndProc = proc_a;
    wca.hInstance = inst;
    wca.lpszClassName = "x1537a";
    RegisterClassA(&wca);
    WNDCLASSW hc = {0};
    hc.lpfnWndProc = DefWindowProcW;
    hc.hInstance = inst;
    hc.lpszClassName = L"x1537h";
    RegisterClassW(&hc);
    HWND *w = child_windows;
    w[PW] = CreateWindowExW(0, L"x1537w", L"pw", WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, NULL, NULL, inst, NULL);
    w[PA] = CreateWindowExA(0, "x1537a", "pa", WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, NULL, NULL, inst, NULL);
    w[HOST] = CreateWindowExW(0, L"x1537h", L"host", WS_OVERLAPPEDWINDOW, 0, 0, 600, 600, NULL, NULL, inst, NULL);
    HWND host = w[HOST];
    DWORD cs = WS_CHILD | WS_VISIBLE;
    w[LBW] = CreateWindowExW(0, L"LISTBOX", NULL, cs | WS_VSCROLL | LBS_NOTIFY | LBS_USETABSTOPS, 0, 0, 200, 100, host, (HMENU)2, inst, NULL);
    w[LBA] = CreateWindowExA(0, "LISTBOX", NULL, cs | WS_VSCROLL | LBS_NOTIFY | LBS_USETABSTOPS, 0, 0, 200, 100, host, (HMENU)3, inst, NULL);
    w[LBO] = CreateWindowExW(0, L"LISTBOX", NULL, cs | LBS_OWNERDRAWFIXED, 0, 0, 200, 100, host, (HMENU)4, inst, NULL);
    w[LBOS] = CreateWindowExW(0, L"LISTBOX", NULL, cs | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS, 0, 0, 200, 100, host, (HMENU)5, inst, NULL);
    w[LBM] = CreateWindowExW(0, L"LISTBOX", NULL, cs | LBS_EXTENDEDSEL, 0, 0, 200, 100, host, (HMENU)6, inst, NULL);
    w[CBW] = CreateWindowExW(0, L"COMBOBOX", NULL, cs | CBS_DROPDOWN, 0, 0, 200, 200, host, (HMENU)7, inst, NULL);
    w[CBA] = CreateWindowExA(0, "COMBOBOX", NULL, cs | CBS_DROPDOWN, 0, 0, 200, 200, host, (HMENU)8, inst, NULL);
    w[CBO] = CreateWindowExW(0, L"COMBOBOX", NULL, cs | CBS_DROPDOWNLIST | CBS_OWNERDRAWFIXED, 0, 0, 200, 200, host, (HMENU)9, inst, NULL);
    w[EDW] = CreateWindowExW(0, L"EDIT", NULL, cs | ES_MULTILINE | ES_AUTOVSCROLL, 0, 0, 200, 100, host, (HMENU)10, inst, NULL);
    w[EDA] = CreateWindowExA(0, "EDIT", NULL, cs | ES_MULTILINE | ES_AUTOVSCROLL, 0, 0, 200, 100, host, (HMENU)11, inst, NULL);
    w[BTN] = CreateWindowExW(0, L"BUTTON", L"button", cs | BS_PUSHBUTTON, 0, 0, 100, 30, host, (HMENU)12, inst, NULL);
    w[STC] = CreateWindowExA(0, "STATIC", "static", cs, 0, 0, 100, 30, host, (HMENU)13, inst, NULL);
    w[SB] = CreateWindowExW(0, L"SCROLLBAR", NULL, cs | SBS_HORZ, 0, 0, 200, 20, host, (HMENU)14, inst, NULL);
    w[LV] = CreateWindowExW(0, WC_LISTVIEWW, NULL, cs | LVS_REPORT, 0, 0, 300, 200, host, (HMENU)15, inst, NULL);
    LVCOLUMNW col = {LVCF_TEXT | LVCF_WIDTH, 0, 100, (wchar_t *)L"Name"};
    SendMessageW(w[LV], LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
    LVITEMW it = {LVIF_TEXT, 0, 0, 0, 0, (wchar_t *)L"First\x00e9 item"};
    SendMessageW(w[LV], LVM_INSERTITEMW, 0, (LPARAM)&it);
    it.iItem = 1;
    it.pszText = (wchar_t *)L"Second";
    SendMessageW(w[LV], LVM_INSERTITEMW, 0, (LPARAM)&it);
    for (int k = 0; k < 3; k++)
        SendMessageW(w[LBM], LB_ADDSTRING, 0, (LPARAM)L"multi");
    SendMessageW(w[LBM], LB_SETSEL, TRUE, 0);
    SendMessageW(w[LBM], LB_SETSEL, TRUE, 2);
    for (int i = 0; i < WINDOWS; i++)
        shared->hwnd[i] = (DWORD)(ULONG_PTR)w[i];
    r67_make(1);
    shared->child_pid = GetCurrentProcessId();
    shared->child_x64 = sizeof(void *) == 8;
    SetEvent(go);
    while (WaitForSingleObject(end, 0) == WAIT_TIMEOUT) {
        MsgWaitForMultipleObjects(1, &end, FALSE, 50, QS_ALLINPUT);
        MSG m;
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    return 0;
}

/* ---------------- the parent ---------------- */

static unsigned char *mem;  /* the sender's data, VirtualAlloc'd */
#define TEXT_A (mem + 0x000)
#define TEXT_W (mem + 0x100)
#define TEXT2_A (mem + 0x200)
#define TEXT2_W (mem + 0x280)
#define OUTBUF (mem + 0x400)
#define BLOCK (mem + 0x800)
#define BLOCK2 (mem + 0xA00)
#define WBUF (mem + 0xC00)

static HDC hdc;
static HGLOBAL hdrop;

static void fill_block(void)
{
    DWORD *d = (DWORD *)BLOCK, *e = (DWORD *)BLOCK2;
    for (int i = 0; i < 64; i++) {
        d[i] = 0x11110000u + i;
        e[i] = 0x22220000u + i;
    }
}

static void set_text(const char *a, const wchar_t *wtext, BOOL second)
{
    strcpy_s((char *)(second ? TEXT2_A : TEXT_A), 0x80, a);
    wcscpy_s((wchar_t *)(second ? TEXT2_W : TEXT_W), 0x40, wtext);
}

/* wParam and lParam of probe `p` from a W or an A sender (to a plain
 * window: `plain`), the data made afresh. */
static void params(const Probe *p, BOOL wide, WPARAM *wp, LPARAM *lp)
{
    LPARAM text = wide ? (LPARAM)TEXT_W : (LPARAM)TEXT_A;
    fill_block();
    memset(OUTBUF, 'Z', 0x200);
    *(DWORD *)WBUF = 0x33330000;
    *wp = 0;
    *lp = (LPARAM)BLOCK;
    switch (p->kind) {
    case TIN:
        *lp = text;
        if (p->msg == LB_FINDSTRING || p->msg == LB_FINDSTRINGEXACT || p->msg == LB_SELECTSTRING || p->msg == CB_FINDSTRING
            || p->msg == CB_FINDSTRINGEXACT || p->msg == CB_SELECTSTRING)
            *wp = (WPARAM)-1;
        if (p->msg == LB_DIR || p->msg == CB_DIR)
            *wp = DDL_READWRITE;
        if (p->msg == EM_REPLACESEL || p->msg == EM_SETCUEBANNER)
            *wp = 1;
        return;
    case TLEN:
        *lp = 0;
        return;
    case TOUT:
        *lp = (LPARAM)OUTBUF;
        if (p->msg == WM_GETTEXT || p->msg == WM_ASKCBFORMATNAME)
            *wp = 20;
        if (p->msg == EM_GETLINE)
            *(WORD *)OUTBUF = 20;
        return;
    case TWO:
        *wp = (WPARAM)WBUF;
        *lp = (LPARAM)(BLOCK);
        return;
    case VAL:
        *lp = (LPARAM)BLOCK;
        if (p->msg == WM_DROPFILES)
            *wp = (WPARAM)hdrop, *lp = 0;
        if (p->msg == WM_PAINT || p->msg == WM_ERASEBKGND)
            *wp = (WPARAM)hdc, *lp = 0;
        return;
    }
    /* Structures. */
    switch (p->msg) {
    case LB_GETITEMRECT:
        *wp = 0;
        break;
    case LB_GETSELITEMS:
        *wp = 4;
        break;
    case LB_SETTABSTOPS:
    case EM_SETTABSTOPS:
        *wp = 2;
        ((DWORD *)BLOCK)[0] = 40;
        ((DWORD *)BLOCK)[1] = 80;
        break;
    case EM_SETRECT:
    case EM_SETRECTNP: {
        RECT *r = (RECT *)BLOCK;
        r->left = 3, r->top = 4, r->right = 150, r->bottom = 90;
        break;
    }
    case SBM_GETSCROLLINFO: {
        SCROLLINFO *s = (SCROLLINFO *)BLOCK;
        s->cbSize = sizeof *s;
        s->fMask = SIF_ALL;
        break;
    }
    case SBM_SETSCROLLINFO: {
        SCROLLINFO *s = (SCROLLINFO *)BLOCK;
        s->cbSize = sizeof *s;
        s->fMask = SIF_ALL;
        s->nMin = 0, s->nMax = 50, s->nPage = 10, s->nPos = 7;
        *wp = TRUE;
        break;
    }
    case WM_NCCALCSIZE:
        ((NCCALCSIZE_PARAMS *)BLOCK)->lppos = (WINDOWPOS *)BLOCK2;
        *wp = TRUE;
        break;
    case WM_STYLECHANGING:
    case WM_STYLECHANGED:
        *wp = (WPARAM)GWL_STYLE;
        break;
    case WM_HELP:
        ((HELPINFO *)BLOCK)->cbSize = sizeof(HELPINFO);
        break;
    case WM_COPYDATA: {
        COPYDATASTRUCT *c = (COPYDATASTRUCT *)BLOCK;
        c->dwData = 0x1537;
        c->cbData = 6;
        c->lpData = TEXT2_A;
        strcpy_s((char *)TEXT2_A, 0x80, "hello");
        break;
    }
    case WM_MDICREATE: {
        MDICREATESTRUCTW *c = (MDICREATESTRUCTW *)BLOCK;
        set_text("mdicls", L"mdicls", FALSE);
        set_text("mdititle", L"mditit", TRUE);
        c->szClass = wide ? (LPCWSTR)TEXT_W : (LPCWSTR)TEXT_A;
        c->szTitle = wide ? (LPCWSTR)TEXT2_W : (LPCWSTR)TEXT2_A;
        break;
    }
    case WM_CREATE:
    case WM_NCCREATE: {
        CREATESTRUCTW *c = (CREATESTRUCTW *)BLOCK;
        set_text("crname", L"crname", FALSE);
        set_text("crcls", L"crcls", TRUE);
        c->lpszName = wide ? (LPCWSTR)TEXT_W : (LPCWSTR)TEXT_A;
        c->lpszClass = wide ? (LPCWSTR)TEXT2_W : (LPCWSTR)TEXT2_A;
        break;
    }
    }
}

/* A text in the sender's VirtualAlloc'd memory (a static string of the
 * same program can be at the same address in the child). */
static LPARAM str_a(const char *s)
{
    strcpy_s((char *)TEXT2_A, 0x80, s);
    return (LPARAM)TEXT2_A;
}

static LPARAM str_w(const wchar_t *s)
{
    wcscpy_s((wchar_t *)TEXT2_W, 0x80, s);
    return (LPARAM)TEXT2_W;
}

static void restore_texts(void)
{
    strcpy_s((char *)TEXT_A, 0x80, "Item\xe9 1537");
    wcscpy_s((wchar_t *)TEXT_W, 0x80, L"Item\x00e9 1537");
}

/* Send `msg` (wParam `wp`, lParam `lp`) from the W or the A function to
 * window `target` and say what came of it, and what the sender's data is
 * afterwards. */
static void xsend(const Probe *p, int target, BOOL wide, WPARAM wp, LPARAM lp)
{
    HWND h = (HWND)(ULONG_PTR)shared->hwnd[target];
    char t[600];
    DWORD_PTR res = 0;
    shared->wp = (unsigned __int64)wp;
    shared->lp = (unsigned __int64)lp;
    memcpy(shared->block, BLOCK, sizeof shared->block);
    memcpy(shared->block2, BLOCK2, sizeof shared->block2);
    SetLastError(0);
    LRESULT ok = wide ? SendMessageTimeoutW(h, p->msg, wp, lp, SMTO_NORMAL, 5000, &res) : SendMessageTimeoutA(h, p->msg, wp, lp, SMTO_NORMAL, 5000, &res);
    DWORD err = GetLastError();
    t[0] = 0;
    if (p->kind == TOUT && lp == (LPARAM)OUTBUF) {
        char u[400];
        units(u, sizeof u, OUTBUF, wide, 14, TRUE);
        _snprintf_s(t, sizeof t, _TRUNCATE, " out=\"%s\"", u);
    } else if ((p->kind == ST || p->kind == TWO) && lp == (LPARAM)BLOCK) {
        DWORD *d = (DWORD *)BLOCK;
        int at = _snprintf_s(t, sizeof t, _TRUNCATE, " after=[");
        for (int i = 0; i < 16; i++)
            at += _snprintf_s(t + at, sizeof t - at, _TRUNCATE, i ? " %08lx" : "%08lx", d[i]);
        at += _snprintf_s(t + at, sizeof t - at, _TRUNCATE, "]");
        if (p->kind == TWO)
            _snprintf_s(t + at, sizeof t - at, _TRUNCATE, " wbuf=%08lx", *(DWORD *)WBUF);
        if (p->msg == WM_NCCALCSIZE && wp)
            _snprintf_s(t + at, sizeof t - at, _TRUNCATE, " pos=[%08lx %08lx %08lx]", ((DWORD *)BLOCK2)[0], ((DWORD *)BLOCK2)[1], ((DWORD *)BLOCK2)[2]);
    }
    char lv[40], wv[40];
    if ((unsigned char *)lp >= mem && (unsigned char *)lp < mem + 0x10000)
        _snprintf_s(lv, sizeof lv, _TRUNCATE, "ptr");
    else
        _snprintf_s(lv, sizeof lv, _TRUNCATE, "%Ix", lp);
    if ((unsigned char *)wp >= mem && (unsigned char *)wp < mem + 0x10000)
        _snprintf_s(wv, sizeof wv, _TRUNCATE, "ptr");
    else if (p->msg == WM_DROPFILES || p->msg == WM_PAINT || p->msg == WM_ERASEBKGND)
        _snprintf_s(wv, sizeof wv, _TRUNCATE, "handle");
    else
        _snprintf_s(wv, sizeof wv, _TRUNCATE, "%Ix", wp);
    say("send %s to %s by %s wp=%s lp=%s: ok=%Id res=%Id err=%lu%s\n", p->name, names[target], wide ? "W" : "A", wv, lv, ok, (LONG_PTR)res, err, t);
}

static void send_std(const Probe *p, int target, BOOL wide)
{
    WPARAM wp;
    LPARAM lp;
    restore_texts();
    params(p, wide, &wp, &lp);
    xsend(p, target, wide, wp, lp);
}

static void send_with(UINT msg, int target, BOOL wide, WPARAM wp, LPARAM lp)
{
    const Probe *p = probe_of(msg);
    restore_texts();
    fill_block();
    memset(OUTBUF, 'Z', 0x200);
    if (msg == EM_GETLINE)
        *(WORD *)OUTBUF = 20;
    *(DWORD *)WBUF = 0x33330000;
    xsend(p, target, wide, wp, lp);
}

static void dump_child(int i)
{
    DWORD_PTR res;
    shared->wp = shared->lp = 0;
    SendMessageTimeoutW((HWND)(ULONG_PTR)shared->hwnd[PW], WM_APP + 7, (WPARAM)i, 0, SMTO_NORMAL, 5000, &res);
}

static const Probe *P(UINT msg) { return probe_of(msg); }

static void text_in(UINT msg, int target, BOOL wide, WPARAM wp)
{
    restore_texts();
    send_with(msg, target, wide, wp, wide ? (LPARAM)TEXT_W : (LPARAM)TEXT_A);
}

static void controls(void)
{
    LPARAM outb = (LPARAM)OUTBUF, blk = (LPARAM)BLOCK;
    say("-- list boxes\n");
    int lists[] = {LBW, LBA, LBOS};
    for (int k = 0; k < 3; k++) {
        int t = lists[k];
        for (int wide = 1; wide >= 0; wide--) {
            text_in(LB_ADDSTRING, t, wide, 0);
            text_in(LB_INSERTSTRING, t, wide, 0);
        }
        text_in(LB_FINDSTRING, t, TRUE, (WPARAM)-1);
        text_in(LB_FINDSTRING, t, FALSE, (WPARAM)-1);
        text_in(LB_FINDSTRINGEXACT, t, TRUE, (WPARAM)-1);
        text_in(LB_FINDSTRINGEXACT, t, FALSE, (WPARAM)-1);
        text_in(LB_SELECTSTRING, t, TRUE, (WPARAM)-1);
        text_in(LB_SELECTSTRING, t, FALSE, 1);
        for (int wide = 1; wide >= 0; wide--) {
            if (wide) {
                send_with(LB_DIR, t, TRUE, DDL_READWRITE, str_w(L"bin\\*.exe"));
                send_with(LB_ADDFILE, t, TRUE, 0, str_w(L"a1537.txt"));
            } else {
                send_with(LB_DIR, t, FALSE, DDL_READWRITE, str_a("bin\\*.exe"));
                send_with(LB_ADDFILE, t, FALSE, 0, str_a("b1537.txt"));
            }
        }
        dump_child(t);
        for (int wide = 1; wide >= 0; wide--) {
            send_with(LB_GETTEXTLEN, t, wide, 1, 0);
            send_with(LB_GETTEXT, t, wide, 1, outb);
            send_with(LB_GETITEMRECT, t, wide, 1, blk);
            send_with(LB_SETTABSTOPS, t, wide, 0, 0);
        }
    }
    say("-- owner-drawn list box without LBS_HASSTRINGS\n");
    for (int wide = 1; wide >= 0; wide--) {
        text_in(LB_ADDSTRING, LBO, wide, 0);
        send_with(LB_ADDSTRING, LBO, wide, 0, (LPARAM)0x12345678);
        send_with(LB_INSERTSTRING, LBO, wide, 0, (LPARAM)0x1234);
    }
    send_with(LB_FINDSTRING, LBO, TRUE, (WPARAM)-1, (LPARAM)0x12345678);
    send_with(LB_FINDSTRINGEXACT, LBO, TRUE, (WPARAM)-1, (LPARAM)0x1234);
    send_with(LB_SELECTSTRING, LBO, FALSE, (WPARAM)-1, (LPARAM)0x12345678);
    text_in(LB_FINDSTRINGEXACT, LBO, TRUE, (WPARAM)-1);
    send_with(LB_GETTEXTLEN, LBO, TRUE, 1, 0);
    send_with(LB_GETTEXT, LBO, TRUE, 1, outb);
    send_with(LB_GETTEXT, LBO, FALSE, 1, outb);
    dump_child(LBO);
    say("-- multi-select list box\n");
    for (int wide = 1; wide >= 0; wide--) {
        send_with(LB_GETSELITEMS, LBM, wide, 4, blk);
        send_with(LB_GETSELITEMS, LBM, wide, 1, blk);
    }
    {
        /* LB_SETTABSTOPS with stops, then the stops' effect is not
         * visible; its result is. */
        fill_block();
        ((DWORD *)BLOCK)[0] = 40;
        ((DWORD *)BLOCK)[1] = 80;
        shared->wp = 2, shared->lp = (unsigned __int64)blk;
        DWORD_PTR res = 0;
        SetLastError(0);
        LRESULT ok = SendMessageTimeoutW((HWND)(ULONG_PTR)shared->hwnd[LBW], LB_SETTABSTOPS, 2, blk, SMTO_NORMAL, 5000, &res);
        say("send LB_SETTABSTOPS 40 80 to lbw by W: ok=%Id res=%Id err=%lu\n", ok, (LONG_PTR)res, GetLastError());
    }

    say("-- combo boxes\n");
    int combos[] = {CBW, CBA};
    for (int k = 0; k < 2; k++) {
        int t = combos[k];
        for (int wide = 1; wide >= 0; wide--) {
            text_in(CB_ADDSTRING, t, wide, 0);
            text_in(CB_INSERTSTRING, t, wide, 0);
        }
        text_in(CB_FINDSTRING, t, TRUE, (WPARAM)-1);
        text_in(CB_FINDSTRING, t, FALSE, (WPARAM)-1);
        text_in(CB_FINDSTRINGEXACT, t, TRUE, (WPARAM)-1);
        text_in(CB_FINDSTRINGEXACT, t, FALSE, (WPARAM)-1);
        text_in(CB_SELECTSTRING, t, TRUE, (WPARAM)-1);
        text_in(CB_SELECTSTRING, t, FALSE, 1);
        send_with(CB_DIR, t, TRUE, DDL_READWRITE, str_w(L"bin\\*.exe"));
        send_with(CB_DIR, t, FALSE, DDL_READWRITE, str_a("bin\\*.exe"));
        dump_child(t);
        for (int wide = 1; wide >= 0; wide--) {
            send_with(CB_GETLBTEXTLEN, t, wide, 1, 0);
            send_with(CB_GETLBTEXT, t, wide, 1, outb);
            send_with(WM_GETTEXTLENGTH, t, wide, 0, 0);
            send_with(WM_GETTEXT, t, wide, 20, outb);
            send_with(WM_GETTEXT, t, wide, 5, outb);
            send_with(CB_GETDROPPEDCONTROLRECT, t, wide, 0, blk);
        }
    }
    say("-- owner-drawn combo box without CBS_HASSTRINGS\n");
    for (int wide = 1; wide >= 0; wide--) {
        text_in(CB_ADDSTRING, CBO, wide, 0);
        send_with(CB_ADDSTRING, CBO, wide, 0, (LPARAM)0x12345678);
        send_with(CB_INSERTSTRING, CBO, wide, 0, (LPARAM)0x1234);
    }
    send_with(CB_FINDSTRINGEXACT, CBO, TRUE, (WPARAM)-1, (LPARAM)0x12345678);
    send_with(CB_SELECTSTRING, CBO, FALSE, (WPARAM)-1, (LPARAM)0x1234);
    send_with(CB_GETLBTEXT, CBO, TRUE, 1, outb);
    dump_child(CBO);

    say("-- edits\n");
    int edits[] = {EDW, EDA};
    for (int k = 0; k < 2; k++) {
        int t = edits[k];
        for (int wide = 1; wide >= 0; wide--) {
            if (wide)
                send_with(WM_SETTEXT, t, TRUE, 0, str_w(L"Line one\r\nItem\x00e9 1537"));
            else {
                send_with(WM_SETTEXT, t, FALSE, 0, str_a("Line one\r\nItem\xe9 1537"));
            }
            text_in(EM_REPLACESEL, t, wide, 1);
            dump_child(t);
            send_with(WM_GETTEXTLENGTH, t, wide, 0, 0);
            send_with(WM_GETTEXT, t, wide, 20, outb);
            send_with(EM_GETLINE, t, wide, 1, outb);
            send_with(EM_GETLINE, t, wide, 0, outb);
            send_with(EM_GETSEL, t, wide, (WPARAM)WBUF, blk);
            send_with(EM_GETSEL, t, wide, 0, blk);
            send_with(EM_GETRECT, t, wide, 0, blk);
            fill_block();
        }
        {
            RECT *r = (RECT *)BLOCK;
            DWORD_PTR res = 0;
            r->left = 3, r->top = 4, r->right = 150, r->bottom = 90;
            shared->lp = (unsigned __int64)blk;
            SendMessageTimeoutW((HWND)(ULONG_PTR)shared->hwnd[t], EM_SETRECTNP, 0, blk, SMTO_NORMAL, 5000, &res);
            dump_child(t);
            r->left = 5, r->top = 6, r->right = 160, r->bottom = 95;
            SendMessageTimeoutA((HWND)(ULONG_PTR)shared->hwnd[t], EM_SETRECT, 0, blk, SMTO_NORMAL, 5000, &res);
            dump_child(t);
            ((DWORD *)BLOCK)[0] = 40;
            SetLastError(0);
            LRESULT ok = SendMessageTimeoutW((HWND)(ULONG_PTR)shared->hwnd[t], EM_SETTABSTOPS, 1, blk, SMTO_NORMAL, 5000, &res);
            say("send EM_SETTABSTOPS 40 to %s by W: ok=%Id res=%Id err=%lu\n", names[t], ok, (LONG_PTR)res, GetLastError());
        }
    }

    say("-- button, static\n");
    int texts[] = {BTN, STC};
    for (int k = 0; k < 2; k++) {
        int t = texts[k];
        for (int wide = 1; wide >= 0; wide--) {
            text_in(WM_SETTEXT, t, wide, 0);
            dump_child(t);
            send_with(WM_GETTEXTLENGTH, t, wide, 0, 0);
            send_with(WM_GETTEXT, t, wide, 20, outb);
            send_with(WM_GETTEXT, t, wide, 3, outb);
        }
    }

    say("-- scroll bar\n");
    for (int wide = 1; wide >= 0; wide--) {
        fill_block();
        SCROLLINFO *s = (SCROLLINFO *)BLOCK;
        s->cbSize = sizeof *s;
        s->fMask = SIF_ALL;
        s->nMin = 0, s->nMax = wide ? 50 : 60, s->nPage = 10, s->nPos = wide ? 7 : 9;
        xsend(P(SBM_SETSCROLLINFO), SB, wide, TRUE, blk);
        dump_child(SB);
        fill_block();
        s->cbSize = sizeof *s;
        s->fMask = SIF_ALL;
        xsend(P(SBM_GETSCROLLINFO), SB, wide, 0, blk);
        fill_block();
        *(DWORD *)WBUF = 0x33330000;
        xsend(P(SBM_GETRANGE), SB, wide, (WPARAM)WBUF, blk);
    }
}

/* The list view's first item read the way automation tools do: an LVITEM
 * and a text buffer made in the child with VirtualAllocEx. */
static void list_view_trick(void)
{
    HWND lv = (HWND)(ULONG_PTR)shared->hwnd[LV];
    DWORD pid = 0;
    GetWindowThreadProcessId(lv, &pid);
    HANDLE proc = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_QUERY_INFORMATION, FALSE, pid);
    say("-- list view: pid same=%d open=%d count=%Id\n", pid == shared->child_pid, proc != NULL, SendMessageW(lv, LVM_GETITEMCOUNT, 0, 0));
    if (!proc)
        return;
    unsigned char *remote = (unsigned char *)VirtualAllocEx(proc, NULL, 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    unsigned char item[64] = {0};
    /* LVITEMW in the child's layout: mask, iItem, iSubItem, state,
     * stateMask, pszText, cchTextMax. */
    unsigned __int64 text_at = (unsigned __int64)(ULONG_PTR)(remote + 0x100);
    *(UINT *)(item + 0) = LVIF_TEXT;
    *(int *)(item + 4) = 0;
    *(int *)(item + 8) = 0;
    if (shared->child_x64) {
        memcpy(item + 24, &text_at, 8);
        *(int *)(item + 32) = 64;
    } else {
        DWORD at = (DWORD)text_at;
        memcpy(item + 20, &at, 4);
        *(int *)(item + 24) = 64;
    }
    SIZE_T done = 0;
    BOOL wrote = WriteProcessMemory(proc, remote, item, sizeof item, &done);
    for (int k = 0; k < 2; k++) {
        UINT msg = k ? LVM_GETITEMTEXTA : LVM_GETITEMTEXTW;
        *(int *)(item + 4) = 0;
        WriteProcessMemory(proc, remote, item, sizeof item, &done);
        DWORD_PTR res = 0;
        SetLastError(0);
        LRESULT ok = SendMessageTimeoutW(lv, msg, 0, (LPARAM)remote, SMTO_NORMAL, 5000, &res);
        DWORD err = GetLastError();
        unsigned char back[200] = {0};
        ReadProcessMemory(proc, remote + 0x100, back, sizeof back, &done);
        char u[400];
        units(u, sizeof u, back, !k, 20, FALSE);
        say("send %s (VirtualAllocEx) to lv: wrote=%d ok=%Id res=%Id err=%lu text=\"%s\"\n", k ? "LVM_GETITEMTEXTA" : "LVM_GETITEMTEXTW", wrote, ok, (LONG_PTR)res, err, u);
    }
    VirtualFreeEx(proc, remote, 0, MEM_RELEASE);
    CloseHandle(proc);
}

int main(int argc, char **argv)
{
    if (argc > 1 && !strcmp(argv[1], "child"))
        return child();
    out_lock = CreateMutexW(NULL, FALSE, L"Local\\x1537out");
    HANDLE map = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, sizeof(Shared), L"Local\\x1537map");
    shared = (Shared *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(Shared));
    HANDLE go = CreateEventW(NULL, FALSE, FALSE, L"Local\\x1537ready");
    HANDLE end = CreateEventW(NULL, TRUE, FALSE, L"Local\\x1537stop");
    mem = (unsigned char *)VirtualAlloc(NULL, 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    hdc = CreateCompatibleDC(NULL);
    hdrop = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, sizeof(DROPFILES) + 32);
    {
        DROPFILES *df = (DROPFILES *)GlobalLock(hdrop);
        df->pFiles = sizeof(DROPFILES);
        df->fWide = TRUE;
        wcscpy_s((wchar_t *)(df + 1), 8, L"a.txt");
        GlobalUnlock(hdrop);
    }
    char line[MAX_PATH + 32], self[MAX_PATH];
    GetModuleFileNameA(NULL, self, MAX_PATH);
    r67_make(0);
    _snprintf_s(line, sizeof line, _TRUNCATE, "\"%s\" child", argc > 1 ? argv[1] : self);
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    BOOL started = CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi);
    DWORD ready = WaitForSingleObject(go, 15000);
    say("parent x64=%d child x64=%d started=%d ready=%lu\n", (int)(sizeof(void *) == 8), shared->child_x64, started, ready);
    if (ready)
        return 1;
    shared->armed = 1;
    if (argc > 2 && !strcmp(argv[2], "1567")) {
        r67_round();
        goto finish;
    }
    if (argc > 2 && !strcmp(argv[2], "1589")) {
        r89_round();
        goto finish;
    }
    if (argc > 2 && !strcmp(argv[2], "1585")) {
        r85_round();
        goto finish;
    }

    say("-- plain windows (pw Unicode, pa ANSI)\n");
    for (int i = 0; i < PROBES; i++) {
        const Probe *p = &probes[i];
        for (int t = PW; t <= PA; t++)
            for (int wide = 1; wide >= 0; wide--)
                send_std(p, t, wide);
        WPARAM wp;
        LPARAM lp;
        restore_texts();
        params(p, TRUE, &wp, &lp);
        shared->wp = (unsigned __int64)wp;
        shared->lp = (unsigned __int64)lp;
        SetLastError(0);
        BOOL r = PostMessageW((HWND)(ULONG_PTR)shared->hwnd[PW], p->msg, wp, lp);
        DWORD err = GetLastError();
        Sleep(120);
        say("post %s to pw: r=%d err=%lu\n", p->name, r, err);
    }
    say("-- plain windows: values that are no pointer\n");
    send_with(LB_ADDSTRING, PW, TRUE, 0, (LPARAM)0x1234);
    send_with(LB_ADDSTRING, PW, TRUE, 0, (LPARAM)0x12345678);
    send_with(WM_SETTEXT, PW, FALSE, 0, (LPARAM)0x12345678);
    send_with(WM_GETTEXT, PW, TRUE, 20, (LPARAM)0x12345678);
    send_with(LB_GETITEMRECT, PW, TRUE, 0, (LPARAM)0x12345678);
    send_with(WM_NCCALCSIZE, PW, TRUE, 0, (LPARAM)BLOCK);
    send_with(WM_NCCALCSIZE, PA, TRUE, 0, (LPARAM)BLOCK);
    send_with(WM_GETTEXT, PW, TRUE, 0, (LPARAM)OUTBUF);
    send_with(WM_GETTEXT, PA, FALSE, 3, (LPARAM)OUTBUF);
    send_with(WM_GETTEXT, PA, TRUE, 3, (LPARAM)OUTBUF);
    send_with(WM_GETTEXT, PW, FALSE, 3, (LPARAM)OUTBUF);

    controls();
    if (shared->child_x64 == (sizeof(void *) == 8))
        list_view_trick();
    drops_1565();

finish:
    SetEvent(end);
    if (started)
        WaitForSingleObject(pi.hProcess, 5000);
    say("done\n");
    return 0;
}

/* ---------------- round 1567: lengths and selections across the forms ----------------
 *
 *   xmsg1537.exe CHILD_EXE 1567
 *
 * runs only this round (#1567): a sender of one form (A or W) asks a window
 * of the other form a length or a character position, in its own process
 * (`L`, the control) and in the child (`C`): WM_GETTEXTLENGTH,
 * LB_GETTEXTLEN, CB_GETLBTEXTLEN, EM_GETSEL, EM_SETSEL, EM_LINELENGTH,
 * EM_LINEINDEX, EM_LINEFROMCHAR, EM_GETLIMITTEXT, CB_GETEDITSEL and
 * CB_SETEDITSEL, to plain W and A windows (pw67, pa67: they log what
 * reaches them, hold the text of the moment in their own form, answer a
 * length with its count, EM_GETSEL with 2 and 5, the rest with 5) and to
 * real EDIT (the text, CR LF, the text again), LISTBOX and COMBOBOX
 * controls of each form, for four texts: ASCII, Latin-1, CJK and ż, and a
 * surrogate pair. A build with an activeCodePage manifest (UTF-8, ja-JP)
 * gives the process a multibyte ANSI code page; each `fill` line says the
 * code page and the A text there.
 */

enum { P67W, P67A, E67W, E67A, L67W, L67A, C67W, C67A, H67, R67N };
static const char *r67_names[R67N] = {"pw67", "pa67", "edw67", "eda67", "lbw67", "lba67", "cbw67", "cba67", "host67"};

typedef struct {
    DWORD hwnd[2][R67N];
    LONG text;
    LONG armed;
} R67;

static R67 *r67;
static int r67_child;
static const wchar_t *const r67_texts[] = {
    L"Hello 1567",
    L"Caf\x00e9 \x00e0\x00fc",
    L"\x65e5\x672c\x8a9e \x017c",
    L"A\xD83D\xDE00" L"B\x00e9Z",
};
#define R67_TEXTS ((int)(sizeof r67_texts / sizeof *r67_texts))

/* The text of the moment in a form (`twice`: text CR LF text), with its
 * zero; the count of units without it. */
static int r67_text(int k, BOOL wide, BOOL twice, unsigned char *buf, int room)
{
    wchar_t w[128];
    _snwprintf_s(w, 128, _TRUNCATE, twice ? L"%s\r\n%s" : L"%s", r67_texts[k], r67_texts[k]);
    if (wide) {
        int n = (int)wcslen(w);
        memcpy(buf, w, (n + 1) * 2);
        return n;
    }
    int n = WideCharToMultiByte(CP_ACP, 0, w, -1, (char *)buf, room, NULL, NULL);
    return n > 0 ? n - 1 : 0;
}

static const char *r67_msg(UINT m)
{
    switch (m) {
    case WM_GETTEXTLENGTH: return "WM_GETTEXTLENGTH";
    case WM_GETTEXT: return "WM_GETTEXT";
    case LB_GETTEXTLEN: return "LB_GETTEXTLEN";
    case LB_GETTEXT: return "LB_GETTEXT";
    case CB_GETLBTEXTLEN: return "CB_GETLBTEXTLEN";
    case CB_GETLBTEXT: return "CB_GETLBTEXT";
    case EM_GETSEL: return "EM_GETSEL";
    case EM_SETSEL: return "EM_SETSEL";
    case EM_LINELENGTH: return "EM_LINELENGTH";
    case EM_LINEINDEX: return "EM_LINEINDEX";
    case EM_LINEFROMCHAR: return "EM_LINEFROMCHAR";
    case EM_GETLIMITTEXT: return "EM_GETLIMITTEXT";
    case CB_GETEDITSEL: return "CB_GETEDITSEL";
    case CB_SETEDITSEL: return "CB_SETEDITSEL";
    }
    return NULL;
}

static LRESULT r67_plain(HWND h, UINT m, WPARAM w, LPARAM l, BOOL wide)
{
    const char *name = r67_msg(m);
    if (!name || !r67->armed)
        return wide ? DefWindowProcW(h, m, w, l) : DefWindowProcA(h, m, w, l);
    const char *who = r67_names[wide ? P67W : P67A], *at = r67_child ? "C" : "L";
    unsigned char own[512];
    int n = r67_text(r67->text, wide, FALSE, own, sizeof own), u = wide ? 2 : 1;
    switch (m) {
    case WM_GETTEXT: {
        int k = (int)w <= 0 ? 0 : (n < (int)w - 1 ? n : (int)w - 1);
        say("  %s %s got %s cap=%Iu\n", at, who, name, w);
        if (!w || !l)
            return 0;
        __try {
            memcpy((void *)l, own, (size_t)k * u);
            memset((char *)l + (size_t)k * u, 0, u);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            k = 0;
        }
        return k;
    }
    case LB_GETTEXT:
    case CB_GETLBTEXT:
        say("  %s %s got %s wp=%Ix\n", at, who, name, w);
        if (l) {
            __try {
                memcpy((void *)l, own, (size_t)(n + 1) * u);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
            }
        }
        return n;
    case WM_GETTEXTLENGTH:
    case LB_GETTEXTLEN:
    case CB_GETLBTEXTLEN:
        say("  %s %s got %s wp=%Ix lp=%Ix\n", at, who, name, w, l);
        return n;
    case EM_GETSEL:
    case CB_GETEDITSEL:
        say("  %s %s got %s wp=%s lp=%s\n", at, who, name, w ? "p" : "0", l ? "p" : "0");
        __try {
            if (w)
                *(DWORD *)w = 2;
            if (l)
                *(DWORD *)l = 5;
        } __except (EXCEPTION_EXECUTE_HANDLER) {
        }
        return MAKELONG(2, 5);
    }
    say("  %s %s got %s wp=%Ix lp=%Ix\n", at, who, name, w, l);
    return 5;
}

static LRESULT CALLBACK r67_proc_w(HWND h, UINT m, WPARAM w, LPARAM l) { return r67_plain(h, m, w, l, TRUE); }
static LRESULT CALLBACK r67_proc_a(HWND h, UINT m, WPARAM w, LPARAM l) { return r67_plain(h, m, w, l, FALSE); }

/* Give this process's controls text `k`, each in its own form, the edits
 * and the combo boxes' fields selected 2..5 by their own form. */
static void r67_fill(int k)
{
    HWND w[R67N];
    unsigned char t[512], once[512];
    char u[600];
    for (int i = 0; i < R67N; i++)
        w[i] = (HWND)(ULONG_PTR)r67->hwnd[r67_child][i];
    r67->text = k;
    r67_text(k, TRUE, TRUE, t, sizeof t);
    SetWindowTextW(w[E67W], (wchar_t *)t);
    int an = r67_text(k, FALSE, TRUE, t, sizeof t);
    SetWindowTextA(w[E67A], (char *)t);
    r67_text(k, TRUE, FALSE, once, sizeof once);
    SendMessageW(w[L67W], LB_RESETCONTENT, 0, 0);
    SendMessageW(w[L67W], LB_ADDSTRING, 0, (LPARAM)once);
    SendMessageW(w[C67W], CB_RESETCONTENT, 0, 0);
    SendMessageW(w[C67W], CB_ADDSTRING, 0, (LPARAM)once);
    SetWindowTextW(w[C67W], (wchar_t *)once);
    int n = r67_text(k, FALSE, FALSE, once, sizeof once);
    units(u, sizeof u, once, FALSE, n, FALSE);
    SendMessageA(w[L67A], LB_RESETCONTENT, 0, 0);
    SendMessageA(w[L67A], LB_ADDSTRING, 0, (LPARAM)once);
    SendMessageA(w[C67A], CB_RESETCONTENT, 0, 0);
    SendMessageA(w[C67A], CB_ADDSTRING, 0, (LPARAM)once);
    SetWindowTextA(w[C67A], (char *)once);
    SendMessageW(w[E67W], EM_SETSEL, 2, 5);
    SendMessageA(w[E67A], EM_SETSEL, 2, 5);
    SendMessageW(w[C67W], CB_SETEDITSEL, 0, MAKELPARAM(2, 5));
    SendMessageA(w[C67A], CB_SETEDITSEL, 0, MAKELPARAM(2, 5));
    say("r67 %s fill %d acp=%u wlen=%d alen=%d a=\"%s\" edit alen=%d\n", r67_child ? "C" : "L", k, GetACP(), (int)wcslen(r67_texts[k]), n, u, an);
}

static LRESULT CALLBACK r67_host(HWND h, UINT m, WPARAM w, LPARAM l)
{
    if (m == WM_APP + 67) {
        r67_fill((int)w);
        return 1;
    }
    return DefWindowProcW(h, m, w, l);
}

/* This process's windows of the round (the child's when `in_child`). */
static void r67_make(int in_child)
{
    r67_child = in_child;
    HANDLE map = in_child ? OpenFileMappingW(FILE_MAP_ALL_ACCESS, FALSE, L"Local\\x1567map")
                          : CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0, sizeof(R67), L"Local\\x1567map");
    if (!r67)
        r67 = (R67 *)MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, sizeof(R67));
    if (!r67 || (in_child && !map))
        return;
    HINSTANCE inst = GetModuleHandleW(NULL);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = r67_proc_w;
    wc.hInstance = inst;
    wc.lpszClassName = L"x1567w";
    RegisterClassW(&wc);
    WNDCLASSA wca = {0};
    wca.lpfnWndProc = r67_proc_a;
    wca.hInstance = inst;
    wca.lpszClassName = "x1567a";
    RegisterClassA(&wca);
    wc.lpfnWndProc = r67_host;
    wc.lpszClassName = L"x1567h";
    RegisterClassW(&wc);
    HWND w[R67N];
    w[P67W] = CreateWindowExW(0, L"x1567w", L"pw67", WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, NULL, NULL, inst, NULL);
    w[P67A] = CreateWindowExA(0, "x1567a", "pa67", WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, NULL, NULL, inst, NULL);
    w[H67] = CreateWindowExW(0, L"x1567h", L"host67", WS_OVERLAPPEDWINDOW, 0, 0, 600, 600, NULL, NULL, inst, NULL);
    DWORD cs = WS_CHILD | WS_VISIBLE;
    w[E67W] = CreateWindowExW(0, L"EDIT", NULL, cs | ES_MULTILINE | ES_AUTOVSCROLL, 0, 0, 200, 100, w[H67], (HMENU)20, inst, NULL);
    w[E67A] = CreateWindowExA(0, "EDIT", NULL, cs | ES_MULTILINE | ES_AUTOVSCROLL, 0, 0, 200, 100, w[H67], (HMENU)21, inst, NULL);
    w[L67W] = CreateWindowExW(0, L"LISTBOX", NULL, cs | WS_VSCROLL, 0, 0, 200, 100, w[H67], (HMENU)22, inst, NULL);
    w[L67A] = CreateWindowExA(0, "LISTBOX", NULL, cs | WS_VSCROLL, 0, 0, 200, 100, w[H67], (HMENU)23, inst, NULL);
    w[C67W] = CreateWindowExW(0, L"COMBOBOX", NULL, cs | CBS_DROPDOWN, 0, 0, 200, 200, w[H67], (HMENU)24, inst, NULL);
    w[C67A] = CreateWindowExA(0, "COMBOBOX", NULL, cs | CBS_DROPDOWN, 0, 0, 200, 200, w[H67], (HMENU)25, inst, NULL);
    for (int i = 0; i < R67N; i++)
        r67->hwnd[in_child][i] = (DWORD)(ULONG_PTR)w[i];
}

static void r67_send(int place, int win, BOOL wide, UINT m, WPARAM wp, LPARAM lp, BOOL ptrs, const char *tag)
{
    HWND h = (HWND)(ULONG_PTR)r67->hwnd[place][win];
    DWORD *a = (DWORD *)(mem + 0xE00);
    a[0] = 0x33330000;
    a[1] = 0x44440000;
    if (ptrs) {
        wp = (WPARAM)&a[0];
        lp = (LPARAM)&a[1];
    }
    DWORD_PTR res = 0;
    SetLastError(0);
    LRESULT ok = wide ? SendMessageTimeoutW(h, m, wp, lp, SMTO_NORMAL, 5000, &res) : SendMessageTimeoutA(h, m, wp, lp, SMTO_NORMAL, 5000, &res);
    DWORD err = GetLastError();
    char t[80] = "", wv[24], lv[24];
    if (ptrs) {
        _snprintf_s(t, sizeof t, _TRUNCATE, " w=%08lx l=%08lx", a[0], a[1]);
        _snprintf_s(wv, sizeof wv, _TRUNCATE, "p");
        _snprintf_s(lv, sizeof lv, _TRUNCATE, "p");
    } else {
        _snprintf_s(wv, sizeof wv, _TRUNCATE, "%Ix", wp);
        _snprintf_s(lv, sizeof lv, _TRUNCATE, "%Ix", lp);
    }
    say("r67 %s %s %s to %s by %s wp=%s lp=%s: ok=%Id res=%Id err=%lu%s\n", place ? "C" : "L", tag, r67_msg(m), r67_names[win], wide ? "W" : "A", wv, lv, ok, (LONG_PTR)res, err, t);
}

static void r67_window(int place, int win)
{
    BOOL plain = win == P67W || win == P67A, edit = win == E67W || win == E67A;
    BOOL list = win == L67W || win == L67A, combo = win == C67W || win == C67A;
    BOOL own = win == P67W || win == E67W || win == L67W || win == C67W;
    for (int wide = 1; wide >= 0; wide--) {
        r67_send(place, win, wide, WM_GETTEXTLENGTH, 0, 0, FALSE, "send");
        if (plain || list)
            r67_send(place, win, wide, LB_GETTEXTLEN, 0, 0, FALSE, "send");
        if (plain || combo)
            r67_send(place, win, wide, CB_GETLBTEXTLEN, 0, 0, FALSE, "send");
        if (plain || edit) {
            r67_send(place, win, wide, EM_GETSEL, 0, 0, TRUE, "send");
            r67_send(place, win, wide, EM_GETSEL, 0, 0, FALSE, "send");
            r67_send(place, win, wide, EM_LINELENGTH, 2, 0, FALSE, "send");
            r67_send(place, win, wide, EM_LINEINDEX, 1, 0, FALSE, "send");
            r67_send(place, win, wide, EM_LINEFROMCHAR, 8, 0, FALSE, "send");
            r67_send(place, win, wide, EM_GETLIMITTEXT, 0, 0, FALSE, "send");
            r67_send(place, win, wide, EM_SETSEL, 2, 5, FALSE, "send");
            if (edit) {
                r67_send(place, win, own, EM_GETSEL, 0, 0, TRUE, "own");
                r67_send(place, win, own, EM_SETSEL, 2, 5, FALSE, "own");
            }
        }
        if (plain || combo) {
            r67_send(place, win, wide, CB_GETEDITSEL, 0, 0, TRUE, "send");
            r67_send(place, win, wide, CB_GETEDITSEL, 0, 0, FALSE, "send");
            r67_send(place, win, wide, CB_SETEDITSEL, 0, MAKELPARAM(2, 5), FALSE, "send");
            if (combo) {
                r67_send(place, win, own, CB_GETEDITSEL, 0, 0, TRUE, "own");
                r67_send(place, win, own, CB_SETEDITSEL, 0, MAKELPARAM(2, 5), FALSE, "own");
            }
        }
    }
}

static void r67_round(void)
{
    say("-- round 1567: lengths and selections, L in the sender's process, C in the child (parent acp=%u)\n", GetACP());
    if (!r67 || !r67->hwnd[1][H67]) {
        say("r67 no windows\n");
        return;
    }
    for (int place = 0; place < 2; place++)
        for (int k = 0; k < R67_TEXTS; k++) {
            r67->armed = 0;
            if (place) {
                DWORD_PTR res = 0;
                SendMessageTimeoutW((HWND)(ULONG_PTR)r67->hwnd[1][H67], WM_APP + 67, k, 0, SMTO_NORMAL, 5000, &res);
            } else
                r67_fill(k);
            r67->armed = 1;
            for (int win = 0; win < H67; win++)
                r67_window(place, win);
        }
    r67->armed = 0;
}

/* ---------------- round 1565: WM_DROPFILES posted with a DROPFILES block ----
 * (#1565) The parent builds GlobalAlloc'd DROPFILES blocks (wide and ANSI
 * lists, fNC, a point, several files, non-ASCII and longer-than-MAX_PATH
 * names, bytes between the header and the list and after it, a fixed block,
 * an empty list, a block shorter than the header, a handle that is no block,
 * 0) and posts them as WM_DROPFILES (PostMessageW, PostMessageA,
 * SendNotifyMessageW) to the child's windows. The child prints what handle it
 * got (`same` as the sender's or `other`), its GlobalSize, whether it is
 * fixed, its first 40 and last 24 bytes, DragQueryFileW/A's count, each
 * name's length and text, DragQueryPoint, and GlobalSize after DragFinish.
 * The sender prints PostMessage's result and its block's size afterwards. */

static void hex(char *buf, size_t size, const BYTE *p, SIZE_T n)
{
    size_t at = 0;
    buf[0] = 0;
    for (SIZE_T i = 0; i < n && at + 4 < size; i++)
        at += (size_t)_snprintf_s(buf + at, size - at, _TRUNCATE, "%02x", p[i]);
}

static LRESULT drop_recv(const char *who, UINT m, WPARAM w)
{
    if (m == WM_APP + 15) {
        drop_round = (LONG)w;
        return 1;
    }
    char line[4000], t[2000], u[1200];
    HGLOBAL g = (HGLOBAL)w;
    HDROP hd = (HDROP)w;
    SIZE_T size = 0;
    SetLastError(0);
    __try {
        size = w ? GlobalSize(g) : 0;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        size = 0;
    }
    _snprintf_s(line, sizeof line, _TRUNCATE, "  %s drop wp=%s size=%Iu", who, w ? same((unsigned __int64)w, shared->wp) : "0", size);
    if (!size) {
        say("%s err=%lu\n", line, GetLastError());
        return 0;
    }
    BYTE *p = (BYTE *)GlobalLock(g);
    if (p) {
        char head[200], tail[200];
        hex(head, sizeof head, p, size < 40 ? size : 40);
        hex(tail, sizeof tail, p + (size > 24 ? size - 24 : 0), size < 24 ? size : 24);
        _snprintf_s(t, sizeof t, _TRUNCATE, " fixed=%d head=%s tail=%s", (void *)p == (void *)g, head, tail);
        strcat_s(line, sizeof line, t);
        GlobalUnlock(g);
    } else
        strcat_s(line, sizeof line, " lock=0");
    UINT nw = DragQueryFileW(hd, 0xFFFFFFFF, NULL, 0), na = DragQueryFileA(hd, 0xFFFFFFFF, NULL, 0);
    POINT pt = {0x7777, 0x7777};
    BOOL in = DragQueryPoint(hd, &pt);
    say("%s files=%u/%u point=%ld,%ld client=%d\n", line, nw, na, pt.x, pt.y, in);
    for (UINT i = 0; i < nw && i < 6; i++) {
        static wchar_t bw[400];
        static char ba[800];
        UINT lw = DragQueryFileW(hd, i, NULL, 0), la = DragQueryFileA(hd, i, NULL, 0);
        memset(bw, 0, sizeof bw);
        memset(ba, 0, sizeof ba);
        UINT cw = DragQueryFileW(hd, i, bw, 400), ca = DragQueryFileA(hd, i, ba, 800);
        units(t, sizeof t, bw, TRUE, 330, FALSE);
        units(u, sizeof u, ba, FALSE, 330, FALSE);
        say("    file %u w=%u/%u \"%s\" a=%u/%u \"%s\"\n", i, lw, cw, t, la, ca, u);
    }
    DragFinish(hd);
    SIZE_T after = 0;
    SetLastError(0);
    __try {
        after = GlobalSize(g);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        after = (SIZE_T)-1;
    }
    say("    after DragFinish size=%Id err=%lu\n", (INT_PTR)after, GetLastError());
    return 0x55;
}

static HGLOBAL make_drop(UINT gflags, DWORD pfiles, LONG x, LONG y, BOOL nc, BOOL wide, const void *list, size_t bytes, size_t extra)
{
    HGLOBAL g = GlobalAlloc(gflags | GMEM_ZEROINIT, pfiles + bytes + extra);
    BYTE *p = (BYTE *)GlobalLock(g);
    DROPFILES *df = (DROPFILES *)p;
    df->pFiles = pfiles;
    df->pt.x = x;
    df->pt.y = y;
    df->fNC = nc;
    df->fWide = wide;
    for (DWORD k = sizeof(DROPFILES); k < pfiles; k++)
        p[k] = (BYTE)(0xA0 + k);
    memcpy(p + pfiles, list, bytes);
    for (size_t k = 0; k < extra; k++)
        p[pfiles + bytes + k] = (BYTE)(0xE0 + k);
    GlobalUnlock(g);
    return g;
}

/* how: 0 PostMessageW, 1 PostMessageA, 2 SendNotifyMessageW. The sender's
 * block is not touched after the post but by GlobalSize of a moveable one
 * (run 51290862500: Windows freed it; a freed fixed one is no handle). */
static void drop_post(const char *what, int target, int how, HGLOBAL g, BOOL block, BOOL fixed, BOOL free_now)
{
    static const char *hows[] = {"PostMessageW", "PostMessageA", "SendNotifyMessageW"};
    HWND h = (HWND)(ULONG_PTR)shared->hwnd[target];
    shared->wp = (unsigned __int64)(ULONG_PTR)g;
    shared->lp = 0;
    SIZE_T before = block ? GlobalSize(g) : 0;
    UINT self = block ? DragQueryFileW((HDROP)g, 0xFFFFFFFF, NULL, 0) : 0;
    SetLastError(0);
    BOOL r = how == 0 ? PostMessageW(h, WM_DROPFILES, (WPARAM)g, 0) : how == 1 ? PostMessageA(h, WM_DROPFILES, (WPARAM)g, 0) : SendNotifyMessageW(h, WM_DROPFILES, (WPARAM)g, 0);
    DWORD err = GetLastError();
    INT_PTR now = -1, after = -1, freed = -1;
    DWORD now_err = 0, free_err = 0;
    if (block && !fixed) {
        SetLastError(0);
        now = (INT_PTR)GlobalSize(g);
        now_err = GetLastError();
    }
    if (free_now && block && !fixed) {
        SetLastError(0);
        freed = GlobalFree(g) == NULL;
        free_err = GetLastError();
    }
    Sleep(250);
    if (block && !fixed && !free_now)
        after = (INT_PTR)GlobalSize(g);
    say("drop %s to %s by %s: r=%d err=%lu size=%Iu self_files=%u sender_now=%Id/%lu freed=%Id/%lu sender_after=%Id\n", what, names[target], hows[how], r, err, before, self, now, now_err, freed, free_err, after);
}

static void drops_1565(void)
{
    say("-- round 1565: WM_DROPFILES posted with a DROPFILES block\n");
    SendMessageTimeoutW((HWND)(ULONG_PTR)shared->hwnd[PW], WM_APP + 15, 1, 0, SMTO_BLOCK, 5000, NULL);
    static const wchar_t wl[] = L"C:\\dir\\a.txt\0C:\\Za\x017C\x00F3\x0142\x0107\\g\x0119\x015Bl\x0105.txt\0D:\\\x65E5\x672C\\\x00E9t\x00E9.doc\0";
    static const char al[] = "C:\\caf\xe9.txt\0D:\\b c\\d.txt\0";
    static const wchar_t two[] = L"E:\\one.txt\0E:\\two.txt\0";
    static wchar_t longw[400];
    static char longa[400];
    size_t n = 0;
    n += swprintf_s(longw, 400, L"C:\\");
    for (int k = 0; k < 290; k++)
        longw[n++] = (wchar_t)(L'a' + k % 26);
    wcscpy_s(longw + n, 400 - n, L".txt");
    n += 4;
    longw[n + 1] = 0; /* the list's second zero */
    size_t longw_bytes = (n + 2) * 2;
    for (size_t k = 0; k <= n + 1; k++)
        longa[k] = (char)longw[k];
    size_t longa_bytes = n + 2;
    drop_post("wide4", PW, 0, make_drop(GMEM_MOVEABLE, 20, 11, 22, FALSE, TRUE, wl, sizeof wl, 0), TRUE, FALSE, FALSE);
    drop_post("wide4", PA, 1, make_drop(GMEM_MOVEABLE, 20, 11, 22, FALSE, TRUE, wl, sizeof wl, 0), TRUE, FALSE, FALSE);
    drop_post("ansi2nc", PA, 0, make_drop(GMEM_MOVEABLE, 20, -5, 300, TRUE, FALSE, al, sizeof al, 0), TRUE, FALSE, FALSE);
    drop_post("ansi2nc", PW, 1, make_drop(GMEM_MOVEABLE, 20, -5, 300, TRUE, FALSE, al, sizeof al, 0), TRUE, FALSE, FALSE);
    drop_post("longw", PW, 0, make_drop(GMEM_MOVEABLE, 20, 1, 2, FALSE, TRUE, longw, longw_bytes, 0), TRUE, FALSE, FALSE);
    drop_post("longa", PW, 1, make_drop(GMEM_MOVEABLE, 20, 1, 2, FALSE, FALSE, longa, longa_bytes, 0), TRUE, FALSE, FALSE);
    drop_post("pfiles28extra12", PW, 0, make_drop(GMEM_MOVEABLE, 28, 3, 4, FALSE, TRUE, two, sizeof two, 12), TRUE, FALSE, FALSE);
    drop_post("pfiles24", PW, 0, make_drop(GMEM_MOVEABLE, 24, 3, 4, FALSE, TRUE, two, sizeof two, 0), TRUE, FALSE, FALSE);
    drop_post("pfiles22", PW, 0, make_drop(GMEM_MOVEABLE, 22, 3, 4, FALSE, TRUE, two, sizeof two, 0), TRUE, FALSE, FALSE);
    drop_post("pfiles28ansi", PW, 0, make_drop(GMEM_MOVEABLE, 28, 3, 4, FALSE, FALSE, al, sizeof al, 0), TRUE, FALSE, FALSE);
    drop_post("ansiextra12", PW, 0, make_drop(GMEM_MOVEABLE, 20, 3, 4, FALSE, FALSE, al, sizeof al, 12), TRUE, FALSE, FALSE);
    drop_post("fixed", PW, 0, make_drop(GMEM_FIXED, 20, 5, 6, FALSE, TRUE, two, sizeof two, 0), TRUE, TRUE, FALSE);
    drop_post("empty", PW, 0, make_drop(GMEM_MOVEABLE, 20, 7, 8, FALSE, TRUE, L"\0", 4, 0), TRUE, FALSE, FALSE);
    drop_post("freednow", PW, 0, make_drop(GMEM_MOVEABLE, 20, 9, 10, FALSE, TRUE, two, sizeof two, 0), TRUE, FALSE, TRUE);
    drop_post("notify", PW, 2, make_drop(GMEM_MOVEABLE, 20, 12, 13, FALSE, TRUE, two, sizeof two, 0), TRUE, FALSE, FALSE);
    drop_post("noblock", PW, 0, (HGLOBAL)(ULONG_PTR)0x12345678, FALSE, FALSE, FALSE);
    drop_post("zero", PW, 0, NULL, FALSE, FALSE, FALSE);
    /* Last: a block shorter than its header (the child may not survive it). */
    drop_post("short8", PW, 0, GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 8), TRUE, FALSE, FALSE);
    SendMessageTimeoutW((HWND)(ULONG_PTR)shared->hwnd[PW], WM_APP + 15, 0, 0, SMTO_BLOCK, 5000, NULL);
}

/* ---------------- round 1589: EM_SETSEL from a sender of the other form ----------------
 *
 *   xmsg1537.exe CHILD_EXE 1589
 *
 * runs only this round (#1589), with round 1567's windows: EM_SETSEL from a
 * sender of each form (A, W) to the plain W and A windows (pw67, pa67: they
 * log the positions that reach them) and to the EDIT controls of each form
 * (edw67, eda67: their selection is set to 2..5 in their own form first
 * and read back in their own form after), in this process (`L`) and in
 * the child (`C`), for an ASCII, a Latin-1 and a CJK text: 0/-1 (select
 * all), -1/0, -1/-1, -1/3, 3/-1 (-1: no selection), start past end (5/2),
 * positions at and past the text's end, and the same position twice from
 * 4 to 13 (the plain windows' ends) and from 20 to 24 (the edits'), then
 * 0/0, 0 or -1 with a position, and -2.
 */

static const LONG_PTR r89_pairs[][2] = {
    {0, -1}, {-1, 0}, {-1, -1}, {-1, 3}, {3, -1}, {5, 2}, {2, 100}, {100, 200},
    {4, 4}, {5, 5}, {6, 6}, {7, 7}, {8, 8}, {9, 9}, {10, 10}, {11, 11}, {12, 12}, {13, 13},
    {20, 20}, {21, 21}, {22, 22}, {23, 23}, {24, 24},
    {0, 0}, {0, 3}, {3, 0}, {-2, 3}, {3, -2}, {-2, -2}, {0, -2}, {-2, 0}, {-1, 100}, {100, -1},
};
#define R89_PAIRS ((int)(sizeof r89_pairs / sizeof *r89_pairs))

static DWORD_PTR r89_send(int place, int win, BOOL wide, UINT m, WPARAM wp, LPARAM lp)
{
    HWND h = (HWND)(ULONG_PTR)r67->hwnd[place][win];
    DWORD_PTR res = 0;
    if (wide)
        SendMessageTimeoutW(h, m, wp, lp, SMTO_NORMAL, 5000, &res);
    else
        SendMessageTimeoutA(h, m, wp, lp, SMTO_NORMAL, 5000, &res);
    return res;
}

static void r89_window(int place, int win)
{
    BOOL edit = win == E67W || win == E67A, own = win == P67W || win == E67W;
    DWORD *a = (DWORD *)(mem + 0xE00);
    for (int wide = 1; wide >= 0; wide--)
        for (int i = 0; i < R89_PAIRS; i++) {
            WPARAM wp = (WPARAM)r89_pairs[i][0];
            LPARAM lp = (LPARAM)r89_pairs[i][1];
            if (edit) {
                r67->armed = 0;
                r89_send(place, win, own, EM_SETSEL, 2, 5);
                r67->armed = 1;
            }
            DWORD_PTR res = r89_send(place, win, wide, EM_SETSEL, wp, lp);
            char t[80] = "";
            if (edit) {
                a[0] = 0x33330000;
                a[1] = 0x44440000;
                r67->armed = 0;
                r89_send(place, win, own, EM_GETSEL, (WPARAM)&a[0], (LPARAM)&a[1]);
                r67->armed = 1;
                _snprintf_s(t, sizeof t, _TRUNCATE, " sel=%lu..%lu", a[0], a[1]);
            }
            say("r89 %s send EM_SETSEL to %s by %s wp=%Id lp=%Id: res=%Id%s\n", place ? "C" : "L", r67_names[win], wide ? "W" : "A", (LONG_PTR)wp, (LONG_PTR)lp, (LONG_PTR)res, t);
        }
}

static void r89_round(void)
{
    say("-- round 1589: EM_SETSEL across the forms, L in the sender's process, C in the child (parent acp=%u)\n", GetACP());
    if (!r67 || !r67->hwnd[1][H67]) {
        say("r89 no windows\n");
        return;
    }
    static const int wins[] = {P67W, P67A, E67W, E67A};
    for (int place = 0; place < 2; place++)
        for (int k = 0; k < 3; k++) {
            r67->armed = 0;
            if (place) {
                DWORD_PTR res = 0;
                SendMessageTimeoutW((HWND)(ULONG_PTR)r67->hwnd[1][H67], WM_APP + 67, k, 0, SMTO_NORMAL, 5000, &res);
            } else
                r67_fill(k);
            say("r89 %s fill %d text %d\n", place ? "C" : "L", k, k);
            r67->armed = 1;
            for (int i = 0; i < 4; i++)
                r89_window(place, wins[i]);
        }
    r67->armed = 0;
}

/* ---------------- round 1585: how DragQueryFile reads a DROPFILES block ----------------
 *
 *   xmsg1537.exe CHILD_EXE 1585
 *
 * runs only this round (#1585), in the parent's own process (round 1565
 * found a posted block read as in the sender): GlobalAlloc'd blocks with a
 * 20-byte header { pFiles, pt, fNC, fWide } and a list, for pFiles below 20
 * (the list then at 20, the header's bytes as they are), 20, and above it
 * (filler 0xA0 + k between), fWide 0, 1, 2, 0x100, 0x80000000 and
 * 0xFFFFFFFF, a wide list marked ANSI and the other way round, lists whose
 * first name is empty, fNC 2, pFiles at and past the block's end. For each:
 * DragQueryFileW/A's counts, DragQueryPoint, and for each name: its length
 * asked with a NULL buffer (and with a NULL buffer and a room of 5), its
 * whole copy, and copies into rooms of 0, 1, 2, 3, the length and the
 * length and one (the buffer filled with 7777 / 77 first: what is written,
 * in hex units, the room and two more), and a name past the last.
 */

static void r85_units(char *buf, size_t size, const void *p, BOOL wide, int n)
{
    size_t at = 0;
    buf[0] = 0;
    for (int i = 0; i < n && at + 6 < size; i++)
        at += (size_t)_snprintf_s(buf + at, size - at, _TRUNCATE, wide ? "%04x" : "%02x", wide ? ((const unsigned short *)p)[i] : ((const unsigned char *)p)[i]);
}

static void r85_name(HDROP hd, UINT i, BOOL wide)
{
    static unsigned short bw[420];
    static unsigned char ba[840];
    char t[3000], line[3600];
    UINT len, len5, whole;
    SetLastError(0);
    if (wide) {
        len = DragQueryFileW(hd, i, NULL, 0);
        len5 = DragQueryFileW(hd, i, NULL, 5);
        memset(bw, 0x77, sizeof bw);
        whole = DragQueryFileW(hd, i, (LPWSTR)bw, 400);
        units(t, sizeof t, bw, TRUE, 330, FALSE);
    } else {
        len = DragQueryFileA(hd, i, NULL, 0);
        len5 = DragQueryFileA(hd, i, NULL, 5);
        memset(ba, 0x77, sizeof ba);
        whole = DragQueryFileA(hd, i, (LPSTR)ba, 800);
        units(t, sizeof t, ba, FALSE, 330, FALSE);
    }
    _snprintf_s(line, sizeof line, _TRUNCATE, "    %c %u len=%u len5=%u whole=%u \"%s\" err=%lu", wide ? 'w' : 'a', i, len, len5, whole, t, GetLastError());
    UINT rooms[6] = {0, 1, 2, 3, len, len + 1};
    for (int k = 0; k < 6; k++) {
        UINT room = rooms[k], r;
        char u[1800], piece[1900];
        int show = (int)room + 2 > 40 ? 40 : (int)room + 2;
        if (wide) {
            memset(bw, 0x77, sizeof bw);
            r = DragQueryFileW(hd, i, (LPWSTR)bw, room);
            r85_units(u, sizeof u, bw, TRUE, show);
        } else {
            memset(ba, 0x77, sizeof ba);
            r = DragQueryFileA(hd, i, (LPSTR)ba, room);
            r85_units(u, sizeof u, ba, FALSE, show);
        }
        _snprintf_s(piece, sizeof piece, _TRUNCATE, " room%u=%u:%s", room, r, u);
        strcat_s(line, sizeof line, piece);
    }
    say("%s\n", line);
}

static void r85_case(const char *what, DWORD pfiles, LONG x, LONG y, DWORD nc, DWORD wide, const void *list, size_t bytes, size_t size)
{
    DWORD at = pfiles < 20 ? 20 : pfiles;
    if (!size)
        size = at + bytes;
    HGLOBAL g = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, size);
    BYTE *p = (BYTE *)GlobalLock(g);
    DWORD head[5] = {pfiles, (DWORD)x, (DWORD)y, nc, wide};
    memcpy(p, head, 20);
    for (DWORD k = 20; k < at && k < size; k++)
        p[k] = (BYTE)(0xA0 + k);
    if (at + bytes <= size)
        memcpy(p + at, list, bytes);
    GlobalUnlock(g);
    HDROP hd = (HDROP)g;
    UINT nw = 0, na = 0;
    POINT pt = {0x7777, 0x7777};
    BOOL in = -1;
    __try {
        nw = DragQueryFileW(hd, 0xFFFFFFFF, NULL, 0);
        na = DragQueryFileA(hd, 0xFFFFFFFF, NULL, 0);
        in = DragQueryPoint(hd, &pt);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        say("r85 %s pfiles=%lu fwide=%lx size=%Iu fault=%lx\n", what, pfiles, wide, size, GetExceptionCode());
        GlobalFree(g);
        return;
    }
    say("r85 %s pfiles=%lu fwide=%lx fnc=%lu size=%Iu files=%u/%u point=%ld,%ld client=%d\n", what, pfiles, wide, nc, size, nw, na, pt.x, pt.y, in);
    __try {
        for (UINT i = 0; i < nw && i < 4; i++) {
            r85_name(hd, i, TRUE);
            r85_name(hd, i, FALSE);
        }
        static unsigned short bw[16];
        static unsigned char ba[16];
        memset(bw, 0x77, sizeof bw);
        memset(ba, 0x77, sizeof ba);
        SetLastError(0);
        UINT pw = DragQueryFileW(hd, nw, (LPWSTR)bw, 10), pwn = DragQueryFileW(hd, nw, NULL, 0);
        UINT pa = DragQueryFileA(hd, na, (LPSTR)ba, 10), pan = DragQueryFileA(hd, na, NULL, 0);
        say("    past w=%u/%u first=%04x a=%u/%u first=%02x err=%lu\n", pw, pwn, bw[0], pa, pan, ba[0], GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        say("    fault=%lx\n", GetExceptionCode());
    }
    GlobalFree(g);
}

/* A 64-byte block: `head` (its first 20 bytes), the rest zero, and
 * `list` (`bytes` of it) at 8, for the 8-byte Win16-era header. */
static void r85_raw(const char *what, const BYTE *head, const char *list, size_t bytes)
{
    HGLOBAL g = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 64);
    BYTE *p = (BYTE *)GlobalLock(g);
    memcpy(p, head, 20);
    if (list)
        memcpy(p + 8, list, bytes);
    char h[60];
    r85_units(h, sizeof h, p, FALSE, 20);
    GlobalUnlock(g);
    HDROP hd = (HDROP)g;
    POINT pt = {0x7777, 0x7777};
    __try {
        UINT nw = DragQueryFileW(hd, 0xFFFFFFFF, NULL, 0), na = DragQueryFileA(hd, 0xFFFFFFFF, NULL, 0);
        BOOL in = DragQueryPoint(hd, &pt);
        say("r85 %s head=%s files=%u/%u point=%ld,%ld client=%d\n", what, h, nw, na, pt.x, pt.y, in);
        for (UINT i = 0; i < nw && i < 2; i++) {
            r85_name(hd, i, TRUE);
            r85_name(hd, i, FALSE);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        say("r85 %s head=%s fault=%lx\n", what, h, GetExceptionCode());
    }
    GlobalFree(g);
}

/* Round 1585, second run: the 8-byte header { WORD pFiles; POINTS pt;
 * WORD fNC } (run 51324763615 read a pFiles of 8 so: pt 0,3 from the
 * bytes at 2..6). The list, where there is one, at 8. */
static void r85_old(void)
{
    static const BYTE heads[][20] = {
        /* old1: pt 0,-16 at 2..6, WORD fNC 1 at 6, the DWORD fNC at 12 0, no list */
        {8, 0, 0, 0, 0xF0, 0xFF, 1, 0},
        /* old2: pt 0,0x7FFE, WORD fNC 0, the DWORD fNC at 12 1, no list */
        {8, 0, 0, 0, 0xFE, 0x7F, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0},
        /* old3: pt 0,5, WORD fNC 2, a list */
        {8, 0, 0, 0, 5, 0, 2, 0},
        /* old4: pFiles 0x10008 (its WORD 8), pt 1,1 as WORDs, a list */
        {8, 0, 1, 0, 1, 0, 0, 0},
        /* p6, p7, p9, p10: other small pFiles, no list */
        {6, 0, 1, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0},
        {7, 0, 1, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0},
        {9, 0, 1, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0},
        {10, 0, 1, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0},
    };
    static const char *names[] = {"old1", "old2", "old3", "old4", "p6", "p7", "p9", "p10"};
    static const char list[] = "C:\\old.txt\0E:\\b\0";
    for (int k = 0; k < 8; k++) {
        BYTE h[20];
        memcpy(h, heads[k], 20);
        r85_raw(names[k], h, k >= 2 && k < 4 ? list : NULL, sizeof list);
    }
}

static void r85_round(void)
{
    say("-- round 1585: DragQueryFile's reading of a DROPFILES block (acp=%u)\n", GetACP());
    static const wchar_t wl[] = L"C:\\dir\\a.txt\0C:\\Za\x017C\x00F3\x0142\x0107\\g\x0119\x015Bl\x0105.txt\0D:\\\x65E5\x672C\\\x00E9t\x00E9.doc\0";
    static const char al[] = "C:\\caf\xe9.txt\0D:\\b c\\d.txt\0";
    static const wchar_t two[] = L"E:\\one.txt\0E:\\two.txt\0";
    static const wchar_t wempty[] = L"\0E:\\x.txt\0";
    static const char aempty[] = "\0E:\\x.txt\0";
    static const DWORD below[] = {0, 4, 8, 12, 14, 16, 18, 19};
    static const DWORD above[] = {21, 22, 24, 32, 40};
    static const DWORD flags[] = {2, 0x100, 0x80000000, 0xFFFFFFFF};
    char what[40];
    r85_case("w20", 20, 11, 22, 0, 1, wl, sizeof wl, 0);
    r85_case("a20", 20, 11, 22, 0, 0, al, sizeof al, 0);
    for (int k = 0; k < 8; k++) {
        _snprintf_s(what, sizeof what, _TRUNCATE, "w%lu", below[k]);
        r85_case(what, below[k], 3, 4, 0, 1, two, sizeof two, 0);
        _snprintf_s(what, sizeof what, _TRUNCATE, "a%lu", below[k]);
        r85_case(what, below[k], 3, 4, 0, 0, al, sizeof al, 0);
    }
    for (int k = 0; k < 5; k++) {
        _snprintf_s(what, sizeof what, _TRUNCATE, "w%lu", above[k]);
        r85_case(what, above[k], 3, 4, 0, 1, two, sizeof two, 0);
        _snprintf_s(what, sizeof what, _TRUNCATE, "a%lu", above[k]);
        r85_case(what, above[k], 3, 4, 0, 0, al, sizeof al, 0);
    }
    for (int k = 0; k < 4; k++) {
        _snprintf_s(what, sizeof what, _TRUNCATE, "wflag%lx", flags[k]);
        r85_case(what, 20, 3, 4, 0, flags[k], two, sizeof two, 0);
    }
    r85_case("widemarkedansi", 20, 3, 4, 0, 0, two, sizeof two, 0);
    r85_case("ansimarkedwide", 20, 3, 4, 0, 1, al, sizeof al, 0);
    r85_case("wemptyfirst", 20, 3, 4, 0, 1, wempty, sizeof wempty, 0);
    r85_case("aemptyfirst", 20, 3, 4, 0, 0, aempty, sizeof aempty, 0);
    r85_case("nc2", 20, -7, 9, 2, 1, two, sizeof two, 0);
    r85_case("nc1", 20, -7, 9, 1, 0, al, sizeof al, 0);
    r85_case("wslack", 20, 3, 4, 0, 1, two, sizeof two, 20 + sizeof two + 16);
    r85_old();
    /* Last: the list at and past the block's end. */
    r85_case("atend", 20, 3, 4, 0, 1, two, 0, 20);
    r85_case("pastend", 64, 3, 4, 0, 1, two, 0, 40);
    r85_case("faraway", 0x10000000, 3, 4, 0, 1, two, 0, 40);
}
