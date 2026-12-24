/* What WinSCP's Login dialog and drive box lean on (#1878, #1879, #1880):
 *
 *   edit    a multiline edit (ES_MULTILINE, as Delphi's TUpDownEdit makes
 *           its Port number field) with EM_SETRECTNP and EM_SETRECT: the
 *           formatting rectangle EM_GETRECT says after them, where its
 *           characters are (EM_POSFROMCHAR), with ES_LEFT, ES_RIGHT and
 *           ES_CENTER, with and without WS_EX_CLIENTEDGE and margins; a
 *           NULL rectangle; a single-line edit; and a resize after one.
 *   alpha   an ILC_COLOR32 image list (with and without ILC_MASK) given a
 *           32-bit DIB section with alpha by ImageList_Add (no mask): the
 *           pixels ImageList_Draw (ILD_NORMAL, ILD_TRANSPARENT) and
 *           ImageList_DrawEx with a background draw over white and grey,
 *           for pixels of alpha 0, 255 and 128 (straight and
 *           premultiplied colours), and an image whose alpha is 0 all over.
 *   name    SHGetFileInfoW's SHGFI_DISPLAYNAME of "C:\" by path and by ID
 *           list (SHGFI_PIDL), the volume's label beside it.
 *
 *   cl /nologo /W3 /MT winscp1878.c comctl32.lib user32.lib gdi32.lib shell32.lib ole32.lib
 */
#include <windows.h>
#include <commctrl.h>
#include <shellapi.h>
#include <shlobj.h>
#include <stdio.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static HWND g_parent;

static HBITMAP dib32(int w, int h, DWORD **bits);

static void show_edit(const char *label, HWND e) {
    RECT r, c;
    LRESULT margins = SendMessageW(e, EM_GETMARGINS, 0, 0);
    int i, len = GetWindowTextLengthW(e);
    GetClientRect(e, &c);
    SendMessageW(e, EM_GETRECT, 0, (LPARAM)&r);
    printf("%s client=%ldx%ld rect=(%ld,%ld,%ld,%ld) margins=%d,%d pos=", label, c.right, c.bottom, r.left, r.top, r.right, r.bottom,
           LOWORD(margins), HIWORD(margins));
    for (i = 0; i <= len; i++) {
        LRESULT p = SendMessageW(e, EM_POSFROMCHAR, i, 0);
        printf("%s%d,%d", i ? " " : "", (short)LOWORD(p), (short)HIWORD(p));
    }
    printf("\n");
}

static HWND make_edit(DWORD style, DWORD ex, int w, int h) {
    HWND e = CreateWindowExW(ex, L"EDIT", L"22", WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | style, 10, 10, w, h, g_parent, (HMENU)100, GetModuleHandleW(NULL), NULL);
    SendMessageW(e, WM_SETFONT, (WPARAM)GetStockObject(DEFAULT_GUI_FONT), 0);
    return e;
}

