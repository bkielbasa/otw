/* cls2709.c: what a window class keeps of the strings and structures it was
 * registered with, and what GetClassInfo gives back (#2709).
 *
 * Each class is registered through one of RegisterClassA, RegisterClassW,
 * RegisterClassExA and RegisterClassExW with the menu named NAMED2709 (one
 * item; OTHER2709 has two, number 7 three), from buffers that are filled
 * with 'x' as soon as the call returns. Printed: the menu a new window has
 * (its number of items), what the four GetClassInfo functions answer, where
 * their strings are (the caller's buffer, or not; the same address again
 * the next time), GetClassLongPtr(GCLP_MENUNAME) and SetClassLongPtr of it,
 * and the refusals of a wrong cbSize.
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static HINSTANCE me;
static const char *WAYS[] = {"A", "W", "ExA", "ExW"};

static ATOM reg(int way, const char *name, const char *menu, HICON little) {
    /* (On the heap and overwritten after: nothing of the caller's stays.) */
    char *an = malloc(64), *am = malloc(64);
    wchar_t *wn = malloc(128), *wm = malloc(128);
    ATOM atom;
    int number = menu && menu[0] == '#' ? atoi(menu + 1) : 0;
    strcpy(an, name);
    strcpy(am, menu ? menu : "");
    MultiByteToWideChar(CP_ACP, 0, an, -1, wn, 64);
    MultiByteToWideChar(CP_ACP, 0, am, -1, wm, 64);
    if (way == 0 || way == 2) {
        WNDCLASSEXA c;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.lpfnWndProc = DefWindowProcA;
        c.cbClsExtra = 8;
        c.cbWndExtra = 12;
        c.hInstance = me;
        c.lpszMenuName = number ? MAKEINTRESOURCEA(number) : menu ? am : 0;
        c.lpszClassName = an;
        c.hIconSm = little;
        if (way == 2) {
            atom = RegisterClassExA(&c);
        } else {
            WNDCLASSA p = {c.style, c.lpfnWndProc, c.cbClsExtra, c.cbWndExtra, c.hInstance, c.hIcon, c.hCursor, c.hbrBackground, c.lpszMenuName, c.lpszClassName};
            atom = RegisterClassA(&p);
            memset(&p, 0x78, sizeof p);
        }
        memset(&c, 0x78, sizeof c);
    } else {
        WNDCLASSEXW c;
        memset(&c, 0, sizeof c);
        c.cbSize = sizeof c;
        c.lpfnWndProc = DefWindowProcW;
        c.cbClsExtra = 8;
        c.cbWndExtra = 12;
        c.hInstance = me;
        c.lpszMenuName = number ? MAKEINTRESOURCEW(number) : menu ? wm : 0;
        c.lpszClassName = wn;
        c.hIconSm = little;
        if (way == 3) {
            atom = RegisterClassExW(&c);
        } else {
            WNDCLASSW p = {c.style, c.lpfnWndProc, c.cbClsExtra, c.cbWndExtra, c.hInstance, c.hIcon, c.hCursor, c.hbrBackground, c.lpszMenuName, c.lpszClassName};
            atom = RegisterClassW(&p);
            memset(&p, 0x78, sizeof p);
        }
        memset(&c, 0x78, sizeof c);
    }
    memset(an, 'x', 63);
    memset(am, 'x', 63);
    for (int i = 0; i < 63; i++) wn[i] = wm[i] = 'x';
    /* (Left allocated: a freed block could be the class's own copy.) */
    return atom;
}

static void menu_of(const char *what, const char *name) {
    HWND w = CreateWindowExA(0, name, "w", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, 0, 0, me, 0);
    HMENU m = w ? GetMenu(w) : 0;
    printf("  %s: window %d menu items %d\n", what, w != 0, m ? GetMenuItemCount(m) : -1);
    if (w) DestroyWindow(w);
}

static void text(const void *p, int wide) {
    if (!p) printf("null");
    else if (IS_INTRESOURCE(p)) printf("#%u", (unsigned)(ULONG_PTR)p);
    else if (wide) printf("\"%ls\"", (const wchar_t *)p);
    else printf("\"%s\"", (const char *)p);
}

