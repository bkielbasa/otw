/* GDIP.EXE (64-bit) and GDIP32.EXE (32-bit): the flat GDI+ API as
 * System.Drawing (WinForms) calls it. First it draws on GDI+ bitmaps and
 * checks their pixels: images (PNG, BMP and JPEG loaded from a file and
 * from an IStream it implements itself, DrawImage scaled, LockBits, saved
 * as PNG to a file and to a stream), text (DrawString, MeasureString,
 * fonts, StringFormat alignment, MeasureCharacterRanges), paths (lines,
 * Béziers, arcs, ellipses, Fill/DrawPath, widening), regions (from a
 * rectangle or a path, combined, as the clip), transforms (world
 * translate, rotate and scale; page units), pens (widths, dash styles,
 * joins, caps), brushes (solid, linear gradient, texture, hatch) and
 * antialiasing. Then it opens a window and paints a scene in it through
 * a Graphics made from its DC, to look at. When its window is closed it
 * ends with 0 when every check passed, else 100 * (the first failed
 * check) + the number failed. It is run by hand (`otw-vm --run`, Windows);
 * OTW's tests make the same checks, and compare the scene's pixels, of
 * the GDI+ code itself, with the same pictures:
 * crates/otw-win32-gdiplus/src/win32/gdiplus/tests/guest.rs. A check
 * changed here is changed there. */
#include "win.h"

typedef unsigned short WCHAR;
typedef const WCHAR *LPCWSTR;
typedef DWORD ARGB;
typedef int GpStatus;
typedef void GpImage, GpGraphics, GpBrush, GpPen, GpPath, GpRegion, GpMatrix, GpFontFamily, GpFont, GpStringFormat,
    GpImageAttributes, GpFontCollection;
typedef struct { float X, Y; } PointF;
typedef struct { float X, Y, Width, Height; } RectF;
typedef struct { int X, Y, Width, Height; } Rect;
typedef struct {
    UINT Width, Height;
    int Stride;
    int PixelFormat;
    void *Scan0;
    UINT_PTR Reserved;
} BitmapData;
typedef struct {
    UINT GdiplusVersion;
    void *DebugEventCallback;
    BOOL SuppressBackgroundThread, SuppressExternalCodecs;
} GdiplusStartupInput;
typedef struct { DWORD Data1; WORD Data2, Data3; BYTE Data4[8]; } GUID;
typedef struct {
    GUID Clsid, FormatID;
    const WCHAR *CodecName, *DllName, *FormatDescription, *FilenameExtension, *MimeType;
    DWORD Flags, Version, SigCount, SigSize;
    const BYTE *SigPattern, *SigMask;
} ImageCodecInfo;
typedef struct { int First, Length; } CharacterRange;
typedef struct {
    DWORD id, length;
    WORD type;
    void *value;
} PropertyItem;
typedef struct {
    GUID Guid;
    DWORD NumberOfValues, Type;
    void *Value;
} EncoderParameter;
typedef struct {
    UINT Count;
    EncoderParameter Parameter[2];
} EncoderParameters;

#define GDIP IMPORT GpStatus WINAPI
#define PixelFormat24bppRGB 0x00021808
#define PixelFormat32bppRGB 0x00022009
#define PixelFormat32bppARGB 0x0026200A
#define PixelFormat32bppPARGB 0x000E200B
#define UnitWorld 0
#define UnitPixel 2
#define UnitPoint 3
#define UnitInch 4
#define UnitMillimeter 6
#define SmoothingModeAntiAlias 4
#define SmoothingModeNone 3
#define InterpolationModeNearestNeighbor 5
#define InterpolationModeBilinear 3
#define PixelOffsetModeHalf 4
#define TextRenderingHintSingleBitPerPixelGridFit 1
#define TextRenderingHintAntiAlias 4
#define CombineModeReplace 0
#define CombineModeIntersect 1
#define CombineModeUnion 2
#define CombineModeXor 3
#define CombineModeExclude 4
#define MatrixOrderPrepend 0
#define MatrixOrderAppend 1
#define DashStyleDash 1
#define DashStyleDot 2
#define LineJoinMiter 0
#define LineJoinBevel 1
#define LineJoinRound 2
#define LineCapFlat 0
#define LineCapSquare 1
#define LineCapRound 2
#define WrapModeTile 0
#define LinearGradientModeHorizontal 0
#define HatchStyleCross 4
#define FillModeAlternate 0
#define FillModeWinding 1
#define StringAlignmentCenter 1
#define StringAlignmentFar 2
#define ImageLockModeRead 1
#define ImageLockModeWrite 2
#define FontStyleRegular 0
#define FontStyleBold 1

GDIP GdiplusStartup(UINT_PTR *, const GdiplusStartupInput *, void *);
IMPORT void WINAPI GdiplusShutdown(UINT_PTR);
/* Images */
GDIP GdipCreateBitmapFromScan0(int, int, int, int, BYTE *, GpImage **);
GDIP GdipCreateBitmapFromFile(const WCHAR *, GpImage **);
GDIP GdipLoadImageFromFile(const WCHAR *, GpImage **);
GDIP GdipCreateBitmapFromStream(void *, GpImage **);
GDIP GdipLoadImageFromStream(void *, GpImage **);
GDIP GdipDisposeImage(GpImage *);
GDIP GdipGetImageWidth(GpImage *, UINT *);
GDIP GdipGetImageHeight(GpImage *, UINT *);
GDIP GdipGetImagePixelFormat(GpImage *, int *);
GDIP GdipGetImageRawFormat(GpImage *, GUID *);
GDIP GdipBitmapGetPixel(GpImage *, int, int, ARGB *);
GDIP GdipBitmapSetPixel(GpImage *, int, int, ARGB);
GDIP GdipBitmapLockBits(GpImage *, const Rect *, UINT, int, BitmapData *);
GDIP GdipBitmapUnlockBits(GpImage *, BitmapData *);
GDIP GdipGetImageGraphicsContext(GpImage *, GpGraphics **);
GDIP GdipGetImageEncodersSize(UINT *, UINT *);
GDIP GdipGetImageEncoders(UINT, UINT, ImageCodecInfo *);
GDIP GdipSaveImageToFile(GpImage *, const WCHAR *, const GUID *, const void *);
GDIP GdipSaveImageToStream(GpImage *, void *, const GUID *, const void *);
GDIP GdipDrawImageRectI(GpGraphics *, GpImage *, int, int, int, int);
GDIP GdipDrawImageI(GpGraphics *, GpImage *, int, int);
GDIP GdipDrawImageRectRectI(GpGraphics *, GpImage *, int, int, int, int, int, int, int, int, int, GpImageAttributes *,
                            void *, void *);
GDIP GdipCreateImageAttributes(GpImageAttributes **);
GDIP GdipSetImageAttributesColorKeys(GpImageAttributes *, int, BOOL, ARGB, ARGB);
GDIP GdipDisposeImageAttributes(GpImageAttributes *);
/* Frames, properties, encoder parameters, metafiles */
GDIP GdipImageGetFrameDimensionsList(GpImage *, GUID *, UINT);
GDIP GdipImageGetFrameCount(GpImage *, const GUID *, UINT *);
GDIP GdipImageSelectActiveFrame(GpImage *, const GUID *, UINT);
GDIP GdipGetPropertyCount(GpImage *, UINT *);
GDIP GdipGetPropertyItemSize(GpImage *, DWORD, UINT *);
GDIP GdipGetPropertyItem(GpImage *, DWORD, UINT, PropertyItem *);
GDIP GdipSetPropertyItem(GpImage *, const PropertyItem *);
GDIP GdipGetEncoderParameterListSize(GpImage *, const GUID *, UINT *);
GDIP GdipGetEncoderParameterList(GpImage *, const GUID *, UINT, EncoderParameters *);
GDIP GdipSaveAdd(GpImage *, const EncoderParameters *);
GDIP GdipSaveAddImage(GpImage *, GpImage *, const EncoderParameters *);
GDIP GdipGetImageType(GpImage *, int *);
GDIP GdipCreateMetafileFromFile(const WCHAR *, GpImage **);
GDIP GdipCreateMetafileFromStream(void *, GpImage **);
GDIP GdipGetMetafileHeaderFromMetafile(GpImage *, void *);
GDIP GdipRecordMetafileFileName(const WCHAR *, HDC, int, const RectF *, int, const WCHAR *, GpImage **);
/* Graphics */
GDIP GdipCreateFromHDC(HDC, GpGraphics **);
GDIP GdipDeleteGraphics(GpGraphics *);
GDIP GdipGraphicsClear(GpGraphics *, ARGB);
GDIP GdipSetSmoothingMode(GpGraphics *, int);
GDIP GdipSetInterpolationMode(GpGraphics *, int);
GDIP GdipSetPixelOffsetMode(GpGraphics *, int);
GDIP GdipSetTextRenderingHint(GpGraphics *, int);
GDIP GdipSetPageUnit(GpGraphics *, int);
GDIP GdipSetPageScale(GpGraphics *, float);
GDIP GdipTranslateWorldTransform(GpGraphics *, float, float, int);
GDIP GdipRotateWorldTransform(GpGraphics *, float, int);
GDIP GdipScaleWorldTransform(GpGraphics *, float, float, int);
GDIP GdipResetWorldTransform(GpGraphics *);
GDIP GdipTransformPoints(GpGraphics *, int, int, PointF *, int);
GDIP GdipSaveGraphics(GpGraphics *, UINT *);
GDIP GdipRestoreGraphics(GpGraphics *, UINT);
GDIP GdipSetClipRectI(GpGraphics *, int, int, int, int, int);
GDIP GdipSetClipRegion(GpGraphics *, GpRegion *, int);
GDIP GdipSetClipPath(GpGraphics *, GpPath *, int);
GDIP GdipResetClip(GpGraphics *);
GDIP GdipGetClipBoundsI(GpGraphics *, Rect *);
/* Drawing */
GDIP GdipFillRectangleI(GpGraphics *, GpBrush *, int, int, int, int);
GDIP GdipFillRectangle(GpGraphics *, GpBrush *, float, float, float, float);
GDIP GdipFillEllipseI(GpGraphics *, GpBrush *, int, int, int, int);
GDIP GdipFillPieI(GpGraphics *, GpBrush *, int, int, int, int, float, float);
GDIP GdipFillPolygonI(GpGraphics *, GpBrush *, const POINT *, int, int);
GDIP GdipFillPath(GpGraphics *, GpBrush *, GpPath *);
GDIP GdipFillRegion(GpGraphics *, GpBrush *, GpRegion *);
GDIP GdipDrawLineI(GpGraphics *, GpPen *, int, int, int, int);
GDIP GdipDrawLinesI(GpGraphics *, GpPen *, const POINT *, int);
GDIP GdipDrawRectangleI(GpGraphics *, GpPen *, int, int, int, int);
GDIP GdipDrawEllipseI(GpGraphics *, GpPen *, int, int, int, int);
GDIP GdipDrawArcI(GpGraphics *, GpPen *, int, int, int, int, float, float);
GDIP GdipDrawBezierI(GpGraphics *, GpPen *, int, int, int, int, int, int, int, int);
GDIP GdipDrawPath(GpGraphics *, GpPen *, GpPath *);
/* Brushes */
GDIP GdipCreateSolidFill(ARGB, GpBrush **);
GDIP GdipCreateLineBrushFromRectI(const Rect *, ARGB, ARGB, int, int, GpBrush **);
GDIP GdipCreateLineBrushI(const POINT *, const POINT *, ARGB, ARGB, int, GpBrush **);
GDIP GdipCreateHatchBrush(int, ARGB, ARGB, GpBrush **);
GDIP GdipCreateTexture(GpImage *, int, GpBrush **);
GDIP GdipDeleteBrush(GpBrush *);
/* Pens */
GDIP GdipCreatePen1(ARGB, float, int, GpPen **);
GDIP GdipSetPenDashStyle(GpPen *, int);
GDIP GdipSetPenLineJoin(GpPen *, int);
GDIP GdipSetPenLineCap197819(GpPen *, int, int, int);
GDIP GdipDeletePen(GpPen *);
/* Pens: compound bands, alignment, the pen's own transform, anchor and
 * custom caps; path gradients from paths */
