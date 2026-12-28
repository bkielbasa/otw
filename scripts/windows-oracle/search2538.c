/* SearchPathW and SearchPathA (#2538). Notes: notes/search2538.md.
 *
 * Every line printed is a step a replay can do again, its fields parted by
 * tabs, texts as <text> (\uXXXX outside ASCII) or NULL:
 *
 *   file PATH, folder PATH, delete PATH, cd PATH, env NAME VALUE,
 *   mode FLAGS, dlldir PATH, redirect off|on
 *   search PATH NAME EXT BUFFER -> RESULT [A: RESULT]
 *
 * BUFFER is the size in characters, `null:SIZE` without a buffer. RESULT
 * is `ret err part text`: part is where in the buffer *lpFilePart points
 * (kept: not written, NULL), text the buffer (kept: not written). The A
 * function's result is there where it differs. The last error is 57005
 * before each call.
 *
 * It runs from C:\t2538\app and makes files called t2538* in the Windows
 * and system folders, so only on a throwaway machine, as administrator.
 */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define B L"C:\\t2538\\"
#define UNTOUCHED ((void *)(ULONG_PTR)0x5A5A5A5A)

static void text(const WCHAR *s)
{
    if (!s) {
        printf("NULL");
        return;
    }
    putchar('<');
    for (; *s; s++) {
        if (*s >= 0x20 && *s < 0x7F)
            putchar(*s);
        else
            printf("\\u%04X", *s);
    }
    putchar('>');
}

static void step(const char *what, const WCHAR *path)
{
    printf("%s\t", what);
    text(path);
    putchar('\n');
}

static void file(const WCHAR *path)
{
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    if (h == INVALID_HANDLE_VALUE)
        printf("# not made, %lu: ", GetLastError());
    else
        CloseHandle(h);
    step("file", path);
}

static void folder(const WCHAR *path)
{
    if (!CreateDirectoryW(path, NULL))
        printf("# not made, %lu: ", GetLastError());
    step("folder", path);
}

static void gone(const WCHAR *path)
{
    if (!DeleteFileW(path))
        printf("# not deleted, %lu: ", GetLastError());
    step("delete", path);
}

static void cd(const WCHAR *path)
{
    SetCurrentDirectoryW(path);
    step("cd", path);
}

static void env(const WCHAR *name, const WCHAR *value)
{
    SetEnvironmentVariableW(name, value);
    printf("env\t");
    text(name);
    putchar('\t');
    text(value);
    putchar('\n');
}

static void mode(DWORD flags)
{
    BOOL ok = SetSearchPathMode(flags);
    printf("mode\t%#lx\t%d\n", flags, ok);
}

static void dlldir(const WCHAR *path)
{
    SetDllDirectoryW(path);
    step("dlldir", path);
}

static WCHAR wide[1024];

static void result(char *out, DWORD ret, DWORD err, void *part, void *buffer, int size, const WCHAR *got)
{
    char where[32], shown[2048];
    if (part == UNTOUCHED)
        strcpy(where, "kept");
    else if (!part)
        strcpy(where, "NULL");
    else
        sprintf(where, "%d", (int)(((char *)part - (char *)buffer) / size));
    if (got[0] == '#') {
        strcpy(shown, "kept");
    } else {
        char *p = shown;
        *p++ = '<';
        for (; *got; got++)
            p += *got >= 0x20 && *got < 0x7F ? sprintf(p, "%c", *got) : sprintf(p, "\\u%04X", *got);
        strcpy(p, ">");
    }
    sprintf(out, "%lu %lu %s %s", ret, err, where, shown);
}

static char *narrow(const WCHAR *s, char *room, int size)
{
    if (!s)
        return NULL;
    WideCharToMultiByte(CP_ACP, 0, s, -1, room, size, NULL, NULL);
    return room;
}

