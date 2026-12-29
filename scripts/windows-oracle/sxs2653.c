/* Private side-by-side assemblies (#2653): where Windows looks for the
 * assembly a manifest depends on, what a DLL's name then finds, and the
 * errors. notes/sxs2653.md says how it is built and what its lines mean.
 *
 *   /DLEAF        leaf.dll: who() is its own path
 *   /DMID         mid.dll: imports leaf.dll; who() is leaf's path,
 *                 lazy(name) loads a DLL from mid's code
 *   /DINNER       inner.dll: loads leaf.dll in its DllMain; who(), lazy()
 *   /DIMP         imp.exe: imports leaf.dll and prints its path
 *   /DIMPMID      impmid.exe: imports mid.dll and prints who()
 *   /DDYN         dyn.exe: does what its arguments say
 *   (none)        the probe: makes the folders and starts the programs
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdarg.h>
#include <wchar.h>

#define BASE L"C:\\t2653"

#if defined(LEAF)

static HMODULE self;
__declspec(dllexport) void leafwho(wchar_t *out) { GetModuleFileNameW(self, out, 300); }
BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, LPVOID reserved)
{
    if (reason == DLL_PROCESS_ATTACH) self = module;
    return TRUE;
}

#elif defined(MID) || defined(INNER)

static wchar_t first[300];
__declspec(dllimport) void leafwho(wchar_t *out);
static void load(const wchar_t *name, wchar_t *out)
{
    HMODULE m = LoadLibraryW(name);
    if (m) GetModuleFileNameW(m, out, 300);
    else swprintf(out, 300, L"error %lu", GetLastError());
}
__declspec(dllexport) void lazy(const wchar_t *name, wchar_t *out) { load(name, out); }
#ifdef MID
__declspec(dllexport) void who(wchar_t *out) { leafwho(out); }
#else
__declspec(dllexport) void who(wchar_t *out) { wcscpy(out, first); }
#endif
BOOL WINAPI DllMain(HINSTANCE module, DWORD reason, LPVOID reserved)
{
#ifdef INNER
    if (reason == DLL_PROCESS_ATTACH) load(L"leaf.dll", first);
#endif
    return TRUE;
}

#else

/* The case's folder is written "~". */
static wchar_t folder[MAX_PATH];
static void show(const wchar_t *path)
{
    size_t n = wcslen(folder);
    if (!_wcsnicmp(path, folder, n)) printf("~%ls", path + n);
    else printf("%ls", path);
}

#if defined(IMP) || defined(IMPMID) || defined(DYN)

static void case_folder(void)
{
    /* C:\t2653\CASE\app\x.exe */
    wchar_t *end;
    GetModuleFileNameW(NULL, folder, MAX_PATH);
    end = wcschr(folder + wcslen(BASE) + 1, L'\\');
    if (end) *end = 0;
}

#endif

#if defined(IMP)
__declspec(dllimport) void leafwho(wchar_t *out);
int main(void)
{
    wchar_t path[300];
    case_folder();
    leafwho(path);
    show(path);
    fflush(stdout);
    return 0;
}
#elif defined(IMPMID)
__declspec(dllimport) void who(wchar_t *out);
int main(void)
{
    wchar_t path[300];
    case_folder();
    who(path);
    show(path);
    fflush(stdout);
    return 0;
}
#elif defined(DYN)

static HANDLE context = INVALID_HANDLE_VALUE;
static ULONG_PTR cookies[8];
static int depth;

static void shown_module(HMODULE m)
{
    wchar_t path[300];
    DWORD error = GetLastError();
    if (!m) printf("error %lu", error);
    else if ((ULONG_PTR)m & 3) printf("data");
    else {
        GetModuleFileNameW(m, path, 300);
        show(path);
    }
}

static DWORD WINAPI on_thread(void *name)
{
    shown_module(LoadLibraryW(name));
    return 0;
}

