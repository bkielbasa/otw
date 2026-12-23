/* What OLE32 answers for the functions #1607 gives OTW:
 *
 *   str     CLSIDFromString, IIDFromString, CLSIDFromProgID(Ex) on good
 *           and malformed strings (braces, case, length, separators,
 *           ProgIDs, NULL), what the out GUID holds after; StringFromGUID2's
 *           buffer sizes, StringFromCLSID/IID, ProgIDFromCLSID;
 *   dup     OleDuplicateData of global memory, bitmaps, palettes,
 *           metafiles and enhanced metafiles;
 *   cls     GetClassFile of missing, plain, compound and odd files;
 *   mk      MkParseDisplayName, MonikerRelativePathTo and
 *           MonikerCommonPrefixWith on file monikers;
 *   msh     CoGetMarshalSizeMax, CoMarshalInterface, CoUnmarshalInterface,
 *           CoReleaseMarshalData (normal, table strong and weak, errors),
 *           CoMarshalInterThreadInterfaceInStream and
 *           CoGetInterfaceAndReleaseStream in one thread and to another,
 *           an object with its own IMarshal, the free-threaded marshaler.
 *
 *   cl /nologo /W3 /MT com1607.c
 *   com1607.exe > com1607.txt
 */
#define COBJMACROS
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <objbase.h>
#include <ole2.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "uuid.lib")
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")

#define AV 0xEEEEEEEEu

static void hex(const void *p, size_t n) {
    const unsigned char *b = (const unsigned char *)p;
    size_t i;
    for (i = 0; i < n; i++) printf("%02x", b[i]);
}

static void pguid(const GUID *g) { hex(g, 16); }

/* ------------------------------------------------------------------ str */

static const WCHAR *inputs[] = {
    L"{00000000-0000-0000-C000-000000000046}",
    L"{00020400-0000-0000-c000-000000000046}",
    L"00000000-0000-0000-C000-000000000046",
    L"{00000000-0000-0000-C000-000000000046",
    L"{00000000-0000-0000-C000-000000000046}x",
    L"{00000000-0000-0000-C000-00000000004G}",
    L"{0000000G-0000-0000-C000-000000000046}",
    L"{00000000-0000-0000-C000-0000000000}",
    L"{00000000-0000-0000-C000-00000000004600}",
    L"{00000000+0000-0000-C000-000000000046}",
    L"",
    NULL,
    L"Scripting.Dictionary",
    L"No.Such.ProgID.1607",
    L"{ 0000000-0000-0000-C000-000000000046}",
    L"(00000000-0000-0000-C000-000000000046)",
    L"{12345678-9ABC-DEF0-1234-56789ABCDEF0}",
    L"{0x000000-0000-0000-C000-000000000046}",
    L"{FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF}",
    L"{00000000-0000-0000-C000-000000000046}garbage-long-trailing",
    L"{",
    L"scripting.dictionary",
    L"{0000000-00000-0000-C000-000000000046}",
    L"{00000000-0000-0000-C000-000000000046}}",
    L"{00000000-0000-0000-C000-000000000046 ",
    L"{00000000-0000-0000-C000-00000000046}x",
    L"{00000000-0000-0000-C0000-00000000046}",
    L"Scripting.Dictionary.1607x",
    L"{12345678-9abc-def0-1234-56789abcdef0}",
    L"{00000000-0000-0000-C000-000000000046}\x0001",
};
#define NINPUTS (sizeof(inputs) / sizeof(inputs[0]))

typedef HRESULT(WINAPI *fromfn)(LPCOLESTR, LPCLSID);

static HRESULT guarded(fromfn f, LPCOLESTR s, GUID *g) {
    HRESULT hr;
    __try {
        hr = f(s, g);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        hr = (HRESULT)AV;
    }
    return hr;
}

static HRESULT WINAPI iid_from(LPCOLESTR s, LPCLSID g) { return IIDFromString(s, g); }
static HRESULT WINAPI clsid_from(LPCOLESTR s, LPCLSID g) { return CLSIDFromString(s, g); }
static HRESULT WINAPI progid_from(LPCOLESTR s, LPCLSID g) { return CLSIDFromProgID(s, g); }
static HRESULT WINAPI progidex_from(LPCOLESTR s, LPCLSID g) { return CLSIDFromProgIDEx(s, g); }

static void str_round(const char *phase) {
    static const struct { const char *name; fromfn f; } fns[] = {
        {"CLSIDFromString", clsid_from},
        {"IIDFromString", iid_from},
        {"CLSIDFromProgID", progid_from},
        {"CLSIDFromProgIDEx", progidex_from},
    };
    size_t i, f;
    for (f = 0; f < 4; f++) {
        for (i = 0; i < NINPUTS; i++) {
            GUID g;
            HRESULT hr;
            memset(&g, 0xAA, sizeof g);
            hr = guarded(fns[f].f, inputs[i], &g);
            printf("str %s %s %u hr=%08lx out=", phase, fns[f].name, (unsigned)i, (unsigned long)hr);
            pguid(&g);
            printf("\n");
        }
        printf("str %s %s nullout-good hr=%08lx\n", phase, fns[f].name, (unsigned long)guarded(fns[f].f, inputs[0], NULL));
        printf("str %s %s nullout-bad hr=%08lx\n", phase, fns[f].name, (unsigned long)guarded(fns[f].f, inputs[5], NULL));
        printf("str %s %s nullout-progid hr=%08lx\n", phase, fns[f].name, (unsigned long)guarded(fns[f].f, inputs[12], NULL));
    }
}

/* Where a GUID string's parse stops: each character of a good string
 * spoiled in turn, each shorter prefix, and one too long. */
static void str_positions(void) {
    static const WCHAR base[] = L"{12345678-9ABC-DEF0-1234-56789ABCDEF0}";
    WCHAR s[64];
    int i, f;
    for (f = 0; f < 2; f++) {
        const char *name = f ? "IIDFromString" : "CLSIDFromString";
        fromfn fn = f ? iid_from : clsid_from;
        for (i = 0; i < 38; i++) {
            GUID g;
            HRESULT hr;
            lstrcpyW(s, base);
            s[i] = (base[i] == L'-' || base[i] == L'{' || base[i] == L'}') ? L'x' : L'G';
            memset(&g, 0xAA, sizeof g);
            hr = guarded(fn, s, &g);
            printf("pos %s spoil %d hr=%08lx out=", name, i, (unsigned long)hr);
            pguid(&g);
            printf("\n");
        }
        for (i = 1; i <= 38; i++) {
            GUID g;
            HRESULT hr;
            lstrcpyW(s, base);
            s[i] = 0;
            memset(&g, 0xAA, sizeof g);
            hr = guarded(fn, s, &g);
            printf("pos %s prefix %d hr=%08lx out=", name, i, (unsigned long)hr);
            pguid(&g);
            printf("\n");
        }
        {
            static const WCHAR *more[] = {
                L"{12345678-9ABC-DEF0-1234-56789ABCDEF0}x",
                L"{12345678-9ABC-DEF0-1234-56789ABCDEF0}}}",
                L"{1234567-89ABC-DEF0-1234-56789ABCDEF0}",
                L"{12345678-9ABC-DEF0-12345-6789ABCDEF0}",
                L"{12345678-9ABC-DEF0-123-456789ABCDEF0}",
                L"{12345678-9ABCD-EF0-1234-56789ABCDEF0}",
                L"{12345678-9AB-CDEF0-1234-56789ABCDEF0}",
                L"{+2345678-9ABC-DEF0-1234-56789ABCDEF0}",
                L"{-2345678-9ABC-DEF0-1234-56789ABCDEF0}",
                L"{1234567 -9ABC-DEF0-1234-56789ABCDEF0}",
                L"{12345678-9ABC-DEF0-1234-56789ABCDEF0\u00ff",
                L"{\u00ff1234-5678-9ABC-DEF0-123456789ABC}",
                L"{\u01312345678-9ABC-DEF0-1234-56789ABCDEF0}",
            };
            for (i = 0; i < (int)(sizeof more / sizeof more[0]); i++) {
                GUID g;
                HRESULT hr;
                memset(&g, 0xAA, sizeof g);
                hr = guarded(fn, more[i], &g);
                printf("pos %s more %d hr=%08lx out=", name, i, (unsigned long)hr);
                pguid(&g);
                printf("\n");
            }
        }
    }
}

