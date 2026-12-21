// What Windows draws of each glyph of a probe font under ClearType
// (#1113): GDI's TextOut in each lfQuality and DirectWrite's alpha
// textures and GDI-compatible boxes. The font and the list of its
// glyphs come from tthint1113.py.
//
// Build: cl /nologo /EHsc ct1113.cpp dwrite.lib gdi32.lib user32.lib
// Run:   ct1113.exe FONT.ttf "FACE NAME" LIST.txt > out.txt
//
// LIST.txt: tthint1113.py --list (`p NAME PPEM ...` lines; glyph N + 1
// is the Nth). Lines, per glyph:
//   g NAME PPEM
//   w Q A B C                     GetCharABCWidthsI in lfQuality Q
//   x Q FG BG L T R B : TOPS : ROW
//                                 ExtTextOut(ETO_GLYPH_INDEX) in
//                                 lfQuality Q, text FG on BG (RRGGBB):
//                                 the changed pixels' box from the
//                                 origin (y up from the baseline), then
//                                 for each column's red, green and blue
//                                 how many rows above the baseline its
//                                 topmost changed one is (- none), then
//                                 the row above the baseline (RRGGBB a
//                                 pixel). A name starting with `f`: all
//                                 rows, top first, `/` between.
//   b C|N L,T,R,B ADVANCE         GetGdiCompatibleGlyphMetrics
//                                 (GDI_CLASSIC, GDI_NATURAL), design
//                                 units
//   d MODE L T R B : TOPS : ROW   CreateGlyphRunAnalysis in rendering
//                                 mode MODE (1 aliased, 2 GDI classic,
//                                 3 GDI natural, 4 natural, 5 natural
//                                 symmetric) at the origin: the alpha
//                                 texture's bounds (y down), then per
//                                 subpixel column (three a pixel; one in
//                                 mode 1) the rows above the baseline of
//                                 its topmost set one, then the row
//                                 above the baseline (two hex digits a
//                                 subpixel)
#include <windows.h>
#include <dwrite.h>
#include <stdio.h>
#include <string.h>
#include <fstream>
#include <string>
#include <vector>

static const int W = 512, H = 200, X0 = 16, BASE = 120;
static HDC dc;
static DWORD* bits;

static DWORD rgb_of(COLORREF c) {
    return (GetRValue(c) << 16) | (GetGValue(c) << 8) | GetBValue(c);
}

static void gdi(UINT16 glyph, int quality, COLORREF fg, COLORREF bg, bool full) {
    DWORD back = rgb_of(bg);
    for (int i = 0; i < W * H; i++)
        bits[i] = back;
    SetTextColor(dc, fg);
    ExtTextOutW(dc, X0, BASE, ETO_GLYPH_INDEX, NULL, (LPCWSTR)&glyph, 1, NULL);
    GdiFlush();
    int l = W, t = H, r = -1, b = -1;
    for (int y = 0; y < H; y++)
        for (int x = 0; x < W; x++)
            if ((bits[y * W + x] & 0xFFFFFF) != back) {
                if (x < l) l = x;
                if (x > r) r = x;
                if (y < t) t = y;
                if (y > b) b = y;
            }
    printf("x %d %06lx %06lx", quality, (unsigned long)rgb_of(fg), (unsigned long)back);
    if (r < 0) {
        printf(" empty\n");
        return;
    }
    printf(" %d %d %d %d :", l - X0, BASE - t, r + 1 - X0, BASE - 1 - b);
    for (int x = l; x <= r; x++)
        for (int shift = 16; shift >= 0; shift -= 8) {
            int top = -1;
            for (int y = t; y <= b && top < 0; y++)
                if (((bits[y * W + x] >> shift) & 0xFF) != ((back >> shift) & 0xFF))
                    top = y;
            if (top < 0)
                printf(" -");
            else
                printf(" %d", BASE - top);
        }
    printf(" : ");
    for (int y = full ? t : BASE - 1; y <= (full ? b : BASE - 1); y++) {
        for (int x = l; x <= r; x++)
            printf("%06lx", (unsigned long)(bits[y * W + x] & 0xFFFFFF));
        if (full && y < b)
            printf("/");
    }
    printf("\n");
}