int wmain(int argc, wchar_t **argv)
{
    int i;
    case_folder();
    for (i = 1; i < argc; i++) {
        const wchar_t *what = argv[i];
        wchar_t full[MAX_PATH], *name = i + 1 < argc ? argv[i + 1] : L"";
        if (i > 1) printf(" | ");
        SetLastError(57005);
        if (!wcscmp(what, L"load")) {
            shown_module(LoadLibraryW(name)), i++;
        } else if (!wcscmp(what, L"loadx")) {
            shown_module(LoadLibraryExW(name, NULL, wcstoul(argv[i + 2], NULL, 16))), i += 2;
        } else if (!wcscmp(what, L"loadat")) {
            swprintf(full, MAX_PATH, L"%ls\\%ls", folder, name);
            shown_module(LoadLibraryExW(full, NULL, wcstoul(argv[i + 2], NULL, 16))), i += 2;
        } else if (!wcscmp(what, L"get")) {
            shown_module(GetModuleHandleW(name)), i++;
        } else if (!wcscmp(what, L"thread")) {
            HANDLE t = CreateThread(NULL, 0, on_thread, name, 0, NULL);
            WaitForSingleObject(t, INFINITE), i++;
        } else if (!wcscmp(what, L"who") || !wcscmp(what, L"lazy")) {
            /* who DLL, lazy DLL NAME */
            FARPROC p = GetProcAddress(GetModuleHandleW(name), wcscmp(what, L"who") ? "lazy" : "who");
            full[0] = 0;
            if (!p) printf("no function");
            else if (wcscmp(what, L"who")) ((void (*)(const wchar_t *, wchar_t *))p)(argv[i + 2], full), i++;
            else ((void (*)(wchar_t *))p)(full);
            show(full), i++;
        } else if (!wcscmp(what, L"search") || !wcscmp(what, L"searchin")) {
            /* search NAME EXTENSION|-, searchin NAME PATH */
            BOOL in = !wcscmp(what, L"searchin");
            DWORD n;
            wchar_t folders[MAX_PATH];
            swprintf(folders, MAX_PATH, L"%ls\\%ls", folder, argv[i + 2]);
            n = SearchPathW(in ? folders : NULL, name, in || argv[i + 2][0] == '-' ? NULL : argv[i + 2], MAX_PATH, full, NULL);
            if (n) show(full);
            else printf("error %lu", GetLastError());
            i += 2;
        } else if (!wcscmp(what, L"ctx") || !wcscmp(what, L"ctxdir")) {
            /* ctx FILE RESOURCE|-, ctxdir FILE FOLDER */
            ACTCTXW a = { sizeof a };
            wchar_t dir[MAX_PATH];
            swprintf(full, MAX_PATH, L"%ls\\%ls", folder, name);
            swprintf(dir, MAX_PATH, L"%ls\\%ls", folder, argv[i + 2]);
            a.lpSource = full;
            if (!wcscmp(what, L"ctxdir")) a.dwFlags |= ACTCTX_FLAG_ASSEMBLY_DIRECTORY_VALID, a.lpAssemblyDirectory = dir;
            else if (argv[i + 2][0] != '-') a.dwFlags |= ACTCTX_FLAG_RESOURCE_NAME_VALID, a.lpResourceName = MAKEINTRESOURCEW(_wtoi(argv[i + 2]));
            context = CreateActCtxW(&a);
            if (context == INVALID_HANDLE_VALUE) printf("error %lu", GetLastError());
            else printf("made");
            i += 2;
        } else if (!wcscmp(what, L"act")) {
            BOOL ok = ActivateActCtx(context, &cookies[depth]);
            printf("%d", ok);
            if (ok) depth++;
        } else if (!wcscmp(what, L"actnull")) {
            BOOL ok = ActivateActCtx(NULL, &cookies[depth]);
            printf("%d", ok);
            if (ok) depth++;
        } else if (!wcscmp(what, L"deact")) {
            printf("%d", DeactivateActCtx(0, cookies[--depth]));
        } else if (!wcscmp(what, L"release")) {
            ReleaseActCtx(context), printf("released");
        } else if (!wcscmp(what, L"current")) {
            HANDLE h = (HANDLE)1;
            BOOL ok = GetCurrentActCtx(&h);
            printf("%d %s", ok, !h ? "null" : h == context ? "the context" : "other");
        } else if (!wcscmp(what, L"find")) {
            /* find NAME: in the DLL redirection section */
            ACTCTX_SECTION_KEYED_DATA d = { sizeof d };
            BOOL ok = FindActCtxSectionStringW(0, NULL, ACTIVATION_CONTEXT_SECTION_DLL_REDIRECTION, name, &d);
            DWORD error = GetLastError();
            if (ok && name[0] == 'm') {
                /* For the probe, which takes that manifest away next. */
                FILE *note = _wfopen(BASE L"\\cur\\found.txt", L"wb");
                fprintf(note, "%ls", name);
                fclose(note);
            }
            if (ok) printf("found");
            else printf("error %lu", error);
            i++;
        } else {
            printf("? %ls", what);
        }
        fflush(stdout);
    }
    return 0;
}

#else /* the probe */

static wchar_t bin[MAX_PATH];
static const char *arch = sizeof(void *) == 8 ? "amd64" : "x86", *other = sizeof(void *) == 8 ? "x86" : "amd64";

static void make_folders(const wchar_t *path)
{
    wchar_t part[MAX_PATH];
    const wchar_t *p = path + 3;
    while ((p = wcschr(p, L'\\'))) {
        wcsncpy(part, path, p - path);
        part[p - path] = 0;
        CreateDirectoryW(part, NULL);
        p++;
    }
}

static void begin(const char *name)
{
    swprintf(folder, MAX_PATH, BASE L"\\%hs", name);
    printf("case\t%s\n", name);
}

/* A file of the case: PATH under its folder. */
static void place(const wchar_t *path, wchar_t *full)
{
    swprintf(full, MAX_PATH, L"%ls\\%ls", folder, path);
    make_folders(full);
}

static char text[4096];
static const char *fill(const char *format, va_list list)
{
    /* @ is the probe's architecture, # the other. */
    char raw[4096], *out = text;
    const char *in = raw;
    vsprintf(raw, format, list);
    for (; *in; in++) {
        if (*in == '@') out += sprintf(out, "%s", arch);
        else if (*in == '#') out += sprintf(out, "%s", other);
        else *out++ = *in;
    }
    *out = 0;
    printf("%s\n", raw);
    return text;
}

static void put(const wchar_t *path, const char *format, ...)
{
    wchar_t full[MAX_PATH];
    va_list list;
    FILE *file;
    place(path, full);
    printf("text\t%ls\t", path);
    va_start(list, format);
    fill(format, list);
    va_end(list);
    file = _wfopen(full, L"wb");
    fputs(text, file);
    fclose(file);
}