/* The W call's found path stays in `wide`. */
static DWORD ask(const WCHAR *path, const WCHAR *name, const WCHAR *ext, DWORD room, BOOL buffer, BOOL part)
{
    static WCHAR w[1024], back[1024];
    static char a[1024], pa[4096], na[1024], ea[1024], rw[4096], ra[4096];
    void *wp = UNTOUCHED, *ap = UNTOUCHED;
    DWORD ret, err, reta;
    int i;
    for (i = 0; i < 1023; i++) {
        w[i] = '#';
        a[i] = '#';
    }
    w[1023] = 0;
    a[1023] = 0;
    SetLastError(0xDEAD);
    ret = SearchPathW(path, name, ext, room, buffer ? w : NULL, part ? (LPWSTR *)&wp : NULL);
    err = GetLastError();
    result(rw, ret, err, wp, w, 2, w);
    wcscpy(wide, ret && w[0] != '#' ? w : L"");
    narrow(path, pa, sizeof pa);
    narrow(name, na, sizeof na);
    narrow(ext, ea, sizeof ea);
    SetLastError(0xDEAD);
    reta = SearchPathA(path ? pa : NULL, name ? na : NULL, ext ? ea : NULL, room, buffer ? a : NULL, part ? (LPSTR *)&ap : NULL);
    err = GetLastError();
    MultiByteToWideChar(CP_ACP, 0, a, -1, back, 1024);
    result(ra, reta, err, ap, a, 1, back);
    printf("search\t");
    text(path);
    putchar('\t');
    text(name);
    putchar('\t');
    text(ext);
    printf("\t%s%lu%s\t-> %s", buffer ? "" : "null:", room, part ? "" : ":nopart", rw);
    if (strcmp(rw, ra))
        printf("\tA: %s", ra);
    putchar('\n');
    fflush(stdout);
    return ret;
}

static DWORD s(const WCHAR *path, const WCHAR *name, const WCHAR *ext)
{
    return ask(path, name, ext, 260, TRUE, TRUE);
}

/* Every place a name is found in, in order: found, deleted, asked again. */
static void sweep(const WCHAR *name)
{
    static WCHAR found[1024], windows[300], path[400];
    static const WCHAR *const places[] = {
        L"C:\\", B L"app\\", B L"cur\\", B L"p1\\", B L"p2\\", B L"dll\\",
    };
    static const WCHAR *const below[] = { L"\\", L"\\System\\", L"\\System32\\" };
    int i;
    GetWindowsDirectoryW(windows, 300);
    for (i = 0; i < 6; i++) {
        swprintf(path, 400, L"%ls%ls", places[i], name);
        file(path);
    }
    for (i = 0; i < 3; i++) {
        swprintf(path, 400, L"%ls%ls%ls", windows, below[i], name);
        file(path);
    }
    for (i = 0; i < 12 && s(NULL, name, NULL); i++) {
        wcscpy(found, wide);
        gone(found);
    }
    for (i = 0; i < 6; i++) {
        swprintf(path, 400, L"%ls%ls", places[i], name);
        if (GetFileAttributesW(path) != INVALID_FILE_ATTRIBUTES)
            gone(path);
    }
}

