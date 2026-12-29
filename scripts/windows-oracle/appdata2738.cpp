// What a program with no package gets from the Windows Runtime classes that
// describe the running package, and from KERNELBASE's functions that do
// (#2738).
//
//   appdata2738.exe class N MODE    class N's factory (MODE: none, sta, mta)
//   appdata2738.exe flat            the functions
//
// (Exit code 99: no class N.)
//
// A line is "what = what came of it"; pointers are only "some", "null" or
// "unwritten". Windows' own texts are not printed, only whether one is
// FormatMessage's, or its length.
//
//   cl /EHsc appdata2738.cpp ole32.lib oleaut32.lib runtimeobject.lib uuid.lib
#include <windows.h>
#include <objidl.h>
#include <oleauto.h>
#include <roapi.h>
#include <roerrorapi.h>
#include <restrictederrorinfo.h>
#include <winstring.h>
#include <activation.h>
#include <weakreference.h>
#include <stdio.h>
#include <string.h>
#include <string>

// A class's statics, and the methods of it taking (this, &out): the slot
// after IInspectable's.
struct Method { const char *name; int slot; };
struct Statics { const char *name; const wchar_t *iid; Method methods[3]; };
struct Class { const wchar_t *name; Statics statics[3]; };
static const Class CLASSES[] = {
    {L"Windows.Storage.ApplicationData", {
        {"IApplicationDataStatics", L"{5612147B-E843-45E3-94D8-06169E3C8E17}", {{"get_Current", 0}}},
        {"IApplicationDataStatics2", L"{CD606211-CF49-40A4-A47C-C7F0DBBA8107}", {}}}},
    {L"Windows.ApplicationModel.Package", {
        {"IPackageStatics", L"{4E534BDF-2960-4878-97A4-9624DEB72F2D}", {{"get_Current", 0}}}}},
    {L"Windows.ApplicationModel.AppInfo", {
        {"IAppInfoStatics", L"{CF1F782A-E48B-4F0C-9B0B-79C3F8957DD7}", {{"get_Current", 0}}}}},
    {L"Windows.ApplicationModel.AppInstance", {
        {"IAppInstanceStatics", L"{9D11E77F-9EA6-47AF-A6EC-46784C5BA254}", {{"get_RecommendedInstance", 0}, {"GetActivatedEventArgs", 1}}}}},
    {L"Windows.ApplicationModel.StartupTask", {
        {"IStartupTaskStatics", L"{EE5B60BD-A148-41A7-B26E-E8B88A1E62F8}", {{"GetForCurrentPackageAsync", 0}}}}},
    {L"Windows.ApplicationModel.Core.CoreApplication", {
        {"ICoreApplication", L"{0AACF7A4-5E1D-49DF-8034-FB6A68BC5ED1}", {{"get_Id", 0}}}}},
};

static std::string narrow(const wchar_t *s)
{
    std::string out;
    for (; s && *s; s++)
        out += *s < 0x7F ? (char)*s : '?';
    return out;
}
static GUID guid(const wchar_t *text)
{
    GUID g;
    IIDFromString(text, &g);
    return g;
}
static const char *pointer(void *p) { return p == (void *)0x77 ? "unwritten" : p ? "some" : "null"; }

static std::string word(BSTR s, HRESULT error)
{
    if (!s)
        return "null";
    std::wstring t(s, SysStringLen(s));
    if (t.empty())
        return "empty";
    wchar_t buffer[1024];
    DWORD n = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, 0, error, 0, buffer, 1024, 0);
    std::wstring system(buffer, n), trimmed = system;
    while (!trimmed.empty() && (trimmed.back() == L'\n' || trimmed.back() == L'\r'))
        trimmed.pop_back();
    if (n && t == system)
        return "system+";
    if (n && t == trimmed)
        return "system";
    char number[32];
    sprintf_s(number, "other(%u)", (unsigned)t.size());
    return number;
}
/* The error the thread keeps. */
static void restricted(const char *after)
{
    IRestrictedErrorInfo *info = 0;
    HRESULT hr = GetRestrictedErrorInfo(&info), error = 0;
    if (!info) {
        printf("%s error = %08lx null\n", after, hr);
        return;
    }
    BSTR description = 0, own = 0, sid = 0;
    info->GetErrorDetails(&description, &error, &own, &sid);
    printf("%s error = %08lx of %08lx description %s text %s sid %s\n", after, hr, error, word(description, error).c_str(), word(own, error).c_str(), word(sid, error).c_str());
    info->Release();
}

typedef HRESULT(STDMETHODCALLTYPE *Out)(void *, void **);
static HRESULT ask(void *object, int slot, void **out)
{
    __try {
        return ((Out)(*(void ***)object)[slot])(object, out);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return GetExceptionCode();
    }
}

