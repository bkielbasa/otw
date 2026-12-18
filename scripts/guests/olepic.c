/* OLEPIC.EXE (64-bit) and OLEPIC32.EXE (32-bit): an automation object's
 * float and double results through IDispatch (#623), and OLE pictures
 * loaded from streams and rendered (#625), as a VB6 program or an old
 * automation server makes them.
 *
 * #623: a COM object of this program's own (Meter) whose methods return a
 * double, a float and a double from (double, long, float) themselves, not
 * through an HRESULT's [retval]. Its description comes from
 * CreateDispTypeInfo, its IDispatch from CreateStdDispatch; the calls go
 * through IDispatch::Invoke. A 32-bit method leaves such a result on the
 * x87 stack (ST0): Scale is called ten times in a row, more than the x87
 * stack's eight registers, and the program's own floating point after.
 *
 * #625: OleLoadPicture(Ex) of a BMP (from CreateStreamOnHGlobal, and from
 * a stream of this program's own without Stat, after VB6's "lt\0\0" +
 * length header), a GIF, an icon file, a placeable Windows metafile and
 * an enhanced one; a plain Windows metafile, which Windows refuses. Each
 * picture's type and size, then Render into a 32-bit DIB section whose
 * pixels are checked. IPictureDisp::GetTypeInfo: stdole's Picture.
 *
 * #650: a metafile DC records into a file (CreateMetaFile), the file read
 * back (GetMetaFile) and played, record by record too (EnumMetaFile,
 * PlayMetaFileRecord); a memory one's bytes compared with what Windows
 * writes (Wine's MF_GRAPHICS_BITS); an enhanced metafile to a Windows one
 * and back (GetWinMetaFileBits, SetWinMetaFileBits).
 *
 * #648: pictures saved: SaveAsFile of a loaded picture gives its bytes
 * back, of a changed one or one made from a handle the picture as Windows
 * writes it; IPersistStream::Save's "lt" header, GetSizeMax, GetClassID;
 * a sink of this program's own on the picture's connection point told of
 * PictureChanged.
 *
 * #649: a GIF with a transparent colour rendered over a coloured
 * background (PICTURE_TRANSPARENT), and OleLoadPictureEx's size and
 * colours for an icon file of three images.
 *
 * #672: a stream on an HGLOBAL lives in it: what is written through the
 * stream is in the block (GlobalLock), what the program writes in the
 * block the stream reads, GetHGlobalFromStream gives the same handle each
 * time and as the stream grows, a clone shares it; the same for lock
 * bytes (CreateILockBytesOnHGlobal, GetHGlobalFromILockBytes).
 *
 * #674: a storage on lock bytes on an HGLOBAL is a compound file in it:
 * StgCreateDocfileOnILockBytes, streams and a sub-storage written,
 * Commit, GetHGlobalFromILockBytes's block starts with the compound file
 * signature; written to STG.DOC it opens with StgOpenStorage and holds
 * what was written; a copy of the block opens with
 * StgOpenStorageOnILockBytes (as one from the clipboard); storages count
 * their references and hold their lock bytes until their last Release.
 * The same on lock bytes of the program's own (through their WriteAt,
 * ReadAt, SetSize and Stat).
 *
 * #684: ELEM.DOC made with StgCreateDocfile: its elements enumerated
 * (IEnumSTATSTG Next, Skip, Reset, Clone) in Windows' order with their
 * types, sizes, CLSIDs, state bits and times; names found in any case;
 * elements renamed, moved and copied to another storage (MoveElementTo)
 * and destroyed; opened again, the state bits and times are there; a
 * sub-storage after its root's last Release is reverted.
 *
 * #687: COPY.DOC copied (CopyTo) and its elements moved and copied
 * (MoveElementTo) into an IStorage of the program's own, through its
 * CreateStream, CreateStorage, SetClass and its streams' Write, and
 * through a wrapper of another storage (as an OLE container's); a stream
 * and a storage open on elements destroyed or replaced are reverted, and
 * so are the streams open in a transacted storage (TRANS.DOC) its Revert
 * throws away; a storage's modification time follows its elements; a
 * root storage's times are its file's.
 *
 * #720: in OPEN.DOC, a stream and a sub-storage open from a storage are
 * not opened again, renamed, moved nor copied out (STG_E_ACCESSDENIED),
 * the storage's CopyTo still copies them; a stream's clone keeps it open
 * and an enumerator of a sub-storage keeps that open. #721:
 * SetElementTimes(NULL) on OPEN.DOC's root sets the file's own times,
 * which Stat gives back and which stay past a Commit and the last
 * Release.
 *
 * #737: an element asked for without STGM_SHARE_EXCLUSIVE, or with more
 * access than a storage not transacted has, is refused with ole32's
 * errors (MODES.DOC). #736: a sub-storage's last Release reverts the
 * streams, storages and enumerators opened through it (PARENT.DOC).
 * #738: SetFileTime sets TIMES.TXT's times, which GetFileTime,
 * FindFirstFile and GetFileAttributesEx read back (to FAT's 2 s, 10 ms
 * and day where the drive is FAT, as Windows' FAT driver keeps them),
 * and StgSetTimes sets OPEN.DOC's.
 *
 * With an argument, what it prints goes to that file, and its files are
 * made in that file's folder (a run on the desktop, from the Startup
 * folder: a VM has no console to read).
 *
 * Exit code: the number of failed checks (0: all as on Windows). */
#define COBJMACROS
#include <windows.h>
#include <ole2.h>
#include <oleauto.h>
#include <olectl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failures;
#define CHECK(cond, ...)                                    \
    do {                                                    \
        if (!(cond)) {                                      \
            failures++;                                     \
            printf("FAILED (line %d): ", __LINE__);         \
            printf(__VA_ARGS__);                            \
            printf("\n");                                   \
        }                                                   \
    } while (0)

/* ── #623: Meter ─────────────────────────────────────────────────────── */

typedef struct Meter Meter;
typedef struct MeterVtbl {
    HRESULT(STDMETHODCALLTYPE *QueryInterface)(Meter *, REFIID, void **);
    ULONG(STDMETHODCALLTYPE *AddRef)(Meter *);
    ULONG(STDMETHODCALLTYPE *Release)(Meter *);
    double(STDMETHODCALLTYPE *get_Rate)(Meter *);
    float(STDMETHODCALLTYPE *get_Level)(Meter *);
    double(STDMETHODCALLTYPE *Scale)(Meter *, double, LONG, float);
} MeterVtbl;
struct Meter {
    const MeterVtbl *lpVtbl;
    LONG refs;
    double rate;
    float level;
    int calls;
};

