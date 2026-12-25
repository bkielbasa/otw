/* rb2222.c: a rebar, state by state, for the three-way comparison of
   #2222 (ctl2222.h; threeway.py).

   A rebar (CCS_TOP, plain and RBS_VARHEIGHT | RBS_BANDBORDERS) with
   three bands: a flat toolbar (TBSTYLE_FLAT | CCS_NORESIZE |
   CCS_NODIVIDER | CCS_NOPARENTALIGN) with a text and a minimum size,
   an edit box with RBBS_BREAK off, a static with RBBS_FIXEDSIZE; the
   rebar's height, row count, each band's rectangle, borders and
   children's places (RB_GETRECT, RB_GETBANDBORDERS, the child's window
   rectangle), RB_HITTEST, RB_GETBANDINFO; RB_MAXIMIZEBAND,
   RB_MINIMIZEBAND, RB_SHOWBAND, RBBS_BREAK on the last, RB_DELETEBAND,
   the notifications (RBN_HEIGHTCHANGE, RBN_CHILDSIZE...), pictures.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

/* The band size before Vista's chevron fields (up to cxHeader), which
   both versions take. */
#define BAND_SIZE ((UINT)FIELD_OFFSET(REBARBANDINFOA, rcChevronLocation))

static HWND rb;
static HWND children[3];

static void rb_misc(void) {
    int i, n = (int)SendMessageA(rb, RB_GETBANDCOUNT, 0, 0);
    printf("    bands %d height %d rows %d\n", n, (int)SendMessageA(rb, RB_GETBARHEIGHT, 0, 0), (int)SendMessageA(rb, RB_GETROWCOUNT, 0, 0));
    for (i = 0; i < n; i++) {
        RECT r, b, c;
        REBARBANDINFOA info;
        LRESULT got, gi;
        memset(&r, 0, sizeof r);
        memset(&b, 0, sizeof b);
        got = SendMessageA(rb, RB_GETRECT, i, (LPARAM)&r);
        SendMessageA(rb, RB_GETBANDBORDERS, i, (LPARAM)&b);
        memset(&info, 0, sizeof info);
        info.cbSize = BAND_SIZE;
        info.fMask = RBBIM_STYLE | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_ID | RBBIM_IDEALSIZE | RBBIM_HEADERSIZE | RBBIM_CHILD;
        gi = SendMessageA(rb, RB_GETBANDINFOA, i, (LPARAM)&info);
        printf("    band %d rect %d %ld %ld %ld %ld borders %ld %ld %ld %ld info %d style %x child %s min %u %u cx %u id %u ideal %u header %u "
               "row height %d\n",
               i, (int)got, r.left, r.top, r.right, r.bottom, b.left, b.top, b.right, b.bottom, (int)gi, info.fStyle, cp_hname(info.hwndChild),
               info.cxMinChild, info.cyMinChild, info.cx, info.wID, info.cxIdeal, info.cxHeader,
               (int)SendMessageA(rb, RB_GETROWHEIGHT, i, 0));
        if (info.hwndChild) {
            GetWindowRect(info.hwndChild, &c);
            MapWindowPoints(NULL, rb, (POINT *)&c, 2);
            printf("      child %s at %ld %ld %ld %ld visible %d\n", cp_hname(info.hwndChild), c.left, c.top, c.right, c.bottom,
                   IsWindowVisible(info.hwndChild) ? 1 : 0);
        }
    }
    cp_geometry(rb);
}

static void rb_hit(int x, int y) {
    RBHITTESTINFO h;
    LRESULT r;
    memset(&h, 0, sizeof h);
    h.pt.x = x;
    h.pt.y = y;
    r = SendMessageA(rb, RB_HITTEST, 0, (LPARAM)&h);
    printf("    hit %d %d -> %d flags %x band %d\n", x, y, (int)r, h.flags, h.iBand);
}

static void rb_picture(const char *tag) {
    int i, n = (int)SendMessageA(rb, RB_GETBANDCOUNT, 0, 0);
    char name[24];
    for (i = 0; i < n; i++) {
        RECT r, b;
        if (!SendMessageA(rb, RB_GETRECT, i, (LPARAM)&r)) continue;
        SendMessageA(rb, RB_GETBANDBORDERS, i, (LPARAM)&b);
        sprintf(name, "band%d", i);
        cp_area(name, &r);
        sprintf(name, "gripper%d", i);
        cp_point(name, r.left + 3, (r.top + r.bottom) / 2);
        sprintf(name, "header%d", i);
        r.right = r.left + b.left;
        cp_area(name, &r);
    }
    cp_paint(rb, tag);
}

