/* What the system's own controls answer and tell their parent, message by
 * message (#2261, third round): an edit's undo, limits, password
 * character, notifications, clipboard and keys.
 *
 * Each line holds what was done and what came of it, so a test can do the
 * same and compare:
 *
 *   new CLASS style=S ex=E w=W h=H text="T" | ANSWER
 *   msg M w=W l=L                           | ANSWER
 *   str M w=W "T"                           | ANSWER   (lParam a string)
 *   buf M w=W                               | ANSWER   (lParam a buffer)
 *   keys N,N...    these virtual keys are held (none: no key)
 *   clip "T"       the clipboard holds T
 *   getclip | "T"  what it holds now
 *   focus          SetFocus to the control
 *   # NAME         a case begins
 *
 * ANSWER: ret=R notes=[the WM_COMMAND codes, hexadecimal] and, of a
 * buffer, out="T"; of an edit then text, sel, undo (EM_CANUNDO), mod
 * (EM_GETMODIFY), lines and first (EM_GETFIRSTVISIBLELINE).
 *
 * cl /nologo /W3 /MT ctl2261.c   (x64 and x86); ctl2261 SECTION
 * with /DV6 the program has the manifest that gives it comctl32 6's
 * controls.
 */
#ifdef V6
#pragma comment(lib, "comctl32.lib")
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")

static HWND parent, ctl;
static int is_edit;
static char notes[4000];

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM w, LPARAM l)
{
    if (msg == WM_COMMAND && l && strlen(notes) < sizeof notes - 16)
        sprintf(notes + strlen(notes), "%s%x", notes[0] ? " " : "", HIWORD(w));
    return DefWindowProcA(hwnd, msg, w, l);
}

static void quoted(const char *s)
{
    putchar('"');
    for (; *s; s++) {
        if (*s == '\r') printf("\\r");
        else if (*s == '\n') printf("\\n");
        else if (*s == '\t') printf("\\t");
        else if (*s == '"' || *s == '\\') printf("\\%c", *s);
        else if ((unsigned char)*s < 32 || (unsigned char)*s > 126) printf("\\x%02x", (unsigned char)*s);
        else putchar(*s);
    }
    putchar('"');
}

static void state(void)
{
    char text[2000];
    DWORD a = 0, b = 0;
    char kept[sizeof notes];
    if (is_edit) {
        strcpy(kept, notes);
        GetWindowTextA(ctl, text, sizeof text);
        SendMessageA(ctl, EM_GETSEL, (WPARAM)&a, (LPARAM)&b);
        printf(" text=");
        quoted(text);
        printf(" sel=%lu..%lu undo=%d mod=%d lines=%d first=%d", a, b,
               (int)SendMessageA(ctl, EM_CANUNDO, 0, 0), (int)SendMessageA(ctl, EM_GETMODIFY, 0, 0),
               (int)SendMessageA(ctl, EM_GETLINECOUNT, 0, 0), (int)SendMessageA(ctl, EM_GETFIRSTVISIBLELINE, 0, 0));
    }
    printf("\n");
}

static void answer(LRESULT ret)
{
    printf(" | ret=%ld notes=[%s]", (long)ret, notes);
}

static void name(const char *what)
{
    printf("# %s\n", what);
}

static void new_ctl(const char *class, DWORD style, DWORD ex, int w, int h, const char *text)
{
    if (ctl) DestroyWindow(ctl);
    is_edit = !lstrcmpiA(class, "Edit");
    printf("new %s style=%#lx ex=%#lx w=%d h=%d text=", class, style, ex, w, h);
    quoted(text);
    notes[0] = 0;
    ctl = CreateWindowExA(ex, class, text, style | WS_CHILD | WS_VISIBLE, 10, 10, w, h, parent, (HMENU)7, GetModuleHandleA(NULL), NULL);
    answer(ctl != 0);
    state();
}

static void msg(UINT m, WPARAM w, LPARAM l)
{
    LRESULT ret;
    printf("msg %#x w=%ld l=%ld", m, (long)w, (long)l);
    notes[0] = 0;
    ret = SendMessageA(ctl, m, w, l);
    answer(ret);
    state();
}

static void str(UINT m, WPARAM w, const char *text)
{
    LRESULT ret;
    printf("str %#x w=%ld ", m, (long)w);
    quoted(text);
    notes[0] = 0;
    ret = SendMessageA(ctl, m, w, (LPARAM)text);
    answer(ret);
    state();
}

/* EM_GETLINE's buffer starts with its size, 6. */
static void buf(UINT m, WPARAM w)
{
    LRESULT ret;
    char out[600];
    memset(out, 0, sizeof out);
    if (m == EM_GETLINE) *(WORD *)out = 6;
    printf("buf %#x w=%ld", m, (long)w);
    notes[0] = 0;
    ret = SendMessageA(ctl, m, w, (LPARAM)out);
    answer(ret);
    printf(" out=");
    quoted(out);
    state();
}

static void type(const char *text)
{
    for (; *text; text++) msg(WM_CHAR, (unsigned char)*text, 1);
}

static void keys(int a, int b)
{
    BYTE held[256];
    memset(held, 0, sizeof held);
    if (a) held[a] = 0x80;
    if (b) held[b] = 0x80;
    SetKeyboardState(held);
    printf("keys %d,%d\n", a, b);
}

static void clip(const char *text)
{
    HGLOBAL block = GlobalAlloc(GMEM_MOVEABLE, strlen(text) + 1);
    int tries = 0;
    strcpy(GlobalLock(block), text);
    GlobalUnlock(block);
    while (!OpenClipboard(parent) && tries++ < 50) Sleep(20);
    EmptyClipboard();
    SetClipboardData(CF_TEXT, block);
    CloseClipboard();
    printf("clip ");
    quoted(text);
    printf("\n");
}

