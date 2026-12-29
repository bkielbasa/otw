/* What six changes left unmeasured (#2184, #2624, #2122, #2726, #2057,
 * #2156). `rev2806 SECTION`:
 *
 *   fpu         (x86) which of the x87 and SSE state FIBER_FLAG_FLOAT_SWITCH
 *               keeps, for each pair of a fiber's flags and its maker's
 *   timers      a window-less timer's id given by another thread
 *   threaddesc  SetThreadDescription and GetThreadDescription of each kind
 *               of handle, right, text and out-pointer
 *   menus       a popup found by the ID it was given, separators made by
 *               InsertMenuItem, a menu given to an item of its submenu
 *   separators  the state of an item SetMenuItemInfo makes a separator or
 *               gives a text
 *   shfi        SHGetFileInfo of an empty path by attributes, each flag
 *   power       UnregisterPowerSettingNotification of values never given
 *
 * cl /nologo /W3 /MT rev2806.c user32.lib shell32.lib ole32.lib advapi32.lib
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <shellapi.h>
#include <stdio.h>
#include <string.h>

/* ---- fpu ---- */

#ifndef _WIN64
typedef void (WINAPI *switch_fn)(LPVOID);
static switch_fn to_fiber;
static void *fib_main, *fib_child;
static __declspec(align(16)) unsigned char image[4][512];
static __declspec(align(16)) unsigned int xmm_main[4] = { 0x11111111, 0x11111111, 0x11111111, 0x11111111 };
static __declspec(align(16)) unsigned int xmm_child[4] = { 0x22222222, 0x22222222, 0x22222222, 0x22222222 };
static __declspec(align(16)) unsigned int xmm_later[4] = { 0x33333333, 0x33333333, 0x33333333, 0x33333333 };
static unsigned short cw_main = 0x067F, cw_child = 0x0A7F, cw_later = 0x0E7F;
static unsigned int mx_main = 0x3F80, mx_child = 0x5F80, mx_later = 0x7F80, mx_init = 0x1F80;
static double st_main = 2.5, st_child = 7.25, three = 3.0;

static void WINAPI fpu_child(void *param)
{
    (void)param;
    __asm {
        lea eax, image
        fxsave [eax]
        fldcw cw_child
        ldmxcsr mx_child
        fld st_child
        movups xmm2, xmmword ptr xmm_child
        mov eax, fib_main
        push eax
        call to_fiber
        lea eax, image
        fxsave [eax + 1024]
        mov eax, fib_main
        push eax
        call to_fiber
    }
}

static void fpu_line(const char *what, int main_flag, int child_flag, const unsigned char *at)
{
    double top = 0;
    /* ST0 from its 80-bit form. */
    __asm {
        mov eax, at
        fld tbyte ptr [eax + 32]
        fstp top
    }
    printf("fpu main %d child %d %s: cw %04x sw %04x tags %02x st0 %g mxcsr %04x xmm2 %08x\n", main_flag, child_flag, what,
           *(const unsigned short *)at, *(const unsigned short *)(at + 2), at[4], (at[4] ? top : 0.0),
           *(const unsigned int *)(at + 24) & 0xFFFF, *(const unsigned int *)(at + 160 + 32));
}

static void fpu(void)
{
    int main_flag, child_flag;
    to_fiber = (switch_fn)GetProcAddress(GetModuleHandleA("kernel32.dll"), "SwitchToFiber");
    for (main_flag = 0; main_flag < 2; main_flag++) {
        for (child_flag = 0; child_flag < 2; child_flag++) {
            memset(image, 0, sizeof image);
            fib_main = ConvertThreadToFiberEx(NULL, main_flag);
            fib_child = CreateFiberEx(0, 0, child_flag, fpu_child, NULL);
            __asm {
                fninit
                fldcw cw_main
                ldmxcsr mx_main
                fld st_main
                fld1
                fdiv three
                fstp st(0)
                movups xmm2, xmmword ptr xmm_main
                mov eax, fib_child
                push eax
                call to_fiber
                lea eax, image
                fxsave [eax + 512]
                fldcw cw_later
                ldmxcsr mx_later
                movups xmm2, xmmword ptr xmm_later
                mov eax, fib_child
                push eax
                call to_fiber
                lea eax, image
                fxsave [eax + 1536]
                fninit
                ldmxcsr mx_init
            }
            fpu_line("child-start", main_flag, child_flag, image[0]);
            fpu_line("main-back", main_flag, child_flag, image[1]);
            fpu_line("child-again", main_flag, child_flag, image[2]);
            fpu_line("main-back-again", main_flag, child_flag, image[3]);
            DeleteFiber(fib_child);
            ConvertFiberToThread();
        }
    }
}
#else
static void fpu(void) { printf("fpu: x86 only\n"); }
#endif

