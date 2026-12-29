/* class2716.c: which window class a module gets where two modules have one
   of the same name (#2716): PeaZip and its drag and drop DLL are both
   Lazarus programs and both register "Window".

   Built twice: the program, and with /DHELPER class2716dll.dll beside it,
   whose functions make the same calls from the DLL's code. Instances are
   named E (the program), D (the DLL), N (NULL), B (no module's: 0x12340000)
   and U (user32.dll); class procedures a, b and c, "-" for another's. The
   lines, each after its call:

     reg NAME INST PROC [global]   -> ok|err=E [same atom]
     make NAME INST                -> PROC module=INST window=INST | err=E
     info NAME INST                -> PROC module=INST | err=E
     unreg NAME INST               -> ok|err=E */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef ATOM(WINAPI *REG)(const WNDCLASSEXA *);
typedef HWND(WINAPI *MAKE)(DWORD, LPCSTR, LPCSTR, DWORD, int, int, int, int, HWND, HMENU, HINSTANCE, LPVOID);

#ifdef HELPER
__declspec(dllexport) ATOM WINAPI dll_reg(const WNDCLASSEXA *c) {
    ATOM a = RegisterClassExA(c);
    return a;
}
__declspec(dllexport) HWND WINAPI dll_make(DWORD ex, LPCSTR c, LPCSTR t, DWORD s, int x, int y, int w, int h, HWND p, HMENU m, HINSTANCE i, LPVOID l) {
    HWND made = CreateWindowExA(ex, c, t, s, x, y, w, h, p, m, i, l);
    return made;
}
BOOL WINAPI DllMain(HINSTANCE h, DWORD r, LPVOID l) {
    (void)h, (void)r, (void)l;
    return TRUE;
}
#else

static HINSTANCE dll;
static char called;
static REG reg_from = RegisterClassExA;
static MAKE make_from = CreateWindowExA;

static LRESULT CALLBACK proc_a(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NCCREATE) called = 'a';
    return DefWindowProcA(h, m, w, l);
}
static LRESULT CALLBACK proc_b(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NCCREATE) called = 'b';
    return DefWindowProcA(h, m, w, l + 0);
}
static LRESULT CALLBACK proc_c(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_NCCREATE) called = 'c';
    return DefWindowProcA(h, m, w + 0, l);
}

static WNDPROC proc_of(char tag) { return tag == 'a' ? proc_a : tag == 'b' ? proc_b : proc_c; }
static char tag_of(WNDPROC p) { return p == proc_a ? 'a' : p == proc_b ? 'b' : p == proc_c ? 'c' : '-'; }

static HINSTANCE instance(char who) {
    switch (who) {
    case 'E': return GetModuleHandleA(NULL);
    case 'D': return dll;
    case 'U': return GetModuleHandleA("user32.dll");
    case 'B': return (HINSTANCE)(ULONG_PTR)0x12340000;
    }
    return NULL;
}
static char who_is(HINSTANCE i) {
    const char *p;
    for (p = "EDUB"; *p; p++)
        if (i == instance(*p)) return *p;
    return i ? '?' : 'N';
}

static ATOM reg(const char *name, char who, char tag, UINT style) {
    WNDCLASSEXA c;
    ATOM atom;
    ZeroMemory(&c, sizeof c);
    c.cbSize = sizeof c;
    c.style = style;
    c.lpfnWndProc = proc_of(tag);
    c.hInstance = instance(who);
    c.lpszClassName = name;
    SetLastError(0);
    atom = reg_from(&c);
    printf("reg %s %c %c%s -> ", name, who, tag, style & CS_GLOBALCLASS ? " global" : "");
    if (atom) printf("ok\n");
    else printf("err=%lu\n", GetLastError());
    return atom;
}