typedef void GpCustomLineCap;
#define LineCapSquareAnchor 0x11
#define LineCapArrowAnchor 0x14
#define PenAlignmentInset 1
GDIP GdipSetPenCompoundArray(GpPen *, const float *, int);
GDIP GdipSetPenMode(GpPen *, int);
GDIP GdipSetPenStartCap(GpPen *, int);
GDIP GdipSetPenEndCap(GpPen *, int);
GDIP GdipScalePenTransform(GpPen *, float, float, int);
GDIP GdipSetPenCustomStartCap(GpPen *, GpCustomLineCap *);
GDIP GdipSetPenCustomEndCap(GpPen *, GpCustomLineCap *);
GDIP GdipCreateAdjustableArrowCap(float, float, BOOL, GpCustomLineCap **);
GDIP GdipSetAdjustableArrowCapMiddleInset(GpCustomLineCap *, float);
GDIP GdipCreateCustomLineCap(GpPath *, GpPath *, int, float, GpCustomLineCap **);
GDIP GdipSetCustomLineCapWidthScale(GpCustomLineCap *, float);
GDIP GdipGetCustomLineCapBaseInset(GpCustomLineCap *, float *);
GDIP GdipDeleteCustomLineCap(GpCustomLineCap *);
GDIP GdipCreatePathGradientFromPath(const GpPath *, GpBrush **);
GDIP GdipGetPathGradientCenterPoint(GpBrush *, PointF *);
GDIP GdipSetPathGradientSurroundColorsWithCount(GpBrush *, const ARGB *, int *);
/* Paths */
GDIP GdipCreatePath(int, GpPath **);
GDIP GdipDeletePath(GpPath *);
GDIP GdipAddPathLineI(GpPath *, int, int, int, int);
GDIP GdipAddPathBezierI(GpPath *, int, int, int, int, int, int, int, int);
GDIP GdipAddPathArcI(GpPath *, int, int, int, int, float, float);
GDIP GdipAddPathEllipseI(GpPath *, int, int, int, int);
GDIP GdipAddPathRectangleI(GpPath *, int, int, int, int);
GDIP GdipClosePathFigure(GpPath *);
GDIP GdipGetPointCount(GpPath *, int *);
GDIP GdipWidenPath(GpPath *, GpPen *, GpMatrix *, float);
GDIP GdipIsVisiblePathPointI(GpPath *, int, int, GpGraphics *, BOOL *);
GDIP GdipGetPathWorldBoundsI(GpPath *, Rect *, const GpMatrix *, const GpPen *);
/* Regions */
GDIP GdipCreateRegionRectI(const Rect *, GpRegion **);
GDIP GdipCreateRegionPath(GpPath *, GpRegion **);
GDIP GdipCombineRegionRectI(GpRegion *, const Rect *, int);
GDIP GdipCombineRegionPath(GpRegion *, GpPath *, int);
GDIP GdipIsVisibleRegionPointI(GpRegion *, int, int, GpGraphics *, BOOL *);
GDIP GdipGetRegionBoundsI(GpRegion *, GpGraphics *, Rect *);
GDIP GdipDeleteRegion(GpRegion *);
/* Matrices */
GDIP GdipCreateMatrix2(float, float, float, float, float, float, GpMatrix **);
GDIP GdipDeleteMatrix(GpMatrix *);
/* Text */
GDIP GdipCreateFontFamilyFromName(const WCHAR *, GpFontCollection *, GpFontFamily **);
GDIP GdipDeleteFontFamily(GpFontFamily *);
GDIP GdipCreateFont(const GpFontFamily *, float, int, int, GpFont **);
GDIP GdipDeleteFont(GpFont *);
GDIP GdipGetFontHeight(const GpFont *, const GpGraphics *, float *);
GDIP GdipCreateStringFormat(int, WORD, GpStringFormat **);
GDIP GdipStringFormatGetGenericTypographic(GpStringFormat **);
GDIP GdipSetStringFormatAlign(GpStringFormat *, int);
GDIP GdipSetStringFormatLineAlign(GpStringFormat *, int);
GDIP GdipSetStringFormatMeasurableCharacterRanges(GpStringFormat *, int, const CharacterRange *);
GDIP GdipDeleteStringFormat(GpStringFormat *);
GDIP GdipDrawString(GpGraphics *, const WCHAR *, int, const GpFont *, const RectF *, const GpStringFormat *,
                    const GpBrush *);
GDIP GdipMeasureString(GpGraphics *, const WCHAR *, int, const GpFont *, const RectF *, const GpStringFormat *,
                       RectF *, int *, int *);
GDIP GdipMeasureCharacterRanges(GpGraphics *, const WCHAR *, int, const GpFont *, const RectF *,
                                const GpStringFormat *, int, GpRegion **);
GDIP GdipCreateRegion(GpRegion **);
GDIP GdipGetRegionBounds(GpRegion *, GpGraphics *, RectF *);
GDIP GdipNewPrivateFontCollection(GpFontCollection **);
GDIP GdipDeletePrivateFontCollection(GpFontCollection **);
GDIP GdipPrivateAddFontFile(GpFontCollection *, const WCHAR *);