static void str_siblings(void) {
    GUID g;
    WCHAR buf[64];
    LPOLESTR s = NULL;
    int sizes[] = {0, 1, 38, 39, 40, 64};
    int i;
    CLSIDFromString(L"{12345678-9abc-def0-1234-56789abcdef0}", &g);
    for (i = 0; i < 6; i++) {
        int r;
        wmemset(buf, L'#', 64);
        r = StringFromGUID2(&g, buf, sizes[i]);
        buf[63] = 0;
        printf("sfg2 size=%d r=%d buf=%.45ls\n", sizes[i], r, buf);
    }
    {
        HRESULT hr = StringFromCLSID(&g, &s);
        printf("sfc hr=%08lx s=%ls\n", (unsigned long)hr, s ? s : L"(null)");
        CoTaskMemFree(s);
        s = NULL;
        hr = StringFromIID(&g, &s);
        printf("sfi hr=%08lx s=%ls\n", (unsigned long)hr, s ? s : L"(null)");
        CoTaskMemFree(s);
        s = (LPOLESTR)1;
        hr = ProgIDFromCLSID(&g, &s);
        printf("pfc unregistered hr=%08lx s=%p\n", (unsigned long)hr, (void *)s);
        if (SUCCEEDED(CLSIDFromProgID(L"Scripting.Dictionary", &g))) {
            s = NULL;
            hr = ProgIDFromCLSID(&g, &s);
            printf("pfc dictionary hr=%08lx s=%ls\n", (unsigned long)hr, s ? s : L"(null)");
            CoTaskMemFree(s);
        }
    }
}

/* ------------------------------------------------------------------ dup */

static void dup_global(const char *label, UINT gflags, UINT cf, UINT dupflags) {
    HGLOBAL src = GlobalAlloc(gflags, 10), r;
    char *p = (char *)GlobalLock(src);
    memcpy(p, "abcdefghij", 10);
    GlobalUnlock(src);
    r = (HGLOBAL)OleDuplicateData(src, (CLIPFORMAT)cf, dupflags);
    printf("dup %s nonnull=%d same=%d", label, r != NULL, r == src);
    if (r) {
        void *q = GlobalLock(r);
        printf(" size=%lu flags=%04x fixed=%d equal=%d", (unsigned long)GlobalSize(r), GlobalFlags(r) & ~GMEM_LOCKCOUNT, q == (void *)r,
               q && memcmp(q, "abcdefghij", 10) == 0);
        GlobalUnlock(r);
        GlobalFree(r);
    }
    printf("\n");
    GlobalFree(src);
}

static void dup_round(void) {
    UINT custom = RegisterClipboardFormatA("OTW 1607 format");
    dup_global("text-moveable-0", GMEM_MOVEABLE, CF_TEXT, 0);
    dup_global("text-fixed-0", GMEM_FIXED, CF_TEXT, 0);
    dup_global("text-moveable-moveable", GMEM_MOVEABLE, CF_TEXT, GMEM_MOVEABLE);
    dup_global("text-moveable-ddeshare", GMEM_MOVEABLE, CF_TEXT, GMEM_MOVEABLE | GMEM_DDESHARE);
    dup_global("text-moveable-zeroinit", GMEM_MOVEABLE, CF_TEXT, GMEM_ZEROINIT);
    dup_global("custom-moveable-0", GMEM_MOVEABLE, custom, 0);
    dup_global("cf0-moveable-0", GMEM_MOVEABLE, 0, 0);
    dup_global("hdrop-moveable-0", GMEM_MOVEABLE, CF_HDROP, 0);
    printf("dup null-text r=%p\n", (void *)OleDuplicateData(NULL, CF_TEXT, 0));
    printf("dup null-bitmap r=%p\n", (void *)OleDuplicateData(NULL, CF_BITMAP, 0));
    {
        DWORD bits[12] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12}, back[12] = {0};
        HBITMAP b = CreateBitmap(4, 3, 1, 32, bits), r;
        BITMAP bm = {0};
        r = (HBITMAP)OleDuplicateData(b, CF_BITMAP, 0);
        printf("dup bitmap nonnull=%d same=%d type=%lu", r != NULL, r == b, (unsigned long)GetObjectType(r));
        if (r) {
            GetObjectA(r, sizeof bm, &bm);
            GetBitmapBits(r, sizeof back, back);
            printf(" w=%ld h=%ld bpp=%u planes=%u equal=%d", bm.bmWidth, bm.bmHeight, bm.bmBitsPixel, bm.bmPlanes, memcmp(bits, back, sizeof bits) == 0);
        }
        printf("\n");
        DeleteObject(b);
    }
    {
        struct { WORD v, n; PALETTEENTRY e[3]; } lp = {0x300, 3, {{1, 2, 3, 0}, {4, 5, 6, 0}, {7, 8, 9, 0}}};
        HPALETTE pal = CreatePalette((LOGPALETTE *)&lp), r;
        PALETTEENTRY back[3] = {0};
        WORD n = 0;
        r = (HPALETTE)OleDuplicateData(pal, CF_PALETTE, 0);
        printf("dup palette nonnull=%d same=%d type=%lu", r != NULL, r == pal, (unsigned long)GetObjectType(r));
        if (r) {
            GetObjectA(r, sizeof n, &n);
            GetPaletteEntries(r, 0, 3, back);
            printf(" n=%u equal=%d", n, memcmp(back, lp.e, sizeof back) == 0);
        }
        printf("\n");
        DeleteObject(pal);
    }
    {
        HDC dc = CreateEnhMetaFileA(NULL, NULL, NULL, NULL);
        HENHMETAFILE e, r;
        Rectangle(dc, 1, 2, 30, 40);
        e = CloseEnhMetaFile(dc);
        r = (HENHMETAFILE)OleDuplicateData(e, CF_ENHMETAFILE, 0);
        printf("dup emf nonnull=%d same=%d type=%lu size=%u/%u\n", r != NULL, r == e, (unsigned long)GetObjectType(r), GetEnhMetaFileBits(r, 0, NULL),
               GetEnhMetaFileBits(e, 0, NULL));
        DeleteEnhMetaFile(e);
        if (r) DeleteEnhMetaFile(r);
    }
    {
        HDC dc = CreateMetaFileA(NULL);
        HMETAFILE m;
        HGLOBAL g, r;
        METAFILEPICT *mp;
        Rectangle(dc, 1, 2, 30, 40);
        m = CloseMetaFile(dc);
        g = GlobalAlloc(GMEM_MOVEABLE, sizeof(METAFILEPICT));
        mp = (METAFILEPICT *)GlobalLock(g);
        mp->mm = MM_ANISOTROPIC;
        mp->xExt = 100;
        mp->yExt = 200;
        mp->hMF = m;
        GlobalUnlock(g);
        r = (HGLOBAL)OleDuplicateData(g, CF_METAFILEPICT, 0);
        printf("dup mfp nonnull=%d same=%d", r != NULL, r == g);
        if (r) {
            METAFILEPICT *q = (METAFILEPICT *)GlobalLock(r);
            printf(" size=%lu flags=%04x mm=%ld x=%ld y=%ld samemf=%d mftype=%lu mfsize=%u/%u", (unsigned long)GlobalSize(r),
                   GlobalFlags(r) & ~GMEM_LOCKCOUNT, q->mm, q->xExt, q->yExt, q->hMF == m, (unsigned long)GetObjectType(q->hMF),
                   GetMetaFileBitsEx(q->hMF, 0, NULL), GetMetaFileBitsEx(m, 0, NULL));
            GlobalUnlock(r);
        }
        printf("\n");
    }
}

