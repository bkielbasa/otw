/* What the COM entry points of the system DLLs answer (#2488): which of
 * DllGetClassObject, DllCanUnloadNow, DllRegisterServer and
 * DllUnregisterServer each has, which DLL serves the classes OTW
 * implements, and how the class objects behave.
 *
 *   cl /nologo /W3 /MT fact2488.c ole32.lib advapi32.lib
 *   fact2488.exe            every DLL, each in a process of its own
 *   fact2488.exe register   DllRegisterServer of the few DLLs that
 *                           Microsoft documents registering again
 *
 * notes/fact2488.md says what each line is.
 */
#define COBJMACROS
#define INITGUID
#include <windows.h>
#include <objbase.h>
#include <ocidl.h>
#include <stdio.h>
#include <string.h>

typedef HRESULT (STDAPICALLTYPE *GETCLASS)(REFCLSID, REFIID, void **);
typedef HRESULT (STDAPICALLTYPE *NOARGS)(void);

static const char *DLLS[] = {
    "avifil32.dll", "bcp47langs.dll", "bluetoothapis.dll", "clbcatq.dll", "combase.dll", "comdlg32.dll",
    "comsvcs.dll", "coremessaging.dll", "cryptnet.dll", "cryptui.dll", "dcomp.dll", "ddraw.dll", "dinput.dll",
    "dinput8.dll", "dsound.dll", "dwmapi.dll", "esent.dll", "evr.dll", "faultrep.dll", "hlink.dll", "ieframe.dll",
    "iertutil.dll", "mapi32.dll", "mf.dll", "mfplay.dll", "mfreadwrite.dll", "mlang.dll", "mmdevapi.dll",
    "mscms.dll", "mscoree.dll", "msctf.dll", "mshtml.dll", "msi.dll", "ole32.dll", "oleacc.dll", "oleaut32.dll",
    "olepro32.dll", "propsys.dll", "rpcrt4.dll", "rsaenh.dll", "shcore.dll", "shdocvw.dll", "shell32.dll",
    "shlwapi.dll", "twinapi.dll", "uiautomationcore.dll", "urlmon.dll", "userenv.dll", "uxtheme.dll", "vssapi.dll",
    "wimgapi.dll", "windows.storage.dll", "windowscodecs.dll", "winhttp.dll", "wininet.dll", "wintrust.dll",
    "wintypes.dll",
    /* Not in OTW's list of DLLs, but servers of classes OTW has. */
    "comcat.dll", "devenum.dll", "explorerframe.dll", "msxml3.dll", "msxml6.dll", "netprofm.dll", "quartz.dll",
    "taskschd.dll",
};

/* DllRegisterServer writes the DLL's own registration again; Microsoft's
 * instructions for repairing Windows call it for these. */
static const char *REGISTER[] = {"ole32.dll", "oleaut32.dll", "shell32.dll", "urlmon.dll", "wintrust.dll", "rsaenh.dll"};

