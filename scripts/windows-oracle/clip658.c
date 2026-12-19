/* What Windows does with a metafile picture on the clipboard (#658):
 * a picture recorded into a metafile DC and put there as CF_METAFILEPICT
 * (MM_ANISOTROPIC, HIMETRIC extents, as Windows 95 Paint's Copy does),
 * read back with GetClipboardData and through OLE (OleGetClipboard,
 * IDataObject::GetData with TYMED_MFPICT, as WordPad's Paste does); the
 * formats Windows synthesises from it (CF_ENHMETAFILE, CF_DIB?) and from
 * a CF_ENHMETAFILE (CF_METAFILEPICT), their extents, frames and records,
 * and the pixels of each played at other sizes.
 *
 * cl /nologo /W3 clip658.c user32.lib gdi32.lib ole32.lib */
#define COBJMACROS
#include <windows.h>
#include <ole2.h>
#include <stdio.h>

static const int W = 32, H = 24;

static char letter(COLORREF c)
{
    switch (c & 0xFFFFFF) {
    case 0xFFFFFF: return '.';
    case 0x0000FF: return 'R';
    case 0xFF0000: return 'B';
    case 0x00FF00: return 'G';
    case 0x000000: return 'K';
    case 0x00FFFF: return 'Y';
    case 0x808080: return 'g';
    default: return '?';
    }
}

/* A white 32-bit DIB section w x h selected into a memory DC. */
static HDC canvas(int w, int h, HBITMAP *bm, DWORD **bits)
{
    BITMAPINFO bi = {0};
    HDC dc = CreateCompatibleDC(NULL);
    RECT r = {0, 0, w, h};
    bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    *bm = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, (void **)bits, NULL, 0);
    SelectObject(dc, *bm);
    FillRect(dc, &r, (HBRUSH)GetStockObject(WHITE_BRUSH));
    return dc;
}

static void dump(const char *what, DWORD *bits, int w, int h)
{
    int x, y, odd = 0;
    printf("%s %dx%d\n", what, w, h);
    for (y = 0; y < h; y++) {
        printf("  ");
        for (x = 0; x < w; x++) {
            DWORD p = bits[y * w + x];
            COLORREF c = RGB((p >> 16) & 255, (p >> 8) & 255, p & 255);
            char l = letter(c);
            putchar(l);
            if (l == '?' && odd < 8) {
                odd++;
            }
        }
        putchar('\n');
    }
    for (y = 0, odd = 0; y < h && odd < 8; y++)
        for (x = 0; x < w && odd < 8; x++) {
            DWORD p = bits[y * w + x];
            COLORREF c = RGB((p >> 16) & 255, (p >> 8) & 255, p & 255);
            if (letter(c) == '?') {
                printf("  ? at %d,%d: %06lx (bgr)\n", x, y, (unsigned long)c);
                odd++;
            }
        }
}

/* The picture: what a paint program records for a 32x24 image. */
static void draw(HDC dc, int mapping)
{
    static BYTE dib[sizeof(BITMAPINFOHEADER) + 4 * 2 * 4];
    BITMAPINFOHEADER *bh = (BITMAPINFOHEADER *)dib;
    DWORD *px = (DWORD *)(dib + sizeof(BITMAPINFOHEADER));
    HBRUSH red = CreateSolidBrush(RGB(255, 0, 0));
    HPEN blue = CreatePen(PS_SOLID, 1, RGB(0, 0, 255));
    HGDIOBJ oldb, oldp;
    int i;
    if (mapping) {
        SetMapMode(dc, MM_ANISOTROPIC);
        SetWindowOrgEx(dc, 0, 0, NULL);
        SetWindowExtEx(dc, W, H, NULL);
    }
    /* A 4x2 DIB, bottom-up: green, yellow / black, white, stretched
     * over the right half's bottom. */
    bh->biSize = sizeof(*bh);
    bh->biWidth = 4;
    bh->biHeight = 2;
    bh->biPlanes = 1;
    bh->biBitCount = 32;
    for (i = 0; i < 8; i++)
        px[i] = i < 4 ? (i < 2 ? 0x00FF00 : 0xFFFF00) : (i < 6 ? 0x000000 : 0xFFFFFF);
    PatBlt(dc, 0, 0, W, H, WHITENESS);
    oldb = SelectObject(dc, red);
    oldp = SelectObject(dc, GetStockObject(NULL_PEN));
    Rectangle(dc, 2, 2, 15, 11);
    SelectObject(dc, blue);
    MoveToEx(dc, 0, 20, NULL);
    LineTo(dc, 16, 20);
    StretchDIBits(dc, 16, 12, 16, 12, 0, 0, 4, 2, px, (BITMAPINFO *)bh, DIB_RGB_COLORS, SRCCOPY);
    SelectObject(dc, oldb);
    SelectObject(dc, oldp);
    DeleteObject(red);
    DeleteObject(blue);
}

