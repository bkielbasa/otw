/* #2831: buffered animations (BeginBufferedAnimation and its family) with
 * client-area animations on and off, and GetEffectiveRightsFromAcl.
 *   cl /nologo /W3 bufanim2831.c uxtheme.lib user32.lib gdi32.lib advapi32.lib
 *   bufanim2831.exe anim > anim.txt
 *   bufanim2831.exe rights > rights.txt
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <uxtheme.h>
#include <aclapi.h>
#include <sddl.h>
#include <stdio.h>
#include <string.h>

/* ---------------------------------------------------------- animations */

static HWND window;
static HDC target;

static void clear_target(void) {
    RECT all = {0, 0, 64, 64};
    FillRect(target, &all, (HBRUSH)GetStockObject(WHITE_BRUSH));
}

static unsigned pixel(void) {
    GdiFlush();
    return (unsigned)GetPixel(target, 12, 12);
}

static void fill(HDC dc, COLORREF colour) {
    RECT all = {0, 0, 64, 64};
    HBRUSH brush = CreateSolidBrush(colour);
    FillRect(dc, &all, brush);
    DeleteObject(brush);
}

static void pump(DWORD ms) {
    DWORD end = GetTickCount() + ms;
    MSG msg;
    int i;
    for (i = 0; i < 1000 && GetTickCount() < end; i++) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
        Sleep(5);
    }
}

/* One animation: what Begin gives, what End and Render answer and draw. */
static void one(const char *label, HWND hwnd, HDC dc, const RECT *rect, DWORD duration, int style,
                BOOL update, int flags) {
    BP_ANIMATIONPARAMS params;
    HDC from = (HDC)1, to = (HDC)1;
    HANIMATIONBUFFER h;
    DWORD error;
    memset(&params, 0, sizeof params);
    params.cbSize = sizeof params;
    params.dwFlags = flags;
    params.style = (BP_ANIMATIONSTYLE)style;
    params.dwDuration = duration;
    clear_target();
    SetLastError(0);
    __try {
        h = BeginBufferedAnimation(hwnd, dc, rect, BPBF_COMPATIBLEBITMAP, NULL, &params, &from, &to);
        error = GetLastError();
        printf("%s begin h=%d from=%d to=%d same=%d error=%lu target=%06x\n", label, h != NULL,
               from == (HDC)1 ? -1 : from != NULL, to == (HDC)1 ? -1 : to != NULL, from == to, error, pixel());
        if (!h) return;
        if (from && from != (HDC)1) {
            BITMAP bm;
            POINT org = {0, 0};
            GetObjectW(GetCurrentObject(from, OBJ_BITMAP), sizeof bm, &bm);
            GetWindowOrgEx(from, &org);
            printf("%s from bitmap=%ldx%ld bpp=%d org=%ld,%ld first=%06x\n", label, bm.bmWidth, bm.bmHeight,
                   bm.bmBitsPixel, org.x, org.y, (unsigned)GetPixel(from, 12, 12));
            fill(from, RGB(255, 0, 0));
        }
        if (to && to != (HDC)1) {
            printf("%s to first=%06x\n", label, (unsigned)GetPixel(to, 12, 12));
            fill(to, RGB(0, 0, 255));
        }
        printf("%s painted target=%06x\n", label, pixel());
        /* One call a statement: the compiler evaluates printf's arguments
         * right to left. */
        {
            HRESULT hr = EndBufferedAnimation(h, update);
            unsigned after = pixel();
            BOOL render;
            unsigned drawn;
            printf("%s end hr=%08lx target=%06x\n", label, hr, after);
            clear_target();
            render = BufferedPaintRenderAnimation(hwnd, dc);
            drawn = pixel();
            printf("%s render=%d target=%06x\n", label, render != 0, drawn);
            pump(duration + 200);
            clear_target();
            render = BufferedPaintRenderAnimation(hwnd, dc);
            drawn = pixel();
            printf("%s later render=%d target=%06x\n", label, render != 0, drawn);
            hr = BufferedPaintStopAllAnimations(hwnd);
            printf("%s stop hr=%08lx\n", label, hr);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s exception %08lx\n", label, GetExceptionCode());
    }
    fflush(stdout);
}

static void anim(void) {
    BITMAPINFO info;
    void *bits;
    RECT rect = {10, 10, 30, 26};
    RECT empty = {10, 10, 10, 26};
    BOOL animations = 0;
    int on;
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"bufanim";
    RegisterClassW(&wc);
    window = CreateWindowExW(WS_EX_TOPMOST, L"bufanim", L"", WS_POPUP | WS_VISIBLE, 0, 0, 64, 64, NULL, NULL,
                             wc.hInstance, NULL);
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = 64;
    info.bmiHeader.biHeight = -64;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    target = CreateCompatibleDC(NULL);
    SelectObject(target, CreateDIBSection(target, &info, DIB_RGB_COLORS, &bits, NULL, 0));
    pump(100);
    SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &animations, 0);
    printf("initial animations=%d\n", animations);
    {
        BOOL effects = -1;
        SystemParametersInfoW(SPI_GETUIEFFECTS, 0, &effects, 0);
        printf("uieffects=%d remote=%d\n", effects, GetSystemMetrics(SM_REMOTESESSION));
        SystemParametersInfoW(SPI_SETUIEFFECTS, 0, (PVOID)1, SPIF_SENDCHANGE);
        effects = -1;
        SystemParametersInfoW(SPI_GETUIEFFECTS, 0, &effects, 0);
        printf("uieffects set=%d\n", effects);
    }
    printf("init hr=%08lx\n", BufferedPaintInit());
    printf("render-none window=%d\n", BufferedPaintRenderAnimation(window, target) != 0);
    printf("render-none null=%d\n", BufferedPaintRenderAnimation(NULL, NULL) != 0);
    printf("stop-none hr=%08lx\n", BufferedPaintStopAllAnimations(window));
    printf("stop-null hr=%08lx\n", BufferedPaintStopAllAnimations(NULL));
    printf("end-null update hr=%08lx\n", EndBufferedAnimation(NULL, TRUE));
    printf("end-null hr=%08lx\n", EndBufferedAnimation(NULL, FALSE));
    fflush(stdout);
    for (on = 0; on <= 1; on++) {
        char label[64];
        BOOL now = -1;
        BOOL ok = SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, (PVOID)(INT_PTR)on, SPIF_SENDCHANGE);
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &now, 0);
        printf("set animations=%d ok=%d now=%d\n", on, ok, now);
        pump(100);