static void copy(const wchar_t *kind, const wchar_t *path)
{
    wchar_t full[MAX_PATH], from[MAX_PATH];
    place(path, full);
    swprintf(from, MAX_PATH, L"%ls\\%ls", bin, kind);
    printf("copy\t%ls\t%ls\n", kind, path);
    if (!CopyFileW(from, full, FALSE)) printf("# copy failed %lu\n", GetLastError());
}

static void embed(const wchar_t *path, int id, const char *format, ...)
{
    wchar_t full[MAX_PATH];
    va_list list;
    HANDLE h;
    place(path, full);
    printf("embed\t%ls\t%d\t", path, id);
    va_start(list, format);
    fill(format, list);
    va_end(list);
    h = BeginUpdateResourceW(full, FALSE);
    if (!UpdateResourceW(h, MAKEINTRESOURCEW(24), MAKEINTRESOURCEW(id), 1033, text, (DWORD)strlen(text)) || !EndUpdateResourceW(h, FALSE))
        printf("# embed failed %lu\n", GetLastError());
}

static void run(const wchar_t *program, const wchar_t *arguments)
{
    STARTUPINFOW si = { sizeof si };
    PROCESS_INFORMATION pi;
    wchar_t full[MAX_PATH], line[1024];
    DWORD code;
    place(program, full);
    swprintf(line, 1024, L"\"%ls\" %ls", full, arguments);
    printf("run\t%ls\t%ls\t", program, arguments);
    fflush(stdout);
    if (!CreateProcessW(full, line, NULL, NULL, TRUE, 0, NULL, BASE L"\\cur", &si, &pi)) {
        printf("CreateProcess %lu\n", GetLastError());
        return;
    }
    if (WaitForSingleObject(pi.hProcess, 20000)) TerminateProcess(pi.hProcess, 99);
    GetExitCodeProcess(pi.hProcess, &code);
    if (code) printf("status %08lX", code);
    printf("\n");
    fflush(stdout);
}

#define HEAD "<assembly xmlns='urn:schemas-microsoft-com:asm.v1' manifestVersion='1.0'>"
#define APP HEAD "<assemblyIdentity type='win32' name='app' version='1.0.0.0' processorArchitecture='@'/>"
#define DEPENDS(identity) "<dependency><dependentAssembly><assemblyIdentity " identity "/></dependentAssembly></dependency>"
#define ID(name) "type='win32' name='" name "' version='1.0.0.0' processorArchitecture='@'"
#define PROGRAM(identity) APP DEPENDS(identity) "</assembly>"
#define ASSEMBLY(identity, files) HEAD "<assemblyIdentity " identity "/>" files "</assembly>"
#define FILE_(name) "<file name='" name "'/>"
#define CONFIG(path) "<configuration><windows><assemblyBinding xmlns='urn:schemas-microsoft-com:asm.v1'><probing privatePath='" path "'/></assemblyBinding></windows></configuration>"
#define X ID("asm.x")
#define Y ID("asm.y")

static void imp(const char *depends)
{
    copy(L"imp.exe", L"app\\imp.exe");
    put(L"app\\imp.exe.manifest", APP DEPENDS("%s") "</assembly>", depends);
}
static void dyn(const char *depends)
{
    copy(L"dyn.exe", L"app\\dyn.exe");
    put(L"app\\dyn.exe.manifest", APP DEPENDS("%s") "</assembly>", depends);
}

/* Each place alone, then all of them, the first found taken away. */
static void places(const char *name, const char *depends, const char *identity, const char *config)
{
    static const wchar_t *spots[] = {
        L"en-US\\asm.x.dll", L"en-US\\asm.x.manifest", L"en-US\\asm.x\\asm.x.dll", L"en-US\\asm.x\\asm.x.manifest",
        L"en\\asm.x.manifest", L"en\\asm.x\\asm.x.manifest",
        L"asm.x.dll", L"asm.x.manifest", L"asm.x\\asm.x.dll", L"asm.x\\asm.x.manifest",
        L"bin\\asm.x.dll", L"bin\\asm.x.manifest", L"bin\\asm.x\\asm.x.dll", L"bin\\asm.x\\asm.x.manifest",
        L"lib\\two\\asm.x.manifest", L"bin\\en-US\\asm.x.manifest",
    };
    int i, j, n = sizeof spots / sizeof *spots, round = 0;
    unsigned taken = 0;
    char label[80];
    for (i = -1; i < n; i++) {
        wchar_t args[1024], path[MAX_PATH];
        if (i >= 0 && !config && i >= 10) continue;
        if (i >= 0) sprintf(label, "%s-%d", name, i);
        else sprintf(label, "%s-all-%d", name, round++);
        begin(label);
        dyn(depends);
        if (config) put(L"app\\dyn.exe.config", "%s", config);
        args[0] = 0;
        for (j = 0; j < n; j++) {
            wchar_t leaf[MAX_PATH];
            if (i >= 0 ? i != j : taken >> j & 1) continue;
            swprintf(path, MAX_PATH, L"app\\%ls", spots[j]);
            wcscpy(leaf, path);
            wcscpy(wcsrchr(leaf, L'\\') + 1, L"leaf.dll");
            copy(L"leaf.dll", leaf);
            if (wcsstr(path, L".manifest")) put(path, ASSEMBLY("%s", FILE_("leaf.dll") "<file name='m%d.dll'/>"), identity, j);
            else {
                copy(L"leaf.dll", path);
                embed(path, 1, ASSEMBLY("%s", FILE_("leaf.dll") "<file name='m%d.dll'/>"), identity, j);
            }
            swprintf(args + wcslen(args), 64, L"find m%d.dll ", j);
        }
        if (i >= 0) {
            run(L"app\\dyn.exe", L"load leaf.dll");
            continue;
        }
        /* Which manifest it was: the marker found. Then without it, in a
         * new folder (Windows keeps a program's context for its next
         * start: a manifest deleted meanwhile is still used). */
        {
            FILE *list;
            char answer[80] = "";
            run(L"app\\dyn.exe", args);
            list = _wfopen(BASE L"\\cur\\found.txt", L"rb");
            if (!list) continue;
            answer[fread(answer, 1, sizeof answer - 1, list)] = 0;
            fclose(list);
            DeleteFileW(BASE L"\\cur\\found.txt");
            printf("# %s\n", answer);
            if (answer[0] != 'm' || round > n) continue;
            taken |= 1u << atoi(answer + 1);
            i--;
        }
    }
}

