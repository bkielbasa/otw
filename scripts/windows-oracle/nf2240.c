/* nf2240.c (#2240, #2243): which common control asks its parent
   WM_NOTIFYFORMAT and when, and whether its notifications are the A or
   the W ones afterwards.

   nf2240.exe PART, one part per process:
     ask     every control class under parents of an A and a W class that
             answer 0, NFR_ANSI, NFR_UNICODE, 5 or as DefWindowProc: the
             questions as it is made, CCM_GETUNICODEFORMAT, what it
             answers to a child's NF_QUERY, the notifications it sends;
             the same once the parent's answer changed, after NF_REQUERY,
             and after CCM_SETUNICODEFORMAT
     def     what DefWindowProcA/W and the system's window classes answer
     nested  a control in a rebar, pager, static, tab or toolbar
     dialog  a control of a dialog template, A and W, and what its
             dialog procedure may answer
     moved   SetParent, TB_SETPARENT, a list view that is no child
     cbex    a ComboBoxEx32's CBEN_* structures in both forms

   Built without CP_V6: comctl32 5.82; with it: version 6.
   Codes are printed as numbers, no handles or addresses. */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>

#ifdef CP_V6
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

#define DEFAULT_ANSWER (-1)

static int answer;      /* what the parent answers WM_NOTIFYFORMAT */
static char events[4096]; /* what the parent heard since it was emptied */
static int details;     /* part cbex: the structures too */
static HWND second;     /* part moved: the other parent, "2:" in what was heard */

static const char *class_of(HWND h) {
    static char buf[4][48];
    static int turn;
    char *out = buf[turn++ & 3];
    if (!h) return "0";
    if (!GetClassNameA(h, out, 48)) strcpy(out, "?");
    return out;
}

static void event(const char *text) {
    if (strlen(events) + strlen(text) + 2 < sizeof events) {
        strcat(events, " ");
        strcat(events, text);
    }
}

static const char *heard(void) {
    static char out[4096];
    strcpy(out, events[0] ? events : " -");
    events[0] = 0;
    return out;
}

static void combo_details(NMHDR *hdr) {
    int wide = hdr->code == CBEN_GETDISPINFOW || hdr->code == CBEN_ENDEDITW;
    if (hdr->code == CBEN_GETDISPINFOA || hdr->code == CBEN_GETDISPINFOW) {
        NMCOMBOBOXEXW *n = (NMCOMBOBOXEXW *)hdr;
        printf("    GETDISPINFO%c mask %x iItem %d cchTextMax %d text %s lParam %d\n", wide ? 'W' : 'A', n->ceItem.mask, (int)n->ceItem.iItem, n->ceItem.cchTextMax,
               !n->ceItem.pszText ? "null" : n->ceItem.pszText == LPSTR_TEXTCALLBACKW ? "callback" : "buffer", (int)n->ceItem.lParam);
        if ((n->ceItem.mask & CBEIF_TEXT) && n->ceItem.pszText && n->ceItem.pszText != LPSTR_TEXTCALLBACKW) {
            if (wide) wcscpy(n->ceItem.pszText, L"w\x20ac t");
            else strcpy((char *)n->ceItem.pszText, "a\x80 t");
        }
        if (n->ceItem.mask & CBEIF_IMAGE) n->ceItem.iImage = 0;
        if (n->ceItem.mask & CBEIF_SELECTEDIMAGE) n->ceItem.iSelectedImage = 0;
        if (n->ceItem.mask & CBEIF_INDENT) n->ceItem.iIndent = 0;
    } else if (hdr->code == CBEN_ENDEDITA) {
        NMCBEENDEDITA *n = (NMCBEENDEDITA *)hdr;
        printf("    ENDEDITA changed %d selection %d why %d text", n->fChanged, n->iNewSelection, n->iWhy);
        for (const char *c = n->szText; *c; c++) printf(" %02x", (unsigned char)*c);
        printf("\n");
    } else if (hdr->code == CBEN_ENDEDITW) {
        NMCBEENDEDITW *n = (NMCBEENDEDITW *)hdr;
        printf("    ENDEDITW changed %d selection %d why %d text", n->fChanged, n->iNewSelection, n->iWhy);
        for (const WCHAR *c = n->szText; *c; c++) printf(" %04x", *c);
        printf("\n");
    } else {
        printf("    code %d\n", (int)hdr->code);
    }
}

