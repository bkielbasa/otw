/* icon2934: what LoadIcon, LoadImage, LoadIconMetric, LoadIconWithScaleDown,
 * CopyIcon, CopyImage and SHGetStockIconInfo give for the standard system
 * icons (IDI_APPLICATION..IDI_SHIELD) across sizes and flags, and what
 * GetIconInfo, GetObject and GetDIBits (1-bit and 32-bit, top-down and
 * bottom-up) answer on their bitmaps and on non-alpha icons (#2934).
 *
 * Built with comctl32 v6 manifest so LoadIconMetric and
 * LoadIconWithScaleDown are imported. Prints only dimensions, depths,
 * handle-sharing / DestroyIcon behaviour, GetIconInfoEx origins and
 * corner/edge/opaque summary predicates — never Microsoft's icon art.
 */
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _UNICODE
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef HRESULT(WINAPI *LoadIconMetricFn)(HINSTANCE, PCWSTR, int, HICON *);
typedef HRESULT(WINAPI *LoadIconWithScaleDownFn)(HINSTANCE, PCWSTR, int, int, HICON *);
typedef struct {
    DWORD cbSize;
    HICON hIcon;
    int iSysImageIndex;
    int iIcon;
    WCHAR szPath[MAX_PATH];
} OTW_SHSTOCKICONINFO;
typedef HRESULT(WINAPI *SHGetStockIconInfoFn)(int, UINT, OTW_SHSTOCKICONINFO *);
typedef HRESULT(WINAPI *SHDefExtractIconWFn)(PCWSTR, int, UINT, HICON *, HICON *, UINT);