int main(void)
{
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX | SEM_NOGPFAULTERRORBOX);
    GetCurrentDirectoryW(MAX_PATH, bin);
    CreateDirectoryW(BASE, NULL);
    CreateDirectoryW(BASE L"\\cur", NULL);
    printf("# %s-bit, language %04x\n", sizeof(void *) == 8 ? "64" : "32", GetUserDefaultUILanguage());

    /* 1. Places. */
    places("plain", X, X, NULL);
    places("enus", X " language='en-US'", X " language='en-US'", NULL);
    places("star", X " language='*'", X, NULL);
    places("starus", X " language='*'", X " language='en-US'", NULL);
    places("staren", X " language='*'", X " language='en'", NULL);
    places("neutral", X " language='neutral'", X, NULL);
    places("probing", X, X, CONFIG("bin;lib\\two"));

    /* 2. Identities. */
    {
        static const struct { const char *name, *depends, *has; } ids[] = {
            { "same", X, X },
            { "lower", "type='win32' name='asm.x' version='1.0.0.1' processorArchitecture='@'", X },
            { "higher", X, "type='win32' name='asm.x' version='1.0.0.1' processorArchitecture='@'" },
            { "major", X, "type='win32' name='asm.x' version='2.0.0.0' processorArchitecture='@'" },
            { "archstar", "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='*'", X },
            { "archstar2", "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='*'", "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='*'" },
            { "archother", "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='#'", "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='#'" },
            { "archother2", X, "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='#'" },
            { "noarch", "type='win32' name='asm.x' version='1.0.0.0'", "type='win32' name='asm.x' version='1.0.0.0'" },
            { "noarch1", "type='win32' name='asm.x' version='1.0.0.0'", X },
            { "noarch2", X, "type='win32' name='asm.x' version='1.0.0.0'" },
            { "msil", "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='msil'", "type='win32' name='asm.x' version='1.0.0.0' processorArchitecture='msil'" },
            { "notype", "name='asm.x' version='1.0.0.0' processorArchitecture='@'", "name='asm.x' version='1.0.0.0' processorArchitecture='@'" },
            { "notype1", "name='asm.x' version='1.0.0.0' processorArchitecture='@'", X },
            { "notype2", X, "name='asm.x' version='1.0.0.0' processorArchitecture='@'" },
            { "nocase", "type='win32' name='ASM.X' version='1.0.0.0' processorArchitecture='@'", X },
            { "othername", X, Y },
            { "token", X " publicKeyToken='0123456789abcdef'", X " publicKeyToken='0123456789abcdef'" },
            { "token1", X " publicKeyToken='0123456789abcdef'", X },
            { "token2", X, X " publicKeyToken='0123456789abcdef'" },
            { "noversion", "type='win32' name='asm.x' processorArchitecture='@'", X },
            { "noversion2", X, "type='win32' name='asm.x' processorArchitecture='@'" },
            { "language2", X, X " language='en-US'" },
            { "noname", "type='win32' version='1.0.0.0' processorArchitecture='@'", X },
            { "noident", X, NULL },
        };
        int i;
        for (i = 0; i < sizeof ids / sizeof *ids; i++) {
            char label[80];
            sprintf(label, "id-%s", ids[i].name);
            begin(label);
            imp(ids[i].depends);
            copy(L"leaf.dll", L"app\\asm.x\\leaf.dll");
            if (ids[i].has) put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY("%s", FILE_("leaf.dll")), ids[i].has);
            else put(L"app\\asm.x\\asm.x.manifest", HEAD FILE_("leaf.dll") "</assembly>");
            run(L"app\\imp.exe", L"");
        }
    }

    /* 3. Which manifest of the program's. */
