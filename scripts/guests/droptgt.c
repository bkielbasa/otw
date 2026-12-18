/* DROPTGT.EXE: an OLE drop target as programs that take files from a
 * browser or a mail program have one (#666, #680).
 *
 * Its window lists 200 numbered lines under a few lines of what it was
 * told. It registers an IDropTarget (RegisterDragDrop) that:
 *  - on DragEnter reads the files a drag names (FileGroupDescriptorW) and
 *    makes the shell's drag image helper (CLSID_DragDropHelper) for its
 *    IDropTargetHelper, as Qt's and Explorer's targets do;
 *  - on the first DragOver reads each file's bytes by its index
 *    (GetData(FileContents, lindex)), from the source, while the drag
 *    goes on;
 *  - while the pointer rests within 24 pixels of its bottom edge, scrolls
 *    a line each DragOver (as list views and editors scroll while a drag
 *    is held at their edge: DoDragDrop repeats DragOver every 50 ms);
 *  - on Drop reads each file again and writes it to C:\DROPPED\;
 *  - while a drag is over it, describes the drop on the data object
 *    ("Copy to DROPTGT", CFSTR_DROPDESCRIPTION), as Explorer does: a
 *    source that allows it shows that under the pointer (#710).
 * Its window class's cursor is its own, from its resources (a red cross
 * in a green ring, #709).
 * What it got shows in its window and title, and goes to the debugger
 * (OutputDebugString). */
#define COBJMACROS
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <stdio.h>

static HWND window;
static int top_line, scrolled, overs, enters, drops;
static char status[6][160];
static int file_count;
static WCHAR names[16][MAX_PATH];
static IDropTargetHelper *helper;
static UINT cf_descriptor, cf_contents, cf_description;

/* Describe the drop on the data object (DROPIMAGE_INVALID: no description). */
static void describe(IDataObject *data, DROPIMAGETYPE kind) {
    FORMATETC format = {(CLIPFORMAT)cf_description, NULL, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    STGMEDIUM medium = {TYMED_HGLOBAL};
    medium.hGlobal = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, sizeof(DROPDESCRIPTION));
    DROPDESCRIPTION *d = GlobalLock(medium.hGlobal);
    if (!d) return;
    d->type = kind;
    if (kind != DROPIMAGE_INVALID) {
        lstrcpyW(d->szMessage, L"Copy to %1");
        lstrcpyW(d->szInsert, L"DROPTGT");
    }
    GlobalUnlock(medium.hGlobal);
    if (FAILED(IDataObject_SetData(data, &format, &medium, TRUE))) GlobalFree(medium.hGlobal);
}

static void say(int line, const char *text) {
    lstrcpynA(status[line], text, sizeof status[line]);
    OutputDebugStringA("DROPTGT: ");
    OutputDebugStringA(text);
    OutputDebugStringA("\n");
    InvalidateRect(window, NULL, TRUE);
}

static void title(void) {
    char text[200];
    snprintf(text, sizeof text, "DROPTGT enter %d over %d drop %d scrolled %d files %d", enters, overs, drops, scrolled, file_count);
    SetWindowTextA(window, text);
}

/* The files the drag names, from its FileGroupDescriptorW. */
static void read_names(IDataObject *data) {
    FORMATETC format = {(CLIPFORMAT)cf_descriptor, NULL, DVASPECT_CONTENT, -1, TYMED_HGLOBAL};
    STGMEDIUM medium;
    file_count = 0;
    if (FAILED(IDataObject_GetData(data, &format, &medium))) return;
    FILEGROUPDESCRIPTORW *group = GlobalLock(medium.hGlobal);
    if (group) {
        file_count = group->cItems < 16 ? (int)group->cItems : 16;
        for (int i = 0; i < file_count; i++) lstrcpynW(names[i], group->fgd[i].cFileName, MAX_PATH);
        GlobalUnlock(medium.hGlobal);
    }
    ReleaseStgMedium(&medium);
}

/* File `index`'s bytes (FileContents, lindex = index): its size, -1 when
 * the source gave none; `save` writes them to C:\DROPPED. */
static long read_file(IDataObject *data, int index, BOOL save) {
    FORMATETC format = {(CLIPFORMAT)cf_contents, NULL, DVASPECT_CONTENT, index, TYMED_HGLOBAL};
    STGMEDIUM medium;
    HRESULT hr = IDataObject_GetData(data, &format, &medium);
    if (FAILED(hr)) return -1;
    long size = -1;
    if (medium.tymed == TYMED_HGLOBAL) {
        size = (long)GlobalSize(medium.hGlobal);
        void *bytes = GlobalLock(medium.hGlobal);
        if (save && bytes) {
            WCHAR path[MAX_PATH + 16];
            CreateDirectoryW(L"C:\\DROPPED", NULL);
            lstrcpyW(path, L"C:\\DROPPED\\");
            lstrcatW(path, names[index]);
            HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
            if (file != INVALID_HANDLE_VALUE) {
                DWORD written;
                WriteFile(file, bytes, (DWORD)size, &written, NULL);
                CloseHandle(file);
            }
        }
        GlobalUnlock(medium.hGlobal);
    }
    ReleaseStgMedium(&medium);
    return size;
}

/* "name: size, name: size" of every file, read now. */
static void read_all(IDataObject *data, const char *when, int line, BOOL save) {
    char text[160];
    int at = snprintf(text, sizeof text, "%s: %d files", when, file_count);
    for (int i = 0; i < file_count && at < (int)sizeof text - 40; i++) {
        char name[48];
        WideCharToMultiByte(CP_ACP, 0, names[i], -1, name, sizeof name, NULL, NULL);
        at += snprintf(text + at, sizeof text - at, "; %s %ld", name, read_file(data, i, save));
    }
    say(line, text);
}

