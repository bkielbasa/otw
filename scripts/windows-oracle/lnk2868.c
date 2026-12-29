/* The shell link's IPropertyStore (#2868): which interfaces a ShellLink
 * answers, GetCount/GetAt/GetValue/SetValue/Commit, what the .lnk holds of
 * them and what another ShellLink reads back.
 * cl /nologo /W3 lnk2868.c ole32.lib oleaut32.lib uuid.lib shell32.lib user32.lib */
#define COBJMACROS
#define INITGUID
#include <windows.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <propsys.h>
#include <stdio.h>

static const struct { const char *name; GUID id; } IIDS[] = {
#define G(n, a, b, c, d0, d1, d2, d3, d4, d5, d6, d7) { n, { a, b, c, { d0, d1, d2, d3, d4, d5, d6, d7 } } }
    G("IUnknown", 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IShellLinkA", 0x000214EE, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IShellLinkW", 0x000214F9, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IPersist", 0x0000010C, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IPersistFile", 0x0000010B, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IPersistStream", 0x00000109, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IPersistStreamInit", 0x7FD52380, 0x4E07, 0x101B, 0xAE, 0x2D, 0x08, 0x00, 0x2B, 0x2E, 0xC7, 0x13),
    G("IPersistPropertyBag", 0x37D84F60, 0x42CB, 0x11CE, 0x81, 0x35, 0x00, 0xAA, 0x00, 0x4B, 0xB8, 0x51),
    G("IPropertyStore", 0x886D8EEB, 0x8CF2, 0x4446, 0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99),
    G("IPropertyStoreCache", 0x3017056D, 0x9A91, 0x4E90, 0x93, 0x7D, 0x74, 0x6C, 0x72, 0xAB, 0xBF, 0x4F),
    G("INamedPropertyStore", 0x71604B0F, 0x97B0, 0x4764, 0x85, 0x77, 0x2F, 0x13, 0xE9, 0x8A, 0x14, 0x22),
    G("IPropertyStoreCapabilities", 0xC8E2D566, 0x186E, 0x4D49, 0xBF, 0x41, 0x69, 0x09, 0xEA, 0xD5, 0x6A, 0xCC),
    G("IShellLinkDataList", 0x45E2B4AE, 0xB1C3, 0x11D0, 0xB9, 0x2F, 0x00, 0xA0, 0xC9, 0x03, 0x12, 0xE1),
    G("IObjectWithSite", 0xFC4801A3, 0x2BA9, 0x11CF, 0xA2, 0x29, 0x00, 0xAA, 0x00, 0x3D, 0x73, 0x52),
    G("IShellExtInit", 0x000214E8, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IContextMenu", 0x000214E4, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IExtractIconW", 0x000214FA, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IDropTarget", 0x00000122, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IMarshal", 0x00000003, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46),
    G("IServiceProvider", 0x6D5140C1, 0x7436, 0x11CE, 0x80, 0x34, 0x00, 0xAA, 0x00, 0x60, 0x09, 0xFA),
};

static const GUID APP = { 0x9F4C2855, 0x9F79, 0x4B39, { 0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3 } };
static const GUID OWN = { 0x11223344, 0x5566, 0x7788, { 1, 2, 3, 4, 5, 6, 7, 8 } };
static GUID TOAST = { 0xA1B2C3D4, 0x1111, 0x2222, { 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA } };

static void hex(const BYTE *p, DWORD n)
{
    DWORD i;
    for (i = 0; i < n; i++)
        printf("%02x", p[i]);
}

static PROPERTYKEY key(const GUID *f, DWORD pid)
{
    PROPERTYKEY k;
    k.fmtid = *f;
    k.pid = pid;
    return k;
}

static void value(const char *tag, IPropertyStore *ps, PROPERTYKEY k)
{
    PROPVARIANT v;
    HRESULT hr;
    memset(&v, 0x5A, sizeof v);
    hr = IPropertyStore_GetValue(ps, &k, &v);
    printf("%s hr=%08lx vt=%u", tag, (unsigned long)hr, v.vt);
    if (hr >= 0) {
        if (v.vt == VT_LPWSTR || v.vt == VT_BSTR)
            printf(" s=%ls", v.pwszVal);
        else if (v.vt == VT_CLSID)
            printf(" g="), hex((BYTE *)v.puuid, 16);
        else if (v.vt == VT_BOOL)
            printf(" b=%d", v.boolVal);
        else if (v.vt != VT_EMPTY)
            printf(" u=%lu", v.ulVal);
    }
    printf("\n");
}

static void list(const char *tag, IPropertyStore *ps)
{
    DWORD n = 0xdead, i;
    HRESULT hr = IPropertyStore_GetCount(ps, &n);
    PROPERTYKEY k;
    printf("%s count hr=%08lx n=%lu\n", tag, (unsigned long)hr, n);
    for (i = 0; i <= n && i < 12; i++) {
        memset(&k, 0x5A, sizeof k);
        hr = IPropertyStore_GetAt(ps, i, &k);
        printf("%s at %lu hr=%08lx fmtid=", tag, i, (unsigned long)hr);
        hex((BYTE *)&k.fmtid, 16);
        printf(" pid=%lu\n", k.pid);
        if (hr >= 0 && i < n)
            value(tag, ps, k);
    }
}