#define TWO copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll"))), \
        copy(L"leaf.dll", L"app\\asm.y\\leaf.dll"), put(L"app\\asm.y\\asm.y.manifest", ASSEMBLY(Y, FILE_("leaf.dll")))
    begin("embedded-and-file");
    imp(Y), embed(L"app\\imp.exe", 1, PROGRAM(X)), TWO, run(L"app\\imp.exe", L"");
    begin("embedded");
    copy(L"imp.exe", L"app\\imp.exe"), embed(L"app\\imp.exe", 1, PROGRAM(X)), TWO, run(L"app\\imp.exe", L"");
    begin("embedded-101");
    copy(L"imp.exe", L"app\\imp.exe"), embed(L"app\\imp.exe", 101, PROGRAM(X)), TWO, run(L"app\\imp.exe", L"");
    begin("embedded-101-and-file");
    imp(Y), embed(L"app\\imp.exe", 101, PROGRAM(X)), TWO, run(L"app\\imp.exe", L"");
    begin("embedded-2");
    copy(L"imp.exe", L"app\\imp.exe"), embed(L"app\\imp.exe", 2, PROGRAM(X)), TWO, run(L"app\\imp.exe", L"");
    begin("embedded-none-and-file");
    imp(Y), embed(L"app\\imp.exe", 1, APP "</assembly>"), TWO, run(L"app\\imp.exe", L"");
    begin("both-assemblies");
    copy(L"imp.exe", L"app\\imp.exe"), put(L"app\\imp.exe.manifest", APP DEPENDS(X) DEPENDS(Y) "</assembly>"), TWO, run(L"app\\imp.exe", L"");
    begin("no-manifest");
    copy(L"imp.exe", L"app\\imp.exe"), TWO, run(L"app\\imp.exe", L"");

    /* 4. Errors and odd manifests. */
    begin("missing");
    imp(X), copy(L"leaf.dll", L"app\\leaf.dll"), run(L"app\\imp.exe", L"");
    begin("missing-optional");
    copy(L"imp.exe", L"app\\imp.exe"), copy(L"leaf.dll", L"app\\leaf.dll");
    put(L"app\\imp.exe.manifest", APP "<dependency optional='yes'><dependentAssembly><assemblyIdentity " X "/></dependentAssembly></dependency></assembly>");
    run(L"app\\imp.exe", L"");
    begin("malformed");
    copy(L"imp.exe", L"app\\imp.exe"), copy(L"leaf.dll", L"app\\leaf.dll");
    put(L"app\\imp.exe.manifest", APP "<dependency>"), run(L"app\\imp.exe", L"");
    begin("malformed-assembly");
    imp(X), copy(L"leaf.dll", L"app\\leaf.dll"), put(L"app\\asm.x.manifest", HEAD "<file"), run(L"app\\imp.exe", L"");
    begin("empty-dependency");
    copy(L"imp.exe", L"app\\imp.exe"), copy(L"leaf.dll", L"app\\leaf.dll");
    put(L"app\\imp.exe.manifest", APP "<dependency/></assembly>"), run(L"app\\imp.exe", L"");
    begin("prefixed");
    copy(L"imp.exe", L"app\\imp.exe"), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll")));
    put(L"app\\imp.exe.manifest", "<?xml version='1.0' encoding='UTF-8' standalone='yes'?><a:assembly xmlns:a='urn:schemas-microsoft-com:asm.v1' manifestVersion='1.0'><!-- <a:dependency> --><a:dependency><a:dependentAssembly><a:assemblyIdentity " X "/></a:dependentAssembly></a:dependency></a:assembly>");
    run(L"app\\imp.exe", L"");
    begin("commented");
    copy(L"imp.exe", L"app\\imp.exe"), copy(L"leaf.dll", L"app\\leaf.dll");
    put(L"app\\imp.exe.manifest", APP "<!-- " DEPENDS(X) " --></assembly>"), run(L"app\\imp.exe", L"");
    begin("asmv3-dependency");
    copy(L"imp.exe", L"app\\imp.exe"), copy(L"leaf.dll", L"app\\leaf.dll");
    put(L"app\\imp.exe.manifest", APP "<dependency xmlns='urn:schemas-microsoft-com:asm.v2'><dependentAssembly><assemblyIdentity " X "/></dependentAssembly></dependency></assembly>");
    run(L"app\\imp.exe", L"");
    begin("file-gone");
    imp(X), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll"))), run(L"app\\imp.exe", L"");
    begin("file-gone-but-beside");
    imp(X), copy(L"leaf.dll", L"app\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll"))), run(L"app\\imp.exe", L"");
    begin("file-not-listed");
    imp(X), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, "")), run(L"app\\imp.exe", L"");
    begin("file-in-sub");
    dyn(X), copy(L"leaf.dll", L"app\\asm.x\\sub\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("sub\\leaf.dll")));
    run(L"app\\dyn.exe", L"load leaf.dll load sub\\leaf.dll find leaf.dll find sub\\leaf.dll");
    begin("file-loadfrom");
    imp(X), copy(L"leaf.dll", L"app\\asm.x\\sub\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, "<file name='leaf.dll' loadFrom='sub\\leaf.dll'/>")), run(L"app\\imp.exe", L"");
    begin("program-files");
    copy(L"imp.exe", L"app\\imp.exe"), copy(L"leaf.dll", L"app\\sub\\leaf.dll"), put(L"app\\imp.exe.manifest", APP "<file name='sub\\leaf.dll'/></assembly>"), run(L"app\\imp.exe", L"");
    begin("beside-both");
    imp(X), copy(L"leaf.dll", L"app\\leaf.dll"), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll"))), run(L"app\\imp.exe", L"");
    begin("dll-without-manifest");
    imp(X), copy(L"leaf.dll", L"app\\asm.x\\asm.x.dll"), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll"))), run(L"app\\imp.exe", L"");
    begin("dll-manifest-2");
    imp(X), copy(L"leaf.dll", L"app\\asm.x\\asm.x.dll"), embed(L"app\\asm.x\\asm.x.dll", 2, ASSEMBLY(X, FILE_("leaf.dll"))), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), run(L"app\\imp.exe", L"");
    begin("wrong-then-right");
    imp(X), put(L"app\\asm.x.manifest", ASSEMBLY(Y, FILE_("leaf.dll"))), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll"))), run(L"app\\imp.exe", L"");

    /* 5. Assemblies that depend on assemblies. */
    {
        static const wchar_t *where[] = { L"app\\asm.y\\", L"app\\asm.x\\asm.y\\", L"app\\asm.x\\", L"app\\" };
        int i;
        for (i = 0; i < 5; i++) {
            char label[80];
            wchar_t path[MAX_PATH];
            sprintf(label, "nested-%d", i);
            begin(label);
            copy(L"impmid.exe", L"app\\impmid.exe"), put(L"app\\impmid.exe.manifest", PROGRAM(X));
            copy(L"mid.dll", L"app\\asm.x\\mid.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("mid.dll") DEPENDS(Y)));
            if (i < 4) {
                swprintf(path, MAX_PATH, L"%lsleaf.dll", where[i]), copy(L"leaf.dll", path);
                swprintf(path, MAX_PATH, L"%lsasm.y.manifest", where[i]), put(path, ASSEMBLY(Y, FILE_("leaf.dll")));
            }
            run(L"app\\impmid.exe", L"");
        }
    }
    begin("own-imports");
    copy(L"impmid.exe", L"app\\impmid.exe"), put(L"app\\impmid.exe.manifest", PROGRAM(X));
    copy(L"mid.dll", L"app\\asm.x\\mid.dll"), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("mid.dll") FILE_("leaf.dll")));
    run(L"app\\impmid.exe", L"");
    begin("own-imports-not-listed");
    copy(L"impmid.exe", L"app\\impmid.exe"), put(L"app\\impmid.exe.manifest", PROGRAM(X));
    copy(L"mid.dll", L"app\\asm.x\\mid.dll"), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("mid.dll")));
    run(L"app\\impmid.exe", L"");

    /* 6. Configuration files. */
    {
        static const struct { const char *name, *text; int embedded; } configs[] = {
            { "config-embedded", CONFIG("bin"), 1 },
            { "config-file", CONFIG("bin"), 0 },
            { "config-up", CONFIG("..\\bin"), 0 },
            { "config-up2", CONFIG("..\\..\\config-up2\\bin"), 0 },
            { "config-two-reversed", "<configuration><windows><assemblyBinding xmlns='urn:schemas-microsoft-com:asm.v1'><probing privatePath='bin'/><probing privatePath='nowhere'/></assemblyBinding></windows></configuration>", 0 },
            { "config-nine-first", CONFIG("bin;b;c;d;e;f;g;h;i;j"), 0 },
            { "config-ninth", CONFIG("a;b;c;d;e;f;g;h;bin"), 0 },
            { "config-up3", CONFIG("..\\..\\..\\t2653\\config-up3\\bin"), 0 },
            { "config-rooted", CONFIG("C:\\t2653\\config-rooted\\bin"), 0 },
            { "config-slash", CONFIG("lib/two"), 0 },
            { "config-blank", CONFIG(" bin ; lib\\two "), 0 },
            { "config-runtime", "<configuration><runtime><assemblyBinding xmlns='urn:schemas-microsoft-com:asm.v1'><probing privatePath='bin'/></assemblyBinding></runtime></configuration>", 0 },
            { "config-malformed", "<configuration><windows>", 0 },
            { "config-two", "<configuration><windows><assemblyBinding xmlns='urn:schemas-microsoft-com:asm.v1'><probing privatePath='nowhere'/><probing privatePath='bin'/></assemblyBinding></windows></configuration>", 0 },
            { "config-nine", CONFIG("a;b;c;d;e;f;g;h;i;bin"), 0 },
            { "config-ten", CONFIG("a;b;c;d;e;f;g;h;i;j;bin"), 0 },
        };
        int i;
        for (i = 0; i < sizeof configs / sizeof *configs; i++) {
            begin(configs[i].name);
            if (configs[i].embedded) copy(L"imp.exe", L"app\\imp.exe"), embed(L"app\\imp.exe", 1, PROGRAM(X));
            else imp(X);
            put(L"app\\imp.exe.config", "%s", configs[i].text);
            copy(L"leaf.dll", L"app\\bin\\asm.x\\leaf.dll"), put(L"app\\bin\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll")));
            copy(L"leaf.dll", L"bin\\asm.x\\leaf.dll"), put(L"bin\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll")));
            copy(L"leaf.dll", L"app\\lib\\two\\asm.x\\leaf.dll"), put(L"app\\lib\\two\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll")));
            run(L"app\\imp.exe", L"");
        }
        begin("config-no-manifest");
        copy(L"imp.exe", L"app\\imp.exe"), put(L"app\\imp.exe.config", CONFIG("bin")), copy(L"leaf.dll", L"app\\bin\\leaf.dll"), run(L"app\\imp.exe", L"");
    }

    /* 7. Names a program loads. */