static HWND make(const char *name, char who) {
    HWND h;
    called = '-';
    SetLastError(0);
    h = make_from(0, name, "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, instance(who), NULL);
    if ((ULONG_PTR)name < 0x10000) printf("make atom %c -> ", who);
    else printf("make %s %c -> ", name, who);
    if (!h) printf("err=%lu\n", GetLastError());
    else printf("%c module=%c window=%c\n", called, who_is((HINSTANCE)GetClassLongPtrA(h, GCLP_HMODULE)), who_is((HINSTANCE)GetWindowLongPtrA(h, GWLP_HINSTANCE)));
    return h;
}

static void info(const char *name, char who) {
    WNDCLASSEXA c;
    BOOL ok;
    ZeroMemory(&c, sizeof c);
    c.cbSize = sizeof c;
    SetLastError(0);
    ok = GetClassInfoExA(instance(who), name, &c);
    printf("info %s %c -> ", name, who);
    if (ok) printf("%c module=%c\n", tag_of(c.lpfnWndProc), who_is(c.hInstance));
    else printf("err=%lu\n", GetLastError());
}

static void unreg(const char *name, char who) {
    BOOL ok;
    SetLastError(0);
    ok = UnregisterClassA(name, instance(who));
    printf("unreg %s %c -> ", name, who);
    if (ok) printf("ok\n");
    else printf("err=%lu\n", GetLastError());
}

/* A window and the class's answers for each instance. */
static void all(const char *name) {
    const char *p;
    for (p = "EDNBU"; *p; p++) {
        HWND h = make(name, *p);
        if (h) DestroyWindow(h);
    }
    for (p = "EDNBU"; *p; p++) info(name, *p);
}

static WORD *words(WORD *p, const char *text) {
    do *p++ = (WORD)*text; while (*text++);
    return p;
}

static INT_PTR CALLBACK dlg_proc(HWND h, UINT m, WPARAM w, LPARAM l) {
    (void)h, (void)m, (void)w, (void)l;
    return FALSE;
}

/* A dialog of instance `who` holding one control of class `name`. */
static void dialog(const char *name, char who) {
    static DWORD room[128];
    DLGTEMPLATE *t = (DLGTEMPLATE *)room;
    DLGITEMTEMPLATE *d;
    WORD *p;
    HWND h;
    ZeroMemory(room, sizeof room);
    t->style = WS_POPUP;
    t->cdit = 1;
    t->cx = t->cy = 50;
    p = (WORD *)(t + 1);
    *p++ = 0;
    *p++ = 0;
    *p++ = 0;
    p = (WORD *)(((ULONG_PTR)p + 3) & ~(ULONG_PTR)3);
    d = (DLGITEMTEMPLATE *)p;
    d->style = WS_CHILD;
    d->cx = d->cy = 10;
    d->id = 5;
    p = words((WORD *)(d + 1), name);
    *p++ = 0;
    *p++ = 0;
    called = '-';
    SetLastError(0);
    h = CreateDialogIndirectParamA(instance(who), t, NULL, dlg_proc, 0);
    printf("dialog %s %c -> ", name, who);
    if (!h) printf("err=%lu\n", GetLastError());
    else {
        HWND item = GetDlgItem(h, 5);
        printf("%c module=%c window=%c\n", called, who_is((HINSTANCE)GetClassLongPtrA(item, GCLP_HMODULE)), who_is((HINSTANCE)GetWindowLongPtrA(item, GWLP_HINSTANCE)));
        DestroyWindow(h);
    }
}

int main(void) {
    ATOM one, two;
    HWND w1, w2;
    REG far_reg;
    MAKE far_make;
    setvbuf(stdout, NULL, _IONBF, 0);
    dll = LoadLibraryA("class2716dll.dll");
    far_reg = (REG)GetProcAddress(dll, "dll_reg");
    far_make = (MAKE)GetProcAddress(dll, "dll_make");
    if (!far_reg || !far_make) return 1;

    printf("== exe\n");
    reg("Exe", 'E', 'a', 0);
    all("Exe");

    printf("== dll\n");
    reg("Dll", 'D', 'b', 0);
    all("Dll");

    printf("== both\n");
    one = reg("Both", 'E', 'a', 0);
    two = reg("both", 'D', 'b', 0);
    printf("same atom %d\n", one == two);
    reg("Both", 'E', 'c', 0);
    reg("Both", 'D', 'c', 0);
    all("Both");
    w1 = make((const char *)(ULONG_PTR)one, 'E');
    w2 = make((const char *)(ULONG_PTR)one, 'D');
    SetClassLongPtrA(w1, GCLP_HBRBACKGROUND, 7);
    printf("backgrounds %d %d\n", (int)GetClassLongPtrA(w1, GCLP_HBRBACKGROUND), (int)GetClassLongPtrA(w2, GCLP_HBRBACKGROUND));
    dialog("Both", 'E');
    dialog("Both", 'D');
    dialog("Both", 'N');
    unreg("Both", 'D');
    DestroyWindow(w2);
    unreg("Both", 'B');
    unreg("Both", 'D');
    unreg("Both", 'D');
    make("Both", 'D');
    DestroyWindow(w1);
    unreg("Both", 'N');
    make("Both", 'E');

    printf("== dll first\n");
    reg("First", 'D', 'b', 0);
    reg("First", 'E', 'a', 0);
    all("First");
    unreg("First", 'E');
    make("First", 'E');
    make("First", 'D');

    printf("== null\n");
    reg("Null", 'N', 'a', 0);
    reg("Null", 'E', 'b', 0);
    reg("Null", 'D', 'c', 0);
    all("Null");

    printf("== no module\n");
    reg("Bogus", 'B', 'a', 0);
    all("Bogus");

    printf("== global\n");
    reg("Global", 'D', 'b', CS_GLOBALCLASS);
    all("Global");
    dialog("Global", 'E');
    reg("Global", 'E', 'a', 0);
    all("Global");
    unreg("Global", 'E');
    make("Global", 'E');
    unreg("Global", 'E');
    reg("Globals", 'D', 'b', CS_GLOBALCLASS);
    reg("Globals", 'E', 'a', CS_GLOBALCLASS);
    all("Globals");
    reg("LocalFirst", 'E', 'a', 0);
    reg("LocalFirst", 'D', 'b', CS_GLOBALCLASS);
    all("LocalFirst");

    printf("== built in\n");
    all("ScrollBar");
    reg("ScrollBar", 'E', 'a', 0);
    all("ScrollBar");
    dialog("ScrollBar", 'E');
    dialog("ScrollBar", 'D');
    unreg("ScrollBar", 'E');
    make("ScrollBar", 'E');
    unreg("ScrollBar", 'E');
    make("ScrollBar", 'D');
    reg("ScrollBar", 'D', 'b', CS_GLOBALCLASS);
    all("ScrollBar");

    printf("== from the dll\n");
    reg_from = far_reg;
    make_from = far_make;
    reg("Far", 'N', 'a', 0);
    all("Far");
    return 0;
}
#endif
