/* hd2222.c: a header control, state by state, for the three-way
   comparison of #2222 (ctl2222.h; threeway.py).

   A header (HDS_HORZ, and HDS_BUTTONS | HDS_FULLDRAG) laid out with
   HDM_LAYOUT in a 400-wide rectangle: four items (left, right, centre
   with an image, HDF_OWNERDRAW), HDM_GETITEMRECT, HDM_HITTEST,
   HDM_GETITEM, HDM_SETITEM of a width (HDN_ITEMCHANGING and
   HDN_ITEMCHANGED, one refused), HDM_ORDERTOINDEX after
   HDM_SETORDERARRAY, clicks on an item and on a divider (HDN_ITEMCLICK,
   HDN_BEGINTRACK...), a double click on a divider, custom draw,
   HDM_DELETEITEM, pictures.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND hd;

static void hd_misc(void) {
    int i, n = (int)SendMessageA(hd, HDM_GETITEMCOUNT, 0, 0);
    int order[8];
    memset(order, 0, sizeof order);
    SendMessageA(hd, HDM_GETORDERARRAY, n, (LPARAM)order);
    printf("    count %d order", n);
    for (i = 0; i < n; i++) printf(" %d", order[i]);
    printf("\n");
    for (i = 0; i < n; i++) {
        RECT r;
        HDITEMA it;
        char text[32];
        LRESULT got, gi;
        memset(&r, 0, sizeof r);
        got = SendMessageA(hd, HDM_GETITEMRECT, i, (LPARAM)&r);
        memset(&it, 0, sizeof it);
        strcpy(text, "unset");
        it.mask = HDI_WIDTH | HDI_FORMAT | HDI_TEXT | HDI_IMAGE | HDI_LPARAM | HDI_ORDER;
        it.pszText = text;
        it.cchTextMax = sizeof text;
        gi = SendMessageA(hd, HDM_GETITEMA, i, (LPARAM)&it);
        printf("    item %d rect %d %ld %ld %ld %ld get %d width %d fmt %x text \"%s\" image %d param %ld order %d\n", i, (int)got, r.left,
               r.top, r.right, r.bottom, (int)gi, it.cxy, it.fmt, it.pszText == text ? text : "(its own)", it.iImage, (long)it.lParam,
               it.iOrder);
    }
    cp_geometry(hd);
}

static void hd_hit(int x, int y) {
    HDHITTESTINFO h;
    LRESULT r;
    memset(&h, 0, sizeof h);
    h.pt.x = x;
    h.pt.y = y;
    r = SendMessageA(hd, HDM_HITTEST, 0, (LPARAM)&h);
    printf("    hit %d %d -> %d flags %x item %d\n", x, y, (int)r, h.flags, h.iItem);
}

static void hd_picture(const char *tag) {
    int i, n = (int)SendMessageA(hd, HDM_GETITEMCOUNT, 0, 0);
    char name[24];
    for (i = 0; i < n; i++) {
        RECT r;
        if (!SendMessageA(hd, HDM_GETITEMRECT, i, (LPARAM)&r)) continue;
        sprintf(name, "item%d", i);
        cp_area(name, &r);
        sprintf(name, "divider%d", i);
        cp_point(name, r.right - 1, (r.top + r.bottom) / 2);
    }
    cp_paint(hd, tag);
}

static void insert(int i, const char *text, int width, int fmt, int image) {
    HDITEMA it;
    memset(&it, 0, sizeof it);
    it.mask = HDI_TEXT | HDI_WIDTH | HDI_FORMAT | HDI_LPARAM | (image >= 0 ? HDI_IMAGE : 0);
    it.pszText = (LPSTR)text;
    it.cxy = width;
    it.fmt = fmt | (image >= 0 ? HDF_IMAGE : 0);
    it.iImage = image;
    it.lParam = 600 + i;
    SENDP(hd, HDM_INSERTITEMA, i, &it);
}

static void one(const char *name, DWORD style) {
    RECT area = {0, 0, 400, 300}, r;
    WINDOWPOS wp;
    HDLAYOUT layout;
    int order[4] = {2, 0, 1, 3};
    HDITEMA it;
    cp_section(name);
    hd = cp_create("hd", 0, WC_HEADERA, "", WS_CHILD | WS_VISIBLE | HDS_HORZ | style, 0, 0, 0, 0, 600);
    layout.prc = &area;
    layout.pwpos = &wp;
    memset(&wp, 0, sizeof wp);
    SENDP(hd, HDM_LAYOUT, 0, &layout);
    printf("    layout rect %ld %ld %ld %ld pos %d %d %d %d flags %x\n", area.left, area.top, area.right, area.bottom, wp.x, wp.y, wp.cx,
           wp.cy, wp.flags);
    SetWindowPos(hd, wp.hwndInsertAfter, wp.x + 10, wp.y + 10, wp.cx, wp.cy, wp.flags | SWP_NOZORDER);
    SENDPH(hd, HDM_SETIMAGELIST, 0, cp_imagelist(16, 16, "images"));
    insert(0, "Name", 120, HDF_LEFT | HDF_STRING, -1);
    insert(1, "Size", 70, HDF_RIGHT | HDF_STRING, -1);
    insert(2, "Kind", 90, HDF_CENTER | HDF_STRING, 1);
    insert(3, "", 60, HDF_OWNERDRAW, -1);
    cp_flush();
    hd_misc();
    hd_hit(5, 5);
    hd_hit(118, 5);
    hd_hit(121, 5);
    hd_hit(200, 5);
    hd_hit(390, 5);
    hd_hit(50, 40);
    hd_picture("plain");
    memset(&it, 0, sizeof it);
    it.mask = HDI_WIDTH;
    it.cxy = 150;
    SENDP(hd, HDM_SETITEMA, 0, &it);
    cp_refuse_code = HDN_ITEMCHANGINGA;
    it.cxy = 10;
    SENDP(hd, HDM_SETITEMA, 1, &it);
    cp_refuse_code = 0;
    hd_misc();
    SENDP(hd, HDM_SETORDERARRAY, 4, order);
    SEND(hd, HDM_ORDERTOINDEX, 0, 0);
    hd_misc();
    hd_picture("reordered");
    SendMessageA(hd, HDM_GETITEMRECT, 1, (LPARAM)&r);
    cp_click(hd, (r.left + r.right) / 2, 8, 0);
    SendMessageA(hd, HDM_GETITEMRECT, 0, (LPARAM)&r);
    cp_click(hd, r.right - 1, 8, 0);
    hd_misc();
    printf("  double click on divider of item 0\n");
    SendMessageA(hd, WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(r.right - 1, 8));
    SendMessageA(hd, WM_LBUTTONUP, 0, MAKELPARAM(r.right - 1, 8));
    cp_flush();
    cp_cd_mode = 1;
    hd_picture("custom draw every item");
    cp_cd_mode = 0;
    SEND(hd, HDM_DELETEITEM, 0, 0);
    hd_misc();
    cp_destroy(hd);
}

int main(void) {
    cp_init("hd2222");
    one("plain", 0);
    one("buttons", HDS_BUTTONS | HDS_FULLDRAG);
    cp_done();
    return 0;
}