static const struct { const char *name; const wchar_t *text; } CLASSES[] = {
    {"FileMoniker", L"{00000303-0000-0000-C000-000000000046}"},
    {"ItemMoniker", L"{00000304-0000-0000-C000-000000000046}"},
    {"AntiMoniker", L"{00000305-0000-0000-C000-000000000046}"},
    {"PointerMoniker", L"{00000306-0000-0000-C000-000000000046}"},
    {"CompositeMoniker", L"{00000309-0000-0000-C000-000000000046}"},
    {"ClassMoniker", L"{0000031A-0000-0000-C000-000000000046}"},
    {"NewMoniker", L"{ECABAFC6-7F19-11D2-978E-0000F8757E2A}"},
    {"GlobalInterfaceTable", L"{00000323-0000-0000-C000-000000000046}"},
    {"DragDropHelper", L"{4657278A-411B-11D2-839A-00C04FD918D0}"},
    {"CategoryManager", L"{0002E005-0000-0000-C000-000000000046}"},
    {"DOMDocument", L"{2933BF90-7B36-11D2-B20E-00C04F983E60}"},
    {"DOMDocument30", L"{F5078F32-C551-11D3-89B9-0000F81FE221}"},
    {"DOMDocument40", L"{88D969C0-F192-11D4-A65F-0040963251E5}"},
    {"DOMDocument60", L"{88D96A05-F192-11D4-A65F-0040963251E5}"},
    {"DOMDocument26", L"{F6D90F11-9C73-11D3-B32E-00C04F990BB4}"},
    {"FreeThreadedDOMDocument", L"{2933BF91-7B36-11D2-B20E-00C04F983E60}"},
    {"TaskScheduler", L"{0F87369F-A4E5-4CFC-BD3E-73E6154572DD}"},
    {"NetworkListManager", L"{DCB00C01-570F-4A9B-8D69-199FDBA5723B}"},
    {"SystemDeviceEnum", L"{62BE5D10-60EB-11D0-BD3B-00A0C911CE86}"},
    {"MMDeviceEnumerator", L"{BCDE0395-E52F-467C-8E3D-C4579291692E}"},
    {"DirectSound", L"{47D4D946-62E8-11CF-93BC-444553540000}"},
    {"DirectSound8", L"{3901CC3F-84B5-4FA4-BA35-AA8172B8A09B}"},
    {"WebBrowser", L"{8856F961-340A-11D0-A96B-00C04FD705A2}"},
    {"WebBrowserV1", L"{EAB22AC3-30C1-11CF-A7EB-0000C05BAE0B}"},
    {"AppAssoc", L"{591209C7-767B-42B2-9FBA-44EE4615F2C7}"},
    {"AppAssocUI", L"{1968106D-F3B5-44CF-890E-116FCB9ECEF1}"},
    {"TaskbarList", L"{56FDF344-FD6D-11D0-958A-006097C9A090}"},
    {"ShellLink", L"{00021401-0000-0000-C000-000000000046}"},
    {"FileOpenDialog", L"{DC1C5A9C-E88A-4DDE-A5A1-60F82A20AEF7}"},
    {"FileSaveDialog", L"{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}"},
    {"ImagingFactory", L"{CACAF262-9370-4615-A13B-9F5539DA4C0A}"},
    {"ImagingFactory2", L"{317D06E8-5F24-433D-BDF7-79CE68D8ABC2}"},
    {"FilterGraph", L"{E436EBB3-524F-11CE-9F53-0020AF0BA770}"},
    {"FilterGraphNoThread", L"{E436EBB8-524F-11CE-9F53-0020AF0BA770}"},
    {"MemoryAllocator", L"{1E651CC0-B199-11D0-8212-00C04FC32C45}"},
    {"SystemClock", L"{E436EBB1-524F-11CE-9F53-0020AF0BA770}"},
    {"SeekingPassThru", L"{060AF76C-68DD-11D0-8FC1-00C04FD9189D}"},
    {"FilterMapper2", L"{CDA42200-BD88-11D0-BD4E-00A0C911CE86}"},
    {"ProgressDialog", L"{F8383852-FCD3-11D1-A6B9-006097DF5BD4}"},
    /* No class of anyone's. */
    {"unknown", L"{24882488-2488-2488-2488-248824882488}"},
};
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))

DEFINE_GUID(IID_NOBODY, 0x24882488, 0x2488, 0x2488, 0x24, 0x88, 0x24, 0x88, 0x24, 0x88, 0x24, 0x89);

static const struct { const char *name; const IID *iid; } IIDS[] = {
    {"IUnknown", &IID_IUnknown}, {"IClassFactory", &IID_IClassFactory}, {"IClassFactory2", &IID_IClassFactory2},
    {"IMarshal", &IID_IMarshal}, {"IDispatch", &IID_IDispatch}, {"nobody", &IID_NOBODY},
};

#define KEPT ((void *)(ULONG_PTR)0x5a5a5a5a)

static const char *shown(void *out) { return out == KEPT ? "kept" : out ? "set" : "null"; }

static GETCLASS get_class;
static NOARGS can_unload;