static void getclip(void)
{
    HANDLE block;
    int tries = 0;
    while (!OpenClipboard(parent) && tries++ < 50) Sleep(20);
    block = GetClipboardData(CF_TEXT);
    printf("getclip | ");
    quoted(block ? (char *)GlobalLock(block) : "");
    if (block) GlobalUnlock(block);
    CloseClipboard();
    printf("\n");
}

static void focus(void)
{
    printf("focus");
    notes[0] = 0;
    SetFocus(ctl);
    answer(GetFocus() == ctl);
    state();
}

#define SINGLE ES_AUTOHSCROLL
#define MULTI (ES_MULTILINE | ES_AUTOHSCROLL | ES_AUTOVSCROLL)

static void undo(DWORD style)
{
    name("undo");
    new_ctl("Edit", style, 0, 200, 60, "one two");
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 3, 3);
    type("ab");
    msg(EM_UNDO, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(WM_UNDO, 0, 0);
    msg(WM_CHAR, 0x1a, 1);
    type("x");
    msg(EM_SETSEL, 0, 0);
    type("y");
    msg(EM_UNDO, 0, 0);
    msg(EM_EMPTYUNDOBUFFER, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(WM_CHAR, 8, 1);
    msg(EM_SETSEL, 4, 4);
    msg(WM_CHAR, 8, 1);
    msg(WM_CHAR, 8, 1);
    msg(EM_UNDO, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 1, 1);
    msg(WM_KEYDOWN, VK_DELETE, 1);
    msg(WM_KEYDOWN, VK_DELETE, 1);
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 1, 3);
    type("q");
    type("r");
    msg(EM_UNDO, 0, 0);
    msg(EM_UNDO, 0, 0);
    name("undo of a replaced selection");
    str(WM_SETTEXT, 0, "hello world");
    msg(EM_SETSEL, 0, 5);
    str(EM_REPLACESEL, 0, "bye");
    msg(EM_UNDO, 0, 0);
    str(WM_SETTEXT, 0, "hello world");
    msg(EM_SETSEL, 0, 5);
    str(EM_REPLACESEL, 1, "bye");
    msg(EM_UNDO, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 2, 2);
    str(EM_REPLACESEL, 1, "");
    msg(EM_SETSEL, 2, 4);
    str(EM_REPLACESEL, 1, "");
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 2, 4);
    msg(WM_CLEAR, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 2, 4);
    msg(WM_CUT, 0, 0);
    getclip();
    msg(EM_UNDO, 0, 0);
    clip("paste");
    msg(EM_SETSEL, 1, 1);
    msg(WM_PASTE, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(EM_SETMODIFY, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(EM_SETREADONLY, 1, 0);
    msg(EM_UNDO, 0, 0);
    msg(WM_CLEAR, 0, 0);
    str(EM_REPLACESEL, 1, "Z");
    msg(EM_SETSEL, 0, 2);
    msg(WM_CUT, 0, 0);
    msg(WM_PASTE, 0, 0);
    msg(WM_CHAR, 'k', 1);
    msg(WM_KEYDOWN, VK_DELETE, 1);
    name("undo of a typed character over a selection, twice");
    new_ctl("Edit", style | ES_UPPERCASE, 0, 200, 60, "abc");
    type("de");
    str(EM_REPLACESEL, 1, "fg");
    msg(EM_UNDO, 0, 0);
}

static void limits(DWORD style)
{
    name("limits");
    new_ctl("Edit", style, 0, 200, 60, "");
    msg(EM_GETLIMITTEXT, 0, 0);
    msg(EM_SETLIMITTEXT, 0, 0);
    msg(EM_GETLIMITTEXT, 0, 0);
    msg(EM_SETLIMITTEXT, 0x7fffffff, 0);
    msg(EM_GETLIMITTEXT, 0, 0);
    msg(EM_SETLIMITTEXT, -1, 0);
    msg(EM_GETLIMITTEXT, 0, 0);
    msg(EM_SETLIMITTEXT, 100000, 0);
    msg(EM_GETLIMITTEXT, 0, 0);
    msg(EM_SETLIMITTEXT, 4, 0);
    msg(EM_GETLIMITTEXT, 0, 0);
    type("abcdef");
    msg(EM_SETSEL, 1, 3);
    type("x");
    str(EM_REPLACESEL, 0, "0123456");
    msg(EM_SETSEL, 0, -1);
    str(EM_REPLACESEL, 0, "0123456");
    msg(EM_SETSEL, 0, 0);
    str(EM_REPLACESEL, 0, "");
    str(WM_SETTEXT, 0, "longer than four");
    type("x");
    msg(EM_SETSEL, 0, -1);
    clip("uvwxyz");
    msg(WM_PASTE, 0, 0);
    msg(WM_PASTE, 0, 0);
    msg(EM_SETLIMITTEXT, 6, 0);
    clip("a\r\nb\r\nc");
    msg(EM_SETSEL, 0, -1);
    msg(WM_PASTE, 0, 0);
    msg(EM_SETSEL, 0, -1);
    str(EM_REPLACESEL, 1, "p\r\nq");
    msg(EM_LINELENGTH, 0, 0);
    msg(EM_LINELENGTH, -1, 0);
}

static void widths(void)
{
    int i;
    name("no ES_AUTOHSCROLL: what the width takes");
    new_ctl("Edit", 0, 0, 60, 20, "");
    for (i = 0; i < 8; i++) msg(WM_CHAR, 'W', 1);
    str(EM_REPLACESEL, 0, "WW");
    str(WM_SETTEXT, 0, "WWWWWWWWWWWW");
    type("i");
    name("no ES_AUTOVSCROLL: what the height takes");
    new_ctl("Edit", ES_MULTILINE | ES_WANTRETURN, 0, 60, 34, "");
    type("a\rb\rc");
    str(EM_REPLACESEL, 0, "\r\nc\r\nd");
    str(WM_SETTEXT, 0, "a\r\nb\r\nc\r\nd");
    msg(EM_SETSEL, 0, 0);
    type("i");
    type("\r");
}

static void settext(DWORD style)
{
    name("WM_SETTEXT");
    new_ctl("Edit", style, 0, 200, 60, "made");
    msg(EM_SETSEL, 1, 3);
    str(WM_SETTEXT, 0, "given");
    msg(EM_SETSEL, 1, 3);
    str(WM_SETTEXT, 0, "given");
    type("k");
    str(WM_SETTEXT, 0, "a\r\nb");
    str(WM_SETTEXT, 0, "a\nb");
    msg(WM_SETTEXT, 0, 0);
    type("k");
    msg(EM_SETSEL, 0, 0);
    msg(WM_CHAR, 8, 1);
    msg(WM_KEYDOWN, VK_RETURN, 1);
    msg(WM_CHAR, 13, 1);
    msg(WM_CHAR, 10, 1);
    msg(WM_CHAR, 9, 1);
    msg(WM_CHAR, 0x1b, 1);
    msg(WM_CHAR, 0x7f, 1);
    msg(WM_CHAR, 1, 1);
    msg(WM_CLEAR, 0, 0);
    msg(WM_GETTEXTLENGTH, 0, 0);
    msg(WM_COPY, 0, 0);
    msg(WM_CUT, 0, 0);
}

static void movement(DWORD style)
{
    static const int moves[] = { VK_HOME, VK_RIGHT, VK_RIGHT, VK_LEFT, VK_DOWN, VK_DOWN, VK_UP, VK_END, VK_RIGHT, VK_UP, VK_NEXT, VK_NEXT, VK_PRIOR, VK_PRIOR, VK_DOWN, VK_LEFT };
    static const char text[] = "one  two, three\r\n\r\nfour five\r\nsix\r\nseven-eight\r\nnine\r\nten\r\neleven";
    const char *shown = style & ES_MULTILINE ? text : "one  two, three-four";
    int i, held;
    for (held = 0; held < 4; held++) {
        name(held == 0 ? "keys" : held == 1 ? "keys with Shift" : held == 2 ? "keys with Ctrl" : "keys with both");
        new_ctl("Edit", style, 0, 200, 50, shown);
        focus();
        keys(held & 1 ? VK_SHIFT : 0, held & 2 ? VK_CONTROL : 0);
        msg(EM_SETSEL, 6, 6);
        for (i = 0; i < sizeof moves / sizeof *moves; i++) msg(WM_KEYDOWN, moves[i], 1);
    }
    keys(0, 0);
    name("keys from a selection");
    new_ctl("Edit", style, 0, 200, 50, shown);
    for (i = 0; i < 4; i++) {
        msg(EM_SETSEL, 5, 8);
        msg(WM_KEYDOWN, VK_LEFT + i, 1);
    }
    name("clipboard keys");
    clip("CC");
    keys(VK_SHIFT, 0);
    msg(EM_SETSEL, 0, 3);
    msg(WM_KEYDOWN, VK_INSERT, 1);
    msg(EM_SETSEL, 0, 3);
    msg(WM_KEYDOWN, VK_DELETE, 1);
    getclip();
    msg(WM_KEYDOWN, VK_DELETE, 1);
    keys(VK_CONTROL, 0);
    msg(EM_SETSEL, 1, 3);
    msg(WM_KEYDOWN, VK_INSERT, 1);
    getclip();
    msg(EM_SETSEL, 1, 1);
    msg(WM_KEYDOWN, VK_DELETE, 1);
    msg(WM_KEYDOWN, VK_BACK, 1);
    msg(WM_CHAR, 0x7f, 1);
    keys(0, 0);
    msg(WM_KEYDOWN, VK_INSERT, 1);
}

static void clicks(DWORD style)
{
    static const int at[] = { 0, 2, 3, 4, 5, 6, 8, 10, 14, 15, 17 };
    int i;
    name("double click");
    new_ctl("Edit", style, 0, 300, 50, "one  two, three-four");
    for (i = 0; i < sizeof at / sizeof *at; i++) {
        LRESULT where = SendMessageA(ctl, EM_POSFROMCHAR, at[i], 0);
        msg(EM_SETSEL, 0, 0);
        printf("at %d\n", at[i]);
        msg(WM_LBUTTONDOWN, 1, where + MAKELONG(1, 3));
        msg(WM_LBUTTONUP, 0, where + MAKELONG(1, 3));
        msg(WM_LBUTTONDBLCLK, 1, where + MAKELONG(1, 3));
        msg(WM_LBUTTONUP, 0, where + MAKELONG(1, 3));
    }
}

static void password(void)
{
    name("password");
    new_ctl("Edit", SINGLE, 0, 200, 20, "secret");
    msg(EM_GETPASSWORDCHAR, 0, 0);
    msg(EM_SETPASSWORDCHAR, '#', 0);
    msg(EM_GETPASSWORDCHAR, 0, 0);
    printf("style | %#lx\n", GetWindowLongA(ctl, GWL_STYLE) & 0xffff);
    clip("before");
    msg(EM_SETSEL, 0, -1);
    msg(WM_COPY, 0, 0);
    getclip();
    msg(WM_CUT, 0, 0);
    msg(EM_SETPASSWORDCHAR, 0, 0);
    msg(EM_GETPASSWORDCHAR, 0, 0);
    printf("style | %#lx\n", GetWindowLongA(ctl, GWL_STYLE) & 0xffff);
    new_ctl("Edit", SINGLE | ES_PASSWORD, 0, 200, 20, "secret");
    msg(EM_GETPASSWORDCHAR, 0, 0);
    msg(EM_SETPASSWORDCHAR, 0, 0);
    printf("style | %#lx\n", GetWindowLongA(ctl, GWL_STYLE) & 0xffff);
    new_ctl("Edit", MULTI | ES_PASSWORD, 0, 200, 40, "secret");
    msg(EM_GETPASSWORDCHAR, 0, 0);
    msg(EM_SETPASSWORDCHAR, 'x', 0);
    msg(EM_GETPASSWORDCHAR, 0, 0);
    printf("style | %#lx\n", GetWindowLongA(ctl, GWL_STYLE) & 0xffff);
    name("numbers");
    new_ctl("Edit", SINGLE | ES_NUMBER, 0, 200, 20, "ab1");
    type("1a2 -");
    clip("3x4");
    msg(WM_PASTE, 0, 0);
    str(EM_REPLACESEL, 0, "y5");
    str(WM_SETTEXT, 0, "z6");
    name("case");
    new_ctl("Edit", SINGLE | ES_LOWERCASE, 0, 200, 20, "AbC");
    type("DeF");
    str(EM_REPLACESEL, 0, "GhI");
    str(WM_SETTEXT, 0, "JkL");
}

static void lines(DWORD style)
{
    static const char text[] = "l0\r\nline one\r\n\r\nline3\r\nl4\r\nl5\r\nl6\r\nl7\r\nl8";
    static const int scrolls[] = { SB_LINEDOWN, SB_PAGEDOWN, SB_PAGEDOWN, SB_LINEUP, SB_PAGEUP, SB_LINEUP, SB_LINEUP, SB_TOP, 99 };
    int i;
    name("lines");
    new_ctl("Edit", style, 0, 200, 50, text);
    for (i = -2; i < 11; i++) msg(EM_LINEINDEX, i, 0);
    for (i = -2; i < 20; i++) msg(EM_LINELENGTH, i, 0);
    msg(EM_LINELENGTH, 1000, 0);
    msg(EM_SETSEL, 5, 16);
    msg(EM_LINELENGTH, -1, 0);
    msg(EM_LINEINDEX, -1, 0);
    msg(EM_LINEFROMCHAR, -1, 0);
    msg(EM_LINEFROMCHAR, 3, 0);
    msg(EM_LINEFROMCHAR, 14, 0);
    msg(EM_LINEFROMCHAR, 1000, 0);
    buf(EM_GETLINE, 0);
    buf(EM_GETLINE, 1);
    buf(EM_GETLINE, 2);
    buf(EM_GETLINE, 40);
    msg(EM_LINESCROLL, 0, 2);
    msg(EM_LINESCROLL, 0, 100);
    msg(EM_LINESCROLL, 0, -100);
    msg(EM_LINESCROLL, 3, 0);
    msg(EM_LINESCROLL, -3, 0);
    for (i = 0; i < sizeof scrolls / sizeof *scrolls; i++) msg(EM_SCROLL, scrolls[i], 0);
    msg(EM_SCROLLCARET, 0, 0);
    msg(EM_FMTLINES, 1, 0);
    msg(EM_FMTLINES, 0, 0);
    msg(EM_GETTHUMB, 0, 0);
    msg(EM_SETTABSTOPS, 0, 0);
    msg(EM_GETWORDBREAKPROC, 0, 0);
    msg(EM_GETIMESTATUS, 1, 0);
    msg(EM_SETMODIFY, 5, 0);
    msg(EM_SETMODIFY, 0, 0);
    msg(EM_SETREADONLY, 1, 0);
    msg(EM_SETREADONLY, 0, 0);
    msg(EM_SETHANDLE, 0, 0);
    msg(WM_GETDLGCODE, 0, 0);
    msg(WM_GETDLGCODE, VK_RETURN, 0);
    msg(WM_GETDLGCODE, VK_TAB, 0);
    msg(WM_GETDLGCODE, VK_ESCAPE, 0);
    msg(WM_GETDLGCODE, 'A', 0);
    msg(WM_ERASEBKGND, 0, 0);
}

static void wrapped(void)
{
    name("wrapped");
    new_ctl("Edit", ES_MULTILINE | ES_AUTOVSCROLL, 0, 100, 50, "aaaa bbbb cccc dddd eeee\r\nffff gggg hhhh iiii\r\njj");
    msg(EM_LINEINDEX, 1, 0);
    msg(EM_LINEINDEX, 2, 0);
    msg(EM_LINELENGTH, 0, 0);
    msg(EM_FMTLINES, 1, 0);
    msg(EM_GETLINECOUNT, 0, 0);
    msg(EM_LINELENGTH, 0, 0);
    msg(EM_FMTLINES, 0, 0);
}

static void focused(DWORD style)
{
    HWND other = CreateWindowExA(0, "Button", "b", WS_CHILD | WS_VISIBLE, 300, 10, 20, 20, parent, 0, 0, 0);
    name("the focus");
    new_ctl("Edit", style, 0, 200, 50, "some text");
    focus();
    SetFocus(other);
    msg(EM_SETSEL, 2, 4);
    focus();
    SetFocus(other);
    msg(EM_SETSEL, 4, 2);
    focus();
    msg(WM_SETFOCUS, 0, 0);
    msg(WM_KILLFOCUS, 0, 0);
    msg(WM_ENABLE, 0, 0);
    DestroyWindow(other);
}

/* The second run's edits: what a deletion does to the undo of what was
 * typed, where words end, the widest text without ES_AUTOHSCROLL, tab
 * stops, keys in wrapped lines. */
static void more_undo(DWORD style)
{
    name("typed, then taken back");
    new_ctl("Edit", style, 0, 300, 60, "one two");
    msg(EM_SETSEL, 3, 3);
    type("abc\b");
    msg(EM_UNDO, 0, 0);
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 3, 3);
    type("de\b\b");
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 3, 3);
    type("fg\b\b\b\b");
    msg(EM_UNDO, 0, 0);
    name("deleted, then typed");
    str(WM_SETTEXT, 0, "one two");
    msg(EM_SETSEL, 5, 5);
    type("\b\bxy");
    msg(EM_UNDO, 0, 0);
    msg(EM_UNDO, 0, 0);
    str(WM_SETTEXT, 0, "one two");
    msg(EM_SETSEL, 2, 5);
    msg(WM_CLEAR, 0, 0);
    msg(EM_SETSEL, 0, 1);
    msg(WM_CLEAR, 0, 0);
    msg(EM_UNDO, 0, 0);
    name("typed, selected, typed over");
    str(WM_SETTEXT, 0, "one two");
    msg(EM_SETSEL, 3, 3);
    type("abc");
    msg(EM_SETSEL, 3, 6);
    type("z");
    msg(EM_UNDO, 0, 0);
    str(WM_SETTEXT, 0, "one two");
    msg(EM_SETSEL, 3, 3);
    type("abc");
    msg(EM_SETSEL, 4, 6);
    msg(WM_KEYDOWN, VK_DELETE, 1);
    msg(EM_UNDO, 0, 0);
    str(WM_SETTEXT, 0, "one two");
    msg(EM_SETSEL, 3, 3);
    type("abc");
    msg(EM_SETSEL, 3, 4);
    msg(WM_KEYDOWN, VK_DELETE, 1);
    msg(EM_UNDO, 0, 0);
    name("pasted first of all");
    str(WM_SETTEXT, 0, "one two");
    clip("PP");
    msg(EM_SETSEL, 4, 4);
    msg(WM_PASTE, 0, 0);
    type("q");
    msg(EM_UNDO, 0, 0);
    msg(EM_SETSEL, 7, 7);
    str(EM_REPLACESEL, 1, "end");
    msg(EM_UNDO, 0, 0);
    msg(WM_SYSKEYDOWN, VK_BACK, 0x20000001);
    msg(WM_SYSCHAR, VK_BACK, 0x20000001);
    name("typed on both sides of a line break");
    str(WM_SETTEXT, 0, "ab");
    msg(EM_SETSEL, 1, 1);
    type("x\ry");
    msg(EM_UNDO, 0, 0);
}

