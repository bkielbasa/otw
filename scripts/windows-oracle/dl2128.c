/* dl2128: ResolveDelayLoadedAPI / LdrResolveDelayLoadedAPI and their
 * failure hooks, DelayLoadFailureHook, QueryOptionalDelayLoadedAPI (#2128).
 *
 * The delay-load descriptors are made up in this program's own data (their
 * RVAs from its base), so each case names the DLL and the import it wants.
 * Addresses are not printed: only how they compare (same / null / other).
 *
 * Build: cl /nologo /W3 dl2128.c version.lib delayimp.lib /link /DELAYLOAD:version.dll
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef struct {
    DWORD Attributes, DllNameRVA, ModuleHandleRVA, ImportAddressTableRVA, ImportNameTableRVA,
        BoundImportAddressTableRVA, UnloadInformationTableRVA, TimeDateStamp;
} DESC;

typedef struct {
    BOOL ImportDescribedByName;
    union { DWORD Ordinal; LPCSTR Name; } Description;
} API_DESC;

typedef struct {
    ULONG Size;
    const void *DelayloadDescriptor;
    void *ThunkAddress;
    LPCSTR TargetDllName;
    API_DESC TargetApiDescriptor;
    PVOID TargetModuleBase;
    PVOID Unused;
    ULONG LastError;
} INFO;

typedef PVOID (WINAPI *DLL_HOOK)(ULONG reason, INFO *info);
typedef PVOID (WINAPI *SYS_HOOK)(LPCSTR dll, LPCSTR proc);
typedef PVOID (WINAPI *RESOLVE)(PVOID base, const DESC *desc, DLL_HOOK dll_hook, SYS_HOOK sys_hook, ULONG_PTR *thunk, ULONG flags);
typedef BOOL (WINAPI *QUERY)(HMODULE parent, LPCSTR dll, LPCSTR proc, DWORD reserved);
typedef NTSTATUS (WINAPI *LDR_QUERY)(HMODULE parent, LPCSTR dll, LPCSTR proc, PVOID *address);

/* One made-up import: a descriptor, a module handle, two slots and their
 * names, and a hint/name entry. */
typedef struct {
    DESC desc;
    HMODULE handle;
    ULONG_PTR iat[3];
    ULONG_PTR names[3];
    char dll[64];
    WORD hint;
    char name[64];
    WORD hint2;
    char name2[64];
} CASE;

static CASE cases[16];
static char *base;

static DWORD rva(const void *p) { return (DWORD)((const char *)p - base); }

/* What a delay-load slot holds before it is bound: an address in the
 * image (the compiler's load thunk). Round 1 put 0x2128A there, outside
 * the image: every call returned it untouched. */
static void pending(void) {}
#define PENDING ((ULONG_PTR)(void *)pending)

/* slot 0: `proc` (by name; an ordinal when `ordinal`), slot 1: "Sleep". */
static CASE *make(int n, const char *dll, const char *proc, WORD ordinal, DWORD attributes) {
    CASE *c = &cases[n];
    memset(c, 0, sizeof *c);
    strcpy(c->dll, dll);
    c->desc.Attributes = attributes;
    c->desc.DllNameRVA = rva(c->dll);
    c->desc.ModuleHandleRVA = rva(&c->handle);
    c->desc.ImportAddressTableRVA = rva(c->iat);
    c->desc.ImportNameTableRVA = rva(c->names);
    if (ordinal) {
        c->names[0] = IMAGE_ORDINAL_FLAG | ordinal;
    } else {
        strcpy(c->name, proc);
        c->names[0] = rva(&c->hint);
    }
    strcpy(c->name2, "Sleep");
    c->names[1] = rva(&c->hint2);
    c->iat[0] = PENDING;
    c->iat[1] = PENDING;
    return c;
}

static int dll_calls, sys_calls;
static ULONG dll_reason;
static INFO dll_info;
static ULONG dll_info_size_seen;
static LPCSTR sys_dll, sys_proc;
static PVOID dll_answer, sys_answer;
static DWORD error_in_hook;

static PVOID WINAPI dll_hook(ULONG reason, INFO *info) {
    dll_calls++;
    dll_reason = reason;
    dll_info = *info;
    dll_info_size_seen = info->Size;
    error_in_hook = GetLastError();
    return dll_answer;
}

static PVOID WINAPI sys_hook(LPCSTR dll, LPCSTR proc) {
    sys_calls++;
    sys_dll = dll;
    sys_proc = proc;
    error_in_hook = GetLastError();
    return sys_answer;
}