static void records_wmf(HMETAFILE mf)
{
    UINT size = GetMetaFileBitsEx(mf, 0, NULL), at;
    BYTE *b = malloc(size);
    GetMetaFileBitsEx(mf, size, b);
    printf("  wmf %u bytes, header type %u size %u words, objects %u, max record %lu\n", size, *(WORD *)b, *(DWORD *)(b + 6), *(WORD *)(b + 10), *(DWORD *)(b + 12));
    printf("  records:");
    for (at = 18; at + 6 <= size;) {
        DWORD words = *(DWORD *)(b + at);
        WORD fn = *(WORD *)(b + at + 4);
        printf(" %04x", fn);
        if (fn == 0x0626) /* escape */
            printf("(esc %u len %u)", *(WORD *)(b + at + 6), *(WORD *)(b + at + 8));
        if (fn == 0x020c || fn == 0x020b || fn == 0x0103)
            printf("(%d,%d)", *(short *)(b + at + 8), *(short *)(b + at + 6));
        if (words < 3)
            break;
        at += words * 2;
    }
    printf("\n");
    free(b);
}

static void records_emf(HENHMETAFILE emf)
{
    UINT size = GetEnhMetaFileBits(emf, 0, NULL), at;
    BYTE *b = malloc(size);
    ENHMETAHEADER *h = (ENHMETAHEADER *)b;
    GetEnhMetaFileBits(emf, size, b);
    printf("  emf %u bytes, bounds %ld,%ld,%ld,%ld frame %ld,%ld,%ld,%ld records %lu handles %u device %ldx%ld mm %ldx%ld um %ldx%ld\n", size,
           h->rclBounds.left, h->rclBounds.top, h->rclBounds.right, h->rclBounds.bottom,
           h->rclFrame.left, h->rclFrame.top, h->rclFrame.right, h->rclFrame.bottom,
           h->nRecords, h->nHandles, h->szlDevice.cx, h->szlDevice.cy, h->szlMillimeters.cx, h->szlMillimeters.cy,
           h->szlMicrometers.cx, h->szlMicrometers.cy);
    printf("  records:");
    for (at = 0; at + 8 <= size;) {
        DWORD type = *(DWORD *)(b + at), len = *(DWORD *)(b + at + 4);
        printf(" %lu", type);
        if (type == 70 /* GDICOMMENT */ && len >= 20)
            printf("(%08lx %08lx)", *(DWORD *)(b + at + 12), *(DWORD *)(b + at + 16));
        if (type == 9 || type == 10 || type == 11 || type == 12 || type == 17)
            printf("(%ld,%ld)", *(LONG *)(b + at + 8), *(LONG *)(b + at + 12));
        if (len < 8)
            break;
        at += len;
    }
    printf("\n");
    free(b);
}

static void formats(const char *what)
{
    UINT f = 0;
    printf("%s formats:", what);
    while ((f = EnumClipboardFormats(f)) != 0)
        printf(" %u", f);
    printf(" | available:");
    {
        static const UINT ask[] = {CF_METAFILEPICT, CF_ENHMETAFILE, CF_DIB, CF_BITMAP, CF_DIBV5, CF_PALETTE};
        int i;
        for (i = 0; i < 6; i++)
            printf(" %u=%d", ask[i], IsClipboardFormatAvailable(ask[i]));
    }
    printf("\n");
}

/* A METAFILEPICT played the way an OLE container draws it in a w x h
 * box at (x,y) of a 64x48 canvas: MM_ANISOTROPIC, the viewport the box,
 * the metafile's own window. */
static void play_pict(const char *what, METAFILEPICT *p, int x, int y, int w, int h)
{
    HBITMAP bm;
    DWORD *bits;
    HDC dc = canvas(64, 48, &bm, &bits);
    char label[128];
    SaveDC(dc);
    SetMapMode(dc, p->mm);
    SetViewportOrgEx(dc, x, y, NULL);
    SetViewportExtEx(dc, w, h, NULL);
    printf("%s PlayMetaFile=%d\n", what, PlayMetaFile(dc, p->hMF));
    RestoreDC(dc, -1);
    GdiFlush();
    sprintf(label, "%s at %d,%d %dx%d", what, x, y, w, h);
    dump(label, bits, 64, 48);
    DeleteDC(dc);
    DeleteObject(bm);
}