static void words(DWORD style)
{
    static const char text[] = "C:\\dir\\file.txt a/b (x) it's e-mail 3-4 a,b  tab\tx [q]r end.  ";
    int i;
    name("words");
    new_ctl("Edit", style, 0, 400, 50, text);
    keys(VK_CONTROL, 0);
    for (i = 0; i < 24; i++) msg(WM_KEYDOWN, VK_RIGHT, 1);
    for (i = 0; i < 24; i++) msg(WM_KEYDOWN, VK_LEFT, 1);
    keys(0, 0);
}

static void more_lines(void)
{
    int i;
    static const char *kept[] = { "iiiiiiiiiiiiiiiiiiiiiiiiiiiiii", "WWWWWWWWWWWW" };
    static const DWORD aligned[] = { ES_LEFT, ES_CENTER, ES_RIGHT, ES_PASSWORD };
    name("the widest text a single line without ES_AUTOHSCROLL takes");
    for (i = 0; i < 4; i++) {
        new_ctl("Edit", aligned[i], 0, 57, 20, "");
        str(EM_REPLACESEL, 0, kept[0]);
        new_ctl("Edit", aligned[i], 0, 56, 20, "");
        str(EM_REPLACESEL, 0, kept[1]);
        type("W");
        new_ctl("Edit", aligned[i], 0, 55, 20, "");
        str(EM_REPLACESEL, 0, kept[1]);
        clip("Wi");
        msg(WM_PASTE, 0, 0);
    }
    name("a multiline edit full of lines");
    new_ctl("Edit", ES_MULTILINE | WS_VSCROLL, 0, 60, 34, "a\r\nb");
    msg(EM_SETSEL, 4, 4);
    type("\rc");
    new_ctl("Edit", ES_MULTILINE, 0, 60, 34, "a\r\nb");
    msg(EM_SETSEL, 0, 1);
    type("\r");
    str(EM_REPLACESEL, 1, "wrapped words here");
    msg(EM_UNDO, 0, 0);
    new_ctl("Edit", ES_MULTILINE, 0, 60, 10, "");
    type("ab\r");
    name("keys in wrapped lines");
    new_ctl("Edit", ES_MULTILINE | ES_AUTOVSCROLL, 0, 100, 50, "aaaa bbbb cccc dddd eeee\r\nffff");
    msg(WM_KEYDOWN, VK_END, 1);
    msg(WM_KEYDOWN, VK_END, 1);
    msg(WM_KEYDOWN, VK_RIGHT, 1);
    msg(WM_KEYDOWN, VK_LEFT, 1);
    msg(EM_SETSEL, 15, 15);
    msg(EM_LINEFROMCHAR, 15, 0);
    msg(EM_LINEFROMCHAR, -1, 0);
    msg(EM_LINELENGTH, 15, 0);
    msg(WM_KEYDOWN, VK_HOME, 1);
    msg(WM_KEYDOWN, VK_END, 1);
    msg(WM_KEYDOWN, VK_UP, 1);
    msg(WM_KEYDOWN, VK_DOWN, 1);
    msg(WM_KEYDOWN, VK_DOWN, 1);
    new_ctl("Edit", ES_MULTILINE | ES_AUTOVSCROLL, 0, 40, 50, "aaaaaaaaaaaaaaaa b");
    msg(EM_LINEINDEX, 1, 0);
    msg(EM_LINELENGTH, 0, 0);
    name("the place along the line Up and Down keep");
    new_ctl("Edit", MULTI, 0, 200, 100, "iiiiiiii\r\nWWWW\r\niiiiiiiiiiiiiiiii\r\nWW\r\niiiiiiiiiiiiiiiii");
    msg(WM_KEYDOWN, VK_END, 1);
    for (i = 0; i < 4; i++) msg(WM_KEYDOWN, VK_DOWN, 1);
    for (i = 0; i < 4; i++) msg(WM_KEYDOWN, VK_UP, 1);
    name("scrolling to the ends");
    new_ctl("Edit", MULTI | WS_VSCROLL, 0, 200, 50, "0\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6");
    msg(EM_SCROLL, SB_LINEUP, 0);
    msg(EM_SCROLL, SB_PAGEUP, 0);
    msg(EM_LINESCROLL, 0, 3);
    msg(EM_SCROLL, SB_PAGEDOWN, 0);
    msg(EM_SCROLL, SB_PAGEDOWN, 0);
    msg(EM_SCROLL, SB_LINEDOWN, 0);
    msg(EM_LINESCROLL, 0, -3);
    msg(EM_SCROLL, SB_PAGEUP, 0);
    msg(WM_VSCROLL, SB_PAGEDOWN, 0);
    msg(WM_VSCROLL, SB_LINEDOWN, 0);
    msg(WM_VSCROLL, SB_BOTTOM, 0);
    msg(WM_VSCROLL, SB_TOP, 0);
    msg(WM_VSCROLL, SB_ENDSCROLL, 0);
    msg(EM_SETSEL, 0, 0);
    msg(WM_KEYDOWN, VK_PRIOR, 1);
    msg(EM_SETSEL, 3, 3);
    msg(WM_KEYDOWN, VK_PRIOR, 1);
    msg(EM_SETSEL, 15, 15);
    msg(WM_KEYDOWN, VK_NEXT, 1);
    msg(WM_KEYDOWN, VK_NEXT, 1);
    name("tab stops");
    new_ctl("Edit", MULTI, 0, 300, 50, "a\tb\tc\r\nabcdefghijk\tx");
    for (i = 0; i < 4; i++) msg(EM_POSFROMCHAR, i, 0);
    msg(EM_POSFROMCHAR, 18, 0);
    i = 16;
    msg(EM_SETTABSTOPS, 1, (LPARAM)&i);
    for (i = 0; i < 4; i++) msg(EM_POSFROMCHAR, i, 0);
    msg(EM_POSFROMCHAR, 18, 0);
}

