// The error each thread keeps, as the Windows Runtime's functions and
// OLEAUT32's leave it and give it back (#2683, #2671).
//
//   rterr2683.exe N    scenario N, a process each (exit code 99: no more)
//
// A scenario is a list of steps, each printed as "step = what came of it";
// OTW's own test (crates/otw-win32-core/src/win32/nt6/rterror_tests.rs)
// takes the same steps from the kept output and compares. Texts of Windows'
// own are not printed: "system" is what FormatMessage has for the HRESULT
// without its line end, "system+" with it, "class(...)" one with the class
// asked for in it.
//
//   cl /EHsc rterr2683.cpp ole32.lib oleaut32.lib runtimeobject.lib uuid.lib
#include <windows.h>
#include <objidl.h>
#include <oleauto.h>
#include <ocidl.h>
#include <roapi.h>
#include <roerrorapi.h>
#include <restrictederrorinfo.h>
#include <winstring.h>
#include <activation.h>
#include <stdio.h>
#include <string>
#include <vector>

static const char *const SCENARIOS[] = {
    // A class nobody has: what foobar2000 meets.
    "init 1; factory My.Class2683; restricted; restricted; errorinfo",
    "init 0; factory My.Class2683; errorinfo; errorinfo; restricted",
    "factory My.Class2683; restricted; errorinfo",
    "init 1; factory My.Class2683; other restricted; other errorinfo; restricted",
    "init 1; factory My.Class2683; factory My.Second2683; restricted; restricted",
    "init 1; originate 80004005 my-first; factory My.Class2683; restricted; restricted",
    "init 1; putinfo own; factory My.Class2683; restricted; errorinfo; own",
    "init 1; activate My.Class2683; restricted; errorinfo",
    "init 1; factory Windows.Foundation.Uri; restricted; errorinfo",
    "init 1; originate 80004005 my-first; factory Windows.Foundation.Uri; restricted; errorinfo",
    "init 1; wrongiid Windows.Foundation.Uri; restricted; errorinfo",
    "init 1; wrongiid My.Class2683; restricted",
    "init 1; originate 80004005 my-first; take a; query a unknown; query a errorinfo; query a restricted; query a language; query a language2; query a agile; query a marshal; query a nomarshal; query a inspectable; query a support; query a create; release a",
    "init 1; originate 80004005 my-first; takeinfo a; query a unknown; query a errorinfo; query a restricted; query a language; query a language2; release a",
    // RoOriginateError and RoOriginateErrorW.
    "init 1; originate 80004005 my-first; restricted; restricted; errorinfo",
    "init 1; originate 80004005 my-first; errorinfo; errorinfo; restricted",
    "originate 80004005 my-first; restricted; errorinfo",
    "init 1; originate 80004005 my-first; originate 80070005 my-second; restricted; restricted; errorinfo",
    "init 1; originate 80004005 my-first; originate 80004005 my-second; restricted; restricted",
    "init 1; originate 80004005 -; restricted; errorinfo",
    "init 1; originate 80070005 -; restricted",
    "init 1; originate 81234567 my-first; restricted",
    "init 1; originate 81234567 -; restricted",
    "init 1; originate 0 my-first; restricted; errorinfo",
    "init 1; originate 1 my-first; restricted; errorinfo",
    "init 1; originate 5 my-first; restricted; errorinfo",
    "init 1; originate 80004005 my-first; originate 0 my-second; restricted",
    "init 1; originate 80004005 my*511; restricted",
    "init 1; originate 80004005 my*512; restricted",
    "init 1; originate 80004005 my*600; restricted",
    "init 1; originatew 80004005 0 my-first; restricted",
    "init 1; originatew 80004005 4 my-first; restricted",
    "init 1; originatew 80004005 8 my-first; restricted",
    "init 1; originatew 80004005 100 my-first; restricted",
    "init 1; originatew 80004005 511 my*600; restricted",
    "init 1; originatew 80004005 512 my*600; restricted",
    "init 1; originatew 80004005 1000 my*600; restricted",
    "init 1; originatew 80004005 0 my*600; restricted",
    "init 1; originatew 80004005 0 -; restricted; errorinfo",
    "init 1; originatew 80004005 5 -; restricted; errorinfo",
    "init 1; originatew 0 0 my-first; restricted",
    "init 1; originate 80004005 my-first; other restricted; other originate 80070005 my-second; restricted; other restricted; other restricted",
    "init 1; originate 80004005 my-first; take a; query a language; exception a; chain a; info a; reference a; details a; details a; release a",
    "init 1; originate 80004005 my-first; uninit; restricted; errorinfo",
    // RoOriginateLanguageException.
    "init 1; language 80004005 my-first own; own; restricted; own; restricted",
    "init 1; language 80004005 my-first own; take a; exception a; chain a; own; release a; own",
    "init 1; language 80004005 my-first none; take a; exception a; release a",
    "init 1; language 0 my-first own; own; restricted",
    "init 1; language 80004005 - own; restricted; own",
    // SetRestrictedErrorInfo and SetErrorInfo.
    "init 1; originate 80004005 my-first; take a; put a; take b; same a b; restricted; release b; details a; release a",
    "init 1; originate 80004005 my-first; take a; put a; put a; restricted; restricted; release a",
    "init 1; originate 80004005 my-first; take a; putinfo a; restricted; errorinfo; release a",
    "init 1; originate 80004005 my-first; takeinfo a; put a; take b; same a b; release b; release a",
    "init 1; originate 80004005 my-first; takeinfo a; putinfo a; take b; same a b; release b; release a",
    "init 1; originate 80004005 my-first; put none; restricted; errorinfo",
    "init 1; originate 80004005 my-first; putinfo none; restricted; errorinfo",
    "init 1; put none; restricted; errorinfo",
    "init 1; originate 80004005 my-first; putinfo own; own; restricted; own; errorinfo; own",
    "init 1; putinfo own; own; restricted; restricted; own; errorinfo; own",
    "init 1; put own; own; restricted; errorinfo; own",
    "init 1; originate 80004005 my-first; take a; originate 80070005 my-second; put a; restricted; restricted; release a",
    "init 1; originate 80004005 my-first; take a; other put a; restricted; other restricted; other restricted; release a",
    "init 1; originate 80004005 my-first; take a; put a; originate 80070005 my-second; details a; restricted; release a",
    "init 1; originate 80004005 my-first; take a; originate 80004005 my-second; details a; restricted; release a",
    "init 1; originate 80004005 my-first; take a; put a; originate 80004005 my-second; details a; restricted; restricted; release a",
    // RoTransformError and RoTransformErrorW.
    "init 1; transform 80004005 80070005 my-first; restricted; restricted; errorinfo",
    "init 1; originate 80004005 my-first; transform 80004005 80070005 my-second; restricted; restricted",
    "init 1; originate 80004005 my-first; transform 80004005 80070005 -; restricted; restricted",
    "init 1; originate 80004005 my-first; transform 80004005 0 my-second; restricted; errorinfo",
    "init 1; originate 80004005 my-first; transform 80004005 80004005 my-second; restricted",
    "init 1; originate 80004005 my-first; transform 8000FFFF 80070005 my-second; restricted",
    "init 1; originate 80004005 my-first; transform 0 80070005 my-second; restricted",
    "init 1; originate 80004005 my-first; transform 1 0 my-second; restricted",
    "init 1; originate 80004005 my-first; transform 0 1 my-second; restricted",
    "init 1; transform 80004005 0 my-first; restricted",
    "init 1; transform 80070005 80070005 my-first; restricted",
    "init 1; originate 80004005 my-first; take a; put a; transform 80004005 80070005 my-second; details a; take b; same a b; details b; release b; release a",
    "init 1; language 80004005 my-first own; transform 80004005 80070005 my-second; take a; exception a; own; release a; own",
    "init 1; originate 80004005 my-first; transformw 80004005 80070005 0 my-second; restricted",
    "init 1; originate 80004005 my-first; transformw 80004005 80070005 4 my-second; restricted",
    "init 1; originate 80004005 my-first; transformw 80004005 80070005 0 -; restricted",
    "init 1; originate 80004005 my-first; transformw 80004005 80004005 0 my-second; restricted",
    "init 1; putinfo own; transform 80004005 80070005 my-second; restricted; errorinfo; own",
    // The functions around them.
    "init 1; match 80004005; originate 80004005 my-first; match 80004005; match 80004005; restricted",
    "init 1; originate 80004005 my-first; match 80070005; restricted; errorinfo",
    "init 1; putinfo own; match 80004005; errorinfo; own",
    "init 1; match 0; originate 80004005 my-first; match 0; restricted",
    "init 1; originate 80004005 my-first; clear; restricted; errorinfo",
    "init 1; putinfo own; clear; errorinfo; own",
    "init 1; capture 80004005; restricted; restricted; errorinfo",
    "init 1; originate 80004005 my-first; capture 80004005; restricted; restricted",
    "init 1; originate 80004005 my-first; capture 80070005; restricted; restricted",
    "init 1; originate 80004005 my-first; capture 0; restricted",
    "init 1; capture 0; restricted",
    "flags; init 1; flags; setflags 0; flags; setflags 1; flags; setflags 2; flags; setflags 4; flags; setflags 8; flags; setflags FFFFFFFF; flags",
    "init 1; setflags 0; originate 80004005 my-first; restricted; factory My.Class2683; restricted; errorinfo",
    "init 1; setflags 2; originate 80004005 my-first; restricted; factory My.Class2683; restricted; errorinfo",
    "init 1; setflags 4; originate 80004005 my-first; restricted; errorinfo; factory My.Class2683; restricted; transform 80004005 80070005 my-second; restricted",
    "init 1; setflags 4; language 80004005 my-first own; own; restricted; capture 80004005; restricted",
    "init 1; setflags 4; originate 80004005 my-first; setflags 2; restricted; other flags",
    "init 1; resolve my-first; restricted",
    // No place for the answer; last, where they may end the program.
    "init 1; originate 80004005 my-first; nullout; restricted",
    "init 1; originate 80004005 my-first; nullinfo; restricted",
    "init 1; nullout",
    "init 1; nullflags",
    "init 1; originate 80004005 my-first; nullmatch 80004005; restricted",
    "init 1; originate 80004005 my-first; take a; nulldetails a; nullreference a; release a",
    // The context an exception went through (ILanguageExceptionErrorInfo2).
    "init 1; language 80004005 my-first own; take a; headof a b; push a none; headof a b; same a b; details b; exception b; previousof b c; release b; release a; own",
    "init 1; originate 80004005 my-first; take a; push a own; own; headof a b; exception b; previousof b c; exception a; release b; release a; own",
    "init 1; originate 80004005 my-first; take a; push a own; push a none; headof a b; exception b; previousof b c; exception c; same a c; release c; release b; previousof a c; release a; own",
    "init 1; language 80004005 my-first own; take a; push a none; push a none; headof a b; previousof b c; same a c; same b c; details c; exception c; release c; release b; release a; own",
    // The flags' other bits, and what they keep.
    "setflags 3; flags; setflags 5; flags; setflags 6; flags; setflags C; flags; setflags F; flags; setflags 10; flags; setflags 1F; flags; setflags 20; flags",
    "init 1; setflags 1; originate 80004005 my-first; restricted; language 80004005 my-first own; own; transform 80004005 80070005 my-second; restricted; capture 80004005; restricted",
    "init 1; setflags 5; originate 80004005 my-first; restricted",
    "init 1; setflags 8; originate 80004005 my-first; restricted; language 80004005 my-first own; own; transform 80004005 80070005 my-second; restricted; capture 80004005; restricted; match 80004005",
    "init 1; setflags C; originate 80004005 my-first; restricted",
    "init 1; originate 80004005 my-first; setflags 0; originate 80070005 my-second; restricted",
    "init 1; originate 80004005 my-first; setflags 0; transform 80004005 80070005 my-second; restricted",
    "init 1; originate 80004005 my-first; setflags 0; transform 80004005 0 my-second; restricted",
    "init 1; originate 80004005 my-first; take a; setflags 0; put a; restricted; putinfo a; restricted; release a",
    // The apartment's end.
    "init 1; init 1; originate 80004005 my-first; uninit; restricted; originate 80004005 my-first; uninit; restricted; originate 80004005 my-first; restricted",
    "init 1; putinfo own; own; uninit; own",
    // An error taken before, and calls that fail.
    "init 1; originate 80004005 my-first; activate My.Class2683; restricted",
    "init 1; originate 80004005 my-first; put own; restricted",
    "init 1; originate 80004005 my-first; match 0; errorinfo",
    "init 1; originate 80004005 my-first; take a; put a; match 80004005; release a",
    "init 1; originate 80004005 my-first; take a; put a; capture 80004005; take b; same a b; release b; release a",
    "init 1; setflags 0; capture 80004005; restricted; match 80004005; restricted",
    // What a new error keeps of the one before it.
    "iid restricted; iid errorinfo; iid language; iid language2",
    "init 1; language 80004005 my-first own; transform 80004005 80070005 my-second; take a; headof a c; previousof a b; details b; exception b; own; release b; release a; own",
    "init 1; originate 80004005 my-first; transform 8000FFFF 80070005 my-second; take a; headof a c; previousof a b; details b; release b; release a",
    "init 1; originate 80004005 my-first; transform 80004005 80070005 my-second; transform 80070005 8000FFFF my-third; take a; previousof a b; details b; previousof b c; details c; release c; release b; release a",
    "init 1; originate 80004005 my-first; take a; put a; transform 80004005 80070005 my-second; take b; previousof b c; same a c; release c; release b; release a",
    "init 1; transform 80004005 80070005 my-first; take a; headof a c; previousof a b; release a",
    "init 1; putinfo own; transform 80004005 80070005 my-first; own; take a; own; previousof a b; headof a c; release a; own",
    "init 1; language 80004005 my-first own; originate 80004005 my-second; own; take a; own; headof a c; previousof a b; details b; release b; release a; own",
    "init 1; language 80004005 my-first own; originate 80070005 my-second; own; take a; own; headof a c; previousof a b; details b; release b; release a; own",
    "init 1; language 80004005 my-first own; language 80070005 my-second none; own; take a; own; previousof a b; release b; release a; own",
    "init 1; language 80004005 my-first own; match 80070005; own; restricted",
    "init 1; language 80004005 my-first own; capture 80070005; own; take a; own; headof a c; previousof a b; release b; release a; own",
    "init 1; language 80004005 my-first own; capture 80004005; own; take a; headof a c; previousof a b; exception c; release c; release a; own",
    "init 1; language 80004005 my-first own; put own; take a; own; previousof a b; release b; release a; own",
    "init 1; language 80004005 my-first own; transform 80004005 0 my-second; own",
    "init 1; originate 80004005 my-first; transform 80004005 80070005 my-second; take a; push a none; headof a b; previousof b c; release c; release b; previousof a c; details c; release c; release a",
};

