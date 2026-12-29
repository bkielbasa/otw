/* What Windows answers for what LibreOffice 26.8.3 asks as it opens and
 * saves a document (#2646, #2712).
 *
 * - uni-*: WNetGetUniversalNameW/A of a path of a local drive, a drive that
 *   is not there, a UNC path, a name with no drive, and of a drive mapped to
 *   \\localhost\C$; each level; each buffer size. The strings, and where
 *   they lie in the buffer.
 * - res-*: WNetGetResourceInformationW/A of the same names: the NETRESOURCE
 *   it fills, the "system" part, each buffer size.
 * - arr-*: SHCreateShellItemArrayFromShellItem of a file's item, each
 *   interface, a NULL item and a NULL out pointer; the array's count, item,
 *   attributes and what is counted on the item.
 *
 * Each result is followed by GetLastError (set to 48879 before the call).
 *
 * cl /nologo /W3 /MT lo2712.c mpr.lib ole32.lib shell32.lib uuid.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define COBJMACROS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <winnetwk.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <stdio.h>
#include <string.h>

#define FILL 0xCC
static union { BYTE b[65536]; ULONGLONG align; } room;

static void showw(const WCHAR *s) {
    if (!s) { printf("NULL"); return; }
    putchar('"');
    for (; *s; s++) {
        if (*s == '\\') printf("\\\\");
        else if (*s < 32 || *s > 126) printf("\\u%04x", *s);
        else putchar((char)*s);
    }
    putchar('"');
}

static void showa(const char *s) {
    if (!s) { printf("NULL"); return; }
    putchar('"');
    for (; *s; s++) {
        if (*s == '\\') printf("\\\\");
        else if (*s < 32 || *s > 126) printf("\\x%02x", (unsigned char)*s);
        else putchar(*s);
    }
    putchar('"');
}

/* A string of the buffer: its text and its offset. */
static void text(const char *key, const void *p, DWORD size, int wide) {
    const BYTE *at = (const BYTE *)p;
    printf(" %s=", key);
    if (!p) { printf("NULL"); return; }
    if (at < room.b || at >= room.b + size) { printf("outside"); return; }
    if (wide) showw((const WCHAR *)p); else showa((const char *)p);
    printf("@%u", (unsigned)(at - room.b));
}

static int touched(void) {
    for (int i = 0; i < 4096; i++) if (room.b[i] != FILL) return 1;
    return 0;
}

/* WNetGetUniversalName; `given` 0xFFFFFFFF: a NULL size. */
static DWORD universal(const char *tag, const WCHAR *path, DWORD level, DWORD given, int buffer, int wide) {
    DWORD size = given, r;
    char narrow[512];
    if (path) WideCharToMultiByte(CP_ACP, 0, path, -1, narrow, sizeof narrow, 0, 0);
    memset(room.b, FILL, sizeof room.b);
    printf("uni-%s-%c level=%u size=%d buffer=%d ", tag, wide ? 'w' : 'a', (unsigned)level, (int)given, buffer);
    fflush(stdout);
    SetLastError(48879);
    __try {
        if (wide) r = WNetGetUniversalNameW(path, level, buffer ? room.b : 0, given == 0xFFFFFFFF ? 0 : &size);
        else r = WNetGetUniversalNameA(path ? narrow : 0, level, buffer ? room.b : 0, given == 0xFFFFFFFF ? 0 : &size);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("-> exception %#x\n", (unsigned)GetExceptionCode());
        return 0;
    }
    printf("-> %u le=%u size=%d touched=%d", (unsigned)r, (unsigned)GetLastError(), (int)size, touched());
    if (r == 0 && buffer) {
        void **p = (void **)room.b;
        text("universal", p[0], given, wide);
        if (level == 2) {
            text("connection", p[1], given, wide);
            text("remaining", p[2], given, wide);
        }
    }
    printf("\n");
    return size;
}