static const char *cmp(const void *a, const void *b) {
    if (a == b) return "same";
    if (!a) return "null";
    return "other";
}

static void say_ptr(const char *what, const void *p, CASE *c, const void *expected) {
    if (!p) { printf(" %s=null", what); return; }
    if (p == expected) { printf(" %s=expected", what); return; }
    if (p == (void *)0x2128D) { printf(" %s=dllhook-answer", what); return; }
    if (p == (void *)0x2128E) { printf(" %s=syshook-answer", what); return; }
    if (p == (void *)PENDING) { printf(" %s=slot-before", what); return; }
    if (p == (void *)0x2128A) { printf(" %s=outside-value", what); return; }
    if (c && p == c->dll) { printf(" %s=descriptor-dll-name", what); return; }
    if (c && p == c->name) { printf(" %s=descriptor-proc-name", what); return; }
    if (c && p == (void *)&c->hint) { printf(" %s=descriptor-hint", what); return; }
    if ((ULONG_PTR)p < 0x10000) { printf(" %s=#%lu", what, (unsigned long)(ULONG_PTR)p); return; }
    printf(" %s=other", what);
}

static void run(const char *label, RESOLVE resolve, CASE *c, int slot, int with_dll_hook, int with_sys_hook,
                const void *expected, ULONG flags) {
    PVOID result = NULL;
    DWORD code = 0;
    HMODULE before = c->handle;
    dll_calls = sys_calls = 0;
    memset(&dll_info, 0, sizeof dll_info);
    sys_dll = sys_proc = NULL;
    SetLastError(0xDEAD);
    __try {
        result = resolve(base, &c->desc, with_dll_hook ? dll_hook : NULL, with_sys_hook ? sys_hook : NULL, &c->iat[slot], flags);
    } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
        result = NULL;
    }
    printf("%s:", label);
    if (code) printf(" exception=%08lx", code);
    say_ptr("ret", result, c, expected);
    printf(" err=%lu", GetLastError());
    say_ptr("slot", (void *)c->iat[slot], c, expected);
    say_ptr("other-slot", (void *)c->iat[1 - slot], c, NULL);
    {
        HMODULE wanted = GetModuleHandleA(c->dll);
        if (!c->handle) printf(" handle=null");
        else if (c->handle == before) printf(" handle=unchanged");
        else if (c->handle == wanted) printf(" handle=the-dll");
        else printf(" handle=other");
    }
    printf(" dllhook=%d", dll_calls);
    if (dll_calls) {
        printf(" reason=%lu size=%lu(of %u)", dll_reason, dll_info_size_seen, (unsigned)sizeof(INFO));
        printf(" desc=%s thunk=%s", cmp(dll_info.DelayloadDescriptor, &c->desc), cmp(dll_info.ThunkAddress, &c->iat[slot]));
        say_ptr("target", dll_info.TargetDllName, c, NULL);
        printf(" byname=%d", dll_info.TargetApiDescriptor.ImportDescribedByName);
        say_ptr("desc-name", dll_info.TargetApiDescriptor.Description.Name, c, NULL);
        printf(" module=%s", !dll_info.TargetModuleBase ? "null" : dll_info.TargetModuleBase == c->handle ? "the-handle" : "other");
        say_ptr("unused", dll_info.Unused, c, NULL);
        printf(" lasterror=%08lx errinhook=%lu", dll_info.LastError, error_in_hook);
    }
    printf(" syshook=%d", sys_calls);
    if (sys_calls) {
        say_ptr("dll", sys_dll, c, NULL);
        say_ptr("proc", sys_proc, c, NULL);
        printf(" errinhook=%lu", error_in_hook);
    }
    printf("\n");
}

static void exported(const char *dll, const char *name) {
    HMODULE module = LoadLibraryA(dll);
    FARPROC p = module ? GetProcAddress(module, name) : NULL;
    char host[MAX_PATH] = "";
    HMODULE in = NULL;
    if (p && GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)p, &in)) {
        GetModuleFileNameA(in, host, MAX_PATH);
    }
    printf("export %s!%s: %s %s\n", dll, name, module ? (p ? "present in" : "absent") : "no-dll", strrchr(host, '\\') ? strrchr(host, '\\') + 1 : "");
}