/* An object of the program's own: IErrorInfo, IRestrictedErrorInfo not. */
struct Own : IErrorInfo {
    LONG count = 1;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out)
    {
        *out = 0;
        if (iid != IID_IUnknown && iid != IID_IErrorInfo && iid != __uuidof(IAgileObject))
            return E_NOINTERFACE;
        *out = this;
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() { return InterlockedIncrement(&count); }
    ULONG STDMETHODCALLTYPE Release() { return InterlockedDecrement(&count); }
    HRESULT STDMETHODCALLTYPE GetGUID(GUID *guid) { *guid = IID_IPersist; return S_OK; }
    HRESULT STDMETHODCALLTYPE GetSource(BSTR *s) { *s = SysAllocString(L"my-source"); return S_OK; }
    HRESULT STDMETHODCALLTYPE GetDescription(BSTR *s) { *s = SysAllocString(L"my-description"); return S_OK; }
    HRESULT STDMETHODCALLTYPE GetHelpFile(BSTR *s) { *s = SysAllocString(L"my-help"); return S_OK; }
    HRESULT STDMETHODCALLTYPE GetHelpContext(DWORD *n) { *n = 7; return S_OK; }
};
static Own g_own;
static IUnknown *g_slots[3];
static std::wstring g_class;

static std::wstring wide(const std::string &s) { return std::wstring(s.begin(), s.end()); }
static std::string narrow(const std::wstring &s)
{
    std::string out;
    for (wchar_t c : s)
        out += c < 0x7F ? (char)c : '?';
    return out;
}