static void edit_part(void) {
    static const struct { const char *name; DWORD style; } aligns[] = {{"left", ES_LEFT}, {"right", ES_RIGHT}, {"center", ES_CENTER}};
    static const struct { const char *name; DWORD ex; } edges[] = {{"plain", 0}, {"clientedge", WS_EX_CLIENTEDGE}, {"border", 0}};
    int a, b;
    for (a = 0; a < 3; a++) {
        for (b = 0; b < 3; b++) {
            DWORD style = ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL | ES_NOHIDESEL | aligns[a].style | (b == 2 ? WS_BORDER : 0);
            HWND e = make_edit(style, edges[b].ex, 70, 21);
            RECT c, r;
            char label[96];
            GetClientRect(e, &c);
            sprintf(label, "edit multi %s %s style=%#lx default", aligns[a].name, edges[b].name, (unsigned long)style);
            show_edit(label, e);
            /* TUpDownEdit.SetEditRect: (0, 0, ClientWidth - 17 - 2, ClientHeight + 1). */
            SetRect(&r, 0, 0, c.right - 19, c.bottom + 1);
            SendMessageW(e, EM_SETRECTNP, 0, (LPARAM)&r);
            sprintf(label, "edit multi %s %s setrectnp(0,0,%ld,%ld)", aligns[a].name, edges[b].name, r.right, r.bottom);
            show_edit(label, e);
            SetRect(&r, 5, 3, 40, 18);
            SendMessageW(e, EM_SETRECT, 0, (LPARAM)&r);
            sprintf(label, "edit multi %s %s setrect(5,3,40,18)", aligns[a].name, edges[b].name);
            show_edit(label, e);
            SetRect(&r, 2, 1, -3, 0);
            SendMessageW(e, EM_SETRECT, 1, (LPARAM)&r);
            sprintf(label, "edit multi %s %s setrect relative(2,1,-3,0)", aligns[a].name, edges[b].name);
            show_edit(label, e);
            SendMessageW(e, EM_SETMARGINS, EC_LEFTMARGIN | EC_RIGHTMARGIN, MAKELONG(4, 6));
            sprintf(label, "edit multi %s %s then margins 4,6", aligns[a].name, edges[b].name);
            show_edit(label, e);
            SetRect(&r, 5, 3, 40, 18);
            SendMessageW(e, EM_SETRECTNP, 0, (LPARAM)&r);
            sprintf(label, "edit multi %s %s margins then setrectnp(5,3,40,18)", aligns[a].name, edges[b].name);
            show_edit(label, e);
            SetWindowPos(e, NULL, 0, 0, 90, 25, SWP_NOMOVE | SWP_NOZORDER);
            sprintf(label, "edit multi %s %s resized 90x25", aligns[a].name, edges[b].name);
            show_edit(label, e);
            SendMessageW(e, EM_SETRECTNP, 0, 0);
            sprintf(label, "edit multi %s %s setrectnp(NULL)", aligns[a].name, edges[b].name);
            show_edit(label, e);
            SetRect(&r, -5, -4, 200, 100);
            SendMessageW(e, EM_SETRECTNP, 0, (LPARAM)&r);
            sprintf(label, "edit multi %s %s setrectnp(-5,-4,200,100)", aligns[a].name, edges[b].name);
            show_edit(label, e);
            DestroyWindow(e);
        }
    }
    {
        /* WM_PAINT with a DC in wParam, as the Delphi VCL paints a
         * double-buffered control (its memory DC): where the text is
         * drawn, and whether the window is left invalid. */
        static const DWORD styles[2] = {ES_MULTILINE | ES_RIGHT | ES_AUTOHSCROLL, ES_LEFT | ES_AUTOHSCROLL};
        int k, x, y;
        for (k = 0; k < 2; k++) {
            RECT c, upd;
            DWORD *dst;
            HWND e = make_edit(styles[k], WS_EX_CLIENTEDGE, 70, 21);
            HDC dc = CreateCompatibleDC(NULL);
            HBITMAP target;
            HGDIOBJ old;
            int first = -1, last = -1, ink = 0;
            GetClientRect(e, &c);
            target = dib32(c.right, c.bottom, &dst);
            old = SelectObject(dc, target);
            for (x = 0; x < c.right * c.bottom; x++) dst[x] = 0x00123456;
            UpdateWindow(e);
            InvalidateRect(e, NULL, FALSE);
            SendMessageW(e, WM_PAINT, (WPARAM)dc, 0);
            GdiFlush();
            for (x = 0; x < c.right; x++) {
                for (y = 0; y < c.bottom; y++) {
                    DWORD p = dst[y * c.right + x] & 0xFFFFFF;
                    if (p != 0x123456 && p != 0xFFFFFF) {
                        if (first < 0) first = x;
                        last = x;
                        ink++;
                    }
                }
            }
            printf("edit wmpaint-dc %s client=%ldx%ld ink=%d columns=%d..%d filled=%s invalid-after=%s\n", k ? "single left" : "multi right", c.right, c.bottom, ink, first, last,
                   (dst[0] & 0xFFFFFF) == 0x123456 ? "no" : "yes", GetUpdateRect(e, &upd, FALSE) ? "yes" : "no");
            SelectObject(dc, old);
            DeleteObject(target);
            DeleteDC(dc);
            DestroyWindow(e);
        }
    }
    {
        RECT r;
        HWND e = make_edit(ES_RIGHT | ES_AUTOHSCROLL, WS_EX_CLIENTEDGE, 70, 21);
        show_edit("edit single right clientedge default", e);
        SetRect(&r, 0, 0, 47, 18);
        SendMessageW(e, EM_SETRECTNP, 0, (LPARAM)&r);
        show_edit("edit single right clientedge setrectnp(0,0,47,18)", e);
        SendMessageW(e, EM_SETRECT, 0, (LPARAM)&r);
        show_edit("edit single right clientedge setrect(0,0,47,18)", e);
        DestroyWindow(e);
    }
}