/* What a parent does with the messages of interest; 1: answered. */
static int parent_hears(HWND h, UINT m, WPARAM w, LPARAM l, LRESULT *result) {
    char line[96];
    if (m == WM_NOTIFYFORMAT) {
        sprintf(line, "%s%s<%s>", h == second ? "2:" : "", l == NF_QUERY ? "QUERY" : l == NF_REQUERY ? "REQUERY" : "?", class_of((HWND)w));
        event(line);
        if (answer == DEFAULT_ANSWER) return 0;
        *result = answer;
        return 1;
    }
    if (m == WM_NOTIFY) {
        NMHDR *hdr = (NMHDR *)l;
        int code = (int)hdr->code;
        *result = 0;
        /* (Not the drawing's, the pointer's and the colours'.) */
        if (code == NM_CUSTOMDRAW || code == NM_SETCURSOR || code == NM_NCHITTEST) return 1;
        sprintf(line, "%s%d", h == second ? "2:" : "", code);
        event(line);
        if (details) combo_details(hdr);
        /* (No label is edited.) */
        if (code == LVN_BEGINLABELEDITA || code == LVN_BEGINLABELEDITW || code == TVN_BEGINLABELEDITA || code == TVN_BEGINLABELEDITW) *result = 1;
        return 1;
    }
    return 0;
}

static LRESULT CALLBACK proc_a(HWND h, UINT m, WPARAM w, LPARAM l) {
    LRESULT r;
    return parent_hears(h, m, w, l, &r) ? r : DefWindowProcA(h, m, w, l);
}
static LRESULT CALLBACK proc_w(HWND h, UINT m, WPARAM w, LPARAM l) {
    LRESULT r;
    return parent_hears(h, m, w, l, &r) ? r : DefWindowProcW(h, m, w, l);
}
/* An A class whose procedure uses DefWindowProcW, and the other way. */
static LRESULT CALLBACK proc_aw(HWND h, UINT m, WPARAM w, LPARAM l) { return DefWindowProcW(h, m, w, l); }
static LRESULT CALLBACK proc_wa(HWND h, UINT m, WPARAM w, LPARAM l) { return DefWindowProcA(h, m, w, l); }

static void classes(void) {
    WNDCLASSA a = {0};
    WNDCLASSW w = {0};
    a.lpfnWndProc = proc_a;
    a.hInstance = w.hInstance = GetModuleHandleA(NULL);
    a.hbrBackground = w.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    a.lpszClassName = "parentA";
    RegisterClassA(&a);
    a.lpfnWndProc = proc_aw;
    a.lpszClassName = "parentAW";
    RegisterClassA(&a);
    w.lpfnWndProc = proc_w;
    w.lpszClassName = L"parentW";
    RegisterClassW(&w);
    w.lpfnWndProc = proc_wa;
    w.lpszClassName = L"parentWA";
    RegisterClassW(&w);
}

static HWND parent_window(int wide) {
    HWND h = wide ? CreateWindowExW(0, L"parentW", L"p", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 20, 20, 500, 400, NULL, NULL, GetModuleHandleW(NULL), NULL)
                  : CreateWindowExA(0, "parentA", "p", WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN, 20, 20, 500, 400, NULL, NULL, GetModuleHandleA(NULL), NULL);
    events[0] = 0;
    return h;
}

static HWND control(int wide, const char *class_name, DWORD style, HWND parent) {
    WCHAR name[64];
    if (!wide) return CreateWindowExA(0, class_name, "", style, 0, 0, 300, 120, parent, (HMENU)(style & WS_CHILD ? 7 : 0), GetModuleHandleA(NULL), NULL);
    MultiByteToWideChar(CP_ACP, 0, class_name, -1, name, 64);
    return CreateWindowExW(0, name, L"", style, 0, 0, 300, 120, parent, (HMENU)(style & WS_CHILD ? 7 : 0), GetModuleHandleW(NULL), NULL);
}

/* The controls: a short name, the class, its style. */
static const struct { const char *name, *class_name; DWORD style; } CONTROLS[] = {
    {"list", WC_LISTVIEWA, LVS_REPORT | LVS_EDITLABELS},
    {"list icon", WC_LISTVIEWA, LVS_ICON},
    {"list data", WC_LISTVIEWA, LVS_REPORT | LVS_OWNERDATA},
    {"tree", WC_TREEVIEWA, TVS_EDITLABELS | TVS_HASBUTTONS},
    {"header", WC_HEADERA, HDS_HORZ | HDS_BUTTONS},
    {"toolbar", TOOLBARCLASSNAMEA, TBSTYLE_TOOLTIPS | CCS_NORESIZE},
    {"toolbar plain", TOOLBARCLASSNAMEA, CCS_NORESIZE},
    {"status", STATUSCLASSNAMEA, 0},
    {"status tips", STATUSCLASSNAMEA, SBARS_TOOLTIPS},
    {"tab", WC_TABCONTROLA, 0},
    {"tab tips", WC_TABCONTROLA, TCS_TOOLTIPS},
    {"rebar", REBARCLASSNAMEA, 0},
    {"comboex", WC_COMBOBOXEXA, CBS_DROPDOWN},
    {"comboex list", WC_COMBOBOXEXA, CBS_DROPDOWNLIST},
    {"date", DATETIMEPICK_CLASSA, 0},
    {"month", MONTHCAL_CLASSA, 0},
    {"trackbar", TRACKBAR_CLASSA, 0},
    {"trackbar tips", TRACKBAR_CLASSA, TBS_TOOLTIPS},
    {"updown", UPDOWN_CLASSA, 0},
    {"progress", PROGRESS_CLASSA, 0},
    {"ip", WC_IPADDRESSA, 0},
    {"pager", WC_PAGESCROLLERA, 0},
    {"hotkey", HOTKEY_CLASSA, 0},
    {"animate", ANIMATE_CLASSA, 0},
    {"font", WC_NATIVEFONTCTLA, 0},
    {"link", "SysLink", 0},
    {"button", "Button", 0},
    {"edit", "Edit", 0},
    {"static", "Static", 0},
};

