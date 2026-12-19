// The advances DirectWrite's GDI-compatible modes give the fonts OTW
// ships (#905): IDWriteFontFace::GetGdiCompatibleGlyphMetrics of the
// ASCII glyphs at whole and fractional sizes, GDI_CLASSIC (useGdiNatural
// FALSE) and GDI_NATURAL (TRUE), and the font's GDI-compatible metrics.
//
// Build: cl /nologo /EHsc dwgdi.cpp dwrite.lib
// Run:   dwgdi.exe REPO\fonts > dwgdi.txt
//
// Lines:
//   font FILE upem N
//   size EM PIXELS-PER-DIP              (the em in DIPs)
//   m ASCENT DESCENT LINEGAP CAP X      (GetGdiCompatibleMetrics, design
//                                        units)
//   c N N N ...                         (GDI_CLASSIC advances of
//                                        U+0020..U+007E in pixels: design
//                                        units * em * pixels per DIP /
//                                        upem; a value that is not whole
//                                        as dN, in design units)
//   n N N N ...                         (GDI_NATURAL, the same)
//   n = c
//   box C|N LEFT,TOP,RIGHT,BOTTOM ...   (the side bearings, in design
//                                        units; -16 only, every size when
//                                        run as `dwgdi.exe FONTS boxes`,
//                                        #967)
#include <windows.h>
#include <dwrite.h>
#include <stdio.h>
#include <string>
#include <vector>

#define FIRST 0x20
#define LAST 0x7E
#define COUNT (LAST - FIRST + 1)

static bool every_box = false;

static const wchar_t* FILES[] = {
    L"DejaVuSans.ttf", L"DejaVuSans-Bold.ttf", L"DejaVuSans-Oblique.ttf", L"DejaVuSerif.ttf", L"DejaVuSansMono.ttf",
    L"LiberationSans-Regular.ttf", L"LiberationSans-Bold.ttf", L"LiberationSans-Italic.ttf", L"LiberationSerif-Regular.ttf",
    L"LiberationMono-Regular.ttf", L"Carlito-Regular.ttf", L"Carlito-Bold.ttf", L"Carlito-Italic.ttf", L"Caladea-Regular.ttf",
    L"Gelasio-Regular.ttf", L"selawk.ttf", L"Inconsolata-SemiExpanded.ttf",
};

struct Size { float em; float ppd; };
static const Size SIZES[] = {
    {8, 1}, {9, 1}, {10, 1}, {11, 1}, {12, 1}, {13, 1}, {14, 1}, {15, 1}, {16, 1}, {17, 1}, {18, 1}, {19, 1}, {20, 1}, {21, 1}, {22, 1},
    {23, 1}, {24, 1}, {25, 1}, {26, 1}, {28, 1}, {32, 1}, {36, 1}, {48, 1},
    // Sizes that are not whole pixels, and other pixels per DIP.
    {10.5f, 1}, {12.4f, 1}, {12.5f, 1}, {12.6f, 1}, {13, 1.25f}, {12, 1.5f}, {11, 1.25f}, {9, 2},
};

static void line(const char* tag, IDWriteFontFace* face, const UINT16* glyphs, float em, float ppd, BOOL natural, UINT16 upem, std::vector<INT32>* out) {
    DWRITE_GLYPH_METRICS metrics[COUNT] = {};
    HRESULT hr = face->GetGdiCompatibleGlyphMetrics(em, ppd, nullptr, natural, glyphs, COUNT, metrics, FALSE);
    if (FAILED(hr)) {
        printf("%s failed %08lx\n", tag, (unsigned long)hr);
        return;
    }
    std::vector<INT32> now;
    for (int i = 0; i < COUNT; i++)
        now.push_back(metrics[i].advanceWidth);
    if (out && !natural)
        *out = now;
    if (natural && out && *out == now) {
        printf("n = c\n");
    } else {
        printf("%s", tag);
        for (int i = 0; i < COUNT; i++) {
            double pixels = (double)metrics[i].advanceWidth * em * ppd / upem;
            double whole = (double)(long long)(pixels + 0.5);
            if (pixels - whole < 0.002 && whole - pixels < 0.002)
                printf(" %d", (int)whole);
            else
                printf(" d%u", metrics[i].advanceWidth);
        }
        printf("\n");
    }
    if (every_box || (em == 16 && ppd == 1)) {
        printf("box %s", natural ? "N" : "C");
        for (int i = 0; i < COUNT; i++)
            printf(" %d,%d,%d,%d", metrics[i].leftSideBearing, metrics[i].topSideBearing, metrics[i].rightSideBearing, metrics[i].bottomSideBearing);
        printf("\n");
    }
}

int wmain(int argc, wchar_t** argv) {
    if (argc < 2) {
        printf("usage: dwgdi FONTS\n");
        return 2;
    }
    every_box = argc > 2 && wcscmp(argv[2], L"boxes") == 0;
    IDWriteFactory* factory = nullptr;
    if (FAILED(DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED, __uuidof(IDWriteFactory), (IUnknown**)&factory))) {
        printf("no factory\n");
        return 1;
    }
    for (const wchar_t* name : FILES) {
        std::wstring path = std::wstring(argv[1]) + L"\\" + name;
        IDWriteFontFile* file = nullptr;
        IDWriteFontFace* face = nullptr;
        if (FAILED(factory->CreateFontFileReference(path.c_str(), nullptr, &file)) ||
            FAILED(factory->CreateFontFace(DWRITE_FONT_FACE_TYPE_TRUETYPE, 1, &file, 0, DWRITE_FONT_SIMULATIONS_NONE, &face))) {
            printf("font %ls failed\n", name);
            continue;
        }
        DWRITE_FONT_METRICS design = {};
        face->GetMetrics(&design);
        printf("font %ls upem %u\n", name, design.designUnitsPerEm);
        UINT32 codes[COUNT];
        UINT16 glyphs[COUNT] = {};
        for (int i = 0; i < COUNT; i++)
            codes[i] = FIRST + i;
        face->GetGlyphIndices(codes, COUNT, glyphs);
        for (const Size& size : SIZES) {
            printf("size %g %g\n", size.em, size.ppd);
            DWRITE_FONT_METRICS m = {};
            if (SUCCEEDED(face->GetGdiCompatibleMetrics(size.em, size.ppd, nullptr, &m)))
                printf("m %u %u %d %u %u\n", m.ascent, m.descent, m.lineGap, m.capHeight, m.xHeight);
            std::vector<INT32> classic;
            line("c", face, glyphs, size.em, size.ppd, FALSE, design.designUnitsPerEm, &classic);
            line("n", face, glyphs, size.em, size.ppd, TRUE, design.designUnitsPerEm, &classic);
        }
        face->Release();
        file->Release();
    }
    return 0;
}