/* `rect | X Y W H style=S ex=E`: the control in its parent. */
static void rect(void)
{
    RECT r;
    GetWindowRect(ctl, &r);
    MapWindowPoints(0, parent, (POINT *)&r, 2);
    printf("rect | %ld %ld %ld %ld style=0x%lx ex=0x%lx\n", r.left, r.top, r.right - r.left, r.bottom - r.top,
           GetWindowLongA(ctl, GWL_STYLE), GetWindowLongA(ctl, GWL_EXSTYLE));
}

/* `enable N | ANSWER`: EnableWindow. */
static void enable(int on)
{
    BOOL was;
    notes[0] = 0;
    was = EnableWindow(ctl, on);
    printf("enable %d", on);
    answer(was);
    printf("\n");
}

static void statics(void)
{
    static const DWORD kinds[] = { 0, 1, 2, 3, 4, 7, 0xB, 0xC, 0xD, 0xE, 0xF, 0x10, 0x11, 0x12 };
    HBITMAP bitmap = CreateBitmap(20, 10, 1, 1, NULL);
    HICON icon = LoadIconA(NULL, (LPCSTR)IDI_APPLICATION);
    int i, notify;
    LRESULT was;
    for (notify = 0; notify < 2; notify++) {
        name(notify ? "static with SS_NOTIFY" : "static");
        for (i = 0; i < (int)(sizeof kinds / sizeof *kinds); i++) {
            new_ctl("Static", kinds[i] | (notify ? SS_NOTIFY : 0), 0, 60, 30, "");
            msg(WM_NCHITTEST, 0, 0);
            msg(WM_LBUTTONDOWN, 1, 0x50005);
            msg(WM_LBUTTONUP, 0, 0x50005);
            msg(WM_LBUTTONDBLCLK, 1, 0x50005);
            msg(WM_NCLBUTTONDBLCLK, 1, 0x50005);
            enable(0);
            enable(0);
            enable(1);
            msg(WM_GETDLGCODE, 0, 0);
        }
    }
    name("static made, its place and styles");
    for (i = 0; i < 0x13; i++) {
        new_ctl("Static", i, 0, 60, 30, "");
        rect();
        new_ctl("Static", i | SS_SUNKEN, 0, 60, 30, "");
        rect();
    }
    name("static given an image");
    for (i = 0; i < 4; i++) {
        static const DWORD more[] = { 0, SS_CENTERIMAGE, SS_REALSIZECONTROL, SS_SUNKEN };
        new_ctl("Static", SS_BITMAP | more[i], 0, 60, 30, "");
        was = SendMessageA(ctl, STM_SETIMAGE, IMAGE_BITMAP, (LPARAM)bitmap);
        printf("bitmap 20 10 | was=%d now=%d icon=%d\n", was != 0, SendMessageA(ctl, STM_GETIMAGE, IMAGE_BITMAP, 0) == (LRESULT)bitmap,
               SendMessageA(ctl, STM_GETIMAGE, IMAGE_ICON, 0) != 0);
        rect();
        new_ctl("Static", SS_ICON | more[i], 0, 60, 30, "");
        was = SendMessageA(ctl, STM_SETIMAGE, IMAGE_ICON, (LPARAM)icon);
        printf("icon 32 32 | was=%d now=%d bitmap=%d\n", was != 0, SendMessageA(ctl, STM_GETIMAGE, IMAGE_ICON, 0) == (LRESULT)icon,
               SendMessageA(ctl, STM_GETIMAGE, IMAGE_BITMAP, 0) != 0);
        rect();
    }
}