static void column(HWND h) {
    LVCOLUMNA c = {0};
    c.mask = LVCF_TEXT | LVCF_WIDTH;
    c.pszText = "col";
    c.cx = 80;
    SendMessageA(h, LVM_INSERTCOLUMNA, 0, (LPARAM)&c);
}

/* Give the control what its notifications are about. */
static void fill(HWND h, const char *name) {
    if (!strncmp(name, "list", 4)) {
        LVITEMA item = {0};
        if (!strstr(name, "icon")) column(h);
        if (strstr(name, "data")) {
            SendMessageA(h, LVM_SETITEMCOUNT, 5, 0);
            return;
        }
        item.mask = LVIF_TEXT;
        item.pszText = LPSTR_TEXTCALLBACKA;
        SendMessageA(h, LVM_INSERTITEMA, 0, (LPARAM)&item);
    } else if (!strcmp(name, "tree")) {
        TVINSERTSTRUCTA item = {0};
        item.hParent = TVI_ROOT;
        item.hInsertAfter = TVI_LAST;
        item.item.mask = TVIF_TEXT;
        item.item.pszText = LPSTR_TEXTCALLBACKA;
        SendMessageA(h, TVM_INSERTITEMA, 0, (LPARAM)&item);
        SendMessageA(h, TVM_INSERTITEMA, 0, (LPARAM)&item);
    } else if (!strcmp(name, "header")) {
        HDITEMA item = {0};
        item.mask = HDI_TEXT | HDI_WIDTH;
        item.pszText = LPSTR_TEXTCALLBACKA;
        item.cxy = 80;
        SendMessageA(h, HDM_INSERTITEMA, 0, (LPARAM)&item);
    } else if (!strncmp(name, "toolbar", 7)) {
        TBBUTTON b = {0};
        SendMessageA(h, TB_BUTTONSTRUCTSIZE, sizeof b, 0);
        b.iBitmap = I_IMAGECALLBACK;
        b.idCommand = 100;
        b.fsState = TBSTATE_ENABLED;
        SendMessageA(h, TB_ADDBUTTONSA, 1, (LPARAM)&b);
    } else if (!strncmp(name, "tab", 3)) {
        TCITEMA item = {0};
        item.mask = TCIF_TEXT;
        item.pszText = "tab";
        SendMessageA(h, TCM_INSERTITEMA, 0, (LPARAM)&item);
    } else if (!strncmp(name, "comboex", 7)) {
        COMBOBOXEXITEMA item = {0};
        item.mask = CBEIF_TEXT;
        item.iItem = -1;
        item.pszText = LPSTR_TEXTCALLBACKA;
        SendMessageA(h, CBEM_INSERTITEMA, 0, (LPARAM)&item);
    }
}

/* TTN_GETDISPINFOW and A, as a tooltip `tip` sends them for `id`. */
static void tip_asks(HWND tip, HWND h, UINT_PTR id) {
    NMTTDISPINFOW w;
    NMTTDISPINFOA a;
    memset(&w, 0, sizeof w);
    memset(&a, 0, sizeof a);
    w.hdr.hwndFrom = a.hdr.hwndFrom = tip;
    w.hdr.idFrom = a.hdr.idFrom = id;
    w.hdr.code = TTN_GETDISPINFOW;
    a.hdr.code = TTN_GETDISPINFOA;
    w.lpszText = w.szText;
    a.lpszText = a.szText;
    w.hinst = a.hinst = NULL;
    event("tipW");
    SendMessageW(h, WM_NOTIFY, id, (LPARAM)&w);
    event("tipA");
    SendMessageA(h, WM_NOTIFY, id, (LPARAM)&a);
}

