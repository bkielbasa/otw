/* GdiplusStartup's contract (#1849): the input's versions, the output it
 * fills (or leaves) with and without SuppressBackgroundThread, what the
 * notification hooks it hands out return, NULL arguments, tokens, and the
 * flat API before start-up, between start-ups and after the last shutdown.
 * Through LoadLibrary and GetProcAddress, so plain C builds it.
 *
 *   cl /nologo /W3 /MT gdip1849.c
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>

typedef int Status;
typedef struct {
    UINT32 version;
    void *debug;
    BOOL suppress_thread;
    BOOL suppress_codecs;
    INT params; /* GdiplusStartupInputEx's StartupParameters */
} Input;
typedef Status(WINAPI *HookFn)(ULONG_PTR *token);
typedef void(WINAPI *UnhookFn)(ULONG_PTR token);
typedef struct {
    HookFn hook;
    UnhookFn unhook;
} Output;
typedef Status(WINAPI *StartupFn)(ULONG_PTR *, const Input *, Output *);
typedef void(WINAPI *ShutdownFn)(ULONG_PTR);
typedef Status(WINAPI *Scan0Fn)(INT, INT, INT, INT, BYTE *, void **);
typedef Status(WINAPI *DisposeFn)(void *);

static StartupFn startup;
static ShutdownFn gp_shutdown;
static HookFn export_hook;
static UnhookFn export_unhook;
static Scan0Fn scan0;
static DisposeFn dispose;

#define FILL ((ULONG_PTR)0x1111)

static const char *what(void *p) {
    if (p == NULL) return "null";
    if ((ULONG_PTR)p == FILL) return "untouched";
    if (p == (void *)export_hook) return "export-hook";
    if (p == (void *)export_unhook) return "export-unhook";
    return "other";
}

/* A bitmap made and thrown away: the flat API's status. */
static Status bitmap(void) {
    void *b = NULL;
    Status s = scan0(4, 4, 0, 0x26200A, NULL, &b);
    if (s == 0) dispose(b);
    return s;
}

static Input input(UINT32 version, BOOL suppress) {
    Input in = {0};
    in.version = version;
    in.suppress_thread = suppress;
    return in;
}