/* ---- timers ---- */

static UINT_PTR first_timer, others_answer;
static BOOL others_kill;
static int other_does;

static DWORD WINAPI other_thread(void *param)
{
    (void)param;
    if (other_does == 0) {
        others_answer = SetTimer(NULL, first_timer, 100000, NULL);
    } else {
        SetLastError(0x1234);
        others_kill = KillTimer(NULL, first_timer);
        others_answer = GetLastError();
    }
    return 0;
}

static int fires(UINT_PTR id, DWORD ms)
{
    MSG m;
    DWORD end = GetTickCount() + ms;
    int count = 0;
    while ((LONG)(end - GetTickCount()) > 0) {
        while (PeekMessageA(&m, NULL, 0, 0, PM_REMOVE))
            count += m.message == WM_TIMER && m.wParam == id;
        Sleep(10);
    }
    return count != 0;
}

static void timers(void)
{
    for (other_does = 0; other_does < 2; other_does++) {
        HANDLE t;
        BOOL killed;
        first_timer = SetTimer(NULL, 0, 50, NULL);
        t = CreateThread(NULL, 0, other_thread, NULL, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        CloseHandle(t);
        if (other_does == 0)
            printf("timers another thread sets the id: the same %d\n", others_answer == first_timer);
        else
            printf("timers another thread kills the id: ret %d err %u\n", others_kill, (unsigned)others_answer);
        printf("timers the first thread's still fires: %d\n", fires(first_timer, 500));
        killed = KillTimer(NULL, first_timer);
        printf("timers the first thread kills it: ret %d\n", killed);
    }
}

/* ---- threaddesc ---- */

typedef HRESULT (WINAPI *set_fn)(HANDLE, PCWSTR);
typedef HRESULT (WINAPI *get_fn)(HANDLE, PWSTR *);
static set_fn set_description;
static get_fn get_description;
static WCHAR long_text[70001];

static void say_set(const char *what, HANDLE h, PCWSTR text)
{
    HRESULT hr;
    DWORD e;
    SetLastError(0x1234);
    hr = set_description(h, text);
    e = GetLastError();
    printf("threaddesc set %s: %08lx err %lu\n", what, (unsigned long)hr, e);
}

static void say_get(const char *what, HANDLE h)
{
    PWSTR p = (PWSTR)(ULONG_PTR)0xDEAD0;
    HRESULT hr;
    DWORD e;
    SetLastError(0x1234);
    hr = get_description(h, &p);
    e = GetLastError();
    if (p == (PWSTR)(ULONG_PTR)0xDEAD0)
        printf("threaddesc get %s: %08lx err %lu out left\n", what, (unsigned long)hr, e);
    else if (!p)
        printf("threaddesc get %s: %08lx err %lu out null\n", what, (unsigned long)hr, e);
    else {
        printf("threaddesc get %s: %08lx err %lu out %u units\n", what, (unsigned long)hr, e, (unsigned)wcslen(p));
        LocalFree(p);
    }
}

static DWORD WINAPI waits(void *event)
{
    WaitForSingleObject(event, INFINITE);
    return 0;
}

static void threaddesc(void)
{
    HMODULE k = GetModuleHandleA("kernel32.dll");
    HANDLE event = CreateEventA(NULL, TRUE, FALSE, NULL), closed = CreateEventA(NULL, TRUE, FALSE, NULL), go = CreateEventA(NULL, TRUE, FALSE, NULL), thread, h;
    DWORD id;
    static const DWORD rights[] = { 0x400, 0x20, 0x800, 0x40, 0x100000 };
    int i;
    CloseHandle(closed);
    set_description = (set_fn)GetProcAddress(k, "SetThreadDescription");
    get_description = (get_fn)GetProcAddress(k, "GetThreadDescription");
    printf("threaddesc in kernel32: set %d get %d\n", set_description != NULL, get_description != NULL);
    say_get("before any", GetCurrentThread());
    say_set("a text", GetCurrentThread(), L"abc");
    say_get("a text", GetCurrentThread());
    say_set("NULL", GetCurrentThread(), NULL);
    say_get("after NULL", GetCurrentThread());
    say_set("empty", GetCurrentThread(), L"");
    say_get("after empty", GetCurrentThread());
    for (i = 0; i < 70000; i++)
        long_text[i] = 'x';
    long_text[32766] = 0;
    say_set("32766 units", GetCurrentThread(), long_text);
    say_get("32766 units", GetCurrentThread());
    long_text[32766] = 'x';
    long_text[32767] = 0;
    say_set("32767 units", GetCurrentThread(), long_text);
    say_get("after 32767 units", GetCurrentThread());
    long_text[32767] = 'x';
    say_set("70000 units", GetCurrentThread(), long_text);
    say_get("after 70000 units", GetCurrentThread());
    say_set("a NULL handle", NULL, L"abc");
    say_get("a NULL handle", NULL);
    say_set("a value never given", (HANDLE)(ULONG_PTR)0x12340, L"abc");
    say_get("a value never given", (HANDLE)(ULONG_PTR)0x12340);
    say_set("a closed handle", closed, L"abc");
    say_get("a closed handle", closed);
    say_set("an event", event, L"abc");
    say_get("an event", event);
    say_set("the process", GetCurrentProcess(), L"abc");
    say_get("the process", GetCurrentProcess());
    thread = CreateThread(NULL, 0, waits, go, 0, &id);
    say_get("a new thread", thread);
    for (i = 0; i < 5; i++) {
        char what[32];
        h = OpenThread(rights[i], FALSE, id);
        sprintf(what, "with right %lx", rights[i]);
        say_set(what, h, L"right");
        say_get(what, h);
        CloseHandle(h);
    }
    say_set("the thread", thread, L"kept");
    SetEvent(go);
    WaitForSingleObject(thread, INFINITE);
    say_get("the ended thread", thread);
    say_set("the ended thread", thread, L"later");
    say_get("the ended thread again", thread);
    __try {
        HRESULT hr = get_description(GetCurrentThread(), NULL);
        printf("threaddesc get into NULL: %08lx\n", (unsigned long)hr);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("threaddesc get into NULL: raises %08lx\n", (unsigned long)GetExceptionCode());
    }
}

/* ---- menus ---- */

static BOOL insert(HMENU menu, UINT mask, UINT type, UINT id, HMENU sub)
{
    MENUITEMINFOW m;
    memset(&m, 0, sizeof m);
    m.cbSize = sizeof m;
    m.fMask = mask;
    m.fType = type;
    m.wID = id;
    m.hSubMenu = sub;
    m.dwTypeData = L"text";
    return InsertMenuItemW(menu, 99, TRUE, &m);
}

static void menus(void)
{
    HMENU menu = CreatePopupMenu(), sub = CreatePopupMenu(), bar, child, got;
    BOOL r;
    AppendMenuW(sub, MF_STRING, 0x31, L"leaf");
    insert(menu, MIIM_ID | MIIM_SUBMENU | MIIM_STRING, 0, 0x55, sub);
    printf("menus popup with an ID: by the ID %x, by its menu %x\n", GetMenuState(menu, 0x55, MF_BYCOMMAND), GetMenuState(menu, (UINT)(UINT_PTR)sub, MF_BYCOMMAND));
    AppendMenuW(menu, MF_STRING | MF_CHECKED, 0x55, L"after");
    printf("menus and a command of the ID after it: %x\n", GetMenuState(menu, 0x55, MF_BYCOMMAND));

    menu = CreatePopupMenu();
    insert(menu, MIIM_FTYPE, MFT_SEPARATOR, 0, NULL);
    insert(menu, MIIM_TYPE, MFT_SEPARATOR, 0, NULL);
    insert(menu, MIIM_ID, 0, 5, NULL);
    printf("menus InsertMenuItem separators: FTYPE %x TYPE %x nothing to show %x\n", GetMenuState(menu, 0, MF_BYPOSITION), GetMenuState(menu, 1, MF_BYPOSITION), GetMenuState(menu, 2, MF_BYPOSITION));

    bar = CreateMenu();
    child = CreatePopupMenu();
    AppendMenuW(child, MF_STRING, 0x77, L"in");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)child, L"File");
    SetLastError(0);
    r = ModifyMenuW(bar, 0x77, MF_BYCOMMAND | MF_POPUP, (UINT_PTR)child, L"self");
    got = GetSubMenu(child, 0);
    printf("menus the item's own menu by command from the bar: ret %d err %lu sub %s\n", r, GetLastError(), !got ? "none" : got == child ? "itself" : got == bar ? "bar" : "new");

    bar = CreateMenu();
    child = CreatePopupMenu();
    AppendMenuW(child, MF_STRING, 0x77, L"in");
    AppendMenuW(bar, MF_POPUP, (UINT_PTR)child, L"File");
    SetLastError(0);
    r = ModifyMenuW(bar, 0x77, MF_BYCOMMAND | MF_POPUP, (UINT_PTR)bar, L"bar");
    got = GetSubMenu(child, 0);
    printf("menus the bar by command into its submenu: ret %d err %lu sub %s\n", r, GetLastError(), !got ? "none" : got == child ? "itself" : got == bar ? "bar" : "new");
}