/* A text of a step: "-" none, "my*N" N characters. */
static bool text(const std::string &token, std::wstring &out)
{
    if (token == "-")
        return false;
    if (token.compare(0, 3, "my*") == 0)
        out = L"my" + std::wstring(atoi(token.c_str() + 3) - 2, L'x');
    else
        out = wide(token);
    return true;
}
static HSTRING hstring(const std::string &token)
{
    std::wstring s;
    HSTRING h = 0;
    if (text(token, s))
        WindowsCreateString(s.c_str(), (UINT32)s.size(), &h);
    return h;
}

/* What a string an error gave back is, without Windows' own wording. */
static std::string word(BSTR s, HRESULT error)
{
    if (!s)
        return "null";
    std::wstring t(s, SysStringLen(s));
    char number[64];
    if (t.empty())
        return "empty";
    if (t.compare(0, 2, L"my") == 0) {
        if (t.size() <= 40)
            return narrow(t);
        sprintf_s(number, "my*%u", (unsigned)t.size());
        return number;
    }
    wchar_t buffer[1024];
    DWORD n = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, 0, error, 0, buffer, 1024, 0);
    std::wstring system(buffer, n), trimmed = system;
    while (!trimmed.empty() && (trimmed.back() == L'\n' || trimmed.back() == L'\r'))
        trimmed.pop_back();
    if (n && t == system)
        return "system+";
    if (n && t == trimmed)
        return "system";
    if (!g_class.empty() && t.find(g_class) != std::wstring::npos) {
        sprintf_s(number, "class(%u of %u)", (unsigned)t.find(g_class), (unsigned)t.size());
        return number;
    }
    sprintf_s(number, "other(%u)", (unsigned)t.size());
    return number;
}

