/* Which smoothing GDI's text has in each lfQuality, above all
 * DRAFT_QUALITY (1) and PROOF_QUALITY (2), which wxWidgets' fonts ask
 * for (#2994: the text of PrusaSlicer's message boxes). One line of text,
 * black on white, is drawn with TextOutW into a 32-bit DIB section; for
 * each face, height and lfQuality: the pixels that are grey (not black or
 * white, R = G = B), those that are coloured (ClearType's fringes), a
 * hash of the picture and the qualities before it that drew the same.
 *
 *   cl /nologo /W3 proof2994.c user32.lib gdi32.lib
 *   proof2994.exe > proof2994.txt
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

#define W 300
#define H 40

int main(void) {
    static const wchar_t *const faces[] = {L"Segoe UI", L"Arial", L"Tahoma"};
    static const int heights[] = {-12, -13, -16};
    BOOL smoothing = 0;
    UINT type = 0;
    SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &smoothing, 0);
    SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &type, 0);
    printf("system smoothing %d type %u\n", smoothing, type);
    BITMAPINFO bi = {0};
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = W;
    bi.bmiHeader.biHeight = -H;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    DWORD *bits;
    HDC dc = CreateCompatibleDC(NULL);
    SelectObject(dc, CreateDIBSection(NULL, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0));
    for (int f = 0; f < 3; f++) {
        for (int h = 0; h < 3; h++) {
            unsigned long long hashes[7];
            for (int q = 0; q <= 6; q++) {
                LOGFONTW lf = {0};
                lf.lfHeight = heights[h];
                lf.lfWeight = 400;
                lf.lfCharSet = DEFAULT_CHARSET;
                lf.lfQuality = (BYTE)q;
                wcscpy_s(lf.lfFaceName, LF_FACESIZE, faces[f]);
                HFONT font = CreateFontIndirectW(&lf);
                HGDIOBJ old = SelectObject(dc, font);
                PatBlt(dc, 0, 0, W, H, WHITENESS);
                TextOutW(dc, 4, 4, L"This is the first time you are", 30);
                GdiFlush();
                int grey = 0, colored = 0;
                unsigned long long hash = 1469598103934665603ULL;
                for (int i = 0; i < W * H; i++) {
                    DWORD p = bits[i] & 0xFFFFFF;
                    BYTE r = (BYTE)(p >> 16), g = (BYTE)(p >> 8), b = (BYTE)p;
                    hash = (hash ^ p) * 1099511628211ULL;
                    if (r != g || g != b) colored++;
                    else if (p != 0 && p != 0xFFFFFF) grey++;
                }
                hashes[q] = hash;
                printf("\"%ls\" h %d q %d grey %d colored %d hash %016llx same", faces[f], heights[h], q, grey, colored, hash);
                for (int e = 0; e < q; e++) {
                    if (hashes[e] == hash) printf(" %d", e);
                }
                printf("\n");
                SelectObject(dc, old);
                DeleteObject(font);
            }
        }
    }
    return 0;
}