typedef struct {
    IDropTarget target;
    LONG refs;
    IDataObject *data;
    BOOL read;
} Target;

static HRESULT STDMETHODCALLTYPE t_qi(IDropTarget *this, REFIID iid, void **out) {
    if (IsEqualIID(iid, &IID_IUnknown) || IsEqualIID(iid, &IID_IDropTarget)) {
        *out = this;
        IDropTarget_AddRef(this);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE t_addref(IDropTarget *this) { return ++((Target *)this)->refs; }
static ULONG STDMETHODCALLTYPE t_release(IDropTarget *this) { return --((Target *)this)->refs; }

static HRESULT STDMETHODCALLTYPE t_enter(IDropTarget *this, IDataObject *data, DWORD keys, POINTL at, DWORD *effect) {
    Target *t = (Target *)this;
    enters++;
    t->data = data;
    t->read = FALSE;
    IDataObject_AddRef(data);
    read_names(data);
    if (!helper) CoCreateInstance(&CLSID_DragDropHelper, NULL, CLSCTX_INPROC_SERVER, &IID_IDropTargetHelper, (void **)&helper);
    POINT p = {at.x, at.y};
    *effect = file_count ? *effect & DROPEFFECT_COPY : DROPEFFECT_NONE;
    if (helper) IDropTargetHelper_DragEnter(helper, window, data, &p, *effect);
    char text[160];
    snprintf(text, sizeof text, "enter: %d files, drag image helper %s", file_count, helper ? "made" : "NOT made");
    say(0, text);
    title();
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE t_over(IDropTarget *this, DWORD keys, POINTL at, DWORD *effect) {
    Target *t = (Target *)this;
    overs++;
    *effect = file_count ? *effect & DROPEFFECT_COPY : DROPEFFECT_NONE;
    if (!t->read && t->data && file_count) {
        t->read = TRUE;
        read_all(t->data, "over", 1, FALSE);
    }
    /* Held near the bottom edge: scroll a line each time. */
    POINT p = {at.x, at.y};
    ScreenToClient(window, &p);
    RECT client;
    GetClientRect(window, &client);
    if (p.y >= client.bottom - 24 && p.y < client.bottom) {
        top_line++;
        scrolled++;
        InvalidateRect(window, NULL, TRUE);
    }
    if (t->data) describe(t->data, *effect ? DROPIMAGE_COPY : DROPIMAGE_INVALID);
    POINT s = {at.x, at.y};
    if (helper) IDropTargetHelper_DragOver(helper, &s, *effect);
    title();
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE t_leave(IDropTarget *this) {
    Target *t = (Target *)this;
    if (helper) IDropTargetHelper_DragLeave(helper);
    if (t->data) describe(t->data, DROPIMAGE_INVALID);
    if (t->data) IDataObject_Release(t->data);
    t->data = NULL;
    say(2, "left");
    return S_OK;
}

static HRESULT STDMETHODCALLTYPE t_drop(IDropTarget *this, IDataObject *data, DWORD keys, POINTL at, DWORD *effect) {
    Target *t = (Target *)this;
    drops++;
    POINT p = {at.x, at.y};
    *effect = file_count ? *effect & DROPEFFECT_COPY : DROPEFFECT_NONE;
    if (helper) IDropTargetHelper_Drop(helper, data, &p, *effect);
    read_all(data, "drop", 2, TRUE);
    if (t->data) IDataObject_Release(t->data);
    t->data = NULL;
    title();
    return S_OK;
}

static IDropTargetVtbl target_vtbl = {t_qi, t_addref, t_release, t_enter, t_over, t_leave, t_drop};
static Target target = {{&target_vtbl}, 1, NULL, FALSE};

static LRESULT CALLBACK proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    switch (message) {
    case WM_PAINT: {
        PAINTSTRUCT paint;
        HDC dc = BeginPaint(hwnd, &paint);
        int y = 2;
        for (int i = 0; i < 3; i++, y += 16) TextOutA(dc, 4, y, status[i], lstrlenA(status[i]));
        RECT client;
        GetClientRect(hwnd, &client);
        for (int line = top_line; y < client.bottom; line++, y += 16) {
            char text[32];
            int n = snprintf(text, sizeof text, "line %d", line + 1);
            TextOutA(dc, 4, y, text, n);
        }
        EndPaint(hwnd, &paint);
        return 0;
    }
    case WM_DESTROY:
        RevokeDragDrop(hwnd);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcA(hwnd, message, wparam, lparam);
}

int WINAPI WinMain(HINSTANCE instance, HINSTANCE previous, LPSTR command, int show) {
    OleInitialize(NULL);
    cf_descriptor = RegisterClipboardFormatA("FileGroupDescriptorW");
    cf_contents = RegisterClipboardFormatA("FileContents");
    cf_description = RegisterClipboardFormatA("DropDescription");
    WNDCLASSA wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = instance;
    wc.hCursor = LoadCursorA(instance, MAKEINTRESOURCEA(1));
    wc.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    wc.lpszClassName = "DropTgt";
    RegisterClassA(&wc);
    int x = 0, y = 0;
    if (command && command[0]) sscanf(command, "%d %d", &x, &y);
    window = CreateWindowExA(0, "DropTgt", "DROPTGT", WS_OVERLAPPEDWINDOW | WS_VISIBLE, x ? x : 520, y ? y : 120, 420, 360, NULL, NULL, instance, NULL);
    HRESULT hr = RegisterDragDrop(window, &target.target);
    char text[64];
    snprintf(text, sizeof text, "RegisterDragDrop %08lx", (unsigned long)hr);
    say(0, text);
    title();
    MSG msg;
    while (GetMessageA(&msg, NULL, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    OleUninitialize();
    return 0;
}