static DWORD resource(const char *tag, const WCHAR *remote, DWORD type, const WCHAR *provider, DWORD given, int buffer, int wide) {
    NETRESOURCEW w;
    NETRESOURCEA a;
    char narrow[512], nprovider[512];
    void *system = (void *)(ULONG_PTR)0x77;
    DWORD size = given, r;
    memset(&w, 0, sizeof w);
    memset(&a, 0, sizeof a);
    if (remote) WideCharToMultiByte(CP_ACP, 0, remote, -1, narrow, sizeof narrow, 0, 0);
    if (provider) WideCharToMultiByte(CP_ACP, 0, provider, -1, nprovider, sizeof nprovider, 0, 0);
    w.dwType = a.dwType = type;
    w.lpRemoteName = (WCHAR *)remote;
    a.lpRemoteName = remote ? narrow : 0;
    w.lpProvider = (WCHAR *)provider;
    a.lpProvider = provider ? nprovider : 0;
    memset(room.b, FILL, sizeof room.b);
    printf("res-%s-%c type=%u size=%d buffer=%d ", tag, wide ? 'w' : 'a', (unsigned)type, (int)given, buffer);
    fflush(stdout);
    SetLastError(48879);
    __try {
        if (wide) r = WNetGetResourceInformationW(&w, buffer ? room.b : 0, given == 0xFFFFFFFF ? 0 : &size, (WCHAR **)&system);
        else r = WNetGetResourceInformationA(&a, buffer ? room.b : 0, given == 0xFFFFFFFF ? 0 : &size, (char **)&system);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("-> exception %#x\n", (unsigned)GetExceptionCode());
        return 0;
    }
    printf("-> %u le=%u size=%d touched=%d", (unsigned)r, (unsigned)GetLastError(), (int)size, touched());
    if (r == 0 && buffer) {
        NETRESOURCEW *f = (NETRESOURCEW *)room.b;
        printf(" scope=%u type=%u display=%u usage=%#x", (unsigned)f->dwScope, (unsigned)f->dwType, (unsigned)f->dwDisplayType, (unsigned)f->dwUsage);
        text("local", f->lpLocalName, given, wide);
        text("remote", f->lpRemoteName, given, wide);
        /* (Windows' own wording: how long it is, and where.) */
        if (!f->lpComment) printf(" comment=NULL");
        else printf(" comment=len%u@%u", (unsigned)(wide ? wcslen(f->lpComment) : strlen((const char *)f->lpComment)), (unsigned)((BYTE *)f->lpComment - room.b));
        text("provider", f->lpProvider, given, wide);
        text("system", system, given, wide);
    } else {
        printf(" system=%s", system == (void *)(ULONG_PTR)0x77 ? "untouched" : system ? "set" : "NULL");
    }
    printf("\n");
    return size;
}

static const struct { const char *tag; const WCHAR *path; } NAMES[] = {
    {"file", L"C:\\Windows\\win.ini"},
    {"folder", L"C:\\Windows"},
    {"none", L"C:\\Windows\\no-such-file.odt"},
    {"root", L"C:\\"},
    {"drive", L"C:"},
    {"missing", L"Q:\\none.odt"},
    {"missingdrive", L"Q:"},
    {"unc", L"\\\\localhost\\C$\\Windows\\win.ini"},
    {"share", L"\\\\localhost\\C$"},
    {"noshare", L"\\\\localhost\\no-such-share\\a.odt"},
    {"server", L"\\\\localhost"},
    {"relative", L"a.odt"},
    {"rooted", L"\\Windows"},
    {"slashes", L"C:/Windows/win.ini"},
    {"uncslashes", L"//localhost/C$/Windows"},
    {"shareslash", L"\\\\localhost\\C$\\"},
    {"serverslash", L"\\\\localhost\\"},
    {"noserver", L"\\\\no-such-server-2712\\share\\a.odt"},
    {"noserveralone", L"\\\\no-such-server-2712"},
    {"long", L"\\\\?\\C:\\Windows"},
    {"longunc", L"\\\\?\\UNC\\localhost\\C$\\Windows"},
    {"polish", L"C:\\Za\x017C\x00F3\x0142\x0107.odt"},
    {"empty", L""},
    {"null", 0},
};

static void names(const char *before) {
    char tag[64];
    for (int wide = 1; wide >= 0; wide--) {
        for (int i = 0; i < (int)(sizeof NAMES / sizeof *NAMES); i++) {
            sprintf(tag, "%s%s", before, NAMES[i].tag);
            for (DWORD level = 1; level <= 2; level++) universal(tag, NAMES[i].path, level, 4096, 1, wide);
            for (DWORD type = 0; type <= 1; type++) resource(tag, NAMES[i].path, type, 0, 4096, 1, wide);
        }
    }
}

