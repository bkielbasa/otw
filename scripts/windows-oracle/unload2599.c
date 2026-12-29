/* What FreeLibrary's last call does to a DLL, and what a process's end
 * does to those still loaded (#2599): each DLL (unload2599dll.c) says the
 * calls it gets. Each case runs in a process of its own, a copy of this
 * one, so that what one leaves loaded is not in the next.
 *
 *  top.dll   imports low.dll, then low2.dll; has a TLS callback
 *  cyca.dll, cycb.dll   import each other
 *  fwd.dll   forwards fwd_low to low.dll
 *  stat.dll  imported by this program
 *  v2.dll    top.dll built to answer 2, importing nothing
 *
 * cl /nologo /W3 /MT unload2599.c stat.lib */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <psapi.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "psapi.lib")

__declspec(dllimport) int stat_value(void);
typedef int (*Value)(void);
typedef LONG (NTAPI *Unload)(void *);

static void env(const char *name, const char *value) { SetEnvironmentVariableA(name, value); }

static HMODULE load(const char *name)
{
    char file[64];
    HMODULE module;
    sprintf(file, "%s.dll", name);
    printf("  load %s\n", name);
    SetLastError(1234);
    module = LoadLibraryA(file);
    printf("  load %s: %s, error %lu\n", name, module ? "ok" : "failed", GetLastError());
    return module;
}

static BOOL release(const char *name, HMODULE module)
{
    BOOL done;
    printf("  free %s\n", name);
    SetLastError(1234);
    done = FreeLibrary(module);
    printf("  free %s: %d, error %lu\n", name, done, GetLastError());
    return done;
}

/* What the program sees of a DLL that was at `base`. */
static void seen(const char *name, HMODULE base)
{
    char file[64], value[64], path[MAX_PATH];
    HMODULE list[256], found = NULL;
    MEMORY_BASIC_INFORMATION info;
    DWORD size = 0, i, named, told, told_error, function, function_error, address, address_error;
    int listed = 0;
    sprintf(file, "%s.dll", name);
    sprintf(value, "%s_value", name);
    named = GetModuleHandleA(file) != NULL;
    SetLastError(0);
    told = GetModuleFileNameA(base, path, MAX_PATH) != 0;
    told_error = GetLastError();
    SetLastError(0);
    function = GetProcAddress(base, value) != NULL;
    function_error = GetLastError();
    SetLastError(0);
    address = GetModuleHandleExA(6, (LPCSTR)((char *)base + 0x1000), &found);
    address_error = GetLastError();
    if (EnumProcessModules(GetCurrentProcess(), list, sizeof list, &size))
        for (i = 0; i < size / sizeof list[0] && i < 256; i++) listed |= list[i] == base;
    memset(&info, 0, sizeof info);
    VirtualQuery(base, &info, sizeof info);
    printf("  %s seen: named %lu, path %lu (%lu), function %lu (%lu), address %lu (%lu), listed %d, state %lx\n", name, named, told,
           told_error, function, function_error, address, address_error, listed, info.State);
}

static DWORD WINAPI nothing(void *unused) { return 0; }

static void thread(const char *what, LPTHREAD_START_ROUTINE start, void *parameter)
{
    DWORD code = 99;
    HANDLE handle;
    printf("  thread %s\n", what);
    handle = CreateThread(NULL, 0, start, parameter, 0, NULL);
    WaitForSingleObject(handle, 10000);
    GetExitCodeThread(handle, &code);
    printf("  thread %s: %lu\n", what, code);
    CloseHandle(handle);
}

static HANDLE go, ready;
static DWORD WINAPI waiter(void *unused)
{
    SetEvent(ready);
    WaitForSingleObject(go, 10000);
    return 0;
}

static void message(void)
{
    MSG m;
    __try {
        PostMessageA(NULL, WM_APP, 0, 0);
        while (PeekMessageA(&m, NULL, WM_APP, WM_APP, PM_REMOVE)) { }
        printf("  message read\n");
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("  message: exception %lx\n", GetExceptionCode());
    }
}

