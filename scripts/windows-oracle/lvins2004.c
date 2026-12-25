/* Which state bits LVM_INSERTITEM keeps from an item with LVIF_STATE
 * (#2004: 7-Zip File Manager inserts its selected files with mask
 * LVIF_TEXT | LVIF_PARAM | LVIF_IMAGE | LVIF_STATE and state LVIS_SELECTED
 * from an LVITEMW it never cleared: stateMask is whatever was on its
 * stack). For each stateMask below an item is inserted with state
 * LVIS_SELECTED | LVIS_CUT (and round 2 LVIS_FOCUSED too) and the list
 * answers LVM_GETITEMSTATE(item, 0xFFFF), the selected count and the
 * focused item; LVN_ITEMCHANGING / LVN_ITEMCHANGED sent are printed.
 * Then the same through LVM_SETITEM, for comparison.
 *
 *   cl /nologo /W3 lvins2004.c user32.lib gdi32.lib comctl32.lib
 *   lvins2004.exe > lvins2004.txt
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>
#pragma comment(linker, "/manifestdependency:\"type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

static HWND list;

static LRESULT CALLBACK parent_proc(HWND hwnd, UINT msg, WPARAM wparam, LPARAM lparam) {
    if (msg == WM_NOTIFY && ((NMHDR *)lparam)->hwndFrom == list) {
        NMHDR *h = (NMHDR *)lparam;
        if (h->code == LVN_ITEMCHANGING || h->code == LVN_ITEMCHANGED || h->code == LVN_INSERTITEM) {
            NMLISTVIEW *n = (NMLISTVIEW *)lparam;
            printf("    %s item %d new %04x old %04x changed %x\n", h->code == LVN_ITEMCHANGING ? "ITEMCHANGING" : h->code == LVN_ITEMCHANGED ? "ITEMCHANGED" : "INSERTITEM", n->iItem, n->uNewState, n->uOldState, n->uChanged);
        }
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wparam, lparam);
}

static void show(const char *what) {
    int count = (int)SendMessageW(list, LVM_GETITEMCOUNT, 0, 0);
    printf("  %s: selected %d focused %d states", what, (int)SendMessageW(list, LVM_GETSELECTEDCOUNT, 0, 0), (int)SendMessageW(list, LVM_GETNEXTITEM, (WPARAM)-1, LVNI_FOCUSED));
    for (int i = 0; i < count; i++)
        printf(" %04x", (unsigned)SendMessageW(list, LVM_GETITEMSTATE, i, 0xFFFF));
    printf("\n");
}

int main(int argc, char **argv) {
    static const UINT masks[] = {0, 0xFFFFFFFF, LVIS_SELECTED, LVIS_CUT, LVIS_FOCUSED, 0xcccccccc, 0x12345678, LVIS_STATEIMAGEMASK};
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = parent_proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"lvins2004";
    RegisterClassW(&wc);
    HWND parent = CreateWindowW(L"lvins2004", L"lvins2004", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 500, 400, NULL, NULL, wc.hInstance, NULL);
    for (int round = 0; round < 2; round++) {
        UINT state = LVIS_SELECTED | LVIS_CUT | (round ? LVIS_FOCUSED : 0);
        printf("round %d: state %04x\n", round, state);
        for (int m = 0; m < (int)(sizeof masks / sizeof masks[0]); m++) {
            list = CreateWindowExW(WS_EX_CLIENTEDGE, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_REPORT | LVS_SHOWSELALWAYS, 0, 0, 480, 360, parent, (HMENU)1, wc.hInstance, NULL);
            LVCOLUMNW col = {LVCF_WIDTH | LVCF_TEXT, 0, 200, L"Name"};
            SendMessageW(list, LVM_INSERTCOLUMNW, 0, (LPARAM)&col);
            printf(" stateMask %08x insert:\n", masks[m]);
            for (int i = 0; i < 3; i++) {
                LVITEMW item;
                memset(&item, 0, sizeof item);
                item.mask = LVIF_TEXT | LVIF_PARAM | LVIF_STATE;
                item.iItem = i;
                item.pszText = L"item";
                item.lParam = i;
                item.state = i == 1 ? 0 : state;
                item.stateMask = masks[m];
                int at = (int)SendMessageW(list, LVM_INSERTITEMW, 0, (LPARAM)&item);
                printf("    -> %d\n", at);
            }
            show("after insert");
            printf(" stateMask %08x LVM_SETITEM on item 1:\n", masks[m]);
            LVITEMW item;
            memset(&item, 0, sizeof item);
            item.mask = LVIF_STATE;
            item.iItem = 1;
            item.state = state;
            item.stateMask = masks[m];
            printf("    -> %d\n", (int)SendMessageW(list, LVM_SETITEMW, 0, (LPARAM)&item));
            show("after set");
            DestroyWindow(list);
        }
    }
    DestroyWindow(parent);
    return 0;
}