static void play_emf(const char *what, HENHMETAFILE emf, int x, int y, int w, int h)
{
    HBITMAP bm;
    DWORD *bits;
    HDC dc = canvas(64, 48, &bm, &bits);
    RECT r = {x, y, x + w, y + h};
    char label[128];
    printf("%s PlayEnhMetaFile=%d\n", what, PlayEnhMetaFile(dc, emf, &r));
    GdiFlush();
    sprintf(label, "%s at %d,%d %dx%d", what, x, y, w, h);
    dump(label, bits, 64, 48);
    DeleteDC(dc);
    DeleteObject(bm);
}

static void show_pict(const char *what, HGLOBAL g, HMETAFILE original)
{
    METAFILEPICT *p = GlobalLock(g);
    if (!p) {
        printf("%s: no METAFILEPICT\n", what);
        return;
    }
    printf("%s: GlobalSize %lu mm %ld xExt %ld yExt %ld hMF %s\n", what, (unsigned long)GlobalSize(g), p->mm, p->xExt, p->yExt,
           p->hMF == original ? "the one given" : (p->hMF ? "another" : "NULL"));
    if (p->hMF) {
        records_wmf(p->hMF);
        play_pict(what, p, 0, 0, 64, 48);
        play_pict(what, p, 8, 6, 16, 12);
        play_pict(what, p, 0, 0, 48, 24);
    }
    GlobalUnlock(g);
}

static void show_dib(const char *what, HGLOBAL g)
{
    BITMAPINFOHEADER *h = GlobalLock(g);
    if (!h) {
        printf("%s: none\n", what);
        return;
    }
    printf("%s: size %lu header %lu %ldx%ld bpp %u compression %lu image %lu xppm %ld clrused %lu\n", what, (unsigned long)GlobalSize(g),
           h->biSize, h->biWidth, h->biHeight, h->biBitCount, h->biCompression, h->biSizeImage, h->biXPelsPerMeter, h->biClrUsed);
    GlobalUnlock(g);
}

static void read_all(const char *what, HMETAFILE given)
{
    HANDLE h;
    OpenClipboard(NULL);
    formats(what);
    h = GetClipboardData(CF_METAFILEPICT);
    if (h)
        show_pict("CF_METAFILEPICT", h, given);
    else
        printf("CF_METAFILEPICT: NULL (%lu)\n", GetLastError());
    h = GetClipboardData(CF_ENHMETAFILE);
    if (h) {
        printf("CF_ENHMETAFILE:\n");
        records_emf(h);
        play_emf("CF_ENHMETAFILE", h, 0, 0, 64, 48);
        play_emf("CF_ENHMETAFILE", h, 8, 6, 16, 12);
    } else
        printf("CF_ENHMETAFILE: NULL (%lu)\n", GetLastError());
    h = GetClipboardData(CF_DIB);
    if (h)
        show_dib("CF_DIB", h);
    else
        printf("CF_DIB: NULL\n");
    h = GetClipboardData(CF_BITMAP);
    printf("CF_BITMAP: %s\n", h ? "a bitmap" : "NULL");
    CloseClipboard();
}

