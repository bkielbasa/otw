/* What Enter presses (#3022): in a task dialog (command links, ordinary
 * buttons, radio buttons, verification box, expander) and in a plain
 * dialog with command links, with the focus on each control, after Tab,
 * with the default button disabled or unknown. Keys are posted to the
 * focused window, so the dialog's own loop (IsDialogMessage) takes them.
 *
 * One line per step: `CASE WHAT: ...`. Buttons are printed as
 * id:kind:dlgcode (kind: the style's low four bits; `!` disabled; `*`
 * focused).
 *
 * cl /nologo /W3 entkey3022.c user32.lib comctl32.lib
 * entkey3022.exe > entkey3022.txt */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define _UNICODE
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <commctrl.h>
#include <stdio.h>
#include <string.h>
#pragma comment(linker, "\"/manifestdependency:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'\"")

typedef struct {
    const char *name;
    const wchar_t *focus; /* the control SetFocus goes to */
    int tabs;             /* Tab presses after it */
    int disable;          /* a button id turned off (0: none) */
    int def;              /* nDefaultButton, or a plain dialog's DM_SETDEFID */
    int variant;          /* task: 1 ordinary buttons; plain: 1 no default */
    int shift;            /* (plain) WM_NEXTDLGCTL backwards instead of Tab */
} Case;

static const Case *now;
static int tick, forced, pressed_enter, waited;

static const wchar_t *label_of(HWND w) {
    static wchar_t text[64];
    wchar_t cls[32];
    text[0] = 0;
    GetClassNameW(w, cls, 32);
    if (!lstrcmpiW(cls, L"Button") || !lstrcmpiW(cls, L"Edit"))
        GetWindowTextW(w, text, 64);
    else
        lstrcpynW(text, cls, 64);
    return text;
}

static BOOL CALLBACK print_button(HWND w, LPARAM unused) {
    wchar_t cls[32];
    (void)unused;
    GetClassNameW(w, cls, 32);
    if (lstrcmpiW(cls, L"Button") || !IsWindowVisible(w))
        return TRUE;
    printf(" [%ls %d:%lx:%04lx%s%s]", label_of(w), GetDlgCtrlID(w), GetWindowLongW(w, GWL_STYLE) & 0xF,
           (unsigned long)SendMessageW(w, WM_GETDLGCODE, 0, 0), IsWindowEnabled(w) ? "" : "!",
           GetFocus() == w ? "*" : "");
    return TRUE;
}

static void state(HWND dialog, const char *what) {
    HWND f = GetFocus();
    DWORD defid = (DWORD)SendMessageW(dialog, DM_GETDEFID, 0, 0);
    printf("%s %s: focus=%ls defid=%04x:%d buttons", now->name, what, f ? label_of(f) : L"none", HIWORD(defid), LOWORD(defid));
    EnumChildWindows(dialog, print_button, 0);
    printf("\n");
    fflush(stdout);
}

typedef struct {
    const wchar_t *text;
    HWND found;
} Find;

static BOOL CALLBACK find_child(HWND w, LPARAM lp) {
    Find *f = (Find *)lp;
    if (IsWindowVisible(w) && !lstrcmpW(label_of(w), f->text)) {
        f->found = w;
        return FALSE;
    }
    return TRUE;
}

static void post_key(HWND dialog, WPARAM vk, LPARAM scan) {
    HWND to = GetFocus() ? GetFocus() : dialog;
    PostMessageW(to, WM_KEYDOWN, vk, 1 | (scan << 16));
    PostMessageW(to, WM_KEYUP, vk, 0xC0000001 | (scan << 16));
}

/* One step a timer tick; returns 1 once the dialog must be closed. */
static int step(HWND dialog) {
    int t = tick++;
    if (t == 0) {
        state(dialog, "opened");
        if (now->focus) {
            Find f = {now->focus, NULL};
            EnumChildWindows(dialog, find_child, (LPARAM)&f);
            if (f.found)
                SetFocus(f.found);
            else
                printf("%s no-such-control\n", now->name);
            state(dialog, "focused");
        }
        return 0;
    }
    if (t <= now->tabs) {
        if (now->shift)
            SendMessageW(dialog, WM_NEXTDLGCTL, 1, 0);
        else
            post_key(dialog, VK_TAB, 0x0F);
        return 0;
    }
    if (!pressed_enter) {
        if (now->tabs)
            state(dialog, "tabbed");
        pressed_enter = 1;
        printf("%s enter\n", now->name);
        post_key(dialog, VK_RETURN, 0x1C);
        return 0;
    }
    if (++waited < 3)
        return 0;
    state(dialog, "still-open");
    return 1;
}