/* One start-up: its status, the token, the output's two fields. */
static ULONG_PTR start(const char *label, ULONG_PTR *tokenp, const Input *in, Output *out) {
    ULONG_PTR token = 0x5A5A;
    Status s = -1;
    Output o;
    o.hook = (HookFn)FILL;
    o.unhook = (UnhookFn)FILL;
    __try {
        s = startup(tokenp ? &token : NULL, in, out ? &o : NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s: exception 0x%08lx\n", label, GetExceptionCode());
        return 0;
    }
    printf("%s: status=%d token=%s", label, s, token == 0x5A5A ? "untouched" : token == 0 ? "zero" : "set");
    if (out) {
        printf(" hook=%s unhook=%s", what((void *)o.hook), what((void *)o.unhook));
        *out = o;
    }
    printf(" bitmap=%d\n", bitmap());
    if (tokenp) *tokenp = token;
    return s == 0 ? token : 0;
}

int main(void) {
    HMODULE dll = LoadLibraryA("gdiplus.dll");
    ULONG_PTR t1, t2, t3, hook_token, hook_token2;
    Output out;
    Input in;
    UINT32 v;
    Status s;
    printf("pointer=%d\n", (int)sizeof(void *));
    if (!dll) {
        printf("no gdiplus.dll\n");
        return 1;
    }
    startup = (StartupFn)GetProcAddress(dll, "GdiplusStartup");
    gp_shutdown = (ShutdownFn)GetProcAddress(dll, "GdiplusShutdown");
    export_hook = (HookFn)GetProcAddress(dll, "GdiplusNotificationHook");
    export_unhook = (UnhookFn)GetProcAddress(dll, "GdiplusNotificationUnhook");
    scan0 = (Scan0Fn)GetProcAddress(dll, "GdipCreateBitmapFromScan0");
    dispose = (DisposeFn)GetProcAddress(dll, "GdipDisposeImage");
    printf("exports: hook=%d unhook=%d\n", export_hook != NULL, export_unhook != NULL);

    printf("before: bitmap=%d\n", bitmap());

    /* Versions out of range, then a NULL input and a NULL token. */
    for (v = 0; v <= 5; v++) {
        char label[32];
        if (v >= 1 && v <= 3) continue;
        sprintf(label, "version%u", v);
        in = input(v, FALSE);
        start(label, &t1, &in, &out);
    }
    start("null-input", &t1, NULL, &out);
    in = input(1, FALSE);
    start("null-token", NULL, &in, &out);
    in = input(0, TRUE);
    start("version0-suppress-null-output", &t1, &in, NULL);

    /* SuppressBackgroundThread and a NULL output. */
    in = input(1, TRUE);
    start("suppress-null-output", &t1, &in, NULL);
    printf("after-null-output: bitmap=%d\n", bitmap());

    /* Each version, without and with suppress, shut down again. */
    for (v = 1; v <= 3; v++) {
        char label[32];
        sprintf(label, "v%u", v);
        in = input(v, FALSE);
        t1 = start(label, &t1, &in, &out);
        if (t1) gp_shutdown(t1);
        printf("%s-shut: bitmap=%d\n", label, bitmap());
        sprintf(label, "v%u-null-output", v);
        t1 = start(label, &t1, &in, NULL);
        if (t1) gp_shutdown(t1);
        sprintf(label, "v%u-suppress", v);
        in = input(v, TRUE);
        t1 = start(label, &t1, &in, &out);
        if (t1) {
            hook_token = 0x5A5A;
            s = out.hook(&hook_token);
            printf("%s-hook: status=%d token=%s bitmap=%d\n", label, s,
                   hook_token == 0x5A5A ? "untouched" : hook_token == 0 ? "zero" : "set", bitmap());
            out.unhook(hook_token);
            printf("%s-unhook: bitmap=%d\n", label, bitmap());
            gp_shutdown(t1);
        }
        printf("%s-shut: bitmap=%d\n", label, bitmap());
    }

    /* Two start-ups: their tokens, which gp_shutdown ends the library. */
    in = input(1, FALSE);
    t1 = start("first", &t1, &in, &out);
    t2 = start("second", &t2, &in, &out);
    printf("tokens: same=%d\n", t1 == t2);
    gp_shutdown(t1);
    printf("one-shut: bitmap=%d\n", bitmap());
    gp_shutdown(t2);
    printf("both-shut: bitmap=%d\n", bitmap());
    __try {
        gp_shutdown(t2);
        printf("shut-again: bitmap=%d\n", bitmap());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("shut-again: exception 0x%08lx\n", GetExceptionCode());
    }

    /* A suppressed start-up and a normal one together; the hook twice; a
     * NULL hook token; the exported hook without suppress. */
    in = input(1, TRUE);
    t1 = start("suppressed", &t1, &in, &out);
    hook_token = hook_token2 = 0x5A5A;
    s = out.hook(&hook_token);
    printf("hook1: status=%d token=%s\n", s, hook_token == 0x5A5A ? "untouched" : hook_token == 0 ? "zero" : "set");
    s = out.hook(&hook_token2);
    printf("hook2: status=%d token=%s same=%d\n", s, hook_token2 == 0x5A5A ? "untouched" : hook_token2 == 0 ? "zero" : "set",
           hook_token == hook_token2);
    __try {
        s = out.hook(NULL);
        printf("hook-null: status=%d\n", s);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("hook-null: exception 0x%08lx\n", GetExceptionCode());
    }
    out.unhook(hook_token2);
    out.unhook(hook_token);
    __try {
        out.unhook(0x1234);
        printf("unhook-wrong: returned\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("unhook-wrong: exception 0x%08lx\n", GetExceptionCode());
    }
    in = input(1, FALSE);
    t2 = start("normal-too", &t2, &in, &out);
    gp_shutdown(t2);
    printf("normal-shut: bitmap=%d\n", bitmap());
    gp_shutdown(t1);
    printf("suppressed-shut: bitmap=%d\n", bitmap());

    in = input(1, FALSE);
    t3 = start("plain", &t3, &in, NULL);
    hook_token = 0x5A5A;
    __try {
        s = export_hook(&hook_token);
        printf("export-hook-unsuppressed: status=%d token=%s\n", s, hook_token == 0x5A5A ? "untouched" : hook_token == 0 ? "zero" : "set");
        export_unhook(hook_token);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("export-hook-unsuppressed: exception 0x%08lx\n", GetExceptionCode());
    }
    gp_shutdown(t3);
    printf("end: bitmap=%d\n", bitmap());
    return 0;
}
