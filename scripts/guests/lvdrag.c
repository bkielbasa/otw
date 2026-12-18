/* LVDRAG.EXE: a program that drags files from its list view, with the
 * shell's drag image helper making the image from the list (#722, #723).
 *
 * Its window has a report view list of four files it makes in C:\LVDRAG\
 * (each with a small icon). Pressing on an item and moving the pointer
 * more than a few pixels drags the selected items' files (CF_HDROP, from
 * an IDataObject of its own) with DoDragDrop, after
 * IDragSourceHelper::InitializeFromWindow(list): the list answers
 * DI_GETDRAGIMAGE with the image of its selected items, as comctl32 v6
 * does. Its own detection of the drag (as programs that do not use
 * LVN_BEGINDRAG do, #741): the list is subclassed for the button and the
 * moves. Ctrl+click adds an item to the selection or takes it out, and a
 * press on one of several selected items keeps them for the drag, done
 * here as Windows' list view does it (#743; OTW's list keeps one
 * selected item until #744).
 *
 * With the word "begindrag" it leaves all that to the list, as programs
 * that use LVN_BEGINDRAG do (#741, #743): no subclass; the list selects
 * several items with Ctrl and Shift and keeps them on a press, and the
 * parent starts the drag on LVN_BEGINDRAG (ptAction) and tells of
 * LVN_BEGINRDRAG, NM_CLICK and NM_RCLICK with the items selected then;
 * Esc in the list ends it.
 *
 * There too a drag on no item is the list's marquee (#764): it tells of
 * LVN_MARQUEEBEGIN, and F5 in the list tells the items selected and the
 * focused one (after a marquee, or keys: PgUp, PgDn, the arrows).
 *
 * With the word "virtual" its list is a virtual one (LVS_OWNERDATA) of
 * 100 million rows (#765), their texts given on LVN_GETDISPINFO: it tells
 * of LVN_ODSTATECHANGED (a range of rows) and of LVN_ITEMCHANGED of row
 * -1 (all of them), Ctrl+A selects every row (LVM_SETITEMSTATE(-1), as
 * 7-Zip's file manager does), and F5 tells how many are selected, the
 * first ones and the focused one.
 *
 * Command line: "X Y" places the window; then the words "exit", which
 * makes it end (ExitProcess, from another thread) three seconds into a
 * drag, to see that nothing of the drag stays on the screen,
 * "begindrag" and "virtual".
 * What happened shows in the title and goes to the debugger.
 *
 * What it writes of its clicks, marquees, keys and virtual list on
 * Windows is held by unit tests of OTW's list view
 * (crates/otw-win32-comctl/src/win32/comctl32.rs, the lvdrags_ tests). */
#define COBJMACROS
#include <windows.h>
#include <commctrl.h>
#include <ole2.h>
#include <shlobj.h>
#include <stdio.h>

static HWND window, list;
static WNDPROC list_proc;
static POINT pressed;
static BOOL armed, exit_in_drag, begin_drag, virtual_list;
#define VIRTUAL_ROWS 100000000
static int drags;
static const WCHAR *files[] = {L"alpha.txt", L"beta.txt", L"gamma.txt", L"delta.txt"};
#define FILES 4

static void say(const char *text) {
    OutputDebugStringA("LVDRAG: ");
    OutputDebugStringA(text);
    OutputDebugStringA("\n");
    SetWindowTextA(window, text);
}

/* A DROPFILES block naming the selected items' files. */
static HGLOBAL hdrop(void) {
    WCHAR paths[FILES * 32 + 1];
    int at = 0;
    for (int i = -1; (i = ListView_GetNextItem(list, i, LVNI_SELECTED)) >= 0 && i < FILES;) {
        at += wsprintfW(paths + at, L"C:\\LVDRAG\\%s", files[i]) + 1;
    }
    paths[at++] = 0;
    HGLOBAL block = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, sizeof(DROPFILES) + at * sizeof(WCHAR));
    DROPFILES *d = GlobalLock(block);
    d->pFiles = sizeof(DROPFILES);
    d->fWide = TRUE;
    memcpy(d + 1, paths, at * sizeof(WCHAR));
    GlobalUnlock(block);
    return block;
}