int main(void)
{
    static const WCHAR *const folders[] = {
        B L"cur", B L"cur\\sub", B L"cur\\dir.tst", B L"app\\sub", B L"p1", B L"p1\\sub", B L"p2", B L"dll", B L"a", B L"a\\sub",
        B L"a\\dir.tst", B L"b", B L"b\\sub", B L"with blank", B L"a\\sub.d", B L"semi;colon",
    };
    static const WCHAR *const files[] = {
        B L"cur\\here.tst", B L"cur\\sub\\in.tst", B L"app\\sub\\inapp.tst", B L"p1\\sub\\inp1.tst", B L"a\\sub\\ina.tst",
        B L"app\\only.tst", B L"p1\\onp1.tst", B L"p2\\onp2.tst", B L"a\\one.tst", B L"b\\one.tst", B L"b\\two.tst", B L"b\\dir.tst",
        B L"a\\plain", B L"a\\both", B L"a\\both.tst", B L"b\\late", B L"b\\late.tst", B L"a\\late.tst", B L"a\\x.y", B L"a\\x.y.tst",
        B L"a\\v.w.tst", B L"b\\q.r", B L"a\\q.r.tst", B L"a\\sub.d\\deep.tst", B L"a\\sub.d\\bare", B L"with blank\\blank.tst",
        B L"a\\Mixed.TsT", B L"a\\caf\u00E9.tst", B L"semi;colon\\semi.tst", B L"a\\.dot", B L"a\\.dot.tst", B L"a\\nodot" L"tst",
        B L"cur\\one.tst",
    };
    static const WCHAR *const paths[] = {
        B L"a;" B L"b", B L"b;" B L"a", B L"a\\", B L"a\\\\", L"C:/t2538/a", L"C:/t2538/a/", L";;" B L"a", B L"none;" B L"b", B L"a;",
        L" " B L"a", B L"a ", B L"a ;" B L"b", B L"a; " B L"b", L"\"" B L"a\"", L"\"" B L"a\";" B L"b", L"", L";", L" ", L".", L"..\\a", L"sub;..\\b",
        L"\\t2538\\a", L"C:..\\a", B L"cur\\..\\a\\.", L"\\\\?\\" B L"a", L"%T2538%", L"\\\\localhost\\c$\\t2538\\a", B L"a\\one.tst",
        B L"a.", L"c:\\T2538\\A",
    };
    static const WCHAR *const extended[][2] = {
        { L"one", L".tst" }, { L"one", L"tst" }, { L"nodot", L"tst" }, { L"plain", L".tst" }, { L"plain", NULL }, { L"plain", L"" }, { L"both", L".tst" },
        { L"both", NULL }, { L"late", L".tst" }, { L"x.y", L".tst" }, { L"v.w", L".tst" }, { L"q.r", L".tst" }, { L"one.", L".tst" }, { L"one.", NULL },
        { L"one.tst", L".tst" }, { L"one.tst", L".exe" }, { L"one ", L".tst" }, { L"one.tst ", NULL }, { L"one.tst.", NULL }, { L" one.tst", NULL },
        { L".dot", L".tst" }, { L"one", L".TST" }, { L"ONE.TST", NULL }, { L"mixed.tst", NULL }, { L"caf\u00E9.tst", NULL }, { L"caf\u00E9", L".tst" },
        { L"sub.d\\bare", L".tst" }, { L"sub.d\\deep", L".tst" }, { L"sub.d\\deep.tst", NULL }, { L"sub", NULL }, { L"dir.tst", NULL }, { L"dir", L".tst" },
        { L"o*.tst", NULL }, { L"one.ts?", NULL }, { L"", NULL }, { L"", L".tst" }, { L" ", NULL }, { L".", NULL }, { L"..", NULL }, { NULL, NULL },
        { L"NUL", NULL }, { L"nul.tst", NULL }, { L"one.tst\\", NULL }, { L"one.tst::$DATA", NULL }, { L"one", L"\\..\\one.tst" }, { L"one", L" .tst" },
        { L"\"one.tst\"", NULL }, { L"sub/ina.tst", NULL }, { L"sub\\ina.tst", NULL }, { L"sub\\.\\ina.tst", NULL }, { L"none.tst", NULL },
    };
    static const WCHAR *const named[][2] = {
        { L".\\here.tst", NULL }, { L"./here.tst", NULL }, { L"..\\cur\\here.tst", NULL }, { L"..\\a\\one.tst", NULL }, { L"sub\\in.tst", NULL },
        { L"sub\\in", L".tst" }, { L"sub\\inapp.tst", NULL }, { L"sub\\inp1.tst", NULL }, { L"sub\\ina.tst", NULL }, { L".\\only.tst", NULL },
        { L"..\\app\\only.tst", NULL }, { L"\\t2538\\a\\one.tst", NULL }, { L"\\t2538\\a\\one", L".tst" }, { L"/t2538/a/one.tst", NULL },
        { B L"a\\one.tst", NULL }, { B L"a\\one", L".tst" }, { B L"a\\one", NULL }, { B L"a\\both", L".tst" }, { B L"a\\v.w", L".tst" },
        { B L"a\\x.y", L".tst" }, { L"C:/t2538/a/one.tst", NULL }, { B L"b\\..\\a\\.\\one.tst", NULL }, { B L"a\\one.tst.", NULL }, { B L"a\\one.tst ", NULL },
        { B L"a", NULL }, { B L"a\\", NULL }, { B L"a\\dir", L".tst" }, { L"C:\\", NULL }, { L"C:here.tst", NULL }, { L"C:only.tst", NULL }, { L"C:here", L".tst" },
        { L"\\\\?\\" B L"a\\one.tst", NULL }, { L"\\\\.\\" B L"a\\one.tst", NULL }, { L"\\\\localhost\\c$\\t2538\\a\\one.tst", NULL },
        { B L"none\\one.tst", NULL }, { B L"a\\none.tst", NULL }, { L"Q:\\none.tst", NULL }, { L"sub\\none.tst", NULL }, { L"\\\\.\\NUL", NULL },
        { L"here.tst", NULL }, { L"only.tst", NULL }, { L"onp1.tst", NULL }, { L"onp2", L".tst" }, { L"dir.tst", NULL }, { L"sub", NULL },
        { L"", NULL }, { L"", L".tst" }, { L".", NULL }, { L"NUL", NULL }, { L"none.tst", NULL }, { NULL, NULL }, { L"onp1.tst ", NULL }, { L"onp1.tst.", NULL },
    };
    static const WCHAR *const ends[][3] = {
        { B L"a;", L"here.tst", NULL }, { B L"a;;", L"here.tst", NULL }, { B L"a;;" B L"b", L"here.tst", NULL }, { L"C:", L"one.tst", NULL },
        { B L"a", L"sub\\", NULL }, { B L"a", L"sub\\", L".tst" }, { NULL, L"sub\\", NULL }, { B L"a", L"sub.d/bare", L".tst" },
        { B L"a", L"sub.d/deep", L".tst" }, { B L"a", L"one.tst  ", NULL }, { B L"a", L"one.tst. .", NULL }, { B L"a", L"one. ", L".tst" },
        { B L"a", L"plain ", NULL }, { B L"a", L"C:", NULL }, { NULL, L"\\", NULL }, { NULL, L".\\here", L".tst" }, { NULL, L"..\\cur\\sub", NULL },
        { B L"a", L"..\\", NULL }, { B L"a", L".\\", NULL }, { B L"a", L"...", NULL }, { NULL, L"\\t2538\\a\\one ", L".tst" },
        { NULL, L"\\t2538\\a\\", L"one.tst" }, { NULL, L"\\t2538\\a\\one", L"" }, { B L"a", L"sub\\..\\one.tst", NULL }, { B L"a", L"./one.tst", NULL },
    };
    static const WCHAR *const system_names[][2] = {
        { L"kernel32.dll", NULL }, { L"kernel32", L".dll" }, { L"KERNEL32.DLL", NULL }, { L"notepad", L".exe" }, { L"drivers\\etc\\hosts", NULL }, { L"hosts", NULL },
    };
    BOOL (WINAPI *off)(PVOID *) = (void *)GetProcAddress(GetModuleHandleA("kernel32"), "Wow64DisableWow64FsRedirection");
    BOOL (WINAPI *on)(PVOID) = (void *)GetProcAddress(GetModuleHandleA("kernel32"), "Wow64RevertWow64FsRedirection");
    WCHAR system[300];
    PVOID old;
    int i;

    /* (Fixed: the machine's own mode and PATH are not Windows' answer.) */
    printf("# %d-bit\n", (int)sizeof(void *) * 8);
    for (i = 0; i < (int)(sizeof folders / sizeof *folders); i++)
        folder(folders[i]);
    for (i = 0; i < (int)(sizeof files / sizeof *files); i++)
        file(files[i]);
    env(L"PATH", B L"p1;" B L"p2");
    env(L"T2538", B L"a");
    cd(B L"cur");

    printf("# the order with no mode set, safe, not safe\n");
    sweep(L"t2538a.tst");
    mode(1);
    sweep(L"t2538b.tst");
    mode(0x10000);
    sweep(L"t2538c.tst");
    printf("# a DLL directory, and the empty one\n");
    dlldir(B L"dll");
    sweep(L"t2538d.tst");
    dlldir(L"");
    sweep(L"t2538e.tst");
    dlldir(NULL);
    env(L"NoDefaultCurrentDirectoryInExePath", L"1");
    sweep(L"t2538f.tst");
    env(L"NoDefaultCurrentDirectoryInExePath", NULL);

    printf("# names with a path given\n");
    for (i = 0; i < (int)(sizeof extended / sizeof *extended); i++)
        s(B L"a;" B L"b", extended[i][0], extended[i][1]);
    printf("# paths\n");
    for (i = 0; i < (int)(sizeof paths / sizeof *paths); i++)
        s(paths[i], L"one.tst", NULL);
    s(B L"with blank", L"blank.tst", NULL);
    s(L"\"" B L"semi;colon\"", L"semi.tst", NULL);
    s(B L"semi;colon", L"semi.tst", NULL);
    s(B L"a", L"here.tst", NULL);
    s(B L"a", L"only.tst", NULL);
    printf("# names with their own path, a search path given\n");
    for (i = 0; i < 39; i++)
        s(B L"a;" B L"b", named[i][0], named[i][1]);
    printf("# no search path\n");
    for (i = 0; i < (int)(sizeof named / sizeof *named); i++)
        s(NULL, named[i][0], named[i][1]);

    printf("# PATH\n");
    env(L"PATH", L";;\"" B L"p1\"; " B L"p2 ;");
    s(NULL, L"onp1.tst", NULL);
    s(NULL, L"onp2.tst", NULL);
    env(L"PATH", L"..\\p1;%T2538%");
    s(NULL, L"onp1.tst", NULL);
    s(NULL, L"two.tst", NULL);
    s(NULL, L"plain", NULL);
    env(L"PATH", NULL);
    s(NULL, L"onp1.tst", NULL);
    s(NULL, L"only.tst", NULL);
    env(L"PATH", B L"p1;" B L"p2");

    printf("# buffers\n");
    {
        static const DWORD rooms[] = { 0, 1, 2, 17, 18, 19, 20 };
        for (i = 0; i < 7; i++)
            ask(B L"a", L"one.tst", NULL, rooms[i], TRUE, TRUE);
        for (i = 0; i < 7; i++)
            ask(NULL, B L"a\\one.tst", NULL, rooms[i], TRUE, TRUE);
    }
    ask(B L"a", L"one.tst", NULL, 0, FALSE, TRUE);
    ask(B L"a", L"one.tst", NULL, 260, TRUE, FALSE);
    ask(B L"a", L"one.tst", NULL, 5, TRUE, FALSE);
    ask(B L"a", L"none.tst", NULL, 0, FALSE, TRUE);
    ask(B L"a", L"none.tst", NULL, 0, FALSE, FALSE);
    ask(B L"a", L"caf\u00E9.tst", NULL, 5, TRUE, TRUE);

    printf("# round 2: ends of paths and names\n");
    for (i = 0; i < (int)(sizeof ends / sizeof *ends); i++)
        s(ends[i][0], ends[i][1], ends[i][2]);
    ask(NULL, L"none.tst", NULL, 1, TRUE, TRUE);
    ask(NULL, L"none.tst", NULL, 0, TRUE, TRUE);
    ask(NULL, L"none.tst", NULL, 0, FALSE, TRUE);
    ask(NULL, L"none.tst", NULL, 0, FALSE, FALSE);
    ask(NULL, L"only.tst", NULL, 5, TRUE, TRUE);
    ask(NULL, L"only.tst", NULL, 0, TRUE, TRUE);
    /* Files whose attributes may not be read. */
    folder(B L"shut");
    file(B L"shut\\shut.tst");
    _wsystem(L"C:\\Windows\\System32\\icacls.exe C:\\t2538\\shut\\shut.tst /inheritance:r /deny *S-1-1-0:(F) >nul");
    _wsystem(L"C:\\Windows\\System32\\icacls.exe C:\\t2538\\shut /inheritance:r /deny *S-1-1-0:(F) >nul");
    SetLastError(0);
    printf("# shut.tst: attributes %#lx", GetFileAttributesW(B L"shut\\shut.tst"));
    printf(", %lu\n", GetLastError());
    s(B L"shut;" B L"a", L"shut.tst", NULL);
    s(B L"shut;" B L"a", L"one.tst", NULL);
    s(NULL, B L"shut\\shut.tst", NULL);

    printf("# the system folders\n");
    GetSystemDirectoryW(system, 300);
    step("# GetSystemDirectory", system);
    file(L"C:\\Windows\\System32\\t2538own.tst");
    for (i = 0; i < (int)(sizeof system_names / sizeof *system_names); i++)
        s(NULL, system_names[i][0], system_names[i][1]);
    s(NULL, L"t2538own.tst", NULL);
    s(L"C:\\Windows\\System32", L"t2538own.tst", NULL);
    s(L"C:\\Windows\\SysWOW64", L"t2538own.tst", NULL);
    s(L"C:\\Windows\\Sysnative", L"t2538own.tst", NULL);
    s(L"C:\\Windows\\Sysnative", L"kernel32.dll", NULL);
    s(NULL, L"C:\\Windows\\System32\\t2538own.tst", NULL);
    s(NULL, L"C:\\Windows\\Sysnative\\kernel32.dll", NULL);
    if (sizeof(void *) == 4 && off(&old)) {
        printf("redirect\toff\n");
        s(NULL, L"t2538own.tst", NULL);
        file(L"C:\\Windows\\System32\\t2538native.tst");
        s(NULL, L"t2538native.tst", NULL);
        s(L"C:\\Windows\\System32", L"t2538native.tst", NULL);
        on(old);
        printf("redirect\ton\n");
        s(NULL, L"t2538native.tst", NULL);
        s(L"C:\\Windows\\System32", L"t2538native.tst", NULL);
        s(L"C:\\Windows\\Sysnative", L"t2538native.tst", NULL);
    }
    {
        /* comctl32 with version 6 active (shell32's manifest 124). */
        ACTCTXW a = { sizeof a };
        ULONG_PTR cookie;
        HANDLE h;
        a.dwFlags = ACTCTX_FLAG_RESOURCE_NAME_VALID | ACTCTX_FLAG_ASSEMBLY_DIRECTORY_VALID;
        a.lpSource = L"shell32.dll";
        a.lpAssemblyDirectory = system;
        a.lpResourceName = MAKEINTRESOURCEW(124);
        h = CreateActCtxW(&a);
        printf("# version 6 active: %d\n", h != INVALID_HANDLE_VALUE && ActivateActCtx(h, &cookie));
        s(NULL, L"comctl32.dll", NULL);
        s(NULL, L"comctl32", L".dll");
        s(L"C:\\Windows\\System32", L"comctl32.dll", NULL);
    }
    return 0;
}