static HBITMAP dib32(int w, int h, DWORD **bits) {
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    return CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, (void **)bits, NULL, 0);
}

static void alpha_part(void) {
    /* One row of eight pixels: alpha 0 (black), alpha 0 (red), opaque
     * green, straight 50% green, premultiplied 50% green, straight 50%
     * red over nothing, alpha 255 white, alpha 64 blue. */
    static const DWORD row[8] = {0x00000000, 0x00FF0000, 0xFF00FF00, 0x8000FF00, 0x80008000, 0x80FF0000, 0xFFFFFFFF, 0x400000FF};
    static const DWORD flat[8] = {0x00000000, 0x00FF0000, 0x0000FF00, 0x00008000, 0x00123456, 0x00FF00FF, 0x00FFFFFF, 0x000000FF};
    static const struct { const char *name; UINT flags; } lists[] = {{"color32", ILC_COLOR32}, {"color32|mask", ILC_COLOR32 | ILC_MASK}};
    static const struct { const char *name; UINT style; int ex; COLORREF bk; } draws[] = {
        {"draw normal", ILD_NORMAL, 0, 0},
        {"draw transparent", ILD_TRANSPARENT, 0, 0},
        {"drawex bk=CLR_NONE normal", ILD_NORMAL, 1, CLR_NONE},
        {"drawex bk=CLR_DEFAULT normal", ILD_NORMAL, 1, CLR_DEFAULT},
        {"drawex bk=0x0000ff normal", ILD_NORMAL, 1, 0x0000FF},
        {"drawex bk=0x0000ff transparent", ILD_TRANSPARENT, 1, 0x0000FF},
        {"draw blend50", ILD_BLEND50, 0, 0},
    };
    static const DWORD unders[2] = {0x00FFFFFF, 0x00808080};
    int l, d, u, i, kind;
    for (kind = 0; kind < 2; kind++) {
        for (l = 0; l < 2; l++) {
            DWORD *src;
            HBITMAP image = dib32(8, 1, &src);
            HIMAGELIST list = ImageList_Create(8, 1, lists[l].flags, 1, 1);
            int added;
            for (i = 0; i < 8; i++) src[i] = kind ? flat[i] : row[i];
            GdiFlush();
            added = ImageList_Add(list, image, NULL);
            printf("alpha %s %s add=%d bk=%#lx\n", kind ? "flat" : "row", lists[l].name, added, (unsigned long)ImageList_GetBkColor(list));
            for (d = 0; d < (int)(sizeof draws / sizeof draws[0]); d++) {
                for (u = 0; u < 2; u++) {
                    DWORD *dst;
                    HDC dc = CreateCompatibleDC(NULL);
                    HBITMAP target = dib32(8, 1, &dst);
                    HGDIOBJ old = SelectObject(dc, target);
                    for (i = 0; i < 8; i++) dst[i] = unders[u];
                    GdiFlush();
                    if (draws[d].ex) {
                        ImageList_DrawEx(list, 0, dc, 0, 0, 0, 0, draws[d].bk, CLR_DEFAULT, draws[d].style);
                    } else {
                        ImageList_Draw(list, 0, dc, 0, 0, draws[d].style);
                    }
                    GdiFlush();
                    printf("  %s over %06lx:", draws[d].name, (unsigned long)unders[u]);
                    for (i = 0; i < 8; i++) printf(" %08lx", (unsigned long)dst[i]);
                    printf("\n");
                    SelectObject(dc, old);
                    DeleteObject(target);
                    DeleteDC(dc);
                }
            }
            {
                IMAGEINFO info;
                if (ImageList_GetImageInfo(list, 0, &info)) {
                    DIBSECTION ds;
                    int got = GetObjectW(info.hbmImage, sizeof ds, &ds);
                    printf("  imageinfo image bpp=%d mask=%s", got ? ds.dsBm.bmBitsPixel : -1, info.hbmMask ? "yes" : "none");
                    if (got >= (int)sizeof(DIBSECTION) && ds.dsBm.bmBits) {
                        DWORD *bits = (DWORD *)ds.dsBm.bmBits;
                        int top_down = ds.dsBmih.biHeight < 0;
                        int stride = ds.dsBm.bmWidthBytes / 4;
                        int y = top_down ? info.rcImage.top : ds.dsBm.bmHeight - 1 - info.rcImage.top;
                        printf(" stored:");
                        for (i = 0; i < 8; i++) printf(" %08lx", (unsigned long)bits[y * stride + info.rcImage.left + i]);
                    }
                    printf("\n");
                }
            }
            ImageList_Destroy(list);
            DeleteObject(image);
        }
    }
}