static void sizes(void) {
    for (int wide = 1; wide >= 0; wide--) {
        /* A local path: which is told first, the size or the drive. */
        universal("sizes-local", L"C:\\Windows", 1, 0, 1, wide);
        universal("sizes-local", L"C:\\Windows", 1, 0, 0, wide);
        universal("sizes-local", L"C:\\Windows", 1, 0xFFFFFFFF, 1, wide);
        universal("sizes-local", L"C:\\Windows", 0, 4096, 1, wide);
        universal("sizes-local", L"C:\\Windows", 3, 4096, 1, wide);
        universal("sizes-missing", L"Q:\\a", 1, 0, 1, wide);
        universal("sizes-unc", L"\\\\localhost\\C$\\Windows", 1, 0, 1, wide);
        DWORD need = resource("sizes-unc", L"\\\\localhost\\C$\\Windows", 0, 0, 0, 1, wide);
        if (need > 0 && need < 4096) {
            resource("sizes-unc", L"\\\\localhost\\C$\\Windows", 0, 0, need - 1, 1, wide);
            resource("sizes-unc", L"\\\\localhost\\C$\\Windows", 0, 0, need, 1, wide);
        }
        resource("sizes-unc", L"\\\\localhost\\C$\\Windows", 0, 0, 0, 0, wide);
        resource("sizes-unc", L"\\\\localhost\\C$\\Windows", 0, 0, 0xFFFFFFFF, 1, wide);
        resource("sizes-local", L"C:\\Windows", 0, 0, 0, 1, wide);
        resource("sizes-local", L"C:\\Windows", 0, 0, 0, 0, wide);
        resource("sizes-local", L"C:\\Windows", 0, 0, 0xFFFFFFFF, 1, wide);
        resource("type2-unc", L"\\\\localhost\\C$\\Windows", 2, 0, 4096, 1, wide);
        resource("type9-unc", L"\\\\localhost\\C$\\Windows", 9, 0, 4096, 1, wide);
        resource("provider-unc", L"\\\\localhost\\C$\\Windows", 0, L"No Such Provider", 4096, 1, wide);
    }
}

static void mapped(void) {
    NETRESOURCEW r;
    memset(&r, 0, sizeof r);
    r.dwType = RESOURCETYPE_DISK;
    r.lpLocalName = L"Z:";
    r.lpRemoteName = L"\\\\localhost\\C$";
    DWORD e = WNetAddConnection2W(&r, 0, 0, 0);
    printf("map Z: -> %u\n", (unsigned)e);
    if (e) return;
    for (int wide = 1; wide >= 0; wide--) {
        static const struct { const char *tag; const WCHAR *path; } ON[] = {
            {"zfile", L"Z:\\Windows\\win.ini"}, {"znone", L"Z:\\no\\such.odt"}, {"zroot", L"Z:\\"}, {"zdrive", L"Z:"}, {"zlower", L"z:\\Windows"},
            {"znoslash", L"Z:Windows"}, {"zforward", L"Z:/Windows/win.ini"}, {"zdots", L"Z:\\Windows\\..\\a.odt"},
        };
        universal("znosize", L"Z:\\Windows", 1, 0xFFFFFFFF, 1, wide);
        universal("znobuffer", L"Z:\\Windows", 1, 4096, 0, wide);
        for (int i = 0; i < 8; i++) {
            for (DWORD level = 1; level <= 2; level++) universal(ON[i].tag, ON[i].path, level, 4096, 1, wide);
            resource(ON[i].tag, ON[i].path, 0, 0, 4096, 1, wide);
        }
        for (DWORD level = 1; level <= 2; level++) {
            DWORD need = universal("zsizes", L"Z:\\Windows", level, 0, 1, wide);
            if (need > 0 && need < 4096) {
                universal("zsizes", L"Z:\\Windows", level, need - 1, 1, wide);
                universal("zsizes", L"Z:\\Windows", level, need, 1, wide);
            }
            universal("zsizes", L"Z:\\Windows", level, 0, 0, wide);
        }
    }
    printf("unmap -> %u\n", (unsigned)WNetCancelConnection2W(L"Z:", 0, TRUE));
}

static ULONG refs(IShellItem *item) {
    IShellItem_AddRef(item);
    return IShellItem_Release(item);
}