static void dwrite(IDWriteFactory* factory, IDWriteFontFace* face, UINT16 glyph, float em, int mode) {
    static const DWRITE_MEASURING_MODE MEASURING[] = {DWRITE_MEASURING_MODE_NATURAL, DWRITE_MEASURING_MODE_GDI_CLASSIC, DWRITE_MEASURING_MODE_GDI_CLASSIC,
                                                      DWRITE_MEASURING_MODE_GDI_NATURAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_MEASURING_MODE_NATURAL};
    FLOAT advance = 0;
    DWRITE_GLYPH_OFFSET offset = {0, 0};
    DWRITE_GLYPH_RUN run = {};
    run.fontFace = face;
    run.fontEmSize = em;
    run.glyphCount = 1;
    run.glyphIndices = &glyph;
    run.glyphAdvances = &advance;
    run.glyphOffsets = &offset;
    IDWriteGlyphRunAnalysis* analysis = nullptr;
    HRESULT hr = factory->CreateGlyphRunAnalysis(&run, 1.0f, nullptr, (DWRITE_RENDERING_MODE)mode, MEASURING[mode], 0.0f, 0.0f, &analysis);
    if (FAILED(hr)) {
        printf("d %d failed %08lx\n", mode, (unsigned long)hr);
        return;
    }
    DWRITE_TEXTURE_TYPE type = mode == 1 ? DWRITE_TEXTURE_ALIASED_1x1 : DWRITE_TEXTURE_CLEARTYPE_3x1;
    int per = mode == 1 ? 1 : 3;
    RECT r = {};
    hr = analysis->GetAlphaTextureBounds(type, &r);
    int w = r.right - r.left, h = r.bottom - r.top;
    if (FAILED(hr) || w <= 0 || h <= 0) {
        printf("d %d empty %08lx\n", mode, (unsigned long)hr);
        analysis->Release();
        return;
    }
    std::vector<BYTE> alpha((size_t)w * h * per);
    hr = analysis->CreateAlphaTexture(type, &r, alpha.data(), (UINT32)alpha.size());
    analysis->Release();
    if (FAILED(hr)) {
        printf("d %d texture %08lx\n", mode, (unsigned long)hr);
        return;
    }
    printf("d %d %ld %ld %ld %ld :", mode, r.left, r.top, r.right, r.bottom);
    for (int x = 0; x < w * per; x++) {
        int top = h;
        for (int y = 0; y < h && top == h; y++)
            if (alpha[(size_t)y * w * per + x])
                top = y;
        if (top == h)
            printf(" -");
        else
            printf(" %ld", -(r.top + top));
    }
    printf(" : ");
    if (r.top <= -1 && r.bottom > -1)
        for (int x = 0; x < w * per; x++)
            printf("%02x", alpha[(size_t)(-1 - r.top) * w * per + x]);
    printf("\n");
}

int wmain(int argc, wchar_t** argv) {
    if (argc < 4) {
        printf("usage: ct1113 FONT.ttf FACE LIST.txt\n");
        return 2;
    }
    printf("added %d\n", AddFontResourceExW(argv[1], FR_PRIVATE, 0));
    BOOL on = FALSE;
    UINT type = 0, contrast = 0, orientation = 0;
    SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &on, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGCONTRAST, 0, &contrast, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGORIENTATION, 0, &orientation, 0);
    printf("smoothing %d %u %u %u\n", on, type, contrast, orientation);

    BITMAPINFO bi = {};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    dc = CreateCompatibleDC(0);
    SelectObject(dc, CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void**)&bits, 0, 0));
    SetBkMode(dc, TRANSPARENT);
    SetTextAlign(dc, TA_BASELINE | TA_LEFT);

    IDWriteFactory* factory = nullptr;
    IDWriteFontFile* file = nullptr;
    IDWriteFontFace* face = nullptr;
    if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED, __uuidof(IDWriteFactory), (IUnknown**)&factory)) ||
        FAILED(factory->CreateFontFileReference(argv[1], nullptr, &file)) ||
        FAILED(factory->CreateFontFace(DWRITE_FONT_FACE_TYPE_TRUETYPE, 1, &file, 0, DWRITE_FONT_SIMULATIONS_NONE, &face))) {
        printf("no DirectWrite face\n");
        face = nullptr;
    }

    std::ifstream list(argv[3]);
    std::string line;
    UINT16 glyph = 0;
    HFONT fonts[4][129] = {};
    while (std::getline(list, line)) {
        char name[64] = "";
        int ppem = 0;
        if (sscanf_s(line.c_str(), "p %63s %d", name, (unsigned)sizeof name, &ppem) != 2 || ppem < 1 || ppem > 128)
            continue;
        glyph++;
        printf("g %s %d\n", name, ppem);
        bool full = name[0] == 'f';
        for (int quality = 3; quality <= 6; quality++) {
            HFONT& font = fonts[quality - 3][ppem];
            if (!font) {
                font = CreateFontW(-ppem, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_TT_PRECIS, 0, quality, 0, argv[2]);
                SelectObject(dc, font);
                wchar_t got[64] = L"";
                GetTextFaceW(dc, 64, got);
                TEXTMETRICW tm = {};
                GetTextMetricsW(dc, &tm);
                printf("face %d %d %ls %ld %ld\n", quality, ppem, got, tm.tmAscent, tm.tmDescent);
            }
            SelectObject(dc, font);
            ABC abc = {};
            GetCharABCWidthsI(dc, glyph, 1, NULL, &abc);
            printf("w %d %d %u %d\n", quality, abc.abcA, abc.abcB, abc.abcC);
            gdi(glyph, quality, RGB(0, 0, 0), RGB(255, 255, 255), full);
            if (full && quality >= 4) {
                gdi(glyph, quality, RGB(255, 255, 255), RGB(0, 0, 0), full);
                gdi(glyph, quality, RGB(128, 128, 128), RGB(255, 255, 255), full);
                gdi(glyph, quality, RGB(0, 0, 0), RGB(128, 128, 128), full);
                gdi(glyph, quality, RGB(255, 0, 0), RGB(0, 0, 255), full);
            }
        }
        if (!face)
            continue;
        for (int natural = 0; natural <= 1; natural++) {
            DWRITE_GLYPH_METRICS m = {};
            HRESULT hr = face->GetGdiCompatibleGlyphMetrics((FLOAT)ppem, 1.0f, nullptr, natural, &glyph, 1, &m, FALSE);
            if (FAILED(hr))
                printf("b %c failed %08lx\n", natural ? 'N' : 'C', (unsigned long)hr);
            else
                printf("b %c %d,%d,%d,%d %u\n", natural ? 'N' : 'C', m.leftSideBearing, m.topSideBearing, m.rightSideBearing, m.bottomSideBearing, m.advanceWidth);
        }
        for (int mode = 1; mode <= 5; mode++)
            dwrite(factory, face, glyph, (float)ppem, mode);
    }
    return 0;
}