/* kernel32 */
IMPORT HANDLE WINAPI CreateFileW(LPCWSTR, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT BOOL WINAPI ReadFile(HANDLE, void *, DWORD, DWORD *, void *);
IMPORT BOOL WINAPI CloseHandle(HANDLE);
IMPORT BOOL WINAPI DeleteFileW(LPCWSTR);
IMPORT DWORD WINAPI GetTempPathW(DWORD, WCHAR *);
IMPORT HANDLE WINAPI GetProcessHeap(void);
IMPORT void *WINAPI HeapAlloc(HANDLE, DWORD, UINT_PTR);
IMPORT void *WINAPI HeapReAlloc(HANDLE, DWORD, void *, UINT_PTR);
IMPORT BOOL WINAPI HeapFree(HANDLE, DWORD, void *);
/* user32 */
IMPORT int WINAPI ReleaseDC(HWND, HDC);
/* gdi32 */
IMPORT int WINAPI AddFontResourceExW(LPCWSTR, DWORD, void *);
IMPORT BOOL WINAPI RemoveFontResourceExW(LPCWSTR, DWORD, void *);
#define FR_PRIVATE 0x10

#define GENERIC_READ 0x80000000
#define GENERIC_WRITE 0x40000000
#define CREATE_ALWAYS 2
#define OPEN_EXISTING 3
#define INVALID_HANDLE ((HANDLE)(LONG_PTR)-1)

int _fltused;

void *memset(void *d, int c, UINT_PTR n) {
    unsigned char *p = d;
    while (n--) *p++ = (unsigned char)c;
    return d;
}

void *memcpy(void *d, const void *s, UINT_PTR n) {
    unsigned char *p = d;
    const unsigned char *q = s;
    while (n--) *p++ = *q++;
    return d;
}

/* The test pictures, made by the build script: a 16x16 picture of four
 * 8x8 quadrants, red, green / blue, white, as png (with a half
 * transparent top-left pixel), bmp (24-bit) and jpeg. */
#include "gdip_images.h"

/* ── Checks ── */

static int failed, first_failed, checks;

static void check(int ok) {
    checks++;
    if (!ok) {
        failed++;
        if (!first_failed) first_failed = checks;
    }
}

static int near(DWORD a, DWORD b, int tolerance) {
    for (int shift = 0; shift < 32; shift += 8) {
        int x = (int)(a >> shift & 0xFF), y = (int)(b >> shift & 0xFF);
        if (x - y > tolerance || y - x > tolerance) return 0;
    }
    return 1;
}

static ARGB pixel(GpImage *bitmap, int x, int y) {
    ARGB c = 0xDEADBEEF;
    GdipBitmapGetPixel(bitmap, x, y, &c);
    return c;
}

static GpImage *canvas(int w, int h, GpGraphics **g) {
    GpImage *b = 0;
    check(GdipCreateBitmapFromScan0(w, h, 0, PixelFormat32bppARGB, 0, &b) == 0);
    check(GdipGetImageGraphicsContext(b, g) == 0);
    return b;
}

static GpBrush *solid(ARGB c) {
    GpBrush *b = 0;
    GdipCreateSolidFill(c, &b);
    return b;
}

static GpPen *pen(ARGB c, float width) {
    GpPen *p = 0;
    GdipCreatePen1(c, width, UnitPixel, &p);
    return p;
}

#define RED 0xFFFF0000u
#define GREEN 0xFF00FF00u
#define BLUE 0xFF0000FFu
#define WHITE 0xFFFFFFFFu
#define BLACK 0xFF000000u

/* ── A COM stream over a growable buffer (as System.Drawing's GPStream
 * wraps a .NET Stream) ── */

typedef struct Stream Stream;
typedef struct {
    long(WINAPI *QueryInterface)(Stream *, const GUID *, void **);
    DWORD(WINAPI *AddRef)(Stream *);
    DWORD(WINAPI *Release)(Stream *);
    long(WINAPI *Read)(Stream *, void *, DWORD, DWORD *);
    long(WINAPI *Write)(Stream *, const void *, DWORD, DWORD *);
    long(WINAPI *Seek)(Stream *, long long, DWORD, unsigned long long *);
    long(WINAPI *SetSize)(Stream *, unsigned long long);
    long(WINAPI *CopyTo)(Stream *, void *, unsigned long long, void *, void *);
    long(WINAPI *Commit)(Stream *, DWORD);
    long(WINAPI *Revert)(Stream *);
    long(WINAPI *LockRegion)(Stream *, unsigned long long, unsigned long long, DWORD);
    long(WINAPI *UnlockRegion)(Stream *, unsigned long long, unsigned long long, DWORD);
    long(WINAPI *Stat)(Stream *, void *, DWORD);
    long(WINAPI *Clone)(Stream *, Stream **);
} StreamVtbl;
struct Stream {
    const StreamVtbl *vtbl;
    BYTE *data;
    DWORD size, capacity, position, refs;
};

static long WINAPI s_query(Stream *s, const GUID *iid, void **out) {
    (void)iid;
    *out = s;
    s->refs++;
    return 0;
}
static DWORD WINAPI s_addref(Stream *s) { return ++s->refs; }
static DWORD WINAPI s_release(Stream *s) { return --s->refs; }
static long WINAPI s_read(Stream *s, void *buffer, DWORD count, DWORD *done) {
    DWORD left = s->size - s->position;
    if (count > left) count = left;
    memcpy(buffer, s->data + s->position, count);
    s->position += count;
    if (done) *done = count;
    return count ? 0 : 1;
}
static long WINAPI s_write(Stream *s, const void *buffer, DWORD count, DWORD *done) {
    if (s->position + count > s->capacity) {
        DWORD capacity = (s->position + count) * 2;
        BYTE *data = s->data ? HeapReAlloc(GetProcessHeap(), 0, s->data, capacity) : HeapAlloc(GetProcessHeap(), 0, capacity);
        if (!data) return 0x8007000E;
        s->data = data;
        s->capacity = capacity;
    }
    memcpy(s->data + s->position, buffer, count);
    s->position += count;
    if (s->position > s->size) s->size = s->position;
    if (done) *done = count;
    return 0;
}
static long WINAPI s_seek(Stream *s, long long move, DWORD origin, unsigned long long *to) {
    long long base = origin == 0 ? 0 : origin == 1 ? s->position : s->size;
    s->position = (DWORD)(base + move);
    if (to) *to = s->position;
    return 0;
}
static long WINAPI s_setsize(Stream *s, unsigned long long size) {
    (void)s;
    (void)size;
    return 0;
}
static long WINAPI s_copyto(Stream *s, void *a, unsigned long long b, void *c, void *d) {
    (void)s, (void)a, (void)b, (void)c, (void)d;
    return 0x80004001;
}
static long WINAPI s_commit(Stream *s, DWORD f) {
    (void)s, (void)f;
    return 0;
}
static long WINAPI s_revert(Stream *s) {
    (void)s;
    return 0;
}
static long WINAPI s_lock(Stream *s, unsigned long long a, unsigned long long b, DWORD c) {
    (void)s, (void)a, (void)b, (void)c;
    return 0x80030001;
}
/* STATSTG: the name, the type, then the size (at 8 on 32-bit, 16 on
 * 64-bit). */
static long WINAPI s_stat(Stream *s, void *stat, DWORD flags) {
    (void)flags;
    memset(stat, 0, sizeof(void *) == 8 ? 80 : 72);
    *(unsigned long long *)((BYTE *)stat + (sizeof(void *) == 8 ? 16 : 8)) = s->size;
    return 0;
}
static long WINAPI s_clone(Stream *s, Stream **out) {
    (void)s;
    *out = 0;
    return 0x80004001;
}
static const StreamVtbl stream_vtbl = {s_query, s_addref, s_release, s_read,   s_write, s_seek, s_setsize,
                                       s_copyto, s_commit, s_revert, s_lock, s_lock,  s_stat, s_clone};

/* ── Files ── */

static WCHAR temp[260];

static const WCHAR *temp_file(const WCHAR *name) {
    static WCHAR path[2][300];
    static int which;
    WCHAR *p = path[which ^= 1];
    DWORD n = GetTempPathW(260, temp);
    int i = 0;
    for (DWORD k = 0; k < n && k < 260; k++) p[i++] = temp[k];
    /* GDIP.EXE and GDIP32.EXE may run at once: each its own files. */
    p[i++] = sizeof(void *) == 8 ? L'6' : L'3';
    for (int k = 0; name[k]; k++) p[i++] = name[k];
    p[i] = 0;
    return p;
}

static int write_file(const WCHAR *path, const BYTE *data, DWORD size) {
    HANDLE f = CreateFileW(path, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
    if (f == INVALID_HANDLE) return 0;
    DWORD done = 0;
    WriteFile(f, data, size, &done, 0);
    CloseHandle(f);
    return done == size;
}

static DWORD read_file(const WCHAR *path, BYTE *data, DWORD size) {
    HANDLE f = CreateFileW(path, GENERIC_READ, 0, 0, OPEN_EXISTING, 0, 0);
    if (f == INVALID_HANDLE) return 0;
    DWORD done = 0;
    ReadFile(f, data, size, &done, 0);
    CloseHandle(f);
    return done;
}

static int find_encoder(const WCHAR *mime, GUID *clsid) {
    UINT count = 0, size = 0;
    if (GdipGetImageEncodersSize(&count, &size) != 0 || !count) return 0;
    ImageCodecInfo *codecs = HeapAlloc(GetProcessHeap(), 0, size);
    int found = 0;
    if (GdipGetImageEncoders(count, size, codecs) == 0) {
        for (UINT i = 0; i < count && !found; i++) {
            const WCHAR *m = codecs[i].MimeType;
            int k = 0;
            while (m[k] && m[k] == mime[k]) k++;
            if (!m[k] && !mime[k]) {
                *clsid = codecs[i].Clsid;
                found = 1;
            }
        }
    }
    HeapFree(GetProcessHeap(), 0, codecs);
    return found;
}

/* ── The checks ── */

/* A picture of the four quadrants: red, green / blue, white. */
static void check_quadrants(GpImage *image, int tolerance, int alpha_corner) {
    UINT w = 0, h = 0;
    GdipGetImageWidth(image, &w);
    GdipGetImageHeight(image, &h);
    check(w == 16 && h == 16);
    check(near(pixel(image, 4, 4), RED, tolerance));
    check(near(pixel(image, 12, 4), GREEN, tolerance));
    check(near(pixel(image, 4, 12), BLUE, tolerance));
    check(near(pixel(image, 12, 12), WHITE, tolerance));
    if (alpha_corner) check(pixel(image, 0, 0) == 0x80FF0000u);
}

static void images(void) {
    GpImage *png = 0, *bmp = 0, *jpeg = 0;
    /* From a file. */
    const WCHAR *path = temp_file(L"gdip-test.png");
    check(write_file(path, png_data, sizeof png_data));
    check(GdipCreateBitmapFromFile(path, &png) == 0);
    if (png) check_quadrants(png, 0, 1);
    int format = 0;
    GdipGetImagePixelFormat(png, &format);
    check(format == PixelFormat32bppARGB);
    GUID raw;
    GdipGetImageRawFormat(png, &raw);
    check(raw.Data1 == 0xb96b3caf); /* ImageFormatPNG */
    check(GdipLoadImageFromFile(L"Z:\\no\\such\\file.png", &bmp) != 0);
    /* From a stream. */
    Stream stream = {&stream_vtbl, (BYTE *)bmp_data, sizeof bmp_data, sizeof bmp_data, 0, 1};
    bmp = 0;
    check(GdipCreateBitmapFromStream(&stream, &bmp) == 0);
    if (bmp) check_quadrants(bmp, 0, 0);
    GdipGetImagePixelFormat(bmp, &format);
    check(format == PixelFormat24bppRGB);
    Stream jstream = {&stream_vtbl, (BYTE *)jpeg_data, sizeof jpeg_data, sizeof jpeg_data, 0, 1};
    check(GdipLoadImageFromStream(&jstream, &jpeg) == 0);
    if (jpeg) check_quadrants(jpeg, 24, 0);

    /* Drawn scaled: nearest neighbour gives blocks; bilinear blends. */
    GpGraphics *g;
    GpImage *c = canvas(64, 64, &g);
    GdipSetInterpolationMode(g, InterpolationModeNearestNeighbor);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    GdipDrawImageRectI(g, bmp, 0, 0, 64, 64);
    check(pixel(c, 1, 1) == RED && pixel(c, 31, 31) == RED && pixel(c, 32, 31) == GREEN);
    check(pixel(c, 31, 32) == BLUE && pixel(c, 63, 63) == WHITE);
    GdipSetInterpolationMode(g, InterpolationModeBilinear);
    GdipGraphicsClear(g, 0);
    GdipDrawImageRectI(g, bmp, 0, 0, 64, 64);
    ARGB mid = pixel(c, 32, 10);
    check(pixel(c, 10, 10) == RED && (mid >> 16 & 0xFF) > 0x40 && (mid >> 8 & 0xFF) > 0x40);
    /* At its own size, and a part of it. */
    GdipGraphicsClear(g, 0);
    GdipDrawImageI(g, png, 40, 40);
    check(pixel(c, 44, 44) == RED && pixel(c, 52, 52) == WHITE && pixel(c, 56, 56) == 0);
    GdipDrawImageRectRectI(g, bmp, 0, 0, 4, 4, 8, 8, 8, 8, UnitPixel, 0, 0, 0);
    check(pixel(c, 2, 2) == WHITE);
    /* A colour key makes white transparent. */
    GpImageAttributes *attributes;
    GdipCreateImageAttributes(&attributes);
    GdipSetImageAttributesColorKeys(attributes, 0, 1, WHITE, WHITE);
    GdipGraphicsClear(g, 0);
    GdipDrawImageRectRectI(g, bmp, 0, 0, 16, 16, 0, 0, 16, 16, UnitPixel, attributes, 0, 0);
    check(pixel(c, 12, 12) == 0 && pixel(c, 4, 4) == RED);
    GdipDisposeImageAttributes(attributes);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);

    /* LockBits: read 24-bit rows, write 32-bit ones. */
    BitmapData data;
    Rect r = {8, 0, 8, 8};
    check(GdipBitmapLockBits(bmp, &r, ImageLockModeRead, PixelFormat24bppRGB, &data) == 0);
    check(data.Width == 8 && data.Height == 8 && data.Stride >= 24);
    BYTE *row = data.Scan0;
    check(row[0] == 0 && row[1] == 0xFF && row[2] == 0); /* green, as BGR */
    check(GdipBitmapLockBits(bmp, &r, ImageLockModeRead, PixelFormat24bppRGB, &data) != 0); /* already locked */
    GdipBitmapUnlockBits(bmp, &data);
    check(GdipBitmapLockBits(bmp, 0, ImageLockModeWrite | ImageLockModeRead, PixelFormat32bppARGB, &data) == 0);
    DWORD *pixels = data.Scan0;
    check(pixels[0] == RED && pixels[15 * (data.Stride / 4) + 15] == WHITE);
    pixels[1] = 0xFF123456;
    GdipBitmapUnlockBits(bmp, &data);
    check(pixel(bmp, 1, 0) == 0xFF123456);
    /* A bitmap over this program's memory. */
    static DWORD mine[4 * 4];
    GpImage *over = 0;
    check(GdipCreateBitmapFromScan0(4, 4, 16, PixelFormat32bppARGB, (BYTE *)mine, &over) == 0);
    GdipGetImageGraphicsContext(over, &g);
    GpBrush *blue = solid(BLUE);
    GdipFillRectangleI(g, blue, 1, 1, 2, 2);
    check(mine[5] == BLUE && mine[0] == 0);
    GdipDeleteGraphics(g);
    GdipDisposeImage(over);

    /* Saved as PNG to a file and to a stream, and read back. */
    GUID png_encoder;
    check(find_encoder(L"image/png", &png_encoder));
    const WCHAR *saved = temp_file(L"gdip-saved.png");
    check(GdipSaveImageToFile(png, saved, &png_encoder, 0) == 0);
    GpImage *again = 0;
    check(GdipLoadImageFromFile(saved, &again) == 0);
    if (again) check_quadrants(again, 0, 1);
    GdipDisposeImage(again);
    static BYTE file[4096];
    DWORD size = read_file(saved, file, sizeof file);
    check(size > 8 && file[1] == 'P' && file[2] == 'N' && file[3] == 'G');
    DeleteFileW(saved);
    DeleteFileW(path);
    Stream out = {&stream_vtbl, 0, 0, 0, 0, 1};
    check(GdipSaveImageToStream(bmp, &out, &png_encoder, 0) == 0);
    check(out.size > 8 && out.data[1] == 'P');
    out.position = 0;
    again = 0;
    check(GdipLoadImageFromStream(&out, &again) == 0);
    if (again) check(pixel(again, 1, 0) == 0xFF123456 && pixel(again, 12, 12) == WHITE);
    GdipDisposeImage(again);
    if (out.data) HeapFree(GetProcessHeap(), 0, out.data);
    GdipDeleteBrush(blue);
    GdipDisposeImage(png);
    GdipDisposeImage(bmp);
    GdipDisposeImage(jpeg);
}

/* ── Formats: GIF frames, TIFF pages, JPEG quality and EXIF ── */

static const GUID frame_time = {0x6aedbd6d, 0x3fb5, 0x418a, {0x83, 0xa6, 0x7f, 0x45, 0x22, 0x9d, 0xc8, 0x72}};
static const GUID frame_page = {0x7462dc86, 0x6180, 0x4c7e, {0x8e, 0x3f, 0xee, 0x73, 0x33, 0xa7, 0xa4, 0x83}};
static const GUID encoder_quality = {0x1d5be4b5, 0xfa4a, 0x452d, {0x9c, 0xdd, 0x5d, 0xb3, 0x51, 0x05, 0xe7, 0xeb}};
static const GUID encoder_save_flag = {0x292266fc, 0xac40, 0x47bf, {0x8c, 0xfc, 0xa8, 0x5b, 0x89, 0xa6, 0x55, 0xde}};

static int same_guid(const GUID *a, const GUID *b) {
    const BYTE *x = (const BYTE *)a, *y = (const BYTE *)b;
    for (int i = 0; i < 16; i++)
        if (x[i] != y[i]) return 0;
    return 1;
}

/* The picture turned half round: white, blue / green, red. */
static void check_turned(GpImage *image, int tolerance) {
    check(near(pixel(image, 4, 4), WHITE, tolerance) && near(pixel(image, 12, 4), BLUE, tolerance));
    check(near(pixel(image, 4, 12), GREEN, tolerance) && near(pixel(image, 12, 12), RED, tolerance));
}

/* One LONG encoder parameter. */
static EncoderParameters one_param(const GUID *guid, DWORD *value) {
    EncoderParameters p;
    memset(&p, 0, sizeof p);
    p.Count = 1;
    p.Parameter[0].Guid = *guid;
    p.Parameter[0].NumberOfValues = 1;
    p.Parameter[0].Type = 4; /* EncoderParameterValueTypeLong */
    p.Parameter[0].Value = value;
    return p;
}

static BYTE property_buffer[512];

/* A property's first SHORT, or -1. */
static int short_property(GpImage *image, DWORD id) {
    UINT size = 0;
    if (GdipGetPropertyItemSize(image, id, &size) != 0 || size > sizeof property_buffer) return -1;
    PropertyItem *item = (PropertyItem *)property_buffer;
    if (GdipGetPropertyItem(image, id, size, item) != 0 || item->type != 3) return -1;
    return *(WORD *)item->value;
}

static void formats(void) {
    /* A GIF of two frames, on FrameDimensionTime. */
    Stream gstream = {&stream_vtbl, (BYTE *)gif_data, sizeof gif_data, sizeof gif_data, 0, 1};
    GpImage *gif = 0;
    check(GdipLoadImageFromStream(&gstream, &gif) == 0);
    GUID dim;
    UINT frames = 0;
    check(GdipImageGetFrameDimensionsList(gif, &dim, 1) == 0 && same_guid(&dim, &frame_time));
    check(GdipImageGetFrameCount(gif, &frame_time, &frames) == 0 && frames == 2);
    if (gif) check_quadrants(gif, 0, 0);
    UINT size = 0;
    check(GdipGetPropertyItemSize(gif, 0x5100, &size) == 0); /* PropertyTagFrameDelay */
    PropertyItem *item = (PropertyItem *)property_buffer;
    check(size <= sizeof property_buffer && GdipGetPropertyItem(gif, 0x5100, size, item) == 0);
    check(item->length == 8 && ((DWORD *)item->value)[0] == 10 && ((DWORD *)item->value)[1] == 20);
    check(GdipImageSelectActiveFrame(gif, &frame_time, 1) == 0);
    check_turned(gif, 0);
    check(GdipImageSelectActiveFrame(gif, &frame_time, 2) != 0);
    /* Saved as GIF and read back: the frame shown. */
    GUID gif_encoder;
    check(find_encoder(L"image/gif", &gif_encoder));
    Stream gout = {&stream_vtbl, 0, 0, 0, 0, 1};
    check(GdipSaveImageToStream(gif, &gout, &gif_encoder, 0) == 0);
    check(gout.size > 6 && gout.data[0] == 'G' && gout.data[3] == '8');
    gout.position = 0;
    GpImage *again = 0;
    check(GdipLoadImageFromStream(&gout, &again) == 0);
    if (again) check_turned(again, 0);
    GdipDisposeImage(again);
    if (gout.data) HeapFree(GetProcessHeap(), 0, gout.data);
    GdipDisposeImage(gif);

    /* A TIFF of two pages: RGB, then PackBits RGBA. */
    const WCHAR *tpath = temp_file(L"gdip-pages.tif");
    check(write_file(tpath, tif_data, sizeof tif_data));
    GpImage *tif = 0;
    check(GdipLoadImageFromFile(tpath, &tif) == 0);
    check(GdipImageGetFrameDimensionsList(tif, &dim, 1) == 0 && same_guid(&dim, &frame_page));
    check(GdipImageGetFrameCount(tif, &frame_page, &frames) == 0 && frames == 2);
    if (tif) check_quadrants(tif, 0, 0);
    GpImage *second = 0;
    Stream tstream = {&stream_vtbl, (BYTE *)tif_data, sizeof tif_data, sizeof tif_data, 0, 1};
    check(GdipCreateBitmapFromStream(&tstream, &second) == 0);
    check(GdipImageSelectActiveFrame(second, &frame_page, 1) == 0);
    check_turned(second, 0);
    check(pixel(second, 0, 0) == 0x80FFFFFFu);
    /* Saved as a two-page TIFF: MultiFrame, the next page, Flush. */
    GUID tif_encoder;
    check(find_encoder(L"image/tiff", &tif_encoder));
    const WCHAR *tsaved = temp_file(L"gdip-saved.tif");
    DWORD flag = 18; /* EncoderValueMultiFrame */
    EncoderParameters multi = one_param(&encoder_save_flag, &flag);
    check(GdipSaveImageToFile(tif, tsaved, &tif_encoder, &multi) == 0);
    DWORD page_flag = 23; /* EncoderValueFrameDimensionPage */
    EncoderParameters next = one_param(&encoder_save_flag, &page_flag);
    check(GdipSaveAddImage(tif, second, &next) == 0);
    DWORD flush = 20; /* EncoderValueFlush */
    EncoderParameters end = one_param(&encoder_save_flag, &flush);
    check(GdipSaveAdd(tif, &end) == 0);
    again = 0;
    check(GdipLoadImageFromFile(tsaved, &again) == 0);
    check(GdipImageGetFrameCount(again, &frame_page, &frames) == 0 && frames == 2);
    if (again) check_quadrants(again, 0, 0);
    check(GdipImageSelectActiveFrame(again, &frame_page, 1) == 0);
    if (again) check_turned(again, 0);
    check(pixel(again, 0, 0) == 0x80FFFFFFu);
    GdipDisposeImage(again);
    GdipDisposeImage(second);
    GdipDisposeImage(tif);
    DeleteFileW(tsaved);
    DeleteFileW(tpath);

    /* JPEG: its encoder takes a quality; lower makes a smaller file. */
    GUID jpeg_encoder;
    check(find_encoder(L"image/jpeg", &jpeg_encoder));
    UINT list_size = 0;
    check(GdipGetEncoderParameterListSize(0, &jpeg_encoder, &list_size) == 0 && list_size > sizeof(EncoderParameters));
    EncoderParameters *list = HeapAlloc(GetProcessHeap(), 0, list_size);
    check(GdipGetEncoderParameterList(0, &jpeg_encoder, list_size, list) == 0);
    int has_quality = 0;
    for (UINT i = 0; list && i < list->Count && i < 8; i++)
        if (same_guid(&list->Parameter[i].Guid, &encoder_quality)) has_quality = list->Parameter[i].Type == 6;
    check(has_quality);
    HeapFree(GetProcessHeap(), 0, list);
    GpImage *bmp = 0;
    Stream bstream = {&stream_vtbl, (BYTE *)bmp_data, sizeof bmp_data, sizeof bmp_data, 0, 1};
    GdipCreateBitmapFromStream(&bstream, &bmp);
    DWORD sizes[2];
    DWORD qualities[2] = {95, 5};
    for (int i = 0; i < 2; i++) {
        EncoderParameters q = one_param(&encoder_quality, &qualities[i]);
        Stream jout = {&stream_vtbl, 0, 0, 0, 0, 1};
        check(GdipSaveImageToStream(bmp, &jout, &jpeg_encoder, &q) == 0);
        sizes[i] = jout.size;
        jout.position = 0;
        again = 0;
        check(GdipLoadImageFromStream(&jout, &again) == 0);
        if (again && i == 0) check_quadrants(again, 24, 0);
        GdipDisposeImage(again);
        if (jout.data) HeapFree(GetProcessHeap(), 0, jout.data);
    }
    check(sizes[1] < sizes[0]);

    /* EXIF: a JPEG's Orientation and Make; changed and saved, kept. */
    Stream estream = {&stream_vtbl, (BYTE *)exif_data, sizeof exif_data, sizeof exif_data, 0, 1};
    GpImage *exif = 0;
    check(GdipLoadImageFromStream(&estream, &exif) == 0);
    UINT count = 0;
    check(GdipGetPropertyCount(exif, &count) == 0 && count >= 2);
    check(short_property(exif, 0x0112) == 6);
    check(GdipGetPropertyItemSize(exif, 0x010F, &size) == 0 && GdipGetPropertyItem(exif, 0x010F, size, item) == 0);
    check(item->type == 2 && item->length == 4 && ((char *)item->value)[0] == 'O' && ((char *)item->value)[2] == 'W');
    check(GdipGetPropertyItemSize(exif, 0x9003, &size) == 19); /* PropertyNotFound */
    WORD turned = 3;
    PropertyItem orientation = {0x0112, 2, 3, &turned};
    check(GdipSetPropertyItem(exif, &orientation) == 0);
    Stream eout = {&stream_vtbl, 0, 0, 0, 0, 1};
    check(GdipSaveImageToStream(exif, &eout, &jpeg_encoder, 0) == 0);
    eout.position = 0;
    again = 0;
    check(GdipLoadImageFromStream(&eout, &again) == 0);
    check(short_property(again, 0x0112) == 3);
    if (again) check_quadrants(again, 24, 0);
    GdipDisposeImage(again);
    if (eout.data) HeapFree(GetProcessHeap(), 0, eout.data);
    GdipDisposeImage(exif);
    GdipDisposeImage(bmp);
}

/* ── Metafiles: played, and recorded ── */

static void check_big_quadrants(GpImage *c, ARGB bottom_right) {
    check(pixel(c, 8, 8) == RED && pixel(c, 24, 8) == GREEN);
    check(pixel(c, 8, 24) == BLUE && pixel(c, 24, 24) == bottom_right);
}

static void metafiles(void) {
    GpGraphics *g;
    GpImage *c = canvas(32, 32, &g);
    /* GDI records, through a mapping mode; drawn twice as big. */
    const WCHAR *path = temp_file(L"gdip-quad.emf");
    check(write_file(path, emf_data, sizeof emf_data));
    GpImage *emf = 0;
    check(GdipCreateMetafileFromFile(path, &emf) == 0);
    int type = 0;
    check(GdipGetImageType(emf, &type) == 0 && type == 2); /* ImageTypeMetafile */
    static BYTE header[140];
    check(GdipGetMetafileHeaderFromMetafile(emf, header) == 0);
    check(*(int *)header == 3 && *(int *)(header + 32) == 16 && *(int *)(header + 36) == 16); /* MetafileTypeEmf */
    UINT w = 0;
    GdipGetImageWidth(emf, &w);
    check(w == 16);
    GdipDrawImageRectI(g, emf, 0, 0, 32, 32);
    check_big_quadrants(c, WHITE);
    GdipDisposeImage(emf);
    DeleteFileW(path);

    /* EMF+ records: a clear, rectangles, a transform, a brush object. */
    GdipGraphicsClear(g, 0);
    Stream pstream = {&stream_vtbl, (BYTE *)emfplus_data, sizeof emfplus_data, sizeof emfplus_data, 0, 1};
    GpImage *plus = 0;
    check(GdipLoadImageFromStream(&pstream, &plus) == 0);
    check(GdipGetMetafileHeaderFromMetafile(plus, header) == 0 && *(int *)header == 4); /* EmfPlusOnly */
    GdipDrawImageRectI(g, plus, 0, 0, 32, 32);
    check_big_quadrants(c, WHITE);
    GdipDisposeImage(plus);

    /* Recorded to a file through a Graphics, then played. */
    const WCHAR *recorded = temp_file(L"gdip-recorded.emf");
    HDC screen = GetDC(0);
    RectF frame = {0, 0, 16, 16};
    GpImage *mf = 0;
    check(GdipRecordMetafileFileName(recorded, screen, 5, &frame, UnitPixel, 0, &mf) == 0); /* EmfTypeEmfPlusDual */
    ReleaseDC(0, screen);
    GpGraphics *rg = 0;
    check(GdipGetImageGraphicsContext(mf, &rg) == 0);
    GpBrush *red = solid(RED), *green = solid(GREEN), *blue = solid(BLUE);
    GdipFillRectangleI(rg, red, 0, 0, 8, 8);
    GdipTranslateWorldTransform(rg, 8, 0, MatrixOrderPrepend);
    GdipFillRectangleI(rg, green, 0, 0, 8, 8);
    GdipResetWorldTransform(rg);
    GdipFillRectangleI(rg, blue, 0, 8, 8, 8);
    GpPen *thick = pen(BLACK, 4);
    GdipDrawLineI(rg, thick, 8, 12, 16, 12);
    check(GdipDeleteGraphics(rg) == 0);
    GdipGraphicsClear(g, 0);
    GdipDrawImageRectI(g, mf, 0, 0, 32, 32);
    check_big_quadrants(c, BLACK);
    check(pixel(c, 24, 30) == 0);
    GdipDisposeImage(mf);
    /* The file holds it. */
    mf = 0;
    check(GdipCreateMetafileFromFile(recorded, &mf) == 0);
    check(GdipGetMetafileHeaderFromMetafile(mf, header) == 0 && *(int *)header == 5); /* EmfPlusDual */
    GdipGraphicsClear(g, 0);
    GdipDrawImageRectI(g, mf, 0, 0, 32, 32);
    check_big_quadrants(c, BLACK);
    GdipDisposeImage(mf);
    DeleteFileW(recorded);
    GdipDeletePen(thick);
    GdipDeleteBrush(red);
    GdipDeleteBrush(green);
    GdipDeleteBrush(blue);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

/* ── Multi-frame saves to streams, JPEG layouts (#179) ── */

static const GUID encoder_transformation = {0x8d0eb2d1, 0xa58e, 0x4ea8, {0xaa, 0x14, 0x10, 0x80, 0x74, 0xb7, 0xb6, 0xf9}};
static const GUID encoder_render_method = {0x6d42c53a, 0x229a, 0x4825, {0x8b, 0xb7, 0x5c, 0x99, 0xe2, 0xb9, 0xa8, 0xb8}};

/* A JPEG's frame marker (0xC0 baseline, 0xC2 progressive) and its
 * luminance sampling factors, or 0. */
static int jpeg_frame(const BYTE *data, DWORD size, int *sampling) {
    DWORD at = 2;
    while (at + 12 < size && data[at] == 0xFF) {
        BYTE marker = data[at + 1];
        if (marker == 0xC0 || marker == 0xC2) {
            *sampling = data[at + 11];
            return marker;
        }
        at += 2 + (data[at + 2] << 8 | data[at + 3]);
    }
    return 0;
}

static void multi_frames(void) {
    DWORD multi_flag = 18, time_flag = 21, page_flag = 23, flush_flag = 20; /* EncoderValue */
    EncoderParameters multi = one_param(&encoder_save_flag, &multi_flag);
    EncoderParameters next_time = one_param(&encoder_save_flag, &time_flag);
    EncoderParameters next_page = one_param(&encoder_save_flag, &page_flag);
    EncoderParameters flush = one_param(&encoder_save_flag, &flush_flag);
    /* A GIF of the two frames, written to a stream as each comes: a
     * whole file after the first. */
    Stream gstream = {&stream_vtbl, (BYTE *)gif_data, sizeof gif_data, sizeof gif_data, 0, 1};
    Stream gstream2 = gstream;
    GpImage *gif = 0, *turned = 0, *again = 0;
    check(GdipLoadImageFromStream(&gstream, &gif) == 0);
    check(GdipLoadImageFromStream(&gstream2, &turned) == 0);
    check(GdipImageSelectActiveFrame(turned, &frame_time, 1) == 0);
    GUID gif_encoder;
    check(find_encoder(L"image/gif", &gif_encoder));
    Stream gout = {&stream_vtbl, 0, 0, 0, 0, 1};
    check(GdipSaveImageToStream(gif, &gout, &gif_encoder, &multi) == 0);
    check(gout.size > 6 && gout.data[gout.size - 1] == 0x3B); /* the trailer */
    DWORD first_size = gout.size;
    check(GdipSaveAddImage(gif, turned, &next_time) == 0);
    check(gout.size > first_size && gout.data[gout.size - 1] == 0x3B);
    check(GdipSaveAdd(gif, &flush) == 0);
    gout.position = 0;
    UINT frames = 0;
    check(GdipLoadImageFromStream(&gout, &again) == 0);
    check(GdipImageGetFrameCount(again, &frame_time, &frames) == 0 && frames == 2);
    if (again) check_quadrants(again, 0, 0);
    check(GdipImageSelectActiveFrame(again, &frame_time, 1) == 0);
    if (again) check_turned(again, 0);
    UINT size = 0;
    PropertyItem *item = (PropertyItem *)property_buffer;
    check(GdipGetPropertyItemSize(again, 0x5100, &size) == 0 && size <= sizeof property_buffer);
    check(GdipGetPropertyItem(again, 0x5100, size, item) == 0);
    check(item->length == 8 && ((DWORD *)item->value)[0] == 10 && ((DWORD *)item->value)[1] == 20);
    GdipDisposeImage(again);
    GdipDisposeImage(turned);
    GdipDisposeImage(gif);
    if (gout.data) HeapFree(GetProcessHeap(), 0, gout.data);

    /* A TIFF to a stream: the page shown added with SaveAdd; two pages
     * there before the Flush. */
    Stream tstream = {&stream_vtbl, (BYTE *)tif_data, sizeof tif_data, sizeof tif_data, 0, 1};
    GpImage *tif = 0;
    check(GdipLoadImageFromStream(&tstream, &tif) == 0);
    GUID tif_encoder;
    check(find_encoder(L"image/tiff", &tif_encoder));
    Stream tout = {&stream_vtbl, 0, 0, 0, 0, 1};
    check(GdipSaveImageToStream(tif, &tout, &tif_encoder, &multi) == 0);
    check(GdipImageSelectActiveFrame(tif, &frame_page, 1) == 0);
    check(GdipSaveAdd(tif, &next_page) == 0);
    Stream so_far = tout;
    so_far.position = 0;
    again = 0;
    check(GdipLoadImageFromStream(&so_far, &again) == 0);
    check(GdipImageGetFrameCount(again, &frame_page, &frames) == 0 && frames == 2);
    if (again) check_quadrants(again, 0, 0);
    check(GdipImageSelectActiveFrame(again, &frame_page, 1) == 0);
    if (again) check_turned(again, 0);
    GdipDisposeImage(again);
    check(GdipSaveAdd(tif, &flush) == 0);
    check(GdipSaveAdd(tif, &flush) != 0); /* over */
    GdipDisposeImage(tif);
    if (tout.data) HeapFree(GetProcessHeap(), 0, tout.data);

    /* JPEG: progressive when the render method asks. */
    GUID jpeg_encoder;
    check(find_encoder(L"image/jpeg", &jpeg_encoder));
    GpImage *bmp = 0;
    Stream bstream = {&stream_vtbl, (BYTE *)bmp_data, sizeof bmp_data, sizeof bmp_data, 0, 1};
    check(GdipCreateBitmapFromStream(&bstream, &bmp) == 0);
    DWORD progressive = 11; /* EncoderValueRenderProgressive */
    EncoderParameters render = one_param(&encoder_render_method, &progressive);
    Stream pout = {&stream_vtbl, 0, 0, 0, 0, 1};
    check(GdipSaveImageToStream(bmp, &pout, &jpeg_encoder, &render) == 0);
    int sampling = 0;
    check(jpeg_frame(pout.data, pout.size, &sampling) == 0xC2 && sampling == 0x22);
    pout.position = 0;
    again = 0;
    check(GdipLoadImageFromStream(&pout, &again) == 0);
    if (again) check_quadrants(again, 24, 0);
    GdipDisposeImage(again);
    if (pout.data) HeapFree(GetProcessHeap(), 0, pout.data);
    /* Turned half round: the file keeps its own sampling (quad.jpg's
     * is 4:4:4). */
    int source_sampling = 0;
    check(jpeg_frame(jpeg_data, sizeof jpeg_data, &source_sampling) == 0xC0);
    Stream jstream = {&stream_vtbl, (BYTE *)jpeg_data, sizeof jpeg_data, sizeof jpeg_data, 0, 1};
    GpImage *jpeg = 0;
    check(GdipLoadImageFromStream(&jstream, &jpeg) == 0);
    DWORD half = 14; /* EncoderValueTransformRotate180 */
    EncoderParameters turn = one_param(&encoder_transformation, &half);
    Stream jout = {&stream_vtbl, 0, 0, 0, 0, 1};
    check(GdipSaveImageToStream(jpeg, &jout, &jpeg_encoder, &turn) == 0);
    check(jpeg_frame(jout.data, jout.size, &sampling) == 0xC0 && sampling == source_sampling);
    jout.position = 0;
    again = 0;
    check(GdipLoadImageFromStream(&jout, &again) == 0);
    if (again) check_turned(again, 24);
    GdipDisposeImage(again);
    GdipDisposeImage(jpeg);
    GdipDisposeImage(bmp);
    if (jout.data) HeapFree(GetProcessHeap(), 0, jout.data);
}

/* ── Metafiles: text, bitmaps, regions, clips, EMF only (#178) ── */

/* Opaque dark pixels in a box. */
static int dark(GpImage *c, int x0, int y0, int x1, int y1) {
    int n = 0;
    for (int y = y0; y < y1; y++)
        for (int x = x0; x < x1; x++) {
            ARGB p = pixel(c, x, y);
            if (p >> 24 > 0x80 && (p >> 16 & 0xFF) < 0x60 && (p >> 8 & 0xFF) < 0x60 && (p & 0xFF) < 0x60) n++;
        }
    return n;
}

static void metafile_text(void) {
    GpGraphics *g;
    GpImage *c = canvas(32, 32, &g);
    /* EMF+: a font object and DrawString, on white. */
    Stream ts = {&stream_vtbl, (BYTE *)textplus_data, sizeof textplus_data, sizeof textplus_data, 0, 1};
    GpImage *mf = 0;
    check(GdipLoadImageFromStream(&ts, &mf) == 0);
    GdipDrawImageRectI(g, mf, 0, 0, 32, 32);
    check(dark(c, 0, 0, 32, 32) > 10);
    check(pixel(c, 30, 30) == WHITE);
    GdipDisposeImage(mf);
    /* GDI: ExtTextOutW on the left, StretchDIBits on the right. */
    GdipGraphicsClear(g, 0);
    Stream gs = {&stream_vtbl, (BYTE *)gditext_data, sizeof gditext_data, sizeof gditext_data, 0, 1};
    mf = 0;
    check(GdipLoadImageFromStream(&gs, &mf) == 0);
    GdipDrawImageRectI(g, mf, 0, 0, 32, 32);
    check(dark(c, 0, 0, 16, 32) > 10);
    check(pixel(c, 24, 8) == RED && pixel(c, 24, 24) == BLUE);
    GdipDisposeImage(mf);

    /* Recorded: a region of two rectangles, a fill through a round clip,
     * a string clipped to its layout rectangle; as EMF+ and as EMF only. */
    GpBrush *red = solid(RED), *blue = solid(BLUE), *black = solid(BLACK);
    GpFontFamily *family = 0;
    check(GdipCreateFontFamilyFromName(L"Arial", 0, &family) == 0);
    GpFont *font = 0;
    check(GdipCreateFont(family, 16.0f, FontStyleRegular, UnitPixel, &font) == 0);
    for (int type = 5; type >= 3; type -= 2) { /* EmfTypeEmfPlusDual, EmfTypeEmfOnly */
        const WCHAR *path = temp_file(L"gdip-shapes.emf");
        HDC screen = GetDC(0);
        RectF frame = {0, 0, 32, 32};
        GpImage *rec = 0;
        check(GdipRecordMetafileFileName(path, screen, type, &frame, UnitPixel, 0, &rec) == 0);
        ReleaseDC(0, screen);
        GpGraphics *rg = 0;
        check(GdipGetImageGraphicsContext(rec, &rg) == 0);
        GdipGraphicsClear(rg, WHITE);
        Rect left = {0, 0, 8, 8}, right = {24, 0, 8, 8};
        GpRegion *two = 0;
        GdipCreateRegionRectI(&left, &two);
        GdipCombineRegionRectI(two, &right, CombineModeUnion);
        check(GdipFillRegion(rg, red, two) == 0);
        GpPath *circle = 0;
        GdipCreatePath(FillModeAlternate, &circle);
        GdipAddPathEllipseI(circle, 0, 8, 16, 16);
        GdipSetClipPath(rg, circle, CombineModeReplace);
        GdipFillRectangleI(rg, blue, 0, 8, 16, 16);
        GdipResetClip(rg);
        RectF box = {16, 16, 8, 16};
        check(GdipDrawString(rg, L"WWW", 3, font, &box, 0, black) == 0);
        check(GdipDeleteGraphics(rg) == 0);
        GdipDisposeImage(rec);
        rec = 0;
        check(GdipCreateMetafileFromFile(path, &rec) == 0);
        static BYTE header[140];
        check(GdipGetMetafileHeaderFromMetafile(rec, header) == 0 && *(int *)header == type);
        GdipGraphicsClear(g, 0);
        GdipDrawImageRectI(g, rec, 0, 0, 32, 32);
        check(pixel(c, 4, 4) == RED && pixel(c, 28, 4) == RED && pixel(c, 16, 4) == WHITE);
        check(pixel(c, 8, 16) == BLUE && pixel(c, 1, 9) == WHITE);
        check(dark(c, 16, 16, 24, 32) > 5 && dark(c, 24, 16, 32, 32) == 0);
        GdipDisposeImage(rec);
        GdipDeletePath(circle);
        GdipDeleteRegion(two);
        DeleteFileW(path);
    }
    GdipDeleteFont(font);
    GdipDeleteFontFamily(family);
    GdipDeleteBrush(red);
    GdipDeleteBrush(blue);
    GdipDeleteBrush(black);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

/* ── Metafiles: the rest of GDI's records (#187) ── */

/* gdimore.emf, 64x64 in cells of 16: round rectangle, pie, chord,
 * clockwise arc; regions filled, inverted and framed, MaskBlt, PlgBlt,
 * TransparentBlt; monochrome and colour pattern brushes, XOR, DSTINVERT;
 * a hatched pen, PolyDraw, AngleArc, ArcTo (gdip_images.py). */
static void metafile_records(void) {
    GpGraphics *g;
    GpImage *c = canvas(64, 64, &g);
    Stream ms = {&stream_vtbl, (BYTE *)gdimore_data, sizeof gdimore_data, sizeof gdimore_data, 0, 1};
    GpImage *mf = 0;
    check(GdipLoadImageFromStream(&ms, &mf) == 0);
    GdipDrawImageRectI(g, mf, 0, 0, 64, 64);
    const ARGB CYAN = 0xFF00FFFFu;
    /* Row 1. */
    check(pixel(c, 0, 0) == 0 && pixel(c, 8, 8) == RED && pixel(c, 8, 1) == RED);
    check(pixel(c, 27, 4) == RED && pixel(c, 20, 12) == 0);
    check(pixel(c, 44, 3) == RED && pixel(c, 41, 6) == 0);
    check(dark(c, 59, 11, 62, 14) > 0 && dark(c, 59, 1, 62, 4) == 0);
    /* Row 2. */
    check(pixel(c, 4, 20) == CYAN && pixel(c, 12, 20) == RED);
    check(pixel(c, 1, 28) == BLUE && pixel(c, 8, 24) == BLUE && pixel(c, 8, 28) == 0);
    check(pixel(c, 18, 20) == GREEN && pixel(c, 22, 20) == RED && pixel(c, 28, 28) == RED);
    check(pixel(c, 40, 20) == RED && pixel(c, 44, 24) == GREEN && pixel(c, 36, 24) == BLUE && pixel(c, 33, 17) == 0);
    check(pixel(c, 52, 24) == RED && pixel(c, 60, 24) == 0);
    /* Row 3. */
    check(pixel(c, 0, 32) == BLUE && pixel(c, 1, 32) == RED && pixel(c, 0, 33) == RED);
    check(pixel(c, 16, 32) == RED && pixel(c, 17, 32) == GREEN && pixel(c, 16, 33) == BLUE && pixel(c, 17, 33) == WHITE);
    check(pixel(c, 36, 40) == CYAN && pixel(c, 44, 40) == RED);
    check(pixel(c, 52, 40) == CYAN && pixel(c, 60, 40) == RED);
    /* Row 4. */
    int black = 0, clear = 0;
    for (int y = 54; y < 58; y++)
        for (int x = 1; x < 15; x++) {
            ARGB p = pixel(c, x, y);
            black += p == BLACK;
            clear += p == 0;
        }
    check(black > 4 && clear > 4);
    check(dark(c, 22, 49, 26, 52) > 0 && dark(c, 22, 54, 26, 57) == 0 && dark(c, 22, 59, 26, 62) > 0);
    check(dark(c, 38, 48, 42, 52) > 0 && dark(c, 38, 59, 42, 63) == 0);
    check(dark(c, 50, 47, 53, 50) > 0);
    GdipDisposeImage(mf);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

/* ── Metafiles: fonts the program added (#188) ── */

/* Dark pixels when the metafile plays onto white. */
static int box_ink(GpGraphics *g, GpImage *c, const BYTE *data, DWORD size) {
    Stream s = {&stream_vtbl, (BYTE *)data, size, size, 0, 1};
    GpImage *mf = 0;
    check(GdipLoadImageFromStream(&s, &mf) == 0);
    GdipGraphicsClear(g, WHITE);
    GdipDrawImageRectI(g, mf, 0, 0, 32, 32);
    GdipDisposeImage(mf);
    return dark(c, 0, 0, 32, 32);
}

/* boxfont.ttf's "OTW Box" has one glyph, "I", a box 20 by 16 pixels at
 * 20 pixels to the em. textbox.emf draws it with EMF+ DrawString,
 * gdibox.emf with GDI ExtTextOutW: a fallback font's thin "I" until the
 * program adds the font, then the box. */
static void private_fonts(void) {
    GpGraphics *g;
    GpImage *c = canvas(32, 32, &g);
    check(box_ink(g, c, textbox_data, sizeof textbox_data) < 150);
    check(box_ink(g, c, gdibox_data, sizeof gdibox_data) < 150);
    const WCHAR *path = temp_file(L"gdip-box.ttf");
    check(write_file(path, boxfont_data, sizeof boxfont_data));
    /* GDI's records see AddFontResourceEx's private fonts. */
    check(AddFontResourceExW(path, FR_PRIVATE, 0) == 1);
    check(box_ink(g, c, gdibox_data, sizeof gdibox_data) > 250);
    RemoveFontResourceExW(path, FR_PRIVATE, 0);
    /* EMF+ records see a private font collection's. */
    GpFontCollection *fonts = 0;
    check(GdipNewPrivateFontCollection(&fonts) == 0);
    check(GdipPrivateAddFontFile(fonts, path) == 0);
    check(box_ink(g, c, textbox_data, sizeof textbox_data) > 250);
    GdipDeletePrivateFontCollection(&fonts);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

static void shapes(void) {
    GpGraphics *g;
    GpImage *c = canvas(120, 120, &g);
    GpBrush *red = solid(RED), *blue = solid(BLUE);
    /* A rectangle covers its pixels and no more. */
    GdipFillRectangleI(g, red, 10, 10, 20, 20);
    check(pixel(c, 10, 10) == RED && pixel(c, 29, 29) == RED);
    check(pixel(c, 30, 29) == 0 && pixel(c, 9, 10) == 0);
    /* Antialiased: an ellipse's edge is partly covered. */
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipFillEllipseI(g, blue, 40, 0, 60, 60);
    ARGB edge = pixel(c, 70, 0);
    check(pixel(c, 70, 30) == BLUE && pixel(c, 41, 1) == 0);
    check((edge >> 24) > 0x10 && (edge >> 24) < 0xF0);
    /* Aliased: only whole pixels. */
    GdipSetSmoothingMode(g, SmoothingModeNone);
    GdipGraphicsClear(g, 0);
    GdipFillEllipseI(g, blue, 40, 0, 60, 60);
    int partial = 0;
    for (int x = 40; x < 100; x++) {
        DWORD a = pixel(c, x, 5) >> 24;
        if (a != 0 && a != 0xFF) partial++;
    }
    check(partial == 0 && pixel(c, 70, 30) == BLUE);
    /* A pie: the quarter from 0 to 90 degrees, clockwise (down). */
    GdipGraphicsClear(g, 0);
    GdipFillPieI(g, red, 0, 0, 100, 100, 0.0f, 90.0f);
    check(pixel(c, 70, 70) == RED && pixel(c, 30, 70) == 0 && pixel(c, 70, 30) == 0);
    /* A polygon by its fill mode: a pentagram's middle is empty when
     * alternate, filled when winding. */
    static const POINT star[5] = {{50, 0}, {79, 90}, {2, 34}, {98, 34}, {21, 90}};
    GdipGraphicsClear(g, 0);
    GdipFillPolygonI(g, red, star, 5, FillModeAlternate);
    check(pixel(c, 50, 50) == 0 && pixel(c, 50, 10) == RED);
    GdipFillPolygonI(g, red, star, 5, FillModeWinding);
    check(pixel(c, 50, 50) == RED);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
    GdipDeleteBrush(red);
    GdipDeleteBrush(blue);
}

static void pens(void) {
    GpGraphics *g;
    GpImage *c = canvas(120, 120, &g);
    /* Widths: 1 pixel, then 5 about the line. */
    GpPen *thin = pen(BLUE, 1.0f), *thick = pen(RED, 5.0f);
    GdipDrawLineI(g, thin, 10, 5, 100, 5);
    check(pixel(c, 50, 5) == BLUE && pixel(c, 50, 4) == 0 && pixel(c, 50, 6) == 0);
    check(pixel(c, 11, 5) == BLUE && pixel(c, 99, 5) == BLUE);
    GdipDrawLineI(g, thick, 10, 20, 100, 20);
    check(pixel(c, 50, 18) == RED && pixel(c, 50, 22) == RED && pixel(c, 50, 24) == 0 && pixel(c, 50, 16) == 0);
    /* An outline includes both edges. */
    GdipDrawRectangleI(g, thin, 10, 30, 20, 20);
    check(pixel(c, 10, 40) == BLUE && pixel(c, 30, 40) == BLUE && pixel(c, 20, 50) == BLUE && pixel(c, 20, 40) == 0);
    /* Dashes: 3 widths on, 1 off. */
    GpPen *dash = pen(BLUE, 2.0f);
    GdipSetPenDashStyle(dash, DashStyleDash);
    GdipDrawLineI(g, dash, 40, 60, 110, 60);
    check(pixel(c, 42, 60) == BLUE && pixel(c, 47, 60) == 0 && pixel(c, 49, 60) == BLUE);
    /* Caps: square ones reach half the width past the ends; round too. */
    GpPen *capped = pen(RED, 8.0f);
    GdipSetPenLineCap197819(capped, LineCapSquare, LineCapRound, 0);
    GdipDrawLineI(g, capped, 50, 80, 80, 80);
    check(pixel(c, 47, 80) == RED && pixel(c, 44, 80) == 0);
    check(pixel(c, 83, 80) == RED && pixel(c, 83, 77) == 0);
    /* Joins: a miter fills the corner, a bevel cuts it. */
    static const POINT corner[3] = {{10, 70}, {30, 70}, {30, 90}};
    GpPen *join = pen(BLUE, 8.0f);
    GdipSetPenLineJoin(join, LineJoinMiter);
    GdipDrawLinesI(g, join, corner, 3);
    check(pixel(c, 33, 67) == BLUE);
    GdipGraphicsClear(g, 0);
    GdipSetPenLineJoin(join, LineJoinBevel);
    GdipDrawLinesI(g, join, corner, 3);
    check(pixel(c, 33, 67) == 0 && pixel(c, 30, 70) == BLUE);
    /* Arcs and Béziers. */
    GdipGraphicsClear(g, 0);
    GdipDrawArcI(g, thin, 0, 0, 100, 100, 180.0f, 90.0f);
    check(pixel(c, 0, 45) == BLUE && pixel(c, 45, 0) == BLUE && pixel(c, 99, 50) == 0);
    GdipDrawBezierI(g, thin, 10, 110, 40, 80, 70, 80, 100, 110);
    check(pixel(c, 11, 109) == BLUE || pixel(c, 11, 110) == BLUE);
    GdipDeletePen(thin);
    GdipDeletePen(thick);
    GdipDeletePen(dash);
    GdipDeletePen(capped);
    GdipDeletePen(join);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

/* What GDI+ draws with a pen besides its width (#170), at the sizes
 * Windows gives them (GdipWidenPath's shapes as Wine's tests recorded
 * them): compound bands, an inset pen, a pen scaled one way, anchor caps,
 * an adjustable arrow and a custom cap; a path gradient from a path. */
static void pen_shapes(void) {
    GpGraphics *g;
    GpImage *c = canvas(120, 120, &g);
    /* Compound: 10 wide, bands at 0-30% and 70-100% across: y 15-18 and
     * 22-25 about y = 20, nothing between. */
    static const float bands[4] = {0.0f, 0.3f, 0.7f, 1.0f};
    GpPen *compound = pen(BLUE, 10.0f);
    check(GdipSetPenCompoundArray(compound, bands, 3) != 0); /* an odd count */
    check(GdipSetPenCompoundArray(compound, bands, 4) == 0);
    GdipDrawLineI(g, compound, 5, 20, 35, 20);
    check(pixel(c, 20, 16) == BLUE && pixel(c, 20, 24) == BLUE);
    check(pixel(c, 20, 20) == 0 && pixel(c, 20, 13) == 0 && pixel(c, 20, 27) == 0);
    /* Inset: a 6-wide outline of a square, all inside it. */
    GdipGraphicsClear(g, 0);
    GpPen *inset = pen(RED, 6.0f);
    check(GdipSetPenMode(inset, PenAlignmentInset) == 0);
    GdipDrawRectangleI(g, inset, 5, 5, 30, 30);
    check(pixel(c, 20, 6) == RED && pixel(c, 20, 10) == RED && pixel(c, 30, 20) == RED);
    check(pixel(c, 20, 4) == 0 && pixel(c, 20, 12) == 0 && pixel(c, 36, 20) == 0);
    /* A pen scaled (1, 4): 8 across a horizontal line, 2 across a
     * vertical one. */
    GpPen *scaled = pen(BLUE, 2.0f);
    check(GdipScalePenTransform(scaled, 1.0f, 4.0f, MatrixOrderPrepend) == 0);
    GdipDrawLineI(g, scaled, 5, 50, 40, 50);
    check(pixel(c, 20, 47) == BLUE && pixel(c, 20, 53) == BLUE && pixel(c, 20, 56) == 0);
    GdipDrawLineI(g, scaled, 60, 5, 60, 55);
    check(pixel(c, 60, 30) == BLUE && pixel(c, 62, 30) == 0 && pixel(c, 57, 30) == 0);
    /* A square anchor √2 widths across: 30 wide, x and y 38.8-81.2 about
     * (60, 60). */
    GdipGraphicsClear(g, 0);
    GpPen *square = pen(RED, 30.0f);
    GdipSetPenEndCap(square, LineCapSquareAnchor);
    GdipDrawLineI(g, square, 10, 60, 60, 60);
    check(pixel(c, 81, 60) == RED && pixel(c, 82, 60) == 0);
    check(pixel(c, 70, 39) == RED && pixel(c, 70, 38) == 0);
    /* An arrow anchor: tip on the end, 10√3 long, 20 across. */
    GdipGraphicsClear(g, 0);
    GpPen *arrow = pen(RED, 10.0f);
    GdipSetPenEndCap(arrow, LineCapArrowAnchor);
    GdipDrawLineI(g, arrow, 10, 100, 100, 100);
    check(pixel(c, 99, 100) == RED && pixel(c, 101, 100) == 0);
    check(pixel(c, 84, 91) == RED && pixel(c, 84, 89) == 0);
    /* An adjustable arrow (4, 4, filled, middle inset 1) at both ends of
     * a 1-wide line: two units a width; the line a width short. */
    GdipGraphicsClear(g, 0);
    GpCustomLineCap *adjustable = 0;
    check(GdipCreateAdjustableArrowCap(4.0f, 4.0f, 1, &adjustable) == 0);
    float base_inset = 0;
    GdipGetCustomLineCapBaseInset(adjustable, &base_inset);
    check(base_inset == 1.0f);
    GdipSetAdjustableArrowCapMiddleInset(adjustable, 1.0f);
    GpPen *capped = pen(RED, 1.0f);
    check(GdipSetPenCustomStartCap(capped, adjustable) == 0 && GdipSetPenCustomEndCap(capped, adjustable) == 0);
    GdipDrawLineI(g, capped, 5, 10, 25, 10);
    check(pixel(c, 6, 10) == RED && pixel(c, 12, 7) == RED && pixel(c, 12, 13) == RED);
    check(pixel(c, 14, 7) == 0 && pixel(c, 4, 10) == 0 && pixel(c, 15, 10) == RED && pixel(c, 18, 7) == RED);
    /* A custom cap from a fill path: a box two across, one out, at width
     * scale 2 on a 2-wide line: x 60-64, y 26-34 past (60, 30). */
    GpPath *box;
    GdipCreatePath(FillModeAlternate, &box);
    GdipAddPathRectangleI(box, -1, 0, 2, 1);
    GpCustomLineCap *custom = 0;
    check(GdipCreateCustomLineCap(box, 0, LineCapFlat, 0.0f, &custom) == 0);
    GdipSetCustomLineCapWidthScale(custom, 2.0f);
    GpPen *boxed = pen(BLUE, 2.0f);
    GdipSetPenCustomEndCap(boxed, custom);
    GdipDrawLineI(g, boxed, 40, 30, 60, 30);
    check(pixel(c, 63, 27) == BLUE && pixel(c, 63, 33) == BLUE && pixel(c, 65, 30) == 0 && pixel(c, 59, 27) == 0);
    /* A path gradient from an ellipse's path: centred on the mean of its
     * 13 points (700/13, 25), white there, to black at the curve. */
    GdipGraphicsClear(g, 0);
    GpPath *ellipse;
    GdipCreatePath(FillModeAlternate, &ellipse);
    GdipAddPathEllipseI(ellipse, 0, 0, 100, 50);
    GpBrush *gradient = 0;
    check(GdipCreatePathGradientFromPath(ellipse, &gradient) == 0);
    PointF center = {0, 0};
    GdipGetPathGradientCenterPoint(gradient, &center);
    check(center.X > 53.84f && center.X < 53.85f && center.Y > 24.99f && center.Y < 25.01f);
    ARGB black = BLACK;
    int one = 1;
    GdipSetPathGradientSurroundColorsWithCount(gradient, &black, &one);
    GdipFillPath(g, gradient, ellipse);
    check((pixel(c, 54, 25) & 0xFF) > 240 && (pixel(c, 97, 25) & 0xFF) < 40);
    ARGB mid = pixel(c, 76, 25) & 0xFF;
    check(mid > 80 && mid < 180 && pixel(c, 2, 2) == 0);
    GdipDeleteBrush(gradient);
    GdipDeletePath(ellipse);
    GdipDeletePath(box);
    GdipDeleteCustomLineCap(custom);
    GdipDeleteCustomLineCap(adjustable);
    GdipDeletePen(compound);
    GdipDeletePen(inset);
    GdipDeletePen(scaled);
    GdipDeletePen(square);
    GdipDeletePen(arrow);
    GdipDeletePen(capped);
    GdipDeletePen(boxed);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

static void brushes(void) {
    GpGraphics *g;
    GpImage *c = canvas(100, 60, &g);
    /* Red to blue, left to right. */
    Rect across = {0, 0, 100, 10};
    GpBrush *gradient;
    check(GdipCreateLineBrushFromRectI(&across, RED, BLUE, LinearGradientModeHorizontal, WrapModeTile, &gradient) == 0);
    GdipFillRectangleI(g, gradient, 0, 0, 100, 10);
    check(near(pixel(c, 0, 5), RED, 6) && near(pixel(c, 99, 5), BLUE, 6));
    check(near(pixel(c, 50, 5), 0xFF7F007F, 8));
    /* Between two points, vertical, tiled past them. */
    POINT a = {0, 10}, b = {0, 20};
    GpBrush *stripes;
    GdipCreateLineBrushI(&a, &b, BLACK, WHITE, WrapModeTile, &stripes);
    GdipFillRectangleI(g, stripes, 0, 10, 10, 20);
    ARGB p11 = pixel(c, 5, 11), p18 = pixel(c, 5, 18), p21 = pixel(c, 5, 21);
    check((p11 & 0xFF) < 64 && (p18 & 0xFF) > 190 && (p21 & 0xFF) < 64 && p11 >> 24 == 0xFF);
    /* A cross hatch: in each 8x8 cell, a row and a column. */
    GpBrush *hatch;
    GdipCreateHatchBrush(HatchStyleCross, BLACK, WHITE, &hatch);
    GdipFillRectangleI(g, hatch, 16, 16, 16, 16);
    int fore = 0;
    for (int y = 16; y < 24; y++)
        for (int x = 16; x < 24; x++) fore += pixel(c, x, y) == BLACK;
    check(fore == 15);
    check(pixel(c, 20, 20) == WHITE || pixel(c, 20, 20) == BLACK);
    /* A texture: a 2x1 red and blue picture, tiled. */
    GpImage *tile;
    GdipCreateBitmapFromScan0(2, 1, 0, PixelFormat32bppARGB, 0, &tile);
    GdipBitmapSetPixel(tile, 0, 0, RED);
    GdipBitmapSetPixel(tile, 1, 0, BLUE);
    GpBrush *texture;
    check(GdipCreateTexture(tile, WrapModeTile, &texture) == 0);
    GdipFillRectangleI(g, texture, 40, 40, 10, 10);
    check(pixel(c, 40, 45) == RED && pixel(c, 41, 45) == BLUE && pixel(c, 42, 45) == RED);
    /* Half transparent over opaque: blended. */
    GpBrush *pink = solid(0x80FF0000);
    GdipFillRectangleI(g, solid(WHITE), 60, 40, 10, 10);
    GdipFillRectangleI(g, pink, 60, 40, 10, 10);
    check(near(pixel(c, 65, 45), 0xFFFF7F7F, 2));
    GdipDeleteBrush(gradient);
    GdipDeleteBrush(stripes);
    GdipDeleteBrush(hatch);
    GdipDeleteBrush(texture);
    GdipDeleteBrush(pink);
    GdipDisposeImage(tile);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

static void paths_and_regions(void) {
    GpGraphics *g;
    GpImage *c = canvas(120, 120, &g);
    GpBrush *red = solid(RED);
    /* A line, a Bézier, an arc, closed. */
    GpPath *path;
    GdipCreatePath(FillModeAlternate, &path);
    GdipAddPathLineI(path, 10, 10, 60, 10);
    GdipAddPathBezierI(path, 60, 10, 90, 10, 90, 60, 60, 60);
    GdipAddPathArcI(path, 10, 40, 40, 40, 90.0f, 90.0f);
    GdipClosePathFigure(path);
    int count = 0;
    GdipGetPointCount(path, &count);
    check(count == 2 + 3 + 4);
    GdipFillPath(g, red, path);
    check(pixel(c, 40, 30) == RED && pixel(c, 75, 35) == RED && pixel(c, 95, 35) == 0);
    Rect bounds;
    GdipGetPathWorldBoundsI(path, &bounds, 0, 0);
    check(bounds.X == 10 && bounds.Y == 10 && bounds.Width == 80 && bounds.Height == 70); /* control points too */
    /* Drawn: an outline only. */
    GpPen *blue = pen(BLUE, 3.0f);
    GdipGraphicsClear(g, 0);
    GdipDrawPath(g, blue, path);
    check(pixel(c, 30, 10) == BLUE && pixel(c, 40, 30) == 0);
    /* Widened: the outline's area. */
    GpPath *line;
    GdipCreatePath(FillModeAlternate, &line);
    GdipAddPathLineI(line, 0, 50, 100, 50);
    GpPen *wide = pen(BLACK, 10.0f);
    check(GdipWidenPath(line, wide, 0, 0.25f) == 0);
    BOOL in = 0, out = 1;
    GdipIsVisiblePathPointI(line, 50, 54, 0, &in);
    GdipIsVisiblePathPointI(line, 50, 56, 0, &out);
    check(in && !out);

    /* Regions: two rectangles, a hole, an ellipse. */
    Rect left = {0, 0, 40, 40}, right = {60, 0, 40, 40}, hole = {10, 10, 10, 10};
    GpRegion *region;
    GdipCreateRegionRectI(&left, &region);
    GdipCombineRegionRectI(region, &right, CombineModeUnion);
    GdipCombineRegionRectI(region, &hole, CombineModeExclude);
    BOOL v1 = 0, v2 = 1, v3 = 1;
    GdipIsVisibleRegionPointI(region, 70, 20, 0, &v1);
    GdipIsVisibleRegionPointI(region, 50, 20, 0, &v2);
    GdipIsVisibleRegionPointI(region, 15, 15, 0, &v3);
    check(v1 && !v2 && !v3);
    Rect rb;
    GdipGetRegionBoundsI(region, g, &rb);
    check(rb.X == 0 && rb.Y == 0 && rb.Width == 100 && rb.Height == 40);
    /* As the clip. */
    GdipGraphicsClear(g, 0);
    GdipSetClipRegion(g, region, CombineModeReplace);
    GdipFillRectangleI(g, red, 0, 0, 120, 120);
    check(pixel(c, 5, 5) == RED && pixel(c, 15, 15) == 0 && pixel(c, 50, 5) == 0 && pixel(c, 70, 5) == RED);
    check(pixel(c, 5, 50) == 0);
    Rect clip;
    GdipGetClipBoundsI(g, &clip);
    check(clip.X == 0 && clip.Width == 100 && clip.Height == 40);
    /* A path region: a circle, intersected with the clip. */
    GpPath *circle;
    GdipCreatePath(FillModeAlternate, &circle);
    GdipAddPathEllipseI(circle, 0, 0, 120, 120);
    GdipGraphicsClear(g, 0);
    GdipSetClipPath(g, circle, CombineModeReplace);
    GdipSetClipRectI(g, 0, 60, 120, 60, CombineModeIntersect);
    GdipFillRectangleI(g, red, 0, 0, 120, 120);
    check(pixel(c, 60, 100) == RED && pixel(c, 60, 30) == 0 && pixel(c, 3, 117) == 0);
    GdipResetClip(g);
    /* Filling a region. */
    GpRegion *disc;
    GdipCreateRegionPath(circle, &disc);
    GdipCombineRegionRectI(disc, &left, CombineModeXor);
    GdipGraphicsClear(g, 0);
    GdipFillRegion(g, red, disc);
    check(pixel(c, 60, 60) == RED && pixel(c, 30, 30) == 0 && pixel(c, 2, 2) == RED);
    GdipDeleteRegion(region);
    GdipDeleteRegion(disc);
    GdipDeletePath(path);
    GdipDeletePath(line);
    GdipDeletePath(circle);
    GdipDeletePen(blue);
    GdipDeletePen(wide);
    GdipDeleteBrush(red);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

static void transforms(void) {
    GpGraphics *g;
    GpImage *c = canvas(120, 120, &g);
    GpBrush *red = solid(RED), *blue = solid(BLUE);
    /* Scaled, then moved: (0,0,10,10) lands on (50,10)-(70,30). */
    GdipTranslateWorldTransform(g, 50.0f, 10.0f, MatrixOrderPrepend);
    GdipScaleWorldTransform(g, 2.0f, 2.0f, MatrixOrderPrepend);
    GdipFillRectangleI(g, red, 0, 0, 10, 10);
    check(pixel(c, 50, 10) == RED && pixel(c, 69, 29) == RED && pixel(c, 70, 30) == 0);
    PointF p[2] = {{0, 0}, {10, 0}};
    GdipTransformPoints(g, 2 /* device */, 0 /* world */, p, 2);
    check(p[1].X == 70.0f && p[1].Y == 10.0f);
    /* Turned a quarter, clockwise, about (20, 60). */
    GdipResetWorldTransform(g);
    GdipTranslateWorldTransform(g, 20.0f, 60.0f, MatrixOrderPrepend);
    GdipRotateWorldTransform(g, 90.0f, MatrixOrderPrepend);
    GdipFillRectangleI(g, blue, 0, 0, 30, 4);
    check(pixel(c, 18, 80) == BLUE && pixel(c, 40, 61) == 0);
    /* Saved and restored. */
    UINT state;
    GdipSaveGraphics(g, &state);
    GdipResetWorldTransform(g);
    GdipRestoreGraphics(g, state);
    GdipGraphicsClear(g, 0);
    GdipFillRectangleI(g, blue, 0, 0, 30, 4);
    check(pixel(c, 18, 80) == BLUE);
    /* Page units: 72 points are an inch, 96 pixels; a millimetre at
     * scale 10 is 37.8 pixels. */
    GdipResetWorldTransform(g);
    GdipGraphicsClear(g, 0);
    GdipSetPageUnit(g, UnitPoint);
    GdipFillRectangle(g, red, 0.0f, 0.0f, 72.0f, 36.0f);
    check(pixel(c, 95, 47) == RED && pixel(c, 96, 47) == 0 && pixel(c, 95, 48) == 0);
    GdipSetPageUnit(g, UnitInch);
    GdipSetPageScale(g, 0.5f);
    GdipFillRectangle(g, blue, 0.0f, 2.0f, 1.0f, 0.25f);
    check(pixel(c, 47, 100) == BLUE && pixel(c, 48, 100) == 0);
    GdipSetPageUnit(g, UnitMillimeter);
    GdipSetPageScale(g, 10.0f);
    GdipGraphicsClear(g, 0);
    GdipFillRectangle(g, red, 0.0f, 0.0f, 1.0f, 1.0f);
    check(pixel(c, 37, 37) == RED && pixel(c, 38, 10) == 0);
    GdipDeleteBrush(red);
    GdipDeleteBrush(blue);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

static int ink_outside(GpImage *c, int w, int h, RectF box, int *ink, int *partial) {
    int outside = 0;
    *ink = *partial = 0;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            DWORD a = pixel(c, x, y) >> 24;
            if (a && a != 0xFF) (*partial)++;
            if (a > 0x80) {
                (*ink)++;
                if (x < box.X - 1 || x > box.X + box.Width + 1 || y < box.Y - 1 || y > box.Y + box.Height + 1)
                    outside++;
            }
        }
    return outside;
}

static void text(void) {
    GpGraphics *g;
    GpImage *c = canvas(200, 80, &g);
    GpFontFamily *family = 0;
    check(GdipCreateFontFamilyFromName(L"Arial", 0, &family) == 0);
    GpFont *font = 0;
    check(GdipCreateFont(family, 20.0f, FontStyleRegular, UnitPixel, &font) == 0);
    float height = 0;
    GdipGetFontHeight(font, g, &height);
    check(height > 21.0f && height < 25.0f); /* Arial: 20 * 2355 / 2048 = 23 */
    RectF at = {10, 10, 0, 0}, box;
    int fitted = 0, lines = 0;
    check(GdipMeasureString(g, L"Hello", -1, font, &at, 0, &box, &fitted, &lines) == 0);
    check(fitted == 5 && lines == 1);
    check(box.X == 10.0f && box.Width > 45.0f && box.Width < 70.0f && box.Height > 21.0f && box.Height < 25.0f);
    /* Drawn antialiased: inside the box, with soft edges. */
    GpBrush *black = solid(BLACK);
    GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
    GdipDrawString(g, L"Hello", -1, font, &at, 0, black);
    int ink, partial;
    check(ink_outside(c, 200, 80, box, &ink, &partial) == 0);
    check(ink > 80 && partial > 20);
    /* One bit per pixel: no soft edges. */
    GdipGraphicsClear(g, 0);
    GdipSetTextRenderingHint(g, TextRenderingHintSingleBitPerPixelGridFit);
    GdipDrawString(g, L"Hello", -1, font, &at, 0, black);
    check(ink_outside(c, 200, 80, box, &ink, &partial) == 0);
    check(ink > 80 && partial == 0);
    /* Centred in a rectangle, both ways. */
    GpStringFormat *format;
    GdipCreateStringFormat(0, 0, &format);
    GdipSetStringFormatAlign(format, StringAlignmentCenter);
    GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
    RectF area = {0, 0, 200, 80}, centred;
    GdipMeasureString(g, L"Hello", 5, font, &area, format, &centred, &fitted, &lines);
    float cx = centred.X + centred.Width / 2, cy = centred.Y + centred.Height / 2;
    check(cx > 99.5f && cx < 100.5f && cy > 39.5f && cy < 40.5f);
    /* Right aligned: ends at the right. */
    GdipSetStringFormatAlign(format, StringAlignmentFar);
    RectF right;
    GdipMeasureString(g, L"Hello", 5, font, &area, format, &right, &fitted, &lines);
    check(right.X + right.Width > 199.0f && right.X + right.Width < 201.0f);
    /* Wrapped in a narrow rectangle: lines. */
    RectF narrow = {0, 0, 60, 200}, wrapped;
    GdipMeasureString(g, L"Hello there world", -1, font, &narrow, 0, &wrapped, &fitted, &lines);
    check(lines == 3 && fitted == 17 && wrapped.Width <= 60.0f);
    /* The typographic format has no margins: narrower. */
    GpStringFormat *typographic;
    GdipStringFormatGetGenericTypographic(&typographic);
    RectF tight;
    GdipMeasureString(g, L"Hello", 5, font, &at, typographic, &tight, &fitted, &lines);
    check(tight.Width < box.Width - 4.0f && tight.Width > box.Width - 10.0f);
    /* A character's range: 'e' lies between 'H' and the end. */
    CharacterRange range = {1, 1};
    GdipSetStringFormatAlign(format, 0);
    GdipSetStringFormatLineAlign(format, 0);
    GdipSetStringFormatMeasurableCharacterRanges(format, 1, &range);
    GpRegion *region;
    GdipCreateRegion(&region);
    check(GdipMeasureCharacterRanges(g, L"Hello", 5, font, &area, format, 1, &region) == 0);
    RectF e;
    GdipGetRegionBounds(region, g, &e);
    check(e.X > 10.0f && e.X < 20.0f && e.Width > 8.0f && e.Width < 14.0f);
    /* Bold is wider. */
    GpFont *bold;
    GdipCreateFont(family, 20.0f, FontStyleBold, UnitPixel, &bold);
    RectF wider;
    GdipMeasureString(g, L"Hello", 5, bold, &at, 0, &wider, &fitted, &lines);
    check(wider.Width > box.Width);
    /* Points: 15 points are 20 pixels. */
    GpFont *points;
    GdipCreateFont(family, 15.0f, FontStyleRegular, UnitPoint, &points);
    RectF same;
    GdipMeasureString(g, L"Hello", 5, points, &at, 0, &same, &fitted, &lines);
    check(same.Width > box.Width - 0.5f && same.Width < box.Width + 0.5f);
    GdipDeleteRegion(region);
    GdipDeleteStringFormat(format);
    GdipDeleteFont(font);
    GdipDeleteFont(bold);
    GdipDeleteFont(points);
    GdipDeleteFontFamily(family);
    GdipDeleteBrush(black);
    GdipDeleteGraphics(g);
    GdipDisposeImage(c);
}

/* ── The window: a scene for a test to compare ── */

static GpImage *picture;

/* Client coordinates (tests/guest.rs of OTW's GDI+ checks them):
 *   (10,10)-(90,70)    red rectangle
 *   (110,10)-(190,70)  blue ellipse, antialiased
 *   (10,90)-(190,110)  red to blue gradient, left to right
 *   (10,130)-(74,194)  the picture, 4x, nearest neighbour
 *   (100,130)-(180,170) "OTW" in black, 28 px Arial, antialiased
 *   (220,10)-(300,90)  a green square turned 45 degrees about (260,50)
 *   (220,110)-(300,190) a hatch clipped to a circle */
static void scene(HWND h) {
    HDC dc = GetDC(h);
    GpGraphics *g;
    if (GdipCreateFromHDC(dc, &g) != 0) {
        ReleaseDC(h, dc);
        return;
    }
    GdipGraphicsClear(g, WHITE);
    GpBrush *red = solid(RED), *blue = solid(BLUE), *green = solid(GREEN), *black = solid(BLACK);
    GdipFillRectangleI(g, red, 10, 10, 80, 60);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipFillEllipseI(g, blue, 110, 10, 80, 60);
    GdipSetSmoothingMode(g, SmoothingModeNone);
    Rect across = {10, 90, 180, 20};
    GpBrush *gradient;
    GdipCreateLineBrushFromRectI(&across, RED, BLUE, LinearGradientModeHorizontal, WrapModeTile, &gradient);
    GdipFillRectangleI(g, gradient, 10, 90, 180, 20);
    GdipSetInterpolationMode(g, InterpolationModeNearestNeighbor);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    if (picture) GdipDrawImageRectI(g, picture, 10, 130, 64, 64);
    GdipSetPixelOffsetMode(g, 0);
    GpFontFamily *family;
    GdipCreateFontFamilyFromName(L"Arial", 0, &family);
    GpFont *font;
    GdipCreateFont(family, 28.0f, FontStyleRegular, UnitPixel, &font);
    RectF at = {100, 130, 80, 40};
    GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
    GdipDrawString(g, L"OTW", -1, font, &at, 0, black);
    UINT state;
    GdipSaveGraphics(g, &state);
    GdipTranslateWorldTransform(g, 260.0f, 50.0f, MatrixOrderPrepend);
    GdipRotateWorldTransform(g, 45.0f, MatrixOrderPrepend);
    GdipFillRectangleI(g, green, -28, -28, 56, 56);
    GdipRestoreGraphics(g, state);
    GpPath *circle;
    GdipCreatePath(FillModeAlternate, &circle);
    GdipAddPathEllipseI(circle, 220, 110, 80, 80);
    GdipSetClipPath(g, circle, CombineModeReplace);
    GpBrush *hatch;
    GdipCreateHatchBrush(HatchStyleCross, BLACK, 0xFFFFFF00, &hatch);
    GdipFillRectangleI(g, hatch, 200, 100, 120, 120);
    GdipResetClip(g);
    GdipDeletePath(circle);
    GdipDeleteBrush(hatch);
    GdipDeleteBrush(gradient);
    GdipDeleteBrush(red);
    GdipDeleteBrush(blue);
    GdipDeleteBrush(green);
    GdipDeleteBrush(black);
    GdipDeleteFont(font);
    GdipDeleteFontFamily(family);
    GdipDeleteGraphics(g);
    ReleaseDC(h, dc);
}

static LRESULT WINAPI proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_PAINT) {
        ValidateRect(h, 0);
        scene(h);
        return 0;
    }
    if (m == WM_DESTROY) {
        PostQuitMessage(failed ? first_failed * 100 + (failed > 99 ? 99 : failed) : 0);
        return 0;
    }
    return DefWindowProcA(h, m, w, l);
}

void start(void) {
    UINT_PTR token;
    GdiplusStartupInput input;
    memset(&input, 0, sizeof input);
    input.GdiplusVersion = 1;
    check(GdiplusStartup(&token, &input, 0) == 0);
    images();
    formats();
    multi_frames();
    metafiles();
    metafile_text();
    metafile_records();
    private_fonts();
    shapes();
    pens();
    pen_shapes();
    brushes();
    paths_and_regions();
    transforms();
    text();
    Stream stream = {&stream_vtbl, (BYTE *)bmp_data, sizeof bmp_data, sizeof bmp_data, 0, 1};
    GdipCreateBitmapFromStream(&stream, &picture);

    WNDCLASSA wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleA(0);
    wc.lpszClassName = "GDIP";
    RegisterClassA(&wc);
    HWND window = CreateWindowExA(0, "GDIP", "GDI+", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 4, 340, 260, 0, 0,
                                  wc.hInstance, 0);
    scene(window);
    MSG msg;
    while (GetMessageA(&msg, 0, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    GdipDisposeImage(picture);
    GdiplusShutdown(token);
    ExitProcess((UINT)msg.wParam);
}