/* ------------------------------------------------------------------ cls */

static void write_file(const WCHAR *path, const char *bytes, DWORD n) {
    HANDLE f = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    DWORD done;
    if (n) WriteFile(f, bytes, n, &done, NULL);
    CloseHandle(f);
}

static HRESULT guarded_class_file(const WCHAR *path, GUID *g) {
    HRESULT hr;
    __try {
        hr = GetClassFile(path, g);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        hr = (HRESULT)AV;
    }
    return hr;
}

static void cls_one(const char *label, const WCHAR *path) {
    GUID g;
    HRESULT hr;
    memset(&g, 0xAA, sizeof g);
    hr = guarded_class_file(path, &g);
    printf("cls %s hr=%08lx out=", label, (unsigned long)hr);
    pguid(&g);
    printf("\n");
}

static void cls_round(void) {
    WCHAR dir[MAX_PATH], path[MAX_PATH];
    static const WCHAR *exts[] = {L"txt", L"xyz1607", L"bmp", L"html", L"xml", L"doc", L"lnk", L"zip", L"rtf", L"wav", L"avi", L"htm"};
    GUID mine;
    int i;
    CLSIDFromString(L"{16071607-1607-1607-1607-160716071607}", &mine);
    GetTempPathW(MAX_PATH, dir);
    lstrcatW(dir, L"com1607");
    CreateDirectoryW(dir, NULL);
    swprintf(path, MAX_PATH, L"%s\\missing.txt", dir);
    cls_one("missing-txt", path);
    swprintf(path, MAX_PATH, L"%s\\missing.xyz1607", dir);
    cls_one("missing-xyz", path);
    for (i = 0; i < 12; i++) {
        char label[64];
        swprintf(path, MAX_PATH, L"%s\\plain.%s", dir, exts[i]);
        write_file(path, "hello", 5);
        sprintf(label, "plain-%ls", exts[i]);
        cls_one(label, path);
        swprintf(path, MAX_PATH, L"%s\\empty.%s", dir, exts[i]);
        write_file(path, "", 0);
        sprintf(label, "empty-%ls", exts[i]);
        cls_one(label, path);
    }
    swprintf(path, MAX_PATH, L"%s\\noext", dir);
    write_file(path, "hello", 5);
    cls_one("plain-noext", path);
    {
        IStorage *stg = NULL;
        HRESULT hr;
        swprintf(path, MAX_PATH, L"%s\\classed.xyz1607", dir);
        hr = StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stg);
        if (stg) {
            WriteClassStg(stg, &mine);
            IStorage_Release(stg);
        }
        printf("cls make-classed hr=%08lx\n", (unsigned long)hr);
        cls_one("compound-classed-xyz", path);
        swprintf(path, MAX_PATH, L"%s\\classed.txt", dir);
        stg = NULL;
        StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stg);
        if (stg) {
            WriteClassStg(stg, &mine);
            IStorage_Release(stg);
        }
        cls_one("compound-classed-txt", path);
        swprintf(path, MAX_PATH, L"%s\\unclassed.xyz1607", dir);
        stg = NULL;
        StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stg);
        if (stg) IStorage_Release(stg);
        cls_one("compound-unclassed-xyz", path);
        swprintf(path, MAX_PATH, L"%s\\unclassed.bmp", dir);
        stg = NULL;
        StgCreateDocfile(path, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, 0, &stg);
        if (stg) IStorage_Release(stg);
        cls_one("compound-unclassed-bmp", path);
        /* A compound file open for writing elsewhere. */
        swprintf(path, MAX_PATH, L"%s\\classed.xyz1607", dir);
        stg = NULL;
        StgOpenStorage(path, NULL, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, NULL, 0, &stg);
        cls_one("compound-classed-locked", path);
        if (stg) IStorage_Release(stg);
    }
    cls_one("dir", dir);
    cls_one("null", NULL);
    cls_one("empty", L"");
    swprintf(path, MAX_PATH, L"%s\\plain.txt", dir);
    printf("cls nullout hr=%08lx\n", (unsigned long)guarded_class_file(path, NULL));
    cls_one("relative-missing", L"no-such-1607.txt");
}

/* ------------------------------------------------------------------- mk */

static void mk_show(const char *label, IMoniker *mk) {
    if (!mk) {
        printf(" mk=null");
        return;
    }
    {
        IBindCtx *bc = NULL;
        LPOLESTR name = NULL;
        DWORD sys = 0xAA;
        HRESULT hr;
        CreateBindCtx(0, &bc);
        hr = IMoniker_GetDisplayName(mk, bc, NULL, &name);
        IMoniker_IsSystemMoniker(mk, &sys);
        printf(" mksys=%lu dn-hr=%08lx dn=%ls", (unsigned long)sys, (unsigned long)hr, name ? name : L"(null)");
        CoTaskMemFree(name);
        IBindCtx_Release(bc);
    }
    (void)label;
}

static void mk_parse(const char *label, const WCHAR *text, int nullbc) {
    IBindCtx *bc = NULL;
    IMoniker *mk = (IMoniker *)(ULONG_PTR)0xAAAA;
    ULONG eaten = 0xAAAA;
    HRESULT hr;
    if (!nullbc) CreateBindCtx(0, &bc);
    __try {
        hr = MkParseDisplayName(bc, text, &eaten, &mk);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        hr = (HRESULT)AV;
    }
    printf("mkparse %s hr=%08lx eaten=%lu", label, (unsigned long)hr, (unsigned long)eaten);
    if (mk == (IMoniker *)(ULONG_PTR)0xAAAA)
        printf(" mk=untouched");
    else {
        mk_show(label, mk);
        if (mk) IMoniker_Release(mk);
    }
    printf("\n");
    if (bc) IBindCtx_Release(bc);
}