static void run(const char *name)
{
    HMODULE top, low, low2, a, b;
    if (!strcmp(name, "plain")) {
        env("detail", "1");
        top = load("top");
        low = GetModuleHandleA("low.dll");
        low2 = GetModuleHandleA("low2.dll");
        release("top", top);
        seen("top", top);
        seen("low", low);
        seen("low2", low2);
        release("top", top);
        top = load("top");
        release("top", top);
    } else if (!strcmp(name, "counts")) {
        top = load("top");
        load("top");
        release("top", top);
        seen("top", top);
        release("top", top);
        release("top", top);
    } else if (!strcmp(name, "shared")) {
        low = load("low");
        top = load("top");
        release("top", top);
        seen("low", low);
        release("low", low);
        top = load("top");
        low = load("low");
        release("low", low);
        seen("low", low);
        release("top", top);
        seen("low", low);
    } else if (!strcmp(name, "cycle")) {
        a = load("cyca");
        b = GetModuleHandleA("cycb.dll");
        release("cyca", a);
        seen("cycb", b);
        a = load("cyca");
        b = load("cycb");
        release("cyca", a);
        seen("cyca", a);
        release("cycb", b);
        seen("cyca", a);
        seen("cycb", b);
    } else if (!strcmp(name, "inner")) {
        env("inner_do", "i");
        a = load("inner");
        low = GetModuleHandleA("low.dll");
        release("inner", a);
        seen("low", low);
    } else if (!strcmp(name, "refuses")) {
        env("top_do", "f");
        load("top");
        printf("  low named %d\n", GetModuleHandleA("low.dll") != NULL);
    } else if (!strcmp(name, "refuses-inner")) {
        env("inner_do", "fi");
        load("inner");
        printf("  low named %d\n", GetModuleHandleA("low.dll") != NULL);
    } else if (!strcmp(name, "detach-false")) {
        env("low_do", "d");
        low = load("low");
        release("low", low);
        seen("low", low);
    } else if (!strcmp(name, "detach-loads")) {
        env("low_do", "s");
        low = load("low");
        release("low", low);
        seen("low", low);
        env("low_do", "");
        release("low", low);
    } else if (!strcmp(name, "detach-frees")) {
        env("low_do", "S");
        low = load("low");
        release("low", low);
        seen("low", low);
    } else if (!strcmp(name, "pinned")) {
        top = load("top");
        GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_PIN, "top.dll", &a);
        release("top", top);
        release("top", top);
        seen("top", top);
        seen("low", GetModuleHandleA("low.dll"));
    } else if (!strcmp(name, "imported")) {
        a = GetModuleHandleA("stat.dll");
        release("stat", a);
        release("stat", a);
        seen("stat", a);
    } else if (!strcmp(name, "handles")) {
        release("null", NULL);
        release("nonsense", (HMODULE)0x12340000);
        release("program", GetModuleHandleA(NULL));
        printf("  LdrUnloadDll nonsense: %lx\n", ((Unload)GetProcAddress(GetModuleHandleA("ntdll.dll"), "LdrUnloadDll"))((void *)0x12340000));
        low = load("low");
        FreeLibrary(low);
        printf("  LdrUnloadDll freed: %lx\n", ((Unload)GetProcAddress(GetModuleHandleA("ntdll.dll"), "LdrUnloadDll"))(low));
    } else if (!strcmp(name, "exit")) {
        load("low2");
        load("top");
        load("inner");
    } else if (!strcmp(name, "exit-freed")) {
        low = load("low");
        load("low2");
        release("low", low);
    } else if (!strcmp(name, "exit-frees")) {
        env("inner_do", "I");
        load("inner");
    } else if (!strcmp(name, "terminate")) {
        load("low");
        printf("  TerminateProcess\n");
        TerminateProcess(GetCurrentProcess(), 3);
    } else if (!strcmp(name, "exit-thread")) {
        low2 = load("low2");
        a = load("low");
        thread("leaves", (LPTHREAD_START_ROUTINE)GetProcAddress(a, "leave"), a);
        seen("low", a);
        thread("after", nothing, NULL);
    } else if (!strcmp(name, "threads")) {
        HANDLE handle;
        ready = CreateEventA(NULL, FALSE, FALSE, NULL);
        go = CreateEventA(NULL, FALSE, FALSE, NULL);
        handle = CreateThread(NULL, 0, waiter, NULL, 0, NULL);
        WaitForSingleObject(ready, 10000);
        env("low_do", "q");
        low = load("low");
        top = load("top");
        thread("while loaded", nothing, NULL);
        SetEvent(go);
        WaitForSingleObject(handle, 10000);
        printf("  the earlier thread ended\n");
        release("top", top);
        thread("after", nothing, NULL);
    } else if (!strcmp(name, "replaced")) {
        top = load("low2");
        printf("  value %d\n", ((Value)GetProcAddress(top, "low2_value"))());
        release("low2", top);
        printf("  copied over: %d\n", CopyFileA("v2.dll", "low2.dll", FALSE));
        a = load("low2");
        printf("  value %d\n", ((Value)GetProcAddress(a, "low2_value"))());
    } else if (!strcmp(name, "forward")) {
        a = load("fwd");
        printf("  low named %d\n", GetModuleHandleA("low.dll") != NULL);
        printf("  function %d\n", GetProcAddress(a, "fwd_low") != NULL);
        low = GetModuleHandleA("low.dll");
        printf("  low named %d\n", low != NULL);
        release("fwd", a);
        printf("  low named %d\n", GetModuleHandleA("low.dll") != NULL);
    } else if (!strcmp(name, "data")) {
        int i;
        for (i = 0; i < 3; i++) {
            top = load("top");
            printf("  thread data %d\n", ((Value)GetProcAddress(top, "data"))());
            release("top", top);
        }
    } else if (!strcmp(name, "class")) {
        WNDCLASSA class;
        HWND hwnd;
        low = load("low");
        memset(&class, 0, sizeof class);
        class.lpfnWndProc = (WNDPROC)GetProcAddress(low, "window");
        class.hInstance = low;
        class.lpszClassName = "Unload2599";
        printf("  registered %d\n", RegisterClassA(&class) != 0);
        class.lpszClassName = "Unload2599Used";
        printf("  registered %d\n", RegisterClassA(&class) != 0);
        hwnd = CreateWindowA("Unload2599Used", "", WS_POPUP, 0, 0, 10, 10, NULL, NULL, low, NULL);
        printf("  window %d\n", hwnd != NULL);
        release("low", low);
        printf("  class found %d, error %lu\n", GetClassInfoA(low, "Unload2599", &class) != 0, GetLastError());
        printf("  window there %d\n", IsWindow(hwnd));
    } else if (!strcmp(name, "hook") || !strcmp(name, "hook-used")) {
        HHOOK hook;
        low = load("low");
        hook = SetWindowsHookExA(WH_GETMESSAGE, (HOOKPROC)GetProcAddress(low, "procedure"), low, GetCurrentThreadId());
        printf("  hook %d\n", hook != NULL);
        if (!strcmp(name, "hook-used")) message();
        release("low", low);
        seen("low", low);
        message();
        printf("  unhooked %d\n", UnhookWindowsHookEx(hook));
        message();
        seen("low", low);
    }
}