static HRESULT factory(const wchar_t *name, REFIID iid, void **out)
{
    HSTRING h = 0;
    WindowsCreateString(name, (UINT32)wcslen(name), &h);
    HRESULT hr = RoGetActivationFactory(h, iid, out);
    WindowsDeleteString(h);
    return hr;
}

static void about(const char *what, IUnknown *object)
{
    static const struct { const char *name; IID iid; } IIDS[] = {
        {"IUnknown", IID_IUnknown}, {"IInspectable", __uuidof(IInspectable)}, {"IActivationFactory", __uuidof(IActivationFactory)},
        {"IAgileObject", __uuidof(IAgileObject)}, {"IMarshal", IID_IMarshal}, {"IWeakReferenceSource", __uuidof(IWeakReferenceSource)}, {"IPersist", IID_IPersist},
    };
    for (auto &entry : IIDS) {
        IUnknown *got = (IUnknown *)0x77;
        HRESULT hr = object->QueryInterface(entry.iid, (void **)&got);
        printf("%s query %s = %08lx %s\n", what, entry.name, hr, pointer(got));
        if (SUCCEEDED(hr) && got)
            got->Release();
    }
    IInspectable *inspectable = 0;
    if (FAILED(object->QueryInterface(IID_PPV_ARGS(&inspectable))))
        return;
    HSTRING name = 0;
    TrustLevel trust = (TrustLevel)0x77;
    ULONG count = 0x77;
    IID *iids = 0;
    HRESULT hr = inspectable->GetRuntimeClassName(&name);
    printf("%s name = %08lx %s\n", what, hr, name ? narrow(WindowsGetStringRawBuffer(name, 0)).c_str() : "null");
    hr = inspectable->GetTrustLevel(&trust);
    printf("%s trust = %08lx %x\n", what, hr, (unsigned)trust);
    hr = inspectable->GetIids(&count, &iids);
    printf("%s iids = %08lx %lu", what, hr, count);
    for (ULONG i = 0; SUCCEEDED(hr) && iids && i < count; i++) {
        wchar_t text[40];
        StringFromGUID2(iids[i], text, 40);
        printf(" %s", narrow(text).c_str());
    }
    printf("\n");
    CoTaskMemFree(iids);
    inspectable->Release();
}

static void one_class(const Class &c)
{
    printf("# %s\n", narrow(c.name).c_str());
    IUnknown *generic = (IUnknown *)0x77, *wrong = (IUnknown *)0x77;
    HRESULT hr = factory(c.name, __uuidof(IActivationFactory), (void **)&generic);
    printf("factory = %08lx %s\n", hr, pointer(generic));
    restricted("factory");
    hr = factory(c.name, IID_IPersist, (void **)&wrong);
    printf("factory IPersist = %08lx %s\n", hr, pointer(wrong));
    if (generic && generic != (IUnknown *)0x77) {
        about("factory", generic);
        void *instance = (void *)0x77;
        hr = ask(generic, 6, &instance);
        printf("ActivateInstance = %08lx %s\n", hr, pointer(instance));
        restricted("ActivateInstance");
    }
    for (auto &s : c.statics) {
        if (!s.name)
            break;
        IUnknown *statics = (IUnknown *)0x77, *again = 0, *a = 0, *b = 0;
        hr = factory(c.name, guid(s.iid), (void **)&statics);
        printf("factory %s = %08lx %s\n", s.name, hr, pointer(statics));
        if (FAILED(hr))
            continue;
        factory(c.name, guid(s.iid), (void **)&again);
        statics->QueryInterface(IID_PPV_ARGS(&a));
        if (generic && generic != (IUnknown *)0x77)
            generic->QueryInterface(IID_PPV_ARGS(&b));
        printf("%s again %s identity %s\n", s.name, again == statics ? "same" : "another", a == b ? "same" : "another");
        about(s.name, statics);
        for (auto &m : s.methods) {
            if (!m.name)
                break;
            for (int turn = 0; turn < 2; turn++) {
                void *out = (void *)0x77;
                hr = ask(statics, 6 + m.slot, &out);
                printf("%s = %08lx %s\n", m.name, hr, pointer(out));
                restricted(m.name);
            }
            printf("%s(NULL) = %08lx\n", m.name, ask(statics, 6 + m.slot, 0));
            restricted(m.name);
        }
    }
}

/* KERNELBASE's functions, by name: not every import library has them. */
static HMODULE g_base;
static UINT32 g_length, g_count;
static BYTE g_buffer[64];
static void reset(UINT32 length)
{
    g_length = length;
    g_count = 0x77;
    memset(g_buffer, 0xCC, sizeof g_buffer);
    SetLastError(0x1234);
}
static void line(const char *name, const char *how, LONG result)
{
    bool written = false;
    for (BYTE b : g_buffer)
        written |= b != 0xCC;
    printf("%s %s = %ld length %x count %x buffer %s last %lx\n", name, how, result, g_length, g_count, written ? "written" : "as it was", GetLastError());
}
typedef LONG(WINAPI *F2)(void *, void *);
typedef LONG(WINAPI *F3)(void *, void *, void *);
typedef LONG(WINAPI *F4)(void *, void *, void *, void *);
typedef LONG(WINAPI *F5)(void *, void *, void *, void *, void *);
#define P(x) ((void *)(UINT_PTR)(x))