static std::string format(const char *f, ...)
{
    char buffer[2048];
    va_list list;
    va_start(list, f);
    vsprintf_s(buffer, f, list);
    va_end(list);
    return buffer;
}

static std::string details(IRestrictedErrorInfo *info)
{
    BSTR description = 0, own = 0, sid = 0;
    HRESULT error = 0;
    HRESULT hr = info->GetErrorDetails(&description, &error, &own, &sid);
    std::string out = format("%08lx error %08lx description %s text %s sid %s", hr, error, word(description, error).c_str(), word(own, error).c_str(), word(sid, error).c_str());
    SysFreeString(description);
    SysFreeString(own);
    SysFreeString(sid);
    return out;
}
static std::string fields(IErrorInfo *info, HRESULT error)
{
    GUID guid;
    memset(&guid, 0x77, sizeof guid);
    BSTR source = 0, description = 0, help = 0;
    DWORD context = 0x77;
    HRESULT a = info->GetGUID(&guid), b = info->GetSource(&source), c = info->GetDescription(&description), d = info->GetHelpFile(&help), e = info->GetHelpContext(&context);
    return format("guid %08lx %08lx source %08lx %s description %08lx %s help %08lx %s context %08lx %lx", a, guid.Data1, b, word(source, error).c_str(), c, word(description, error).c_str(), d, word(help, error).c_str(), e, context);
}
/* The HRESULT an error object is of. */
static HRESULT code(IUnknown *info)
{
    IRestrictedErrorInfo *r = 0;
    HRESULT error = 0;
    if (SUCCEEDED(info->QueryInterface(IID_PPV_ARGS(&r)))) {
        BSTR a = 0, b = 0, c = 0;
        r->GetErrorDetails(&a, &error, &b, &c);
        r->Release();
    }
    return error;
}

