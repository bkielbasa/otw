/* COMCTL32's flat scroll bars, as the Delphi VCL of Inno Setup 6's setup
 * imports them (#1850): FlatSB_* on a window that never had
 * InitializeFlatSB (what they answer, and whether they reach the window's
 * standard scroll bars), then after InitializeFlatSB, after a second one,
 * after UninitializeFlatSB, and of a window that does not exist.
 *
 * Built: cl /nologo /W3 flatsb1850.c comctl32.lib user32.lib
 *   and with /DV6 for common controls 6 (Inno's manifest asks for it).
 * Prints one line per call: what, the return value, the last error, and
 * what the standard scroll bar of the window says after it.
 */
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>

#ifdef V6
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")
#endif

static void standard(HWND w, const char *what, BOOL ret)
{
    SCROLLINFO si;
    DWORD err = GetLastError();
    si.cbSize = sizeof si;
    si.fMask = SIF_ALL;
    si.nMin = si.nMax = si.nPage = si.nPos = -7;
    if (!GetScrollInfo(w, SB_VERT, &si))
        si.nMin = si.nMax = si.nPage = si.nPos = -1;
    printf("%s -> ret=%d err=%u | vert min=%d max=%d page=%u pos=%d style=%08x\n", what, ret, err, si.nMin, si.nMax, si.nPage, si.nPos,
           (unsigned)GetWindowLongW(w, GWL_STYLE) & (WS_VSCROLL | WS_HSCROLL));
}

static void calls(HWND w, const char *stage)
{
    SCROLLINFO si;
    INT prop, lo, hi;
    BOOL ret;
    char what[128];
#define ONE(label, call) do { SetLastError(0); ret = (BOOL)(call); sprintf(what, "%s %s", stage, label); standard(w, what, ret); } while (0)
    prop = 0x5555;
    ONE("FlatSB_GetScrollProp(WSB_PROP_VSTYLE)", FlatSB_GetScrollProp(w, WSB_PROP_VSTYLE, &prop));
    printf("  prop=%d\n", prop);
    ONE("FlatSB_SetScrollProp(WSB_PROP_VSTYLE, FSB_FLAT_MODE, TRUE)", FlatSB_SetScrollProp(w, WSB_PROP_VSTYLE, FSB_FLAT_MODE, TRUE));
    prop = 0x5555;
    ONE("FlatSB_GetScrollProp(WSB_PROP_VSTYLE) again", FlatSB_GetScrollProp(w, WSB_PROP_VSTYLE, &prop));
    printf("  prop=%d\n", prop);
    prop = 0x5555;
    ONE("FlatSB_GetScrollProp(WSB_PROP_CYVSCROLL)", FlatSB_GetScrollProp(w, WSB_PROP_CYVSCROLL, &prop));
    printf("  prop=%d\n", prop);
    ONE("FlatSB_SetScrollProp(WSB_PROP_VBKGCOLOR, 0x123456, FALSE)", FlatSB_SetScrollProp(w, WSB_PROP_VBKGCOLOR, 0x123456, FALSE));
    si.cbSize = sizeof si;
    si.fMask = SIF_ALL;
    si.nMin = 0; si.nMax = 100; si.nPage = 10; si.nPos = 20;
    ONE("FlatSB_SetScrollInfo(SB_VERT, 0..100 page 10 pos 20)", FlatSB_SetScrollInfo(w, SB_VERT, &si, FALSE));
    si.fMask = SIF_ALL;
    si.nMin = si.nMax = si.nPage = si.nPos = -9;
    ONE("FlatSB_GetScrollInfo(SB_VERT)", FlatSB_GetScrollInfo(w, SB_VERT, &si));
    printf("  info min=%d max=%d page=%u pos=%d\n", si.nMin, si.nMax, si.nPage, si.nPos);
    ONE("FlatSB_SetScrollPos(SB_VERT, 30)", FlatSB_SetScrollPos(w, SB_VERT, 30, FALSE));
    ONE("FlatSB_GetScrollPos(SB_VERT)", FlatSB_GetScrollPos(w, SB_VERT));
    ONE("FlatSB_SetScrollRange(SB_VERT, 5, 50)", FlatSB_SetScrollRange(w, SB_VERT, 5, 50, FALSE));
    lo = hi = -9;
    ONE("FlatSB_GetScrollRange(SB_VERT)", FlatSB_GetScrollRange(w, SB_VERT, &lo, &hi));
    printf("  range %d..%d\n", lo, hi);
    ONE("FlatSB_EnableScrollBar(SB_VERT, ESB_DISABLE_BOTH)", FlatSB_EnableScrollBar(w, SB_VERT, ESB_DISABLE_BOTH));
    ONE("FlatSB_EnableScrollBar(SB_VERT, ESB_ENABLE_BOTH)", FlatSB_EnableScrollBar(w, SB_VERT, ESB_ENABLE_BOTH));
    ONE("FlatSB_ShowScrollBar(SB_VERT, FALSE)", FlatSB_ShowScrollBar(w, SB_VERT, FALSE));
    ONE("FlatSB_ShowScrollBar(SB_VERT, TRUE)", FlatSB_ShowScrollBar(w, SB_VERT, TRUE));
#undef ONE
}

int main(void)
{
    HWND w, gone;
    BOOL ret;
    InitCommonControls();
    w = CreateWindowExW(0, L"STATIC", L"flat", WS_OVERLAPPEDWINDOW | WS_VSCROLL, 0, 0, 200, 200, NULL, NULL, NULL, NULL);
    printf("window %s\n", w ? "made" : "not made");
    calls(w, "uninitialized");
    SetLastError(0);
    ret = InitializeFlatSB(w);
    standard(w, "InitializeFlatSB", ret);
    calls(w, "initialized");
    SetLastError(0);
    ret = InitializeFlatSB(w);
    standard(w, "InitializeFlatSB again", ret);
    SetLastError(0);
    ret = (BOOL)UninitializeFlatSB(w);
    printf("UninitializeFlatSB -> ret=0x%x err=%u\n", ret, GetLastError());
    calls(w, "uninitialized again");
    gone = CreateWindowExW(0, L"STATIC", L"gone", WS_OVERLAPPEDWINDOW, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
    DestroyWindow(gone);
    SetLastError(0);
    ret = InitializeFlatSB(gone);
    printf("InitializeFlatSB(destroyed) -> ret=%d err=%u\n", ret, GetLastError());
    SetLastError(0);
    ret = FlatSB_SetScrollProp(gone, WSB_PROP_VSTYLE, FSB_FLAT_MODE, TRUE);
    printf("FlatSB_SetScrollProp(destroyed) -> ret=%d err=%u\n", ret, GetLastError());
    SetLastError(0);
    ret = (BOOL)UninitializeFlatSB(gone);
    printf("UninitializeFlatSB(destroyed) -> ret=0x%x err=%u\n", ret, GetLastError());
    DestroyWindow(w);
    return 0;
}