static void unload(char *text) {
    if (!can_unload) { strcpy(text, "-"); return; }
    __try { sprintf(text, "%08lx", (unsigned long)can_unload()); }
    __except (1) { sprintf(text, "raised:%08lx", GetExceptionCode()); }
}

/* DllGetClassObject: the object, or NULL. */
static IUnknown *ask(REFCLSID clsid, REFIID iid, char *text) {
    void *out = KEPT;
    HRESULT hr;
    __try { hr = get_class(clsid, iid, &out); }
    __except (1) { sprintf(text, "raised:%08lx", GetExceptionCode()); return NULL; }
    sprintf(text, "%08lx %s", (unsigned long)hr, shown(out));
    return SUCCEEDED(hr) && out != KEPT ? (IUnknown *)out : NULL;
}

/* An outer object for aggregation: IUnknown alone. */
static HRESULT STDMETHODCALLTYPE outer_qi(IUnknown *This, REFIID iid, void **out) {
    *out = IsEqualIID(iid, &IID_IUnknown) ? This : NULL;
    return *out ? S_OK : E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE outer_ref(IUnknown *This) { (void)This; return 1; }
static IUnknownVtbl outer_vtbl = {outer_qi, outer_ref, outer_ref};
static IUnknown outer = {&outer_vtbl};

static void create(const char *dll, const char *class, const char *how, IClassFactory *factory, IUnknown *with, REFIID iid) {
    void *out = KEPT;
    HRESULT hr;
    char alive[32], after[32] = "-";
    __try { hr = IClassFactory_CreateInstance(factory, with, iid, &out); }
    __except (1) { printf("create\t%s\t%s\t%s\traised:%08lx\n", dll, class, how, GetExceptionCode()); return; }
    unload(alive);
    if (SUCCEEDED(hr) && out && out != KEPT) {
        printf("create\t%s\t%s\t%s\t%08lx %s\tunload=%s", dll, class, how, (unsigned long)hr, shown(out), alive);
        fflush(stdout);
        __try { IUnknown_Release((IUnknown *)out); } __except (1) { printf("\treleaseraised"); }
        unload(after);
        printf("\treleased=%s\n", after);
    } else {
        printf("create\t%s\t%s\t%s\t%08lx %s\n", dll, class, how, (unsigned long)hr, shown(out));
    }
    fflush(stdout);
}

/* A class of the DLL's own: its interfaces, counts, instances. */
static void own(const char *dll, const char *class, REFCLSID clsid) {
    char text[64], a[32], b[32], c[32];
    IUnknown *first, *second, *object;
    ULONG added, released;
    size_t i;
    HRESULT hr;
    void *out;
    for (i = 0; i < COUNT(IIDS); i++) {
        object = ask(clsid, IIDS[i].iid, text);
        printf("ask\t%s\t%s\t%s\t%s\n", dll, class, IIDS[i].name, text);
        fflush(stdout);
        if (object) IUnknown_Release(object);
    }
    __try { hr = get_class(clsid, &IID_IClassFactory, NULL); printf("noout\t%s\t%s\t%08lx\n", dll, class, (unsigned long)hr); }
    __except (1) { printf("noout\t%s\t%s\traised:%08lx\n", dll, class, GetExceptionCode()); }
    fflush(stdout);
    unload(a);
    first = ask(clsid, &IID_IClassFactory, text);
    if (!first) return;
    unload(b);
    second = ask(clsid, &IID_IClassFactory, text);
    added = IUnknown_AddRef(first);
    released = IUnknown_Release(first);
    printf("refs\t%s\t%s\tsame=%d add=%lu release=%lu\n", dll, class, first == second, added, released);
    if (second) IUnknown_Release(second);
    for (i = 0; i < COUNT(IIDS); i++) {
        out = KEPT;
        hr = IUnknown_QueryInterface(first, IIDS[i].iid, &out);
        printf("query\t%s\t%s\t%s\t%08lx %s same=%d\n", dll, class, IIDS[i].name, (unsigned long)hr, shown(out), out == (void *)first);
        if (SUCCEEDED(hr) && out && out != KEPT) IUnknown_Release((IUnknown *)out);
    }
    fflush(stdout);
    create(dll, class, "IUnknown", (IClassFactory *)first, NULL, &IID_IUnknown);
    create(dll, class, "nobody", (IClassFactory *)first, NULL, &IID_NOBODY);
    create(dll, class, "outer", (IClassFactory *)first, &outer, &IID_IUnknown);
    hr = IClassFactory_LockServer((IClassFactory *)first, TRUE);
    unload(c);
    printf("lock\t%s\t%s\t%08lx\tunload=%s", dll, class, (unsigned long)hr, c);
    hr = IClassFactory_LockServer((IClassFactory *)first, FALSE);
    unload(c);
    printf("\tunlock=%08lx\tunload=%s\n", (unsigned long)hr, c);
    released = IUnknown_Release(first);
    unload(c);
    printf("held\t%s\t%s\tbefore=%s held=%s last=%lu after=%s\n", dll, class, a, b, released, c);
    fflush(stdout);
    /* An instance alone, its class object given back; a lock alone. */
    first = ask(clsid, &IID_IClassFactory, text);
    if (!first) return;
    out = NULL;
    hr = IClassFactory_CreateInstance((IClassFactory *)first, NULL, &IID_IUnknown, &out);
    IUnknown_Release(first);
    unload(a);
    if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
    unload(b);
    printf("alive\t%s\t%s\tinstance=%s after=%s", dll, class, a, b);
    fflush(stdout);
    first = ask(clsid, &IID_IClassFactory, text);
    if (first) {
        IClassFactory_LockServer((IClassFactory *)first, TRUE);
        IUnknown_Release(first);
        unload(a);
        first = ask(clsid, &IID_IClassFactory, text);
        if (first) {
            IClassFactory_LockServer((IClassFactory *)first, FALSE);
            IUnknown_Release(first);
        }
        unload(b);
        printf(" lock=%s after=%s", a, b);
    }
    printf("\n");
    fflush(stdout);
}

/* An object the DLL gives by a function of its own, not by its class. */
static void direct(const char *dll, HMODULE module) {
    HRESULT hr;
    void *out = NULL;
    char alive[32], after[32];
    const char *name;
    if (!strcmp(dll, "dsound.dll")) {
        typedef HRESULT (WINAPI *MAKE)(const GUID *, void **, IUnknown *);
        MAKE make = (MAKE)GetProcAddress(module, name = "DirectSoundCreate8");
        if (!make) return;
        hr = make(NULL, &out, NULL);
    } else if (!strcmp(dll, "windowscodecs.dll")) {
        typedef HRESULT (WINAPI *MAKE)(UINT, void **);
        MAKE make = (MAKE)GetProcAddress(module, name = "WICCreateImagingFactory_Proxy");
        if (!make) return;
        hr = make(0x237, &out);
    } else {
        return;
    }
    unload(alive);
    if (SUCCEEDED(hr) && out) IUnknown_Release((IUnknown *)out);
    unload(after);
    printf("direct\t%s\t%s\t%08lx\tinstance=%s after=%s\n", dll, name, (unsigned long)hr, alive, after);
    fflush(stdout);
}

static const char *leaf(const char *path) {
    const char *slash = strrchr(path, '\\');
    return slash ? slash + 1 : path;
}

/* The file name of a class's InprocServer32, in lower case. */
static BOOL server(const char *clsid, char *file, char *model) {
    char key[128], value[MAX_PATH * 2], path[MAX_PATH * 2], *end;
    DWORD size = sizeof(value), kind;
    HKEY opened;
    LONG error;
    sprintf(key, "CLSID\\%s\\InprocServer32", clsid);
    if (RegOpenKeyExA(HKEY_CLASSES_ROOT, key, 0, KEY_READ, &opened)) return FALSE;
    error = RegGetValueA(opened, NULL, NULL, RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, &kind, value, &size);
    size = 64;
    if (RegGetValueA(opened, NULL, "ThreadingModel", RRF_RT_REG_SZ, NULL, model, &size)) strcpy(model, "-");
    RegCloseKey(opened);
    if (error) return FALSE;
    ExpandEnvironmentStringsA(value, path, sizeof(path));
    strcpy(file, leaf(path));
    end = strchr(file, '"');
    if (end) *end = 0;
    _strlwr(file);
    return TRUE;
}

/* The first class of the registry this DLL serves. */
static void first_class(const char *dll) {
    HKEY root;
    DWORD index;
    char name[64], file[MAX_PATH * 2], model[64], text[64], held[32];
    if (RegOpenKeyExA(HKEY_CLASSES_ROOT, "CLSID", 0, KEY_READ, &root)) return;
    for (index = 0; ; index++) {
        DWORD length = sizeof(name);
        LONG error = RegEnumKeyExA(root, index, name, &length, NULL, NULL, NULL, NULL);
        if (error == ERROR_MORE_DATA) continue;
        if (error) break;
        if (name[0] == '{' && server(name, file, model) && !strcmp(file, dll)) {
            wchar_t wide[64];
            CLSID clsid;
            IUnknown *object;
            MultiByteToWideChar(CP_ACP, 0, name, -1, wide, 64);
            if (FAILED(CLSIDFromString(wide, &clsid))) continue;
            object = ask(&clsid, &IID_IClassFactory, text);
            unload(held);
            printf("first\t%s\t%s\tunload=%s\n", dll, text, held);
            fflush(stdout);
            if (object) IUnknown_Release(object);
            RegCloseKey(root);
            return;
        }
    }
    RegCloseKey(root);
    printf("first\t%s\tnone\n", dll);
}

static void one(const char *dll) {
    HMODULE module = LoadLibraryA(dll);
    char text[64], fresh[32];
    size_t i;
    int j;
    if (!module) { printf("absent\t%s\t%lu\n", dll, GetLastError()); return; }
    get_class = (GETCLASS)GetProcAddress(module, "DllGetClassObject");
    can_unload = (NOARGS)GetProcAddress(module, "DllCanUnloadNow");
    printf("exports\t%s\t%d %d %d %d\n", dll, get_class != NULL, can_unload != NULL,
           GetProcAddress(module, "DllRegisterServer") != NULL, GetProcAddress(module, "DllUnregisterServer") != NULL);
    fflush(stdout);
    unload(fresh);
    printf("fresh\t%s\t%s\n", dll, fresh);
    fflush(stdout);
    direct(dll, module);
    if (!get_class) return;
    for (j = 0; j < 2; j++) {
        /* An unknown class asked for an interface nobody has, too. */
        CLSID clsid;
        CLSIDFromString(CLASSES[COUNT(CLASSES) - 1].text, &clsid);
        ask(&clsid, j ? &IID_NOBODY : &IID_IUnknown, text);
        printf("ask\t%s\tunknown\t%s\t%s\n", dll, j ? "nobody" : "IUnknown", text);
    }
    for (i = 0; i < COUNT(CLASSES); i++) {
        CLSID clsid;
        IUnknown *object;
        CLSIDFromString(CLASSES[i].text, &clsid);
        object = ask(&clsid, &IID_IClassFactory, text);
        printf("class\t%s\t%s\t%s\n", dll, CLASSES[i].name, text);
        fflush(stdout);
        if (object) {
            IUnknown_Release(object);
            own(dll, CLASSES[i].name, &clsid);
        }
    }
    first_class(dll);
}

/* What COM itself gives for each class, and the registry's server. */
static void com(void) {
    size_t i, j;
    for (i = 0; i < COUNT(CLASSES); i++) {
        CLSID clsid;
        char text[64], file[MAX_PATH * 2], model[64];
        void *out;
        HRESULT hr;
        HMODULE module;
        CLSIDFromString(CLASSES[i].text, &clsid);
        sprintf(text, "%ls", CLASSES[i].text);
        if (server(text, file, model)) printf("server\t%s\t%s\t%s\n", CLASSES[i].name, file, model);
        else { strcpy(file, "-"); printf("server\t%s\tnone\n", CLASSES[i].name); }
        for (j = 0; j < COUNT(IIDS); j++) {
            out = KEPT;
            hr = CoGetClassObject(&clsid, CLSCTX_INPROC_SERVER, NULL, IIDS[j].iid, &out);
            printf("com\t%s\t%s\t%08lx %s", CLASSES[i].name, IIDS[j].name, (unsigned long)hr, shown(out));
            if (SUCCEEDED(hr) && out && out != KEPT) {
                module = file[0] == '-' ? NULL : GetModuleHandleA(file);
                get_class = module ? (GETCLASS)GetProcAddress(module, "DllGetClassObject") : NULL;
                if (get_class) {
                    char asked[64];
                    IUnknown *object = ask(&clsid, IIDS[j].iid, asked);
                    printf(" dll=%s same=%d", asked, (void *)object == out);
                    if (object) IUnknown_Release(object);
                }
                IUnknown_Release((IUnknown *)out);
            }
            printf("\n");
            fflush(stdout);
        }
        out = KEPT;
        hr = CoCreateInstance(&clsid, &outer, CLSCTX_INPROC_SERVER, &IID_IUnknown, &out);
        printf("cocreate\t%s\touter\t%08lx %s\n", CLASSES[i].name, (unsigned long)hr, shown(out));
        out = KEPT;
        hr = CoCreateInstance(&clsid, NULL, CLSCTX_INPROC_SERVER, &IID_NOBODY, &out);
        printf("cocreate\t%s\tnobody\t%08lx %s\n", CLASSES[i].name, (unsigned long)hr, shown(out));
        fflush(stdout);
    }
}

static void reg(const char *dll) {
    HMODULE module = LoadLibraryA(dll);
    NOARGS call = module ? (NOARGS)GetProcAddress(module, "DllRegisterServer") : NULL;
    HRESULT hr;
    if (!call) { printf("register\t%s\tabsent\n", dll); return; }
    __try { hr = call(); printf("register\t%s\t%08lx\n", dll, (unsigned long)hr); }
    __except (1) { printf("register\t%s\traised:%08lx\n", dll, GetExceptionCode()); }
}

/* This program again with `what dll`, at most 30 seconds. */
static void child(const char *what, const char *dll) {
    char self[MAX_PATH], line[MAX_PATH * 2];
    STARTUPINFOA start = {sizeof(start)};
    PROCESS_INFORMATION process;
    DWORD code = 0;
    GetModuleFileNameA(NULL, self, sizeof(self));
    sprintf(line, "\"%s\" %s %s", self, what, dll);
    fflush(stdout);
    if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &start, &process)) {
        printf("# %s %s: not started, %lu\n", what, dll, GetLastError());
        return;
    }
    if (WaitForSingleObject(process.hProcess, 30000) == WAIT_TIMEOUT) {
        TerminateProcess(process.hProcess, 99);
        WaitForSingleObject(process.hProcess, 5000);
    }
    GetExitCodeProcess(process.hProcess, &code);
    if (code) printf("# %s %s: ended with %08lx\n", what, dll, code);
    CloseHandle(process.hThread);
    CloseHandle(process.hProcess);
}

int main(int argc, char **argv) {
    size_t i;
    if (argc == 1) {
        printf("# %d-bit\n", (int)sizeof(void *) * 8);
        for (i = 0; i < COUNT(DLLS); i++) child("dll", DLLS[i]);
        child("com", "-");
        return 0;
    }
    if (argc == 2 && !strcmp(argv[1], "register")) {
        for (i = 0; i < COUNT(REGISTER); i++) child("reg", REGISTER[i]);
        return 0;
    }
    if (argc != 3) return 2;
    CoInitialize(NULL);
    if (!strcmp(argv[1], "dll")) one(argv[2]);
    else if (!strcmp(argv[1], "com")) com();
    else if (!strcmp(argv[1], "reg")) reg(argv[2]);
    fflush(stdout);
    /* (No DLL's own end: some do not like one without a message loop.) */
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