static void info(int way, const char *name, const void *asked, const char *how) {
    wchar_t wn[64];
    union { WNDCLASSEXA a; WNDCLASSEXW w; } one, two;
    const void *key = asked;
    int wide = way & 1, ex = way > 1;
    BOOL got;
    MultiByteToWideChar(CP_ACP, 0, name, -1, wn, 64);
    if (!key) key = wide ? (const void *)wn : (const void *)name;
    for (int i = 0; i < 2; i++) {
        WNDCLASSEXA *at = i ? &two.a : &one.a;
        WNDCLASSA p;
        memset(at, 0x55, sizeof one);
        memset(&p, 0x55, sizeof p);
        at->cbSize = sizeof one;
        SetLastError(0x55);
        got = way == 0 ? GetClassInfoA(me, key, &p) : way == 1 ? GetClassInfoW(me, key, (WNDCLASSW *)&p) : way == 2 ? GetClassInfoExA(me, key, at) : GetClassInfoExW(me, key, (WNDCLASSEXW *)at);
        if (!ex) {
            at->style = p.style;
            at->lpfnWndProc = p.lpfnWndProc;
            at->cbClsExtra = p.cbClsExtra;
            at->cbWndExtra = p.cbWndExtra;
            at->hInstance = p.hInstance;
            at->lpszMenuName = p.lpszMenuName;
            at->lpszClassName = p.lpszClassName;
        }
    }
    printf("  GetClassInfo%s%s: atom %d error %lu", WAYS[way], how, got != 0 && got != 1, GetLastError());
    if (got) {
        printf(" menu ");
        text(one.a.lpszMenuName, wide);
        printf(" same again %d", one.a.lpszMenuName == two.a.lpszMenuName);
        printf(" name ");
        text(one.a.lpszClassName, wide);
        printf(" the asked pointer %d", one.a.lpszClassName == key);
        printf(" extra %d %d instance mine %d cbSize %s small %s", one.a.cbClsExtra, one.a.cbWndExtra, one.a.hInstance == me,
               one.a.cbSize == sizeof one ? "whole" : one.a.cbSize == 0 ? "0" : "other",
               ex ? (one.a.hIconSm ? "icon" : "0") : one.a.hIconSm == (HICON)(ULONG_PTR)(sizeof(void *) == 8 ? 0x5555555555555555ull : 0x55555555u) ? "untouched" : "written");
    }
    printf("\n");
}

static void longs(const char *name) {
    HWND w = CreateWindowExA(0, name, "w", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, 0, 0, me, 0);
    char *a = malloc(64);
    wchar_t *u = malloc(128);
    ULONG_PTR old;
    printf("  GetClassLongPtrA menu ");
    text((void *)GetClassLongPtrA(w, GCLP_MENUNAME), 0);
    printf(" W ");
    text((void *)GetClassLongPtrW(w, GCLP_MENUNAME), 1);
    printf("\n");
    strcpy(a, "OTHER2709");
    old = SetClassLongPtrA(w, GCLP_MENUNAME, (LONG_PTR)a);
    printf("  SetClassLongPtrA to OTHER2709: old ");
    text(IS_INTRESOURCE(old) ? (void *)old : (void *)0, 0);
    printf(" readable %d", !IS_INTRESOURCE(old) && !IsBadReadPtr((void *)old, 1));
    memset(a, 'x', 63);
    printf(" then A ");
    text((void *)GetClassLongPtrA(w, GCLP_MENUNAME), 0);
    printf(" W ");
    text((void *)GetClassLongPtrW(w, GCLP_MENUNAME), 1);
    printf(" the given pointer %d\n", (void *)GetClassLongPtrA(w, GCLP_MENUNAME) == (void *)a);
    menu_of("after it", name);
    wcscpy(u, L"NAMED2709");
    SetClassLongPtrW(w, GCLP_MENUNAME, (LONG_PTR)u);
    for (int i = 0; i < 63; i++) u[i] = 'x';
    printf("  SetClassLongPtrW to NAMED2709: A ");
    text((void *)GetClassLongPtrA(w, GCLP_MENUNAME), 0);
    printf(" W ");
    text((void *)GetClassLongPtrW(w, GCLP_MENUNAME), 1);
    printf("\n");
    menu_of("after it", name);
    SetClassLongPtrW(w, GCLP_MENUNAME, 7);
    printf("  SetClassLongPtrW to 7: W ");
    text((void *)GetClassLongPtrW(w, GCLP_MENUNAME), 1);
    printf("\n");
    menu_of("after it", name);
    SetClassLongPtrW(w, GCLP_MENUNAME, 0);
    menu_of("after 0", name);
    DestroyWindow(w);
}