static void ole(const char *what)
{
    IDataObject *obj = NULL;
    IEnumFORMATETC *en = NULL;
    FORMATETC f;
    HRESULT hr = OleGetClipboard(&obj);
    static const struct { CLIPFORMAT cf; DWORD tymed; } ask[] = {
        {CF_METAFILEPICT, TYMED_MFPICT}, {CF_METAFILEPICT, TYMED_HGLOBAL}, {CF_METAFILEPICT, TYMED_ENHMF},
        {CF_ENHMETAFILE, TYMED_ENHMF}, {CF_ENHMETAFILE, TYMED_HGLOBAL}, {CF_ENHMETAFILE, TYMED_MFPICT},
        {CF_DIB, TYMED_HGLOBAL}, {CF_BITMAP, TYMED_GDI}, {CF_METAFILEPICT, TYMED_MFPICT | TYMED_HGLOBAL | TYMED_ENHMF},
    };
    int i;
    printf("%s OleGetClipboard=%08lx\n", what, hr);
    if (FAILED(hr))
        return;
    hr = IDataObject_EnumFormatEtc(obj, DATADIR_GET, &en);
    printf("  EnumFormatEtc=%08lx:", hr);
    if (SUCCEEDED(hr)) {
        while (IEnumFORMATETC_Next(en, 1, &f, NULL) == S_OK)
            printf(" (cf %u ptd %s aspect %lu lindex %ld tymed %lu)", f.cfFormat, f.ptd ? "set" : "null", f.dwAspect, f.lindex, f.tymed);
        IEnumFORMATETC_Release(en);
    }
    printf("\n");
    for (i = 0; i < sizeof(ask) / sizeof(ask[0]); i++) {
        STGMEDIUM m = {0};
        FORMATETC want = {ask[i].cf, NULL, DVASPECT_CONTENT, -1, ask[i].tymed};
        HRESULT q = IDataObject_QueryGetData(obj, &want);
        hr = IDataObject_GetData(obj, &want, &m);
        printf("  cf %u tymed %lu: QueryGetData=%08lx GetData=%08lx medium tymed %lu release %s\n", ask[i].cf, ask[i].tymed, q, hr, m.tymed,
               m.pUnkForRelease ? "set" : "null");
        if (SUCCEEDED(hr) && m.tymed == TYMED_MFPICT) {
            METAFILEPICT *p = GlobalLock(m.hMetaFilePict);
            printf("    mm %ld xExt %ld yExt %ld wmf %u bytes\n", p->mm, p->xExt, p->yExt, GetMetaFileBitsEx(p->hMF, 0, NULL));
            if (ask[i].tymed == TYMED_MFPICT)
                play_pict("    OLE MFPICT", p, 8, 6, 32, 24);
            GlobalUnlock(m.hMetaFilePict);
        }
        if (SUCCEEDED(hr) && m.tymed == TYMED_ENHMF)
            printf("    emf %u bytes\n", GetEnhMetaFileBits(m.hEnhMetaFile, 0, NULL));
        if (SUCCEEDED(hr))
            ReleaseStgMedium(&m);
    }
    IDataObject_Release(obj);
}

static HWND owner;

static void put(UINT cf, HANDLE h)
{
    OpenClipboard(owner);
    EmptyClipboard();
    printf("SetClipboardData(%u)=%s\n", cf, SetClipboardData(cf, h) ? "ok" : "failed");
    CloseClipboard();
}

