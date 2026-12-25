/* sb2222.c: a status bar, state by state, for the three-way comparison
   of #2222 (ctl2222.h; threeway.py).

   A status bar at the bottom of the parent, with and without
   SBARS_SIZEGRIP: its size, three parts (100, 200, -1), texts with
   SBT_NOBORDERS, SBT_POPOUT and SBT_OWNERDRAW (WM_DRAWITEM), tabs in a
   text, an icon; SB_GETRECT, SB_GETPARTS, SB_GETBORDERS, SB_GETTEXT and
   SB_GETTEXTLENGTH of each part, SB_SETMINHEIGHT, simple mode
   (SB_SIMPLE), WM_SIZE, clicks, pictures.

   Built twice (ctl2222.yml): without a manifest (version 5) and with
   ctl2222v6.rc (version 6). */
#include "ctl2222.h"

static HWND sb;

static void sb_misc(void) {
    int parts[8], borders[3], i, n;
    memset(parts, 0, sizeof parts);
    n = (int)SendMessageA(sb, SB_GETPARTS, 8, (LPARAM)parts);
    printf("    parts %d:", n);
    for (i = 0; i < n; i++) printf(" %d", parts[i]);
    memset(borders, 0, sizeof borders);
    SendMessageA(sb, SB_GETBORDERS, 0, (LPARAM)borders);
    printf(" borders %d %d %d simple %d\n", borders[0], borders[1], borders[2], (int)SendMessageA(sb, SB_ISSIMPLE, 0, 0));
    for (i = 0; i < n; i++) {
        RECT r;
        char text[64];
        LRESULT got, len, rr;
        memset(&r, 0, sizeof r);
        rr = SendMessageA(sb, SB_GETRECT, i, (LPARAM)&r);
        strcpy(text, "unset");
        len = SendMessageA(sb, SB_GETTEXTLENGTHA, i, 0);
        got = SendMessageA(sb, SB_GETTEXTA, i, (LPARAM)text);
        printf("    part %d rect %d %ld %ld %ld %ld length %d type %x text %d %x", i, (int)rr, r.left, r.top, r.right, r.bottom,
               LOWORD(len), HIWORD(len), LOWORD(got), HIWORD(got));
        if (HIWORD(got) & (SBT_OWNERDRAW >> 8)) printf("\n");
        else printf(" \"%s\"\n", text);
    }
    cp_geometry(sb);
}

static void sb_picture(const char *tag) {
    int parts[8], i, n;
    char name[24];
    n = (int)SendMessageA(sb, SB_GETPARTS, 8, (LPARAM)parts);
    for (i = 0; i < n; i++) {
        RECT r;
        if (!SendMessageA(sb, SB_GETRECT, i, (LPARAM)&r)) continue;
        sprintf(name, "part%d", i);
        cp_area(name, &r);
        sprintf(name, "edge%d", i);
        cp_point(name, r.left, r.top);
        sprintf(name, "right%d", i);
        cp_point(name, r.right - 1, (r.top + r.bottom) / 2);
    }
    {
        RECT c;
        GetClientRect(sb, &c);
        cp_point("grip", c.right - 4, c.bottom - 4);
    }
    cp_paint(sb, tag);
}

static void one(const char *name, DWORD style) {
    int parts[3] = {100, 200, -1};
    cp_section(name);
    sb = cp_create("sb", 0, STATUSCLASSNAMEA, "Ready", WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, 400);
    cp_flush();
    sb_misc();
    sb_picture("one part");
    SENDP(sb, SB_SETPARTS, 3, parts);
    SENDP(sb, SB_SETTEXTA, 0, "First");
    SENDP(sb, SB_SETTEXTA, 1 | SBT_NOBORDERS, "Second\tcentre\tright");
    SEND(sb, SB_SETTEXTA, 2 | SBT_OWNERDRAW, 0x1234);
    cp_flush();
    sb_misc();
    sb_picture("three parts");
    SENDP(sb, SB_SETTEXTA, 2 | SBT_POPOUT, "Third");
    SENDPH(sb, SB_SETICON, 0, LoadIconA(NULL, (LPCSTR)IDI_APPLICATION));
    sb_misc();
    sb_picture("popout and icon");
    SEND(sb, SB_SETMINHEIGHT, 40, 0);
    SEND(sb, WM_SIZE, 0, 0);
    cp_flush();
    sb_misc();
    SEND(sb, SB_SIMPLE, TRUE, 0);
    SENDP(sb, SB_SETTEXTA, SB_SIMPLEID, "Simple text");
    cp_flush();
    sb_misc();
    sb_picture("simple");
    SEND(sb, SB_SIMPLE, FALSE, 0);
    cp_flush();
    printf("  parent resized\n");
    SetWindowPos(cp_parent, NULL, 0, 0, 500, 400, SWP_NOMOVE | SWP_NOZORDER);
    SEND(sb, WM_SIZE, 0, 0);
    cp_flush();
    sb_misc();
    cp_click(sb, 50, 10, 0);
    cp_click(sb, 150, 10, 1);
    printf("  sb double click 250 10\n");
    SendMessageA(sb, WM_LBUTTONDBLCLK, 0, MAKELPARAM(250, 10));
    cp_flush();
    /* Which of the button's messages tells. */
    printf("  sb left down 60 10\n");
    SendMessageA(sb, WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(60, 10));
    printf("  sb left up 60 10\n");
    SendMessageA(sb, WM_LBUTTONUP, 0, MAKELPARAM(60, 10));
    printf("  sb right down 160 10\n");
    SendMessageA(sb, WM_RBUTTONDOWN, MK_RBUTTON, MAKELPARAM(160, 10));
    printf("  sb right up 160 10\n");
    SendMessageA(sb, WM_RBUTTONUP, 0, MAKELPARAM(160, 10));
    cp_flush();
    SEND(sb, SB_SIMPLE, FALSE, 0);
    SEND(sb, SB_SIMPLE, TRUE, 0);
    SEND(sb, SB_SIMPLE, TRUE, 0);
    SEND(sb, SB_SIMPLE, FALSE, 0);
    SetWindowPos(cp_parent, NULL, 0, 0, 600, 450, SWP_NOMOVE | SWP_NOZORDER);
    cp_destroy(sb);
}

int main(void) {
    cp_init("sb2222");
    one("grip", SBARS_SIZEGRIP);
    one("no grip", 0);
    one("ccs top", CCS_TOP);
    cp_done();
    return 0;
}