#define CASE(name, hwnd, dc, r, duration, style, update, flags) \
        sprintf(label, "%s/%s", on ? "on" : "off", name);       \
        one(label, hwnd, dc, r, duration, style, update, flags)
        CASE("linear0", window, target, &rect, 0, 1, TRUE, 0);
        CASE("linear200", window, target, &rect, 200, 1, TRUE, 0);
        CASE("linear200-noupdate", window, target, &rect, 200, 1, FALSE, 0);
        CASE("linear0-noupdate", window, target, &rect, 0, 1, FALSE, 0);
        CASE("none200", window, target, &rect, 200, 0, TRUE, 0);
        CASE("cubic200", window, target, &rect, 200, 2, TRUE, 0);
        CASE("nullwnd", NULL, target, &rect, 200, 1, TRUE, 0);
        CASE("nulldc", window, NULL, &rect, 200, 1, TRUE, 0);
        CASE("emptyrect", window, target, &empty, 200, 1, TRUE, 0);
    }
    {
        BP_ANIMATIONPARAMS params = {sizeof params, 0, BPAS_LINEAR, 0};
        HDC from = (HDC)1, to = (HDC)1;
        HANIMATIONBUFFER h;
        __try {
            SetLastError(0);
            h = BeginBufferedAnimation(window, target, &rect, BPBF_COMPATIBLEBITMAP, NULL, NULL, &from, &to);
            printf("noparams h=%d from=%d to=%d error=%lu\n", h != NULL, from == (HDC)1 ? -1 : from != NULL,
                   to == (HDC)1 ? -1 : to != NULL, GetLastError());
            if (h) EndBufferedAnimation(h, FALSE);
        } __except (EXCEPTION_EXECUTE_HANDLER) { printf("noparams exception\n"); }
        fflush(stdout);
        __try {
            from = (HDC)1;
            SetLastError(0);
            params.cbSize = 4;
            h = BeginBufferedAnimation(window, target, &rect, BPBF_COMPATIBLEBITMAP, NULL, &params, &from, &to);
            printf("badsize h=%d error=%lu\n", h != NULL, GetLastError());
            if (h) EndBufferedAnimation(h, FALSE);
        } __except (EXCEPTION_EXECUTE_HANDLER) { printf("badsize exception\n"); }
        fflush(stdout);
        params.cbSize = sizeof params;
        __try {
            to = (HDC)1;
            SetLastError(0);
            h = BeginBufferedAnimation(window, target, &rect, BPBF_COMPATIBLEBITMAP, NULL, &params, NULL, &to);
            printf("nofrom h=%d to=%d error=%lu\n", h != NULL, to == (HDC)1 ? -1 : to != NULL, GetLastError());
            if (h) EndBufferedAnimation(h, FALSE);
        } __except (EXCEPTION_EXECUTE_HANDLER) { printf("nofrom exception\n"); }
        fflush(stdout);
        __try {
            from = (HDC)1;
            SetLastError(0);
            h = BeginBufferedAnimation(window, target, &rect, BPBF_COMPATIBLEBITMAP, NULL, &params, &from, NULL);
            printf("noto h=%d from=%d error=%lu\n", h != NULL, from == (HDC)1 ? -1 : from != NULL, GetLastError());
            if (h) EndBufferedAnimation(h, FALSE);
        } __except (EXCEPTION_EXECUTE_HANDLER) { printf("noto exception\n"); }
    }
    printf("uninit hr=%08lx\n", BufferedPaintUnInit());
    SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, (PVOID)(INT_PTR)animations, SPIF_SENDCHANGE);
}