static void tip_text(HWND tip, HWND h) {
    char text[300] = "";
    TOOLINFOA tool = {0};
    int i, n;
    if (!tip) return;
    n = (int)SendMessageA(tip, TTM_GETTOOLCOUNT, 0, 0);
    for (i = 0; i < n; i++) {
        tool.cbSize = TTTOOLINFOA_V1_SIZE;
        if (!SendMessageA(tip, TTM_ENUMTOOLSA, i, (LPARAM)&tool)) continue;
        tool.lpszText = text;
        SendMessageA(tip, TTM_GETTEXTA, 0, (LPARAM)&tool);
        break;
    }
    (void)h;
}

/* Make the control send what it sends with a text; what was heard. */
static const char *act(HWND h, const char *name) {
    char text[300];
    events[0] = 0;
    if (!strncmp(name, "list", 4)) {
        LVITEMA item = {0};
        item.pszText = text;
        item.cchTextMax = 300;
        SendMessageA(h, LVM_GETITEMTEXTA, 0, (LPARAM)&item);
        if (strstr(name, "data")) {
            LVFINDINFOA find = {0};
            find.flags = LVFI_STRING;
            find.psz = "x";
            SendMessageA(h, LVM_FINDITEMA, (WPARAM)-1, (LPARAM)&find);
        } else if (!strstr(name, "icon")) {
            HWND header = (HWND)SendMessageA(h, LVM_GETHEADER, 0, 0);
            event("edit");
            SetFocus(h);
            events[0] = 0;
            SendMessageA(h, LVM_GETITEMTEXTA, 0, (LPARAM)&item);
            event("edit");
            SendMessageA(h, LVM_EDITLABELA, 0, 0);
            event("width");
            SendMessageA(h, LVM_SETCOLUMNWIDTH, 0, SendMessageA(h, LVM_GETCOLUMNWIDTH, 0, 0) ^ 2);
            event("click");
            SendMessageA(header, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(20, 5));
            SendMessageA(header, WM_LBUTTONUP, 0, MAKELPARAM(20, 5));
        }
    } else if (!strcmp(name, "tree")) {
        TVITEMA item = {0};
        HTREEITEM root = (HTREEITEM)SendMessageA(h, TVM_GETNEXTITEM, TVGN_ROOT, 0);
        HTREEITEM next = (HTREEITEM)SendMessageA(h, TVM_GETNEXTITEM, TVGN_NEXT, (LPARAM)root);
        SetFocus(h);
        SendMessageA(h, TVM_SELECTITEM, TVGN_CARET, 0);
        events[0] = 0;
        item.mask = TVIF_TEXT;
        item.hItem = root;
        item.pszText = text;
        item.cchTextMax = 300;
        SendMessageA(h, TVM_GETITEMA, 0, (LPARAM)&item);
        event("select");
        SendMessageA(h, TVM_SELECTITEM, TVGN_CARET, (LPARAM)next);
        event("edit");
        SendMessageA(h, TVM_EDITLABELA, 0, (LPARAM)next);
    } else if (!strcmp(name, "header")) {
        HDITEMA item = {0};
        item.mask = HDI_TEXT;
        item.pszText = text;
        item.cchTextMax = 300;
        SendMessageA(h, HDM_GETITEMA, 0, (LPARAM)&item);
        event("width");
        item.mask = HDI_WIDTH;
        SendMessageA(h, HDM_GETITEMA, 0, (LPARAM)&item);
        item.cxy ^= 2;
        SendMessageA(h, HDM_SETITEMA, 0, (LPARAM)&item);
        event("click");
        SendMessageA(h, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(20, 5));
        SendMessageA(h, WM_LBUTTONUP, 0, MAKELPARAM(20, 5));
    } else if (!strncmp(name, "toolbar", 7)) {
        SendMessageA(h, TB_GETBITMAP, 100, 0);
        RedrawWindow(h, NULL, NULL, RDW_INVALIDATE | RDW_UPDATENOW);
        tip_asks((HWND)SendMessageA(h, TB_GETTOOLTIPS, 0, 0), h, 100);
    } else if (!strncmp(name, "tab", 3)) {
        tip_asks((HWND)SendMessageA(h, TCM_GETTOOLTIPS, 0, 0), h, 0);
    } else if (!strncmp(name, "status", 6)) {
        int parts[2] = {20, -1};
        SendMessageA(h, SB_SETPARTS, 2, (LPARAM)parts);
        SendMessageA(h, SB_SETTEXTA, 0, (LPARAM)"a text too long for its part");
        SendMessageA(h, SB_SETTIPTEXTA, 0, (LPARAM)"tip");
        tip_asks(NULL, h, 0);
    } else if (!strncmp(name, "trackbar", 8)) {
        event("tip");
        tip_text((HWND)SendMessageA(h, TBM_GETTOOLTIPS, 0, 0), h);
    } else if (!strncmp(name, "comboex", 7)) {
        SendMessageA(h, CB_GETLBTEXTLEN, 0, 0);
        event("focus");
        SetFocus(h);
        event("off");
        SetFocus(GetParent(h));
    } else if (!strcmp(name, "date")) {
        SendMessageA(h, DTM_SETFORMATA, 0, (LPARAM)"XX yyyy");
        event("draw");
        RedrawWindow(h, NULL, NULL, RDW_INVALIDATE | RDW_UPDATENOW);
        SendMessageA(h, DTM_SETFORMATA, 0, 0);
    } else {
        return " none";
    }
    return heard();
}