int main(int argc, char **argv) {
    const char *child = argc > 1 ? argv[1] : NULL;
    HMODULE k32 = GetModuleHandleA("kernel32.dll"), kb = GetModuleHandleA("kernelbase.dll"), nt = GetModuleHandleA("ntdll.dll");
    RESOLVE k32_resolve = (RESOLVE)GetProcAddress(k32, "ResolveDelayLoadedAPI");
    RESOLVE kb_resolve = (RESOLVE)GetProcAddress(kb, "ResolveDelayLoadedAPI");
    RESOLVE ldr_resolve = (RESOLVE)GetProcAddress(nt, "LdrResolveDelayLoadedAPI");
    RESOLVE resolve = kb_resolve ? kb_resolve : k32_resolve;
    const char *names[] = {"ResolveDelayLoadedAPI", "DelayLoadFailureHook", "QueryOptionalDelayLoadedAPI", "LdrResolveDelayLoadedAPI",
                           "LdrQueryOptionalDelayLoadedAPI"};
    const char *dlls[] = {"kernel32.dll", "kernelbase.dll", "ntdll.dll", "api-ms-win-core-delayload-l1-1-0.dll",
                          "api-ms-win-core-delayload-l1-1-1.dll", "api-ms-win-core-libraryloader-l1-2-0.dll"};
    int i, j;
    base = (char *)GetModuleHandleA(NULL);
    setvbuf(stdout, NULL, _IONBF, 0);
    if (child) goto children;
    printf("dl2128 %s\n", sizeof(void *) == 8 ? "x64" : "x86");
    for (i = 0; i < 6; i++)
        for (j = 0; j < 5; j++) exported(dlls[i], names[j]);
    printf("k32-is-kb=%s ldr-is-kb=%s\n", cmp(k32_resolve, kb_resolve), cmp(ldr_resolve, kb_resolve));
    if (!resolve) return 1;

    /* By name: version.dll (not loaded yet). */
    {
        CASE *c = make(0, "version.dll", "GetFileVersionInfoSizeW", 0, 1);
        HMODULE was = GetModuleHandleA("version.dll");
        run("byname", resolve, c, 0, 1, 1, NULL, 0);
        printf("byname: was-loaded=%d expected=%s\n", was != NULL,
               cmp((void *)c->iat[0], GetProcAddress(GetModuleHandleA("version.dll"), "GetFileVersionInfoSizeW")));
        /* Again: the handle is there, nothing loaded. */
        c->iat[0] = PENDING;
        run("byname-again", resolve, c, 0, 1, 1, GetProcAddress(GetModuleHandleA("version.dll"), "GetFileVersionInfoSizeW"), 0);
        /* The second slot ("Sleep": version.dll has none). */
        run("second-slot", resolve, c, 1, 1, 1, NULL, 0);
        /* A slot holding an address outside the image (bound already). */
        c->iat[0] = 0x2128A;
        run("outside", resolve, c, 0, 1, 1, NULL, 0);
        /* The handle there, a slot inside the image but not the thunk. */
        c->iat[0] = (ULONG_PTR)&c->hint;
        run("inside-other", resolve, c, 0, 1, 1, GetProcAddress(GetModuleHandleA("version.dll"), "GetFileVersionInfoSizeW"), 0);
    }
    /* ntdll's, kernel32's: the same. */
    {
        CASE *c = make(1, "shlwapi.dll", "PathFindFileNameA", 0, 1);
        run("ldr-byname", ldr_resolve, c, 0, 1, 1, NULL, 0);
        printf("ldr-byname: expected=%s\n", cmp((void *)c->iat[0], GetProcAddress(GetModuleHandleA("shlwapi.dll"), "PathFindFileNameA")));
        c = make(2, "shlwapi.dll", "PathFindExtensionA", 0, 1);
        run("k32-byname", k32_resolve, c, 0, 1, 1, NULL, 0);
        printf("k32-byname: expected=%s\n", cmp((void *)c->iat[0], GetProcAddress(GetModuleHandleA("shlwapi.dll"), "PathFindExtensionA")));
    }
    /* By ordinal: ws2_32 #3 (closesocket). */
    {
        CASE *c = make(3, "ws2_32.dll", NULL, 3, 1);
        run("ordinal", resolve, c, 0, 1, 1, NULL, 0);
        printf("ordinal: expected=%s byname=%s\n", cmp((void *)c->iat[0], GetProcAddress(GetModuleHandleA("ws2_32.dll"), MAKEINTRESOURCEA(3))),
               cmp((void *)c->iat[0], GetProcAddress(GetModuleHandleA("ws2_32.dll"), "closesocket")));
    }
    /* A forwarder: kernel32!HeapAlloc. */
    {
        CASE *c = make(4, "kernel32.dll", "HeapAlloc", 0, 1);
        run("forwarder", resolve, c, 0, 1, 1, GetProcAddress(k32, "HeapAlloc"), 0);
    }
    /* An API set name. */
    {
        CASE *c = make(5, "api-ms-win-core-synch-l1-2-0.dll", "Sleep", 0, 1);
        run("apiset", resolve, c, 0, 1, 1, GetProcAddress(kb, "Sleep"), 0);
    }
    /* Missing DLL / function, with each hook and without. */
    dll_answer = (PVOID)0x2128D;
    sys_answer = (PVOID)0x2128E;
    run("nodll-both", resolve, make(6, "nosuch2128.dll", "Foo2128", 0, 1), 0, 1, 1, NULL, 0);
    run("nodll-sys", resolve, make(7, "nosuch2128.dll", "Foo2128", 0, 1), 0, 0, 1, NULL, 0);
    run("nodll-sys-ordinal", resolve, make(8, "nosuch2128.dll", NULL, 77, 1), 0, 0, 1, NULL, 0);
    run("nofunc-both", resolve, make(9, "version.dll", "Foo2128", 0, 1), 0, 1, 1, NULL, 0);
    run("nofunc-sys", resolve, make(10, "version.dll", "Foo2128", 0, 1), 0, 0, 1, NULL, 0);
    run("noord-both", resolve, make(11, "version.dll", NULL, 999, 1), 0, 1, 1, NULL, 0);
    dll_answer = NULL;
    run("nofunc-dllhook-null", resolve, make(12, "version.dll", "Foo2128", 0, 1), 0, 1, 1, NULL, 0);
    dll_answer = (PVOID)0x2128D;
    /* The old form (Attributes 0) with RVAs; and flags. */
    run("attributes0", resolve, make(14, "version.dll", "GetFileVersionInfoW", 0, 0), 0, 1, 1,
        GetProcAddress(GetModuleHandleA("version.dll"), "GetFileVersionInfoW"), 0);
    run("flags1", resolve, make(15, "version.dll", "VerQueryValueW", 0, 1), 0, 1, 1,
        GetProcAddress(GetModuleHandleA("version.dll"), "VerQueryValueW"), 1);
    /* A handle already there: the DLL's name is not looked at. */
    {
        CASE *c = make(6, "nosuch2128.dll", "Sleep", 0, 1);
        c->handle = k32;
        run("handle-given", resolve, c, 0, 1, 1, GetProcAddress(k32, "Sleep"), 0);
    }

    /* Round 3: an ordinal missing, the system hook and a dll hook giving
     * NULL (round 2: the dll hook's answer was written in the slot). */
    run("noord-sys", resolve, make(11, "version.dll", NULL, 999, 1), 0, 0, 1, NULL, 0);
    dll_answer = NULL;
    run("noord-dllhook-null", resolve, make(11, "version.dll", NULL, 999, 1), 0, 1, 1, NULL, 0);
    dll_answer = (PVOID)0x2128D;
    run("nodll-ordinal-both", resolve, make(8, "nosuch2128.dll", NULL, 77, 1), 0, 1, 1, NULL, 0);
    /* Round 2's process ended in DelayLoadFailureHook (exit code 1285):
     * it and the calls without hooks run in a child of their own. */
    if (child == NULL) {
        for (i = 0; i < 4; i++) {
            const char *modes[] = {"hook-nodll", "hook-nofunc", "none-nofunc", "none-nodll"};
            char line[MAX_PATH + 32];
            STARTUPINFOA si = {sizeof si};
            PROCESS_INFORMATION pi;
            DWORD exit_code = 0;
            char me[MAX_PATH];
            GetModuleFileNameA(NULL, me, MAX_PATH);
            sprintf(line, "\"%s\" %s", me, modes[i]);
            if (CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
                WaitForSingleObject(pi.hProcess, INFINITE);
                GetExitCodeProcess(pi.hProcess, &exit_code);
                printf("child %s: exit=%lu (%08lx)\n", modes[i], exit_code, exit_code);
            }
        }
    }
children:
    if (child && !strcmp(child, "none-nofunc"))
        run("nofunc-none", resolve, make(13, "version.dll", "Foo2128", 0, 1), 0, 0, 0, NULL, 0);
    if (child && !strcmp(child, "none-nodll"))
        run("nodll-none", resolve, make(12, "nosuch2128.dll", "Foo2128", 0, 1), 0, 0, 0, NULL, 0);
    /* DelayLoadFailureHook. */
    if (child && !strncmp(child, "hook-", 5)) {
        typedef FARPROC (WINAPI *HOOK)(LPCSTR, LPCSTR);
        HOOK hook = (HOOK)GetProcAddress(kb ? kb : k32, "DelayLoadFailureHook");
        int nodll = !strcmp(child, "hook-nodll");
        printf("%s: calling\n", child);
        if (hook && !nodll) {
            FARPROC stub;
            SetLastError(0xDEAD);
            stub = hook("version.dll", "Bar2128");
            printf("failurehook version.dll!Bar2128: ret=%s err=%lu\n", stub ? "nonnull" : "null", GetLastError());
        }
        if (hook && nodll) {
            FARPROC stub, stub2, stub3;
            DWORD code = 0;
            ULONG_PTR value = 0;
            SetLastError(0xDEAD);
            stub = hook("nosuch2128.dll", "Foo2128");
            printf("failurehook: ret=%s err=%lu", stub ? "nonnull" : "null", GetLastError());
            stub2 = hook("version.dll", "Bar2128");
            stub3 = hook("nosuch2128.dll", (LPCSTR)7);
            printf(" same-for-others=%s/%s", cmp(stub2, stub), cmp(stub3, stub));
            if (stub) {
                char host[MAX_PATH] = "";
                HMODULE in = NULL;
                if (GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)stub, &in))
                    GetModuleFileNameA(in, host, MAX_PATH);
                printf(" in=%s", strrchr(host, '\\') ? strrchr(host, '\\') + 1 : "?");
                SetLastError(0xDEAD);
                __try {
                    value = ((ULONG_PTR(WINAPI *)(void))stub)();
                } __except (code = GetExceptionCode(), EXCEPTION_EXECUTE_HANDLER) {
                }
                printf(" called: exception=%08lx value=%lu err=%lu", code, (unsigned long)value, GetLastError());
            }
            printf("\n");
        }
    }

    /* QueryOptionalDelayLoadedAPI: this program delay-loads version.dll. */
    if (child == NULL) {
        QUERY query = (QUERY)GetProcAddress(kb ? kb : k32, "QueryOptionalDelayLoadedAPI");
        LDR_QUERY ldr_query = (LDR_QUERY)GetProcAddress(nt, "LdrQueryOptionalDelayLoadedAPI");
        HMODULE me = GetModuleHandleA(NULL);
        const char *procs[] = {"GetFileVersionInfoSizeA", "GetFileVersionInfoA", "Foo2128"};
        const char *qdlls[] = {"version.dll", "VERSION.DLL", "nosuch2128.dll", "shlwapi.dll"};
        if (query) {
            for (i = 0; i < 4; i++)
                for (j = 0; j < 3; j++) {
                    BOOL answer;
                    SetLastError(0xDEAD);
                    answer = query(me, qdlls[i], procs[j], 0);
                    printf("query %s!%s: %d err=%lu\n", qdlls[i], procs[j], answer, GetLastError());
                }
            SetLastError(0xDEAD);
            printf("query reserved=1: %d err=%lu\n", query(me, "version.dll", "GetFileVersionInfoSizeA", 1), GetLastError());
            SetLastError(0xDEAD);
            printf("query of kernel32: %d err=%lu\n", query(k32, "version.dll", "GetFileVersionInfoSizeA", 0), GetLastError());
        }
        if (ldr_query) {
            PVOID address = (PVOID)0x2128A;
            NTSTATUS status = ldr_query(me, "version.dll", "GetFileVersionInfoSizeA", &address);
            printf("ldrquery present: %08lx address=%s\n", status, address == (PVOID)0x2128A ? "untouched" : address ? "set" : "null");
            address = (PVOID)0x2128A;
            status = ldr_query(me, "version.dll", "Foo2128", &address);
            printf("ldrquery absent: %08lx address=%s\n", status, address == (PVOID)0x2128A ? "untouched" : address ? "set" : "null");
        }
        /* The program's own delay-loaded import, called. */
        printf("delay-called: %lu\n", GetFileVersionInfoSizeA("C:\\nosuch2128.exe", NULL));
        if (query) printf("query after call: %d\n", query(me, "version.dll", "GetFileVersionInfoSizeA", 0));
        printf("GetFileVersionInfoA referenced: %d\n", GetFileVersionInfoA != NULL);
    }
    return 0;
}