static void add_band(int i, HWND child, const char *text, UINT style, int min_cx, int min_cy, int cx) {
    REBARBANDINFOA info;
    memset(&info, 0, sizeof info);
    info.cbSize = BAND_SIZE;
    info.fMask = RBBIM_STYLE | RBBIM_CHILD | RBBIM_CHILDSIZE | RBBIM_SIZE | RBBIM_ID | RBBIM_TEXT;
    info.fStyle = style;
    info.hwndChild = child;
    info.cxMinChild = min_cx;
    info.cyMinChild = min_cy;
    info.cx = cx;
    info.wID = 700 + i;
    info.lpText = (LPSTR)text;
    SENDP(rb, RB_INSERTBANDA, (WPARAM)-1, &info);
}

static void one(const char *name, DWORD style) {
    TBBUTTON b[3];
    int i;
    REBARBANDINFOA info;
    cp_section(name);
    rb = cp_create("rb", 0, REBARCLASSNAMEA, "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_CLIPCHILDREN | CCS_TOP | style, 0, 0, 0, 0,
                   700);
    rb_misc();
    printf("  make the bands' children\n");
    children[0] = CreateWindowExA(0, TOOLBARCLASSNAMEA, "", WS_CHILD | WS_VISIBLE | TBSTYLE_FLAT | CCS_NORESIZE | CCS_NODIVIDER | CCS_NOPARENTALIGN,
                                  0, 0, 0, 0, rb, (HMENU)701, GetModuleHandleA(NULL), NULL);
    cp_watch(children[0], "tb");
    SendMessageA(children[0], TB_BUTTONSTRUCTSIZE, sizeof(TBBUTTON), 0);
    SendMessageA(children[0], TB_SETIMAGELIST, 0, (LPARAM)cp_imagelist(16, 16, "images"));
    memset(b, 0, sizeof b);
    for (i = 0; i < 3; i++) {
        b[i].idCommand = 20 + i;
        b[i].iBitmap = i;
        b[i].fsState = TBSTATE_ENABLED;
        b[i].iString = -1;
    }
    SendMessageA(children[0], TB_ADDBUTTONSA, 3, (LPARAM)b);
    children[1] = CreateWindowExA(WS_EX_CLIENTEDGE, "EDIT", "text", WS_CHILD | WS_VISIBLE, 0, 0, 100, 22, rb, (HMENU)702,
                                  GetModuleHandleA(NULL), NULL);
    cp_handle(children[1], "edit");
    children[2] = CreateWindowExA(0, "STATIC", "Static", WS_CHILD | WS_VISIBLE, 0, 0, 60, 20, rb, (HMENU)703, GetModuleHandleA(NULL), NULL);
    cp_handle(children[2], "static");
    {
        LRESULT size = SendMessageA(children[0], TB_GETBUTTONSIZE, 0, 0);
        add_band(0, children[0], "Tools", RBBS_CHILDEDGE | RBBS_GRIPPERALWAYS, 3 * LOWORD(size), HIWORD(size), 150);
    }
    add_band(1, children[1], "Address", RBBS_CHILDEDGE, 80, 22, 200);
    add_band(2, children[2], NULL, RBBS_FIXEDSIZE, 60, 20, 80);
    cp_flush();
    rb_misc();
    rb_hit(2, 5);
    rb_hit(30, 10);
    rb_hit(200, 10);
    rb_hit(560, 10);
    rb_hit(10, 80);
    rb_picture("three bands");
    SEND(rb, RB_MAXIMIZEBAND, 0, FALSE);
    rb_misc();
    SEND(rb, RB_MINIMIZEBAND, 0, 0);
    rb_misc();
    memset(&info, 0, sizeof info);
    info.cbSize = BAND_SIZE;
    info.fMask = RBBIM_STYLE;
    info.fStyle = RBBS_BREAK | RBBS_FIXEDSIZE;
    SENDP(rb, RB_SETBANDINFOA, 2, &info);
    cp_flush();
    rb_misc();
    rb_picture("two rows");
    SEND(rb, RB_SHOWBAND, 1, FALSE);
    cp_flush();
    rb_misc();
    SEND(rb, RB_SHOWBAND, 1, TRUE);
    SEND(rb, RB_IDTOINDEX, 702, 0);
    SEND(rb, RB_DELETEBAND, 0, 0);
    cp_flush();
    rb_misc();
    printf("  parent resized\n");
    SetWindowPos(cp_parent, NULL, 0, 0, 400, 450, SWP_NOMOVE | SWP_NOZORDER);
    SEND(rb, WM_SIZE, 0, 0);
    cp_flush();
    rb_misc();
    SetWindowPos(cp_parent, NULL, 0, 0, 600, 450, SWP_NOMOVE | SWP_NOZORDER);
    cp_destroy(rb);
}

int main(void) {
    cp_init("rb2222");
    one("plain", 0);
    one("variable height with borders", RBS_VARHEIGHT | RBS_BANDBORDERS);
    cp_done();
    return 0;
}
