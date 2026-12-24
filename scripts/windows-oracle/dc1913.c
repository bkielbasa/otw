/* What Double Commander calls that OTW lacked (#1913): StrRetToBufW of
 * each STRRET kind and EnumPropsA over a window's properties.
 *
 * Built: cl /nologo /W3 dc1913.c user32.lib shlwapi.lib ole32.lib
 * Prints lines of
 *   strret KIND cch=N -> hr=H buf="..." [freed]
 *   enum CASE -> ret=R  then  prop atom|string=NAME data=D  per callback
 */
#include <windows.h>
#include <shlwapi.h>
#include <shlobj.h>
#include <stdio.h>

static void show(const char *kind, UINT cch, HRESULT hr, const WCHAR *buf)
{
    printf("strret %s cch=%u -> hr=%08lx buf=\"%ls\"\n", kind, cch, (unsigned long)hr, buf);
}

static void strrets(void)
{
    WCHAR buf[16];
    STRRET s;
    /* An item ID list whose bytes hold an ANSI string at offset 4. */
    static BYTE pidl[32] = { 12, 0, 'x', 'y', 'o', 'f', 'f', 's', 'e', 't', 0, 0, 0, 0 };
    UINT sizes[] = { 16, 4, 1 };
    int i;
    for (i = 0; i < 3; i++) {
        UINT cch = sizes[i];
        LPWSTR text = (LPWSTR)CoTaskMemAlloc(32);
        lstrcpyW(text, L"wide text");
        s.uType = STRRET_WSTR;
        s.pOleStr = text;
        wmemset(buf, L'#', 16);
        buf[15] = 0;
        show("wstr", cch, StrRetToBufW(&s, NULL, buf, cch), buf);
        printf("strret wstr after: pOleStr %s\n", s.pOleStr == NULL ? "NULL" : "kept");

        s.uType = STRRET_CSTR;
        lstrcpyA(s.cStr, "ansi text");
        wmemset(buf, L'#', 16);
        buf[15] = 0;
        show("cstr", cch, StrRetToBufW(&s, NULL, buf, cch), buf);

        s.uType = STRRET_OFFSET;
        s.uOffset = 4;
        wmemset(buf, L'#', 16);
        buf[15] = 0;
        show("offset", cch, StrRetToBufW(&s, (PCUITEMID_CHILD)pidl, buf, cch), buf);
    }
    s.uType = 7;
    wmemset(buf, L'#', 16);
    buf[15] = 0;
    show("type7", 16, StrRetToBufW(&s, NULL, buf, 16), buf);
    {
        LPWSTR text = (LPWSTR)CoTaskMemAlloc(32);
        lstrcpyW(text, L"zero");
        s.uType = STRRET_WSTR;
        s.pOleStr = text;
        wmemset(buf, L'#', 16);
        buf[15] = 0;
        show("wstr", 0, StrRetToBufW(&s, NULL, buf, 0), buf);
        printf("strret wstr cch=0 after: pOleStr %s\n", s.pOleStr == NULL ? "NULL" : "kept");
    }
}

static int stop_after;
static int seen;

static BOOL CALLBACK each(HWND hwnd, LPCSTR name, HANDLE data)
{
    (void)hwnd;
    seen++;
    if ((ULONG_PTR)name < 0x10000)
        printf("prop atom=%lu data=%lu\n", (unsigned long)(ULONG_PTR)name, (unsigned long)(ULONG_PTR)data);
    else
        printf("prop string=%s data=%lu\n", name, (unsigned long)(ULONG_PTR)data);
    return stop_after == 0 || seen < stop_after ? 7 : FALSE;
}

static void props(void)
{
    HWND w = CreateWindowExA(0, "STATIC", "p", 0, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    ATOM gamma = GlobalAddAtomA("GammaAtom");
    seen = 0;
    printf("enum none -> ret=%d\n", EnumPropsA(w, each));
    SetPropA(w, "Alpha", (HANDLE)1);
    SetPropA(w, "beta", (HANDLE)2);
    SetPropA(w, MAKEINTATOM(gamma), (HANDLE)3);
    SetPropA(w, MAKEINTATOM(5), (HANDLE)4);
    SetPropA(w, "ALPHA", (HANDLE)5);
    printf("gamma atom=%u\n", gamma);
    seen = 0;
    stop_after = 0;
    printf("enum all -> ret=%d\n", EnumPropsA(w, each));
    seen = 0;
    stop_after = 2;
    printf("enum stop2 -> ret=%d\n", EnumPropsA(w, each));
    RemovePropA(w, "beta");
    seen = 0;
    stop_after = 0;
    printf("enum removed -> ret=%d\n", EnumPropsA(w, each));
    SetLastError(0);
    printf("enum badwindow -> ret=%d err=%lu\n", EnumPropsA((HWND)0x1234560, each), GetLastError());
    DestroyWindow(w);
}

int main(void)
{
    CoInitialize(NULL);
    strrets();
    props();
    return 0;
}
