// Apartments made by RoInitialize and ended by RoUninitialize, beside
// CoInitializeEx, OleInitialize, CoIncrementMTAUsage, CoGetApartmentType,
// RoGetActivationFactory, RoActivateInstance and the thread's error (#2721).
//
//   roinit2721.exe N    scenario N, a process each (exit code 99: no more)
//
//   cl /EHsc roinit2721.cpp ole32.lib oleaut32.lib runtimeobject.lib uuid.lib
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <objidl.h>
#include <oleauto.h>
#include <roapi.h>
#include <roerrorapi.h>
#include <restrictederrorinfo.h>
#include <winstring.h>
#include <activation.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <string>
#include <vector>

static const char *const SCENARIOS[] = {
    // RoInitialize(0) and RoInitialize(1) on the first thread and on others.
    "apt; ctxtoken; roinit 0; apt; ctxtoken; roinit 0; apt; roinit 1; apt; rouninit; apt; rouninit; apt; ctxtoken",
    "other apt; other roinit 0; other apt; other roinit 0; other roinit 1; other apt; other rouninit; other apt; other rouninit; other apt",
    "roinit 0; apt; other roinit 0; other apt; other rouninit; other apt; rouninit; apt",
    "other roinit 0; other apt; roinit 0; apt; rouninit; apt; other rouninit; other apt",
    "apt; ctxtoken; roinit 1; apt; ctxtoken; roinit 1; apt; roinit 0; apt; rouninit; apt; rouninit; apt; ctxtoken",
    "other roinit 1; other apt; apt; third apt; ctxtoken; other rouninit; other apt; apt; ctxtoken",
    "other roinit 1; apt; roinit 0; apt; rouninit; apt; roinit 1; apt; rouninit; apt; other rouninit; apt",
    // Invalid initType values, outside and inside an apartment.
    "roinit 2; apt; roinit 3; apt; roinit 4; apt; roinit 8; apt; roinit 10; apt; roinit 80000000; apt; roinit ffffffff; apt",
    "roinit 0; roinit 2; roinit ffffffff; apt; rouninit; apt",
    "roinit 1; roinit 2; roinit ffffffff; apt; rouninit; apt",
    // Unmatched RoUninitialize and CoUninitialize (each in its own process).
    "rouninit; apt",
    "roinit 0; rouninit; apt; rouninit; apt",
    "roinit 1; rouninit; apt; rouninit; apt",
    "originate 80004005 my-err; rouninit; restricted",
    "putinfo own; own; rouninit; own; errorinfo; own",
    "originate 80004005 my-err; couninit; restricted",
    "putinfo own; own; couninit; own; errorinfo; own",
    // Mixing CoInitializeEx, OleInitialize, RoInitialize, CoUninitialize, OleUninitialize and RoUninitialize.
    "coinit 2; apt; roinit 0; apt; roinit 1; apt; rouninit; apt; couninit; apt",
    "coinit 2; roinit 0; apt; couninit; apt; rouninit; apt",
    "coinit 2; roinit 0; couninit; apt; couninit; apt",
    "coinit 2; roinit 0; couninit; couninit; rouninit; apt",
    "coinit 2; roinit 0; rouninit; apt; rouninit; apt",
    "coinit 2; roinit 0; rouninit; rouninit; couninit; apt",
    "roinit 0; apt; coinit 2; apt; coinit 0; apt; oleinit; apt; oleuninit; apt; couninit; apt; rouninit; apt",
    "coinit 0; apt; roinit 1; apt; roinit 0; apt; rouninit; apt; couninit; apt",
    "coinit 0; roinit 1; apt; couninit; apt; rouninit; apt",
    "coinit 0; roinit 1; couninit; apt; couninit; apt",
    "coinit 0; roinit 1; rouninit; apt; rouninit; apt",
    "roinit 1; apt; coinit 0; apt; coinit 2; apt; oleinit; apt; oleuninit; apt; couninit; apt; rouninit; apt",
    "roinit 0; couninit; apt",
    "roinit 0; couninit; rouninit; apt",
    "coinit 2; rouninit; apt; couninit; apt",
    "roinit 1; couninit; apt",
    "roinit 1; couninit; rouninit; apt",
    "coinit 0; rouninit; apt; couninit; apt",
    // Thread error object lifetime across CoUninitialize and RoUninitialize.
    "coinit 0; coinit 0; originate 80004005 my-err; couninit; restricted; originate 80004005 my-err; couninit; restricted",
    "coinit 2; putinfo own; own; couninit; own; errorinfo",
    "roinit 0; roinit 0; originate 80004005 my-err; rouninit; restricted; originate 80004005 my-err; rouninit; restricted",
    "roinit 0; roinit 0; putinfo own; own; rouninit; own; rouninit; own; errorinfo",
    "coinit 0; roinit 1; originate 80004005 my-err; rouninit; restricted; originate 80004005 my-err; couninit; restricted",
    "coinit 0; roinit 1; originate 80004005 my-err; couninit; restricted; originate 80004005 my-err; rouninit; restricted",
    "coinit 0; roinit 1; putinfo own; own; rouninit; own; couninit; own",
    "coinit 0; roinit 1; putinfo own; own; couninit; own; rouninit; own",
    "coinit 2; originate 80004005 my-err; roinit 1; restricted; couninit",
    "originate 80004005 my-err; roinit 2; restricted",
    // RoGetActivationFactory and RoActivateInstance across apartment states.
    "apt; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; factory Windows.UI.ViewManagement.UISettings; factory Windows.Storage.ApplicationData; wrongiid Windows.Data.Xml.Dom.XmlDocument; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; activate Windows.UI.ViewManagement.UISettings; activate Windows.Storage.ApplicationData; restricted; errorinfo",
    "originate 80004005 my-err; factory Windows.Data.Xml.Dom.XmlDocument; restricted; originate 80004005 my-err; activate Windows.Data.Xml.Dom.XmlDocument; restricted",
    "factory -; factorynull My.Class2721; factorynull Windows.Data.Xml.Dom.XmlDocument; factorynull -; activate -; activatenull My.Class2721; activatenull Windows.Data.Xml.Dom.XmlDocument; activatenull -; restricted",
    "roinit 1; factory -; restricted; factorynull My.Class2721; restricted; factorynull Windows.Data.Xml.Dom.XmlDocument; restricted; factorynull -; restricted; activate -; restricted; activatenull My.Class2721; restricted; activatenull Windows.Data.Xml.Dom.XmlDocument; restricted; activatenull -; restricted; rouninit",
    "roinit 1; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; factory Windows.UI.ViewManagement.UISettings; factory Windows.Storage.ApplicationData; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; activate Windows.UI.ViewManagement.UISettings; activate Windows.Storage.ApplicationData; rouninit; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument",
    "roinit 0; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; factory Windows.Storage.ApplicationData; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; activate Windows.Storage.ApplicationData; rouninit; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument",
    "coinit 0; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; factory Windows.Storage.ApplicationData; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; activate Windows.Storage.ApplicationData; couninit; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument",
    "coinit 2; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; factory Windows.Storage.ApplicationData; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; activate Windows.Storage.ApplicationData; couninit; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument",
    "other roinit 1; apt; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; factory Windows.Storage.ApplicationData; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; activate Windows.Storage.ApplicationData; other rouninit; apt; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument",
    "other coinit 0; apt; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; other couninit; apt; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument",
    "inc; apt; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; activate My.Class2721; activate Windows.Data.Xml.Dom.XmlDocument; dec; apt; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument",
    "other roinit 0; apt; factory My.Class2721; factory Windows.Data.Xml.Dom.XmlDocument; activate Windows.Data.Xml.Dom.XmlDocument; other factory Windows.Data.Xml.Dom.XmlDocument; other activate Windows.Data.Xml.Dom.XmlDocument; other rouninit",
    // Marshalling and disconnection when RoUninitialize ends an STA or MTA.
    "roinit 0; other roinit 1; marshal; other unmarshal; rouninit; other callproxy; other releaseproxy; other rouninit; own",
    "roinit 0; other roinit 1; other marshal; unmarshal; other rouninit; callproxy; releaseproxy; rouninit; own",
};