static void inspect_icon(const char *tag, HICON icon, HICON second, int check_destroy)
{
    ICONINFO ii;
    ICONINFOEXW ex;
    BITMAP bm_mask, bm_col;
    HDC screen;
    DWORD *col32 = NULL, *mask32 = NULL;
    BYTE *mask1_td = NULL, *mask1_bu = NULL;
    int w, h, x, y;
    int any_opaque = 0, any_partial = 0, any_zero = 0, straight_gt_a = 0;
    int mask1_max_a = -1, mask0_min_a = 256;
    int td_eq = 1, bu_eq = 1, stride1;
    BYTE bmi1_buf[sizeof(BITMAPINFOHEADER) + 2 * sizeof(RGBQUAD)];
    BITMAPINFO bmi32;
    char mod[MAX_PATH], res[MAX_PATH];
    BOOL alive_after = -1, des_ret = -1;

    if (!icon) {
        printf("%s: NULL err=%lu\n", tag, GetLastError());
        return;
    }
    ZeroMemory(&ii, sizeof ii);
    if (!GetIconInfo(icon, &ii)) {
        printf("%s: GetIconInfo=0 err=%lu\n", tag, GetLastError());
        return;
    }
    ZeroMemory(&bm_mask, sizeof bm_mask);
    ZeroMemory(&bm_col, sizeof bm_col);
    GetObjectW(ii.hbmMask, sizeof bm_mask, &bm_mask);
    if (ii.hbmColor)
        GetObjectW(ii.hbmColor, sizeof bm_col, &bm_col);

    w = ii.hbmColor ? bm_col.bmWidth : bm_mask.bmWidth;
    h = ii.hbmColor ? bm_col.bmHeight : bm_mask.bmHeight / 2;

    screen = GetDC(NULL);
    if (ii.hbmColor && w > 0 && h > 0) {
        col32 = (DWORD *)calloc((size_t)(w * h), sizeof(DWORD));
        mask32 = (DWORD *)calloc((size_t)(w * h), sizeof(DWORD));
        stride1 = ((w + 31) / 32) * 4;
        mask1_td = (BYTE *)calloc((size_t)(stride1 * h), 1);
        mask1_bu = (BYTE *)calloc((size_t)(stride1 * h), 1);

        ZeroMemory(&bmi32, sizeof bmi32);
        bmi32.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi32.bmiHeader.biWidth = w;
        bmi32.bmiHeader.biHeight = -h;
        bmi32.bmiHeader.biPlanes = 1;
        bmi32.bmiHeader.biBitCount = 32;
        bmi32.bmiHeader.biCompression = BI_RGB;
        GetDIBits(screen, ii.hbmColor, 0, (UINT)h, col32, &bmi32, DIB_RGB_COLORS);
        GetDIBits(screen, ii.hbmMask, 0, (UINT)h, mask32, &bmi32, DIB_RGB_COLORS);

        memset(bmi1_buf, 0xCC, sizeof bmi1_buf);
        {
            BITMAPINFO *b1 = (BITMAPINFO *)bmi1_buf;
            ZeroMemory(&b1->bmiHeader, sizeof(BITMAPINFOHEADER));
            b1->bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
            b1->bmiHeader.biWidth = w;
            b1->bmiHeader.biHeight = -h;
            b1->bmiHeader.biPlanes = 1;
            b1->bmiHeader.biBitCount = 1;
            b1->bmiHeader.biCompression = BI_RGB;
            GetDIBits(screen, ii.hbmMask, 0, (UINT)h, mask1_td, b1, DIB_RGB_COLORS);

            b1->bmiHeader.biHeight = h;
            GetDIBits(screen, ii.hbmMask, 0, (UINT)h, mask1_bu, b1, DIB_RGB_COLORS);
        }

        for (y = 0; y < h; y++) {
            for (x = 0; x < w; x++) {
                DWORD p = col32[y * w + x];
                DWORD m = mask32[y * w + x] & 0xFFFFFF;
                int a = (int)(p >> 24);
                int r = (int)((p >> 16) & 0xFF);
                int g = (int)((p >> 8) & 0xFF);
                int b = (int)(p & 0xFF);
                int bit_td = (mask1_td[y * stride1 + x / 8] >> (7 - (x % 8))) & 1;
                int bit_bu = (mask1_bu[(h - 1 - y) * stride1 + x / 8] >> (7 - (x % 8))) & 1;
                if (a == 0) any_zero = 1;
                else if (a == 255) any_opaque = 1;
                else any_partial = 1;
                if (a > 0 && a < 255 && (r > a || g > a || b > a))
                    straight_gt_a = 1;
                if (m != 0) {
                    if (a > mask1_max_a) mask1_max_a = a;
                } else {
                    if (a < mask0_min_a) mask0_min_a = a;
                }
                if (bit_td != (m != 0)) td_eq = 0;
                if (bit_bu != (m != 0)) bu_eq = 0;
            }
        }
    }
    ReleaseDC(NULL, screen);

    ZeroMemory(&ex, sizeof ex);
    ex.cbSize = sizeof ex;
    mod[0] = res[0] = 0;
    if (GetIconInfoExW(icon, &ex)) {
        WideCharToMultiByte(CP_ACP, 0, ex.szModName, -1, mod, MAX_PATH, NULL, NULL);
        WideCharToMultiByte(CP_ACP, 0, ex.szResName, -1, res, MAX_PATH, NULL, NULL);
        if (ex.hbmMask) DeleteObject(ex.hbmMask);
        if (ex.hbmColor) DeleteObject(ex.hbmColor);
    }

    printf("%s: fIcon=%d hot=%lu,%lu mask=%ldx%ld/%u/%u col=%ldx%ld/%u/%u",
           tag, ii.fIcon, ii.xHotspot, ii.yHotspot,
           bm_mask.bmWidth, bm_mask.bmHeight, bm_mask.bmPlanes, bm_mask.bmBitsPixel,
           bm_col.bmWidth, bm_col.bmHeight, bm_col.bmPlanes, bm_col.bmBitsPixel);
    if (second)
        printf(" same=%d", icon == second ? 1 : 0);
    if (col32) {
        DWORD c0 = col32[0], c1 = col32[w - 1], c2 = col32[(h - 1) * w], c3 = col32[h * w - 1];
        DWORD m0 = mask32[0] & 0xFFFFFF;
        BITMAPINFO *b1 = (BITMAPINFO *)bmi1_buf;
        DWORD q0 = *(DWORD *)&b1->bmiColors[0] & 0xFFFFFF;
        DWORD q1 = *(DWORD *)&b1->bmiColors[1] & 0xFFFFFF;
        printf(" c0_a=%lu corners_a0=%d m0=%06lX a(0/part/255)=%d/%d/%d straight=%d m1_maxa=%d m0_mina=%d m1_pal=%06lX,%06lX td_eq=%d bu_eq=%d",
               c0 >> 24,
               ((c0 >> 24) == 0 && (c1 >> 24) == 0 && (c2 >> 24) == 0 && (c3 >> 24) == 0) ? 1 : 0,
               m0, any_zero, any_partial, any_opaque, straight_gt_a,
               mask1_max_a, mask0_min_a, q0, q1, td_eq, bu_eq);
    }
    printf(" ex=(id=%u mod=\"%s\" res=\"%s\")", ex.wResID, mod, res);

    DeleteObject(ii.hbmMask);
    if (ii.hbmColor) DeleteObject(ii.hbmColor);

    if (check_destroy) {
        ICONINFO ii2;
        ZeroMemory(&ii2, sizeof ii2);
        des_ret = DestroyIcon(icon);
        alive_after = GetIconInfo(icon, &ii2);
        if (alive_after) {
            DeleteObject(ii2.hbmMask);
            if (ii2.hbmColor) DeleteObject(ii2.hbmColor);
        }
        printf(" destroy=%d alive=%d", des_ret, alive_after);
    }
    printf("\n");

    free(col32);
    free(mask32);
    free(mask1_td);
    free(mask1_bu);
}