/* IEnumFORMATETC of the one format. */
typedef struct {
    IEnumFORMATETC e;
    LONG refs;
    int at;
} Enum;
static HRESULT STDMETHODCALLTYPE e_qi(IEnumFORMATETC *this, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IEnumFORMATETC)) {
        *out = this;
        IEnumFORMATETC_AddRef(this);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE e_addref(IEnumFORMATETC *this) { return ++((Enum *)this)->refs; }
static ULONG STDMETHODCALLTYPE e_release(IEnumFORMATETC *this) {
    LONG refs = --((Enum *)this)->refs;
    if (!refs) HeapFree(GetProcessHeap(), 0, this);
    return refs;
}
static HRESULT STDMETHODCALLTYPE e_next(IEnumFORMATETC *this, ULONG count, FORMATETC *out, ULONG *fetched) {
    Enum *e = (Enum *)this;
    ULONG n = 0;
    if (count && e->at == 0) {
        FORMATETC f = {CF_HDROP, NULL, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
        out[0] = f;
        e->at = 1;
        n = 1;
    }
    if (fetched) *fetched = n;
    return n == count ? S_OK : S_FALSE;
}
static HRESULT STDMETHODCALLTYPE e_skip(IEnumFORMATETC *this, ULONG count) {
    ((Enum *)this)->at += count;
    return ((Enum *)this)->at <= 1 ? S_OK : S_FALSE;
}
static HRESULT STDMETHODCALLTYPE e_reset(IEnumFORMATETC *this) {
    ((Enum *)this)->at = 0;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE e_clone(IEnumFORMATETC *this, IEnumFORMATETC **out);
static IEnumFORMATETCVtbl enum_vtbl = {e_qi, e_addref, e_release, e_next, e_skip, e_reset, e_clone};
static IEnumFORMATETC *new_enum(int at) {
    Enum *e = HeapAlloc(GetProcessHeap(), 0, sizeof *e);
    e->e.lpVtbl = &enum_vtbl;
    e->refs = 1;
    e->at = at;
    return &e->e;
}
static HRESULT STDMETHODCALLTYPE e_clone(IEnumFORMATETC *this, IEnumFORMATETC **out) {
    *out = new_enum(((Enum *)this)->at);
    return S_OK;
}

/* IDataObject: CF_HDROP of the selected files. */
static HRESULT STDMETHODCALLTYPE d_qi(IDataObject *this, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IDataObject)) {
        *out = this;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE d_addref(IDataObject *this) { return 2; }
static ULONG STDMETHODCALLTYPE d_release(IDataObject *this) { return 1; }
static HRESULT STDMETHODCALLTYPE d_get(IDataObject *this, FORMATETC *format, STGMEDIUM *medium) {
    if (format->cfFormat != CF_HDROP || !(format->tymed & TYMED_HGLOBAL)) return DV_E_FORMATETC;
    medium->tymed = TYMED_HGLOBAL;
    medium->hGlobal = hdrop();
    medium->pUnkForRelease = NULL;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE d_gethere(IDataObject *this, FORMATETC *format, STGMEDIUM *medium) { return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE d_query(IDataObject *this, FORMATETC *format) {
    return format->cfFormat == CF_HDROP && (format->tymed & TYMED_HGLOBAL) ? S_OK : DV_E_FORMATETC;
}
static HRESULT STDMETHODCALLTYPE d_canonical(IDataObject *this, FORMATETC *in, FORMATETC *out) { return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE d_set(IDataObject *this, FORMATETC *format, STGMEDIUM *medium, BOOL release) { return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE d_enum(IDataObject *this, DWORD direction, IEnumFORMATETC **out) {
    if (direction != DATADIR_GET) return E_NOTIMPL;
    *out = new_enum(0);
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE d_advise(IDataObject *this, FORMATETC *f, DWORD a, IAdviseSink *s, DWORD *c) { return OLE_E_ADVISENOTSUPPORTED; }
static HRESULT STDMETHODCALLTYPE d_unadvise(IDataObject *this, DWORD c) { return OLE_E_ADVISENOTSUPPORTED; }
static HRESULT STDMETHODCALLTYPE d_enumadvise(IDataObject *this, IEnumSTATDATA **out) { return OLE_E_ADVISENOTSUPPORTED; }
static IDataObjectVtbl data_vtbl = {d_qi, d_addref, d_release, d_get, d_gethere, d_query, d_canonical, d_set, d_enum, d_advise, d_unadvise, d_enumadvise};
static IDataObject data = {&data_vtbl};

/* IDropSource: Esc cancels, letting go of the button drops. */
static HRESULT STDMETHODCALLTYPE s_qi(IDropSource *this, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IDropSource)) {
        *out = this;
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE s_addref(IDropSource *this) { return 2; }
static ULONG STDMETHODCALLTYPE s_release(IDropSource *this) { return 1; }
static HRESULT STDMETHODCALLTYPE s_continue(IDropSource *this, BOOL escape, DWORD keys) {
    if (escape) return DRAGDROP_S_CANCEL;
    if (!(keys & MK_LBUTTON)) return DRAGDROP_S_DROP;
    return S_OK;
}
static HRESULT STDMETHODCALLTYPE s_feedback(IDropSource *this, DWORD effect) { return DRAGDROP_S_USEDEFAULTCURSORS; }
static IDropSourceVtbl source_vtbl = {s_qi, s_addref, s_release, s_continue, s_feedback};
static IDropSource source = {&source_vtbl};

static DWORD WINAPI end_soon(void *unused) {
    Sleep(3000);
    OutputDebugStringA("LVDRAG: ending in the drag\n");
    ExitProcess(3);
    return 0;
}

static void drag(POINT at) {
    char text[160];
    IDragSourceHelper *helper = NULL;
    HRESULT made = CoCreateInstance(&CLSID_DragDropHelper, NULL, CLSCTX_INPROC_SERVER, &IID_IDragSourceHelper, (void **)&helper);
    HRESULT init = E_FAIL;
    if (SUCCEEDED(made)) init = IDragSourceHelper_InitializeFromWindow(helper, list, &at, &data);
    snprintf(text, sizeof text, "LVDRAG dragging %d selected: helper %08lx InitializeFromWindow %08lx", ListView_GetSelectedCount(list), (unsigned long)made, (unsigned long)init);
    say(text);
    if (exit_in_drag) CreateThread(NULL, 0, end_soon, NULL, 0, NULL);
    DWORD effect = 0;
    HRESULT hr = DoDragDrop(&data, &source, DROPEFFECT_COPY, &effect);
    drags++;
    snprintf(text, sizeof text, "LVDRAG drag %d: InitializeFromWindow %08lx DoDragDrop %08lx effect %lu", drags, (unsigned long)init, (unsigned long)hr, effect);
    say(text);
    if (helper) IDragSourceHelper_Release(helper);
}

/* The list, subclassed: a press on an item and a move past the drag
 * distance start a drag. */
static LRESULT CALLBACK list_sub(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_LBUTTONDOWN: {
        LVHITTESTINFO hit = {{(short)LOWORD(lparam), (short)HIWORD(lparam)}};
        int item = ListView_HitTest(hwnd, &hit);
        armed = item >= 0;
        pressed = hit.pt;
        /* Ctrl adds the item to the selection or takes it out; a press on
         * one of several selected items keeps them all for a drag (as
         * Windows' list view does), done here for lists that do not. */
        if (item >= 0 && (wparam & MK_CONTROL)) {
            UINT state = ListView_GetItemState(hwnd, item, LVIS_SELECTED) ^ LVIS_SELECTED;
            ListView_SetItemState(hwnd, item, state, LVIS_SELECTED);
            SetFocus(hwnd);
            return 0;
        }
        if (item >= 0 && ListView_GetSelectedCount(hwnd) > 1 && ListView_GetItemState(hwnd, item, LVIS_SELECTED)) {
            SetFocus(hwnd);
            return 0;
        }
        break;
    }
    case WM_MOUSEMOVE:
        if (armed && (wparam & MK_LBUTTON)) {
            int dx = (short)LOWORD(lparam) - pressed.x, dy = (short)HIWORD(lparam) - pressed.y;
            if (dx * dx + dy * dy > 16) {
                armed = FALSE;
                POINT at = pressed;
                drag(at);
                return 0;
            }
        }
        break;
    case WM_LBUTTONUP:
        armed = FALSE;
        break;
    }
    return CallWindowProcW(list_proc, hwnd, message, wparam, lparam);
}

/* "selected 0,2": the items selected, in order. */
static void selected(char *text, int size) {
    int at = snprintf(text, size, "selected ");
    for (int i = -1; (i = ListView_GetNextItem(list, i, LVNI_SELECTED)) >= 0 && at < size - 4;) {
        at += snprintf(text + at, size - at, at > 9 ? ",%d" : "%d", i);
    }
}

/* F5: what is selected and focused. */
static void tell_selection(void) {
    char text[160], items[64];
    selected(items, sizeof items);
    snprintf(text, sizeof text, "LVDRAG count %d %s focused %d", ListView_GetSelectedCount(list), items, ListView_GetNextItem(list, -1, LVNI_FOCUSED));
    say(text);
}

static LRESULT notified(NMHDR *hdr) {
    char text[160], items[64];
    if (hdr->hwndFrom != list) return 0;
    switch (hdr->code) {
    case LVN_MARQUEEBEGIN:
        say("LVDRAG marquee");
        return 0;
    case LVN_ODSTATECHANGED: {
        NMLVODSTATECHANGE *od = (NMLVODSTATECHANGE *)hdr;
        snprintf(text, sizeof text, "LVDRAG od %d..%d new %x old %x", od->iFrom, od->iTo, od->uNewState, od->uOldState);
        say(text);
        return 0;
    }
    case LVN_ITEMCHANGED: {
        NMLISTVIEW *nm = (NMLISTVIEW *)hdr;
        if (nm->iItem == -1) {
            snprintf(text, sizeof text, "LVDRAG all new %x old %x", nm->uNewState, nm->uOldState);
            say(text);
        }
        return 0;
    }
    case LVN_GETDISPINFOW: {
        NMLVDISPINFOW *info = (NMLVDISPINFOW *)hdr;
        if ((info->item.mask & LVIF_TEXT) && info->item.cchTextMax >= 16) wsprintfW(info->item.pszText, L"row %d", info->item.iItem);
        if (info->item.mask & LVIF_IMAGE) info->item.iImage = 0;
        return 0;
    }
    case LVN_BEGINDRAG:
    case LVN_BEGINRDRAG: {
        NMLISTVIEW *nm = (NMLISTVIEW *)hdr;
        selected(items, sizeof items);
        snprintf(text, sizeof text, "LVDRAG %s item %d at %ld,%ld %s", hdr->code == LVN_BEGINDRAG ? "begindrag" : "beginrdrag", nm->iItem, nm->ptAction.x, nm->ptAction.y, items);
        say(text);
        if (hdr->code == LVN_BEGINDRAG) drag(nm->ptAction);
        return 0;
    }
    case NM_CLICK:
    case NM_RCLICK: {
        NMITEMACTIVATE *nm = (NMITEMACTIVATE *)hdr;
        selected(items, sizeof items);
        snprintf(text, sizeof text, "LVDRAG %s item %d %s", hdr->code == NM_CLICK ? "click" : "rclick", nm->iItem, items);
        say(text);
        return hdr->code == NM_RCLICK; /* no context menu */
    }
    case LVN_KEYDOWN: {
        WORD key = ((NMLVKEYDOWN *)hdr)->wVKey;
        if (key == VK_ESCAPE) DestroyWindow(window);
        if (key == VK_F5) tell_selection();
        if (key == 'A' && GetKeyState(VK_CONTROL) < 0) ListView_SetItemState(list, -1, LVIS_SELECTED, LVIS_SELECTED);
        return 0;
    }
    }
    return 0;
}

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_NOTIFY:
        if (begin_drag) return notified((NMHDR *)lparam);
        break;
    case WM_SIZE:
        if (list) MoveWindow(list, 0, 0, LOWORD(lparam), HIWORD(lparam), TRUE);
        return 0;
    case WM_DESTROY:
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

int WINAPI WinMain(HINSTANCE instance, HINSTANCE previous, LPSTR command, int show) {
    OleInitialize(NULL);
    INITCOMMONCONTROLSEX icc = {sizeof icc, ICC_LISTVIEW_CLASSES};
    InitCommonControlsEx(&icc);
    CreateDirectoryW(L"C:\\LVDRAG", NULL);
    for (int i = 0; i < FILES; i++) {
        WCHAR path[64];
        wsprintfW(path, L"C:\\LVDRAG\\%s", files[i]);
        HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
        if (file != INVALID_HANDLE_VALUE) {
            char text[64];
            DWORD written;
            int n = snprintf(text, sizeof text, "file %d of LVDRAG\r\n", i + 1);
            WriteFile(file, text, n, &written, NULL);
            CloseHandle(file);
        }
    }
    int x = 0, y = 0;
    char word[16] = "", word2[16] = "";
    if (command && command[0]) sscanf(command, "%d %d %15s %15s", &x, &y, word, word2);
    exit_in_drag = lstrcmpiA(word, "exit") == 0 || lstrcmpiA(word2, "exit") == 0;
    begin_drag = lstrcmpiA(word, "begindrag") == 0 || lstrcmpiA(word2, "begindrag") == 0;
    virtual_list = lstrcmpiA(word, "virtual") == 0 || lstrcmpiA(word2, "virtual") == 0;
    if (virtual_list) begin_drag = TRUE;
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = instance;
    wc.hCursor = LoadCursorW(NULL, (LPCWSTR)IDC_ARROW);
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = L"LvDrag";
    RegisterClassW(&wc);
    window = CreateWindowExW(0, L"LvDrag", L"LVDRAG", WS_OVERLAPPEDWINDOW | WS_VISIBLE, x ? x : 80, y ? y : 120, 360, 260, NULL, NULL, instance, NULL);
    RECT client;
    GetClientRect(window, &client);
    list = CreateWindowExW(0, WC_LISTVIEWW, L"", WS_CHILD | WS_VISIBLE | LVS_REPORT | LVS_SHOWSELALWAYS | (virtual_list ? LVS_OWNERDATA : 0), 0, 0, client.right, client.bottom, window, (HMENU)1, instance, NULL);
    HIMAGELIST images = ImageList_Create(16, 16, ILC_COLOR32 | ILC_MASK, 1, 1);
    HICON icon = (HICON)LoadImageW(NULL, (LPCWSTR)IDI_APPLICATION, IMAGE_ICON, 16, 16, LR_SHARED);
    ImageList_ReplaceIcon(images, -1, icon);
    ListView_SetImageList(list, images, LVSIL_SMALL);
    LVCOLUMNW column = {LVCF_TEXT | LVCF_WIDTH, 0, 200, (LPWSTR)L"Name"};
    SendMessageW(list, LVM_INSERTCOLUMNW, 0, (LPARAM)&column);
    if (virtual_list) ListView_SetItemCountEx(list, VIRTUAL_ROWS, LVSICF_NOINVALIDATEALL);
    for (int i = 0; i < FILES && !virtual_list; i++) {
        LVITEMW item = {LVIF_TEXT | LVIF_IMAGE, i};
        item.pszText = (LPWSTR)files[i];
        item.iImage = 0;
        SendMessageW(list, LVM_INSERTITEMW, 0, (LPARAM)&item);
    }
    if (!begin_drag) list_proc = (WNDPROC)SetWindowLongPtrW(list, GWLP_WNDPROC, (LONG_PTR)list_sub);
    SetFocus(list);
    say(virtual_list ? "LVDRAG ready (virtual)" : begin_drag ? "LVDRAG ready (LVN_BEGINDRAG)" : "LVDRAG ready");
    MSG msg;
    while (GetMessageW(&msg, NULL, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    OleUninitialize();
    return 0;
}
