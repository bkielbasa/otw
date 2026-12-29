/* What a window in the middle of being made is to its parent (#2797).
 *
 * MFC's splitter takes the client edge off its parent in its own
 * WM_NCCREATE (SetWindowLong GWL_EXSTYLE, SetWindowPos SWP_FRAMECHANGED);
 * WinMerge's frame lays out its children in the WM_SIZE that follows.
 *
 * For a child made in its parent's WM_CREATE ("early") and one made when
 * the parent stands ("late"), and an MDI child as the parent ("mdi"):
 * at the child's HCBT_CREATEWND, WM_NCCREATE and WM_CREATE, whether the
 * parent's walks find it (GetTopWindow, GetWindow GW_CHILD, EnumChildWindows,
 * FindWindowEx, GetDlgItem) and what GetParent and IsChild say; then the
 * messages parent and child get while the edge goes, in the order they come.
 *
 *   cl /nologo /W3 /MT nccreate2797.c user32.lib gdi32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static const char *stage = "";
static HWND top, client, parent, made;
static int early, edge_at, resize_child;

static const char *who(HWND w) {
    if (!w) return "none";
    if (w == made) return "child";
    if (w == parent) return "parent";
    if (w == client) return "client";
    if (w == top) return "top";
    return "other";
}

static BOOL CALLBACK seen(HWND w, LPARAM found) {
    if (w == made) *(int *)found = 1;
    return TRUE;
}

static void look(const char *when) {
    int found = 0;
    RECT r = {0};
    EnumChildWindows(parent, seen, (LPARAM)&found);
    GetWindowRect(made, &r);
    printf("%s %s top=%s gwchild=%s enum=%d find=%s dlgitem=%s getparent=%s ischild=%d iswindow=%d size=%ldx%ld\n", stage, when,
           who(GetTopWindow(parent)), who(GetWindow(parent, GW_CHILD)), found, who(FindWindowExA(parent, NULL, "probe child", NULL)),
           who(GetDlgItem(parent, 77)), who(GetParent(made)), IsChild(parent, made), IsWindow(made), r.right - r.left, r.bottom - r.top);
}

static void edge_off(const char *when) {
    RECT a, b;
    GetClientRect(parent, &a);
    printf("%s %s edge off\n", stage, when);
    SetWindowLongA(parent, GWL_EXSTYLE, GetWindowLongA(parent, GWL_EXSTYLE) & ~WS_EX_CLIENTEDGE);
    SetWindowPos(parent, NULL, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    GetClientRect(parent, &b);
    printf("%s %s edge gone, client grew %ld,%ld\n", stage, when, b.right - a.right, b.bottom - a.bottom);
}

static void message(const char *name, UINT m, WPARAM w, LPARAM l) {
    switch (m) {
    case WM_NCCREATE: printf("%s  %s WM_NCCREATE\n", stage, name); break;
    case WM_CREATE: printf("%s  %s WM_CREATE\n", stage, name); break;
    case WM_NCCALCSIZE: printf("%s  %s WM_NCCALCSIZE %d\n", stage, name, (int)w); break;
    case WM_SIZE: printf("%s  %s WM_SIZE %d %s\n", stage, name, (int)w, l ? "sized" : "empty"); break;
    case WM_MOVE: printf("%s  %s WM_MOVE\n", stage, name); break;
    case WM_WINDOWPOSCHANGING: printf("%s  %s WM_WINDOWPOSCHANGING %x\n", stage, name, ((WINDOWPOS *)l)->flags); break;
    case WM_WINDOWPOSCHANGED: printf("%s  %s WM_WINDOWPOSCHANGED %x\n", stage, name, ((WINDOWPOS *)l)->flags); break;
    case WM_STYLECHANGED: printf("%s  %s WM_STYLECHANGED\n", stage, name); break;
    case WM_PARENTNOTIFY: printf("%s  %s WM_PARENTNOTIFY %x\n", stage, name, (int)LOWORD(w)); break;
    }
}

static LRESULT CALLBACK child_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NCCREATE) made = h;
    message("child", m, w, l);
    if (m == WM_NCCREATE) {
        LRESULT r;
        look("nccreate");
        if (edge_at == 1) edge_off("nccreate");
        r = DefWindowProcA(h, m, w, l);
        look("nccreate-after-def");
        return r;
    }
    if (m == WM_CREATE) {
        look("create");
        if (edge_at == 2) edge_off("create");
    }
    return DefWindowProcA(h, m, w, l);
}

static void make_child(void) {
    HWND h = CreateWindowExA(0, "probe child", NULL, WS_CHILD | WS_VISIBLE | 1, 0, 0, 0, 0, parent, (HMENU)77, GetModuleHandleA(NULL), NULL);
    printf("%s made=%d\n", stage, h != NULL);
    look("made");
}

static LRESULT parent_message(HWND h, UINT m, WPARAM w, LPARAM l, int mdi) {
    if (m == WM_NCCREATE) parent = h;
    message("parent", m, w, l);
    if (m == WM_CREATE && early) make_child();
    if (m == WM_SIZE && resize_child) {
        HWND first = GetTopWindow(h);
        printf("%s  parent lays out %s\n", stage, who(first));
        if (first) SetWindowPos(first, NULL, 0, 0, LOWORD(l), HIWORD(l), SWP_NOZORDER | SWP_NOACTIVATE);
    }
    return mdi ? DefMDIChildProcA(h, m, w, l) : DefWindowProcA(h, m, w, l);
}

static LRESULT CALLBACK parent_proc(HWND h, UINT m, WPARAM w, LPARAM l) { return parent_message(h, m, w, l, 0); }
static LRESULT CALLBACK mdi_proc(HWND h, UINT m, WPARAM w, LPARAM l) { return parent_message(h, m, w, l, 1); }

static LRESULT CALLBACK hook(int code, WPARAM w, LPARAM l) {
    if (code == HCBT_CREATEWND) {
        char name[64] = "";
        GetClassNameA((HWND)w, name, sizeof name);
        if (!strcmp(name, "probe child")) {
            made = (HWND)w;
            look("hook");
        }
    }
    return CallNextHookEx(NULL, code, w, l);
}

static void run(const char *name, int in_create, int edge, int mdi) {
    CLIENTCREATESTRUCT ccs = {NULL, 100};
    HINSTANCE me = GetModuleHandleA(NULL);
    stage = name;
    early = in_create;
    edge_at = edge;
    made = parent = client = NULL;
    printf("== %s\n", name);
    top = CreateWindowExA(0, mdi ? "probe frame" : "static", "top", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 20, 20, 500, 400, NULL, NULL, me, NULL);
    if (mdi) {
        client = CreateWindowExA(0, "MDICLIENT", NULL, WS_CHILD | WS_VISIBLE, 0, 0, 480, 360, top, (HMENU)1, me, &ccs);
        CreateWindowExA(WS_EX_MDICHILD | WS_EX_CLIENTEDGE, "probe mdi", "p", 0, 10, 10, 300, 200, client, NULL, me, NULL);
    } else {
        CreateWindowExA(WS_EX_CLIENTEDGE, "probe parent", "p", WS_CHILD | WS_VISIBLE, 10, 10, 300, 200, top, NULL, me, NULL);
    }
    if (!in_create) make_child();
    DestroyWindow(top);
}

int main(void) {
    WNDCLASSA wc = {0};
    HHOOK h;
    setvbuf(stdout, NULL, _IONBF, 0);
    wc.hInstance = GetModuleHandleA(NULL);
    wc.lpfnWndProc = child_proc;
    wc.lpszClassName = "probe child";
    RegisterClassA(&wc);
    wc.lpfnWndProc = parent_proc;
    wc.lpszClassName = "probe parent";
    RegisterClassA(&wc);
    wc.lpfnWndProc = mdi_proc;
    wc.lpszClassName = "probe mdi";
    RegisterClassA(&wc);
    wc.lpfnWndProc = DefWindowProcA;
    wc.lpszClassName = "probe frame";
    RegisterClassA(&wc);
    h = SetWindowsHookExA(WH_CBT, hook, NULL, GetCurrentThreadId());
    resize_child = 1;
    run("early-nccreate", 1, 1, 0);
    run("early-create", 1, 2, 0);
    run("late-nccreate", 0, 1, 0);
    run("late-create", 0, 2, 0);
    run("mdi-early-nccreate", 1, 1, 1);
    run("mdi-late-nccreate", 0, 1, 1);
    UnhookWindowsHookEx(h);
    return 0;
}