static int format_of(HWND h) { return (int)SendMessageA(h, CCM_GETUNICODEFORMAT, 0, 0); }

static void ask_one(int wide, int first, int at) {
    HWND parent, h, child;
    const char *name = CONTROLS[at].name;
    int turned = first == NFR_UNICODE ? NFR_ANSI : NFR_UNICODE;
    LRESULT r;
    parent = parent_window(wide);
    answer = first;
    h = control(wide, CONTROLS[at].class_name, CONTROLS[at].style | WS_CHILD | WS_VISIBLE, parent);
    if (!h) {
        printf("%s: not made\n", name);
        DestroyWindow(parent);
        return;
    }
    printf("%s, parent %s answers %d:\n", name, wide ? "W" : "A", first);
    printf("  made%s, format %d\n", heard(), format_of(h));
    child = CreateWindowExA(0, "Static", "", WS_CHILD, 0, 0, 5, 5, h, NULL, GetModuleHandleA(NULL), NULL);
    events[0] = 0;
    r = SendMessageA(h, WM_NOTIFYFORMAT, (WPARAM)child, NF_QUERY);
    printf("  a child's query -> %d%s\n", (int)r, heard());
    r = SendMessageA(h, WM_NOTIFYFORMAT, (WPARAM)parent, NF_QUERY);
    printf("  the parent's query -> %d%s\n", (int)r, heard());
    DestroyWindow(child);
    events[0] = 0;
    fill(h, name);
    printf("  filled%s\n", heard());
    printf("  sends%s\n", act(h, name));
    answer = turned;
    events[0] = 0;
    printf("  the answer %d, format %d, sends%s\n", turned, format_of(h), act(h, name));
    events[0] = 0;
    r = SendMessageA(h, WM_NOTIFYFORMAT, (WPARAM)parent, NF_REQUERY);
    printf("  requery -> %d%s, format %d\n", (int)r, heard(), format_of(h));
    printf("  sends%s\n", act(h, name));
    r = SendMessageA(h, CCM_SETUNICODEFORMAT, 0, 0);
    printf("  set 0 -> %d%s, format %d\n", (int)r, heard(), format_of(h));
    printf("  sends%s\n", act(h, name));
    r = SendMessageA(h, CCM_SETUNICODEFORMAT, 1, 0);
    printf("  set 1 -> %d%s, format %d\n", (int)r, heard(), format_of(h));
    printf("  sends%s\n", act(h, name));
    events[0] = 0;
    DestroyWindow(h);
    printf("  destroyed%s\n", heard());
    DestroyWindow(parent);
    fflush(stdout);
}

static void part_ask(void) {
    static const int answers[] = {DEFAULT_ANSWER, 0, NFR_ANSI, NFR_UNICODE, 5};
    int at, wide, n;
    for (at = 0; at < (int)ARRAYSIZE(CONTROLS); at++)
        for (wide = 0; wide < 2; wide++)
            for (n = 0; n < 5; n++) ask_one(wide, answers[n], at);
}

static void one_def(const char *what, HWND h) {
    int query, requery, zero;
    if (!h) {
        printf("%s: not made\n", what);
        return;
    }
    query = (int)SendMessageA(h, WM_NOTIFYFORMAT, 0, NF_QUERY);
    requery = (int)SendMessageA(h, WM_NOTIFYFORMAT, 0, NF_REQUERY);
    zero = (int)SendMessageW(h, WM_NOTIFYFORMAT, 0, 0);
    printf("%s: unicode %d query %d requery %d lParam 0: %d\n", what, IsWindowUnicode(h), query, requery, zero);
}