static void check_two_pass_dibits(void)
{
    HICON icon = LoadIconW(NULL, IDI_QUESTION);
    ICONINFO ii;
    HDC screen = GetDC(NULL);
    BITMAPINFO bi;
    int r_col, r_mask;
    GetIconInfo(icon, &ii);
    ZeroMemory(&bi, sizeof bi);
    bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    r_col = GetDIBits(screen, ii.hbmColor, 0, 0, NULL, &bi, DIB_RGB_COLORS);
    printf("twopass_col: ret=%d %ldx%ld planes=%u bpp=%u comp=%lu size=%lu\n",
           r_col, bi.bmiHeader.biWidth, bi.bmiHeader.biHeight,
           bi.bmiHeader.biPlanes, bi.bmiHeader.biBitCount,
           bi.bmiHeader.biCompression, bi.bmiHeader.biSizeImage);
    ZeroMemory(&bi, sizeof bi);
    bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    r_mask = GetDIBits(screen, ii.hbmMask, 0, 0, NULL, &bi, DIB_RGB_COLORS);
    printf("twopass_mask: ret=%d %ldx%ld planes=%u bpp=%u comp=%lu size=%lu\n",
           r_mask, bi.bmiHeader.biWidth, bi.bmiHeader.biHeight,
           bi.bmiHeader.biPlanes, bi.bmiHeader.biBitCount,
           bi.bmiHeader.biCompression, bi.bmiHeader.biSizeImage);
    DeleteObject(ii.hbmMask);
    DeleteObject(ii.hbmColor);
    ReleaseDC(NULL, screen);
}

static HICON make_pal4_icon(void)
{
    BYTE dib[40 + 16 * 4 + 16 * 8 + 16 * 4];
    BITMAPINFOHEADER *h = (BITMAPINFOHEADER *)dib;
    BYTE *pal = dib + 40, *xor_b = pal + 64, *and_b = xor_b + 16 * 8;
    int x, y;
    memset(dib, 0, sizeof dib);
    h->biSize = 40;
    h->biWidth = 16;
    h->biHeight = 32;
    h->biPlanes = 1;
    h->biBitCount = 4;
    pal[5 * 4 + 0] = 0x80; /* blue */
    pal[15 * 4 + 0] = pal[15 * 4 + 1] = pal[15 * 4 + 2] = 0xFF; /* white */
    for (y = 0; y < 16; y++) {
        BYTE *row = xor_b + (15 - y) * 8;
        BYTE *mrow = and_b + (15 - y) * 4;
        for (x = 0; x < 16; x++) {
            int outside = (x < 3 || x >= 13 || y < 3 || y >= 13);
            if (outside) {
                mrow[x / 8] |= (BYTE)(0x80 >> (x % 8));
            } else {
                int idx = (x >= 6 && x < 10 && y >= 6 && y < 10) ? 5 : 15;
                row[x / 2] |= (BYTE)((x & 1) ? idx : (idx << 4));
            }
        }
    }
    return CreateIconFromResourceEx(dib, sizeof dib, TRUE, 0x00030000, 0, 0, 0);
}