static HRESULT STDMETHODCALLTYPE meter_qi(Meter *self, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown)) {
        *out = self;
        self->refs++;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE meter_addref(Meter *self) { return ++self->refs; }
static ULONG STDMETHODCALLTYPE meter_release(Meter *self) { return --self->refs; }
static double STDMETHODCALLTYPE meter_rate(Meter *self) { return self->rate; }
static float STDMETHODCALLTYPE meter_level(Meter *self) { return self->level; }
static double STDMETHODCALLTYPE meter_scale(Meter *self, double by, LONG n, float plus) {
    self->calls++;
    return by * n + plus;
}
static const MeterVtbl meter_vtbl = {meter_qi, meter_addref, meter_release, meter_rate, meter_level, meter_scale};

static void automation(void) {
    static PARAMDATA scale_params[] = {{L"by", VT_R8}, {L"n", VT_I4}, {L"plus", VT_R4}};
    static METHODDATA methods[] = {
        {L"Rate", NULL, 1, 3, CC_STDCALL, 0, DISPATCH_PROPERTYGET, VT_R8},
        {L"Level", NULL, 2, 4, CC_STDCALL, 0, DISPATCH_PROPERTYGET, VT_R4},
        {L"Scale", scale_params, 3, 5, CC_STDCALL, 3, DISPATCH_METHOD, VT_R8},
    };
    static INTERFACEDATA data = {methods, 3};
    Meter meter = {&meter_vtbl, 1, 2.5, 0.75f, 0};
    ITypeInfo *info = NULL;
    IUnknown *unknown = NULL;
    IDispatch *disp = NULL;
    HRESULT hr = CreateDispTypeInfo(&data, LOCALE_SYSTEM_DEFAULT, &info);
    CHECK(hr == S_OK, "CreateDispTypeInfo: %#lx", (unsigned long)hr);
    if (hr != S_OK)
        return;
    hr = CreateStdDispatch(NULL, &meter, info, &unknown);
    CHECK(hr == S_OK, "CreateStdDispatch: %#lx", (unsigned long)hr);
    if (hr != S_OK)
        return;
    hr = IUnknown_QueryInterface(unknown, &IID_IDispatch, (void **)&disp);
    CHECK(hr == S_OK, "QueryInterface(IDispatch): %#lx", (unsigned long)hr);
    if (hr != S_OK)
        return;
    LPOLESTR names[3] = {L"Rate", L"Level", L"Scale"};
    DISPID ids[3];
    for (int i = 0; i < 3; i++) {
        hr = IDispatch_GetIDsOfNames(disp, &IID_NULL, &names[i], 1, LOCALE_USER_DEFAULT, &ids[i]);
        CHECK(hr == S_OK && ids[i] == i + 1, "GetIDsOfNames(%ls): %#lx, %ld", names[i], (unsigned long)hr, (long)ids[i]);
    }
    DISPPARAMS none = {NULL, NULL, 0, 0};
    VARIANT result;
    VariantInit(&result);
    hr = IDispatch_Invoke(disp, ids[0], &IID_NULL, LOCALE_USER_DEFAULT, DISPATCH_PROPERTYGET, &none, &result, NULL, NULL);
    printf("Rate: %#lx, vt %u, %g\n", (unsigned long)hr, result.vt, result.vt == VT_R8 ? result.dblVal : -1.0);
    CHECK(hr == S_OK && result.vt == VT_R8 && result.dblVal == 2.5, "Rate");
    VariantInit(&result);
    hr = IDispatch_Invoke(disp, ids[1], &IID_NULL, LOCALE_USER_DEFAULT, DISPATCH_PROPERTYGET, &none, &result, NULL, NULL);
    printf("Level: %#lx, vt %u, %g\n", (unsigned long)hr, result.vt, result.vt == VT_R4 ? (double)result.fltVal : -1.0);
    CHECK(hr == S_OK && result.vt == VT_R4 && result.fltVal == 0.75f, "Level");
    /* Ten calls: past the x87 stack's eight registers on 32-bit. The
     * arguments last to first. */
    int right = 0;
    for (int n = 1; n <= 10; n++) {
        VARIANT args[3];
        args[0].vt = VT_R4;
        args[0].fltVal = 0.5f;
        args[1].vt = VT_I4;
        args[1].lVal = n;
        args[2].vt = VT_R8;
        args[2].dblVal = 2.5;
        DISPPARAMS params = {args, NULL, 3, 0};
        VariantInit(&result);
        hr = IDispatch_Invoke(disp, ids[2], &IID_NULL, LOCALE_USER_DEFAULT, DISPATCH_METHOD, &params, &result, NULL, NULL);
        double want = 2.5 * n + 0.5;
        if (hr == S_OK && result.vt == VT_R8 && result.dblVal == want)
            right++;
        else
            printf("Scale(2.5, %d, 0.5): %#lx, vt %u, %g\n", n, (unsigned long)hr, result.vt, result.dblVal);
    }
    printf("Scale: %d of 10 calls right, %d made\n", right, meter.calls);
    CHECK(right == 10 && meter.calls == 10, "Scale");
    /* This program's own floating point after them. */
    volatile double third = 1.0;
    third /= 3.0;
    printf("1/3 after the calls: %.6f\n", third);
    CHECK(third > 0.333333 && third < 0.333334, "the x87 stack after the calls");
    IDispatch_Release(disp);
    IUnknown_Release(unknown);
    ITypeInfo_Release(info);
}

/* ── #625: pictures ──────────────────────────────────────────────────── */

/* A 2 x 2 24-bit BMP: red, green / blue, white (top to bottom). */
static const unsigned char bmp2x2[70] = {
    'B', 'M', 70, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0,
    40, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 1, 0, 24, 0, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    /* bottom row: blue, white; then red, green (BGR, rows of 8) */
    0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0xFF, 0, 0xFF, 0, 0, 0,
};

/* Wine's olepicture tests' 2 x 2 GIF: #FF1AE5, black / white, #3962FC. */
static const unsigned char gif2x2[42] = {
    0x47, 0x49, 0x46, 0x38, 0x37, 0x61, 0x02, 0x00, 0x02, 0x00, 0xa1, 0x00, 0x00, 0x00, 0x00, 0x00, 0x39, 0x62, 0xfc, 0xff, 0x1a,
    0xe5, 0xff, 0xff, 0xff, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x02, 0x00, 0x00, 0x02, 0x03, 0x14, 0x16, 0x05, 0x00, 0x3b,
};

/* A placeable metafile, its box 0,0 - 100,100 at 1440 a inch: a 100 x
 * 100 window, a red square over its top-left quarter, no border. */
static const unsigned short wmf_red_quarter[] = {
    0xCDD7, 0x9AC6, 0, 0, 0, 100, 100, 1440, 0, 0, 0x52B1, /* the checksum: the XOR of the words before */
    /* METAHEADER: memory, 9 words, version 3, size (words), 2 objects,
     * the largest record, no parameters */
    1, 9, 0x300, 9 + 5 + 5 + 7 + 4 + 8 + 4 + 7 + 3, 0, 2, 8, 0, 0,
    5, 0, 0x020B, 0, 0,          /* SetWindowOrg(0, 0) */
    5, 0, 0x020C, 100, 100,      /* SetWindowExt(100, 100) */
    7, 0, 0x02FC, 0, 0x00FF, 0, 0, /* CreateBrushIndirect(solid, red) */
    4, 0, 0x012D, 0,             /* SelectObject(0) */
    8, 0, 0x02FA, 5, 0, 0, 0, 0, /* CreatePenIndirect(PS_NULL) */
    4, 0, 0x012D, 1,             /* SelectObject(1) */
    7, 0, 0x041B, 50, 50, 0, 0,  /* Rectangle(0, 0, 50, 50) */
    3, 0, 0,                     /* the end */
};

/* Wine's plain metafile (no placeable header): not a picture to
 * Windows. */
static const unsigned char wmf_plain[50] = {
    0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x19, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x32, 0x0a, 0x16,
    0x00, 0x0b, 0x00, 0x04, 0x00, 0x00, 0x00, 0x54, 0x65, 0x73, 0x74, 0x03, 0x00, 0x05, 0x00, 0x08, 0x00, 0x0c, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
};

/* A 2 x 2 32-bit icon file: red, green / blue, white, opaque. */
static unsigned char icon2x2[22 + 40 + 16 + 8];
static void make_icon(void) {
    unsigned char *p = icon2x2;
    static const unsigned char dir[22] = {0, 0, 1, 0, 1, 0, 2, 2, 0, 0, 1, 0, 32, 0, 64, 0, 0, 0, 22, 0, 0, 0};
    static const unsigned char pixels[16] = {0xFF, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0xFF, 0, 0xFF};
    memcpy(p, dir, 22);
    BITMAPINFOHEADER header = {sizeof header, 2, 4, 1, 32, BI_RGB, 0, 0, 0, 0, 0};
    memcpy(p + 22, &header, 40);
    memcpy(p + 62, pixels, 16);
    memset(p + 78, 0, 8);
}

/* The start of an enhanced metafile: its header, its frame 0,0 -
 * 2540,1270 (HIMETRIC), its size 108 bytes, then the EOF record. */
static unsigned char emf[108 + 20];
static void make_emf(void) {
    ENHMETAHEADER *h = (ENHMETAHEADER *)emf;
    memset(emf, 0, sizeof emf);
    h->iType = EMR_HEADER;
    h->nSize = 108;
    h->rclBounds.right = 95;
    h->rclBounds.bottom = 47;
    h->rclFrame.right = 2540;
    h->rclFrame.bottom = 1270;
    h->dSignature = ENHMETA_SIGNATURE;
    h->nVersion = 0x10000;
    h->nBytes = sizeof emf;
    h->nRecords = 2;
    h->nHandles = 1;
    h->szlDevice.cx = 1920;
    h->szlDevice.cy = 1080;
    h->szlMillimeters.cx = 508;
    h->szlMillimeters.cy = 286;
    DWORD eof[5] = {EMR_EOF, 20, 0, 16, 20};
    memcpy(emf + 108, eof, 20);
}

static IStream *hglobal_stream(const void *bytes, SIZE_T size) {
    HGLOBAL global = GlobalAlloc(GMEM_FIXED, size);
    memcpy(global, bytes, size);
    IStream *stream = NULL;
    HRESULT hr = CreateStreamOnHGlobal(global, TRUE, &stream);
    CHECK(hr == S_OK, "CreateStreamOnHGlobal: %#lx", (unsigned long)hr);
    return stream;
}

/* A stream of this program's own, read only, without Stat (as Wine's
 * tests' NoStatStream): OLE reads it to its end. */
typedef struct Bytes {
    IStream iface;
    const unsigned char *data;
    ULONG size, at;
    int reads;
} Bytes;

static HRESULT STDMETHODCALLTYPE bytes_qi(IStream *self, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IStream) || IsEqualIID(iid, &IID_ISequentialStream)) {
        *out = self;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE bytes_ref(IStream *self) { (void)self; return 1; }
static HRESULT STDMETHODCALLTYPE bytes_read(IStream *self, void *out, ULONG want, ULONG *got) {
    Bytes *b = (Bytes *)self;
    ULONG n = b->size - b->at < want ? b->size - b->at : want;
    memcpy(out, b->data + b->at, n);
    b->at += n;
    b->reads++;
    if (got)
        *got = n;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE bytes_write(IStream *s, const void *p, ULONG n, ULONG *w) { (void)s; (void)p; (void)n; (void)w; return STG_E_ACCESSDENIED; }
static HRESULT STDMETHODCALLTYPE bytes_seek(IStream *s, LARGE_INTEGER d, DWORD o, ULARGE_INTEGER *p) { (void)s; (void)d; (void)o; (void)p; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE bytes_size(IStream *s, ULARGE_INTEGER n) { (void)s; (void)n; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE bytes_copy(IStream *s, IStream *t, ULARGE_INTEGER n, ULARGE_INTEGER *r, ULARGE_INTEGER *w) { (void)s; (void)t; (void)n; (void)r; (void)w; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE bytes_commit(IStream *s, DWORD f) { (void)s; (void)f; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE bytes_revert(IStream *s) { (void)s; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE bytes_lock(IStream *s, ULARGE_INTEGER o, ULARGE_INTEGER n, DWORD t) { (void)s; (void)o; (void)n; (void)t; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE bytes_stat(IStream *s, STATSTG *st, DWORD f) { (void)s; (void)st; (void)f; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE bytes_clone(IStream *s, IStream **c) { (void)s; *c = NULL; return E_NOTIMPL; }
static IStreamVtbl bytes_vtbl = {bytes_qi, bytes_ref, bytes_ref, bytes_read, bytes_write, bytes_seek, bytes_size, bytes_copy, bytes_commit, bytes_revert, bytes_lock, bytes_lock, bytes_stat, bytes_clone};

/* A 48 x 48 32-bit DIB section in a memory DC, white. */
static HDC canvas(void) {
    BITMAPINFO info;
    void *bits;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = 48;
    info.bmiHeader.biHeight = -48;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    HDC dc = CreateCompatibleDC(NULL);
    SelectObject(dc, CreateDIBSection(dc, &info, DIB_RGB_COLORS, &bits, NULL, 0));
    PatBlt(dc, 0, 0, 48, 48, WHITENESS);
    return dc;
}

/* The picture's type and size, printed and checked. */
static void describe(const char *what, IPicture *picture, SHORT type, LONG width, LONG height) {
    SHORT got = -2;
    OLE_XSIZE_HIMETRIC w = 0;
    OLE_YSIZE_HIMETRIC h = 0;
    OLE_HANDLE handle = 0;
    IPicture_get_Type(picture, &got);
    IPicture_get_Width(picture, &w);
    IPicture_get_Height(picture, &h);
    IPicture_get_Handle(picture, &handle);
    printf("%s: type %d, %ldx%ld HIMETRIC, %s handle\n", what, got, (long)w, (long)h, handle ? "a" : "no");
    CHECK(got == type && w == width && h == height && (handle != 0) == (type != PICTYPE_NONE), "%s: type, size or handle", what);
}

/* Render the whole picture at (4, 4), 40 x 40 (16 x 16 for the small
 * ones), and check four pixels: top left, top right, bottom left, bottom
 * right of it. */
static void render(const char *what, IPicture *picture, int size, COLORREF tl, COLORREF tr, COLORREF bl, COLORREF br) {
    HDC dc = canvas();
    OLE_XSIZE_HIMETRIC w = 0;
    OLE_YSIZE_HIMETRIC h = 0;
    IPicture_get_Width(picture, &w);
    IPicture_get_Height(picture, &h);
    HRESULT hr = IPicture_Render(picture, dc, 4, 4, size, size, 0, h, w, -h, NULL);
    int q = size / 4;
    COLORREF got[5] = {GetPixel(dc, 4 + q, 4 + q), GetPixel(dc, 4 + size - 1 - q, 4 + q), GetPixel(dc, 4 + q, 4 + size - 1 - q), GetPixel(dc, 4 + size - 1 - q, 4 + size - 1 - q), GetPixel(dc, 2, 2)};
    printf("%s rendered: %#lx; %06lx %06lx / %06lx %06lx, outside %06lx; map mode %d\n", what, (unsigned long)hr, got[0], got[1], got[2], got[3], got[4], GetMapMode(dc));
    CHECK(hr == S_OK && got[0] == tl && got[1] == tr && got[2] == bl && got[3] == br && got[4] == 0xFFFFFF && GetMapMode(dc) == MM_TEXT, "%s: rendered", what);
    DeleteDC(dc);
}

static IPicture *load(const char *what, IStream *stream, BOOL ex, HRESULT expected) {
    IPicture *picture = NULL;
    HRESULT hr = ex ? OleLoadPictureEx(stream, 0, TRUE, &IID_IPicture, 0, 0, 0, (void **)&picture) : OleLoadPicture(stream, 0, TRUE, &IID_IPicture, (void **)&picture);
    printf("%s(%s): %#lx\n", ex ? "OleLoadPictureEx" : "OleLoadPicture", what, (unsigned long)hr);
    CHECK(hr == expected && (picture != NULL) == (hr == S_OK), "%s: loaded", what);
    return picture;
}

static void pictures(void) {
    const COLORREF red = RGB(255, 0, 0), green = RGB(0, 255, 0), blue = RGB(0, 0, 255), white = RGB(255, 255, 255);
    /* A BMP from an HGLOBAL stream. */
    IStream *stream = hglobal_stream(bmp2x2, sizeof bmp2x2);
    IPicture *picture = load("bmp", stream, FALSE, S_OK);
    if (picture) {
        describe("bmp", picture, PICTYPE_BITMAP, 53, 53);
        render("bmp", picture, 40, red, green, blue, white);
        /* IPictureDisp: stdole's description of it. */
        IDispatch *disp = NULL;
        IPicture_QueryInterface(picture, &IID_IPictureDisp, (void **)&disp);
        UINT count = 0;
        ITypeInfo *info = NULL;
        IDispatch_GetTypeInfoCount(disp, &count);
        HRESULT hr = IDispatch_GetTypeInfo(disp, 0, LOCALE_USER_DEFAULT, &info);
        CHECK(count == 1 && hr == S_OK && info, "GetTypeInfo: %u, %#lx", count, (unsigned long)hr);
        if (info) {
            TYPEATTR *attr = NULL;
            ITypeInfo_GetTypeAttr(info, &attr);
            BSTR name = NULL;
            ITypeInfo_GetDocumentation(info, MEMBERID_NIL, &name, NULL, NULL, NULL);
            LPOLESTR width = L"Width";
            DISPID id = -1;
            ITypeInfo_GetIDsOfNames(info, &width, 1, &id);
            printf("IPictureDisp's type: %ls, kind %d, %u functions, %u properties, Width %ld, IID_IPictureDisp %s\n", name ? name : L"?", attr->typekind, attr->cFuncs, attr->cVars, (long)id, IsEqualGUID(&attr->guid, &IID_IPictureDisp) ? "yes" : "no");
            CHECK(attr->typekind == TKIND_DISPATCH && attr->cFuncs == 1 && attr->cVars == 5 && id == DISPID_PICT_WIDTH && IsEqualGUID(&attr->guid, &IID_IPictureDisp), "stdole's Picture");
            SysFreeString(name);
            ITypeInfo_ReleaseTypeAttr(info, attr);
            ITypeInfo_Release(info);
        }
        IDispatch_Release(disp);
        IPicture_Release(picture);
    }
    IStream_Release(stream);

    /* The same after VB6's header, from a stream without Stat. */
    unsigned char framed[8 + sizeof bmp2x2];
    memcpy(framed, "lt\0\0", 4);
    DWORD length = sizeof bmp2x2;
    memcpy(framed + 4, &length, 4);
    memcpy(framed + 8, bmp2x2, sizeof bmp2x2);
    Bytes own = {{&bytes_vtbl}, framed, sizeof framed, 0, 0};
    picture = load("lt header, the program's stream", &own.iface, FALSE, S_OK);
    if (picture) {
        describe("bmp from the program's stream", picture, PICTYPE_BITMAP, 53, 53);
        printf("the program's stream: read %d times, all %lu bytes: %s\n", own.reads, own.size, own.at == own.size ? "yes" : "no");
        CHECK(own.at == own.size, "read to the end");
        IPicture_Release(picture);
    }

    /* A GIF: its first frame. */
    stream = hglobal_stream(gif2x2, sizeof gif2x2);
    picture = load("gif", stream, FALSE, S_OK);
    if (picture) {
        describe("gif", picture, PICTYPE_BITMAP, 53, 53);
        render("gif", picture, 40, RGB(0xFF, 0x1A, 0xE5), 0, white, RGB(0x39, 0x62, 0xFC));
        IPicture_Release(picture);
    }
    IStream_Release(stream);

    /* An icon file. */
    make_icon();
    stream = hglobal_stream(icon2x2, sizeof icon2x2);
    picture = load("ico", stream, FALSE, S_OK);
    if (picture) {
        describe("ico", picture, PICTYPE_ICON, 53, 53);
        render("ico", picture, 16, red, green, blue, white);
        IPicture_Release(picture);
    }
    IStream_Release(stream);

    /* A placeable Windows metafile: its box at 1440 a inch in HIMETRIC,
     * rendered by its own window onto the rectangle. */
    stream = hglobal_stream(wmf_red_quarter, sizeof wmf_red_quarter);
    picture = load("placeable wmf", stream, TRUE, S_OK);
    if (picture) {
        describe("wmf", picture, PICTYPE_METAFILE, 176, 176);
        render("wmf", picture, 40, red, white, white, white);
        IPicture_Release(picture);
    }
    IStream_Release(stream);

    /* An enhanced metafile: its frame's size. */
    make_emf();
    stream = hglobal_stream(emf, sizeof emf);
    picture = load("emf", stream, TRUE, S_OK);
    if (picture) {
        describe("emf", picture, PICTYPE_ENHMETAFILE, 2540, 1270);
        IPicture_Release(picture);
    }
    IStream_Release(stream);

    /* A plain Windows metafile: E_FAIL, as on Windows. */
    stream = hglobal_stream(wmf_plain, sizeof wmf_plain);
    load("plain wmf", stream, TRUE, E_FAIL);
    IStream_Release(stream);
}


/* ── #650: metafiles ─────────────────────────────────────────────────── */

/* What Windows writes for MoveTo(1,1), LineTo(2,2), MoveTo(1,1),
 * Ellipse(0,0,2,2) (Wine's tests' MF_GRAPHICS_BITS). */
static const unsigned char mf_graphics_bits[68] = {
    0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x22, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x14,
    0x02, 0x01, 0x00, 0x01, 0x00, 0x05, 0x00, 0x00, 0x00, 0x13, 0x02, 0x02, 0x00, 0x02, 0x00, 0x05, 0x00, 0x00, 0x00, 0x14, 0x02, 0x01, 0x00,
    0x01, 0x00, 0x07, 0x00, 0x00, 0x00, 0x18, 0x04, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
};

static int records_seen;
static int CALLBACK each_record(HDC dc, HANDLETABLE *table, METARECORD *record, int objects, LPARAM data) {
    (void)data;
    records_seen++;
    return PlayMetaFileRecord(dc, table, record, objects);
}

/* Four pixels of the canvas: the quarters' middles. */
static void quarters(const char *what, HDC dc, COLORREF tl, COLORREF tr, COLORREF bl, COLORREF br) {
    COLORREF got[4] = {GetPixel(dc, 12, 12), GetPixel(dc, 36, 12), GetPixel(dc, 12, 36), GetPixel(dc, 36, 36)};
    printf("%s: %06lx %06lx / %06lx %06lx\n", what, got[0], got[1], got[2], got[3]);
    CHECK(got[0] == tl && got[1] == tr && got[2] == bl && got[3] == br, "%s: pixels", what);
}

static void metafiles(void) {
    const COLORREF red = RGB(255, 0, 0), green = RGB(0, 255, 0), blue = RGB(0, 0, 255), white = RGB(255, 255, 255);
    /* A memory metafile's bytes, as Windows writes them; nothing kept. */
    HDC mdc = CreateMetaFileA(NULL);
    POINT old = {-1, -1};
    MoveToEx(mdc, 1, 1, NULL);
    LineTo(mdc, 2, 2);
    MoveToEx(mdc, 1, 1, &old);
    Ellipse(mdc, 0, 0, 2, 2);
    printf("metafile DC: object type %lu, technology %d, ArcTo %d, GetPixel %06lx, old point %ld,%ld\n", GetObjectType(mdc), GetDeviceCaps(mdc, TECHNOLOGY), ArcTo(mdc, 1, 2, 30, 40, 11, 12, 23, 24), GetPixel(mdc, 1, 1), old.x, old.y);
    CHECK(GetObjectType(mdc) == OBJ_METADC && GetDeviceCaps(mdc, TECHNOLOGY) == DT_METAFILE, "a metafile DC");
    HMETAFILE graphics = CloseMetaFile(mdc);
    unsigned char bits[256];
    UINT size = GetMetaFileBitsEx(graphics, sizeof bits, bits);
    printf("MF_GRAPHICS_BITS: %u bytes, %s\n", size, size == sizeof mf_graphics_bits && !memcmp(bits, mf_graphics_bits, size) ? "the same" : "different");
    CHECK(size == sizeof mf_graphics_bits && !memcmp(bits, mf_graphics_bits, size), "MF_GRAPHICS_BITS");
    DeleteMetaFile(graphics);

    /* Recorded into a file: red, green (FillRect) / white, blue (a
     * region), with the pen of nothing. */
    DeleteFileA("REC.WMF");
    HDC dc = CreateMetaFileA("REC.WMF");
    HBRUSH red_brush = CreateSolidBrush(red), green_brush = CreateSolidBrush(green), blue_brush = CreateSolidBrush(blue);
    SelectObject(dc, red_brush);
    SelectObject(dc, GetStockObject(NULL_PEN));
    Rectangle(dc, 0, 0, 25, 25);
    RECT right = {24, 0, 48, 24};
    FillRect(dc, &right, green_brush);
    HRGN region = CreateRectRgn(24, 24, 48, 48);
    FillRgn(dc, region, blue_brush);
    DeleteObject(region);
    HMETAFILE recorded = CloseMetaFile(dc);
    printf("CloseMetaFile: %s, the DC's type after %lu\n", recorded ? "a metafile" : "none", GetObjectType(dc));
    CHECK(recorded != NULL && GetObjectType(dc) == 0, "CloseMetaFile");
    DeleteMetaFile(recorded);
    HMETAFILE loaded = GetMetaFileA("REC.WMF");
    CHECK(loaded != NULL, "GetMetaFile");
    if (loaded) {
        HDC target = canvas();
        PlayMetaFile(target, loaded);
        quarters("REC.WMF played", target, red, green, white, blue);
        DeleteDC(target);
        target = canvas();
        records_seen = 0;
        EnumMetaFile(target, loaded, each_record, 0);
        printf("EnumMetaFile: %d records\n", records_seen);
        quarters("REC.WMF enumerated", target, red, green, white, blue);
        DeleteDC(target);
        DeleteMetaFile(loaded);
    }
    DeleteObject(red_brush);
    DeleteObject(green_brush);
    DeleteObject(blue_brush);

    /* An enhanced metafile to a Windows one and back. */
    HDC edc = CreateEnhMetaFileA(NULL, NULL, NULL, NULL);
    HBRUSH brush = CreateSolidBrush(red);
    SelectObject(edc, brush);
    Rectangle(edc, 0, 0, 20, 20);
    HENHMETAFILE emf = CloseEnhMetaFile(edc);
    DeleteObject(brush);
    UINT wmf_size = GetWinMetaFileBits(emf, 0, NULL, MM_ANISOTROPIC, NULL);
    BYTE *wmf = (BYTE *)HeapAlloc(GetProcessHeap(), 0, wmf_size ? wmf_size : 1);
    GetWinMetaFileBits(emf, wmf_size, wmf, MM_ANISOTROPIC, NULL);
    HENHMETAFILE back = SetWinMetaFileBits(wmf_size, wmf, NULL, NULL);
    UINT a = GetEnhMetaFileBits(emf, 0, NULL), b = back ? GetEnhMetaFileBits(back, 0, NULL) : 0;
    BYTE *first = (BYTE *)HeapAlloc(GetProcessHeap(), 0, a + 1), *second = (BYTE *)HeapAlloc(GetProcessHeap(), 0, b + 1);
    GetEnhMetaFileBits(emf, a, first);
    if (back)
        GetEnhMetaFileBits(back, b, second);
    printf("GetWinMetaFileBits: %s; SetWinMetaFileBits of it: %s\n", wmf_size > a ? "the EMF and more" : "too small", a == b && !memcmp(first, second, a) ? "the same EMF" : "another EMF");
    CHECK(wmf_size > a && a == b && !memcmp(first, second, a), "EMF to WMF and back");
    /* The Windows metafile draws the rectangle (its window the EMF's
     * frame, mapped onto the canvas's viewport). */
    HMETAFILE as_wmf = SetMetaFileBitsEx(wmf_size, wmf);
    HDC target = canvas();
    SetMapMode(target, MM_ANISOTROPIC);
    SetWindowExtEx(target, 48, 48, NULL);
    SetViewportExtEx(target, 48, 48, NULL);
    PlayMetaFile(target, as_wmf);
    SetMapMode(target, MM_TEXT);
    printf("GetWinMetaFileBits played: %06lx\n", GetPixel(target, 5, 5));
    CHECK(GetPixel(target, 5, 5) == red, "GetWinMetaFileBits played");
    DeleteDC(target);
    DeleteMetaFile(as_wmf);
    HeapFree(GetProcessHeap(), 0, first);
    HeapFree(GetProcessHeap(), 0, second);
    HeapFree(GetProcessHeap(), 0, wmf);
    DeleteEnhMetaFile(emf);
    if (back)
        DeleteEnhMetaFile(back);
}

/* ── #648: saving pictures ───────────────────────────────────────────── */

/* The bytes in a stream, from its start, and how many. */
static ULONG stream_bytes(IStream *stream, unsigned char *out, ULONG max) {
    LARGE_INTEGER zero = {{0, 0}};
    ULONG n = 0;
    IStream_Seek(stream, zero, STREAM_SEEK_SET, NULL);
    IStream_Read(stream, out, max, &n);
    return n;
}

/* SaveAsFile into a new stream: its HRESULT, size and bytes. */
static HRESULT save_as_file(IPicture *picture, BOOL mem_copy, LONG *size, unsigned char *out, ULONG *n) {
    IStream *stream = NULL;
    CreateStreamOnHGlobal(NULL, TRUE, &stream);
    *size = -1;
    HRESULT hr = IPicture_SaveAsFile(picture, stream, mem_copy, size);
    *n = stream_bytes(stream, out, 4096);
    IStream_Release(stream);
    return hr;
}

/* An IPropertyNotifySink of this program's own: the DISPIDs it hears. */
typedef struct Sink {
    IPropertyNotifySink iface;
    LONG refs;
    DISPID heard[8];
    int count;
} Sink;
static HRESULT STDMETHODCALLTYPE sink_qi(IPropertyNotifySink *self, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IPropertyNotifySink)) {
        *out = self;
        ((Sink *)self)->refs++;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE sink_addref(IPropertyNotifySink *self) { return ++((Sink *)self)->refs; }
static ULONG STDMETHODCALLTYPE sink_release(IPropertyNotifySink *self) { return --((Sink *)self)->refs; }
static HRESULT STDMETHODCALLTYPE sink_changed(IPropertyNotifySink *self, DISPID id) {
    Sink *sink = (Sink *)self;
    if (sink->count < 8)
        sink->heard[sink->count++] = id;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE sink_request(IPropertyNotifySink *self, DISPID id) { (void)self; (void)id; return S_OK; }
static IPropertyNotifySinkVtbl sink_vtbl = {sink_qi, sink_addref, sink_release, sink_changed, sink_request};

static void saving(void) {
    unsigned char out[4096];
    ULONG n = 0;
    LONG size = 0;
    /* A loaded GIF, KeepOriginalFormat (fRunmode FALSE): its own bytes.
     * (Its 42 bytes in a GlobalAlloc block: the stream is as long as
     * GlobalSize says, the size asked for, #656.) */
    IStream *stream = hglobal_stream(gif2x2, sizeof gif2x2);
    IPicture *gif = NULL;
    OleLoadPicture(stream, 0, FALSE, &IID_IPicture, (void **)&gif);
    IStream_Release(stream);
    if (!gif) {
        CHECK(0, "the GIF to save");
        return;
    }
    HRESULT hr = save_as_file(gif, TRUE, &size, out, &n);
    printf("SaveAsFile(loaded gif): %#lx, %ld bytes, %s\n", (unsigned long)hr, size, n == sizeof gif2x2 && !memcmp(out, gif2x2, n) ? "the GIF" : "not the GIF");
    CHECK(hr == S_OK && size == sizeof gif2x2 && n == sizeof gif2x2 && !memcmp(out, gif2x2, n), "SaveAsFile of a loaded GIF");
    /* IPersistStream: "lt\0\0", the length, the GIF. */
    IPersistStream *persist = NULL;
    IPicture_QueryInterface(gif, &IID_IPersistStream, (void **)&persist);
    CLSID clsid;
    IPersistStream_GetClassID(persist, &clsid);
    ULARGE_INTEGER max = {{0, 0}};
    IPersistStream_GetSizeMax(persist, &max);
    IStream *saved = NULL;
    CreateStreamOnHGlobal(NULL, TRUE, &saved);
    hr = IPersistStream_Save(persist, saved, TRUE);
    n = stream_bytes(saved, out, sizeof out);
    printf("IPersistStream::Save: %#lx, %lu bytes, lt header %s, GetSizeMax %lu, CLSID_StdPicture %s\n", (unsigned long)hr, n, !memcmp(out, "lt\0\0", 4) && *(DWORD *)(out + 4) == sizeof gif2x2 ? "yes" : "no", max.LowPart, IsEqualCLSID(&clsid, &CLSID_StdPicture) ? "yes" : "no");
    CHECK(hr == S_OK && n == 8 + sizeof gif2x2 && max.LowPart == n && !memcmp(out + 8, gif2x2, sizeof gif2x2), "IPersistStream::Save");
    /* Loaded again from what Save wrote. */
    LARGE_INTEGER zero = {{0, 0}};
    IStream_Seek(saved, zero, STREAM_SEEK_SET, NULL);
    IPicture *again = NULL;
    OleLoadPicture(saved, 0, TRUE, &IID_IPicture, (void **)&again);
    if (again) {
        render("saved gif loaded again", again, 40, RGB(0xFF, 0x1A, 0xE5), 0, RGB(255, 255, 255), RGB(0x39, 0x62, 0xFC));
        IPicture_Release(again);
    }
    IStream_Release(saved);

    /* A sink on the connection point hears PictureChanged. */
    IConnectionPointContainer *container = NULL;
    IConnectionPoint *point = NULL;
    Sink sink = {{&sink_vtbl}, 1, {0}, 0};
    DWORD cookie = 0;
    IPicture_QueryInterface(gif, &IID_IConnectionPointContainer, (void **)&container);
    if (container)
        IConnectionPointContainer_FindConnectionPoint(container, &IID_IPropertyNotifySink, &point);
    if (point)
        IConnectionPoint_Advise(point, (IUnknown *)&sink.iface, &cookie);
    IPicture_PictureChanged(gif);
    printf("PictureChanged: the sink heard %d, DISPID %ld\n", sink.count, sink.count ? (long)sink.heard[0] : -1L);
    CHECK(cookie != 0 && sink.count == 1 && sink.heard[0] == DISPID_PICT_HANDLE, "IPropertyNotifySink::OnChanged");
    if (point) {
        IConnectionPoint_Unadvise(point, cookie);
        IConnectionPoint_Release(point);
    }
    if (container)
        IConnectionPointContainer_Release(container);
    /* Changed: the bitmap as a BMP; no memory copy, nothing. */
    hr = save_as_file(gif, TRUE, &size, out, &n);
    printf("SaveAsFile(changed gif): %#lx, %ld bytes, %c%c\n", (unsigned long)hr, size, out[0], out[1]);
    CHECK(hr == S_OK && size == 70 && out[0] == 'B' && out[1] == 'M', "SaveAsFile of a changed picture");
    hr = save_as_file(gif, FALSE, &size, out, &n);
    printf("SaveAsFile(changed gif, no memory copy): %#lx\n", (unsigned long)hr);
    CHECK(hr == E_FAIL, "SaveAsFile without fSaveMemCopy");
    IPersistStream_Release(persist);
    IPicture_Release(gif);

    /* Made from a handle: a 1 x 1 monochrome bitmap, 66 bytes (Wine's
     * test_load_save_bmp). */
    PICTDESC desc = {sizeof desc, PICTYPE_BITMAP};
    desc.bmp.hbitmap = CreateBitmap(1, 1, 1, 1, NULL);
    IPicture *made = NULL;
    OleCreatePictureIndirect(&desc, &IID_IPicture, TRUE, (void **)&made);
    if (made) {
        hr = save_as_file(made, TRUE, &size, out, &n);
        HRESULT without = save_as_file(made, FALSE, &size, out + 100, &n);
        printf("SaveAsFile(1x1 bitmap): %#lx, %c%c; without a memory copy %#lx\n", (unsigned long)hr, out[0], out[1], (unsigned long)without);
        CHECK(hr == S_OK && out[0] == 'B' && without == E_FAIL, "SaveAsFile of a bitmap made from a handle");
        IPicture_Release(made);
    }
}

/* ── #649: transparency and OleLoadPictureEx ─────────────────────────── */

/* The 2 x 2 GIF as a GIF89a with black (index 0) transparent. */
static unsigned char gif_clear[sizeof gif2x2 + 8];
static void make_gif_clear(void) {
    static const unsigned char control[8] = {0x21, 0xF9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00};
    memcpy(gif_clear, gif2x2, 25);
    gif_clear[4] = '9';
    memcpy(gif_clear + 25, control, 8);
    memcpy(gif_clear + 33, gif2x2 + 25, sizeof gif2x2 - 25);
}

/* An icon file of three images: 2 x 2 red and 4 x 4 green, 32 bits; 4 x 4
 * blue, 16 colours. */
static unsigned char icons3[6 + 3 * 16 + (40 + 16 + 8) + (40 + 64 + 16) + (40 + 64 + 16 + 16)];
static void make_icons3(void) {
    unsigned char *p = icons3;
    memset(icons3, 0, sizeof icons3);
    p[2] = 1;
    p[4] = 3;
    DWORD sizes[3] = {40 + 16 + 8, 40 + 64 + 16, 40 + 64 + 16 + 16}, at = 6 + 3 * 16;
    BYTE dims[3] = {2, 4, 4};
    WORD bits[3] = {32, 32, 4};
    COLORREF colours[3] = {RGB(255, 0, 0), RGB(0, 255, 0), RGB(0, 0, 255)};
    for (int i = 0; i < 3; i++) {
        unsigned char *e = p + 6 + 16 * i;
        e[0] = e[1] = dims[i];
        e[2] = bits[i] == 4 ? 16 : 0;
        e[4] = 1;
        memcpy(e + 6, &bits[i], 2);
        memcpy(e + 8, &sizes[i], 4);
        memcpy(e + 12, &at, 4);
        BITMAPINFOHEADER header = {sizeof header, dims[i], 2 * dims[i], 1, bits[i], BI_RGB, 0, 0, 0, 0, 0};
        memcpy(p + at, &header, 40);
        unsigned char *q = p + at + 40;
        BYTE bgr[4] = {GetBValue(colours[i]), GetGValue(colours[i]), GetRValue(colours[i]), 0xFF};
        if (bits[i] == 32) {
            for (int k = 0; k < dims[i] * dims[i]; k++)
                memcpy(q + 4 * k, bgr, 4);
        } else {
            bgr[3] = 0;
            memcpy(q + 4, bgr, 4); /* colour 1 */
            for (int row = 0; row < 4; row++)
                q[64 + 4 * row] = q[64 + 4 * row + 1] = 0x11;
        }
        at += sizes[i];
    }
}

static void transparency(void) {
    /* Over a yellow background: the transparent pixel (top right) shows
     * it. */
    make_gif_clear();
    IStream *stream = hglobal_stream(gif_clear, sizeof gif_clear);
    IPicture *picture = NULL;
    OleLoadPicture(stream, 0, TRUE, &IID_IPicture, (void **)&picture);
    IStream_Release(stream);
    if (picture) {
        DWORD attributes = 0;
        IPicture_get_Attributes(picture, &attributes);
        HDC dc = canvas();
        HBRUSH yellow = CreateSolidBrush(RGB(255, 255, 0));
        RECT all = {0, 0, 48, 48};
        FillRect(dc, &all, yellow);
        DeleteObject(yellow);
        OLE_XSIZE_HIMETRIC w = 0;
        OLE_YSIZE_HIMETRIC h = 0;
        IPicture_get_Width(picture, &w);
        IPicture_get_Height(picture, &h);
        HRESULT hr = IPicture_Render(picture, dc, 4, 4, 40, 40, 0, h, w, -h, NULL);
        printf("transparent gif: attributes %lu, rendered %#lx: %06lx %06lx / %06lx %06lx\n", attributes, (unsigned long)hr, GetPixel(dc, 14, 14), GetPixel(dc, 34, 14), GetPixel(dc, 14, 34), GetPixel(dc, 34, 34));
        CHECK(attributes == PICTURE_TRANSPARENT && hr == S_OK && GetPixel(dc, 34, 14) == RGB(255, 255, 0) && GetPixel(dc, 14, 14) == RGB(0xFF, 0x1A, 0xE5), "a transparent GIF");
        DeleteDC(dc);
        IPicture_Release(picture);
    }

    /* OleLoadPictureEx: the image nearest the size, of the colours the
     * flags take, made that size. */
    make_icons3();
    struct { int cx, cy; DWORD flags; LONG himetric; COLORREF colour; } cases[] = {
        {4, 4, LP_DEFAULT, 106, RGB(0, 255, 0)},
        {4, 4, LP_VGACOLOR, 106, RGB(0, 0, 255)},
        {2, 2, LP_COLOR, 53, RGB(255, 0, 0)},
        {16, 16, LP_DEFAULT, 423, RGB(0, 255, 0)},
        {2, 2, LP_MONOCHROME, 53, RGB(0, 0, 0)},
    };
    for (unsigned i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        stream = hglobal_stream(icons3, sizeof icons3);
        picture = NULL;
        HRESULT hr = OleLoadPictureEx(stream, 0, TRUE, &IID_IPicture, cases[i].cx, cases[i].cy, cases[i].flags, (void **)&picture);
        IStream_Release(stream);
        OLE_XSIZE_HIMETRIC w = 0;
        COLORREF pixel = CLR_INVALID;
        if (picture) {
            IPicture_get_Width(picture, &w);
            HDC dc = canvas();
            OLE_YSIZE_HIMETRIC h = 0;
            IPicture_get_Height(picture, &h);
            IPicture_Render(picture, dc, 4, 4, 16, 16, 0, h, w, -h, NULL);
            pixel = GetPixel(dc, 12, 12);
            DeleteDC(dc);
            IPicture_Release(picture);
        }
        printf("OleLoadPictureEx(%dx%d, flags %lu): %#lx, width %ld HIMETRIC, colour %06lx\n", cases[i].cx, cases[i].cy, cases[i].flags, (unsigned long)hr, (long)w, pixel);
        CHECK(hr == S_OK && w == cases[i].himetric && pixel == cases[i].colour, "OleLoadPictureEx case %u", i);
    }
}

/* ── #672: streams and lock bytes on an HGLOBAL ──────────────────────── */

static void hglobal_streams(void) {
    LARGE_INTEGER zero = {{0, 0}};
    ULONG n = 0;
    char buffer[32] = {0};

    /* On no HGLOBAL: a moveable block of the stream's own, the program's
     * to free (fDeleteOnRelease FALSE). */
    IStream *stream = NULL;
    HRESULT hr = CreateStreamOnHGlobal(NULL, FALSE, &stream);
    CHECK(hr == S_OK && stream, "CreateStreamOnHGlobal(NULL): %#lx", (unsigned long)hr);
    if (!stream)
        return;
    IStream_Write(stream, "Hello, stream", 13, &n);
    HGLOBAL first = NULL, second = NULL;
    GetHGlobalFromStream(stream, &first);
    GetHGlobalFromStream(stream, &second);
    char *data = GlobalLock(first);
    int same_bytes = data && GlobalSize(first) >= 13 && memcmp(data, "Hello, stream", 13) == 0;
    int moveable = data && (void *)data != (void *)first;
    if (data)
        data[0] = 'J';
    GlobalUnlock(first);
    IStream_Seek(stream, zero, STREAM_SEEK_SET, NULL);
    IStream_Read(stream, buffer, 5, &n);
    printf("GetHGlobalFromStream(NULL's stream): the same handle %s, moveable %s, the stream's bytes %s, the block's written read back: %.5s\n",
           first && first == second ? "yes" : "no", moveable ? "yes" : "no", same_bytes ? "yes" : "no", buffer);
    CHECK(first && first == second && moveable && same_bytes && memcmp(buffer, "Jello", 5) == 0, "a stream on its own HGLOBAL");
    IStream_Release(stream);
    printf("GlobalFree after the stream's Release: %s\n", GlobalFree(first) == NULL ? "freed" : "not a block");

    /* On the program's moveable block: its handle back as the stream
     * grows; a clone shares it; fDeleteOnRelease frees it. */
    HGLOBAL global = GlobalAlloc(GMEM_MOVEABLE, 4);
    data = GlobalLock(global);
    memcpy(data, "abcd", 4);
    GlobalUnlock(global);
    stream = NULL;
    CreateStreamOnHGlobal(global, TRUE, &stream);
    LARGE_INTEGER end = {{0, 0}};
    IStream_Seek(stream, end, STREAM_SEEK_END, NULL);
    IStream_Write(stream, "12345678", 8, &n);
    HGLOBAL after = NULL, cloned = NULL;
    GetHGlobalFromStream(stream, &after);
    IStream *clone = NULL;
    IStream_Clone(stream, &clone);
    if (clone)
        GetHGlobalFromStream(clone, &cloned);
    data = GlobalLock(global);
    int grown = data && GlobalSize(global) >= 12 && memcmp(data, "abcd12345678", 12) == 0;
    GlobalUnlock(global);
    STATSTG stat;
    memset(&stat, 0, sizeof stat);
    IStream_Stat(stream, &stat, STATFLAG_NONAME);
    printf("CreateStreamOnHGlobal(moveable block): grown in it %s, its handle back %s, the clone's %s, size %lu\n",
           grown ? "yes" : "no", after == global ? "yes" : "no", cloned == global ? "yes" : "no", (unsigned long)stat.cbSize.QuadPart);
    CHECK(grown && after == global && cloned == global && stat.cbSize.QuadPart == 12, "a stream on the program's HGLOBAL");
    if (clone)
        IStream_Release(clone);
    IStream_Release(stream);

    /* Lock bytes the same. */
    ILockBytes *bytes = NULL;
    hr = CreateILockBytesOnHGlobal(NULL, FALSE, &bytes);
    CHECK(hr == S_OK && bytes, "CreateILockBytesOnHGlobal(NULL): %#lx", (unsigned long)hr);
    if (!bytes)
        return;
    ULARGE_INTEGER at = {{3, 0}};
    ILockBytes_WriteAt(bytes, at, "zz", 2, &n);
    HGLOBAL lock_first = NULL, lock_second = NULL;
    GetHGlobalFromILockBytes(bytes, &lock_first);
    GetHGlobalFromILockBytes(bytes, &lock_second);
    data = lock_first ? GlobalLock(lock_first) : NULL;
    int lock_bytes = data && GlobalSize(lock_first) >= 5 && memcmp(data + 3, "zz", 2) == 0;
    if (data)
        GlobalUnlock(lock_first);
    printf("GetHGlobalFromILockBytes: the same handle %s, the bytes in it %s\n",
           lock_first && lock_first == lock_second ? "yes" : "no", lock_bytes ? "yes" : "no");
    CHECK(lock_first && lock_first == lock_second && lock_bytes, "lock bytes on an HGLOBAL");
    ILockBytes_Release(bytes);
    GlobalFree(lock_first);
}

/* ── #674: a storage on lock bytes is a compound file ─────────────────── */

static const CLSID doc_class = {0x0a0b0c0d, 0x1111, 0x2222, {1, 2, 3, 4, 5, 6, 7, 8}};

/* Stream `name` of `storage` read whole into `buffer` (at most `size`):
 * the count, or -1. */
static long read_stream(IStorage *storage, const WCHAR *name, char *buffer, ULONG size) {
    IStream *stream = NULL;
    if (IStorage_OpenStream(storage, name, NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, 0, &stream) != S_OK || !stream)
        return -1;
    ULONG n = 0, total = 0;
    while (total < size && IStream_Read(stream, buffer + total, size - total, &n) == S_OK && n)
        total += n;
    IStream_Release(stream);
    return (long)total;
}

/* What OLEPIC writes in a document and checks it holds: "Contents" (16
 * bytes), and in the storage "Objects" a CLSID and "Data" of 5000 bytes
 * (past the mini stream). */
static int holds_document(IStorage *storage, const char *what) {
    static char buffer[6000];
    long contents = read_stream(storage, L"Contents", buffer, sizeof buffer);
    int contents_ok = contents == 16 && memcmp(buffer, "OTW compound doc", 16) == 0;
    IStorage *objects = NULL;
    HRESULT hr = IStorage_OpenStorage(storage, L"Objects", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &objects);
    long data = -1;
    int data_ok = 0, class_ok = 0;
    if (hr == S_OK && objects) {
        data = read_stream(objects, L"Data", buffer, sizeof buffer);
        data_ok = data == 5000;
        for (int i = 0; data_ok && i < 5000; i++)
            data_ok = buffer[i] == (char)(i * 7);
        STATSTG stat;
        memset(&stat, 0, sizeof stat);
        class_ok = IStorage_Stat(objects, &stat, STATFLAG_NONAME) == S_OK && IsEqualCLSID(&stat.clsid, &doc_class);
        IStorage_Release(objects);
    }
    printf("%s: Contents %ld bytes %s, Objects %#lx, Data %ld bytes %s, its class %s\n", what, contents,
           contents_ok ? "right" : "wrong", (unsigned long)hr, data, data_ok ? "right" : "wrong", class_ok ? "right" : "wrong");
    return contents_ok && data_ok && class_ok;
}

static void storages_on_lock_bytes(void) {
    static const BYTE signature[8] = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    ILockBytes *bytes = NULL;
    HRESULT hr = CreateILockBytesOnHGlobal(NULL, TRUE, &bytes);
    CHECK(hr == S_OK && bytes, "CreateILockBytesOnHGlobal: %#lx", (unsigned long)hr);
    if (!bytes)
        return;
    IStorage *storage = NULL;
    hr = StgCreateDocfileOnILockBytes(bytes, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &storage);
    CHECK(hr == S_OK && storage, "StgCreateDocfileOnILockBytes: %#lx", (unsigned long)hr);
    if (!storage) {
        ILockBytes_Release(bytes);
        return;
    }
    IStream *stream = NULL;
    ULONG n = 0;
    IStorage_CreateStream(storage, L"Contents", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
    if (stream) {
        IStream_Write(stream, "OTW compound doc", 16, &n);
        IStream_Release(stream);
    }
    IStorage *objects = NULL;
    IStorage_CreateStorage(storage, L"Objects", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &objects);
    if (objects) {
        WriteClassStg(objects, &doc_class);
        stream = NULL;
        IStorage_CreateStream(objects, L"Data", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
        if (stream) {
            static char data[5000];
            for (int i = 0; i < 5000; i++)
                data[i] = (char)(i * 7);
            IStream_Write(stream, data, sizeof data, &n);
            IStream_Release(stream);
        }
        IStorage_Commit(objects, STGC_DEFAULT);
        IStorage_Release(objects);
    }
    hr = IStorage_Commit(storage, STGC_DEFAULT);
    ULONG refs_added = IStorage_AddRef(storage);
    ULONG refs_left = IStorage_Release(storage);

    HGLOBAL global = NULL;
    GetHGlobalFromILockBytes(bytes, &global);
    SIZE_T size = global ? GlobalSize(global) : 0;
    BYTE *data = global ? GlobalLock(global) : NULL;
    int compound = data && size >= 1536 && size % 512 == 0 && memcmp(data, signature, 8) == 0;
    printf("StgCreateDocfileOnILockBytes + Commit: %#lx, the block %s, AddRef %lu Release %lu\n", (unsigned long)hr,
           compound ? "a compound file" : "not a compound file", refs_added, refs_left);
    CHECK(hr == S_OK && compound && refs_added == 2 && refs_left == 1, "a storage on lock bytes writes a compound file");

    /* The block to a file, opened with StgOpenStorage. */
    int written = 0;
    HANDLE file = CreateFileA("STG.DOC", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file != INVALID_HANDLE_VALUE) {
        DWORD done = 0;
        written = data && WriteFile(file, data, (DWORD)size, &done, NULL) && done == size;
        CloseHandle(file);
    }
    /* And a copy, as one from the clipboard. */
    HGLOBAL copy = GlobalAlloc(GMEM_MOVEABLE, size);
    BYTE *copied = copy ? GlobalLock(copy) : NULL;
    if (copied && data)
        memcpy(copied, data, size);
    if (copy)
        GlobalUnlock(copy);
    if (data)
        GlobalUnlock(global);

    /* The storage holds the lock bytes: the program's Release is not the
     * last until the storage's. */
    ULONG lock_refs = ILockBytes_AddRef(bytes);
    ILockBytes_Release(bytes);
    ULONG last = IStorage_Release(storage);
    ULONG lock_last = ILockBytes_Release(bytes);
    printf("references: the lock bytes %lu with the storage, the storage's last Release %lu, the lock bytes' %lu\n", lock_refs, last,
           lock_last);
    CHECK(lock_refs == 3 && last == 0 && lock_last == 0, "storages count their references");

    WCHAR path[MAX_PATH];
    GetFullPathNameW(L"STG.DOC", MAX_PATH, path, NULL);
    printf("StgIsStorageFile(STG.DOC): %#lx\n", (unsigned long)StgIsStorageFile(path));
    IStorage *opened = NULL;
    hr = StgOpenStorage(path, NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &opened);
    printf("STG.DOC written %s, StgOpenStorage: %#lx\n", written ? "yes" : "no", (unsigned long)hr);
    int file_ok = written && hr == S_OK && opened && holds_document(opened, "STG.DOC");
    CHECK(file_ok, "the block, written to a file, opens with StgOpenStorage");
    if (opened)
        IStorage_Release(opened);

    ILockBytes *again = NULL;
    CreateILockBytesOnHGlobal(copy, TRUE, &again);
    opened = NULL;
    hr = again ? StgOpenStorageOnILockBytes(again, NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &opened) : E_FAIL;
    printf("StgIsStorageILockBytes(a copy): %#lx, StgOpenStorageOnILockBytes: %#lx\n",
           again ? (unsigned long)StgIsStorageILockBytes(again) : 0ul, (unsigned long)hr);
    int copy_ok = hr == S_OK && opened && holds_document(opened, "a copy of the block");
    CHECK(copy_ok, "a copy of the block opens with StgOpenStorageOnILockBytes");
    if (opened)
        IStorage_Release(opened);
    if (again)
        ILockBytes_Release(again);
}

/* Lock bytes of the program's own over a growing buffer. */
typedef struct {
    ILockBytes iface;
    LONG refs;
    BYTE *data;
    ULONG size;
    int writes, reads;
} MyBytes;

static HRESULT STDMETHODCALLTYPE mb_qi(ILockBytes *self, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_ILockBytes)) {
        *out = self;
        ILockBytes_AddRef(self);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE mb_addref(ILockBytes *self) { return (ULONG)InterlockedIncrement(&((MyBytes *)self)->refs); }
static ULONG STDMETHODCALLTYPE mb_release(ILockBytes *self) { return (ULONG)InterlockedDecrement(&((MyBytes *)self)->refs); }
static HRESULT STDMETHODCALLTYPE mb_readat(ILockBytes *self, ULARGE_INTEGER at, void *buffer, ULONG count, ULONG *done) {
    MyBytes *b = (MyBytes *)self;
    ULONG n = 0;
    b->reads++;
    if (at.QuadPart < b->size)
        n = (ULONG)(b->size - at.QuadPart) < count ? (ULONG)(b->size - at.QuadPart) : count;
    memcpy(buffer, b->data + at.QuadPart, n);
    if (done)
        *done = n;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE mb_setsize(ILockBytes *self, ULARGE_INTEGER size) {
    MyBytes *b = (MyBytes *)self;
    BYTE *grown = realloc(b->data, size.QuadPart ? (size_t)size.QuadPart : 1);
    if (!grown)
        return STG_E_MEDIUMFULL;
    if (size.QuadPart > b->size)
        memset(grown + b->size, 0, (size_t)(size.QuadPart - b->size));
    b->data = grown;
    b->size = (ULONG)size.QuadPart;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE mb_writeat(ILockBytes *self, ULARGE_INTEGER at, const void *buffer, ULONG count, ULONG *done) {
    MyBytes *b = (MyBytes *)self;
    b->writes++;
    if (at.QuadPart + count > b->size) {
        ULARGE_INTEGER size;
        size.QuadPart = at.QuadPart + count;
        if (mb_setsize(self, size) != S_OK)
            return STG_E_MEDIUMFULL;
    }
    memcpy(b->data + at.QuadPart, buffer, count);
    if (done)
        *done = count;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE mb_flush(ILockBytes *self) { return S_OK; }
static HRESULT STDMETHODCALLTYPE mb_lock(ILockBytes *self, ULARGE_INTEGER at, ULARGE_INTEGER count, DWORD type) { return S_OK; }
static HRESULT STDMETHODCALLTYPE mb_stat(ILockBytes *self, STATSTG *stat, DWORD flag) {
    memset(stat, 0, sizeof *stat);
    stat->type = STGTY_LOCKBYTES;
    stat->cbSize.QuadPart = ((MyBytes *)self)->size;
    return S_OK;
}
static ILockBytesVtbl my_bytes_vtbl = {mb_qi, mb_addref, mb_release, mb_readat, mb_writeat, mb_flush, mb_setsize, mb_lock, mb_lock, mb_stat};

static void storage_on_own_lock_bytes(void) {
    static const BYTE signature[8] = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    MyBytes bytes = {{&my_bytes_vtbl}, 1, NULL, 0, 0, 0};
    IStorage *storage = NULL;
    HRESULT hr = StgCreateDocfileOnILockBytes(&bytes.iface, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &storage);
    LONG held = bytes.refs;
    if (storage) {
        IStream *stream = NULL;
        ULONG n = 0;
        IStorage_CreateStream(storage, L"Contents", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
        if (stream) {
            IStream_Write(stream, "OTW compound doc", 16, &n);
            IStream_Release(stream);
        }
        IStorage_Commit(storage, STGC_DEFAULT);
        IStorage_Release(storage);
    }
    int compound = bytes.size >= 1536 && memcmp(bytes.data, signature, 8) == 0;
    printf("StgCreateDocfileOnILockBytes(the program's): %#lx, written through WriteAt %s, a compound file %s, held %s, let go %s\n",
           (unsigned long)hr, bytes.writes ? "yes" : "no", compound ? "yes" : "no", held > 1 ? "yes" : "no", bytes.refs == 1 ? "yes" : "no");
    CHECK(hr == S_OK && bytes.writes && compound && held > 1 && bytes.refs == 1, "a storage on the program's lock bytes");
    storage = NULL;
    hr = StgOpenStorageOnILockBytes(&bytes.iface, NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &storage);
    char buffer[32] = {0};
    long got = storage ? read_stream(storage, L"Contents", buffer, sizeof buffer) : -1;
    printf("StgOpenStorageOnILockBytes(the program's): %#lx, read through ReadAt %s, Contents %ld bytes %s\n", (unsigned long)hr,
           bytes.reads ? "yes" : "no", got, got == 16 && memcmp(buffer, "OTW compound doc", 16) == 0 ? "right" : "wrong");
    CHECK(hr == S_OK && bytes.reads && got == 16 && memcmp(buffer, "OTW compound doc", 16) == 0, "a storage opened on the program's lock bytes");
    if (storage)
        IStorage_Release(storage);
    free(bytes.data);
}

/* ── #684: elements enumerated, names as Windows compares them, state
 * bits and times kept, elements moved, a sub-storage reverted ───────── */

static const FILETIME made_at = {0x2C5DE000, 0x01BC1A8E};   /* 1997 */
static const FILETIME changed_at = {0x6F0A4800, 0x01CCF5B0}; /* 2012 */

/* Each element of `storage` as "name:type:size" (a storage's size its
 * state bits, its times and CLSID checked against Objects'), in the order
 * the enumerator gives them, into `out`. */
static void list_elements(IStorage *storage, char *out, size_t size, int *objects_ok) {
    IEnumSTATSTG *elements = NULL;
    out[0] = 0;
    if (IStorage_EnumElements(storage, 0, NULL, 0, &elements) != S_OK || !elements) {
        snprintf(out, size, "(EnumElements failed)");
        return;
    }
    STATSTG stat;
    ULONG got = 0;
    while (IEnumSTATSTG_Next(elements, 1, &stat, &got) == S_OK && got == 1) {
        char name[64];
        WideCharToMultiByte(CP_ACP, 0, stat.pwcsName, -1, name, sizeof name, NULL, NULL);
        size_t used = strlen(out);
        snprintf(out + used, size - used, "%s%s:%lu:%lu", used ? " " : "", name, stat.type,
                 stat.type == STGTY_STREAM ? stat.cbSize.LowPart : stat.grfStateBits);
        if (objects_ok && lstrcmpW(stat.pwcsName, L"Objects") == 0)
            *objects_ok = IsEqualCLSID(&stat.clsid, &doc_class) && CompareFileTime(&stat.ctime, &made_at) == 0 &&
                          CompareFileTime(&stat.mtime, &changed_at) == 0;
        CoTaskMemFree(stat.pwcsName);
    }
    IEnumSTATSTG_Release(elements);
}

static void storage_elements(void) {
    WCHAR path[MAX_PATH];
    GetFullPathNameW(L"ELEM.DOC", MAX_PATH, path, NULL);
    IStorage *root = NULL;
    HRESULT hr = StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &root);
    CHECK(hr == S_OK && root, "StgCreateDocfile(ELEM.DOC): %#lx", (unsigned long)hr);
    if (!root)
        return;
    IStream *stream = NULL;
    ULONG n = 0;
    static char data[5000];
    for (int i = 0; i < 5000; i++)
        data[i] = (char)(i * 7);
    IStorage_CreateStream(root, L"Contents", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
    if (stream) {
        IStream_Write(stream, "OTW compound doc", 16, &n);
        IStream_Release(stream);
    }
    stream = NULL;
    IStorage_CreateStream(root, L"Zeta", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
    if (stream) {
        IStream_Write(stream, data, sizeof data, &n);
        IStream_Release(stream);
    }
    IStorage *objects = NULL;
    IStorage_CreateStorage(root, L"Objects", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &objects);
    STATSTG stat;
    memset(&stat, 0, sizeof stat);
    if (objects) {
        IStorage_Stat(objects, &stat, STATFLAG_NONAME);
        WriteClassStg(objects, &doc_class);
        IStorage_SetStateBits(objects, 0x5A5A0001, 0xFFFFFFFF);
        IStorage_Release(objects);
    }
    printf("a new storage's times: %s\n", stat.ctime.dwHighDateTime && CompareFileTime(&stat.ctime, &stat.mtime) == 0 ? "now" : "none");
    hr = IStorage_SetElementTimes(root, L"OBJECTS", &made_at, NULL, &changed_at);
    printf("SetElementTimes(OBJECTS): %#lx\n", (unsigned long)hr);
    CHECK(hr == S_OK, "SetElementTimes");

    /* Names as Windows compares them: upper case. */
    char buffer[32] = {0};
    long got = read_stream(root, L"CONTENTS", buffer, sizeof buffer);
    stream = NULL;
    HRESULT again = IStorage_CreateStream(root, L"contents", STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
    printf("OpenStream(CONTENTS): %ld bytes; CreateStream(contents): %#lx\n", got, (unsigned long)again);
    CHECK(got == 16 && again == STG_E_FILEALREADYEXISTS, "names found in any case");

    char listing[512];
    int objects_ok = 0;
    list_elements(root, listing, sizeof listing, &objects_ok);
    printf("EnumElements: %s; Objects' class and times %s\n", listing, objects_ok ? "right" : "wrong");
    CHECK(strcmp(listing, "Zeta:2:5000 Objects:1:1515847681 Contents:2:16") == 0 && objects_ok, "EnumElements");

    /* Next of several, Skip, Reset, Clone. */
    IEnumSTATSTG *elements = NULL, *clone = NULL;
    STATSTG three[3];
    ULONG fetched = 0;
    HRESULT many = E_FAIL, skip = E_FAIL, next = E_FAIL;
    IStorage_EnumElements(root, 0, NULL, 0, &elements);
    if (elements) {
        many = IEnumSTATSTG_Next(elements, 3, three, &fetched);
        for (ULONG i = 0; i < fetched; i++)
            CoTaskMemFree(three[i].pwcsName);
        IEnumSTATSTG_Reset(elements);
        skip = IEnumSTATSTG_Skip(elements, 1);
        IEnumSTATSTG_Clone(elements, &clone);
        IEnumSTATSTG_Release(elements);
    }
    ULONG after = 0;
    if (clone) {
        next = IEnumSTATSTG_Next(clone, 3, three, &after);
        for (ULONG i = 0; i < after; i++)
            CoTaskMemFree(three[i].pwcsName);
        IEnumSTATSTG_Release(clone);
    }
    printf("Next(3): %#lx, %lu; Skip(1): %#lx; the clone's Next(3): %#lx, %lu, first %s\n", (unsigned long)many, fetched,
           (unsigned long)skip, (unsigned long)next, after, after && three[0].type == STGTY_STORAGE ? "Objects" : "?");
    CHECK(many == S_OK && fetched == 3 && skip == S_OK && next == S_FALSE && after == 2, "Next, Skip, Clone");

    /* Rename, move, copy, destroy. */
    IStorage *archive = NULL;
    IStorage_CreateStorage(root, L"Archive", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &archive);
    HRESULT renamed = IStorage_RenameElement(root, L"zeta", L"Renamed");
    HRESULT moved = archive ? IStorage_MoveElementTo(root, L"Renamed", archive, L"Moved", STGMOVE_MOVE) : E_FAIL;
    HRESULT copied = archive ? IStorage_MoveElementTo(root, L"Contents", archive, L"Contents copy", STGMOVE_COPY) : E_FAIL;
    HRESULT taken = archive ? IStorage_MoveElementTo(root, L"Contents", archive, L"MOVED", STGMOVE_MOVE) : E_FAIL;
    stream = NULL;
    IStorage_CreateStream(root, L"Scratch", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
    if (stream)
        IStream_Release(stream);
    HRESULT destroyed = IStorage_DestroyElement(root, L"SCRATCH");
    printf("RenameElement: %#lx, MoveElementTo: %#lx, copied: %#lx, onto a name taken: %#lx, DestroyElement: %#lx\n",
           (unsigned long)renamed, (unsigned long)moved, (unsigned long)copied, (unsigned long)taken, (unsigned long)destroyed);
    CHECK(renamed == S_OK && moved == S_OK && copied == S_OK && taken == STG_E_FILEALREADYEXISTS && destroyed == S_OK,
          "rename, move, copy, destroy");
    if (archive) {
        list_elements(archive, listing, sizeof listing, NULL);
        printf("Archive: %s\n", listing);
        CHECK(strcmp(listing, "Moved:2:5000 Contents copy:2:16") == 0, "Archive's elements");
        IStorage_Release(archive);
    }
    IStorage_SetStateBits(root, 0x80, 0xFF);
    hr = IStorage_Commit(root, STGC_DEFAULT);
    ULONG last = IStorage_Release(root);
    printf("Commit: %#lx, Release %lu\n", (unsigned long)hr, last);

    /* Opened again: what was kept; a sub-storage after its root's last
     * Release answers STG_E_REVERTED. */
    root = NULL;
    hr = StgOpenStorage(path, NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &root);
    if (!root) {
        CHECK(0, "StgOpenStorage(ELEM.DOC): %#lx", (unsigned long)hr);
        return;
    }
    objects_ok = 0;
    list_elements(root, listing, sizeof listing, &objects_ok);
    memset(&stat, 0, sizeof stat);
    IStorage_Stat(root, &stat, STATFLAG_NONAME);
    printf("ELEM.DOC opened: %s; Objects' class and times %s; the root's state bits %#lx\n", listing, objects_ok ? "right" : "wrong",
           stat.grfStateBits);
    CHECK(strcmp(listing, "Archive:1:0 Objects:1:1515847681 Contents:2:16") == 0 && objects_ok && stat.grfStateBits == 0x80,
          "kept in the file");
    objects = NULL;
    IStorage_OpenStorage(root, L"objects", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &objects);
    IStorage_Release(root);
    HRESULT reverted = objects ? IStorage_Stat(objects, &stat, STATFLAG_NONAME) : E_FAIL;
    printf("a sub-storage after its root's Release: %#lx\n", (unsigned long)reverted);
    CHECK(reverted == STG_E_REVERTED, "reverted");
    if (objects)
        IStorage_Release(objects);
}

/* ── #687: CopyTo and MoveElementTo into the program's own IStorage,
 * elements reverted when destroyed, replaced or reverted, a storage's
 * modification time following its elements, a file root's own times ── */

/* An IStorage of the program's own: elements in memory (streams written
 * through IStream objects of its own), or, as an OLE container's wrapper,
 * each call passed on to the storage it wraps. Calls counted by slot. */
typedef struct MyStorage MyStorage;
typedef struct {
    WCHAR name[32];
    BYTE *data;
    ULONG size;
    MyStorage *storage;
} MyElement;
struct MyStorage {
    IStorage iface;
    LONG refs;
    IStorage *inner;
    CLSID clsid;
    MyElement elements[8];
    int count;
    int calls[18];
};
typedef struct {
    IStream iface;
    LONG refs;
    MyElement *element;
} MyStream;

static MyStorage *my_storage(IStorage *inner);

static MyElement *my_find(MyStorage *s, const WCHAR *name) {
    for (int i = 0; i < s->count; i++)
        if (lstrcmpW(s->elements[i].name, name) == 0)
            return &s->elements[i];
    return NULL;
}

static HRESULT STDMETHODCALLTYPE ms_qi(IStream *self, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IStream)) {
        *out = self;
        IStream_AddRef(self);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE ms_addref(IStream *self) { return (ULONG)++((MyStream *)self)->refs; }
static ULONG STDMETHODCALLTYPE ms_release(IStream *self) {
    MyStream *m = (MyStream *)self;
    ULONG left = (ULONG)--m->refs;
    if (!left)
        free(m);
    return left;
}
static HRESULT STDMETHODCALLTYPE ms_read(IStream *s, void *p, ULONG n, ULONG *r) { (void)s; (void)p; (void)n; (void)r; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE ms_write(IStream *self, const void *bytes, ULONG n, ULONG *written) {
    MyElement *e = ((MyStream *)self)->element;
    BYTE *grown = realloc(e->data, e->size + n + 1);
    if (!grown)
        return STG_E_MEDIUMFULL;
    memcpy(grown + e->size, bytes, n);
    e->data = grown;
    e->size += n;
    if (written)
        *written = n;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE ms_setsize(IStream *s, ULARGE_INTEGER n) { (void)s; (void)n; return S_OK; }
static IStreamVtbl my_stream_vtbl = {ms_qi, ms_addref, ms_release, ms_read, ms_write, bytes_seek, ms_setsize, bytes_copy, bytes_commit, bytes_revert, bytes_lock, bytes_lock, bytes_stat, bytes_clone};

#define MY(self) ((MyStorage *)(self))
static HRESULT STDMETHODCALLTYPE my_qi(IStorage *self, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IStorage)) {
        *out = self;
        IStorage_AddRef(self);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE my_addref(IStorage *self) { return (ULONG)++MY(self)->refs; }
static ULONG STDMETHODCALLTYPE my_release(IStorage *self) {
    MY(self)->calls[2]++;
    return (ULONG)--MY(self)->refs;
}
static HRESULT STDMETHODCALLTYPE my_create_stream(IStorage *self, LPCOLESTR name, DWORD mode, DWORD r1, DWORD r2, IStream **out) {
    MyStorage *s = MY(self);
    s->calls[3]++;
    if (s->inner)
        return IStorage_CreateStream(s->inner, name, mode, r1, r2, out);
    *out = NULL;
    MyElement *e = my_find(s, name);
    if (e && !(mode & STGM_CREATE))
        return STG_E_FILEALREADYEXISTS;
    if (!e) {
        if (s->count == 8)
            return STG_E_INSUFFICIENTMEMORY;
        e = &s->elements[s->count++];
        lstrcpynW(e->name, name, 32);
    }
    free(e->data);
    e->data = NULL;
    e->size = 0;
    e->storage = NULL;
    MyStream *m = calloc(1, sizeof *m);
    m->iface.lpVtbl = &my_stream_vtbl;
    m->refs = 1;
    m->element = e;
    *out = &m->iface;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE my_open_stream(IStorage *self, LPCOLESTR name, void *r1, DWORD mode, DWORD r2, IStream **out) {
    MY(self)->calls[4]++;
    (void)name; (void)r1; (void)mode; (void)r2;
    *out = NULL;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE my_create_storage(IStorage *self, LPCOLESTR name, DWORD mode, DWORD r1, DWORD r2, IStorage **out) {
    MyStorage *s = MY(self);
    s->calls[5]++;
    if (s->inner)
        return IStorage_CreateStorage(s->inner, name, mode, r1, r2, out);
    *out = NULL;
    MyElement *e = my_find(s, name);
    if (e && !(mode & STGM_CREATE))
        return STG_E_FILEALREADYEXISTS;
    if (!e) {
        if (s->count == 8)
            return STG_E_INSUFFICIENTMEMORY;
        e = &s->elements[s->count++];
        lstrcpynW(e->name, name, 32);
    }
    e->storage = my_storage(NULL);
    e->storage->refs++;
    *out = &e->storage->iface;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE my_open_storage(IStorage *self, LPCOLESTR name, IStorage *priority, DWORD mode, SNB exclude, DWORD r, IStorage **out) {
    MyStorage *s = MY(self);
    s->calls[6]++;
    if (s->inner)
        return IStorage_OpenStorage(s->inner, name, priority, mode, exclude, r, out);
    MyElement *e = my_find(s, name);
    *out = NULL;
    if (!e || !e->storage)
        return STG_E_FILENOTFOUND;
    e->storage->refs++;
    *out = &e->storage->iface;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE my_copy_to(IStorage *self, DWORD n, const IID *iids, SNB exclude, IStorage *dest) {
    MY(self)->calls[7]++;
    (void)n; (void)iids; (void)exclude; (void)dest;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE my_move_to(IStorage *self, LPCOLESTR name, IStorage *dest, LPCOLESTR new_name, DWORD flags) {
    MY(self)->calls[8]++;
    (void)name; (void)dest; (void)new_name; (void)flags;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE my_commit(IStorage *self, DWORD flags) { MY(self)->calls[9]++; (void)flags; return S_OK; }
static HRESULT STDMETHODCALLTYPE my_revert(IStorage *self) { MY(self)->calls[10]++; return S_OK; }
static HRESULT STDMETHODCALLTYPE my_enum(IStorage *self, DWORD r1, void *r2, DWORD r3, IEnumSTATSTG **out) {
    MY(self)->calls[11]++;
    (void)r1; (void)r2; (void)r3;
    *out = NULL;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE my_destroy(IStorage *self, LPCOLESTR name) { MY(self)->calls[12]++; (void)name; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE my_rename(IStorage *self, LPCOLESTR a, LPCOLESTR b) { MY(self)->calls[13]++; (void)a; (void)b; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE my_times(IStorage *self, LPCOLESTR name, const FILETIME *c, const FILETIME *a, const FILETIME *m) {
    MY(self)->calls[14]++;
    (void)name; (void)c; (void)a; (void)m;
    return E_NOTIMPL;
}
static HRESULT STDMETHODCALLTYPE my_set_class(IStorage *self, REFCLSID clsid) {
    MyStorage *s = MY(self);
    s->calls[15]++;
    s->clsid = *clsid;
    return s->inner ? IStorage_SetClass(s->inner, clsid) : S_OK;
}
static HRESULT STDMETHODCALLTYPE my_state_bits(IStorage *self, DWORD bits, DWORD mask) {
    MyStorage *s = MY(self);
    s->calls[16]++;
    return s->inner ? IStorage_SetStateBits(s->inner, bits, mask) : S_OK;
}
static HRESULT STDMETHODCALLTYPE my_stat(IStorage *self, STATSTG *stat, DWORD flag) { MY(self)->calls[17]++; (void)stat; (void)flag; return E_NOTIMPL; }
static IStorageVtbl my_storage_vtbl = {my_qi, my_addref, my_release, my_create_stream, my_open_stream, my_create_storage,
                                       my_open_storage, my_copy_to, my_move_to, my_commit, my_revert, my_enum, my_destroy,
                                       my_rename, my_times, my_set_class, my_state_bits, my_stat};

static MyStorage *my_storage(IStorage *inner) {
    MyStorage *s = calloc(1, sizeof *s);
    s->iface.lpVtbl = &my_storage_vtbl;
    s->refs = 1;
    s->inner = inner;
    return s;
}

/* Whether stream `name` of the program's storage holds `size` bytes of
 * `bytes`. */
static int my_holds(MyStorage *s, const WCHAR *name, const void *bytes, ULONG size) {
    MyElement *e = my_find(s, name);
    return e && !e->storage && e->size == size && memcmp(e->data, bytes, size) == 0;
}

/* A stream `name` made in `storage` with `bytes`. */
static void put_stream(IStorage *storage, const WCHAR *name, const void *bytes, ULONG size) {
    IStream *stream = NULL;
    ULONG n = 0;
    IStorage_CreateStream(storage, name, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
    if (stream) {
        IStream_Write(stream, bytes, size, &n);
        IStream_Release(stream);
    }
}

static void foreign_storages(void) {
    static char data[5000];
    for (int i = 0; i < 5000; i++)
        data[i] = (char)(i * 7);
    WCHAR path[MAX_PATH];
    GetFullPathNameW(L"COPY.DOC", MAX_PATH, path, NULL);
    IStorage *doc = NULL;
    HRESULT hr = StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &doc);
    CHECK(hr == S_OK && doc, "StgCreateDocfile(COPY.DOC): %#lx", (unsigned long)hr);
    if (!doc)
        return;
    put_stream(doc, L"Contents", "OTW compound doc", 16);
    put_stream(doc, L"Big", data, sizeof data);
    IStorage *objects = NULL;
    IStorage_CreateStorage(doc, L"Objects", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &objects);
    if (objects) {
        WriteClassStg(objects, &doc_class);
        put_stream(objects, L"Data", data, sizeof data);
        IStorage_Release(objects);
    }

    /* CopyTo into the program's storage: through its CreateStream,
     * CreateStorage, SetClass and the streams' Write. */
    MyStorage *mine = my_storage(NULL);
    hr = IStorage_CopyTo(doc, 0, NULL, NULL, &mine->iface);
    MyElement *copied = my_find(mine, L"Objects");
    int copy_ok = my_holds(mine, L"Big", data, sizeof data) && my_holds(mine, L"Contents", "OTW compound doc", 16) && copied &&
                  copied->storage && IsEqualCLSID(&copied->storage->clsid, &doc_class) &&
                  my_holds(copied->storage, L"Data", data, sizeof data);
    printf("CopyTo(the program's storage): %#lx; CreateStream %d, CreateStorage %d, SetClass %d; what it holds %s, references %ld\n",
           (unsigned long)hr, mine->calls[3] + (copied && copied->storage ? copied->storage->calls[3] : 0), mine->calls[5],
           mine->calls[15] + (copied && copied->storage ? copied->storage->calls[15] : 0), copy_ok ? "right" : "wrong",
           copied && copied->storage ? copied->storage->refs : -1);
    CHECK(hr == S_OK && copy_ok, "CopyTo into the program's storage");

    /* MoveElementTo into it: a stream moved goes from here; onto a name
     * it holds its answer; a storage copied. */
    HRESULT moved = IStorage_MoveElementTo(doc, L"Big", &mine->iface, L"Moved", STGMOVE_MOVE);
    char buffer[32];
    long left = read_stream(doc, L"Big", buffer, sizeof buffer);
    HRESULT taken = IStorage_MoveElementTo(doc, L"Contents", &mine->iface, L"Contents", STGMOVE_MOVE);
    HRESULT copy = IStorage_MoveElementTo(doc, L"Objects", &mine->iface, L"Copy", STGMOVE_COPY);
    MyElement *copy_of = my_find(mine, L"Copy");
    printf("MoveElementTo(the program's storage): %#lx, Moved %s, Big here %ld; onto a name it holds %#lx; a storage copied %#lx, %s\n",
           (unsigned long)moved, my_holds(mine, L"Moved", data, sizeof data) ? "right" : "wrong", left, (unsigned long)taken,
           (unsigned long)copy, copy_of && copy_of->storage && my_holds(copy_of->storage, L"Data", data, sizeof data) ? "right" : "wrong");
    CHECK(moved == S_OK && left == -1 && taken == STG_E_FILEALREADYEXISTS && copy == S_OK && copy_of && copy_of->storage,
          "MoveElementTo into the program's storage");

    /* An OLE container's wrapper of another storage: the copy goes
     * through it into that one. */
    IStorage *inner = NULL;
    StgCreateDocfile(NULL, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE | STGM_DELETEONRELEASE, 0, &inner);
    MyStorage *wrapper = my_storage(inner);
    hr = inner ? IStorage_CopyTo(doc, 0, NULL, NULL, &wrapper->iface) : E_FAIL;
    printf("CopyTo(a wrapper of a storage): %#lx, through it %s\n", (unsigned long)hr, wrapper->calls[3] && wrapper->calls[5] ? "yes" : "no");
    CHECK(hr == S_OK && inner && holds_document(inner, "the wrapped storage"), "CopyTo through a wrapper");
    if (inner)
        IStorage_Release(inner);

    /* Open elements destroyed or replaced: reverted. */
    IStream *temp = NULL, *in = NULL;
    IStorage *box = NULL;
    ULONG n = 0;
    IStorage_CreateStream(doc, L"Temp", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &temp);
    IStorage_CreateStorage(doc, L"Box", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &box);
    if (box)
        IStorage_CreateStream(box, L"In", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &in);
    HRESULT destroyed = IStorage_DestroyElement(doc, L"Temp");
    HRESULT write = temp ? IStream_Write(temp, "x", 1, &n) : E_FAIL;
    IStorage *again = NULL;
    IStorage_CreateStorage(doc, L"Box", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &again);
    STATSTG stat;
    HRESULT box_stat = box ? IStorage_Stat(box, &stat, STATFLAG_NONAME) : E_FAIL;
    HRESULT in_write = in ? IStream_Write(in, "x", 1, &n) : E_FAIL;
    HRESULT again_stat = again ? IStorage_Stat(again, &stat, STATFLAG_NONAME) : E_FAIL;
    printf("destroyed %#lx: its open stream %#lx; replaced: its open storage %#lx, a stream in it %#lx, the new one %#lx\n",
           (unsigned long)destroyed, (unsigned long)write, (unsigned long)box_stat, (unsigned long)in_write, (unsigned long)again_stat);
    CHECK(destroyed == S_OK && write == STG_E_REVERTED && box_stat == STG_E_REVERTED && in_write == STG_E_REVERTED && again_stat == S_OK,
          "open elements reverted");
    if (temp)
        IStream_Release(temp);
    if (in)
        IStream_Release(in);
    if (box)
        IStorage_Release(box);

    /* A storage's modification time follows its elements. */
    IStorage_SetElementTimes(doc, L"Box", NULL, NULL, &changed_at);
    if (again) {
        put_stream(again, L"New", "new", 3);
        IStorage_Release(again);
    }
    IEnumSTATSTG *elements = NULL;
    FILETIME box_time = {0, 0};
    if (IStorage_EnumElements(doc, 0, NULL, 0, &elements) == S_OK && elements) {
        while (IEnumSTATSTG_Next(elements, 1, &stat, NULL) == S_OK) {
            if (lstrcmpW(stat.pwcsName, L"Box") == 0)
                box_time = stat.mtime;
            CoTaskMemFree(stat.pwcsName);
        }
        IEnumSTATSTG_Release(elements);
    }
    printf("a storage's modification time after a stream made in it: %s\n", CompareFileTime(&box_time, &changed_at) > 0 ? "later" : "the same");
    CHECK(CompareFileTime(&box_time, &changed_at) > 0, "modification time");

    /* A root storage on a file: the file's own times. */
    IStorage_Commit(doc, STGC_DEFAULT);
    memset(&stat, 0, sizeof stat);
    IStorage_Stat(doc, &stat, STATFLAG_NONAME);
    WIN32_FILE_ATTRIBUTE_DATA file;
    int same = GetFileAttributesExW(path, GetFileExInfoStandard, &file) && CompareFileTime(&stat.mtime, &file.ftLastWriteTime) == 0 &&
               CompareFileTime(&stat.ctime, &file.ftCreationTime) == 0;
    printf("a file's root storage's times: %s\n", same ? "the file's" : "not the file's");
    CHECK(same, "a root storage's times");
    IStorage_Release(doc);

    /* A transacted root's Revert: what is open in it reverted. */
    GetFullPathNameW(L"TRANS.DOC", MAX_PATH, path, NULL);
    IStorage *trans = NULL;
    StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE | STGM_TRANSACTED, 0, &trans);
    if (!trans) {
        CHECK(0, "StgCreateDocfile(TRANS.DOC)");
        return;
    }
    put_stream(trans, L"Kept", "kept", 4);
    IStorage_Commit(trans, STGC_DEFAULT);
    IStream *kept = NULL, *dropped = NULL;
    IStorage_OpenStream(trans, L"Kept", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, 0, &kept);
    IStorage_CreateStream(trans, L"Dropped", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &dropped);
    HRESULT reverted = IStorage_Revert(trans);
    HRESULT kept_read = kept ? IStream_Read(kept, buffer, 4, &n) : E_FAIL;
    HRESULT dropped_write = dropped ? IStream_Write(dropped, "x", 1, &n) : E_FAIL;
    long kept_again = read_stream(trans, L"Kept", buffer, sizeof buffer);
    long dropped_again = read_stream(trans, L"Dropped", buffer, sizeof buffer);
    printf("Revert: %#lx; open streams %#lx, %#lx; opened again: Kept %ld bytes, Dropped %ld\n", (unsigned long)reverted,
           (unsigned long)kept_read, (unsigned long)dropped_write, kept_again, dropped_again);
    CHECK(reverted == S_OK && kept_read == STG_E_REVERTED && dropped_write == STG_E_REVERTED && kept_again == 4 && dropped_again == -1,
          "Revert");
    if (kept)
        IStream_Release(kept);
    if (dropped)
        IStream_Release(dropped);
    IStorage_Release(trans);
}

/* ── File times as a drive keeps them (#721, #738) ─────────────────── */

/* Which time: as Windows' FAT driver keeps them, the write time rounded
 * up to 2 s, the creation time down to 10 ms, the access time's day
 * (NTFS keeps each to the 100 ns). */
enum { WRITE_TIME, CREATION_TIME, ACCESS_TIME };

static ULONGLONG ticks(const FILETIME *t) {
    return (ULONGLONG)t->dwHighDateTime << 32 | t->dwLowDateTime;
}

/* "as set", "as FAT keeps it" or "not as set". */
static const char *kept_as(const FILETIME *got, const FILETIME *set, int which) {
    ULONGLONG unit = which == WRITE_TIME ? 20000000ULL : which == CREATION_TIME ? 100000ULL : 864000000000ULL;
    ULONGLONG fat = which == WRITE_TIME ? (ticks(set) + unit - 1) / unit * unit : ticks(set) / unit * unit;
    if (ticks(got) == ticks(set))
        return "as set";
    if (ticks(got) == fat)
        return "as FAT keeps it";
    return "not as set";
}

static int kept_ok(const char *how) {
    return strcmp(how, "not as set") != 0;
}

/* ── #720: an element open from a storage not opened, renamed or moved
 * again; #721: SetElementTimes(NULL) on a file's root sets its times ── */

static const FILETIME read_at = {0x40000000, 0x01CD0000}; /* 2012 */

static void open_elements(void) {
    WCHAR path[MAX_PATH];
    GetFullPathNameW(L"OPEN.DOC", MAX_PATH, path, NULL);
    IStorage *doc = NULL, *dest = NULL;
    StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &doc);
    StgCreateDocfile(NULL, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE | STGM_DELETEONRELEASE, 0, &dest);
    if (!doc || !dest) {
        CHECK(0, "StgCreateDocfile(OPEN.DOC)");
        return;
    }
    char buffer[32];

    /* A stream open: not opened again, renamed, moved nor copied out. */
    put_stream(doc, L"Data", "data", 4);
    IStream *stream = NULL, *second = (IStream *)1;
    IStorage_OpenStream(doc, L"Data", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, 0, &stream);
    HRESULT again = IStorage_OpenStream(doc, L"DATA", NULL, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &second);
    HRESULT renamed = IStorage_RenameElement(doc, L"Data", L"Renamed");
    HRESULT moved = IStorage_MoveElementTo(doc, L"Data", dest, L"Moved", STGMOVE_MOVE);
    HRESULT copied = IStorage_MoveElementTo(doc, L"Data", dest, L"Copied", STGMOVE_COPY);
    HRESULT whole = IStorage_CopyTo(doc, 0, NULL, NULL, dest);
    long in_dest = read_stream(dest, L"Data", buffer, sizeof buffer);
    printf("an open stream: OpenStream %#lx, %s; RenameElement %#lx, MoveElementTo %#lx, copied %#lx; the storage's CopyTo %#lx, %ld bytes\n",
           (unsigned long)again, second ? "a pointer" : "NULL", (unsigned long)renamed, (unsigned long)moved, (unsigned long)copied,
           (unsigned long)whole, in_dest);
    CHECK(again == STG_E_ACCESSDENIED && !second && renamed == STG_E_ACCESSDENIED && moved == STG_E_ACCESSDENIED &&
              copied == STG_E_ACCESSDENIED && whole == S_OK && in_dest == 4,
          "an open stream");

    /* Its clone keeps it open; both let go, it opens. */
    IStream *clone = NULL;
    HRESULT by_clone = E_FAIL;
    if (stream) {
        IStream_Clone(stream, &clone);
        IStream_Release(stream);
        second = NULL;
        by_clone = IStorage_OpenStream(doc, L"Data", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, 0, &second);
        if (second)
            IStream_Release(second);
    }
    if (clone)
        IStream_Release(clone);
    long after = read_stream(doc, L"Data", buffer, sizeof buffer);
    HRESULT renamed_after = IStorage_RenameElement(doc, L"Data", L"Renamed");
    printf("its clone open: OpenStream %#lx; both let go: %ld bytes, RenameElement %#lx\n", (unsigned long)by_clone, after,
           (unsigned long)renamed_after);
    CHECK(by_clone == STG_E_ACCESSDENIED && after == 4 && renamed_after == S_OK, "a clone keeps a stream open");

    /* A sub-storage open: the same; its enumerator keeps it open. */
    IStorage *sub = NULL, *sub2 = (IStorage *)1;
    IStorage_CreateStorage(doc, L"Sub", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &sub);
    if (!sub) {
        CHECK(0, "CreateStorage(Sub)");
        return;
    }
    put_stream(sub, L"Leaf", "leaf", 4);
    HRESULT sub_again = IStorage_OpenStorage(doc, L"sub", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &sub2);
    HRESULT sub_renamed = IStorage_RenameElement(doc, L"Sub", L"Other");
    HRESULT sub_moved = IStorage_MoveElementTo(doc, L"Sub", dest, L"Sub copy", STGMOVE_COPY);
    IEnumSTATSTG *elements = NULL;
    IStorage_EnumElements(sub, 0, NULL, 0, &elements);
    ULONG left = IStorage_Release(sub);
    sub = NULL;
    HRESULT held = IStorage_OpenStorage(doc, L"Sub", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &sub);
    if (sub)
        IStorage_Release(sub);
    if (elements)
        IEnumSTATSTG_Release(elements);
    sub = NULL;
    HRESULT let_go = IStorage_OpenStorage(doc, L"Sub", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &sub);
    if (sub)
        IStorage_Release(sub);
    printf("an open storage: OpenStorage %#lx, %s; RenameElement %#lx, MoveElementTo %#lx; held by its enumerator: Release left %s, "
           "OpenStorage %#lx; let go %#lx\n",
           (unsigned long)sub_again, sub2 ? "a pointer" : "NULL", (unsigned long)sub_renamed, (unsigned long)sub_moved,
           left ? "references" : "none", (unsigned long)held, (unsigned long)let_go);
    CHECK(sub_again == STG_E_ACCESSDENIED && !sub2 && sub_renamed == STG_E_ACCESSDENIED && sub_moved == STG_E_ACCESSDENIED && left &&
              held == STG_E_ACCESSDENIED && let_go == S_OK,
          "an open storage");
    IStorage_Release(dest);

    /* #721: SetElementTimes(NULL) on the root: the file's times. */
    HRESULT set = IStorage_SetElementTimes(doc, NULL, &made_at, &read_at, &changed_at);
    STATSTG stat;
    memset(&stat, 0, sizeof stat);
    IStorage_Stat(doc, &stat, STATFLAG_NONAME);
    WIN32_FILE_ATTRIBUTE_DATA file;
    memset(&file, 0, sizeof file);
    GetFileAttributesExW(path, GetFileExInfoStandard, &file);
    /* (On FAT: as Windows' FAT driver keeps them.) */
    const char *mtime_as = kept_as(&stat.mtime, &changed_at, WRITE_TIME), *atime_as = kept_as(&stat.atime, &read_at, ACCESS_TIME);
    int as_set = kept_ok(mtime_as) && kept_ok(atime_as);
    const char *how = !as_set ? "not as set" : strcmp(mtime_as, "as set") == 0 && strcmp(atime_as, "as set") == 0 ? "as set" : "as FAT keeps them";
    int the_files = CompareFileTime(&stat.mtime, &file.ftLastWriteTime) == 0 && CompareFileTime(&stat.atime, &file.ftLastAccessTime) == 0 &&
                    CompareFileTime(&stat.ctime, &file.ftCreationTime) == 0;
    put_stream(doc, L"More", "more", 4);
    HRESULT committed = IStorage_Commit(doc, STGC_DEFAULT);
    IStorage_Release(doc);
    memset(&file, 0, sizeof file);
    GetFileAttributesExW(path, GetFileExInfoStandard, &file);
    const char *kept_how = kept_as(&file.ftLastWriteTime, &changed_at, WRITE_TIME);
    int kept = kept_ok(kept_how);
    printf("SetElementTimes(NULL) on a file's root: %#lx; Stat's access and modification times %s, all three the file's %s; "
           "after a Commit (%#lx) and the last Release the file's modification time %s\n",
           (unsigned long)set, how, the_files ? "yes" : "no", (unsigned long)committed, kept_how);
    CHECK(set == S_OK && as_set && the_files && committed == S_OK && kept, "SetElementTimes on a file's root");
}

/* ── #737: element modes refused as ole32 refuses them ───────────────── */

static void element_modes(void) {
    WCHAR path[MAX_PATH];
    GetFullPathNameW(L"MODES.DOC", MAX_PATH, path, NULL);
    IStorage *doc = NULL;
    StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &doc);
    if (!doc) {
        CHECK(0, "StgCreateDocfile(MODES.DOC)");
        return;
    }
    put_stream(doc, L"Data", "data", 4);
    IStorage *made = NULL;
    IStorage_CreateStorage(doc, L"Sub", STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &made);
    if (made) {
        put_stream(made, L"Leaf", "leaf", 4);
        IStorage_Release(made);
    }
    IStream *stream = NULL;
    IStorage *storage = NULL;
    /* Without STGM_SHARE_EXCLUSIVE; a stream deleted on release or
     * transacted; a storage with STGM_PRIORITY. */
    HRESULT create_shared = IStorage_CreateStream(doc, L"New", STGM_READWRITE, 0, 0, &stream);
    HRESULT create_deny = IStorage_CreateStream(doc, L"New", STGM_READWRITE | STGM_SHARE_DENY_NONE, 0, 0, &stream);
    HRESULT open_shared = IStorage_OpenStream(doc, L"Data", NULL, STGM_READ | STGM_SHARE_DENY_WRITE, 0, &stream);
    HRESULT open_transacted = IStorage_OpenStream(doc, L"Data", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE | STGM_TRANSACTED, 0, &stream);
    HRESULT open_delete = IStorage_OpenStream(doc, L"Data", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE | STGM_DELETEONRELEASE, 0, &stream);
    HRESULT storage_shared = IStorage_OpenStorage(doc, L"Sub", NULL, STGM_READ | STGM_SHARE_DENY_WRITE, NULL, 0, &storage);
    HRESULT storage_priority = IStorage_OpenStorage(doc, L"Sub", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE | STGM_PRIORITY, NULL, 0, &storage);
    HRESULT storage_delete = IStorage_CreateStorage(doc, L"Other", STGM_READWRITE | STGM_SHARE_EXCLUSIVE | STGM_DELETEONRELEASE, 0, 0, &storage);
    printf("modes: CreateStream without share exclusive %#lx, deny none %#lx; OpenStream deny write %#lx, transacted %#lx, delete on release %#lx; "
           "OpenStorage deny write %#lx, priority %#lx; CreateStorage delete on release %#lx\n",
           (unsigned long)create_shared, (unsigned long)create_deny, (unsigned long)open_shared, (unsigned long)open_transacted,
           (unsigned long)open_delete, (unsigned long)storage_shared, (unsigned long)storage_priority, (unsigned long)storage_delete);
    CHECK(create_shared == STG_E_INVALIDFLAG && create_deny == STG_E_INVALIDFLAG && open_shared == STG_E_INVALIDFLAG &&
              open_transacted == STG_E_INVALIDFUNCTION && open_delete == STG_E_INVALIDFUNCTION && storage_shared == STG_E_INVALIDFUNCTION &&
              storage_priority == STG_E_INVALIDFUNCTION && storage_delete == STG_E_INVALIDFLAG && !stream && !storage,
          "element modes");

    /* A sub-storage opened to read, in a storage not transacted: nothing
     * wider from it, nothing made in it. */
    IStorage *reading = NULL;
    IStorage_OpenStorage(doc, L"Sub", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &reading);
    if (!reading) {
        CHECK(0, "OpenStorage(Sub, STGM_READ)");
        IStorage_Release(doc);
        return;
    }
    HRESULT wider_stream = IStorage_OpenStream(reading, L"Leaf", NULL, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stream);
    HRESULT read_stream_ok = IStorage_OpenStream(reading, L"Leaf", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, 0, &stream);
    if (stream)
        IStream_Release(stream);
    stream = NULL;
    HRESULT made_stream = IStorage_CreateStream(reading, L"New", STGM_READ | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
    HRESULT made_storage = IStorage_CreateStorage(reading, L"New", STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &storage);
    HRESULT missing = IStorage_OpenStream(reading, L"None", NULL, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stream);
    IStorage_Release(reading);
    /* Opened to write only: no stream to read and write made in it. */
    IStorage *writing = NULL;
    IStorage_OpenStorage(doc, L"Sub", NULL, STGM_WRITE | STGM_SHARE_EXCLUSIVE, NULL, 0, &writing);
    HRESULT wider_made = E_FAIL, wider_storage = E_FAIL;
    if (writing) {
        wider_made = IStorage_CreateStream(writing, L"New", STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &stream);
        wider_storage = IStorage_OpenStorage(writing, L"None", NULL, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, NULL, 0, &storage);
        IStorage_Release(writing);
    }
    printf("a sub-storage opened to read: OpenStream to write %#lx, to read %#lx; CreateStream %#lx, CreateStorage %#lx; a missing one to write %#lx; "
           "opened to write only: CreateStream to read and write %#lx, OpenStorage %#lx\n",
           (unsigned long)wider_stream, (unsigned long)read_stream_ok, (unsigned long)made_stream, (unsigned long)made_storage,
           (unsigned long)missing, (unsigned long)wider_made, (unsigned long)wider_storage);
    CHECK(wider_stream == STG_E_INVALIDFLAG && read_stream_ok == S_OK && made_stream == STG_E_ACCESSDENIED &&
              made_storage == STG_E_ACCESSDENIED && missing == STG_E_INVALIDFLAG && wider_made == STG_E_ACCESSDENIED &&
              wider_storage == STG_E_ACCESSDENIED,
          "a storage's access");
    IStorage_Release(doc);

    /* Transacted, opened to read: its elements may ask for more. */
    IStorage *transacted = NULL;
    StgOpenStorage(path, NULL, STGM_READ | STGM_SHARE_DENY_NONE | STGM_TRANSACTED, NULL, 0, &transacted);
    HRESULT in_transacted = E_FAIL, missing_transacted = E_FAIL;
    if (transacted) {
        stream = NULL;
        in_transacted = IStorage_OpenStream(transacted, L"Data", NULL, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stream);
        if (stream)
            IStream_Release(stream);
        missing_transacted = IStorage_OpenStream(transacted, L"None", NULL, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stream);
        IStorage_Release(transacted);
    }
    printf("transacted, opened to read: OpenStream to write %#lx, a missing one %#lx\n", (unsigned long)in_transacted,
           (unsigned long)missing_transacted);
    CHECK(in_transacted == S_OK && missing_transacted == STG_E_FILENOTFOUND, "a transacted storage's access");
}

/* ── #736: a sub-storage's last Release reverts what was opened through it */

static void parent_release(void) {
    WCHAR path[MAX_PATH];
    GetFullPathNameW(L"PARENT.DOC", MAX_PATH, path, NULL);
    IStorage *doc = NULL, *parent = NULL, *child = NULL;
    IStream *leaf = NULL, *deep = NULL;
    IEnumSTATSTG *elements = NULL;
    StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &doc);
    if (doc)
        IStorage_CreateStorage(doc, L"Parent", STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &parent);
    if (!parent) {
        CHECK(0, "CreateStorage(Parent)");
        if (doc)
            IStorage_Release(doc);
        return;
    }
    IStorage_CreateStream(parent, L"Leaf", STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &leaf);
    IStorage_CreateStorage(parent, L"Child", STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &child);
    if (!leaf || !child) {
        CHECK(0, "Parent's elements");
        return;
    }
    IStream_Write(leaf, "kept", 4, NULL);
    IStorage_CreateStream(child, L"Deep", STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, 0, &deep);
    IStorage_EnumElements(child, 0, NULL, 0, &elements);
    ULONG left = IStorage_Release(parent);
    HRESULT wrote = IStream_Write(leaf, "this should fail", 16, NULL);
    STATSTG stat;
    HRESULT stat_child = IStorage_Stat(child, &stat, STATFLAG_NONAME);
    HRESULT bits = IStorage_SetStateBits(child, 1, 1);
    HRESULT deep_wrote = deep ? IStream_Write(deep, "x", 1, NULL) : E_FAIL;
    ULONG got = 0;
    HRESULT next = elements ? IEnumSTATSTG_Next(elements, 1, &stat, &got) : E_FAIL;
    if (elements)
        IEnumSTATSTG_Release(elements);
    if (deep)
        IStream_Release(deep);
    IStream_Release(leaf);
    IStorage_Release(child);
    /* Opened again from the root: as written before. */
    parent = NULL;
    HRESULT again = IStorage_OpenStorage(doc, L"Parent", NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &parent);
    char buffer[32];
    long kept = parent ? read_stream(parent, L"Leaf", buffer, sizeof buffer) : -1;
    if (parent)
        IStorage_Release(parent);
    IStorage_Release(doc);
    printf("a sub-storage's last Release (%s left): its stream's Write %#lx; a storage made in it: Stat %#lx, SetStateBits %#lx, "
           "its stream's Write %#lx, its enumerator's Next %#lx; opened again %#lx, %ld bytes kept\n",
           left ? "references" : "none", (unsigned long)wrote, (unsigned long)stat_child, (unsigned long)bits, (unsigned long)deep_wrote,
           (unsigned long)next, (unsigned long)again, kept);
    CHECK(!left && wrote == STG_E_REVERTED && stat_child == STG_E_REVERTED && bits == STG_E_REVERTED && deep_wrote == STG_E_REVERTED &&
              next == STG_E_REVERTED && again == S_OK && kept == 4,
          "a sub-storage's last Release");
}

/* ── #738: SetFileTime and StgSetTimes ───────────────────────────────── */

static const FILETIME file_made = {0x7E607207, 0x01C08D96};    /* 2001-02-03 04:05:07.1234567 */
static const FILETIME file_read = {0x7871AB40, 0x01DD78D7};    /* 2026-11-20 10:11:12.5 */
static const FILETIME file_written = {0x97021940, 0x01C2FB39}; /* 2003-04-05 06:07:08.5 */
static void file_times(void) {
    WCHAR path[MAX_PATH];
    GetFullPathNameW(L"TIMES.TXT", MAX_PATH, path, NULL);
    /* As an installer extracts a file: written, its times set, closed. */
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (file == INVALID_HANDLE_VALUE) {
        CHECK(0, "CreateFile(TIMES.TXT)");
        return;
    }
    DWORD n = 0;
    WriteFile(file, "extracted", 9, &n, NULL);
    BOOL set = SetFileTime(file, &file_made, &file_read, &file_written);
    FILETIME made, read, written;
    BOOL got = GetFileTime(file, &made, &read, &written);
    const char *by_handle = kept_as(&written, &file_written, WRITE_TIME);
    /* Zero and 0xFFFFFFFF'FFFFFFFF leave a time; another negative one is
     * refused. */
    FILETIME zero = {0, 0}, all_ones = {0xFFFFFFFF, 0xFFFFFFFF}, negative = {0, 0x80000000};
    BOOL left = SetFileTime(file, &zero, NULL, &all_ones);
    BOOL refused = SetFileTime(file, NULL, NULL, &negative);
    DWORD refused_error = GetLastError();
    CloseHandle(file);

    WIN32_FILE_ATTRIBUTE_DATA data;
    memset(&data, 0, sizeof data);
    GetFileAttributesExW(path, GetFileExInfoStandard, &data);
    WIN32_FIND_DATAW found;
    memset(&found, 0, sizeof found);
    HANDLE search = FindFirstFileW(path, &found);
    if (search != INVALID_HANDLE_VALUE)
        FindClose(search);
    const char *closed_written = kept_as(&data.ftLastWriteTime, &file_written, WRITE_TIME);
    const char *closed_read = kept_as(&data.ftLastAccessTime, &file_read, ACCESS_TIME);
    const char *closed_made = kept_as(&data.ftCreationTime, &file_made, CREATION_TIME);
    int found_same = CompareFileTime(&found.ftLastWriteTime, &data.ftLastWriteTime) == 0 &&
                     CompareFileTime(&found.ftLastAccessTime, &data.ftLastAccessTime) == 0 &&
                     CompareFileTime(&found.ftCreationTime, &data.ftCreationTime) == 0;
    printf("SetFileTime %d, GetFileTime %d: write time %s; 0 and -1 left them %d, a negative one %d (error %lu); closed: write time %s, "
           "access time %s, creation time %s; FindFirstFile the same %s\n",
           set, got, by_handle, left, refused, (unsigned long)refused_error, closed_written, closed_read, closed_made,
           found_same ? "yes" : "no");
    CHECK(set && got && kept_ok(by_handle) && left && !refused && refused_error == ERROR_INVALID_PARAMETER && kept_ok(closed_written) &&
              kept_ok(closed_read) && found_same,
          "SetFileTime");

    /* StgSetTimes: a compound file's own times; not on another file. */
    WCHAR doc[MAX_PATH], none[MAX_PATH];
    GetFullPathNameW(L"OPEN.DOC", MAX_PATH, doc, NULL);
    GetFullPathNameW(L"NONE.DOC", MAX_PATH, none, NULL);
    HRESULT stg = StgSetTimes(doc, &file_made, &file_read, &file_written);
    HRESULT not_one = StgSetTimes(path, NULL, NULL, &file_written);
    HRESULT missing = StgSetTimes(none, NULL, NULL, &file_written);
    memset(&data, 0, sizeof data);
    GetFileAttributesExW(doc, GetFileExInfoStandard, &data);
    const char *doc_written = kept_as(&data.ftLastWriteTime, &file_written, WRITE_TIME);
    IStorage *opened = NULL;
    STATSTG stat;
    memset(&stat, 0, sizeof stat);
    StgOpenStorage(doc, NULL, STGM_READ | STGM_SHARE_EXCLUSIVE, NULL, 0, &opened);
    if (opened) {
        IStorage_Stat(opened, &stat, STATFLAG_NONAME);
        IStorage_Release(opened);
    }
    int stat_same = CompareFileTime(&stat.mtime, &data.ftLastWriteTime) == 0;
    printf("StgSetTimes %#lx: OPEN.DOC's write time %s, Stat the same %s; on a file that is no compound file %#lx, on none %#lx\n",
           (unsigned long)stg, doc_written, stat_same ? "yes" : "no", (unsigned long)not_one, (unsigned long)missing);
    CHECK(stg == S_OK && kept_ok(doc_written) && stat_same && not_one == STG_E_FILEALREADYEXISTS && missing == STG_E_FILENOTFOUND,
          "StgSetTimes");
}

int main(int argc, char **argv) {
    if (argc > 1) {
        /* Run from a shortcut: its files beside the log. */
        char full[MAX_PATH], *name = NULL;
        if (GetFullPathNameA(argv[1], MAX_PATH, full, &name) && name) {
            *name = 0;
            SetCurrentDirectoryA(full);
        }
        freopen(argv[1], "w", stdout);
        setvbuf(stdout, NULL, _IONBF, 0);
    }
    OleInitialize(NULL);
    printf("pointer size %u\n", (unsigned)sizeof(void *));
    automation();
    pictures();
    metafiles();
    saving();
    transparency();
    hglobal_streams();
    storages_on_lock_bytes();
    storage_on_own_lock_bytes();
    storage_elements();
    foreign_storages();
    open_elements();
    element_modes();
    parent_release();
    file_times();
    printf("result: %d failed\n", failures);
    OleUninitialize();
    return failures;
}