/* ---- separators ---- */

static BOOL change(HMENU menu, UINT mask, UINT type)
{
    MENUITEMINFOW m;
    memset(&m, 0, sizeof m);
    m.cbSize = sizeof m;
    m.fMask = mask;
    m.fType = type;
    m.dwTypeData = L"text";
    return SetMenuItemInfoW(menu, 0, TRUE, &m);
}

static void separators(void)
{
    static const char *made[] = { "appended", "inserted", "nothing to show", "a string", "a string checked" };
    static const struct { const char *name; UINT mask, type; } changes[] = {
        { "STRING", MIIM_STRING, 0 },
        { "FTYPE and STRING", MIIM_FTYPE | MIIM_STRING, MFT_STRING },
        { "TYPE string", MIIM_TYPE, MFT_STRING },
        { "FTYPE string", MIIM_FTYPE, MFT_STRING },
        { "FTYPE separator", MIIM_FTYPE, MFT_SEPARATOR },
        { "TYPE separator", MIIM_TYPE, MFT_SEPARATOR },
    };
    int i, j;
    for (i = 0; i < 5; i++) {
        for (j = 0; j < 6; j++) {
            HMENU menu = CreatePopupMenu();
            UINT before, after;
            BOOL r;
            if (i == 0)
                AppendMenuW(menu, MF_SEPARATOR, 0, NULL);
            else if (i == 1)
                insert(menu, MIIM_FTYPE, MFT_SEPARATOR, 0, NULL);
            else if (i == 2)
                insert(menu, MIIM_ID, 0, 5, NULL);
            else
                AppendMenuW(menu, MF_STRING | (i == 4 ? MF_CHECKED : 0), 5, L"was");
            before = GetMenuState(menu, 0, MF_BYPOSITION);
            r = change(menu, changes[j].mask, changes[j].type);
            after = GetMenuState(menu, 0, MF_BYPOSITION);
            printf("separators %s, %s: %x ret %d %x", made[i], changes[j].name, before, r, after);
            change(menu, MIIM_FTYPE | MIIM_STRING, MFT_STRING);
            printf(" text again %x\n", GetMenuState(menu, 0, MF_BYPOSITION));
            DestroyMenu(menu);
        }
    }
}

