/* il2564.c (#2564): COMCTL32's indexed image lists (4-bit and 8-bit) and
 * ordinal 390 (ImageList_SetColorTable), and which creation flags version 5
 * and version 6 accept in ImageList_Create (and IImageList2::Initialize).
 *
 * Built plain (version 5) and with ctl2222v6.rc (version 6), x86 and x64.
 */
#define _CRT_SECURE_NO_WARNINGS
#define COBJMACROS
#include <windows.h>
#include <commctrl.h>
#include <commoncontrols.h>
#include <ole2.h>
#include <stdio.h>
#include <string.h>

static const GUID IID_IImageList2_ = {0x192B9D83, 0x50FC, 0x457B, {0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1}};
static const GUID CLSID_ImageList_ = {0x7C476BA2, 0x02B1, 0x48F4, {0x80, 0x48, 0xB2, 0x46, 0x19, 0xDD, 0xC0, 0x58}};

typedef int (WINAPI *SetTableFn)(HIMAGELIST, int, int, const RGBQUAD *);
typedef DWORD (WINAPI *GetFlagsFn)(HIMAGELIST);
typedef HRESULT (WINAPI *CoCreateFn)(REFCLSID, const IUnknown *, REFIID, void **);
typedef HRESULT (WINAPI *WriteExFn)(HIMAGELIST, DWORD, IStream *);
typedef HRESULT (WINAPI *ReadExFn)(DWORD, IStream *, REFIID, void **);

static HMODULE cc;
static SetTableFn set_table;
static GetFlagsFn get_flags;
static CoCreateFn cocreate;
static WriteExFn write_ex;
static ReadExFn read_ex;
static HDC canvas_dc;
static DWORD *canvas;