static void lists(void)
{
    static const DWORD kinds[] = { 0, LBS_MULTIPLESEL, LBS_EXTENDEDSEL };
    int i, j;
    for (i = 0; i < 3; i++) {
        name("list box's anchor and caret");
        new_ctl("ListBox", kinds[i] | LBS_NOTIFY, 0, 100, 100, "");
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        for (j = 0; j < 5; j++) str(LB_ADDSTRING, 0, "item");
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        msg(LB_SETANCHORINDEX, 2, 0);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_SETANCHORINDEX, 9, 0);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_SETANCHORINDEX, -1, 0);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_SETCARETINDEX, 3, 0);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        msg(LB_SETCURSEL, 1, 0);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        msg(LB_SETSEL, 1, 2);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        msg(LB_SELITEMRANGE, 1, MAKELPARAM(1, 3));
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETSELCOUNT, 0, 0);
        msg(WM_LBUTTONDOWN, 1, MAKELPARAM(5, 5));
        msg(WM_LBUTTONUP, 0, MAKELPARAM(5, 5));
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        msg(WM_KEYDOWN, VK_DOWN, 1);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        msg(LB_DELETESTRING, 0, 0);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
        msg(LB_RESETCONTENT, 0, 0);
        msg(LB_GETANCHORINDEX, 0, 0);
        msg(LB_GETCARETINDEX, 0, 0);
    }
    for (i = 1; i < 4; i++) {
        name("combo's dropped width");
        new_ctl("ComboBox", i, 0, 100, 100, "");
        msg(CB_GETDROPPEDWIDTH, 0, 0);
        msg(CB_SETDROPPEDWIDTH, 50, 0);
        msg(CB_GETDROPPEDWIDTH, 0, 0);
        msg(CB_SETDROPPEDWIDTH, 200, 0);
        msg(CB_GETDROPPEDWIDTH, 0, 0);
        msg(CB_SETDROPPEDWIDTH, 0, 0);
        msg(CB_GETDROPPEDWIDTH, 0, 0);
        msg(CB_SETDROPPEDWIDTH, -5, 0);
        msg(CB_GETDROPPEDWIDTH, 0, 0);
        msg(CB_SETDROPPEDWIDTH, 90, 0);
        msg(CB_SHOWDROPDOWN, 1, 0);
        msg(CB_GETDROPPEDWIDTH, 0, 0);
        if (i > 1) {
            COMBOBOXINFO info = { sizeof info };
            RECT a, b;
            GetComboBoxInfo(ctl, &info);
            GetWindowRect(ctl, &a);
            GetWindowRect(info.hwndList, &b);
            printf("list | x=%ld width=%ld\n", b.left - a.left, b.right - b.left);
            msg(CB_SHOWDROPDOWN, 0, 0);
            msg(CB_SETDROPPEDWIDTH, 200, 0);
            msg(CB_SHOWDROPDOWN, 1, 0);
            GetWindowRect(info.hwndList, &b);
            printf("list | x=%ld width=%ld\n", b.left - a.left, b.right - b.left);
            msg(CB_SHOWDROPDOWN, 0, 0);
        }
        msg(WM_LBUTTONUP, 0, MAKELPARAM(5, 5));
        msg(WM_KEYDOWN, VK_LEFT, 1);
        msg(WM_CHAR, 'a', 1);
        msg(WM_SIZE, 0, 0);
    }
}

