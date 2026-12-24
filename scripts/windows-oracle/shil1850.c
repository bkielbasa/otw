/* SHELL32's SHGetImageList, as Inno Setup 6's setup imports it (#1850):
 * each SHIL_ list with IID_IImageList and IID_IImageList2, another IID,
 * a NULL out pointer, a list past the last; whether a list is the same
 * HIMAGELIST SHGetFileInfo(SHGFI_SYSICONIMAGELIST) gives, its icon size
 * and whether it has images; a second call's pointer.
 *
 * Built: cl /nologo /W3 shil1850.c shell32.lib comctl32.lib ole32.lib
 *   with a common controls 6 manifest (as Inno's).
 */
#define COBJMACROS
#include <windows.h>
#include <commctrl.h>
#include <commoncontrols.h>
#include <shellapi.h>
#include <stdio.h>

#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static const GUID IID_IImageList_ = {0x46EB5926, 0x582E, 0x4017, {0x9F, 0xDF, 0xE8, 0x99, 0x8D, 0xAA, 0x09, 0x50}};
static const GUID IID_IImageList2_ = {0x192B9D83, 0x50FC, 0x457B, {0x90, 0xA0, 0x2B, 0x82, 0xA8, 0xB5, 0xDA, 0xE1}};
static const GUID IID_IUnknown_ = {0, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_IStream_ = {0x0000000C, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

int main(void)
{
    SHFILEINFOW fi;
    HIMAGELIST big, little;
    int i, cx, cy;
    HRESULT hr;
    void *p, *q;
    setvbuf(stdout, NULL, _IONBF, 0);
    CoInitialize(NULL);
    big = (HIMAGELIST)SHGetFileInfoW(L"C:\\", 0, &fi, sizeof fi, SHGFI_SYSICONINDEX | SHGFI_LARGEICON);
    little = (HIMAGELIST)SHGetFileInfoW(L"C:\\", 0, &fi, sizeof fi, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
    printf("SHGetFileInfo large %s small %s\n", big ? "made" : "NULL", little ? "made" : "NULL");
    for (i = 0; i <= 6; i++) {
        p = (void *)0x5555;
        SetLastError(0);
        hr = SHGetImageList(i, &IID_IImageList_, &p);
        cx = cy = -1;
        if (SUCCEEDED(hr) && p)
            ImageList_GetIconSize((HIMAGELIST)p, &cx, &cy);
        printf("SHGetImageList(%d, IImageList) -> hr=%08x err=%u p=%s large=%d small=%d icon=%dx%d count>0=%d\n", i, (unsigned)hr, GetLastError(),
               p == (void *)0x5555 ? "untouched" : p ? "set" : "NULL", p == (void *)big, p == (void *)little, cx, cy,
               SUCCEEDED(hr) && p ? ImageList_GetImageCount((HIMAGELIST)p) > 0 : -1);
        q = (void *)0x5555;
        hr = SHGetImageList(i, &IID_IImageList_, &q);
        printf("  again -> hr=%08x same=%d\n", (unsigned)hr, p == q);
        q = (void *)0x5555;
        hr = SHGetImageList(i, &IID_IImageList2_, &q);
        printf("  IImageList2 -> hr=%08x p=%s same=%d\n", (unsigned)hr, q == (void *)0x5555 ? "untouched" : q ? "set" : "NULL", p == q);
        q = (void *)0x5555;
        hr = SHGetImageList(i, &IID_IUnknown_, &q);
        printf("  IUnknown -> hr=%08x p=%s same=%d\n", (unsigned)hr, q == (void *)0x5555 ? "untouched" : q ? "set" : "NULL", p == q);
        q = (void *)0x5555;
        hr = SHGetImageList(i, &IID_IStream_, &q);
        printf("  IStream -> hr=%08x p=%s\n", (unsigned)hr, q == (void *)0x5555 ? "untouched" : q ? "set" : "NULL");
    }
    hr = SHGetImageList(-1, &IID_IImageList_, &p);
    printf("SHGetImageList(-1) -> hr=%08x\n", (unsigned)hr);
    hr = SHGetImageList(1, &IID_IImageList_, NULL);
    printf("SHGetImageList(1, NULL) -> hr=%08x\n", (unsigned)hr);
    return 0;
}
