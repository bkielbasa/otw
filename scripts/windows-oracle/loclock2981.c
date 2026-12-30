/* _lock_locales and _unlock_locales of ucrtbase.dll (#2981): whom they keep
 * out, whether they count, and which calls of another thread wait while one
 * thread is between them.
 *
 * cl /nologo /W3 /MT loclock2981.c ; loclock2981
 */
#include <windows.h>
#include <locale.h>
#include <stdio.h>
#include <stdlib.h>

typedef void(__cdecl *lockfn)(void);
static lockfn lock_locales, unlock_locales;
static HMODULE crt;
static HANDLE held, let_go;
static int times_in, times_out;

/* Has the lock `times_in` times, gives it back `times_out` times, and stays
 * until told. */
static DWORD WINAPI holder(void *unused)
{
    int i;
    for (i = 0; i < times_in; i++)
        lock_locales();
    for (i = 0; i < times_out; i++)
        unlock_locales();
    SetEvent(held);
    WaitForSingleObject(let_go, INFINITE);
    for (i = times_out; i < times_in; i++)
        unlock_locales();
    return 0;
}

#define FN(name) ((void *)GetProcAddress(crt, name))
static int which;
static char text[64] = "1.5";
static const char *names[] = {
    "_lock_locales", "setlocale(LC_ALL,NULL)", "setlocale(LC_ALL,\"C\")", "_wsetlocale(LC_ALL,L\"C\")", "_create_locale", "_get_current_locale",
    "_configthreadlocale(0)", "localeconv", "strtod", "tolower", "isspace", "fgetc", "malloc",
};
#define COUNT (sizeof names / sizeof names[0])

static HANDLE ready, go, returned;

static void make_the_call(void);

/* A thread the runtime knows already (its start and its end with the DLL
 * loaded take the lock themselves: `returned` is set before its end):
 * makes the call once, and again when told. */
static DWORD WINAPI caller(void *known)
{
    if (known) {
        make_the_call();
        SetEvent(ready);
        WaitForSingleObject(go, INFINITE);
    }
    make_the_call();
    SetEvent(returned);
    return 0;
}

static void make_the_call(void)
{
    char *end;
    switch (which) {
    case 0: lock_locales(); unlock_locales(); break;
    case 1: ((char *(__cdecl *)(int, const char *))FN("setlocale"))(LC_ALL, NULL); break;
    case 2: ((char *(__cdecl *)(int, const char *))FN("setlocale"))(LC_ALL, "C"); break;
    case 3: ((wchar_t *(__cdecl *)(int, const wchar_t *))FN("_wsetlocale"))(LC_ALL, L"C"); break;
    case 4: ((void *(__cdecl *)(int, const char *))FN("_create_locale"))(LC_ALL, "C"); break;
    case 5: ((void *(__cdecl *)(void))FN("_get_current_locale"))(); break;
    case 6: ((int(__cdecl *)(int))FN("_configthreadlocale"))(0); break;
    case 7: ((void *(__cdecl *)(void))FN("localeconv"))(); break;
    case 8: ((double(__cdecl *)(const char *, char **))FN("strtod"))(text, &end); break;
    case 9: ((int(__cdecl *)(int))FN("tolower"))('A'); break;
    case 10: ((int(__cdecl *)(int))FN("isspace"))(' '); break;
    case 11: {
        void *file = ((void *(__cdecl *)(const char *, const char *))FN("fopen"))("loclock2981.c", "rb");
        ((int(__cdecl *)(void *))FN("fgetc"))(file);
        break;
    }
    case 12: ((void *(__cdecl *)(size_t))FN("malloc"))(16); break;
    }
}

/* Whether call `call` of another thread ends while a holder that went in
 * `in` times and out `out` times stays; and whether it ends after it. */
static void run(int known, int call, int in, int out)
{
    HANDLE threads[2];
    DWORD during, ended, after;
    which = call;
    times_in = in;
    times_out = out;
    held = CreateEventA(NULL, FALSE, FALSE, NULL);
    let_go = CreateEventA(NULL, FALSE, FALSE, NULL);
    ready = CreateEventA(NULL, FALSE, FALSE, NULL);
    go = CreateEventA(NULL, FALSE, FALSE, NULL);
    returned = CreateEventA(NULL, FALSE, FALSE, NULL);
    if (known) {
        threads[1] = CreateThread(NULL, 0, caller, &which, 0, NULL);
        WaitForSingleObject(ready, 5000);
    }
    threads[0] = CreateThread(NULL, 0, holder, NULL, 0, NULL);
    WaitForSingleObject(held, 5000);
    if (known)
        SetEvent(go);
    else
        threads[1] = CreateThread(NULL, 0, caller, NULL, 0, NULL);
    during = WaitForSingleObject(returned, 500);
    ended = WaitForSingleObject(threads[1], 200);
    SetEvent(let_go);
    after = WaitForSingleObject(threads[1], 5000);
    printf("%s thread, in %d out %d: %s %s, its end %s, then %s\n", known ? "known" : "new", in, out, names[call], during == WAIT_OBJECT_0 ? "goes on" : "waits",
           ended == WAIT_OBJECT_0 ? "goes on" : "waits", after == WAIT_OBJECT_0 ? "ends" : "still waits");
    fflush(stdout);
    WaitForSingleObject(threads[0], 5000);
}

int main(void)
{
    int call;
    crt = LoadLibraryA("ucrtbase.dll");
    lock_locales = (lockfn)FN("_lock_locales");
    unlock_locales = (lockfn)FN("_unlock_locales");
    if (!lock_locales || !unlock_locales)
        return printf("no _lock_locales\n"), 1;
    SetLastError(77);
    lock_locales();
    unlock_locales();
    printf("last error after both: %lu\n", GetLastError());
    /* Each call once before, so that nothing waits for what it does the
     * first time only. */
    for (call = 0; call < (int)COUNT; call++) {
        which = call;
        make_the_call();
    }
    for (call = 0; call < (int)COUNT; call++)
        run(1, call, 1, 0);
    run(1, 0, 1, 1); /* given back */
    run(1, 0, 2, 1); /* counted */
    run(1, 0, 2, 2);
    run(0, 12, 1, 0); /* a thread that starts meanwhile */
    fflush(stdout);
    ExitProcess(0);
}