struct Own : IErrorInfo {
    LONG count = 1;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out)
    {
        *out = 0;
        if (iid != IID_IUnknown && iid != IID_IErrorInfo)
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
static CO_MTA_USAGE_COOKIE g_cookie;
static IStream *g_stream;
static IUnknown *g_proxy;

static std::wstring wide(const std::string &s) { return std::wstring(s.begin(), s.end()); }
static std::string narrow(const std::wstring &s)
{
    std::string out;
    for (wchar_t c : s)
        out += c < 0x7F ? (char)c : '?';
    return out;
}

static HSTRING hstring(const std::string &token)
{
    if (token == "-")
        return 0;
    std::wstring s = wide(token);
    HSTRING h = 0;
    WindowsCreateString(s.c_str(), (UINT32)s.size(), &h);
    return h;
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

static const char *shape(void *p)
{
    return p == (void *)0x77 ? "unwritten" : p ? "some" : "null";
}

static HRESULT guarded_call(int which, HSTRING hs)
{
    __try {
        switch (which) {
        case 0:
            RoUninitialize();
            return 0;
        case 1:
            CoUninitialize();
            return 0;
        case 2:
            return RoGetActivationFactory(hs, __uuidof(IActivationFactory), 0);
        case 3:
            return RoActivateInstance(hs, 0);
        }
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return (HRESULT)GetExceptionCode();
    }
    return 0;
}

static std::string step(const std::vector<std::string> &w)
{
    const std::string &op = w[0];
    auto hex = [&](size_t i) { return (DWORD)strtoul(w[i].c_str(), 0, 16); };
    if (op == "roinit")
        return format("%08lx", (unsigned long)RoInitialize((RO_INIT_TYPE)hex(1)));
    if (op == "rouninit") {
        HRESULT code = guarded_call(0, 0);
        return code ? format("fault %08lx", (unsigned long)code) : "done";
    }
    if (op == "coinit")
        return format("%08lx", (unsigned long)CoInitializeEx(0, hex(1)));
    if (op == "couninit") {
        HRESULT code = guarded_call(1, 0);
        return code ? format("fault %08lx", (unsigned long)code) : "done";
    }
    if (op == "oleinit")
        return format("%08lx", (unsigned long)OleInitialize(0));
    if (op == "oleuninit") {
        OleUninitialize();
        return "done";
    }
    if (op == "inc") {
        g_cookie = 0;
        HRESULT hr = CoIncrementMTAUsage(&g_cookie);
        return format("%08lx %s", (unsigned long)hr, g_cookie ? "set" : "null");
    }
    if (op == "dec")
        return format("%08lx", (unsigned long)CoDecrementMTAUsage(g_cookie));
    if (op == "apt") {
        APTTYPE t = (APTTYPE)-1;
        APTTYPEQUALIFIER q = (APTTYPEQUALIFIER)77;
        HRESULT hr = CoGetApartmentType(&t, &q);
        return format("%08lx/%d/%d", (unsigned long)hr, (int)t, (int)q);
    }
    if (op == "ctxtoken") {
        ULONG_PTR token = 0x77;
        HRESULT hr = CoGetContextToken(&token);
        return format("%08lx %s", (unsigned long)hr, token == 0x77 ? "unwritten" : token ? "some" : "null");
    }
    if (op == "factory" || op == "wrongiid") {
        void *f = (void *)0x77;
        HSTRING hs = hstring(w[1]);
        HRESULT hr = RoGetActivationFactory(hs, op == "factory" ? __uuidof(IActivationFactory) : IID_IPersist, &f);
        WindowsDeleteString(hs);
        const char *s = shape(f);
        if (f && f != (void *)0x77)
            ((IUnknown *)f)->Release();
        return format("%08lx %s", (unsigned long)hr, s);
    }
    if (op == "factorynull") {
        HSTRING hs = hstring(w[1]);
        HRESULT hr = guarded_call(2, hs);
        WindowsDeleteString(hs);
        return format("%08lx", (unsigned long)hr);
    }
    if (op == "activate") {
        IInspectable *ins = (IInspectable *)0x77;
        HSTRING hs = hstring(w[1]);
        HRESULT hr = RoActivateInstance(hs, &ins);
        WindowsDeleteString(hs);
        const char *s = shape(ins);
        if (ins && ins != (IInspectable *)0x77)
            ins->Release();
        return format("%08lx %s", (unsigned long)hr, s);
    }
    if (op == "activatenull") {
        HSTRING hs = hstring(w[1]);
        HRESULT hr = guarded_call(3, hs);
        WindowsDeleteString(hs);
        return format("%08lx", (unsigned long)hr);
    }
    if (op == "originate") {
        HSTRING hs = hstring(w[2]);
        BOOL ok = RoOriginateError((HRESULT)hex(1), hs);
        WindowsDeleteString(hs);
        return format("%d", (int)ok);
    }
    if (op == "restricted") {
        IRestrictedErrorInfo *info = (IRestrictedErrorInfo *)0x77;
        HRESULT hr = GetRestrictedErrorInfo(&info);
        if (info == (IRestrictedErrorInfo *)0x77 || !info)
            return format("%08lx %s", (unsigned long)hr, shape(info));
        BSTR d = 0, text = 0, sid = 0;
        HRESULT err = 0;
        info->GetErrorDetails(&d, &err, &text, &sid);
        std::wstring wt = text ? std::wstring(text, SysStringLen(text)) : L"";
        std::string tag = wt.compare(0, 2, L"my") == 0 ? narrow(wt) : "other";
        SysFreeString(d);
        SysFreeString(text);
        SysFreeString(sid);
        ULONG left = info->Release();
        return format("%08lx %08lx %s left %lu", (unsigned long)hr, (unsigned long)err, tag.c_str(), (unsigned long)left);
    }
    if (op == "putinfo") {
        IErrorInfo *info = w[1] == "own" ? &g_own : 0;
        return format("%08lx", (unsigned long)SetErrorInfo(0, info));
    }
    if (op == "errorinfo") {
        IErrorInfo *info = (IErrorInfo *)0x77;
        HRESULT hr = GetErrorInfo(0, &info);
        const char *s = shape(info);
        if (info && info != (IErrorInfo *)0x77)
            info->Release();
        return format("%08lx %s", (unsigned long)hr, s);
    }
    if (op == "own")
        return format("%ld", (long)g_own.count);
    if (op == "marshal") {
        g_stream = 0;
        HRESULT hr = CoMarshalInterThreadInterfaceInStream(IID_IUnknown, (IUnknown *)&g_own, &g_stream);
        return format("%08lx %s", (unsigned long)hr, g_stream ? "some" : "null");
    }
    if (op == "unmarshal") {
        g_proxy = 0;
        HRESULT hr = CoGetInterfaceAndReleaseStream(g_stream, IID_IUnknown, (void **)&g_proxy);
        g_stream = 0;
        return format("%08lx %s", (unsigned long)hr, !g_proxy ? "null" : g_proxy == (IUnknown *)&g_own ? "direct" : "proxy");
    }
    if (op == "callproxy") {
        IErrorInfo *ei = 0;
        HRESULT hr = g_proxy->QueryInterface(IID_IErrorInfo, (void **)&ei);
        if (ei)
            ei->Release();
        return format("%08lx %s", (unsigned long)hr, ei ? "some" : "null");
    }
    if (op == "releaseproxy") {
        ULONG left = g_proxy->Release();
        g_proxy = 0;
        return format("%lu", (unsigned long)left);
    }
    return "?";
}

struct Worker {
    HANDLE ask;
    HANDLE answered;
    std::vector<std::string> words;
    std::string result;
};
static Worker g_workers[2];

static DWORD WINAPI worker_proc(void *param)
{
    Worker *worker = (Worker *)param;
    for (;;) {
        WaitForSingleObject(worker->ask, INFINITE);
        worker->result = step(worker->words);
        SetEvent(worker->answered);
    }
}

int main(int argc, char **argv)
{
    int n = argc > 1 ? atoi(argv[1]) : 0;
    if (n < 0 || n >= (int)(sizeof SCENARIOS / sizeof *SCENARIOS))
        return 99;
    for (int i = 0; i < 2; i++) {
        g_workers[i].ask = CreateEventW(0, FALSE, FALSE, 0);
        g_workers[i].answered = CreateEventW(0, FALSE, FALSE, 0);
        CreateThread(0, 0, worker_proc, &g_workers[i], 0, 0);
    }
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
        if (words[0] == "other" || words[0] == "third") {
            Worker &worker = g_workers[words[0] == "other" ? 0 : 1];
            words.erase(words.begin());
            worker.words = words;
            SetEvent(worker.ask);
            WaitForSingleObject(worker.answered, INFINITE);
            result = worker.result;
        } else {
            result = step(words);
        }
        printf("%s = %s\n", one.c_str(), result.c_str());
        fflush(stdout);
    }
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