/* `range BAR | ret=R MIN MAX`, `info BAR | ret=R min max page pos` */
static void range(int bar)
{
    int a = -7, b = -7;
    BOOL ret;
    SetLastError(0);
    ret = GetScrollRange(ctl, bar, &a, &b);
    printf("range %d | ret=%d %d %d error=%lu\n", bar, ret, a, b, GetLastError());
}

static void scrolls(void)
{
    static const DWORD styles[] = { 0, WS_HSCROLL, WS_VSCROLL, WS_HSCROLL | WS_VSCROLL };
    int i;
    for (i = 0; i < 4; i++) {
        name("a window's scroll ranges");
        new_ctl("ctl2261", styles[i], 0, 100, 100, "");
        range(SB_HORZ);
        range(SB_VERT);
        printf("setrange 1 2 5 | %d\n", SetScrollRange(ctl, SB_VERT, 2, 5, FALSE));
        range(SB_HORZ);
        range(SB_VERT);
        rect();
        printf("setrange 1 0 0 | %d\n", SetScrollRange(ctl, SB_VERT, 0, 0, FALSE));
        range(SB_HORZ);
        range(SB_VERT);
        rect();
    }
    for (i = 0; i < 2; i++) {
        name("a scroll bar control's");
        new_ctl("ScrollBar", i, 0, 100, 100, "");
        range(SB_CTL);
        range(SB_HORZ);
        range(SB_VERT);
        msg(SBM_GETPOS, 0, 0);
        msg(SBM_SETRANGE, 0, 100);
        msg(SBM_SETPOS, 30, 0);
        msg(SBM_SETPOS, 40, 0);
        msg(SBM_SETRANGE, 0, 20);
        msg(SBM_GETPOS, 0, 0);
        printf("arrows 3 | %d\n", EnableScrollBar(ctl, SB_CTL, ESB_DISABLE_BOTH));
        rect();
        printf("arrows 3 | %d\n", EnableScrollBar(ctl, SB_CTL, ESB_DISABLE_BOTH));
        printf("arrows 0 | %d\n", EnableScrollBar(ctl, SB_CTL, ESB_ENABLE_BOTH));
        rect();
        printf("arrows 1 | %d\n", EnableScrollBar(ctl, SB_CTL, ESB_DISABLE_LTUP));
        rect();
        enable(0);
        enable(1);
    }
}