static HRESULT CALLBACK task_callback(HWND w, UINT msg, WPARAM wp, LPARAM lp, LONG_PTR ref) {
    (void)lp;
    (void)ref;
    switch (msg) {
    case TDN_CREATED:
        if (now->disable)
            SendMessageW(w, TDM_ENABLE_BUTTON, now->disable, 0);
        break;
    case TDN_TIMER:
        if (!forced && step(w)) {
            forced = 1;
            PostMessageW(w, TDM_CLICK_BUTTON, IDCANCEL, 0);
        }
        break;
    case TDN_BUTTON_CLICKED:
        printf("%s %s: %d\n", now->name, forced ? "forced" : "button", (int)wp);
        break;
    case TDN_RADIO_BUTTON_CLICKED:
        printf("%s radio: %d\n", now->name, (int)wp);
        break;
    case TDN_VERIFICATION_CLICKED:
        printf("%s verification: %d\n", now->name, (int)wp);
        break;
    case TDN_EXPANDO_BUTTON_CLICKED:
        printf("%s expando: %d\n", now->name, (int)wp);
        break;
    }
    fflush(stdout);
    return S_OK;
}

static void task_case(const Case *c) {
    static const TASKDIALOG_BUTTON links[] = {{101, L"First"}, {102, L"Second"}, {103, L"Third"}};
    static const TASKDIALOG_BUTTON radios[] = {{201, L"RadioOne"}, {202, L"RadioTwo"}};
    TASKDIALOGCONFIG config = {sizeof(config)};
    int button = 0, radio = 0;
    BOOL verified = FALSE;
    HRESULT hr;
    now = c;
    tick = forced = pressed_enter = waited = 0;
    config.dwFlags = TDF_CALLBACK_TIMER | TDF_ALLOW_DIALOG_CANCELLATION;
    if (c->variant != 1)
        config.dwFlags |= TDF_USE_COMMAND_LINKS;
    config.dwCommonButtons = TDCBF_CANCEL_BUTTON;
    config.pszWindowTitle = L"entkey3022";
    config.pszMainInstruction = L"main";
    config.pButtons = links;
    config.cButtons = 3;
    config.pRadioButtons = radios;
    config.cRadioButtons = 2;
    config.pszVerificationText = L"Verify";
    config.pszExpandedInformation = L"expanded";
    config.pszExpandedControlText = L"Less";
    config.pszCollapsedControlText = L"More";
    config.nDefaultButton = c->def;
    config.pfCallback = task_callback;
    hr = TaskDialogIndirect(&config, &button, &radio, &verified);
    printf("%s result: hr=%08lx button=%d radio=%d verified=%d\n", c->name, (unsigned long)hr, button, radio, verified);
    fflush(stdout);
}

static INT_PTR CALLBACK plain_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
    (void)lp;
    switch (msg) {
    case WM_INITDIALOG:
        if (now->def)
            SendMessageW(w, DM_SETDEFID, now->def, 0);
        if (now->disable)
            EnableWindow(GetDlgItem(w, now->disable), FALSE);
        SetTimer(w, 1, 100, NULL);
        return TRUE;
    case WM_TIMER:
        if (step(w)) {
            KillTimer(w, 1);
            EndDialog(w, 0);
        }
        return TRUE;
    case WM_COMMAND:
        /* (The check box's and the edit's own are printed too.) */
        printf("%s command: id=%d code=%d from=%d\n", now->name, LOWORD(wp), HIWORD(wp), lp ? GetDlgCtrlID((HWND)lp) : 0);
        fflush(stdout);
        if (HIWORD(wp) == 0 && pressed_enter) {
            KillTimer(w, 1);
            EndDialog(w, LOWORD(wp));
        }
        return TRUE;
    }
    return FALSE;
}

static WORD *word(WORD *p, WORD v) {
    *p = v;
    return p + 1;
}

static WORD *text(WORD *p, const wchar_t *s) {
    do
        *p++ = *s;
    while (*s++);
    return p;
}

static WORD *item(WORD *p, WORD *base, DWORD style, int x, int y, int cx, int cy, int id, WORD atom, const wchar_t *title) {
    DLGITEMTEMPLATE *t;
    while ((p - base) & 1)
        p++;
    t = (DLGITEMTEMPLATE *)p;
    t->style = WS_CHILD | WS_VISIBLE | style;
    t->dwExtendedStyle = 0;
    t->x = (short)x;
    t->y = (short)y;
    t->cx = (short)cx;
    t->cy = (short)cy;
    t->id = (WORD)id;
    p = (WORD *)(t + 1);
    p = word(p, 0xFFFF);
    p = word(p, atom);
    p = text(p, title);
    return word(p, 0);
}

/* Command links 101 (plain) and 102 (default), split buttons 103 (plain)
 * and 104, a check box, an edit and an ordinary OK and Cancel. */