/* ------------------------------------------- GetEffectiveRightsFromAcl */

static PSID user_sid;

static PSID sid_of(const char *text) {
    PSID sid = NULL;
    if (strcmp(text, "USER") == 0) return user_sid;
    if (!ConvertStringSidToSidA(text, &sid)) printf("bad sid %s\n", text);
    return sid;
}

/* An ACL of "kind:flags:mask:sid" entries separated by spaces (A allow,
 * D deny). */
static PACL acl_of(const char *entries) {
    PACL acl = (PACL)LocalAlloc(LPTR, 1024);
    const char *at = entries;
    int i;
    InitializeAcl(acl, 1024, ACL_REVISION);
    for (i = 0; i < 16 && *at; i++) {
        char kind, sid[96];
        unsigned flags, mask;
        int used = 0;
        if (sscanf(at, " %c:%x:%x:%95s%n", &kind, &flags, &mask, sid, &used) != 4) break;
        at += used;
        if (kind == 'A') AddAccessAllowedAceEx(acl, ACL_REVISION, flags, mask, sid_of(sid));
        else AddAccessDeniedAceEx(acl, ACL_REVISION, flags, mask, sid_of(sid));
    }
    return acl;
}

static void ask(const char *label, PACL acl, TRUSTEE_W *trustee) {
    ACCESS_MASK mask = 0xCCCCCCCC;
    __try {
        DWORD error = GetEffectiveRightsFromAclW(acl, trustee, &mask);
        printf("%s error=%lu mask=%08lx\n", label, error, mask);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s exception %08lx\n", label, GetExceptionCode());
    }
    fflush(stdout);
}

static void ask_sid(const char *entries, const char *who) {
    TRUSTEE_W trustee;
    char label[600];
    BuildTrusteeWithSidW(&trustee, sid_of(who));
    sprintf(label, "sid %s acl [%s]", who, entries);
    ask(label, acl_of(entries), &trustee);
}

static void ask_name(const char *entries, const wchar_t *who, const char *shown) {
    TRUSTEE_W trustee;
    char label[600];
    BuildTrusteeWithNameW(&trustee, (LPWSTR)who);
    sprintf(label, "name %s acl [%s]", shown, entries);
    ask(label, acl_of(entries), &trustee);
}

