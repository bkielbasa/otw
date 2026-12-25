/* tab2222.c: a tab control, state by state, for the three-way
   comparison of #2222 (ctl2222.h; threeway.py).

   Tabs 300 x 150: plain, TCS_BUTTONS, TCS_MULTILINE with nine tabs,
   TCS_FIXEDWIDTH, TCS_BOTTOM; three tabs with images (one without),
   TCM_GETITEMRECT, TCM_ADJUSTRECT both ways, TCM_HITTEST, TCM_GETROWCOUNT,
   TCM_SETCURSEL, TCM_SETCURFOCUS, clicks (TCN_SELCHANGING and
   TCN_SELCHANGE, one refused), keys, TCM_SETITEMSIZE, TCM_SETPADDING,
   TCM_DELETEITEM, pictures.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND tab;

static void tab_misc(void) {
    int i, n = (int)SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0);
    RECT a;
    printf("    count %d current %d focus %d rows %d\n", n, (int)SendMessageA(tab, TCM_GETCURSEL, 0, 0),
           (int)SendMessageA(tab, TCM_GETCURFOCUS, 0, 0), (int)SendMessageA(tab, TCM_GETROWCOUNT, 0, 0));
    for (i = 0; i < n; i++) {
        RECT r;
        LRESULT got;
        memset(&r, 0, sizeof r);
        got = SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
        printf("    tab %d rect %d %ld %ld %ld %ld\n", i, (int)got, r.left, r.top, r.right, r.bottom);
    }
    GetClientRect(tab, &a);
    SendMessageA(tab, TCM_ADJUSTRECT, FALSE, (LPARAM)&a);
    cp_rect("display", &a);
    SendMessageA(tab, TCM_ADJUSTRECT, TRUE, (LPARAM)&a);
    cp_rect("window of the display", &a);
    cp_geometry(tab);
}

static void tab_hit(int x, int y) {
    TCHITTESTINFO h;
    LRESULT r;
    h.pt.x = x;
    h.pt.y = y;
    h.flags = 0x7777;
    r = SendMessageA(tab, TCM_HITTEST, 0, (LPARAM)&h);
    printf("    hit %d %d -> %d flags %x\n", x, y, (int)r, h.flags);
}

static void tab_picture(const char *tag) {
    int i, n = (int)SendMessageA(tab, TCM_GETITEMCOUNT, 0, 0);
    char name[24];
    RECT a;
    for (i = 0; i < n && i < 9; i++) {
        RECT r;
        if (!SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r)) continue;
        sprintf(name, "tab%d", i);
        cp_area(name, &r);
        sprintf(name, "image%d", i);
        cp_point(name, r.left + 6 + 8, (r.top + r.bottom) / 2);
    }
    GetClientRect(tab, &a);
    SendMessageA(tab, TCM_ADJUSTRECT, FALSE, (LPARAM)&a);
    cp_area("display", &a);
    cp_point("border", a.left - 3, a.top + 20);
    cp_paint(tab, tag);
}

static void insert(int i, const char *text, int image) {
    TCITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = TCIF_TEXT | TCIF_IMAGE | TCIF_PARAM;
    it.pszText = (LPSTR)text;
    it.iImage = image;
    it.lParam = 500 + i;
    SENDP(tab, TCM_INSERTITEMA, i, &it);
}

static void click_tab(int i) {
    RECT r;
    SendMessageA(tab, TCM_GETITEMRECT, i, (LPARAM)&r);
    cp_click(tab, (r.left + r.right) / 2, (r.top + r.bottom) / 2, 0);
}

static void one(const char *name, DWORD style, int count) {
    static const char *names[9] = {"General", "Advanced settings", "Images", "Four", "Five", "Six", "Seven", "Eight", "Nine"};
    int i;
    cp_section(name);
    tab = cp_create("tab", 0, WC_TABCONTROLA, "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WS_TABSTOP | style, 10, 10, 300, 150, 500);
    tab_misc();
    SENDPH(tab, TCM_SETIMAGELIST, 0, cp_imagelist(16, 16, "images"));
    for (i = 0; i < count; i++) insert(i, names[i], i == 1 ? -1 : i % 3);
    cp_flush();
    tab_misc();
    tab_hit(5, 5);
    tab_hit(30, 10);
    tab_hit(100, 10);
    tab_hit(150, 100);
    tab_hit(295, 5);
    tab_picture("plain");
    click_tab(2);
    tab_misc();
    tab_picture("tab 2 clicked");
    cp_refuse_code = TCN_SELCHANGING;
    click_tab(0);
    cp_refuse_code = 0;
    tab_misc();
    SEND(tab, TCM_SETCURSEL, 1, 0);
    tab_misc();
    cp_focus(tab);
    cp_key(tab, VK_RIGHT);
    cp_key(tab, VK_LEFT);
    tab_misc();
    SEND(tab, TCM_SETCURFOCUS, 0, 0);
    tab_misc();
    SEND(tab, TCM_SETITEMSIZE, 0, MAKELPARAM(70, 24));
    SEND(tab, TCM_SETPADDING, 0, MAKELPARAM(10, 5));
    cp_flush();
    tab_misc();
    SEND(tab, TCM_DELETEITEM, 0, 0);
    tab_misc();
    cp_destroy(tab);
}

int main(void) {
    cp_init("tab2222");
    one("plain", 0, 3);
    one("buttons", TCS_BUTTONS, 3);
    one("multiline", TCS_MULTILINE, 9);
    one("fixed width", TCS_FIXEDWIDTH, 3);
    one("bottom", TCS_BOTTOM, 3);
    cp_done();
    return 0;
}
