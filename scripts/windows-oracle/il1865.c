/* COMCTL32 6's image list as an IImageList (#1865): whether an HIMAGELIST
 * is the IImageList pointer, what QueryInterface gives, the reference
 * counts of AddRef/Release around ImageList_Create, ImageList_Destroy,
 * QueryInterface, SHGetImageList and ImageList_CoCreateInstance, and what
 * each IImageList method returns for a 16 x 16 list (and for an index past
 * its images).
 *
 * Built: cl /nologo /W3 il1865.c comctl32.lib shell32.lib ole32.lib
 *   gdi32.lib user32.lib, with a common controls 6 manifest.
 */
#define COBJMACROS
#include <windows.h>
#include <commctrl.h>
#include <commoncontrols.h>
#include <shellapi.h>
#include <stdio.h>
#include <string.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static const GUID IID_IImageList_ = {0x46EB5926, 0x582E, 0x4017, {0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50}};
static const GUID IID_IImageList2_ = {0x192B9D83, 0x50FC, 0x457B, {0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1}};
static const GUID IID_IUnknown_ = {0, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_IStream_ = {0x0000000C, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID CLSID_ImageList_ = {0x7C476BA2, 0x02B1, 0x48F4, {0x80, 0x48, 0xB2, 0x46, 0x19, 0xDD, 0xC0, 0x58}};

typedef HRESULT (WINAPI *QueryFn)(HIMAGELIST, REFIID, void **);
typedef HRESULT (WINAPI *CoCreateFn)(REFCLSID, const IUnknown *, REFIID, void **);

/* The count AddRef gives, Released again: the references held. */
static ULONG refs(IImageList *l)
{
    ULONG n = IImageList_AddRef(l);
    IImageList_Release(l);
    return n - 1;
}

static HBITMAP bitmap(int w, int h)
{
    HDC dc = GetDC(NULL);
    HBITMAP b = CreateCompatibleBitmap(dc, w, h);
    ReleaseDC(NULL, dc);
    return b;
}

/* argv[1]: the part run ("methods", "life", "system", "cocreate",
 * "null"), each in a process of its own (a part may crash). */
int main(int argc, char **argv)
{
    const char *part = argc > 1 ? argv[1] : "methods";
    HMODULE comctl;
    QueryFn query;
    CoCreateFn cocreate;
    HIMAGELIST h, h2;
    IImageList *l, *c;
    void *p;
    HRESULT hr;
    int i, cx, cy, n;
    COLORREF old;
    HICON icon;
    IMAGEINFO info;
    RECT rc;
    DWORD flags;
    ULONG r;
    BOOL ok;
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    CoInitialize(NULL);
    InitCommonControls();
    comctl = GetModuleHandleA("comctl32.dll");
    query = (QueryFn)GetProcAddress(comctl, "HIMAGELIST_QueryInterface");
    cocreate = (CoCreateFn)GetProcAddress(comctl, "ImageList_CoCreateInstance");
    printf("HIMAGELIST_QueryInterface %s ImageList_CoCreateInstance %s\n", query ? "found" : "missing", cocreate ? "found" : "missing");

    h = ImageList_Create(16, 16, ILC_COLOR32 | ILC_MASK, 1, 1);
    l = (IImageList *)h;
    printf("create: refs %lu\n", refs(l));
    for (i = 0; i < 4; i++) {
        const GUID *iid = i == 0 ? &IID_IImageList_ : i == 1 ? &IID_IImageList2_ : i == 2 ? &IID_IUnknown_ : &IID_IStream_;
        const char *name = i == 0 ? "IImageList" : i == 1 ? "IImageList2" : i == 2 ? "IUnknown" : "IStream";
        p = (void *)0x5555;
        hr = query(h, iid, &p);
        printf("HIMAGELIST_QueryInterface %s hr=%08lx same=%d null=%d refs %lu\n", name, hr, p == (void *)h, p == NULL, refs(l));
        if (hr == S_OK)
            IUnknown_Release((IUnknown *)p);
        p = (void *)0x5555;
        hr = IImageList_QueryInterface(l, iid, &p);
        printf("QueryInterface %s hr=%08lx same=%d null=%d refs %lu\n", name, hr, p == (void *)h, p == NULL, refs(l));
        if (hr == S_OK)
            IUnknown_Release((IUnknown *)p);
    }
    if (!strcmp(part, "null")) {
        p = (void *)0x5555;
        hr = query(NULL, &IID_IImageList_, &p);
        printf("HIMAGELIST_QueryInterface NULL hr=%08lx p=%s\n", hr, p == (void *)0x5555 ? "untouched" : p ? "set" : "NULL");
    }

    if (!strcmp(part, "methods")) {
    n = -7;
    hr = IImageList_GetImageCount(l, &n);
    printf("GetImageCount hr=%08lx n=%d\n", hr, n);
    hr = IImageList_SetImageCount(l, 3);
    IImageList_GetImageCount(l, &n);
    printf("SetImageCount(3) hr=%08lx n=%d api=%d\n", hr, n, ImageList_GetImageCount(h));
    cx = cy = -7;
    hr = IImageList_GetIconSize(l, &cx, &cy);
    printf("GetIconSize hr=%08lx %dx%d\n", hr, cx, cy);
    old = 0x1234;
    hr = IImageList_SetBkColor(l, RGB(1, 2, 3), &old);
    printf("SetBkColor hr=%08lx old=%08lx\n", hr, old);
    old = 0x1234;
    hr = IImageList_GetBkColor(l, &old);
    printf("GetBkColor hr=%08lx %08lx api=%08lx\n", hr, old, ImageList_GetBkColor(h));
    i = -7;
    hr = IImageList_Add(l, bitmap(32, 16), NULL, &i);
    IImageList_GetImageCount(l, &n);
    printf("Add(32x16) hr=%08lx i=%d n=%d\n", hr, i, n);
    i = -7;
    hr = IImageList_AddMasked(l, bitmap(16, 16), RGB(255, 0, 255), &i);
    printf("AddMasked hr=%08lx i=%d\n", hr, i);
    hr = IImageList_Replace(l, 0, bitmap(16, 16), NULL);
    printf("Replace(0) hr=%08lx\n", hr);
    hr = IImageList_Replace(l, 99, bitmap(16, 16), NULL);
    printf("Replace(99) hr=%08lx\n", hr);
    icon = (HICON)0x5555;
    hr = IImageList_GetIcon(l, 0, ILD_NORMAL, &icon);
    printf("GetIcon(0) hr=%08lx icon=%s\n", hr, icon == (HICON)0x5555 ? "untouched" : icon ? "set" : "NULL");
    i = -7;
    hr = IImageList_ReplaceIcon(l, -1, icon, &i);
    printf("ReplaceIcon(-1) hr=%08lx i=%d\n", hr, i);
    i = -7;
    hr = IImageList_ReplaceIcon(l, 0, icon, &i);
    printf("ReplaceIcon(0) hr=%08lx i=%d\n", hr, i);
    icon = (HICON)0x5555;
    hr = IImageList_GetIcon(l, 99, ILD_NORMAL, &icon);
    printf("GetIcon(99) hr=%08lx icon=%s\n", hr, icon == (HICON)0x5555 ? "untouched" : icon ? "set" : "NULL");
    memset(&info, 0xAB, sizeof info);
    hr = IImageList_GetImageInfo(l, 1, &info);
    printf("GetImageInfo(1) hr=%08lx rc=%ld,%ld,%ld,%ld image=%s mask=%s\n", hr, info.rcImage.left, info.rcImage.top, info.rcImage.right,
           info.rcImage.bottom, info.hbmImage ? "set" : "NULL", info.hbmMask ? "set" : "NULL");
    hr = IImageList_GetImageInfo(l, 99, &info);
    printf("GetImageInfo(99) hr=%08lx\n", hr);
    memset(&rc, 0xAB, sizeof rc);
    hr = IImageList_GetImageRect(l, 1, &rc);
    printf("GetImageRect(1) hr=%08lx rc=%ld,%ld,%ld,%ld\n", hr, rc.left, rc.top, rc.right, rc.bottom);
    hr = IImageList_GetImageRect(l, 99, &rc);
    printf("GetImageRect(99) hr=%08lx\n", hr);
    hr = IImageList_SetOverlayImage(l, 1, 1);
    printf("SetOverlayImage(1, 1) hr=%08lx\n", hr);
    i = -7;
    hr = IImageList_GetOverlayImage(l, 1, &i);
    printf("GetOverlayImage(1) hr=%08lx i=%d\n", hr, i);
    i = -7;
    hr = IImageList_GetOverlayImage(l, 2, &i);
    printf("GetOverlayImage(2) hr=%08lx i=%d\n", hr, i);
    flags = 0x5555;
    hr = IImageList_GetItemFlags(l, 0, &flags);
    printf("GetItemFlags(0) hr=%08lx flags=%08lx\n", hr, flags);
    p = NULL;
    hr = IImageList_Clone(l, &IID_IImageList_, &p);
    c = (IImageList *)p;
    n = -7;
    if (c)
        IImageList_GetImageCount(c, &n);
    printf("Clone hr=%08lx other=%d n=%d refs %lu\n", hr, p != NULL && p != (void *)l, n, c ? refs(c) : 0);
    if (c) {
        r = IImageList_Release(c);
        printf("Clone Release -> %lu\n", r);
    }
    hr = IImageList_Remove(l, 99);
    printf("Remove(99) hr=%08lx\n", hr);
    hr = IImageList_Remove(l, 0);
    IImageList_GetImageCount(l, &n);
    printf("Remove(0) hr=%08lx n=%d\n", hr, n);
    hr = IImageList_SetIconSize(l, 24, 24);
    IImageList_GetImageCount(l, &n);
    IImageList_GetIconSize(l, &cx, &cy);
    printf("SetIconSize(24) hr=%08lx n=%d %dx%d\n", hr, n, cx, cy);
    hr = IImageList_Remove(l, -1);
    IImageList_GetImageCount(l, &n);
    printf("Remove(-1) hr=%08lx n=%d\n", hr, n);
    hr = IImageList_GetIcon(l, 0, ILD_NORMAL, &icon);
    printf("GetIcon(0) of none hr=%08lx\n", hr);
    }

    if (!strcmp(part, "life")) {
    IImageList_AddRef(l);
    printf("AddRef: refs %lu\n", refs(l));
    ok = ImageList_Destroy(h);
    printf("Destroy with 2 refs -> %d refs %lu count %d\n", ok, refs(l), ImageList_GetImageCount(h));
    r = IImageList_Release(l);
    printf("Release -> %lu\n", r);

    h2 = ImageList_Create(16, 16, ILC_COLOR32, 1, 1);
    r = IImageList_Release((IImageList *)h2);
    printf("Release of a new list -> %lu\n", r);

    h2 = ImageList_Create(16, 16, ILC_COLOR32, 1, 1);
    ok = ImageList_Destroy(h2);
    printf("Destroy of a new list -> %d\n", ok);
    ok = ImageList_Destroy(NULL);
    printf("Destroy(NULL) -> %d\n", ok);
    }

    if (!strcmp(part, "system")) {
    for (i = 0; i < 2; i++) {
        p = NULL;
        hr = SHGetImageList(SHIL_EXTRALARGE, &IID_IImageList_, &p);
        printf("SHGetImageList(2) hr=%08lx refs %lu\n", hr, p ? refs((IImageList *)p) : 0);
    }
    r = IImageList_Release((IImageList *)p);
    printf("Release -> %lu refs %lu\n", r, refs((IImageList *)p));
    ok = ImageList_Destroy((HIMAGELIST)p);
    printf("Destroy of the system list -> %d refs %lu\n", ok, refs((IImageList *)p));
    p = NULL;
    hr = SHGetImageList(SHIL_EXTRALARGE, &IID_IImageList_, &p);
    icon = NULL;
    printf("SHGetImageList(2) again hr=%08lx count>0 %d\n", hr, p ? ImageList_GetImageCount((HIMAGELIST)p) > 0 : -1);
    if (p) {
        hr = IImageList_GetIcon((IImageList *)p, 0, ILD_TRANSPARENT, &icon);
        printf("its GetIcon(0) hr=%08lx icon=%s\n", hr, icon ? "set" : "NULL");
        icon = ImageList_GetIcon((HIMAGELIST)p, 0, ILD_TRANSPARENT);
        printf("ImageList_GetIcon(0) %s\n", icon ? "set" : "NULL");
    }
    }

    if (!strcmp(part, "cocreate")) {
    p = (void *)0x5555;
    hr = cocreate(&CLSID_ImageList_, NULL, &IID_IImageList_, &p);
    printf("ImageList_CoCreateInstance hr=%08lx p=%s\n", hr, p == (void *)0x5555 ? "untouched" : p ? "set" : "NULL");
    if (hr == S_OK && p) {
        l = (IImageList *)p;
        printf("  refs %lu\n", refs(l));
        cx = cy = -7;
        hr = IImageList_GetIconSize(l, &cx, &cy);
        printf("  GetIconSize hr=%08lx %dx%d\n", hr, cx, cy);
        hr = IImageList_GetImageCount(l, &n);
        printf("  GetImageCount hr=%08lx n=%d\n", hr, n);
        c = NULL;
        hr = IImageList_QueryInterface(l, &IID_IImageList2_, (void **)&c);
        if (c) {
            hr = IImageList2_Initialize((IImageList2 *)c, 20, 20, ILC_COLOR32, 1, 1);
            IImageList_GetIconSize(l, &cx, &cy);
            printf("  IImageList2::Initialize hr=%08lx %dx%d\n", hr, cx, cy);
            IUnknown_Release((IUnknown *)c);
        }
        r = IImageList_Release(l);
        printf("  Release -> %lu\n", r);
    }
    p = (void *)0x5555;
    hr = cocreate(&IID_IStream_, NULL, &IID_IImageList_, &p);
    printf("ImageList_CoCreateInstance other class hr=%08lx p=%s\n", hr, p == (void *)0x5555 ? "untouched" : p ? "set" : "NULL");
    p = (void *)0x5555;
    hr = cocreate(&CLSID_ImageList_, NULL, &IID_IStream_, &p);
    printf("ImageList_CoCreateInstance IStream hr=%08lx p=%s\n", hr, p == (void *)0x5555 ? "untouched" : p ? "set" : "NULL");
    }
    printf("done\n");
    return 0;
}