static IUnknown *slot(const std::string &name)
{
    if (name == "own")
        return &g_own;
    return name == "none" ? 0 : g_slots[name[0] - 'a'];
}

/* Calls that may fault. */
static HRESULT guarded(int what, HRESULT hr, IUnknown *object)
{
    __try {
        switch (what) {
        case 0: return GetRestrictedErrorInfo(0);
        case 1: return GetErrorInfo(0, 0);
        case 2: return RoGetErrorReportingFlags(0);
        case 3: return RoGetMatchingRestrictedErrorInfo(hr, 0);
        case 4: return ((IRestrictedErrorInfo *)object)->GetErrorDetails(0, 0, 0, 0);
        case 5: return ((IRestrictedErrorInfo *)object)->GetReference(0);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return GetExceptionCode();
    }
    return 0;
}

static const struct { const char *name; IID iid; } IIDS[] = {
    {"unknown", IID_IUnknown}, {"errorinfo", IID_IErrorInfo}, {"restricted", __uuidof(IRestrictedErrorInfo)},
    {"language", __uuidof(ILanguageExceptionErrorInfo)}, {"language2", __uuidof(ILanguageExceptionErrorInfo2)},
    {"agile", __uuidof(IAgileObject)}, {"marshal", IID_IMarshal}, {"nomarshal", __uuidof(INoMarshal)},
    {"inspectable", __uuidof(IInspectable)}, {"support", IID_ISupportErrorInfo}, {"create", IID_ICreateErrorInfo},
};

static std::string step(const std::vector<std::string> &w)
{
    const std::string &op = w[0];
    auto number = [&](size_t i) { return (HRESULT)strtoul(w[i].c_str(), 0, 16); };
    std::wstring s;
    for (const char *of : {"release", "details", "exception", "headof", "previousof", "push"})
        if (op == of && !slot(w[1]))
            return "nothing";
    if (op == "init")
        return format("%08lx", RoInitialize((RO_INIT_TYPE)number(1)));
    if (op == "uninit") {
        RoUninitialize();
        return "done";
    }
    if (op == "originate")
        return format("%d", RoOriginateError(number(1), hstring(w[2])));
    if (op == "originatew") {
        bool some = text(w[3], s);
        return format("%d", RoOriginateErrorW(number(1), atoi(w[2].c_str()), some ? s.c_str() : 0));
    }
    if (op == "language")
        return format("%d", RoOriginateLanguageException(number(1), hstring(w[2]), slot(w[3])));
    if (op == "transform")
        return format("%d", RoTransformError(number(1), number(2), hstring(w[3])));
    if (op == "transformw") {
        bool some = text(w[4], s);
        return format("%d", RoTransformErrorW(number(1), number(2), atoi(w[3].c_str()), some ? s.c_str() : 0));
    }
    if (op == "factory" || op == "wrongiid") {
        g_class = wide(w[1]);
        IUnknown *factory = (IUnknown *)0x77;
        HRESULT hr = RoGetActivationFactory(hstring(w[1]), op == "factory" ? __uuidof(IActivationFactory) : IID_IPersist, (void **)&factory);
        return format("%08lx %s", hr, factory == (IUnknown *)0x77 ? "unwritten" : factory ? "some" : "null");
    }
    if (op == "activate") {
        g_class = wide(w[1]);
        IInspectable *object = (IInspectable *)0x77;
        HRESULT hr = RoActivateInstance(hstring(w[1]), &object);
        return format("%08lx %s", hr, object == (IInspectable *)0x77 ? "unwritten" : object ? "some" : "null");
    }
    if (op == "restricted" || op == "match") {
        IRestrictedErrorInfo *info = (IRestrictedErrorInfo *)0x77;
        HRESULT hr = op == "match" ? RoGetMatchingRestrictedErrorInfo(number(1), &info) : GetRestrictedErrorInfo(&info);
        if (info == (IRestrictedErrorInfo *)0x77)
            return format("%08lx unwritten", hr);
        if (!info)
            return format("%08lx null", hr);
        std::string got = details(info);
        return format("%08lx %s left %lu", hr, got.c_str(), info->Release());
    }
    if (op == "errorinfo") {
        IErrorInfo *info = (IErrorInfo *)0x77;
        HRESULT hr = GetErrorInfo(0, &info);
        if (info == (IErrorInfo *)0x77 || !info)
            return format("%08lx %s", hr, info ? "unwritten" : "null");
        std::string got = fields(info, code(info));
        return format("%08lx %s left %lu", hr, got.c_str(), info->Release());
    }
    if (op == "take" || op == "takeinfo") {
        IUnknown *&at = g_slots[w[1][0] - 'a'];
        at = 0;
        HRESULT hr = op == "take" ? GetRestrictedErrorInfo((IRestrictedErrorInfo **)&at) : GetErrorInfo(0, (IErrorInfo **)&at);
        return format("%08lx %s", hr, at ? "some" : "null");
    }
    if (op == "put" || op == "putinfo") {
        IUnknown *object = slot(w[1]);
        // (As the interface the function takes, where the object has it.)
        void *as = object;
        if (object && SUCCEEDED(object->QueryInterface(op == "put" ? __uuidof(IRestrictedErrorInfo) : IID_IErrorInfo, &as)))
            ((IUnknown *)as)->Release();
        else
            as = object;
        HRESULT hr = op == "put" ? SetRestrictedErrorInfo((IRestrictedErrorInfo *)as) : SetErrorInfo(0, (IErrorInfo *)as);
        return format("%08lx", hr);
    }
    if (op == "query") {
        for (auto &entry : IIDS) {
            if (w[2] != entry.name)
                continue;
            IUnknown *got = 0;
            HRESULT hr = slot(w[1])->QueryInterface(entry.iid, (void **)&got);
            std::string out = format("%08lx %s", hr, !got ? "null" : got == slot(w[1]) ? "same" : "another");
            if (got)
                got->Release();
            return out;
        }
    }
    if (op == "same") {
        IUnknown *a = 0, *b = 0;
        slot(w[1])->QueryInterface(IID_PPV_ARGS(&a));
        slot(w[2])->QueryInterface(IID_PPV_ARGS(&b));
        a->Release();
        b->Release();
        return a == b ? "yes" : "no";
    }
    if (op == "details" || op == "reference") {
        IRestrictedErrorInfo *info = 0;
        HRESULT hr = slot(w[1])->QueryInterface(IID_PPV_ARGS(&info));
        if (FAILED(hr))
            return format("%08lx", hr);
        std::string out;
        if (op == "details") {
            out = details(info);
        } else {
            BSTR reference = (BSTR)0;
            hr = info->GetReference(&reference);
            out = format("%08lx %s", hr, word(reference, 0).c_str());
            if (reference) {
                IRestrictedErrorInfo *back = 0;
                hr = RoResolveRestrictedErrorInfoReference(reference, &back);
                out += format(" resolved %08lx %s", hr, back ? "some" : "null");
            }
        }
        info->Release();
        return out;
    }
    if (op == "info") {
        IErrorInfo *info = 0;
        HRESULT hr = slot(w[1])->QueryInterface(IID_PPV_ARGS(&info));
        if (FAILED(hr))
            return format("%08lx", hr);
        std::string out = fields(info, code(info));
        info->Release();
        return out;
    }
    if (op == "exception") {
        ILanguageExceptionErrorInfo *info = 0;
        HRESULT hr = slot(w[1])->QueryInterface(IID_PPV_ARGS(&info));
        if (FAILED(hr))
            return format("%08lx", hr);
        IUnknown *exception = (IUnknown *)0x77;
        hr = info->GetLanguageException(&exception);
        std::string out = format("%08lx %s", hr, exception == (IUnknown *)0x77 ? "unwritten" : !exception ? "null" : exception == &g_own ? "own" : "another");
        if (exception && exception != (IUnknown *)0x77)
            exception->Release();
        info->Release();
        return out;
    }
    if (op == "chain") {
        ILanguageExceptionErrorInfo2 *info = 0, *previous = 0, *head = 0;
        HRESULT hr = slot(w[1])->QueryInterface(IID_PPV_ARGS(&info));
        if (FAILED(hr))
            return format("%08lx", hr);
        HRESULT a = info->GetPreviousLanguageExceptionErrorInfo(&previous), b = info->GetPropagationContextHead(&head);
        std::string out = format("previous %08lx %s head %08lx %s", a, previous ? "some" : "null", b, head ? "some" : "null");
        a = info->CapturePropagationContext(0);
        head = previous = 0;
        b = info->GetPropagationContextHead(&head);
        HRESULT c = info->GetPreviousLanguageExceptionErrorInfo(&previous);
        out += format(" captured %08lx previous %08lx %s head %08lx %s", a, c, previous ? "some" : "null", b, head ? "some" : "null");
        info->Release();
        return out;
    }
    if (op == "push" || op == "headof" || op == "previousof") {
        ILanguageExceptionErrorInfo2 *info = 0, *got = 0;
        HRESULT hr = slot(w[1])->QueryInterface(IID_PPV_ARGS(&info));
        if (FAILED(hr))
            return format("%08lx", hr);
        std::string out;
        if (op == "push") {
            out = format("%08lx", info->CapturePropagationContext(slot(w[2])));
        } else {
            hr = op == "headof" ? info->GetPropagationContextHead(&got) : info->GetPreviousLanguageExceptionErrorInfo(&got);
            g_slots[w[2][0] - 'a'] = got;
            out = format("%08lx %s", hr, got ? "some" : "null");
        }
        info->Release();
        return out;
    }
    if (op == "release")
        return format("%lu", slot(w[1])->Release());
    if (op == "own")
        return format("%ld", g_own.count);
    if (op == "clear") {
        RoClearError();
        return "done";
    }
    if (op == "capture")
        return format("%08lx", RoCaptureErrorContext(number(1)));
    if (op == "flags") {
        UINT32 flags = 0x77;
        HRESULT hr = RoGetErrorReportingFlags(&flags);
        return format("%08lx %x", hr, flags);
    }
    if (op == "setflags")
        return format("%08lx", RoSetErrorReportingFlags((UINT32)number(1)));
    if (op == "resolve") {
        IRestrictedErrorInfo *info = 0;
        HRESULT hr = RoResolveRestrictedErrorInfoReference(wide(w[1]).c_str(), &info);
        return format("%08lx %s", hr, info ? "some" : "null");
    }
    if (op == "iid") {
        for (auto &entry : IIDS) {
            wchar_t guid[40] = L"";
            if (w[1] == entry.name && StringFromGUID2(entry.iid, guid, 40))
                return narrow(guid);
        }
    }
    if (op == "nullout")
        return format("%08lx", guarded(0, 0, 0));
    if (op == "nullinfo")
        return format("%08lx", guarded(1, 0, 0));
    if (op == "nullflags")
        return format("%08lx", guarded(2, 0, 0));
    if (op == "nullmatch")
        return format("%08lx", guarded(3, number(1), 0));
    if (op == "nulldetails" || op == "nullreference")
        return format("%08lx", guarded(op == "nulldetails" ? 4 : 5, 0, slot(w[1])));
    return "?";
}

/* The scenario's second thread, which takes a step at a time. */
static HANDLE g_ask, g_answered;
static std::vector<std::string> g_step;
static std::string g_result;
static DWORD WINAPI other(void *)
{
    for (;;) {
        WaitForSingleObject(g_ask, INFINITE);
        g_result = step(g_step);
        SetEvent(g_answered);
    }
}

int main(int argc, char **argv)
{
    int n = argc > 1 ? atoi(argv[1]) : 0;
    if (n < 0 || n >= (int)(sizeof SCENARIOS / sizeof *SCENARIOS))
        return 99;
    g_ask = CreateEventW(0, FALSE, FALSE, 0);
    g_answered = CreateEventW(0, FALSE, FALSE, 0);
    CreateThread(0, 0, other, 0, 0, 0);
    printf("# %d\n", n);
    std::string all = SCENARIOS[n];
    for (size_t at = 0; at < all.size();) {
        size_t end = all.find("; ", at);
        std::string one = all.substr(at, end == std::string::npos ? end : end - at);
        at = end == std::string::npos ? all.size() : end + 2;
        std::vector<std::string> words;
        for (size_t p = 0; p < one.size();) {
            size_t q = one.find(' ', p);
            words.push_back(one.substr(p, q == std::string::npos ? q : q - p));
            p = q == std::string::npos ? one.size() : q + 1;
        }
        std::string result;
        if (words[0] == "other") {
            words.erase(words.begin());
            g_step = words;
            SetEvent(g_ask);
            WaitForSingleObject(g_answered, INFINITE);
            result = g_result;
        } else {
            result = step(words);
        }
        printf("%s = %s\n", one.c_str(), result.c_str());
        fflush(stdout);
    }
    // (Not through the DLLs' ends: what they would do is not asked here.)
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