static void arrays(void) {
    static const GUID OTHER = {0x12345678, 0x1234, 0x1234, {1, 2, 3, 4, 5, 6, 7, 8}};
    static const struct { const char *tag; const WCHAR *path; } ITEMS[] = {{"file", L"C:\\Windows\\win.ini"}, {"folder", L"C:\\Windows"}};
    CoInitializeEx(0, COINIT_APARTMENTTHREADED);
    for (int i = 0; i < 2; i++) {
        IShellItem *item = 0;
        IShellItemArray *array = 0;
        SHCreateItemFromParsingName(ITEMS[i].path, 0, &IID_IShellItem, (void **)&item);
        ULONG before = refs(item);
        HRESULT hr = SHCreateShellItemArrayFromShellItem(item, &IID_IShellItemArray, (void **)&array);
        printf("arr-%s -> %#x array=%s refs=%+d\n", ITEMS[i].tag, (unsigned)hr, array ? "set" : "NULL", (int)(refs(item) - before));
        if (!array) continue;
        DWORD count = 99;
        hr = IShellItemArray_GetCount(array, &count);
        printf("arr-%s count -> %#x %u\n", ITEMS[i].tag, (unsigned)hr, (unsigned)count);
        for (DWORD at = 0; at < 2; at++) {
            IShellItem *got = (IShellItem *)(ULONG_PTR)0x77;
            hr = IShellItemArray_GetItemAt(array, at, &got);
            printf("arr-%s item%u -> %#x %s", ITEMS[i].tag, (unsigned)at, (unsigned)hr, got == item ? "same" : !got ? "NULL" : got == (IShellItem *)(ULONG_PTR)0x77 ? "untouched" : "another");
            if (hr == S_OK) {
                WCHAR *name = 0;
                IShellItem_GetDisplayName(got, SIGDN_FILESYSPATH, &name);
                printf(" path="); showw(name);
                CoTaskMemFree(name);
                IShellItem_GetDisplayName(got, SIGDN_URL, &name);
                printf(" url="); showw(name);
                CoTaskMemFree(name);
                IShellItem_Release(got);
            }
            printf("\n");
        }
        for (int flags = 1; flags <= 3; flags++) {
            SFGAOF attributes = 0xDEAD;
            hr = IShellItemArray_GetAttributes(array, (SIATTRIBFLAGS)flags, SFGAO_FOLDER | SFGAO_FILESYSTEM | SFGAO_STREAM, &attributes);
            printf("arr-%s attributes%d -> %#x %#x\n", ITEMS[i].tag, flags, (unsigned)hr, (unsigned)attributes);
        }
        IEnumShellItems *list = 0;
        hr = IShellItemArray_EnumItems(array, &list);
        printf("arr-%s enum -> %#x %s", ITEMS[i].tag, (unsigned)hr, list ? "set" : "NULL");
        if (list) {
            for (int n = 0; n < 2; n++) {
                IShellItem *got = 0;
                ULONG fetched = 9;
                hr = IEnumShellItems_Next(list, 1, &got, &fetched);
                printf(" next=%#x/%u/%s", (unsigned)hr, (unsigned)fetched, got ? "set" : "NULL");
                if (got) IShellItem_Release(got);
            }
            IEnumShellItems_Release(list);
        }
        printf("\n");
        printf("arr-%s released -> %u refs=%+d\n", ITEMS[i].tag, (unsigned)IShellItemArray_Release(array), (int)(refs(item) - before));
        IShellItem_Release(item);
    }
    IShellItem *item = 0;
    SHCreateItemFromParsingName(L"C:\\Windows", 0, &IID_IShellItem, (void **)&item);
    static const struct { const char *tag; const IID *iid; } ASKED[] = {{"unknown", &IID_IUnknown}, {"item", &IID_IShellItem}, {"other", &OTHER}};
    for (int i = 0; i < 3; i++) {
        IUnknown *out = (IUnknown *)(ULONG_PTR)0x77;
        HRESULT hr = SHCreateShellItemArrayFromShellItem(item, ASKED[i].iid, (void **)&out);
        printf("arr-iid-%s -> %#x %s\n", ASKED[i].tag, (unsigned)hr, !out ? "NULL" : out == (IUnknown *)(ULONG_PTR)0x77 ? "untouched" : "set");
        if (SUCCEEDED(hr) && out) IUnknown_Release(out);
    }
    fflush(stdout);
    __try {
        IUnknown *out = (IUnknown *)(ULONG_PTR)0x77;
        HRESULT hr = SHCreateShellItemArrayFromShellItem(0, &IID_IShellItemArray, (void **)&out);
        printf("arr-null-item -> %#x %s\n", (unsigned)hr, !out ? "NULL" : out == (IUnknown *)(ULONG_PTR)0x77 ? "untouched" : "set");
    } __except (EXCEPTION_EXECUTE_HANDLER) { printf("arr-null-item -> exception %#x\n", (unsigned)GetExceptionCode()); }
    fflush(stdout);
    __try {
        HRESULT hr = SHCreateShellItemArrayFromShellItem(item, &IID_IShellItemArray, 0);
        printf("arr-null-out -> %#x\n", (unsigned)hr);
    } __except (EXCEPTION_EXECUTE_HANDLER) { printf("arr-null-out -> exception %#x\n", (unsigned)GetExceptionCode()); }
}

int main(void) {
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    names("");
    sizes();
    mapped();
    arrays();
    printf("done\n");
    return 0;
}
