/* obm2717.c: the system's own bitmaps, LoadBitmap(NULL, OBM_...) (#2717).
   Inno Setup's list of check boxes takes the size of a box from
   OBM_CHECKBOXES (a quarter of its width, a third of its height), so a
   system without that bitmap draws its rows with no box.

   For each number of 32730 to 32767: whether LoadBitmap has it, its size,
   planes and bits, the last error (0xBEEF before), whether a second call
   gives another handle, and whether LoadImage has it too.

   OBM_CHECKBOXES, four columns and three rows: for each cell, how many
   pixels differ from what DrawFrameControl draws in a square of the same
   size, for each state tried. No pixels are printed. */
#define OEMRESOURCE
#include <windows.h>
#include <stdio.h>

static void sizes(void) {
    int id;
    for (id = 32730; id <= 32767; id++) {
        BITMAP b;
        HBITMAP h, two, image;
        DWORD error;
        ZeroMemory(&b, sizeof b);
        SetLastError(0xBEEF);
        h = LoadBitmapW(NULL, MAKEINTRESOURCEW(id));
        error = GetLastError();
        two = LoadBitmapW(NULL, MAKEINTRESOURCEW(id));
        image = (HBITMAP)LoadImageW(NULL, MAKEINTRESOURCEW(id), IMAGE_BITMAP, 0, 0, 0);
        if (h) GetObjectW(h, sizeof b, &b);
        printf("obm %d there=%d %ldx%ld planes=%d bits=%d other=%d image=%d error=%lx deleted=%d\n", id, h != NULL, b.bmWidth, b.bmHeight,
               b.bmPlanes, b.bmBitsPixel, h != two, image != NULL, error, h ? DeleteObject(h) : -1);
    }
}

static const struct { const char *name; UINT state; } states[] = {
    {"check", DFCS_BUTTONCHECK},
    {"check+checked", DFCS_BUTTONCHECK | DFCS_CHECKED},
    {"check+pushed", DFCS_BUTTONCHECK | DFCS_PUSHED},
    {"check+checked+pushed", DFCS_BUTTONCHECK | DFCS_CHECKED | DFCS_PUSHED},
    {"check+inactive", DFCS_BUTTONCHECK | DFCS_INACTIVE},
    {"check+checked+inactive", DFCS_BUTTONCHECK | DFCS_CHECKED | DFCS_INACTIVE},
    {"radio", DFCS_BUTTONRADIO},
    {"radio+checked", DFCS_BUTTONRADIO | DFCS_CHECKED},
    {"radio+pushed", DFCS_BUTTONRADIO | DFCS_PUSHED},
    {"radio+checked+pushed", DFCS_BUTTONRADIO | DFCS_CHECKED | DFCS_PUSHED},
    {"radio+inactive", DFCS_BUTTONRADIO | DFCS_INACTIVE},
    {"radio+checked+inactive", DFCS_BUTTONRADIO | DFCS_CHECKED | DFCS_INACTIVE},
    {"3state", DFCS_BUTTON3STATE},
    {"3state+checked", DFCS_BUTTON3STATE | DFCS_CHECKED},
    {"3state+checked+pushed", DFCS_BUTTON3STATE | DFCS_CHECKED | DFCS_PUSHED},
    {"3state+checked+inactive", DFCS_BUTTON3STATE | DFCS_CHECKED | DFCS_INACTIVE},
};

static void cells(void) {
    HDC screen = GetDC(NULL), from = CreateCompatibleDC(screen), to = CreateCompatibleDC(screen);
    HBITMAP boxes = LoadBitmapW(NULL, MAKEINTRESOURCEW(OBM_CHECKBOXES));
    BITMAP b;
    int cw, ch, row, column, s, x, y;
    if (!boxes) return;
    GetObjectW(boxes, sizeof b, &b);
    cw = b.bmWidth / 4;
    ch = b.bmHeight / 3;
    SelectObject(from, boxes);
    SelectObject(to, CreateCompatibleBitmap(screen, cw, ch));
    for (row = 0; row < 3; row++)
        for (column = 0; column < 4; column++)
            for (s = 0; s < (int)(sizeof states / sizeof states[0]); s++) {
                RECT r = {0, 0, 0, 0};
                int differ = 0;
                r.right = cw;
                r.bottom = ch;
                FillRect(to, &r, GetSysColorBrush(COLOR_BTNFACE));
                DrawFrameControl(to, &r, DFC_BUTTON, states[s].state);
                for (y = 0; y < ch; y++)
                    for (x = 0; x < cw; x++) differ += GetPixel(from, column * cw + x, row * ch + y) != GetPixel(to, x, y);
                printf("cell %d,%d %s differ=%d of %d\n", row, column, states[s].name, differ, cw * ch);
            }
}

int main(void) {
    printf("dpi %d menucheck %dx%d\n", GetDeviceCaps(GetDC(NULL), LOGPIXELSX), GetSystemMetrics(SM_CXMENUCHECK), GetSystemMetrics(SM_CYMENUCHECK));
    sizes();
    cells();
    return 0;
}