/* Round mask1880: what ImageList_Draw's ILD_MASK (and ILD_IMAGE) draw,
 * which the Delphi VCL draws into a monochrome bitmap to make the mask of
 * a list it builds from another (WinSCP's Login button image): a list of
 * alpha images (ImageList_Add of a 32-bit DIB, and ImageList_AddIcon of
 * an icon CreateIconIndirect makes of one with an all-black mask, as
 * PngComponents' TPngImageList adds its PNGs), a 24-bit list with a mask
 * bitmap, a 32-bit list without ILC_MASK; into a 32-bit DIB and a 1-bit
 * bitmap. */
static void mask_part(void) {
    static const DWORD argb[6] = {0x00000000, 0xFF00FF00, 0x80FF0000, 0x00FFFFFF, 0x7F0000FF, 0x01123456};
    static const struct { const char *name; UINT style; } styles[] = {
        {"normal", ILD_NORMAL}, {"mask", ILD_MASK}, {"transparent", ILD_TRANSPARENT}, {"image", 0x20}, {"mask|image", ILD_MASK | 0x20},
        {"preservealpha", 0x1000}, {"mask|preservealpha", ILD_MASK | 0x1000}};
    int kind, s, i;
    for (kind = 0; kind < 4; kind++) {
        HIMAGELIST list = NULL;
        DWORD *src;
        HBITMAP image = dib32(6, 1, &src);
        const char *name = "";
        for (i = 0; i < 6; i++) src[i] = argb[i];
        GdiFlush();
        if (kind == 0) {
            name = "color32|mask add alpha";
            list = ImageList_Create(6, 1, ILC_COLOR32 | ILC_MASK, 1, 1);
            ImageList_Add(list, image, NULL);
        } else if (kind == 1) {
            ICONINFO ii = {TRUE, 0, 0, NULL, NULL};
            HBITMAP mask = CreateBitmap(6, 1, 1, 1, NULL);
            HDC dc = CreateCompatibleDC(NULL);
            HGDIOBJ old = SelectObject(dc, mask);
            HICON icon;
            PatBlt(dc, 0, 0, 6, 1, BLACKNESS);
            SelectObject(dc, old);
            DeleteDC(dc);
            ii.hbmColor = image;
            ii.hbmMask = mask;
            icon = CreateIconIndirect(&ii);
            name = "color32|mask addicon alpha";
            list = ImageList_Create(6, 1, ILC_COLOR32 | ILC_MASK, 1, 1);
            printf("mask1880 icon=%s added=%d\n", icon ? "yes" : "no", ImageList_AddIcon(list, icon));
            DestroyIcon(icon);
            DeleteObject(mask);
        } else if (kind == 2) {
            /* 24-bit colours, a mask bitmap: pixels 0, 2 and 4 see-through. */
            static const BYTE bits[2] = {0xA8, 0x00};
            HBITMAP mask = CreateBitmap(6, 1, 1, 1, bits);
            name = "color24|mask add with mask";
            list = ImageList_Create(6, 1, ILC_COLOR24 | ILC_MASK, 1, 1);
            ImageList_Add(list, image, mask);
            DeleteObject(mask);
        } else {
            name = "color32 add alpha";
            list = ImageList_Create(6, 1, ILC_COLOR32, 1, 1);
            ImageList_Add(list, image, NULL);
        }
        printf("mask1880 %s count=%d\n", name, ImageList_GetImageCount(list));
        for (s = 0; s < (int)(sizeof styles / sizeof styles[0]); s++) {
            DWORD *dst;
            HDC dc = CreateCompatibleDC(NULL);
            HBITMAP target = dib32(6, 1, &dst);
            HBITMAP mono = CreateBitmap(6, 1, 1, 1, NULL);
            HGDIOBJ old = SelectObject(dc, target);
            for (i = 0; i < 6; i++) dst[i] = 0x00808080;
            GdiFlush();
            ImageList_Draw(list, 0, dc, 0, 0, styles[s].style);
            GdiFlush();
            printf("  %s into dib32 over 808080:", styles[s].name);
            for (i = 0; i < 6; i++) printf(" %08lx", (unsigned long)dst[i]);
            /* Into a monochrome bitmap: white first, as the VCL's. */
            SelectObject(dc, mono);
            SetTextColor(dc, RGB(0, 0, 0));
            SetBkColor(dc, RGB(255, 255, 255));
            PatBlt(dc, 0, 0, 6, 1, WHITENESS);
            ImageList_Draw(list, 0, dc, 0, 0, styles[s].style);
            printf(" | into mono over white:");
            for (i = 0; i < 6; i++) printf(" %d", GetPixel(dc, i, 0) == RGB(255, 255, 255));
            PatBlt(dc, 0, 0, 6, 1, BLACKNESS);
            ImageList_Draw(list, 0, dc, 0, 0, styles[s].style);
            printf(" | over black:");
            for (i = 0; i < 6; i++) printf(" %d", GetPixel(dc, i, 0) == RGB(255, 255, 255));
            printf("\n");
            SelectObject(dc, old);
            DeleteObject(target);
            DeleteObject(mono);
            DeleteDC(dc);
        }
        ImageList_Destroy(list);
        DeleteObject(image);
    }
}