#define LEAFX copy(L"leaf.dll", L"app\\asm.x\\leaf.dll"), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll") FILE_("data.txt")))
#define SYSTEMX copy(L"leaf.dll", L"app\\asm.x\\version.dll"), copy(L"leaf.dll", L"app\\asm.x\\kernel32.dll"), copy(L"leaf.dll", L"app\\asm.x\\comctl32.dll")
#define CONTROLS "type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='@' publicKeyToken='6595b64144ccf1df'"
    begin("system-names");
    dyn(X), SYSTEMX, put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("version.dll") FILE_("comctl32.dll")));
    run(L"app\\dyn.exe", L"load version.dll load comctl32.dll");
    begin("system-kernel32");
    dyn(X), SYSTEMX, put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("kernel32.dll")));
    run(L"app\\dyn.exe", L"load version.dll");
    begin("own-common-controls");
    dyn(CONTROLS " language='*'"), copy(L"leaf.dll", L"app\\Microsoft.Windows.Common-Controls\\leaf.dll"), copy(L"leaf.dll", L"app\\leaf.dll");
    put(L"app\\Microsoft.Windows.Common-Controls\\Microsoft.Windows.Common-Controls.manifest", ASSEMBLY(CONTROLS, FILE_("leaf.dll")));
    run(L"app\\dyn.exe", L"find leaf.dll find comctl32.dll load leaf.dll");
    begin("names");
    dyn(X), LEAFX, copy(L"leaf.dll", L"app\\leaf.dll"), copy(L"leaf.dll", L"app\\asm.x\\data.txt");
    run(L"app\\dyn.exe", L"load leaf.dll");
    run(L"app\\dyn.exe", L"load leaf");
    run(L"app\\dyn.exe", L"load LEAF.DLL");
    run(L"app\\dyn.exe", L"load leaf.dll.");
    run(L"app\\dyn.exe", L"load .\\leaf.dll");
    run(L"app\\dyn.exe", L"loadat app\\leaf.dll 0");
    run(L"app\\dyn.exe", L"loadx leaf.dll 8");
    run(L"app\\dyn.exe", L"loadx leaf.dll 1000");
    run(L"app\\dyn.exe", L"loadx leaf.dll 800");
    run(L"app\\dyn.exe", L"loadx leaf.dll 200");
    run(L"app\\dyn.exe", L"loadx data.txt 2");
    run(L"app\\dyn.exe", L"loadat app\\leaf.dll 0 load leaf.dll get leaf.dll get leaf");
    run(L"app\\dyn.exe", L"load leaf.dll loadat app\\leaf.dll 0 get leaf.dll");
    run(L"app\\dyn.exe", L"actnull load leaf.dll current deact load leaf.dll current");
    run(L"app\\dyn.exe", L"find leaf.dll find leaf find LEAF.dll find other.dll");
    begin("search");
    dyn(X), LEAFX, copy(L"leaf.dll", L"app\\leaf.dll"), copy(L"leaf.dll", L"app\\asm.x\\data.txt"), copy(L"leaf.dll", L"app\\data.txt"), copy(L"leaf.dll", L"p\\leaf.dll");
    run(L"app\\dyn.exe", L"search leaf.dll - search leaf .dll search leaf - search LEAF.DLL - search data.txt - search data .txt search leaf.dll .txt search .\\leaf.dll - searchin leaf.dll p searchin leaf.dll nowhere search comctl32.dll -");
    begin("search-gone");
    dyn(X), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll"))), copy(L"leaf.dll", L"app\\leaf.dll");
    run(L"app\\dyn.exe", L"search leaf.dll - load leaf.dll");
    begin("search-exe");
    dyn(X), put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("imp.exe"))), copy(L"imp.exe", L"app\\asm.x\\imp.exe");
    run(L"app\\dyn.exe", L"search imp.exe - search imp .exe");

    /* 8. Contexts a program makes. */
    begin("context");
    copy(L"dyn.exe", L"app\\dyn.exe"), copy(L"leaf.dll", L"app\\leaf.dll"), LEAFX, copy(L"mid.dll", L"app\\mid.dll"), copy(L"inner.dll", L"app\\inner.dll");
    put(L"app\\x.manifest", PROGRAM(X)), put(L"app\\missing.manifest", PROGRAM(Y)), put(L"app\\none.manifest", APP "</assembly>"), put(L"app\\bad.manifest", "<assembly");
    put(L"other\\x.manifest", PROGRAM(X)), copy(L"leaf.dll", L"other\\asm.x\\leaf.dll"), put(L"other\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll")));
    put(L"empty\\x.manifest", PROGRAM(X));
    copy(L"leaf.dll", L"app\\res.dll"), embed(L"app\\res.dll", 2, PROGRAM(X)), embed(L"app\\res.dll", 101, PROGRAM(X));
    run(L"app\\dyn.exe", L"ctx app\\x.manifest - current act current load leaf.dll get leaf.dll deact current get leaf.dll load leaf.dll get leaf.dll release");
    run(L"app\\dyn.exe", L"load leaf.dll ctx app\\x.manifest - act get leaf.dll load leaf.dll deact load leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\x.manifest - act search leaf.dll - deact search leaf.dll -");
    run(L"app\\dyn.exe", L"ctx app\\x.manifest - act thread leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\x.manifest - act actnull load leaf.dll deact load leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\x.manifest - act load mid.dll who mid.dll deact lazy mid.dll leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\x.manifest - act load inner.dll who inner.dll deact lazy inner.dll leaf.dll");
    run(L"app\\dyn.exe", L"load mid.dll ctx app\\x.manifest - act lazy mid.dll leaf.dll who mid.dll");
    run(L"app\\dyn.exe", L"ctx app\\missing.manifest -");
    run(L"app\\dyn.exe", L"ctx app\\none.manifest - act load leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\bad.manifest -");
    run(L"app\\dyn.exe", L"ctx app\\nothing.manifest -");
    run(L"app\\dyn.exe", L"ctx other\\x.manifest - act load leaf.dll");
    run(L"app\\dyn.exe", L"ctx empty\\x.manifest - act load leaf.dll");
    run(L"app\\dyn.exe", L"ctxdir empty\\x.manifest other act load leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\res.dll 2 act load leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\res.dll 101 act load leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\res.dll 3");
    run(L"app\\dyn.exe", L"ctx app\\res.dll -");
    begin("context-over-program");
    dyn(Y), TWO, put(L"app\\x.manifest", PROGRAM(X)), put(L"app\\none.manifest", APP "</assembly>");
    run(L"app\\dyn.exe", L"load leaf.dll ctx app\\x.manifest - act load leaf.dll deact get leaf.dll");
    run(L"app\\dyn.exe", L"ctx app\\none.manifest - act load leaf.dll search leaf.dll -");

    /* 9. Manifests of DLLs. */
