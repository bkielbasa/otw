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
 * Exit code: the number of failed checks (0: all as on Windows). */
#define COBJMACROS
#include <windows.h>
#include <ole2.h>
#include <oleauto.h>
#include <olectl.h>
#include <stdio.h>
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

int main(void) {
    OleInitialize(NULL);
    printf("pointer size %u\n", (unsigned)sizeof(void *));
    automation();
    pictures();
    printf("result: %d failed\n", failures);
    OleUninitialize();
    return failures;
}