static void name_part(void) {
    SHFILEINFOW info;
    WCHAR label[MAX_PATH] = L"", fs[64] = L"";
    DWORD serial = 0, longest = 0, flags = 0;
    PIDLIST_ABSOLUTE pidl = NULL;
    DWORD_PTR got;
    BOOL volume = GetVolumeInformationW(L"C:\\", label, MAX_PATH, &serial, &longest, &flags, fs, 64);
    printf("name volume=%d label=\"%ls\" fs=%ls\n", volume, label, fs);
    ZeroMemory(&info, sizeof info);
    got = SHGetFileInfoW(L"C:\\", 0, &info, sizeof info, SHGFI_DISPLAYNAME);
    printf("name path C:\\ ret=%Iu display=\"%ls\" attributes=%#lx sizeof=%u\n", got, info.szDisplayName, (unsigned long)info.dwAttributes, (unsigned)sizeof info);
    ZeroMemory(&info, sizeof info);
    got = SHGetFileInfoW(L"C:", 0, &info, sizeof info, SHGFI_DISPLAYNAME);
    printf("name path C: ret=%Iu display=\"%ls\"\n", got, info.szDisplayName);
    if (SUCCEEDED(SHParseDisplayName(L"C:\\", NULL, &pidl, 0, NULL))) {
        ZeroMemory(&info, sizeof info);
        got = SHGetFileInfoW((LPCWSTR)pidl, 0, &info, sizeof info, SHGFI_PIDL | SHGFI_DISPLAYNAME);
        printf("name pidl C:\\ ret=%Iu display=\"%ls\"\n", got, info.szDisplayName);
        CoTaskMemFree(pidl);
    }
    if (SUCCEEDED(SHParseDisplayName(L"C:\\Windows", NULL, &pidl, 0, NULL))) {
        ZeroMemory(&info, sizeof info);
        got = SHGetFileInfoW((LPCWSTR)pidl, 0, &info, sizeof info, SHGFI_PIDL | SHGFI_DISPLAYNAME);
        printf("name pidl C:\\Windows ret=%Iu display=\"%ls\"\n", got, info.szDisplayName);
        CoTaskMemFree(pidl);
    }
}

int main(void) {
    WNDCLASSW wc = {0};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    InitCommonControlsEx(&icc);
    CoInitialize(NULL);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"Probe1878";
    RegisterClassW(&wc);
    g_parent = CreateWindowExW(0, L"Probe1878", L"probe", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 400, 300, NULL, NULL, wc.hInstance, NULL);
    edit_part();
    alpha_part();
    mask_part();
    name_part();
    DestroyWindow(g_parent);
    return 0;
}
