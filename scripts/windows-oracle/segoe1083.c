/* The cell GDI gives Segoe UI at each height (#1083): Selawik, which stands
 * in for it in OTW, has the same design metrics but none of Segoe UI's
 * device metrics, so its cell at 12 pixels per em is 16 high where Segoe
 * UI's is 15. For each face of the family, weight and italic, and each
 * LOGFONT height (an em: negative; a cell: positive), TEXTMETRIC.
 *
 *     cl /nologo /W3 segoe1083.c gdi32.lib user32.lib
 *     segoe1083.exe > segoe1083.txt
 *
 * Lines:
 *   font "FACE" weight W italic I: face "GOT" tmWeight W tmItalic I
 *   h HEIGHT tm HEIGHT ASCENT DESCENT INTERNAL EXTERNAL AVERAGE MAX
 */
#include <windows.h>
#include <stdio.h>

typedef struct {
    const wchar_t *face;
    int weight;
    int italic;
} FACE;
static const FACE FACES[] = {
    {L"Segoe UI", 400, 0}, {L"Segoe UI", 700, 0}, {L"Segoe UI", 400, 1}, {L"Segoe UI", 700, 1},
    {L"Segoe UI", 300, 0}, {L"Segoe UI", 600, 0}, {L"Segoe UI", 900, 0},
    {L"Segoe UI Light", 400, 0}, {L"Segoe UI Light", 400, 1}, {L"Segoe UI Semilight", 400, 0}, {L"Segoe UI Semilight", 400, 1},
    {L"Segoe UI Semibold", 400, 0}, {L"Segoe UI Semibold", 400, 1}, {L"Segoe UI Black", 400, 0}, {L"Segoe UI Black", 400, 1},
    {L"Segoe UI Semibold", 700, 0}, {L"Segoe UI Light", 700, 0},
};

static void measure(HDC dc, const FACE *face, int height, int head) {
    LOGFONTW lf = {0};
    lf.lfHeight = height;
    lf.lfWeight = face->weight;
    lf.lfItalic = (BYTE)face->italic;
    lf.lfCharSet = DEFAULT_CHARSET;
    wcscpy(lf.lfFaceName, face->face);
    HFONT font = CreateFontIndirectW(&lf);
    HGDIOBJ old = SelectObject(dc, font);
    TEXTMETRICW tm;
    GetTextMetricsW(dc, &tm);
    if (head) {
        wchar_t got[LF_FACESIZE] = L"";
        GetTextFaceW(dc, LF_FACESIZE, got);
        printf("font \"%ls\" weight %d italic %d: face \"%ls\" tmWeight %ld tmItalic %d\n", face->face, face->weight, face->italic, got, tm.tmWeight,
               tm.tmItalic != 0);
    } else {
        printf("h %d tm %ld %ld %ld %ld %ld %ld %ld\n", height, tm.tmHeight, tm.tmAscent, tm.tmDescent, tm.tmInternalLeading, tm.tmExternalLeading,
               tm.tmAveCharWidth, tm.tmMaxCharWidth);
    }
    SelectObject(dc, old);
    DeleteObject(font);
}

int main(void) {
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    printf("dpi %d\n", GetDeviceCaps(dc, LOGPIXELSY));
    for (int f = 0; f < (int)(sizeof FACES / sizeof FACES[0]); f++) {
        measure(dc, &FACES[f], -12, 1);
        for (int h = 1; h <= 300; h++)
            measure(dc, &FACES[f], -h, 0);
        measure(dc, &FACES[f], 0, 0);
        for (int h = 1; h <= 400; h++)
            measure(dc, &FACES[f], h, 0);
    }
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    return 0;
}