static LONG guarded(FARPROC f, int n, void *a, void *b, void *c, void *d, void *e)
{
    __try {
        switch (n) {
        case 2: return ((F2)f)(a, b);
        case 3: return ((F3)f)(a, b, c);
        case 4: return ((F4)f)(a, b, c, d);
        case 5: return ((F5)f)(a, b, c, d, e);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return GetExceptionCode();
    }
    return 0;
}
static void flat()
{
    g_base = LoadLibraryW(L"kernelbase.dll");
    HMODULE k32 = GetModuleHandleW(L"kernel32.dll");
    HANDLE token = 0;
    OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token);
    printf("# flat\n");
    static const struct { const char *name; int kind; } NAMES[] = {
        // kind 0: (&length, buffer). 1: (type, &length, buffer).
        // 2: (flags, &length, buffer, &count). 3: (flags, type, &length,
        // buffer, &count). 4: (token, &length, buffer).
        {"GetCurrentPackageFullName", 0}, {"GetCurrentPackageFamilyName", 0}, {"GetCurrentPackageId", 0}, {"GetCurrentPackagePath", 0},
        {"GetCurrentApplicationUserModelId", 0}, {"GetCurrentPackagePath2", 1}, {"GetCurrentPackageInfo", 2}, {"GetCurrentPackageInfo2", 3},
        {"GetCurrentPackageInfo3", 3},
        {"GetPackageFullNameFromToken", 4}, {"GetPackageFamilyNameFromToken", 4}, {"GetApplicationUserModelIdFromToken", 4},
    };
    for (auto &n : NAMES) {
        FARPROC f = GetProcAddress(g_base, n.name);
        printf("%s kernelbase %s kernel32 %s\n", n.name, f ? "yes" : "no", GetProcAddress(k32, n.name) ? "yes" : "no");
        if (!f)
            continue;
        void *first = n.kind == 4 ? token : n.kind == 2 || n.kind == 3 ? P(0x10) : P(0);
        auto call = [&](const char *how, void *first, void *type, UINT32 *length, void *buffer, void *count) {
            LONG r = 0;
            switch (n.kind) {
            case 0: r = guarded(f, 2, length, buffer, 0, 0, 0); break;
            case 1: r = guarded(f, 3, type, length, buffer, 0, 0); break;
            case 2: r = guarded(f, 4, first, length, buffer, count, 0); break;
            case 3: r = guarded(f, 5, first, type, length, buffer, count); break;
            case 4: r = guarded(f, 3, first, length, buffer, 0, 0); break;
            }
            line(n.name, how, r);
        };
        reset(0);
        call("size", first, P(0), &g_length, 0, &g_count);
        reset(64);
        call("buffer", first, P(0), &g_length, g_buffer, &g_count);
        reset(64);
        call("length-no-buffer", first, P(0), &g_length, 0, &g_count);
        reset(0);
        call("no-length", first, P(0), 0, g_buffer, &g_count);
        if (n.kind == 1 || n.kind == 3)
            for (int type : {1, 2, 3, 4, 5, 6, 77}) {
                char how[16];
                sprintf_s(how, "type-%d", type);
                reset(0);
                call(how, first, P(type), &g_length, 0, &g_count);
            }
        if (n.kind == 2 || n.kind == 3) {
            reset(0);
            call("no-count", first, P(0), &g_length, 0, 0);
            reset(0);
            call("flags-0", 0, P(0), &g_length, 0, &g_count);
            reset(0);
            call("flags-ffffffff", P(0xFFFFFFFF), P(0), &g_length, 0, &g_count);
        }
        if (n.kind == 4) {
            reset(0);
            call("no-token", 0, 0, &g_length, 0, 0);
            reset(0);
            call("bad-token", P(0x7770), 0, &g_length, 0, 0);
            reset(0);
            call("pseudo-token", (void *)(INT_PTR)-4, 0, &g_length, 0, 0);
        }
    }
}

int main(int argc, char **argv)
{
    if (argc > 1 && !strcmp(argv[1], "flat")) {
        flat();
        return 0;
    }
    if (argc < 4 || strcmp(argv[1], "class"))
        return 2;
    int n = atoi(argv[2]);
    if (n < 0 || n >= (int)(sizeof CLASSES / sizeof *CLASSES))
        return 99;
    printf("## %s\n", argv[3]);
    if (strcmp(argv[3], "none"))
        printf("RoInitialize = %08lx\n", RoInitialize(strcmp(argv[3], "sta") ? RO_INIT_MULTITHREADED : RO_INIT_SINGLETHREADED));
    one_class(CLASSES[n]);
    fflush(stdout);
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
