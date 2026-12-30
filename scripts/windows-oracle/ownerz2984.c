/* The Z order of an owner and its owned windows (#2984): VLC's first-run
 * box, owned by the main window, went under it when Qt raised the main
 * window with SetWindowPos(HWND_TOP, SWP_NOACTIVATE).
 *
 *   cl /nologo /W3 ownerz2984.c user32.lib
 *
 * Every case makes its windows anew: X and Y unowned, O, D and E owned by O,
 * G owned by D, all shown without activation in the order named in `make`.
 * One line per case: its name and the Z order of the probe's windows from
 * the top. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

enum { O, X, D, E, G, Y, COUNT };
static const char *names[COUNT] = { "O", "X", "D", "E", "G", "Y" };
static HWND w[COUNT];

static void pump(void)
{
    MSG m;
    int i;
    for (i = 0; i < 5; i++) {
        while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE))
            DispatchMessageW(&m);
        Sleep(10);
    }
}

static void order(const char *name)
{
    HWND at;
    int i;
    pump();
    printf("%s [", name);
    for (at = GetTopWindow(NULL); at; at = GetWindow(at, GW_HWNDNEXT))
        for (i = 0; i < COUNT; i++)
            if (w[i] == at)
                printf(" %s", names[i]);
    printf(" ]\n");
    fflush(stdout);
}

static HWND make(const char *name, HWND owner, int at)
{
    HWND h = CreateWindowExA(0, "ownerz", name, WS_OVERLAPPEDWINDOW, at, at, 300, 200, owner, NULL, NULL, NULL);
    ShowWindow(h, SW_SHOWNOACTIVATE);
    pump();
    return h;
}

/* Shown: O, D, E, G, X, Y (each above what was there). */
static void fresh(void)
{
    int i;
    for (i = COUNT - 1; i >= 0; i--)
        if (w[i] && IsWindow(w[i]))
            DestroyWindow(w[i]);
    memset(w, 0, sizeof w);
    pump();
    w[O] = make("O", NULL, 40);
    w[D] = make("D", w[O], 60);
    w[E] = make("E", w[O], 80);
    w[G] = make("G", w[D], 100);
    w[X] = make("X", NULL, 120);
    w[Y] = make("Y", NULL, 140);
}

#define STILL (SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)

static void pos(const char *name, int which, HWND after, UINT more)
{
    BOOL ok;
    fresh();
    ok = SetWindowPos(w[which], after, 0, 0, 0, 0, STILL | more);
    if (!ok)
        printf("%s failed %lu\n", name, GetLastError());
    order(name);
}

int main(void)
{
    WNDCLASSA c;
    memset(&c, 0, sizeof c);
    c.lpfnWndProc = DefWindowProcA;
    c.hInstance = GetModuleHandleA(NULL);
    c.lpszClassName = "ownerz";
    c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&c);

    fresh();
    order("setup");
    pos("owner-top", O, HWND_TOP, 0);
    pos("owner-top-noownerz", O, HWND_TOP, SWP_NOOWNERZORDER);
    pos("owner-bottom", O, HWND_BOTTOM, 0);
    pos("owned-top", D, HWND_TOP, 0);
    pos("owned-top-noownerz", D, HWND_TOP, SWP_NOOWNERZORDER);
    pos("owned-bottom", D, HWND_BOTTOM, 0);
    pos("owned-bottom-noownerz", D, HWND_BOTTOM, SWP_NOOWNERZORDER);
    pos("grandchild-top", G, HWND_TOP, 0);

    fresh();
    SetWindowPos(w[O], HWND_TOP, 0, 0, 0, 0, STILL);
    order("owner-top-first");
    SetWindowPos(w[O], w[X], 0, 0, 0, 0, STILL);
    order("owner-under-x");

    /* Under a given window, an owned window and its owner. */
    pos("owner-under-y", O, w[Y], 0);
    fresh();
    SetWindowPos(w[D], w[Y], 0, 0, 0, 0, STILL);
    order("owned-under-y-from-below");
    fresh();
    BringWindowToTop(w[O]);
    SetWindowPos(w[D], w[X], 0, 0, 0, 0, STILL);
    order("owned-under-x-from-top");
    fresh();
    SetWindowPos(w[D], w[O], 0, 0, 0, 0, STILL);
    order("owned-under-its-owner");
    fresh();
    SetWindowPos(w[D], w[E], 0, 0, 0, 0, STILL);
    order("owned-under-sibling");
    fresh();
    SetWindowPos(w[O], w[D], 0, 0, 0, 0, STILL);
    order("owner-under-its-owned");

    /* Activation by the program itself. */
    fresh();
    SetActiveWindow(w[D]);
    order("activate-owned");
    fresh();
    SetActiveWindow(w[O]);
    order("activate-owner");

    fresh();
    BringWindowToTop(w[O]);
    order("bring-owner");
    fresh();
    BringWindowToTop(w[D]);
    order("bring-owned");

    /* An owner set after both are on show. */
    fresh();
    SetWindowLongPtrA(w[X], GWLP_HWNDPARENT, (LONG_PTR)w[Y]);
    order("set-owner-x-under-y");
    SetWindowPos(w[Y], HWND_TOP, 0, 0, 0, 0, STILL);
    order("set-owner-then-top-y");
    return 0;
}