static void plain_case(const Case *c) {
    static DWORD buffer[1024];
    DLGTEMPLATE *d = (DLGTEMPLATE *)buffer;
    WORD *base = (WORD *)buffer, *p;
    INT_PTR result;
    DWORD link = c->variant == 1 ? BS_COMMANDLINK : BS_DEFCOMMANDLINK;
    now = c;
    tick = forced = pressed_enter = waited = 0;
    memset(buffer, 0, sizeof(buffer));
    d->style = WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_VISIBLE;
    d->cdit = 8;
    d->cx = 200;
    d->cy = 220;
    p = (WORD *)(d + 1);
    p = word(p, 0);
    p = word(p, 0);
    p = text(p, L"entkey3022");
    p = item(p, base, WS_TABSTOP | BS_COMMANDLINK, 10, 5, 180, 30, 101, 0x80, L"LinkA");
    p = item(p, base, WS_TABSTOP | link, 10, 40, 180, 30, 102, 0x80, L"LinkB");
    p = item(p, base, WS_TABSTOP | BS_SPLITBUTTON, 10, 75, 80, 20, 103, 0x80, L"Split");
    p = item(p, base, WS_TABSTOP | BS_DEFSPLITBUTTON * (c->variant == 2), 100, 75, 80, 20, 104, 0x80, L"Split2");
    p = item(p, base, WS_TABSTOP | BS_AUTOCHECKBOX, 10, 100, 80, 14, 105, 0x80, L"Check");
    p = item(p, base, WS_TABSTOP | WS_BORDER, 10, 120, 100, 14, 106, 0x81, L"Text");
    p = item(p, base, WS_TABSTOP | BS_PUSHBUTTON, 10, 150, 50, 16, IDOK, 0x80, L"Ok");
    p = item(p, base, WS_TABSTOP | BS_PUSHBUTTON, 70, 150, 50, 16, IDCANCEL, 0x80, L"Cancel");
    result = DialogBoxIndirectW(GetModuleHandleW(NULL), d, NULL, plain_proc);
    printf("%s result: %d\n", c->name, (int)result);
    fflush(stdout);
}

static DWORD WINAPI watchdog(LPVOID unused) {
    (void)unused;
    Sleep(150000);
    printf("watchdog: too long\n");
    fflush(stdout);
    ExitProcess(2);
}

int main(void) {
    static const Case tasks[] = {
        /* name, focus, tabs, disable, def, variant, shift */
        {"link-default", NULL, 0, 0, 102},
        {"link-no-default", NULL, 0, 0, 0},
        {"link-unknown-default", NULL, 0, 0, 999},
        {"link-default-cancel", NULL, 0, 0, IDCANCEL},
        {"link-focus-first", L"First", 0, 0, 102},
        {"link-focus-third", L"Third", 0, 0, 102},
        {"link-focus-cancel", L"Cancel", 0, 0, 102},
        {"link-focus-radio2", L"RadioTwo", 0, 0, 102},
        {"link-focus-verify", L"Verify", 0, 0, 102},
        {"link-focus-expando", L"More", 0, 0, 102},
        {"link-tab1", NULL, 1, 0, 102},
        {"link-tab2", NULL, 2, 0, 102},
        {"link-tab3", NULL, 3, 0, 102},
        {"link-tab4", NULL, 4, 0, 102},
        {"link-tab5", NULL, 5, 0, 102},
        {"link-tab6", NULL, 6, 0, 102},
        {"link-disabled-default-verify", L"Verify", 0, 102, 102},
        {"link-disabled-default-first", L"First", 0, 102, 102},
        {"button-default", NULL, 0, 0, 102, 1},
        {"button-focus-first", L"First", 0, 0, 102, 1},
        {"button-focus-verify", L"Verify", 0, 0, 102, 1},
        {"button-focus-radio1", L"RadioOne", 0, 0, 102, 1},
        {"button-focus-expando", L"More", 0, 0, 102, 1},
        {"button-tab1", NULL, 1, 0, 102, 1},
        {"button-disabled-default-verify", L"Verify", 0, 102, 102, 1},
    };
    static const Case plains[] = {
        {"plain-opened", NULL, 0, 0, 0},
        {"plain-focus-linka", L"LinkA", 0, 0, 0},
        {"plain-focus-linkb", L"LinkB", 0, 0, 0},
        {"plain-focus-split", L"Split", 0, 0, 0},
        {"plain-focus-check", L"Check", 0, 0, 0},
        {"plain-focus-edit", L"Text", 0, 0, 0},
        {"plain-focus-ok", L"Ok", 0, 0, 0},
        {"plain-tab1", NULL, 1, 0, 0},
        {"plain-tab2", NULL, 2, 0, 0},
        {"plain-tab4", NULL, 4, 0, 0},
        {"plain-next-back", L"Check", 3, 0, 0, 0, 1},
        {"plain-disabled-link-check", L"Check", 0, 102, 0},
        {"plain-nodefault", NULL, 0, 0, 0, 1},
        {"plain-nodefault-check", L"Check", 0, 0, 0, 1},
        {"plain-nodefault-linka", L"LinkA", 0, 0, 0, 1},
        {"plain-setdefid-linka", L"Check", 0, 0, 101, 1},
        {"plain-setdefid-over-link", L"Check", 0, 0, 101},
        {"plain-defsplit-check", L"Check", 0, 0, 0, 2},
    };
    INITCOMMONCONTROLSEX icc = {sizeof(icc), ICC_STANDARD_CLASSES};
    size_t i;
    InitCommonControlsEx(&icc);
    CreateThread(NULL, 0, watchdog, NULL, 0, NULL);
    for (i = 0; i < sizeof(tasks) / sizeof(tasks[0]); i++)
        task_case(&tasks[i]);
    for (i = 0; i < sizeof(plains) / sizeof(plains[0]); i++)
        plain_case(&plains[i]);
    printf("done\n");
    return 0;
}