static HICON make_ddb24_icon(void)
{
    HDC screen = GetDC(NULL);
    BITMAPINFO bi;
    BYTE *bits = NULL;
    HBITMAP col, mask;
    BYTE mask_bits[16 * 2];
    ICONINFO ii;
    HICON icon;
    int x, y;
    ZeroMemory(&bi, sizeof bi);
    bi.bmiHeader.biSize = 40;
    bi.bmiHeader.biWidth = 16;
    bi.bmiHeader.biHeight = -16;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 24;
    col = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    memset(mask_bits, 0, sizeof mask_bits);
    for (y = 0; y < 16; y++) {
        for (x = 0; x < 16; x++) {
            int outside = (x < 3 || x >= 13 || y < 3 || y >= 13);
            if (outside) {
                mask_bits[y * 2 + x / 8] |= (BYTE)(0x80 >> (x % 8));
            } else {
                BYTE *p = bits + y * 48 + x * 3;
                p[0] = 0x56; p[1] = 0x34; p[2] = 0x12;
            }
        }
    }
    mask = CreateBitmap(16, 16, 1, 1, mask_bits);
    ZeroMemory(&ii, sizeof ii);
    ii.fIcon = TRUE;
    ii.hbmMask = mask;
    ii.hbmColor = col;
    icon = CreateIconIndirect(&ii);
    DeleteObject(col);
    DeleteObject(mask);
    ReleaseDC(NULL, screen);
    return icon;
}

/* Qt 5 pipeline A: GetIconInfo + GetDIBits(hbmColor, 32) + if no alpha, GetDIBits(hbmMask, 1/32). */
static void qt5_dibits_pipeline(const char *name, HICON icon)
{
    ICONINFO ii;
    BITMAP bm;
    HDC screen = GetDC(NULL);
    BITMAPINFO bmi;
    DWORD *img, *msk;
    int w, h, i, found_alpha = 0;
    GetIconInfo(icon, &ii);
    GetObjectW(ii.hbmColor, sizeof bm, &bm);
    w = bm.bmWidth; h = bm.bmHeight;
    img = (DWORD *)calloc((size_t)(w * h), 4);
    msk = (DWORD *)calloc((size_t)(w * h), 4);
    ZeroMemory(&bmi, sizeof bmi);
    bmi.bmiHeader.biSize = 40;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    GetDIBits(screen, ii.hbmColor, 0, (UINT)h, img, &bmi, DIB_RGB_COLORS);
    for (i = 0; i < w * h; i++)
        if ((img[i] >> 24) != 0) { found_alpha = 1; break; }
    if (!found_alpha) {
        GetDIBits(screen, ii.hbmMask, 0, (UINT)h, msk, &bmi, DIB_RGB_COLORS);
        for (i = 0; i < w * h; i++) {
            if (((msk[i] >> 16) & 0xFF) != 0)
                img[i] = 0;
            else
                img[i] |= 0xFF000000u;
        }
    }
    printf("qt5_dibits %s: bpp=%u found_alpha=%d corner_a=%lu mid_a=%lu\n",
           name, bm.bmBitsPixel, found_alpha, img[0] >> 24, img[(h / 2) * w + (w / 2)] >> 24);
    free(img); free(msk);
    DeleteObject(ii.hbmMask); DeleteObject(ii.hbmColor);
    ReleaseDC(NULL, screen);
}