static void rights(void) {
    static const char *who[] = {"USER", "S-1-1-0", "S-1-5-11", "S-1-5-32-544", "S-1-5-32-545", "S-1-5-18", "S-1-5-19",
                                "S-1-5-32-546", "S-1-5-7", "S-1-5-4", "S-1-5-21-1-2-3-4444", "S-1-3-0", "S-1-3-4"};
    static const char *in[] = {"S-1-1-0", "S-1-5-11", "S-1-5-32-544", "S-1-5-32-545", "S-1-5-4", "S-1-5-2",
                               "S-1-2-0", "S-1-5-15", "S-1-5-113", "S-1-3-0", "S-1-3-4"};
    HANDLE token;
    BYTE buffer[512];
    DWORD size = 0;
    char *text = NULL;
    wchar_t name[256];
    DWORD length = 256;
    char entries[256];
    int i, j;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
    GetTokenInformation(token, TokenUser, buffer, sizeof buffer, &size);
    user_sid = ((TOKEN_USER *)buffer)->User.Sid;
    ConvertSidToStringSidA(user_sid, &text);
    printf("user is %s\n", strncmp(text, "S-1-5-21-", 9) == 0 ? "a local account" : text);
    GetUserNameW(name, &length);

    /* Which groups' entries count for which trustee. */
    for (i = 0; i < sizeof who / sizeof *who; i++) {
        for (j = 0; j < sizeof in / sizeof *in; j++) {
            sprintf(entries, "A:0:1:%s", in[j]);
            ask_sid(entries, who[i]);
        }
    }
    /* Order, denial, generic and special bits, inheritance flags. */
    ask_sid("", "USER");
    ask_sid("A:0:120089:USER", "USER");
    ask_sid("D:0:2:USER A:0:1f01ff:USER", "USER");
    ask_sid("A:0:1f01ff:USER D:0:2:USER", "USER");
    ask_sid("A:0:1:USER D:0:3:USER A:0:2:USER", "USER");
    ask_sid("D:0:2:S-1-1-0 A:0:3:USER", "USER");
    ask_sid("A:0:3:USER D:0:2:S-1-1-0", "USER");
    ask_sid("D:0:1f01ff:USER", "USER");
    ask_sid("A:0:3:S-1-1-0 A:0:4:S-1-5-32-545 A:0:8:USER", "USER");
    ask_sid("A:0:80000000:USER", "USER");
    ask_sid("A:0:40000000:USER", "USER");
    ask_sid("A:0:20000000:USER", "USER");
    ask_sid("A:0:10000000:USER", "USER");
    ask_sid("A:0:80000000:USER D:0:1:USER", "USER");
    ask_sid("D:0:80000000:USER A:0:1f01ff:USER", "USER");
    ask_sid("D:0:10000000:USER A:0:1f01ff:USER", "USER");
    ask_sid("A:0:02000000:USER", "USER");
    ask_sid("A:0:01000000:USER", "USER");
    ask_sid("A:0:ffffffff:USER", "USER");
    ask_sid("A:b:1:USER", "USER");
    ask_sid("A:3:1:USER", "USER");
    ask_sid("D:b:1:USER A:0:3:USER", "USER");
    ask_sid("A:0:1:S-1-3-4", "USER");
    ask_sid("A:0:1:USER D:0:1:S-1-3-4", "USER");
    ask_sid("A:0:3:S-1-1-0", "S-1-5-21-1-2-3-4444");
    ask_sid("A:0:3:S-1-5-21-1-2-3-4444", "S-1-5-21-1-2-3-4444");
    ask_sid("D:0:1:S-1-1-0 A:0:3:S-1-5-32-545", "S-1-5-32-545");

    /* Trustees by name, and bad arguments. */
    ask_name("A:0:1:USER", name, "<user>");
    ask_name("A:0:1:USER", L"CURRENT_USER", "CURRENT_USER");
    ask_name("A:0:1:S-1-1-0", L"Everyone", "Everyone");
    ask_name("A:0:1:S-1-1-0", L"everyone", "everyone");
    ask_name("A:0:1:S-1-5-32-544", L"Administrators", "Administrators");
    ask_name("A:0:1:S-1-1-0", L"no-such-account-2831", "no-such-account");
    ask_name("A:0:1:S-1-1-0", L"", "empty");
    {
        TRUSTEE_W trustee;
        TRUSTEE_A narrow;
        ACCESS_MASK mask = 0xCCCCCCCC;
        PACL acl = acl_of("A:0:5:USER");
        PACL bad = acl_of("A:0:5:USER");
        DWORD error;
        BuildTrusteeWithSidW(&trustee, user_sid);
        ask("null-acl", NULL, &trustee);
        ask("null-trustee", acl, NULL);
        bad->AclRevision = 9;
        ask("bad-revision", bad, &trustee);
        __try {
            error = GetEffectiveRightsFromAclW(acl, &trustee, NULL);
            printf("null-out error=%lu\n", error);
        } __except (EXCEPTION_EXECUTE_HANDLER) { printf("null-out exception\n"); }
        trustee.TrusteeType = TRUSTEE_IS_GROUP;
        ask("type-group", acl, &trustee);
        trustee.TrusteeForm = TRUSTEE_BAD_FORM;
        ask("bad-form", acl, &trustee);
        trustee.TrusteeForm = (TRUSTEE_FORM)9;
        ask("form-9", acl, &trustee);
        trustee.TrusteeForm = TRUSTEE_IS_SID;
        trustee.MultipleTrusteeOperation = TRUSTEE_IS_IMPERSONATE;
        trustee.pMultipleTrustee = &trustee;
        ask("multiple", acl, &trustee);
        trustee.pMultipleTrustee = NULL;
        trustee.MultipleTrusteeOperation = NO_MULTIPLE_TRUSTEE;
        trustee.ptstrName = NULL;
        ask("null-sid", acl, &trustee);
        BuildTrusteeWithSidA(&narrow, user_sid);
        error = GetEffectiveRightsFromAclA(acl, &narrow, &mask);
        printf("ansi-sid error=%lu mask=%08lx\n", error, mask);
        BuildTrusteeWithNameA(&narrow, "Everyone");
        mask = 0xCCCCCCCC;
        error = GetEffectiveRightsFromAclA(acl_of("A:0:5:S-1-1-0"), &narrow, &mask);
        printf("ansi-name error=%lu mask=%08lx\n", error, mask);
    }
}