static void set(const char *tag, IPropertyStore *ps, const GUID *f, DWORD pid, PROPVARIANT *v)
{
    PROPERTYKEY k = key(f, pid);
    HRESULT hr = IPropertyStore_SetValue(ps, &k, v);
    printf("%s set pid=%lu vt=%u hr=%08lx\n", tag, pid, v->vt, (unsigned long)hr);
    value(tag, ps, k);
}

static void dirty(const char *tag, IUnknown *u)
{
    IPersistFile *pf;
    if (IUnknown_QueryInterface(u, &IID_IPersistFile, (void **)&pf) >= 0) {
        printf("%s dirty=%08lx\n", tag, (unsigned long)IPersistFile_IsDirty(pf));
        IPersistFile_Release(pf);
    }
}

/* The extra data blocks of a saved link: every block's signature and size,
 * the property store block whole. */
static void blocks(const char *tag, const WCHAR *path)
{
    static BYTE b[65536];
    DWORD n = 0, flags, at = 0x4c, size, sig, i;
    HANDLE f = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (f == INVALID_HANDLE_VALUE) {
        printf("%s no file\n", tag);
        return;
    }
    ReadFile(f, b, sizeof b, &n, NULL);
    CloseHandle(f);
    flags = *(DWORD *)(b + 20);
    printf("%s file flags=%08lx\n", tag, flags);
    if (flags & 1)
        at += 2 + *(WORD *)(b + at);
    if (flags & 2)
        at += *(DWORD *)(b + at);
    for (i = 4; i <= 0x40; i <<= 1)
        if (flags & i)
            at += 2 + *(WORD *)(b + at) * ((flags & 0x80) ? 2 : 1);
    while (at + 4 <= n) {
        size = *(DWORD *)(b + at);
        if (size < 8 || at + size > n)
            break;
        sig = *(DWORD *)(b + at + 4);
        printf("%s block sig=%08lx size=%lu", tag, sig, size);
        if (sig == 0xA0000009)
            printf(" hex="), hex(b + at, size);
        printf("\n");
        at += size;
    }
    printf("%s end at=%lu of=%lu\n", tag, at + 4, n);
}

static IUnknown *create(void)
{
    IUnknown *u = NULL;
    CoCreateInstance(&CLSID_ShellLink, NULL, CLSCTX_INPROC_SERVER, &IID_IUnknown, (void **)&u);
    return u;
}

static void save(const char *tag, IUnknown *u, const WCHAR *path)
{
    IPersistFile *pf;
    LPOLESTR cur = NULL;
    HRESULT hr;
    IUnknown_QueryInterface(u, &IID_IPersistFile, (void **)&pf);
    hr = IPersistFile_Save(pf, path, TRUE);
    printf("%s save hr=%08lx\n", tag, (unsigned long)hr);
    hr = IPersistFile_GetCurFile(pf, &cur);
    printf("%s curfile hr=%08lx same=%d\n", tag, (unsigned long)hr, cur && !lstrcmpiW(cur, path));
    IPersistFile_Release(pf);
    dirty(tag, u);
    blocks(tag, path);
}

static void reload(const char *tag, const WCHAR *path, DWORD mode)
{
    IUnknown *u = create();
    IPersistFile *pf;
    IPropertyStore *ps;
    PROPVARIANT v;
    HRESULT hr;
    IUnknown_QueryInterface(u, &IID_IPersistFile, (void **)&pf);
    hr = IPersistFile_Load(pf, path, mode);
    printf("%s load mode=%lu hr=%08lx\n", tag, mode, (unsigned long)hr);
    IUnknown_QueryInterface(u, &IID_IPropertyStore, (void **)&ps);
    list(tag, ps);
    v.vt = VT_UI4;
    v.ulVal = 7;
    set(tag, ps, &OWN, 3, &v);
    printf("%s commit hr=%08lx\n", tag, (unsigned long)IPropertyStore_Commit(ps));
    IPropertyStore_Release(ps);
    IPersistFile_Release(pf);
    IUnknown_Release(u);
}