static HBITMAP section32(int w, int h, DWORD **bits)
{
    BITMAPINFO info;
    ZeroMemory(&info, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = w;
    info.bmiHeader.biHeight = -h;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    return CreateDIBSection(NULL, &info, DIB_RGB_COLORS, (void **)bits, NULL, 0);
}

static HBITMAP solid_rgb(int w, int h, DWORD rrggbb)
{
    DWORD *bits;
    HBITMAP b = section32(w, h, &bits);
    int i;
    for (i = 0; i < w * h; i++)
        bits[i] = 0xFF000000u | (rrggbb & 0xFFFFFFu);
    GdiFlush();
    return b;
}

static HBITMAP row_rgb(int n, const DWORD *rrggbb, int with_alpha)
{
    DWORD *bits;
    HBITMAP b = section32(n, 1, &bits);
    int i;
    for (i = 0; i < n; i++)
        bits[i] = with_alpha ? rrggbb[i] : (rrggbb[i] & 0xFFFFFFu);
    GdiFlush();
    return b;
}

static void show_draw(const char *tag, HIMAGELIST l, int idx, int w, UINT style)
{
    int i, ok;
    for (i = 0; i < 64; i++)
        canvas[i] = 0x00abcdef;
    GdiFlush();
    ok = ImageList_DrawEx(l, idx, canvas_dc, 0, 0, w, 1, CLR_NONE, CLR_NONE, style);
    GdiFlush();
    printf("%s draw(%d,0x%x)=%d:", tag, idx, style, ok);
    for (i = 0; i < w; i++)
        printf(" %06lx", (unsigned long)(canvas[i] & 0xFFFFFFu));
    printf("\n");
}

static void show_stream_table(const char *tag, HIMAGELIST l)
{
    IStream *stm = NULL;
    HGLOBAL hg = NULL;
    BYTE *bytes;
    SIZE_T size;
    DWORD off, n, i;
    if (CreateStreamOnHGlobal(NULL, TRUE, &stm) != S_OK)
        return;
    if (!ImageList_Write(l, stm)) {
        printf("%s stream_table: write failed\n", tag);
        IStream_Release(stm);
        return;
    }
    GetHGlobalFromStream(stm, &hg);
    size = GlobalSize(hg);
    bytes = (BYTE *)GlobalLock(hg);
    if (size >= 28 + 54) {
        WORD bpp = *(WORD *)(bytes + 28 + 14 + 14);
        off = *(DWORD *)(bytes + 28 + 10);
        n = (off >= 54 && 28 + off <= size) ? (off - 54) / 4 : 0;
        printf("%s stream_bpp=%u entries=%lu\n", tag, bpp, (unsigned long)n);
        for (i = 0; i < n; i++) {
            BYTE *q = bytes + 28 + 54 + i * 4;
            if (i % 8 == 0)
                printf("  %3lu:", (unsigned long)i);
            printf(" %02x%02x%02x", q[2], q[1], q[0]);
            if (i % 8 == 7 || i + 1 == n)
                printf("\n");
        }
    }
    GlobalUnlock(hg);
    IStream_Release(stm);
}

static void test_flags(void)
{
    UINT d, m, b, i;
    static const UINT combos[] = {
        0x2000, 0x2001, 0x2020, 0x2021,
        0x8000, 0x8001, 0x8020, 0x8021, 0xA021,
        0x10000, 0x10021, 0x20000, 0x20021, 0x30021,
        0x40000, 0x40001, 0x40021, 0x70021, 0x78021, 0x7A021,
        0x4021, 0x1000, 0x800, 0x400, 0x200, 0x100,
        0x80000, 0x80021, 0x100000, 0x80000000u
    };
    printf("== flags low byte ==\n");
    for (d = 0; d <= 255; d++) {
        for (m = 0; m <= 1; m++) {
            UINT f = d | m;
            if ((d & 1) != 0)
                continue;
            {
                HIMAGELIST l = ImageList_Create(4, 1, f, 1, 1);
                if (l) {
                    IMAGEINFO ii;
                    BITMAP bm;
                    HBITMAP px = solid_rgb(4, 1, 0x123456);
                    ImageList_Add(l, px, NULL);
                    DeleteObject(px);
                    ZeroMemory(&ii, sizeof ii);
                    ZeroMemory(&bm, sizeof bm);
                    if (ImageList_GetImageInfo(l, 0, &ii) && ii.hbmImage)
                        GetObject(ii.hbmImage, sizeof bm, &bm);
                    printf("low 0x%02x: flags=0x%lx bpp=%d\n", f, get_flags ? get_flags(l) : 0xDEAD, (int)bm.bmBitsPixel);
                    ImageList_Destroy(l);
                }
            }
        }
    }
    printf("== flags upper bits ==\n");
    for (b = 1; b < 32; b++) {
        UINT bit = 1u << b;
        UINT forms[3];
        int k;
        forms[0] = bit;
        forms[1] = bit | 1u;
        forms[2] = bit | 0x21u;
        for (k = 0; k < 3; k++) {
            HIMAGELIST l = ImageList_Create(4, 1, forms[k], 1, 1);
            printf("bit %2u (0x%08x): %s", b, forms[k], l ? "ok" : "NULL");
            if (l && get_flags)
                printf(" flags=0x%lx", get_flags(l));
            printf("\n");
            if (l)
                ImageList_Destroy(l);
        }
    }
    printf("== flags combos ==\n");
    for (i = 0; i < sizeof combos / sizeof combos[0]; i++) {
        HIMAGELIST l = ImageList_Create(4, 1, combos[i], 1, 1);
        printf("combo 0x%08x: %s", combos[i], l ? "ok" : "NULL");
        if (l && get_flags)
            printf(" flags=0x%lx", get_flags(l));
        printf("\n");
        if (l)
            ImageList_Destroy(l);
    }
    printf("== dimensions ==\n");
    {
        static const int dims[][2] = {{0, 16}, {16, 0}, {0, 0}, {-1, 16}, {16, -1}, {-4, -4}};
        for (i = 0; i < 6; i++) {
            HIMAGELIST l = ImageList_Create(dims[i][0], dims[i][1], 0x21, 1, 1);
            printf("dim %d,%d: %s\n", dims[i][0], dims[i][1], l ? "ok" : "NULL");
            if (l)
                ImageList_Destroy(l);
        }
    }
    if (cocreate) {
        static const UINT init_flags[] = {0, 0x21, 0x8021, 0x40001, 0x80021, 0x4021, 0x02, 0x06, 0xFF};
        printf("== IImageList2::Initialize ==\n");
        for (i = 0; i < sizeof init_flags / sizeof init_flags[0]; i++) {
            IImageList2 *il2 = NULL;
            HRESULT hr = cocreate(&CLSID_ImageList_, NULL, &IID_IImageList2_, (void **)&il2);
            if (SUCCEEDED(hr) && il2) {
                HRESULT r = il2->lpVtbl->Initialize(il2, 4, 1, init_flags[i], 1, 1);
                printf("init 0x%08x: hr=0x%08lx flags=0x%lx\n", init_flags[i], (unsigned long)r, get_flags ? get_flags((HIMAGELIST)il2) : 0);
                il2->lpVtbl->Release(il2);
            }
        }
    }
}

static void ramp_index_table(HIMAGELIST l, int n, BYTE blue)
{
    RGBQUAD q[256];
    int k;
    for (k = 0; k < 256; k++) {
        q[k].rgbRed = (BYTE)k;
        q[k].rgbGreen = (BYTE)(255 - k);
        q[k].rgbBlue = blue;
        q[k].rgbReserved = 0x77;
    }
    printf("  set_table(%d, blue=0x%02x) -> %d\n", n, blue, set_table(l, 0, n, q));
}

static void test_palettes_and_ops(void)
{
    static const UINT depths[] = {0, 4, 8, 16, 24, 32, 0xFE};
    int i;
    printf("== default tables ==\n");
    for (i = 0; i < 7; i++) {
        HIMAGELIST l = ImageList_Create(4, 1, depths[i], 1, 1);
        HBITMAP b = solid_rgb(4, 1, 0xC8000A);
        char tag[32];
        ImageList_Add(l, b, NULL);
        DeleteObject(b);
        sprintf(tag, "depth_0x%02x", depths[i]);
        show_stream_table(tag, l);
        {
            RGBQUAD q[4] = {{1, 2, 3, 4}, {5, 6, 7, 8}, {9, 10, 11, 12}, {13, 14, 15, 16}};
            printf("  390(0,4) on 0x%02x -> %d\n", depths[i], set_table(l, 0, 4, q));
        }
        ImageList_Destroy(l);
    }

    printf("== 390 bounds ==\n");
    {
        HIMAGELIST l8 = ImageList_Create(4, 1, ILC_COLOR8, 1, 1);
        HIMAGELIST l4 = ImageList_Create(4, 1, ILC_COLOR4, 1, 1);
        RGBQUAD q[8];
        ZeroMemory(q, sizeof q);
        printf("8bit(256,4)=%d (300,4)=%d (-1,4)=%d (0,-1)=%d (254,4)=%d (0,0,NULL)=%d\n",
               set_table(l8, 256, 4, q), set_table(l8, 300, 4, q),
               set_table(l8, -1, 4, q), set_table(l8, 0, -1, q),
               set_table(l8, 254, 4, q), set_table(l8, 0, 0, NULL));
        __try {
            int r = set_table(l8, 0, 4, NULL);
            printf("8bit(0,4,NULL)=%d\n", r);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("8bit(0,4,NULL)=fault\n");
        }
        printf("4bit(16,4)=%d (14,4)=%d\n", set_table(l4, 16, 4, q), set_table(l4, 14, 4, q));
        ImageList_Destroy(l8);
        ImageList_Destroy(l4);
    }

    printf("== tie breaking ==\n");
    {
        HIMAGELIST l4 = ImageList_Create(4, 1, ILC_COLOR4, 1, 1);
        RGBQUAD q[16];
        DWORD cols[4] = {0x0F0000, 0x0A0000, 0x140000, 0x0E0000};
        HBITMAP b;
        int k;
        for (k = 0; k < 16; k++) {
            q[k].rgbRed = 255; q[k].rgbGreen = 255; q[k].rgbBlue = 255; q[k].rgbReserved = 0;
        }
        /* Entry 2 = (10,0,0), Entry 5 = (20,0,0), Entry 9 = (20,0,0), Entry 12 = (10,0,0) */
        q[2].rgbRed = 10; q[2].rgbGreen = 0; q[2].rgbBlue = 0;
        q[5].rgbRed = 20; q[5].rgbGreen = 0; q[5].rgbBlue = 0;
        q[9].rgbRed = 20; q[9].rgbGreen = 0; q[9].rgbBlue = 0;
        q[12].rgbRed = 10; q[12].rgbGreen = 0; q[12].rgbBlue = 0;
        set_table(l4, 0, 16, q);
        b = row_rgb(4, cols, 0);
        ImageList_Add(l4, b, NULL);
        DeleteObject(b);
        show_draw("tie_before", l4, 0, 4, ILD_NORMAL);
        ramp_index_table(l4, 16, 0x44);
        show_draw("tie_after", l4, 0, 4, ILD_NORMAL);
        ImageList_Destroy(l4);
    }

    printf("== source 8bit dib with own palette ==\n");
    {
        HIMAGELIST l8 = ImageList_Create(2, 1, ILC_COLOR8, 1, 1);
        BYTE buf[sizeof(BITMAPINFOHEADER) + 256 * 4];
        BITMAPINFO *bmi = (BITMAPINFO *)buf;
        BYTE *bits = NULL;
        HBITMAP dib;
        ZeroMemory(buf, sizeof buf);
        bmi->bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi->bmiHeader.biWidth = 2;
        bmi->bmiHeader.biHeight = -1;
        bmi->bmiHeader.biPlanes = 1;
        bmi->bmiHeader.biBitCount = 8;
        bmi->bmiColors[7].rgbRed = 200; bmi->bmiColors[7].rgbGreen = 0; bmi->bmiColors[7].rgbBlue = 10;
        bmi->bmiColors[9].rgbRed = 0; bmi->bmiColors[9].rgbGreen = 200; bmi->bmiColors[9].rgbBlue = 0;
        dib = CreateDIBSection(NULL, bmi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
        bits[0] = 7; bits[1] = 9;
        GdiFlush();
        ImageList_Add(l8, dib, NULL);
        DeleteObject(dib);
        show_draw("dib8_before", l8, 0, 2, ILD_NORMAL);
        ramp_index_table(l8, 256, 0x63);
        show_draw("dib8_after", l8, 0, 2, ILD_NORMAL);
        ImageList_Destroy(l8);
    }

    printf("== Add, AddMasked, mask, Replace, ReplaceIcon, SetImageCount ==\n");
    {
        HIMAGELIST l8 = ImageList_Create(4, 1, ILC_COLOR8 | ILC_MASK, 1, 1);
        /* Pixel 0: exact key 0xFF00FF; Pixel 1: near-key 0xFE00FE (maps to same palette entry FF00FF!);
         * Pixel 2: 0xC8000A (maps to CC0000, index 32); Pixel 3: 0x000000 (index 0). */
        DWORD cols[4] = {0xFF00FF, 0xFE00FE, 0xC8000A, 0x000000};
        DWORD rep_cols[4] = {0xC8280A, 0x00FF00, 0x0000FF, 0xFFFFFF};
        DWORD icon_cols[4] = {0xFF000000u, 0x80402010u, 0xFFCC0000u, 0x00FF00FFu};
        BYTE mask_bits[4] = {0x80, 0, 0, 0}; /* pixel 0 masked */
        HBITMAP b = row_rgb(4, cols, 0);
        HBITMAP m = CreateBitmap(4, 1, 1, 1, mask_bits);
        /* Image 0: AddMasked with key RGB(255, 0, 255) = COLORREF 0x00FF00FF */
        ImageList_AddMasked(l8, b, RGB(255, 0, 255));
        /* Image 1: Add with explicit mask */
        ImageList_Add(l8, b, m);
        /* Image 2: will be replaced before 390 */
        ImageList_Add(l8, b, m);
        {
            HBITMAP rb = row_rgb(4, rep_cols, 0);
            ImageList_Replace(l8, 2, rb, m);
            DeleteObject(rb);
        }
        /* Image 3: ReplaceIcon with alpha icon before 390 */
        {
            ICONINFO ii;
            HICON ic;
            BYTE zero_mask[4] = {0x10, 0, 0, 0}; /* pixel 3 masked */
            ZeroMemory(&ii, sizeof ii);
            ii.fIcon = TRUE;
            ii.hbmColor = row_rgb(4, icon_cols, 1);
            ii.hbmMask = CreateBitmap(4, 1, 1, 1, zero_mask);
            ic = CreateIconIndirect(&ii);
            ImageList_ReplaceIcon(l8, -1, ic);
            DestroyIcon(ic);
            DeleteObject(ii.hbmColor);
            DeleteObject(ii.hbmMask);
        }
        DeleteObject(b);
        DeleteObject(m);

        show_draw("addmasked_before", l8, 0, 4, ILD_NORMAL);
        show_draw("addmasked_img_before", l8, 0, 4, ILD_IMAGE);
        show_draw("add_before", l8, 1, 4, ILD_NORMAL);
        show_draw("replace_before", l8, 2, 4, ILD_NORMAL);
        show_draw("icon_before", l8, 3, 4, ILD_NORMAL);

        /* Also get an icon BEFORE 390, and see if it changes or stays! */
        {
            HICON ic_before = ImageList_GetIcon(l8, 0, ILD_NORMAL);
            HICON ic_after;
            /* Set table: entry k -> RGB(k, 255-k, 0x55)! Notice entry 0 becomes RGB(0, 255, 0x55) = 0x00FF55! */
            ramp_index_table(l8, 256, 0x55);
            ic_after = ImageList_GetIcon(l8, 0, ILD_NORMAL);

            show_draw("addmasked_after", l8, 0, 4, ILD_NORMAL);
            show_draw("addmasked_img_after", l8, 0, 4, ILD_IMAGE);
            show_draw("addmasked_mask_after", l8, 0, 4, ILD_MASK);
            show_draw("add_after", l8, 1, 4, ILD_NORMAL);
            show_draw("add_img_after", l8, 1, 4, ILD_IMAGE);
            show_draw("replace_after", l8, 2, 4, ILD_NORMAL);
            show_draw("icon_after", l8, 3, 4, ILD_NORMAL);

            /* Draw ic_before and ic_after */
            {
                int k;
                for (k = 0; k < 64; k++) canvas[k] = 0x00abcdef;
                DrawIconEx(canvas_dc, 0, 0, ic_before, 4, 1, 0, NULL, DI_NORMAL);
                GdiFlush();
                printf("geticon_before_drawn: %06lx %06lx %06lx %06lx\n",
                       canvas[0] & 0xFFFFFFu, canvas[1] & 0xFFFFFFu, canvas[2] & 0xFFFFFFu, canvas[3] & 0xFFFFFFu);
                for (k = 0; k < 64; k++) canvas[k] = 0x00abcdef;
                DrawIconEx(canvas_dc, 0, 0, ic_after, 4, 1, 0, NULL, DI_NORMAL);
                GdiFlush();
                printf("geticon_after_drawn: %06lx %06lx %06lx %06lx\n",
                       canvas[0] & 0xFFFFFFu, canvas[1] & 0xFFFFFFu, canvas[2] & 0xFFFFFFu, canvas[3] & 0xFFFFFFu);
            }
            DestroyIcon(ic_before);
            DestroyIcon(ic_after);
        }

        /* Duplicate, Copy, Merge, Write/Read, SetIconSize */
        {
            HIMAGELIST dup = ImageList_Duplicate(l8);
            printf("== Duplicate, Copy, Merge ==\n");
            show_draw("dup_initial", dup, 0, 4, ILD_NORMAL);
            ramp_index_table(dup, 256, 0x22);
            show_draw("dup_recoloured", dup, 0, 4, ILD_NORMAL);
            show_draw("orig_untouched", l8, 0, 4, ILD_NORMAL);
            ImageList_Copy(dup, 0, dup, 2, ILCF_SWAP);
            ramp_index_table(dup, 256, 0x33);
            show_draw("dup_swapped_0", dup, 0, 4, ILD_NORMAL);
            show_draw("dup_swapped_2", dup, 2, 4, ILD_NORMAL);
            {
                HIMAGELIST mrg = ImageList_Merge(l8, 0, l8, 1, 0, 0);
                printf("merge flags=0x%lx\n", get_flags ? get_flags(mrg) : 0);
                show_draw("merge_before", mrg, 0, 4, ILD_NORMAL);
                ramp_index_table(mrg, 256, 0x77);
                show_draw("merge_after", mrg, 0, 4, ILD_NORMAL);
                ImageList_Destroy(mrg);
            }
            ImageList_Destroy(dup);
        }

        printf("== Stream Write/Read ==\n");
        {
            IStream *stm = NULL;
            LARGE_INTEGER zero = {0};
            HIMAGELIST rd;
            CreateStreamOnHGlobal(NULL, TRUE, &stm);
            printf("ImageList_Write=%d\n", ImageList_Write(l8, stm));
            IStream_Seek(stm, zero, STREAM_SEEK_SET, NULL);
            rd = ImageList_Read(stm);
            show_draw("read_downlevel_initial", rd, 0, 4, ILD_NORMAL);
            show_draw("read_downlevel_img2", rd, 2, 4, ILD_NORMAL);
            ramp_index_table(rd, 256, 0x88);
            show_draw("read_downlevel_recoloured", rd, 0, 4, ILD_NORMAL);
            show_draw("read_downlevel_img2_recol", rd, 2, 4, ILD_NORMAL);
            ImageList_Destroy(rd);
            IStream_Release(stm);

            if (write_ex && read_ex) {
                IStream *stm6 = NULL;
                HIMAGELIST rd6 = NULL;
                CreateStreamOnHGlobal(NULL, TRUE, &stm6);
                printf("ImageList_WriteEx(ILP_NORMAL)=0x%08lx\n", (unsigned long)write_ex(l8, 0, stm6));
                IStream_Seek(stm6, zero, STREAM_SEEK_SET, NULL);
                printf("ImageList_ReadEx(ILP_NORMAL)=0x%08lx\n", (unsigned long)read_ex(0, stm6, &IID_IImageList2_, (void **)&rd6));
                if (rd6) {
                    show_draw("read_v6_initial", rd6, 0, 4, ILD_NORMAL);
                    ramp_index_table(rd6, 256, 0x99);
                    show_draw("read_v6_recoloured", rd6, 0, 4, ILD_NORMAL);
                    ImageList_Destroy(rd6);
                }
                IStream_Release(stm6);
            }
        }

        printf("== SetIconSize and SetImageCount ==\n");
        {
            HBITMAP one;
            DWORD c1[4] = {0x649663, 0x649663, 0x649663, 0x649663};
            printf("SetIconSize=%d\n", ImageList_SetIconSize(l8, 2, 1));
            one = row_rgb(2, c1, 0);
            ImageList_Add(l8, one, NULL);
            DeleteObject(one);
            show_stream_table("after_seticonsize", l8);
            show_draw("after_seticonsize_added", l8, 0, 2, ILD_NORMAL);
        }
        ImageList_Destroy(l8);

        /* Unmasked 8-bit SetImageCount */
        {
            HIMAGELIST lu = ImageList_Create(2, 1, ILC_COLOR8, 1, 1);
            ImageList_SetImageCount(lu, 1);
            show_draw("setimagecount_before", lu, 0, 2, ILD_NORMAL);
            ramp_index_table(lu, 256, 0x42);
            show_draw("setimagecount_after", lu, 0, 2, ILD_NORMAL);
            ImageList_Destroy(lu);
        }
    }
}

int main(void)
{
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_WIN95_CLASSES};
    HBITMAP cbmp, old;
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    OleInitialize(NULL);
    InitCommonControlsEx(&icc);
    cc = LoadLibraryA("comctl32.dll");
    set_table = (SetTableFn)GetProcAddress(cc, MAKEINTRESOURCEA(390));
    get_flags = (GetFlagsFn)GetProcAddress(cc, "ImageList_GetFlags");
    cocreate = (CoCreateFn)GetProcAddress(cc, "ImageList_CoCreateInstance");
    write_ex = (WriteExFn)GetProcAddress(cc, "ImageList_WriteEx");
    read_ex = (ReadExFn)GetProcAddress(cc, "ImageList_ReadEx");

    canvas_dc = CreateCompatibleDC(NULL);
    cbmp = section32(64, 1, &canvas);
    old = (HBITMAP)SelectObject(canvas_dc, cbmp);

    test_flags();
    test_palettes_and_ops();

    SelectObject(canvas_dc, old);
    DeleteObject(cbmp);
    DeleteDC(canvas_dc);
    printf("done\n");
    return 0;
}