static void part_def(void) {
    static const char *names[] = {"Static", "Button", "Edit", "ListBox", "ComboBox", "ScrollBar", "#32770"};
    static const char *windows[] = {"parentA", "parentAW", "parentW", "parentWA"};
    HWND parent = parent_window(0), h;
    char what[96];
    int i, wide;
    answer = DEFAULT_ANSWER;
    for (i = 0; i < 4; i++)
        for (wide = 0; wide < 2; wide++) {
            sprintf(what, "%s made with CreateWindowEx%c", windows[i], wide ? 'W' : 'A');
            one_def(what, control(wide, windows[i], WS_CHILD, parent));
        }
    for (i = 0; i < 7; i++)
        for (wide = 0; wide < 2; wide++) {
            sprintf(what, "%s made with CreateWindowEx%c", names[i], wide ? 'W' : 'A');
            one_def(what, control(wide, names[i], WS_CHILD, parent));
        }
    h = control(0, "parentA", WS_CHILD, parent);
    SetWindowLongPtrW(h, GWLP_WNDPROC, (LONG_PTR)proc_w);
    one_def("parentA, a procedure set with SetWindowLongPtrW", h);
    h = control(1, "parentW", WS_CHILD, parent);
    SetWindowLongPtrA(h, GWLP_WNDPROC, (LONG_PTR)proc_a);
    one_def("parentW, a procedure set with SetWindowLongPtrA", h);
    DestroyWindow(parent);
}

static void nested_in(int wide, int first, const char *outer_name, const char *inner_name) {
    HWND parent = parent_window(wide), outer = NULL, inner;
    int i, o = -1, n = -1;
    for (i = 0; i < (int)ARRAYSIZE(CONTROLS); i++) {
        if (!strcmp(CONTROLS[i].name, outer_name)) o = i;
        if (!strcmp(CONTROLS[i].name, inner_name)) n = i;
    }
    answer = first;
    outer = control(wide, CONTROLS[o].class_name, CONTROLS[o].style | WS_CHILD | WS_VISIBLE, parent);
    printf("%s in %s, parent %s answers %d:\n", inner_name, outer_name, wide ? "W" : "A", first);
    if (!outer) {
        printf("  not made\n");
        DestroyWindow(parent);
        return;
    }
    events[0] = 0;
    inner = control(wide, CONTROLS[n].class_name, CONTROLS[n].style | WS_CHILD | WS_VISIBLE, outer);
    printf("  made%s, format %d\n", heard(), format_of(inner));
    if (!strcmp(outer_name, "rebar")) {
        REBARBANDINFOA band = {0};
        band.cbSize = REBARBANDINFOA_V3_SIZE;
        band.fMask = RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_SIZE;
        band.hwndChild = inner;
        band.cxMinChild = 50;
        band.cyMinChild = 30;
        band.cx = 200;
        SendMessageA(outer, RB_INSERTBANDA, (WPARAM)-1, (LPARAM)&band);
    } else if (!strcmp(outer_name, "pager")) {
        SendMessageA(outer, PGM_SETCHILD, 0, (LPARAM)inner);
    }
    fill(inner, inner_name);
    events[0] = 0;
    printf("  sends%s\n", act(inner, inner_name));
    DestroyWindow(parent);
    fflush(stdout);
}

static void part_nested(void) {
    static const char *outers[] = {"rebar", "pager", "static", "tab", "toolbar plain", "status"};
    static const char *inners[] = {"list", "tree", "header", "toolbar", "comboex", "date"};
    static const struct { int wide, answer; } parents[] = {{0, DEFAULT_ANSWER}, {1, DEFAULT_ANSWER}, {0, NFR_UNICODE}, {1, NFR_ANSI}};
    int o, i, p;
    for (o = 0; o < 6; o++)
        for (i = 0; i < 6; i++)
            for (p = 0; p < 4; p++) nested_in(parents[p].wide, parents[p].answer, outers[o], inners[i]);
}

/* ---- a dialog ---- */

static int dialog_way; /* 0: FALSE; 1: TRUE and DWLP_MSGRESULT NFR_ANSI; 2: the same, NFR_UNICODE; 3: NFR_UNICODE itself; 4: NFR_ANSI itself */

static INT_PTR CALLBACK dialog_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    LRESULT r;
    if (m == WM_INITDIALOG) {
        event("INIT");
        return FALSE;
    }
    if (m == WM_NOTIFYFORMAT) {
        answer = DEFAULT_ANSWER;
        parent_hears(h, m, w, l, &r);
        if (dialog_way == 0) return FALSE;
        if (dialog_way >= 3) return dialog_way == 3 ? NFR_UNICODE : NFR_ANSI;
        SetWindowLongPtrA(h, DWLP_MSGRESULT, dialog_way == 1 ? NFR_ANSI : NFR_UNICODE);
        return TRUE;
    }
    if (m == WM_NOTIFY) {
        if (!parent_hears(h, m, w, l, &r)) return FALSE;
        SetWindowLongPtrA(h, DWLP_MSGRESULT, (LONG)r);
        return TRUE;
    }
    return FALSE;
}

static WORD *put(WORD *at, const WCHAR *text) {
    do *at++ = *text; while (*text++);
    return at;
}