int wmain(int argc, wchar_t **argv)
{
    WCHAR dir[MAX_PATH], p1[MAX_PATH], p2[MAX_PATH], p3[MAX_PATH];
    IUnknown *u, *v1, *v2;
    IPropertyStore *ps;
    IShellLinkW *sl;
    PROPVARIANT v;
    BSTR text;
    int i;

    CoInitialize(NULL);
    printf("bits %d sizeof_propvariant %u\n", (int)sizeof(void *) * 8, (unsigned)sizeof(PROPVARIANT));
    GetTempPathW(MAX_PATH, dir);
    wsprintfW(p1, L"%slnk2868-plain.lnk", dir);
    wsprintfW(p2, L"%slnk2868-props.lnk", dir);
    wsprintfW(p3, L"%slnk2868-nocommit.lnk", dir);
    u = create();
    for (i = 0; i < (int)(sizeof IIDS / sizeof *IIDS); i++) {
        void *p = NULL;
        HRESULT hr = IUnknown_QueryInterface(u, &IIDS[i].id, &p);
        printf("qi %s hr=%08lx\n", IIDS[i].name, (unsigned long)hr);
        if (p)
            IUnknown_Release((IUnknown *)p);
    }
    IUnknown_QueryInterface(u, &IID_IPropertyStore, (void **)&ps);
    IPropertyStore_QueryInterface(ps, &IID_IUnknown, (void **)&v1);
    IUnknown_QueryInterface(u, &IID_IUnknown, (void **)&v2);
    printf("identity %d\n", v1 == v2);
    list("new", ps);
    value("new aumid", ps, key(&APP, 5));
    dirty("new", u);
    printf("new commit hr=%08lx\n", (unsigned long)IPropertyStore_Commit(ps));
    dirty("new committed", u);
    IUnknown_QueryInterface(u, &IID_IShellLinkW, (void **)&sl);
    IShellLinkW_SetPath(sl, L"C:\\Windows\\notepad.exe");
    list("path", ps);
    save("plain", u, p1);
    reload("plain", p1, 0);
    IUnknown_Release(u);

    u = create();
    IUnknown_QueryInterface(u, &IID_IShellLinkW, (void **)&sl);
    IShellLinkW_SetPath(sl, L"C:\\Windows\\notepad.exe");
    IUnknown_QueryInterface(u, &IID_IPropertyStore, (void **)&ps);
    save("before", u, p2);
    v.vt = VT_BOOL;
    v.boolVal = VARIANT_TRUE;
    set("s", ps, &APP, 9, &v);
    dirty("s after set", u);
    text = SysAllocString(L"Vendor.App.1");
    v.vt = VT_BSTR;
    v.bstrVal = text;
    set("s", ps, &APP, 5, &v);
    v.vt = VT_CLSID;
    v.puuid = &TOAST;
    set("s", ps, &APP, 26, &v);
    v.vt = VT_BOOL;
    v.boolVal = VARIANT_TRUE;
    set("s", ps, &APP, 8, &v);
    v.vt = VT_UI4;
    v.ulVal = 1;
    set("s", ps, &APP, 12, &v);
    list("s", ps);
    printf("s commit hr=%08lx\n", (unsigned long)IPropertyStore_Commit(ps));
    dirty("s committed", u);
    printf("s commit again hr=%08lx\n", (unsigned long)IPropertyStore_Commit(ps));
    save("props", u, p2);
    reload("props", p2, 0);
    reload("propsrw", p2, 2);
    IUnknown_Release(u);

    /* Types, removal and an own format id. */
    u = create();
    IUnknown_QueryInterface(u, &IID_IShellLinkW, (void **)&sl);
    IShellLinkW_SetPath(sl, L"C:\\Windows\\notepad.exe");
    IUnknown_QueryInterface(u, &IID_IPropertyStore, (void **)&ps);
    v.vt = VT_LPWSTR;
    v.pwszVal = L"Abc";
    set("t wstr", ps, &APP, 5, &v);
    v.vt = VT_LPSTR;
    v.pszVal = "Ansi.Id";
    set("t str", ps, &APP, 5, &v);
    v.vt = VT_UI4;
    v.ulVal = 42;
    set("t num", ps, &APP, 5, &v);
    v.vt = VT_EMPTY;
    set("t empty", ps, &APP, 5, &v);
    list("t removed", ps);
    v.vt = VT_UI4;
    v.ulVal = 0x01020304;
    set("t own", ps, &OWN, 2, &v);
    v.vt = VT_LPWSTR;
    v.pwszVal = L"xy";
    set("t own", ps, &OWN, 100, &v);
    v.vt = VT_BOOL;
    v.boolVal = VARIANT_FALSE;
    set("t false", ps, &APP, 9, &v);
    v.vt = VT_LPWSTR;
    v.pwszVal = L"";
    set("t blank", ps, &APP, 5, &v);
    list("t", ps);
    save("nocommit", u, p3);
    reload("nocommit", p3, 0);
    IUnknown_Release(u);

    /* A file given on the command line: what Windows reads of it. */
    if (argc > 1) {
        reload("otw", argv[1], 0);
        u = create();
        {
            IPersistFile *pf;
            WCHAR got[MAX_PATH] = L"";
            IUnknown_QueryInterface(u, &IID_IPersistFile, (void **)&pf);
            IPersistFile_Load(pf, argv[1], 0);
            IUnknown_QueryInterface(u, &IID_IShellLinkW, (void **)&sl);
            printf("otw path hr=%08lx", (unsigned long)IShellLinkW_GetPath(sl, got, MAX_PATH, NULL, 0));
            printf(" %ls\n", got);
        }
    }
    DeleteFileW(p1);
    DeleteFileW(p2);
    DeleteFileW(p3);
    printf("done\n");
    return 0;
}