static void mk_rel(const char *label, const WCHAR *a, const WCHAR *b, BOOL reserved) {
    IMoniker *ma = NULL, *mb = NULL, *out = (IMoniker *)(ULONG_PTR)0xAAAA;
    HRESULT hr;
    CreateFileMoniker(a, &ma);
    if (b[0] == L'!')
        CreateItemMoniker(L"!", b + 1, &mb);
    else
        CreateFileMoniker(b, &mb);
    hr = MonikerRelativePathTo(ma, mb, &out, reserved);
    printf("mkrel %s hr=%08lx", label, (unsigned long)hr);
    if (out == (IMoniker *)(ULONG_PTR)0xAAAA)
        printf(" mk=untouched");
    else {
        mk_show(label, out);
        if (out) IMoniker_Release(out);
    }
    out = (IMoniker *)(ULONG_PTR)0xAAAA;
    hr = MonikerCommonPrefixWith(ma, mb, &out);
    printf(" | prefix hr=%08lx", (unsigned long)hr);
    if (out == (IMoniker *)(ULONG_PTR)0xAAAA)
        printf(" mk=untouched");
    else {
        mk_show(label, out);
        if (out) IMoniker_Release(out);
    }
    out = (IMoniker *)(ULONG_PTR)0xAAAA;
    hr = IMoniker_RelativePathTo(ma, mb, &out);
    printf(" | method hr=%08lx", (unsigned long)hr);
    if (out == (IMoniker *)(ULONG_PTR)0xAAAA)
        printf(" mk=untouched");
    else {
        mk_show(label, out);
        if (out) IMoniker_Release(out);
    }
    printf("\n");
    IMoniker_Release(ma);
    IMoniker_Release(mb);
}

static void mk_round(void) {
    WCHAR win[MAX_PATH], path[MAX_PATH + 32];
    GetWindowsDirectoryW(win, MAX_PATH);
    swprintf(path, MAX_PATH + 32, L"%s\\notepad.exe", win);
    mk_parse("existing", path, 0);
    mk_parse("existing-lower", L"c:\\windows\\notepad.exe", 0);
    mk_parse("missing", L"C:\\NoSuch1607\\file1607.txt", 0);
    mk_parse("missing-file-existing-dir", L"C:\\Windows\\file1607.txt", 0);
    mk_parse("relative", L"notepad.exe", 0);
    mk_parse("relative-missing", L"nosuch1607.txt", 0);
    mk_parse("scheme", L"nosuchscheme1607:foo", 0);
    mk_parse("empty", L"", 0);
    mk_parse("clsid", L"clsid:00000000-0000-0000-C000-000000000046:", 0);
    mk_parse("progid-at", L"@Scripting.Dictionary", 0);
    swprintf(path, MAX_PATH + 32, L"%s\\notepad.exe!item", win);
    mk_parse("existing-bang-item", path, 0);
    mk_parse("unc", L"\\\\nosuchhost1607\\share\\x.txt", 0);
    mk_parse("nullbc", L"C:\\Windows\\notepad.exe", 1);
    {
        IBindCtx *bc = NULL;
        IMoniker *mk = NULL;
        ULONG eaten = 0;
        HRESULT hr;
        CreateBindCtx(0, &bc);
        __try {
            hr = MkParseDisplayName(bc, NULL, &eaten, &mk);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)AV;
        }
        printf("mkparse nulltext hr=%08lx eaten=%lu\n", (unsigned long)hr, (unsigned long)eaten);
        __try {
            hr = MkParseDisplayName(bc, L"C:\\Windows\\notepad.exe", NULL, &mk);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)AV;
        }
        printf("mkparse nulleaten hr=%08lx\n", (unsigned long)hr);
        __try {
            hr = MkParseDisplayName(bc, L"C:\\Windows\\notepad.exe", &eaten, NULL);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)AV;
        }
        printf("mkparse nullout hr=%08lx\n", (unsigned long)hr);
        IBindCtx_Release(bc);
    }
    mk_rel("sibling-dirs", L"C:\\a\\b\\c.txt", L"C:\\a\\d\\e.txt", TRUE);
    mk_rel("same-dir", L"C:\\a\\b\\c.txt", L"C:\\a\\b\\f.txt", TRUE);
    mk_rel("same", L"C:\\a\\b\\c.txt", L"C:\\a\\b\\c.txt", TRUE);
    mk_rel("deeper", L"C:\\a\\c.txt", L"C:\\a\\b\\d\\e.txt", TRUE);
    mk_rel("shallower", L"C:\\a\\b\\d\\e.txt", L"C:\\a\\c.txt", TRUE);
    mk_rel("drives", L"C:\\x\\y.txt", L"D:\\x\\y.txt", TRUE);
    mk_rel("case", L"C:\\A\\B\\c.txt", L"c:\\a\\d\\e.txt", TRUE);
    mk_rel("root", L"C:\\c.txt", L"C:\\d.txt", TRUE);
    mk_rel("relative-src", L"a\\b.txt", L"a\\c.txt", TRUE);
    mk_rel("item", L"C:\\a\\b.txt", L"!item", TRUE);
    mk_rel("reserved-false", L"C:\\a\\b\\c.txt", L"C:\\a\\d\\e.txt", FALSE);
    {
        IMoniker *ma = NULL;
        HRESULT hr;
        CreateFileMoniker(L"C:\\a\\b.txt", &ma);
        __try {
            hr = MonikerRelativePathTo(ma, ma, NULL, TRUE);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)AV;
        }
        printf("mkrel nullout hr=%08lx\n", (unsigned long)hr);
        IMoniker_Release(ma);
    }
}

/* ------------------------------------------------------------------ msh */

static const GUID IID_ICustom1607 = {0x16071607, 0x1607, 0x1607, {0x16, 0x07, 0x16, 0x07, 0x16, 0x07, 0xaa, 0x01}};
static const GUID CLSID_Unmarshal1607 = {0x16071607, 0x1607, 0x1607, {0x16, 0x07, 0x16, 0x07, 0x16, 0x07, 0xaa, 0x02}};

typedef struct Obj {
    void **vt;
    LONG refs;
    IUnknown *ftm;
    DWORD ran_on;
    GUID asked[16];
    int nasked;
} Obj;

static int same(REFIID a, const GUID *b) { return IsEqualGUID(a, b); }