/* Qt 5 pipeline B: CreateDIBSection + DrawIconEx(DI_NORMAL) + GetDIBits + if no alpha DrawIconEx(DI_MASK). */
static void qt5_drawiconex_pipeline(const char *name, HICON icon)
{
    ICONINFO ii;
    HDC screen = GetDC(NULL), hdc = CreateCompatibleDC(screen);
    BITMAPINFO bmi;
    DWORD *bits = NULL, *img, *msk;
    HBITMAP sec, old;
    int w, h, i, found_alpha = 0;
    GetIconInfo(icon, &ii);
    w = (int)ii.xHotspot * 2;
    h = (int)ii.yHotspot * 2;
    DeleteObject(ii.hbmMask);
    if (ii.hbmColor) DeleteObject(ii.hbmColor);

    ZeroMemory(&bmi, sizeof bmi);
    bmi.bmiHeader.biSize = 40;
    bmi.bmiHeader.biWidth = w;
    bmi.bmiHeader.biHeight = -h;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    sec = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    old = (HBITMAP)SelectObject(hdc, sec);
    DrawIconEx(hdc, 0, 0, icon, w, h, 0, NULL, DI_NORMAL);
    img = (DWORD *)calloc((size_t)(w * h), 4);
    msk = (DWORD *)calloc((size_t)(w * h), 4);
    GetDIBits(hdc, sec, 0, (UINT)h, img, &bmi, DIB_RGB_COLORS);
    for (i = 0; i < w * h; i++)
        if ((img[i] >> 24) != 0) { found_alpha = 1; break; }
    if (!found_alpha) {
        DrawIconEx(hdc, 0, 0, icon, w, h, 0, NULL, DI_MASK);
        GetDIBits(hdc, sec, 0, (UINT)h, msk, &bmi, DIB_RGB_COLORS);
        for (i = 0; i < w * h; i++) {
            if (((msk[i] >> 16) & 0xFF) != 0)
                img[i] = 0;
            else
                img[i] |= 0xFF000000u;
        }
    }
    printf("qt5_drawex %s: found_alpha=%d corner_a=%lu mid_a=%lu\n",
           name, found_alpha, img[0] >> 24, img[(h / 2) * w + (w / 2)] >> 24);
    SelectObject(hdc, old);
    DeleteObject(sec);
    DeleteDC(hdc);
    ReleaseDC(NULL, screen);
    free(img); free(msk);
}