#define DLLCASE(name) begin(name), copy(L"dyn.exe", L"app\\dyn.exe"), copy(L"impmid.exe", L"app\\impmid.exe"), copy(L"leaf.dll", L"app\\leaf.dll")
#define XIN(where) copy(L"leaf.dll", where L"asm.x\\leaf.dll"), put(where L"asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("leaf.dll")))
    DLLCASE("dll-2"), copy(L"mid.dll", L"app\\mid.dll"), embed(L"app\\mid.dll", 2, PROGRAM(X)), XIN(L"app\\");
    run(L"app\\dyn.exe", L"load mid.dll who mid.dll lazy mid.dll leaf.dll load leaf.dll"), run(L"app\\impmid.exe", L"");
    DLLCASE("dll-1"), copy(L"mid.dll", L"app\\mid.dll"), embed(L"app\\mid.dll", 1, PROGRAM(X)), XIN(L"app\\");
    run(L"app\\dyn.exe", L"load mid.dll who mid.dll"), run(L"app\\impmid.exe", L"");
    DLLCASE("dll-101"), copy(L"mid.dll", L"app\\mid.dll"), embed(L"app\\mid.dll", 101, PROGRAM(X)), XIN(L"app\\");
    run(L"app\\dyn.exe", L"load mid.dll who mid.dll"), run(L"app\\impmid.exe", L"");
    DLLCASE("dll-file"), copy(L"mid.dll", L"app\\mid.dll"), put(L"app\\mid.dll.manifest", PROGRAM(X)), XIN(L"app\\");
    run(L"app\\dyn.exe", L"load mid.dll who mid.dll"), run(L"app\\impmid.exe", L"");
    DLLCASE("dll-file-2"), copy(L"mid.dll", L"app\\mid.dll"), put(L"app\\mid.dll.2.manifest", PROGRAM(X)), XIN(L"app\\");
    run(L"app\\dyn.exe", L"load mid.dll who mid.dll"), run(L"app\\impmid.exe", L"");
    DLLCASE("dll-missing"), copy(L"mid.dll", L"app\\mid.dll"), embed(L"app\\mid.dll", 2, PROGRAM(X));
    run(L"app\\dyn.exe", L"load mid.dll"), run(L"app\\impmid.exe", L"");
    DLLCASE("dll-own-folder"), copy(L"mid.dll", L"plug\\mid.dll"), embed(L"plug\\mid.dll", 2, PROGRAM(X)), XIN(L"plug\\");
    run(L"app\\dyn.exe", L"loadat plug\\mid.dll 0 who mid.dll");
    DLLCASE("dll-program-folder"), copy(L"mid.dll", L"plug\\mid.dll"), embed(L"plug\\mid.dll", 2, PROGRAM(X)), XIN(L"app\\");
    run(L"app\\dyn.exe", L"loadat plug\\mid.dll 0 who mid.dll");
    DLLCASE("dll-config"), copy(L"mid.dll", L"plug\\mid.dll"), embed(L"plug\\mid.dll", 2, PROGRAM(X)), XIN(L"plug\\bin\\"), put(L"plug\\mid.dll.2.config", CONFIG("bin"));
    run(L"app\\dyn.exe", L"loadat plug\\mid.dll 0 who mid.dll");
    DLLCASE("dll-inner"), copy(L"inner.dll", L"app\\inner.dll"), embed(L"app\\inner.dll", 2, PROGRAM(X)), XIN(L"app\\");
    run(L"app\\dyn.exe", L"load inner.dll who inner.dll lazy inner.dll leaf.dll");
    DLLCASE("dll-in-program"), copy(L"mid.dll", L"app\\mid.dll"), embed(L"app\\mid.dll", 2, APP "</assembly>"), XIN(L"app\\"), put(L"app\\dyn.exe.manifest", PROGRAM(X)), put(L"app\\impmid.exe.manifest", PROGRAM(X));
    run(L"app\\dyn.exe", L"load mid.dll who mid.dll load leaf.dll"), run(L"app\\impmid.exe", L"");
    DLLCASE("dll-of-assembly");
    put(L"app\\impmid.exe.manifest", PROGRAM(X)), copy(L"mid.dll", L"app\\asm.x\\mid.dll"), copy(L"leaf.dll", L"app\\asm.x\\leaf.dll");
    put(L"app\\asm.x\\asm.x.manifest", ASSEMBLY(X, FILE_("mid.dll") FILE_("leaf.dll"))), embed(L"app\\asm.x\\mid.dll", 2, APP "</assembly>");
    run(L"app\\impmid.exe", L"");
    printf("end\n");
    return 0;
}
#endif
#endif