/* ---- shfi ---- */

static void shfi(void)
{
    static const UINT flags[] = { 0x110, 0x4010, 0x4011, 0x410, 0x210, 0x810, 0x910, 0x1010, 0x2010, 0x8110, 0x710, 0x010 };
    static const DWORD attributes[] = { 0x80, 0x10, 0 };
    int a, i, own = -1;
    CoInitialize(NULL);
    for (a = 0; a < 3; a++) {
        for (i = 0; i < 12; i++) {
            SHFILEINFOW w;
            DWORD_PTR r;
            char icon[24];
            memset(&w, 0xCC, sizeof w);
            r = SHGetFileInfoW(L"", attributes[a], &w, sizeof w, flags[i]);
            if (own < 0)
                own = w.iIcon;
            if (w.iIcon == (int)0xCCCCCCCC)
                strcpy(icon, "left");
            else if (w.iIcon == own)
                strcpy(icon, "own");
            else
                sprintf(icon, "%d", w.iIcon);
            printf("shfi empty attrs=%04lx flags=%04x ret=%s iIcon=%s dwAttributes=%08lx hIcon=%s", attributes[a], flags[i],
                   r == 0 ? "0" : r == 1 ? "1" : "list", icon, w.dwAttributes,
                   !w.hIcon ? "null" : w.hIcon == (HICON)(ULONG_PTR)(sizeof(void *) == 8 ? 0xCCCCCCCCCCCCCCCCull : 0xCCCCCCCCull) ? "left" : "icon");
            if (w.szDisplayName[0] == 0xCCCC)
                printf(" display=left");
            else
                printf(" display=\"%ls\"", w.szDisplayName);
            if (w.szTypeName[0] == 0xCCCC)
                printf(" type=left\n");
            else
                printf(" type=\"%ls\"\n", w.szTypeName);
        }
    }
}

/* ---- power ---- */

static void power(void)
{
    static const ULONG_PTR values[] = { 0, 0x1234, 0x12340 };
    int i;
    for (i = 0; i < 3; i++) {
        __try {
            BOOL r;
            SetLastError(0);
            r = UnregisterPowerSettingNotification((HPOWERNOTIFY)values[i]);
            printf("power unregister %x: ret %d err %lu\n", (unsigned)values[i], r, GetLastError());
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("power unregister %x: raises %08lx\n", (unsigned)values[i], (unsigned long)GetExceptionCode());
        }
    }
}

int main(int argc, char **argv)
{
    const char *s = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    if (!strcmp(s, "fpu")) fpu();
    else if (!strcmp(s, "timers")) timers();
    else if (!strcmp(s, "threaddesc")) threaddesc();
    else if (!strcmp(s, "menus")) menus();
    else if (!strcmp(s, "separators")) separators();
    else if (!strcmp(s, "shfi")) shfi();
    else if (!strcmp(s, "power")) power();
    else return 2;
    return 0;
}