/* Round 2: what counts as the canonical order, and the groups of an
 * ordinary local account (`account`, made by the workflow). */
static void order(const char *account) {
    static const char *lists[] = {
        "A:0:1:USER D:0:2:S-1-5-21-1-2-3-4444",
        "A:0:1:S-1-5-21-1-2-3-4444 D:0:2:USER",
        "A:0:1:USER D:10:2:USER",
        "A:10:1:USER D:10:2:USER",
        "D:10:2:USER A:10:3:USER",
        "A:10:3:USER D:0:1:USER",
        "A:10:3:USER A:0:4:USER",
        "D:10:2:USER D:0:1:USER",
        "D:10:2:USER A:0:7:USER",
        "A:b:1:USER D:0:2:USER",
        "A:0:1:USER D:b:2:USER",
        "A:0:80000000:USER D:0:2:S-1-1-0",
        "A:0:1:USER A:0:2:USER D:0:4:USER",
    };
    static const char *in[] = {"S-1-1-0", "S-1-5-11", "S-1-5-32-544", "S-1-5-32-545", "S-1-5-4", "S-1-5-2",
                               "S-1-2-0", "S-1-5-15", "S-1-5-113"};
    HANDLE token;
    BYTE buffer[512];
    DWORD size = 0;
    wchar_t name[64];
    char entries[256];
    int i, j;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
    GetTokenInformation(token, TokenUser, buffer, sizeof buffer, &size);
    user_sid = ((TOKEN_USER *)buffer)->User.Sid;
    for (i = 0; i < sizeof lists / sizeof *lists; i++) ask_sid(lists[i], "USER");
    MultiByteToWideChar(CP_ACP, 0, account, -1, name, 64);
    for (j = 0; j < sizeof in / sizeof *in; j++) {
        sprintf(entries, "A:0:1:%s", in[j]);
        ask_name(entries, name, "<ordinary>");
    }
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IOLBF, 4096);
    if (argc > 2 && strcmp(argv[1], "order") == 0) order(argv[2]);
    else if (argc > 1 && strcmp(argv[1], "anim") == 0) anim();
    else rights();
    fflush(stdout);
    return 0;
}