/* `KIND ARGS | style=S color=C hatch=H`, or `| 0 error=E` */
static void brush(HBRUSH handle, HANDLE bitmap)
{
    LOGBRUSH lb = { 0 };
    if (!handle) {
        printf(" | 0 error=%lu\n", GetLastError());
        return;
    }
    GetObjectA(handle, sizeof lb, &lb);
    printf(" | style=%u color=0x%lx hatch=", lb.lbStyle, lb.lbColor);
    if (bitmap && lb.lbHatch == (ULONG_PTR)bitmap) printf("the bitmap\n");
    else if (lb.lbHatch > 0xFFFF) printf("a pointer\n");
    else printf("%lu\n", (unsigned long)lb.lbHatch);
}

static void brushes(void)
{
    static struct { BITMAPINFOHEADER h; DWORD colors[2]; BYTE bits[16 * 16 * 4]; } dib;
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bitmap = CreateBitmap(8, 8, 1, 1, NULL), page;
    BITMAPINFO info = { { sizeof info.bmiHeader, 16, -16, 1, 32, BI_RGB } };
    HGLOBAL global;
    DWORD *pixels;
    LOGBRUSH lb;
    int i, k;
    name("hatch brushes");
    for (i = -1; i < 16; i++) {
        SetLastError(0);
        printf("hatch %d", i);
        brush(CreateHatchBrush(i, 0x123456), NULL);
    }
    name("indirect brushes");
    for (i = 0; i < 10; i++) {
        lb.lbStyle = i;
        lb.lbColor = i == BS_PATTERN || i == BS_HATCHED || i == BS_SOLID ? 0x123456 : 0;
        lb.lbHatch = i == BS_PATTERN || i == 7 ? (ULONG_PTR)bitmap : i == BS_HATCHED ? 7 : 0;
        SetLastError(0);
        printf("indirect %d", i);
        brush(CreateBrushIndirect(&lb), bitmap);
    }
    SetLastError(0);
    printf("pattern");
    brush(CreatePatternBrush(bitmap), bitmap);
    SetLastError(0);
    printf("pattern of none");
    brush(CreatePatternBrush(NULL), bitmap);
    name("brushes of a packed DIB");
    page = CreateDIBSection(dc, &info, DIB_RGB_COLORS, (void **)&pixels, NULL, 0);
    SelectObject(dc, page);
    dib.h.biSize = sizeof dib.h;
    dib.h.biWidth = 16;
    dib.h.biHeight = 16;
    dib.h.biPlanes = 1;
    dib.h.biBitCount = 32;
    for (i = 0; i < 16 * 16; i++) *(DWORD *)((BYTE *)(&dib.h + 1) + i * 4) = 0x010203 * (i % 80 + 1);
    global = GlobalAlloc(GMEM_MOVEABLE, sizeof dib);
    memcpy(GlobalLock(global), &dib, sizeof dib);
    GlobalUnlock(global);
    for (k = 0; k < 3; k++) {
        HBRUSH made;
        lb.lbStyle = k == 0 ? BS_DIBPATTERNPT : BS_DIBPATTERN;
        lb.lbColor = DIB_RGB_COLORS;
        lb.lbHatch = k == 0 ? (ULONG_PTR)&dib : (ULONG_PTR)global;
        SetLastError(0);
        made = k == 2 ? CreateDIBPatternBrush(global, DIB_RGB_COLORS) : CreateBrushIndirect(&lb);
        printf("dib %s", k == 0 ? "at a pointer" : k == 1 ? "in a global" : "of CreateDIBPatternBrush");
        brush(made, NULL);
        SelectObject(dc, made);
        PatBlt(dc, 0, 0, 16, 16, PATCOPY);
        GdiFlush();
        printf("pixels | %06lx %06lx %06lx %06lx\n", pixels[0] & 0xFFFFFF, pixels[1] & 0xFFFFFF, pixels[16] & 0xFFFFFF, pixels[255] & 0xFFFFFF);
    }
}