int main(void) {
    static const char *MENUS[] = {"NAMED2709", "named2709", "#7", 0, "", "MISSING2709"};
    setvbuf(stdout, 0, _IONBF, 0);
    me = GetModuleHandleW(0);
    for (int way = 0; way < 4; way++) {
        for (int m = 0; m < 6; m++) {
            char name[32];
            ATOM atom;
            sprintf(name, "Class%s%d", WAYS[way], m);
            atom = reg(way, name, MENUS[m], way > 1 && m == 0 ? LoadIconW(0, (LPCWSTR)IDI_APPLICATION) : 0);
            printf("RegisterClass%s menu %s: %d\n", WAYS[way], MENUS[m] ? MENUS[m] : "null", atom != 0);
            menu_of("a window", name);
            for (int i = 0; i < 4; i++) info(i, name, 0, "");
            if (m == 0) {
                for (int i = 0; i < 4; i++) info(i, name, (void *)(ULONG_PTR)atom, " by atom");
                longs(name);
            }
        }
    }
    {
        /* The structures' sizes. */
        static const int SIZES[] = {0, sizeof(WNDCLASSA), sizeof(WNDCLASSEXA) - 4, sizeof(WNDCLASSEXA) + 4, sizeof(WNDCLASSEXA)};
        for (int i = 0; i < 5; i++) {
            WNDCLASSEXW c;
            WNDCLASSEXA a;
            ATOM atom;
            BOOL got;
            memset(&c, 0, sizeof c);
            c.cbSize = SIZES[i];
            c.lpfnWndProc = DefWindowProcW;
            c.hInstance = me;
            c.lpszClassName = L"sizes";
            SetLastError(0);
            atom = RegisterClassExW(&c);
            printf("RegisterClassExW cbSize %s%d: %d error %lu\n", i ? i == 1 ? "plain " : "ex " : "", i > 1 ? SIZES[i] - (int)sizeof(WNDCLASSEXA) : 0, atom != 0, GetLastError());
            if (atom) UnregisterClassW(L"sizes", me);
            memcpy(&a, &c, sizeof a);
            a.lpszClassName = "sizes";
            SetLastError(0);
            atom = RegisterClassExA(&a);
            printf("RegisterClassExA the same: %d error %lu\n", atom != 0, GetLastError());
            if (atom) UnregisterClassW(L"sizes", me);
            memset(&c, 0, sizeof c);
            c.cbSize = SIZES[i];
            SetLastError(0);
            got = GetClassInfoExW(0, L"BUTTON", &c);
            printf("GetClassInfoExW BUTTON: %d error %lu cbSize kept %d\n", got != 0, GetLastError(), c.cbSize == (UINT)SIZES[i]);
        }
    }
    {
        /* What is no class at all. */
        WNDCLASSW c;
        memset(&c, 0, sizeof c);
        SetLastError(0);
        printf("GetClassInfoW no such class: %d", GetClassInfoW(me, L"nosuch2709", &c));
        printf(" error %lu\n", GetLastError());
        SetLastError(0);
        printf("GetClassInfoA no such class: %d", GetClassInfoA(me, "nosuch2709", (WNDCLASSA *)&c));
        printf(" error %lu\n", GetLastError());
        c.lpfnWndProc = DefWindowProcW;
        c.hInstance = me;
        SetLastError(0);
        printf("RegisterClassW no name: %d", RegisterClassW(&c) != 0);
        printf(" error %lu\n", GetLastError());
        c.lpszClassName = L"";
        SetLastError(0);
        printf("RegisterClassW empty name: %d", RegisterClassW(&c) != 0);
        printf(" error %lu\n", GetLastError());
        SetLastError(0);
        printf("GetClassInfoW system class, instance 0:");
        printf(" %d", GetClassInfoW(0, L"BUTTON", &c) != 0);
        printf(" instance %s menu %s\n", !c.hInstance ? "0" : c.hInstance == me ? "mine" : "a dll's", c.lpszMenuName ? "some" : "null");
        printf("GetClassInfoW system class, my instance:");
        printf(" %d", GetClassInfoW(me, L"BUTTON", &c) != 0);
        printf(" instance %s\n", !c.hInstance ? "0" : c.hInstance == me ? "mine" : "a dll's");
    }
    return 0;
}