int main(void)
{
    static const struct { const char *name; unsigned id; } std_icons[] = {
        {"IDI_APPLICATION", 32512},
        {"IDI_HAND", 32513},
        {"IDI_QUESTION", 32514},
        {"IDI_EXCLAMATION", 32515},
        {"IDI_ASTERISK", 32516},
        {"IDI_WINLOGO", 32517},
        {"IDI_SHIELD", 32518},
        {"IDI_32519", 32519},
        {"IDI_1", 1},
    };
    static const int sizes[][2] = {
        {0, 0}, {16, 16}, {20, 20}, {24, 24}, {32, 32}, {40, 40}, {48, 48}, {64, 64}, {256, 256}, {40, 24}
    };
    static const struct { const char *name; UINT flags; } flag_cases[] = {
        {"0", 0},
        {"DEF", LR_DEFAULTSIZE},
        {"SHARED", LR_SHARED},
        {"SHARED_DEF", LR_SHARED | LR_DEFAULTSIZE},
    };
    static const struct { const char *name; int siid; } stock[] = {
        {"SIID_APPLICATION", 2},
        {"SIID_HELP", 23},
        {"SIID_SHIELD", 77},
        {"SIID_WARNING", 78},
        {"SIID_INFO", 79},
        {"SIID_ERROR", 80},
    };
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    HMODULE comctl, shell;
    LoadIconMetricFn pLoadIconMetric;
    LoadIconWithScaleDownFn pLoadIconWithScaleDown;
    SHGetStockIconInfoFn pSHGetStockIconInfo;
    SHDefExtractIconWFn pSHDefExtractIconW;
    int i, j;

    InitCommonControlsEx(&icc);
    comctl = GetModuleHandleW(L"comctl32.dll");
    shell = LoadLibraryW(L"shell32.dll");
    pLoadIconMetric = (LoadIconMetricFn)GetProcAddress(comctl, "LoadIconMetric");
    pLoadIconWithScaleDown = (LoadIconWithScaleDownFn)GetProcAddress(comctl, "LoadIconWithScaleDown");
    pSHGetStockIconInfo = (SHGetStockIconInfoFn)GetProcAddress(shell, "SHGetStockIconInfo");
    pSHDefExtractIconW = (SHDefExtractIconWFn)GetProcAddress(shell, "SHDefExtractIconW");

    printf("SM_CXICON=%d SM_CYICON=%d SM_CXSMICON=%d SM_CYSMICON=%d\n",
           GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON),
           GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));

    printf("--- LoadIconW(NULL, id) ---\n");
    for (i = 0; i < (int)(sizeof std_icons / sizeof std_icons[0]); i++) {
        HICON h1, h2;
        char tag[64];
        SetLastError(0xDEAD);
        h1 = LoadIconW(NULL, MAKEINTRESOURCEW(std_icons[i].id));
        h2 = h1 ? LoadIconW(NULL, MAKEINTRESOURCEW(std_icons[i].id)) : NULL;
        snprintf(tag, sizeof tag, "LoadIcon_%s", std_icons[i].name);
        inspect_icon(tag, h1, h2, 1);
    }

    printf("--- LoadImageW(NULL, IDI_QUESTION, IMAGE_ICON, cx, cy, flags) ---\n");
    for (j = 0; j < (int)(sizeof flag_cases / sizeof flag_cases[0]); j++) {
        for (i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
            HICON h1, h2;
            char tag[96];
            SetLastError(0xDEAD);
            h1 = (HICON)LoadImageW(NULL, MAKEINTRESOURCEW(32514), IMAGE_ICON,
                                   sizes[i][0], sizes[i][1], flag_cases[j].flags);
            h2 = h1 ? (HICON)LoadImageW(NULL, MAKEINTRESOURCEW(32514), IMAGE_ICON,
                                        sizes[i][0], sizes[i][1], flag_cases[j].flags) : NULL;
            snprintf(tag, sizeof tag, "LoadImage_Q_%dx%d_%s", sizes[i][0], sizes[i][1], flag_cases[j].name);
            inspect_icon(tag, h1, h2, 1);
            if (h2 && h2 != h1)
                DestroyIcon(h2);
        }
    }

    printf("--- LoadImageW(NULL, id, IMAGE_ICON, 40, 40, LR_SHARED) ---\n");
    for (i = 0; i < (int)(sizeof std_icons / sizeof std_icons[0]); i++) {
        HICON h1, h2;
        char tag[64];
        SetLastError(0xDEAD);
        h1 = (HICON)LoadImageW(NULL, MAKEINTRESOURCEW(std_icons[i].id), IMAGE_ICON, 40, 40, LR_SHARED);
        h2 = h1 ? (HICON)LoadImageW(NULL, MAKEINTRESOURCEW(std_icons[i].id), IMAGE_ICON, 40, 40, LR_SHARED) : NULL;
        snprintf(tag, sizeof tag, "LoadImage40_%s", std_icons[i].name);
        inspect_icon(tag, h1, h2, 1);
    }

    printf("--- CopyIcon / CopyImage of LoadIconW(NULL, IDI_QUESTION) ---\n");
    {
        HICON base = LoadIconW(NULL, IDI_QUESTION);
        HICON c1 = CopyIcon(base);
        HICON c2 = (HICON)CopyImage(base, IMAGE_ICON, 40, 40, 0);
        HICON c3 = (HICON)CopyImage(base, IMAGE_ICON, 0, 0, LR_COPYRETURNORG);
        inspect_icon("CopyIcon_Q", c1, base, 1);
        inspect_icon("CopyImage_Q_40x40", c2, base, 1);
        inspect_icon("CopyImage_Q_RETURNORG", c3, base, 0);
    }

    printf("--- LoadIconMetric / LoadIconWithScaleDown ---\n");
    for (i = 0; i < 2 && pLoadIconMetric; i++) {
        HICON h1 = NULL, h2 = NULL;
        HRESULT hr = pLoadIconMetric(NULL, IDI_QUESTION, i, &h1);
        char tag[64];
        if (SUCCEEDED(hr)) pLoadIconMetric(NULL, IDI_QUESTION, i, &h2);
        snprintf(tag, sizeof tag, "LoadIconMetric_Q_%d_hr%08lX", i, (unsigned long)hr);
        inspect_icon(tag, h1, h2, 1);
        if (h2 && h2 != h1) DestroyIcon(h2);
    }
    for (i = 0; i < (int)(sizeof sizes / sizeof sizes[0]) && pLoadIconWithScaleDown; i++) {
        HICON h1 = NULL, h2 = NULL;
        HRESULT hr = pLoadIconWithScaleDown(NULL, IDI_QUESTION, sizes[i][0], sizes[i][1], &h1);
        char tag[96];
        if (SUCCEEDED(hr)) pLoadIconWithScaleDown(NULL, IDI_QUESTION, sizes[i][0], sizes[i][1], &h2);
        snprintf(tag, sizeof tag, "ScaleDown_Q_%dx%d_hr%08lX", sizes[i][0], sizes[i][1], (unsigned long)hr);
        inspect_icon(tag, h1, h2, 1);
        if (h2 && h2 != h1) DestroyIcon(h2);
    }
    if (pLoadIconWithScaleDown) {
        HICON h1 = (HICON)(INT_PTR)0x1234;
        HRESULT hr = pLoadIconWithScaleDown(NULL, MAKEINTRESOURCEW(32519), 32, 32, &h1);
        printf("ScaleDown_32519: hr=%08lX out=%p\n", (unsigned long)hr, (void *)h1);
    }

    printf("--- SHGetStockIconInfo ---\n");
    for (i = 0; i < (int)(sizeof stock / sizeof stock[0]) && pSHGetStockIconInfo; i++) {
        static const UINT sflags[] = {0x100u, 0x101u, 0x104u};
        static const char *snames[] = {"LARGE", "SMALL", "SHELL"};
        for (j = 0; j < 3; j++) {
            OTW_SHSTOCKICONINFO sii;
            HRESULT hr;
            char tag[96];
            ZeroMemory(&sii, sizeof sii);
            sii.cbSize = sizeof sii;
            hr = pSHGetStockIconInfo(stock[i].siid, sflags[j], &sii);
            snprintf(tag, sizeof tag, "Stock_%s_%s_hr%08lX", stock[i].name, snames[j], (unsigned long)hr);
            inspect_icon(tag, SUCCEEDED(hr) ? sii.hIcon : NULL, LoadIconW(NULL, IDI_QUESTION), 1);
        }
    }
    if (pSHGetStockIconInfo && pSHDefExtractIconW) {
        OTW_SHSTOCKICONINFO sii;
        HICON lg = NULL, sm = NULL;
        HRESULT hr;
        ZeroMemory(&sii, sizeof sii);
        sii.cbSize = sizeof sii;
        if (SUCCEEDED(pSHGetStockIconInfo(23, 0, &sii))) {
            hr = pSHDefExtractIconW(sii.szPath, sii.iIcon, 0, &lg, &sm, MAKELONG(40, 20));
            printf("SHDefExtract_SIID_HELP_40_20: hr=%08lX iIcon=%d\n", (unsigned long)hr, sii.iIcon);
            inspect_icon("SHDefExtract_lg40", lg, NULL, 1);
            inspect_icon("SHDefExtract_sm20", sm, NULL, 1);
        }
        inspect_icon("LoadIcon_str_hash32514", LoadIconW(NULL, L"#32514"), LoadIconW(NULL, IDI_QUESTION), 0);
        inspect_icon("LoadImage_str_hash32514", (HICON)LoadImageW(NULL, L"#32514", IMAGE_ICON, 40, 40, LR_SHARED), NULL, 0);
    }

    printf("--- Two-pass GetDIBits & Non-alpha icons & Qt 5 pipelines ---\n");
    check_two_pass_dibits();
    {
        HICON pal4 = make_pal4_icon();
        HICON ddb24 = make_ddb24_icon();
        HICON q = LoadIconW(NULL, IDI_QUESTION);
        inspect_icon("nonalpha_pal4", pal4, NULL, 0);
        inspect_icon("nonalpha_ddb24", ddb24, NULL, 0);
        qt5_dibits_pipeline("IDI_QUESTION", q);
        qt5_dibits_pipeline("pal4", pal4);
        qt5_dibits_pipeline("ddb24", ddb24);
        qt5_drawiconex_pipeline("IDI_QUESTION", q);
        qt5_drawiconex_pipeline("pal4", pal4);
        qt5_drawiconex_pipeline("ddb24", ddb24);
        DestroyIcon(pal4);
        DestroyIcon(ddb24);
    }
    return 0;
}