static void part_dialog(void) {
    static DWORD block[256];
    static const char *names[] = {"list", "comboex", "tree"};
    static const WCHAR *names_w[] = {L"SysListView32", L"ComboBoxEx32", L"SysTreeView32"};
    static const DWORD styles[] = {LVS_REPORT | LVS_EDITLABELS, CBS_DROPDOWN, TVS_EDITLABELS | TVS_HASBUTTONS};
    int c, wide, way;
    for (c = 0; c < 3; c++)
        for (wide = 0; wide < 2; wide++)
            for (way = 0; way < 5; way++) {
                DLGTEMPLATE *t = (DLGTEMPLATE *)block;
                DLGITEMTEMPLATE *item;
                WORD *at;
                HWND dialog, h;
                memset(block, 0, sizeof block);
                t->style = WS_POPUP | WS_CAPTION | WS_VISIBLE;
                t->cdit = 1;
                t->cx = 200;
                t->cy = 100;
                at = (WORD *)(t + 1);
                *at++ = 0; /* menu */
                *at++ = 0; /* class */
                at = put(at, L"d");
                at = (WORD *)(((ULONG_PTR)at + 3) & ~(ULONG_PTR)3);
                item = (DLGITEMTEMPLATE *)at;
                item->style = styles[c] | WS_CHILD | WS_VISIBLE;
                item->cx = 150;
                item->cy = 80;
                item->id = 7;
                at = put((WORD *)(item + 1), names_w[c]);
                *at++ = 0; /* text */
                *at++ = 0; /* data */
                dialog_way = way;
                events[0] = 0;
                dialog = wide ? CreateDialogIndirectParamW(GetModuleHandleW(NULL), t, NULL, dialog_proc, 0) : CreateDialogIndirectParamA(GetModuleHandleA(NULL), t, NULL, dialog_proc, 0);
                h = GetDlgItem(dialog, 7);
                printf("%s in a dialog of %c, way %d: unicode %d made%s, format %d\n", names[c], wide ? 'W' : 'A', way, IsWindowUnicode(dialog), heard(), format_of(h));
                fill(h, names[c]);
                printf("  sends%s\n", act(h, names[c]));
                DestroyWindow(dialog);
                fflush(stdout);
            }
}

static void part_moved(void) {
    static const char *names[] = {"list", "tree", "header", "toolbar", "comboex", "date", "status", "rebar"};
    int i, k, wide;
    for (i = 0; i < 8; i++)
        for (wide = 0; wide < 2; wide++) {
            HWND first = parent_window(wide), h;
            second = parent_window(!wide);
            for (k = 0; strcmp(CONTROLS[k].name, names[i]); k++) {}
            answer = DEFAULT_ANSWER;
            h = control(wide, CONTROLS[k].class_name, CONTROLS[k].style | WS_CHILD | WS_VISIBLE, first);
            fill(h, names[i]);
            printf("%s made under %s, format %d, sends%s\n", names[i], wide ? "W" : "A", format_of(h), act(h, names[i]));
            events[0] = 0;
            SetParent(h, second);
            printf("  SetParent%s, format %d\n", heard(), format_of(h));
            printf("  sends%s\n", act(h, names[i]));
            events[0] = 0;
            if (!strcmp(names[i], "toolbar") || !strcmp(names[i], "rebar")) {
                /* (In its first parent again, the other one told.) */
                SetParent(h, first);
                events[0] = 0;
                SendMessageA(h, i == 3 ? TB_SETPARENT : RB_SETPARENT, (WPARAM)second, 0);
                printf("  told to notify the other%s, format %d\n", heard(), format_of(h));
                printf("  sends%s\n", act(h, names[i]));
            }
            {
                LRESULT r = SendMessageA(h, WM_NOTIFYFORMAT, (WPARAM)second, NF_REQUERY);
                printf("  requery -> %d%s, format %d\n", (int)r, heard(), format_of(h));
                printf("  sends%s\n", act(h, names[i]));
            }
            DestroyWindow(first);
            DestroyWindow(second);
            second = NULL;
        }
    /* No child: a popup with an owner, and a window of no one. */
    for (wide = 0; wide < 2; wide++) {
        HWND owner = parent_window(wide), h;
        answer = DEFAULT_ANSWER;
        h = control(wide, WC_LISTVIEWA, LVS_REPORT | WS_POPUP | WS_VISIBLE, owner);
        fill(h, "list");
        printf("list, a popup owned by %s: format %d, sends%s\n", wide ? "W" : "A", format_of(h), act(h, "list"));
        DestroyWindow(h);
        h = control(wide, WC_LISTVIEWA, LVS_REPORT | WS_POPUP | WS_VISIBLE, NULL);
        printf("list, of no one, made with CreateWindowEx%c: heard%s, format %d\n", wide ? 'W' : 'A', heard(), format_of(h));
        DestroyWindow(h);
        /* Made with the other kind of CreateWindowEx than its parent. */
        h = control(!wide, WC_LISTVIEWA, LVS_REPORT | WS_CHILD, owner);
        printf("list under %s made with CreateWindowEx%c: format %d\n", wide ? "W" : "A", wide ? 'A' : 'W', format_of(h));
        DestroyWindow(owner);
    }
}