/* `draw FORMAT COUNT "TEXT" | ret=R L T R B`: DrawText in 10,10 to 110,60 */
static void draws(void)
{
    static const UINT formats[] = { DT_CALCRECT, 0, DT_CALCRECT | DT_SINGLELINE, DT_SINGLELINE, DT_CALCRECT | DT_SINGLELINE | DT_BOTTOM,
        DT_CALCRECT | DT_SINGLELINE | DT_VCENTER, DT_SINGLELINE | DT_VCENTER, DT_CALCRECT | DT_WORDBREAK, DT_CALCRECT | DT_EXTERNALLEADING };
    static const char *const texts[] = { "", " ", "\n", "one two" };
    HDC dc = CreateCompatibleDC(NULL);
    int f, t, k;
    name("DrawText");
    for (t = 0; t < 4; t++) for (f = 0; f < 9; f++) for (k = 0; k < 2; k++) {
        RECT r = { 10, 10, 110, 60 };
        int count = k ? 0 : -1, ret;
        ret = DrawTextA(dc, texts[t], count, &r, formats[f]);
        printf("draw 0x%x %d ", formats[f], count);
        quoted(texts[t]);
        printf(" | ret=%d %ld %ld %ld %ld\n", ret, r.left, r.top, r.right, r.bottom);
        SetRect(&r, 10, 10, 110, 60);
        ret = DrawTextExA(dc, (char *)texts[t], count, &r, formats[f], NULL);
        printf("drawex 0x%x %d ", formats[f], count);
        quoted(texts[t]);
        printf(" | ret=%d %ld %ld %ld %ld\n", ret, r.left, r.top, r.right, r.bottom);
    }
}

int main(int argc, char **argv)
{
    const char *section = argc > 1 ? argv[1] : "";
    WNDCLASSA wc = { 0 };
    MSG m;
    wc.lpfnWndProc = parent_proc;
    wc.lpszClassName = "ctl2261";
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.hInstance = GetModuleHandleA(NULL);
    RegisterClassA(&wc);
    parent = CreateWindowExA(0, "ctl2261", "ctl2261", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 500, 400, 0, 0, wc.hInstance, NULL);
    SetForegroundWindow(parent);
    while (PeekMessageA(&m, 0, 0, 0, PM_REMOVE)) DispatchMessageA(&m);
    if (!strcmp(section, "edit1")) {
        undo(SINGLE);
        limits(SINGLE);
        widths();
        settext(SINGLE);
        movement(SINGLE);
        clicks(SINGLE);
        password();
        lines(SINGLE);
        focused(SINGLE);
    }
    if (!strcmp(section, "editm")) {
        undo(MULTI);
        limits(MULTI);
        settext(MULTI);
        settext(MULTI | ES_WANTRETURN);
        movement(MULTI);
        clicks(MULTI);
        lines(MULTI);
        wrapped();
        focused(MULTI);
    }
    if (!strcmp(section, "edit2")) {
        more_undo(SINGLE);
        more_undo(MULTI);
        words(SINGLE);
        words(MULTI);
        more_lines();
    }
    if (!strcmp(section, "static")) statics();
    if (!strcmp(section, "list")) lists();
    if (!strcmp(section, "scroll")) scrolls();
    if (!strcmp(section, "brush")) brushes();
    if (!strcmp(section, "draw")) draws();
    fflush(stdout);
    return 0;
}