static HRESULT STDMETHODCALLTYPE o_qi(Obj *t, REFIID r, void **p) {
    if (t->nasked < 16) t->asked[t->nasked++] = *r;
    if (same(r, &IID_IUnknown) || same(r, &IID_IPersist) || same(r, &IID_ICustom1607)) {
        *p = t;
        InterlockedIncrement(&t->refs);
        return S_OK;
    }
    if (same(r, &IID_IMarshal) && t->ftm) return IUnknown_QueryInterface(t->ftm, r, p);
    *p = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE o_addref(Obj *t) { return InterlockedIncrement(&t->refs); }
static ULONG STDMETHODCALLTYPE o_release(Obj *t) { return InterlockedDecrement(&t->refs); }
static HRESULT STDMETHODCALLTYPE o_classid(Obj *t, CLSID *c) {
    t->ran_on = GetCurrentThreadId();
    *c = IID_ICustom1607;
    return S_OK;
}
static void *obj_vtable[] = {(void *)o_qi, (void *)o_addref, (void *)o_release, (void *)o_classid};

static void obj_init(Obj *o) {
    memset(o, 0, sizeof *o);
    o->vt = obj_vtable;
    o->refs = 1;
}

static void asked(Obj *o) {
    int i;
    printf(" asked=");
    for (i = 0; i < o->nasked; i++) {
        if (i) printf(",");
        pguid(&o->asked[i]);
    }
    o->nasked = 0;
}

static IStream *stream(void) {
    IStream *s = NULL;
    CreateStreamOnHGlobal(NULL, TRUE, &s);
    return s;
}

static ULONG pos_of(IStream *s) {
    LARGE_INTEGER zero = {0};
    ULARGE_INTEGER pos = {0};
    IStream_Seek(s, zero, STREAM_SEEK_CUR, &pos);
    return (ULONG)pos.QuadPart;
}

static void rewind_(IStream *s) {
    LARGE_INTEGER zero = {0};
    IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
}

static void dump(IStream *s) {
    HGLOBAL g = NULL;
    STATSTG st;
    GetHGlobalFromStream(s, &g);
    IStream_Stat(s, &st, STATFLAG_NONAME);
    printf(" bytes(%lu)=", (unsigned long)st.cbSize.QuadPart);
    if (g) {
        void *p = GlobalLock(g);
        hex(p, (size_t)st.cbSize.QuadPart);
        GlobalUnlock(g);
    }
}

static HRESULT unmarshal(const char *label, IStream *s, REFIID r, Obj *o) {
    void *p = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr = CoUnmarshalInterface(s, r, &p);
    printf("msh %s unmarshal hr=%08lx p=%s pos=%lu refs=%ld", label, (unsigned long)hr,
           p == (void *)(ULONG_PTR)0xAAAA ? "untouched" : p == NULL ? "null" : p == (void *)o ? "obj" : "other", pos_of(s), o->refs);
    if (SUCCEEDED(hr) && p && p != (void *)o) {
        CLSID c;
        HRESULT h2;
        o->ran_on = 0;
        h2 = IPersist_GetClassID((IPersist *)p, &c);
        printf(" call=%08lx ran_on=%s", (unsigned long)h2, o->ran_on == GetCurrentThreadId() ? "caller" : o->ran_on ? "other" : "none");
    }
    if (SUCCEEDED(hr) && p) {
        IUnknown_Release((IUnknown *)p);
        printf(" refs-after-release=%ld", o->refs);
    }
    printf("\n");
    return hr;
}

static HRESULT marshal(const char *label, IStream *s, REFIID r, Obj *o, DWORD ctx, DWORD flags) {
    HRESULT hr;
    ULONG before = s ? pos_of(s) : 0;
    o->nasked = 0;
    __try {
        hr = CoMarshalInterface(s, r, (IUnknown *)o, ctx, NULL, flags);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        hr = (HRESULT)AV;
    }
    printf("msh %s marshal ctx=%lu flags=%lu hr=%08lx pos=%lu->%lu refs=%ld", label, (unsigned long)ctx, (unsigned long)flags, (unsigned long)hr,
           (unsigned long)before, s ? pos_of(s) : 0, o->refs);
    asked(o);
    if (s) dump(s);
    printf("\n");
    return hr;
}

static void sizemax(const char *label, REFIID r, Obj *o, DWORD ctx, DWORD flags) {
    ULONG size = 0xAAAA;
    HRESULT hr = CoGetMarshalSizeMax(&size, r, (IUnknown *)o, ctx, NULL, flags);
    printf("msh %s sizemax ctx=%lu flags=%lu hr=%08lx size=%lu refs=%ld", label, (unsigned long)ctx, (unsigned long)flags, (unsigned long)hr,
           (unsigned long)size, o ? o->refs : -1);
    if (o) asked(o);
    printf("\n");
}

typedef struct Job { IStream *s; Obj *o; int init; const GUID *iid; HANDLE done; } Job;
static DWORD WINAPI worker(void *arg) {
    Job *j = (Job *)arg;
    void *p = (void *)(ULONG_PTR)0xAAAA;
    HRESULT hr, init = S_FALSE;
    if (j->init) init = CoInitializeEx(NULL, j->init == 1 ? COINIT_MULTITHREADED : COINIT_APARTMENTTHREADED);
    hr = CoGetInterfaceAndReleaseStream(j->s, j->iid, &p);
    printf("msh thread init=%d (%08lx) getrelease hr=%08lx p=%s", j->init, (unsigned long)init, (unsigned long)hr,
           p == (void *)(ULONG_PTR)0xAAAA ? "untouched" : p == NULL ? "null" : p == (void *)j->o ? "obj" : "other");
    if (SUCCEEDED(hr) && p) {
        CLSID c;
        HRESULT h2;
        j->o->ran_on = 0;
        h2 = IPersist_GetClassID((IPersist *)p, &c);
        printf(" call=%08lx ran_on=%s", (unsigned long)h2, j->o->ran_on == GetCurrentThreadId() ? "worker" : j->o->ran_on ? "owner" : "none");
        IUnknown_Release((IUnknown *)p);
    }
    printf("\n");
    if (j->init) CoUninitialize();
    SetEvent(j->done);
    return 0;
}

static void to_thread(const char *label, Obj *o, int init, const GUID *iid) {
    Job j;
    HRESULT hr;
    HANDLE t;
    j.s = NULL;
    j.o = o;
    j.init = init;
    j.iid = iid;
    j.done = CreateEventA(NULL, TRUE, FALSE, NULL);
    hr = CoMarshalInterThreadInterfaceInStream(iid, (IUnknown *)o, &j.s);
    printf("msh %s inthread hr=%08lx stream=%d pos=%lu refs=%ld", label, (unsigned long)hr, j.s != NULL, j.s ? pos_of(j.s) : 0, o->refs);
    if (j.s) dump(j.s);
    printf("\n");
    if (!j.s) return;
    t = CreateThread(NULL, 0, worker, &j, 0, NULL);
    for (;;) {
        MSG m;
        DWORD w = MsgWaitForMultipleObjects(1, &j.done, FALSE, 10000, QS_ALLINPUT);
        if (w != WAIT_OBJECT_0 + 1) break;
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageA(&m);
    }
    WaitForSingleObject(t, 5000);
    CloseHandle(t);
    CloseHandle(j.done);
    printf("msh %s after-thread refs=%ld\n", label, o->refs);
}

static void msh_round(void) {
    Obj o, f;
    IStream *s;
    HRESULT hr;
    void *p;
    obj_init(&o);
    /* Before CoInitialize. */
    s = stream();
    marshal("noinit", s, &IID_IPersist, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    IStream_Release(s);
    sizemax("noinit", &IID_IUnknown, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    printf("msh init hr=%08lx\n", (unsigned long)CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    sizemax("unk-inproc", &IID_IUnknown, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    sizemax("unk-local", &IID_IUnknown, &o, MSHCTX_LOCAL, MSHLFLAGS_NORMAL);
    sizemax("unk-nosharedmem", &IID_IUnknown, &o, MSHCTX_NOSHAREDMEM, MSHLFLAGS_NORMAL);
    sizemax("unk-machine", &IID_IUnknown, &o, MSHCTX_DIFFERENTMACHINE, MSHLFLAGS_NORMAL);
    sizemax("persist-inproc", &IID_IPersist, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    sizemax("custom-iid-inproc", &IID_ICustom1607, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    sizemax("dispatch-inproc", &IID_IDispatch, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    sizemax("unk-tablestrong", &IID_IUnknown, &o, MSHCTX_INPROC, MSHLFLAGS_TABLESTRONG);
    sizemax("null-unk", &IID_IUnknown, NULL, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    sizemax("bad-ctx", &IID_IUnknown, &o, 7, MSHLFLAGS_NORMAL);
    {
        HRESULT h;
        __try {
            h = CoGetMarshalSizeMax(NULL, &IID_IUnknown, (IUnknown *)&o, MSHCTX_INPROC, NULL, 0);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            h = (HRESULT)AV;
        }
        printf("msh null-size sizemax hr=%08lx\n", (unsigned long)h);
    }

    /* Normal: once. */
    s = stream();
    marshal("normal", s, &IID_IPersist, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    rewind_(s);
    unmarshal("normal-1", s, &IID_IPersist, &o);
    rewind_(s);
    unmarshal("normal-2", s, &IID_IPersist, &o);
    IStream_Release(s);
    printf("msh normal refs-end=%ld\n", o.refs);

    /* Normal, unmarshalled as another interface and as IID_NULL. */
    s = stream();
    marshal("as-unk", s, &IID_IUnknown, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    rewind_(s);
    unmarshal("as-unk-to-persist", s, &IID_IPersist, &o);
    IStream_Release(s);
    s = stream();
    marshal("as-unk", s, &IID_IUnknown, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    rewind_(s);
    unmarshal("as-unk-to-dispatch", s, &IID_IDispatch, &o);
    rewind_(s);
    unmarshal("as-unk-to-dispatch-again", s, &IID_IUnknown, &o);
    IStream_Release(s);
    s = stream();
    marshal("as-persist", s, &IID_IPersist, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    rewind_(s);
    unmarshal("as-persist-to-null", s, &GUID_NULL, &o);
    IStream_Release(s);
    s = stream();
    marshal("local", s, &IID_IPersist, &o, MSHCTX_LOCAL, MSHLFLAGS_NORMAL);
    rewind_(s);
    unmarshal("local", s, &IID_IPersist, &o);
    IStream_Release(s);
    s = stream();
    marshal("custom-iid", s, &IID_ICustom1607, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    rewind_(s);
    unmarshal("custom-iid", s, &IID_ICustom1607, &o);
    IStream_Release(s);
    printf("msh after-as refs=%ld\n", o.refs);

    /* Normal, released unread. */
    s = stream();
    marshal("release", s, &IID_IPersist, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    rewind_(s);
    hr = CoReleaseMarshalData(s);
    printf("msh release releasedata hr=%08lx pos=%lu refs=%ld\n", (unsigned long)hr, pos_of(s), o.refs);
    rewind_(s);
    unmarshal("release-after", s, &IID_IPersist, &o);
    rewind_(s);
    hr = CoReleaseMarshalData(s);
    printf("msh release releasedata-again hr=%08lx refs=%ld\n", (unsigned long)hr, o.refs);
    IStream_Release(s);

    /* Table strong and weak. */
    s = stream();
    marshal("strong", s, &IID_IPersist, &o, MSHCTX_INPROC, MSHLFLAGS_TABLESTRONG);
    rewind_(s);
    unmarshal("strong-1", s, &IID_IPersist, &o);
    rewind_(s);
    unmarshal("strong-2", s, &IID_IPersist, &o);
    rewind_(s);
    hr = CoReleaseMarshalData(s);
    printf("msh strong releasedata hr=%08lx pos=%lu refs=%ld\n", (unsigned long)hr, pos_of(s), o.refs);
    rewind_(s);
    unmarshal("strong-after", s, &IID_IPersist, &o);
    IStream_Release(s);
    s = stream();
    marshal("weak", s, &IID_IPersist, &o, MSHCTX_INPROC, MSHLFLAGS_TABLEWEAK);
    rewind_(s);
    unmarshal("weak-1", s, &IID_IPersist, &o);
    rewind_(s);
    unmarshal("weak-2", s, &IID_IPersist, &o);
    rewind_(s);
    hr = CoReleaseMarshalData(s);
    printf("msh weak releasedata hr=%08lx refs=%ld\n", (unsigned long)hr, o.refs);
    rewind_(s);
    unmarshal("weak-after", s, &IID_IPersist, &o);
    IStream_Release(s);
    printf("msh table refs-end=%ld\n", o.refs);

    /* Errors. */
    s = stream();
    marshal("noiface", s, &IID_IDispatch, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    marshal("badflags", s, &IID_IUnknown, &o, MSHCTX_INPROC, 0x100);
    marshal("badctx", s, &IID_IUnknown, &o, 9, MSHLFLAGS_NORMAL);
    IStream_Release(s);
    marshal("nullstream", NULL, &IID_IUnknown, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
    {
        HRESULT h;
        __try {
            h = CoMarshalInterface(stream(), &IID_IUnknown, NULL, MSHCTX_INPROC, NULL, 0);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            h = (HRESULT)AV;
        }
        printf("msh nullobject marshal hr=%08lx\n", (unsigned long)h);
        __try {
            h = CoUnmarshalInterface(NULL, &IID_IUnknown, &p);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            h = (HRESULT)AV;
        }
        printf("msh nullstream unmarshal hr=%08lx\n", (unsigned long)h);
        s = stream();
        marshal("nullppv", s, &IID_IUnknown, &o, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
        rewind_(s);
        __try {
            h = CoUnmarshalInterface(s, &IID_IUnknown, NULL);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            h = (HRESULT)AV;
        }
        printf("msh nullppv unmarshal hr=%08lx pos=%lu refs=%ld\n", (unsigned long)h, pos_of(s), o.refs);
        rewind_(s);
        CoReleaseMarshalData(s);
        IStream_Release(s);
    }
    {
        static const unsigned char zeros[64] = {0};
        static const unsigned char meow_bad[8] = {'M', 'E', 'O', 'W', 9, 0, 0, 0};
        static const unsigned char meow_short[24] = {'M', 'E', 'O', 'W', 1, 0, 0, 0};
        ULONG done;
        s = stream();
        unmarshal("empty", s, &IID_IUnknown, &o);
        IStream_Write(s, zeros, sizeof zeros, &done);
        rewind_(s);
        unmarshal("zeros", s, &IID_IUnknown, &o);
        IStream_Release(s);
        s = stream();
        IStream_Write(s, meow_bad, sizeof meow_bad, &done);
        IStream_Write(s, zeros, sizeof zeros, &done);
        rewind_(s);
        unmarshal("meow-flags9", s, &IID_IUnknown, &o);
        IStream_Release(s);
        s = stream();
        IStream_Write(s, meow_short, sizeof meow_short, &done);
        rewind_(s);
        unmarshal("meow-short", s, &IID_IUnknown, &o);
        rewind_(s);
        hr = CoReleaseMarshalData(s);
        printf("msh meow-short releasedata hr=%08lx\n", (unsigned long)hr);
        IStream_Release(s);
        s = stream();
        hr = CoReleaseMarshalData(s);
        printf("msh empty releasedata hr=%08lx\n", (unsigned long)hr);
        IStream_Release(s);
    }

    /* Between threads of the process. */
    to_thread("mta", &o, 1, &IID_IPersist);
    to_thread("sta", &o, 2, &IID_IPersist);
    to_thread("noinit-mta-gone", &o, 0, &IID_IPersist);
    to_thread("custom-iid-mta", &o, 1, &IID_ICustom1607);
    {
        IStream *t = NULL;
        hr = CoMarshalInterThreadInterfaceInStream(&IID_IPersist, (IUnknown *)&o, &t);
        p = (void *)(ULONG_PTR)0xAAAA;
        hr = CoGetInterfaceAndReleaseStream(t, &IID_IPersist, &p);
        printf("msh samethread-direct getrelease hr=%08lx p=%s refs=%ld\n", (unsigned long)hr, p == (void *)&o ? "obj" : "other", o.refs);
        if (SUCCEEDED(hr)) IUnknown_Release((IUnknown *)p);
        hr = CoMarshalInterThreadInterfaceInStream(&IID_IDispatch, (IUnknown *)&o, &t);
        printf("msh inthread-noiface hr=%08lx stream=%p\n", (unsigned long)hr, (void *)t);
        __try {
            hr = CoMarshalInterThreadInterfaceInStream(&IID_IPersist, (IUnknown *)&o, NULL);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)AV;
        }
        printf("msh inthread-nullout hr=%08lx\n", (unsigned long)hr);
        __try {
            hr = CoGetInterfaceAndReleaseStream(NULL, &IID_IPersist, &p);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)AV;
        }
        printf("msh getrelease-null hr=%08lx\n", (unsigned long)hr);
    }
    printf("msh threads refs-end=%ld\n", o.refs);

    /* The free-threaded marshaler. */
    obj_init(&f);
    hr = CoCreateFreeThreadedMarshaler((IUnknown *)&f, &f.ftm);
    printf("msh ftm create hr=%08lx refs=%ld\n", (unsigned long)hr, f.refs);
    if (f.ftm) {
        sizemax("ftm-inproc", &IID_IPersist, &f, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
        sizemax("ftm-local", &IID_IPersist, &f, MSHCTX_LOCAL, MSHLFLAGS_NORMAL);
        s = stream();
        marshal("ftm", s, &IID_IPersist, &f, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
        rewind_(s);
        unmarshal("ftm-1", s, &IID_IPersist, &f);
        rewind_(s);
        unmarshal("ftm-2", s, &IID_IPersist, &f);
        IStream_Release(s);
        s = stream();
        marshal("ftm-release", s, &IID_IPersist, &f, MSHCTX_INPROC, MSHLFLAGS_NORMAL);
        rewind_(s);
        hr = CoReleaseMarshalData(s);
        printf("msh ftm-release releasedata hr=%08lx pos=%lu refs=%ld\n", (unsigned long)hr, pos_of(s), f.refs);
        IStream_Release(s);
        s = stream();
        marshal("ftm-strong", s, &IID_IPersist, &f, MSHCTX_INPROC, MSHLFLAGS_TABLESTRONG);
        rewind_(s);
        unmarshal("ftm-strong-1", s, &IID_IPersist, &f);
        rewind_(s);
        unmarshal("ftm-strong-2", s, &IID_IPersist, &f);
        rewind_(s);
        hr = CoReleaseMarshalData(s);
        printf("msh ftm-strong releasedata hr=%08lx refs=%ld\n", (unsigned long)hr, f.refs);
        IStream_Release(s);
        s = stream();
        marshal("ftm-local", s, &IID_IPersist, &f, MSHCTX_LOCAL, MSHLFLAGS_NORMAL);
        rewind_(s);
        unmarshal("ftm-local", s, &IID_IPersist, &f);
        IStream_Release(s);
        to_thread("ftm-mta", &f, 1, &IID_IPersist);
        {
            IMarshal *m = NULL;
            CLSID cl;
            IUnknown_QueryInterface(f.ftm, &IID_IMarshal, (void **)&m);
            if (m) {
                hr = IMarshal_GetUnmarshalClass(m, &IID_IPersist, &f, MSHCTX_INPROC, NULL, MSHLFLAGS_NORMAL, &cl);
                printf("msh ftm unmarshalclass-inproc hr=%08lx clsid=", (unsigned long)hr);
                pguid(&cl);
                hr = IMarshal_GetUnmarshalClass(m, &IID_IPersist, &f, MSHCTX_LOCAL, NULL, MSHLFLAGS_NORMAL, &cl);
                printf(" local hr=%08lx clsid=", (unsigned long)hr);
                pguid(&cl);
                printf("\n");
                IMarshal_Release(m);
            }
        }
        printf("msh ftm refs-end=%ld\n", f.refs);
    }
    {
        IUnknown *ftm = NULL;
        hr = CoCreateFreeThreadedMarshaler(NULL, &ftm);
        printf("msh ftm-nullouter hr=%08lx nonnull=%d\n", (unsigned long)hr, ftm != NULL);
        if (ftm) IUnknown_Release(ftm);
        __try {
            hr = CoCreateFreeThreadedMarshaler(NULL, NULL);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            hr = (HRESULT)AV;
        }
        printf("msh ftm-nullout hr=%08lx\n", (unsigned long)hr);
    }
}

/* An object with its own IMarshal: laid out with the interface pointer
 * second. */
typedef struct CObj {
    void **vt;
    void **mvt;
    LONG refs;
} CObj;
static Obj *cm_target;
static CObj *cof(void *m) { return (CObj *)((char *)m - sizeof(void *)); }
static HRESULT STDMETHODCALLTYPE c_qi(CObj *t, REFIID r, void **p) {
    if (same(r, &IID_IUnknown) || same(r, &IID_IPersist)) {
        *p = t;
        InterlockedIncrement(&t->refs);
        return S_OK;
    }
    if (same(r, &IID_IMarshal)) {
        *p = &t->mvt;
        InterlockedIncrement(&t->refs);
        return S_OK;
    }
    *p = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE c_addref(CObj *t) { return InterlockedIncrement(&t->refs); }
static ULONG STDMETHODCALLTYPE c_release(CObj *t) { return InterlockedDecrement(&t->refs); }
static HRESULT STDMETHODCALLTYPE cm_qi(void *m, REFIID r, void **p) { return c_qi(cof(m), r, p); }
static ULONG STDMETHODCALLTYPE cm_addref(void *m) { return c_addref(cof(m)); }
static ULONG STDMETHODCALLTYPE cm_release(void *m) { return c_release(cof(m)); }
static HRESULT STDMETHODCALLTYPE cm_unmarshal(void *m, IStream *s, REFIID r, void **p) {
    char buf[9] = {0};
    ULONG done = 0;
    (void)m;
    IStream_Read(s, buf, 8, &done);
    printf("cm  UnmarshalInterface read=%s iid=", buf);
    pguid(r);
    printf("\n");
    return o_qi(cm_target, r, p);
}
static HRESULT STDMETHODCALLTYPE c_classid(CObj *t, CLSID *c) {
    (void)t;
    *c = IID_ICustom1607;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE m_getclass(void *m, REFIID r, void *pv, DWORD ctx, void *pvctx, DWORD flags, CLSID *c) {
    (void)m; (void)pv; (void)pvctx;
    printf("cm  GetUnmarshalClass iid=");
    pguid(r);
    printf(" ctx=%lu flags=%lu\n", (unsigned long)ctx, (unsigned long)flags);
    *c = CLSID_Unmarshal1607;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE m_sizemax(void *m, REFIID r, void *pv, DWORD ctx, void *pvctx, DWORD flags, DWORD *size) {
    (void)m; (void)pv; (void)pvctx; (void)r;
    printf("cm  GetMarshalSizeMax ctx=%lu flags=%lu\n", (unsigned long)ctx, (unsigned long)flags);
    *size = 20;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE m_marshal(void *m, IStream *s, REFIID r, void *pv, DWORD ctx, void *pvctx, DWORD flags) {
    ULONG done = 0;
    LARGE_INTEGER zero = {0};
    ULARGE_INTEGER pos = {0};
    (void)pvctx; (void)r;
    IStream_Seek(s, zero, STREAM_SEEK_CUR, &pos);
    printf("cm  MarshalInterface pv-is-obj=%d ctx=%lu flags=%lu pos=%lu\n", pv == (void *)cof(m), (unsigned long)ctx, (unsigned long)flags,
           (unsigned long)pos.QuadPart);
    return IStream_Write(s, "OTW1607!", 8, &done);
}
static HRESULT STDMETHODCALLTYPE m_releasedata(void *m, IStream *s) {
    char buf[9] = {0};
    ULONG done = 0;
    (void)m;
    IStream_Read(s, buf, 8, &done);
    printf("cm  ReleaseMarshalData read=%s\n", buf);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE m_disconnect(void *m, DWORD r) { (void)m; (void)r; return S_OK; }
static HRESULT STDMETHODCALLTYPE f_qi(void *f, REFIID r, void **p) {
    if (same(r, &IID_IUnknown) || same(r, &IID_IClassFactory)) {
        *p = f;
        return S_OK;
    }
    *p = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE f_ref(void *f) { (void)f; return 1; }
static HRESULT STDMETHODCALLTYPE f_lock(void *f, BOOL l) { (void)f; (void)l; return S_OK; }
static void *cobj_vtable[] = {(void *)c_qi, (void *)c_addref, (void *)c_release, (void *)c_classid};
static void *cmarshal_vtable[] = {(void *)cm_qi, (void *)cm_addref, (void *)cm_release, (void *)m_getclass, (void *)m_sizemax,
                                  (void *)m_marshal, (void *)cm_unmarshal, (void *)m_releasedata, (void *)m_disconnect};
static CObj cunmarshaler = {cobj_vtable, cmarshal_vtable, 1};
static HRESULT STDMETHODCALLTYPE g_create(void *f, IUnknown *outer, REFIID r, void **p) {
    (void)f; (void)outer;
    printf("cm  factory CreateInstance iid=");
    pguid(r);
    printf("\n");
    return c_qi(&cunmarshaler, r, p);
}
static void *gfactory_vtable[] = {(void *)f_qi, (void *)f_ref, (void *)f_ref, (void *)g_create, (void *)f_lock};
static struct { void **vt; } gfactory = {gfactory_vtable};

static void cm_round(void) {
    CObj c = {cobj_vtable, cmarshal_vtable, 1};
    Obj target;
    IStream *s;
    DWORD cookie = 0;
    HRESULT hr;
    ULONG size = 0;
    void *p;
    obj_init(&target);
    cm_target = &target;
    hr = CoRegisterClassObject(&CLSID_Unmarshal1607, (IUnknown *)&gfactory, CLSCTX_INPROC_SERVER, REGCLS_MULTIPLEUSE, &cookie);
    printf("cm register hr=%08lx\n", (unsigned long)hr);
    hr = CoGetMarshalSizeMax(&size, &IID_IPersist, (IUnknown *)&c, MSHCTX_INPROC, NULL, MSHLFLAGS_NORMAL);
    printf("cm sizemax hr=%08lx size=%lu\n", (unsigned long)hr, (unsigned long)size);
    s = stream();
    hr = CoMarshalInterface(s, &IID_IPersist, (IUnknown *)&c, MSHCTX_INPROC, NULL, MSHLFLAGS_NORMAL);
    printf("cm marshal hr=%08lx pos=%lu refs=%ld", (unsigned long)hr, pos_of(s), c.refs);
    dump(s);
    printf("\n");
    rewind_(s);
    p = NULL;
    hr = CoUnmarshalInterface(s, &IID_IPersist, &p);
    printf("cm unmarshal hr=%08lx p=%s pos=%lu target-refs=%ld\n", (unsigned long)hr, p == (void *)&target ? "target" : p ? "other" : "null",
           pos_of(s), target.refs);
    if (p) IUnknown_Release((IUnknown *)p);
    rewind_(s);
    hr = CoReleaseMarshalData(s);
    printf("cm releasedata hr=%08lx pos=%lu\n", (unsigned long)hr, pos_of(s));
    IStream_Release(s);
    s = stream();
    hr = CoMarshalInterface(s, &IID_IPersist, (IUnknown *)&c, MSHCTX_LOCAL, NULL, MSHLFLAGS_TABLESTRONG);
    printf("cm marshal-local-strong hr=%08lx pos=%lu\n", (unsigned long)hr, pos_of(s));
    IStream_Release(s);
    CoRevokeClassObject(cookie);
    s = stream();
    CoMarshalInterface(s, &IID_IPersist, (IUnknown *)&c, MSHCTX_INPROC, NULL, MSHLFLAGS_NORMAL);
    rewind_(s);
    p = (void *)(ULONG_PTR)0xAAAA;
    hr = CoUnmarshalInterface(s, &IID_IPersist, &p);
    printf("cm unmarshal-unregistered hr=%08lx p=%s pos=%lu\n", (unsigned long)hr,
           p == (void *)(ULONG_PTR)0xAAAA ? "untouched" : p ? "other" : "null", pos_of(s));
    IStream_Release(s);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("ptr %u\n", (unsigned)sizeof(void *));
    str_round("noinit");
    str_positions();
    if (SUCCEEDED(CoInitializeEx(NULL, COINIT_APARTMENTTHREADED))) {
        str_round("init");
        str_siblings();
        dup_round();
        cls_round();
        mk_round();
        CoUninitialize();
    }
    msh_round();
    cm_round();
    CoUninitialize();
    return 0;
}