static const char *cases[] = { "plain", "counts", "shared", "cycle", "inner", "refuses", "refuses-inner", "detach-false", "detach-loads",
                               "detach-frees", "pinned", "imported", "handles", "exit", "exit-freed", "exit-frees", "terminate",
                               "exit-thread", "threads", "replaced", "forward", "data", "class", "hook", "hook-used" };

int main(int argc, char **argv)
{
    char id[16];
    int i;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1) {
        sprintf(id, "%lu", GetCurrentThreadId());
        env("first", id);
        if (stat_value() != 1) return 9;
        run(argv[1]);
        printf("  end\n");
        return 0;
    }
    /* (stat.dll speaks for the parent as well: not to its output.) */
    for (i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        char line[MAX_PATH + 40], self[MAX_PATH];
        STARTUPINFOA start;
        PROCESS_INFORMATION process;
        DWORD code = 0;
        GetModuleFileNameA(NULL, self, MAX_PATH);
        printf("%s\n", cases[i]);
        sprintf(line, "\"%s\" %s", self, cases[i]);
        memset(&start, 0, sizeof start);
        start.cb = sizeof start;
        if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &start, &process)) return 8;
        if (WaitForSingleObject(process.hProcess, 60000)) TerminateProcess(process.hProcess, 77);
        GetExitCodeProcess(process.hProcess, &code);
        printf("  exit code %lx\n", code);
        CloseHandle(process.hProcess);
        CloseHandle(process.hThread);
    }
    return 0;
}