static void part_cbex(void) {
    int format, i;
    for (format = NFR_ANSI; format <= NFR_UNICODE; format++) {
        HWND parent = parent_window(0), h, edit;
        COMBOBOXEXITEMW item = {0};
        WCHAR text[64];
        char ansi[64];
        LRESULT r;
        answer = format;
        printf("a ComboBoxEx32, the parent answers %d:\n", format);
        details = 1;
        h = control(0, WC_COMBOBOXEXA, CBS_DROPDOWN | WS_CHILD | WS_VISIBLE, parent);
        edit = (HWND)SendMessageA(h, CBEM_GETEDITCONTROL, 0, 0);
        item.mask = CBEIF_TEXT | CBEIF_IMAGE | CBEIF_SELECTEDIMAGE | CBEIF_INDENT | CBEIF_LPARAM;
        item.iItem = -1;
        item.pszText = LPSTR_TEXTCALLBACKW;
        item.iImage = item.iSelectedImage = I_IMAGECALLBACK;
        item.iIndent = I_INDENTCALLBACK;
        item.lParam = 55;
        printf("  insert a callback item:\n");
        SendMessageW(h, CBEM_INSERTITEMW, 0, (LPARAM)&item);
        item.mask = CBEIF_TEXT;
        item.pszText = L"abc\x20ac";
        printf("  insert a text:\n");
        SendMessageW(h, CBEM_INSERTITEMW, 0, (LPARAM)&item);
        printf("  CB_GETLBTEXTLEN 0:\n");
        r = SendMessageW(h, CB_GETLBTEXTLEN, 0, 0);
        printf("    -> %d\n", (int)r);
        printf("  CB_GETLBTEXT 0:\n");
        memset(text, 0, sizeof text);
        r = SendMessageW(h, CB_GETLBTEXT, 0, (LPARAM)text);
        printf("    -> %d:", (int)r);
        for (i = 0; text[i]; i++) printf(" %04x", text[i]);
        printf("\n");
        for (i = 0; i < 2; i++) {
            /* CBEM_GETITEMA and W, of 20 characters. */
            memset(text, 0, sizeof text);
            memset(ansi, 0, sizeof ansi);
            item.mask = CBEIF_TEXT;
            item.iItem = 0;
            item.pszText = i ? text : (WCHAR *)ansi;
            item.cchTextMax = 20;
            printf("  CBEM_GETITEM%c 0:\n", i ? 'W' : 'A');
            r = i ? SendMessageW(h, CBEM_GETITEMW, 0, (LPARAM)&item) : SendMessageA(h, CBEM_GETITEMA, 0, (LPARAM)&item);
            printf("    -> %d:", (int)r);
            if (i) for (WCHAR *c = text; *c; c++) printf(" %04x", *c);
            else for (char *c = ansi; *c; c++) printf(" %02x", (unsigned char)*c);
            printf("\n");
        }
        printf("  CB_SETCURSEL 1:\n");
        SendMessageW(h, CB_SETCURSEL, 1, 0);
        printf("  the focus:\n");
        SetFocus(h);
        printf("  a text typed:\n");
        SendMessageW(edit, EM_REPLACESEL, 0, (LPARAM)L"xyz\x20ac");
        printf("  Return:\n");
        SendMessageW(edit, WM_KEYDOWN, VK_RETURN, 1);
        printf("  the focus again:\n");
        SetFocus(parent);
        SetFocus(h);
        printf("  the focus gone:\n");
        SetFocus(parent);
        printf("  destroyed:\n");
        DestroyWindow(h);
        details = 0;
        DestroyWindow(parent);
        fflush(stdout);
    }
}

int main(int argc, char **argv) {
    INITCOMMONCONTROLSEX init = {sizeof init, 0x3FFF};
    const char *part = argc > 1 ? argv[1] : "ask";
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    InitCommonControlsEx(&init);
    init.dwICC = ICC_LINK_CLASS;
    InitCommonControlsEx(&init);
    classes();
    if (!strcmp(part, "ask")) part_ask();
    else if (!strcmp(part, "def")) part_def();
    else if (!strcmp(part, "nested")) part_nested();
    else if (!strcmp(part, "dialog")) part_dialog();
    else if (!strcmp(part, "moved")) part_moved();
    else if (!strcmp(part, "cbex")) part_cbex();
    printf("end\n");
    return 0;
}