int main(void)
{
    HDC screen = GetDC(NULL);
    HDC mdc;
    HMETAFILE mf;
    HGLOBAL g;
    METAFILEPICT *p;
    int xext = MulDiv(W, 2540, GetDeviceCaps(screen, LOGPIXELSX));
    int yext = MulDiv(H, 2540, GetDeviceCaps(screen, LOGPIXELSY));
    printf("screen: HORZRES %d VERTRES %d HORZSIZE %d VERTSIZE %d LOGPIXELS %d,%d; extents %d x %d HIMETRIC\n",
           GetDeviceCaps(screen, HORZRES), GetDeviceCaps(screen, VERTRES), GetDeviceCaps(screen, HORZSIZE),
           GetDeviceCaps(screen, VERTSIZE), GetDeviceCaps(screen, LOGPIXELSX), GetDeviceCaps(screen, LOGPIXELSY), xext, yext);
    owner = CreateWindowA("STATIC", "clip658", 0, 0, 0, 1, 1, NULL, NULL, NULL, NULL);
    OleInitialize(NULL);

    /* 1. Paint's Copy: a metafile of the picture, as CF_METAFILEPICT. */
    printf("\n== 1. CF_METAFILEPICT (MM_ANISOTROPIC, HIMETRIC extents)\n");
    mdc = CreateMetaFileA(NULL);
    draw(mdc, 1);
    mf = CloseMetaFile(mdc);
    records_wmf(mf);
    g = GlobalAlloc(GMEM_MOVEABLE, sizeof(METAFILEPICT));
    p = GlobalLock(g);
    p->mm = MM_ANISOTROPIC;
    p->xExt = xext;
    p->yExt = yext;
    p->hMF = mf;
    GlobalUnlock(g);
    put(CF_METAFILEPICT, g);
    read_all("1", mf);
    ole("1");

    /* 2. Zero extents (no suggested size). */
    printf("\n== 2. CF_METAFILEPICT (MM_ANISOTROPIC, extents 0)\n");
    mdc = CreateMetaFileA(NULL);
    draw(mdc, 1);
    mf = CloseMetaFile(mdc);
    g = GlobalAlloc(GMEM_MOVEABLE, sizeof(METAFILEPICT));
    p = GlobalLock(g);
    p->mm = MM_ANISOTROPIC;
    p->xExt = 0;
    p->yExt = 0;
    p->hMF = mf;
    GlobalUnlock(g);
    put(CF_METAFILEPICT, g);
    read_all("2", mf);

    /* 3. An enhanced metafile with a HIMETRIC frame, as CF_ENHMETAFILE. */
    printf("\n== 3. CF_ENHMETAFILE (frame 0,0,%d,%d)\n", xext, yext);
    {
        RECT frame = {0, 0, xext, yext};
        HDC edc = CreateEnhMetaFileA(NULL, NULL, &frame, NULL);
        HENHMETAFILE emf;
        draw(edc, 0);
        emf = CloseEnhMetaFile(edc);
        records_emf(emf);
        put(CF_ENHMETAFILE, emf);
        read_all("3", NULL);
        ole("3");
    }

    /* 4. Without a frame: Windows takes the picture's bounds. */
    printf("\n== 4. CF_ENHMETAFILE (no frame)\n");
    {
        HDC edc = CreateEnhMetaFileA(NULL, NULL, NULL, NULL);
        HENHMETAFILE emf;
        draw(edc, 0);
        emf = CloseEnhMetaFile(edc);
        records_emf(emf);
        put(CF_ENHMETAFILE, emf);
        read_all("4", NULL);
    }

    /* 5. The metafile's own playing with PlayMetaFile into a 64x48
     * DC with no mapping set (MM_TEXT), as it was recorded. */
    printf("\n== 5. PlayMetaFile, MM_TEXT\n");
    {
        HBITMAP bm;
        DWORD *bits;
        HDC dc = canvas(64, 48, &bm, &bits);
        mdc = CreateMetaFileA(NULL);
        draw(mdc, 1);
        mf = CloseMetaFile(mdc);
        printf("PlayMetaFile=%d\n", PlayMetaFile(dc, mf));
        GdiFlush();
        dump("MM_TEXT", bits, 64, 48);
    }
    /* 6. Text and a DIB: does QueryGetData look at the medium for
     * other formats too? */
    printf("\n== 6. CF_UNICODETEXT and CF_DIB\n");
    {
        HGLOBAL t = GlobalAlloc(GMEM_MOVEABLE, 8), d = GlobalAlloc(GMEM_MOVEABLE, sizeof(BITMAPINFOHEADER) + 4);
        BITMAPINFOHEADER *bh = GlobalLock(d);
        IDataObject *obj = NULL;
        IEnumFORMATETC *en = NULL;
        FORMATETC f;
        static const struct { CLIPFORMAT cf; DWORD tymed; } ask[] = {
            {CF_UNICODETEXT, TYMED_HGLOBAL}, {CF_UNICODETEXT, TYMED_GDI}, {CF_TEXT, TYMED_ISTREAM}, {CF_DIB, TYMED_GDI},
            {CF_BITMAP, TYMED_HGLOBAL}, {CF_BITMAP, TYMED_GDI}, {CF_METAFILEPICT, TYMED_MFPICT},
        };
        int i;
        memcpy(GlobalLock(t), L"abc", 8);
        GlobalUnlock(t);
        memset(bh, 0, sizeof(*bh) + 4);
        bh->biSize = sizeof(*bh);
        bh->biWidth = 1;
        bh->biHeight = 1;
        bh->biPlanes = 1;
        bh->biBitCount = 32;
        GlobalUnlock(d);
        OpenClipboard(owner);
        EmptyClipboard();
        SetClipboardData(CF_UNICODETEXT, t);
        SetClipboardData(CF_DIB, d);
        CloseClipboard();
        OleGetClipboard(&obj);
        IDataObject_EnumFormatEtc(obj, DATADIR_GET, &en);
        printf("  EnumFormatEtc:");
        while (IEnumFORMATETC_Next(en, 1, &f, NULL) == S_OK)
            printf(" (cf %u tymed %lu)", f.cfFormat, f.tymed);
        printf("\n");
        IEnumFORMATETC_Release(en);
        for (i = 0; i < sizeof(ask) / sizeof(ask[0]); i++) {
            STGMEDIUM m = {0};
            FORMATETC want = {ask[i].cf, NULL, DVASPECT_CONTENT, -1, ask[i].tymed};
            HRESULT q = IDataObject_QueryGetData(obj, &want), hr = IDataObject_GetData(obj, &want, &m);
            printf("  cf %u tymed %lu: QueryGetData=%08lx GetData=%08lx medium tymed %lu\n", ask[i].cf, ask[i].tymed, q, hr, m.tymed);
            if (SUCCEEDED(hr))
                ReleaseStgMedium(&m);
        }
        IDataObject_Release(obj);
    }
    OleUninitialize();
    return 0;
}
