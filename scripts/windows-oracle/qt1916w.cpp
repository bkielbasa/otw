// What Windows answers for the Windows Runtime class KeePassXC 2.8 asks
// before it unlocks a database (#1916): Windows Hello's
// Windows.Security.Credentials.KeyCredentialManager, its statics'
// IsSupportedAsync (an IAsyncOperation<bool>): the IIDs, the factory's
// interfaces, the operation's status at once and later, its result, its
// IAsyncInfo, its class name and the Completed handler's call.
//
// cl /nologo /W3 /MT /EHsc qt1916w.cpp runtimeobject.lib
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <roapi.h>
#include <winstring.h>
#include <windows.foundation.h>
#include <windows.security.credentials.h>
#include <stdio.h>

using namespace ABI::Windows::Foundation;
using namespace ABI::Windows::Security::Credentials;

static void guid(const char *name, const GUID &g)
{
    printf("iid %s %08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x\n", name, g.Data1, g.Data2, g.Data3, g.Data4[0], g.Data4[1], g.Data4[2], g.Data4[3], g.Data4[4], g.Data4[5], g.Data4[6], g.Data4[7]);
}

// A Completed handler that notes its call.
struct Handler : IAsyncOperationCompletedHandler<bool> {
    LONG refs = 1;
    int calls = 0;
    AsyncStatus status = AsyncStatus::Started;
    DWORD thread = 0;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override
    {
        if (iid == __uuidof(IUnknown) || iid == __uuidof(IAsyncOperationCompletedHandler<bool>) || iid == __uuidof(IAgileObject)) {
            *out = this;
            AddRef();
            return S_OK;
        }
        *out = nullptr;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&refs); }
    ULONG STDMETHODCALLTYPE Release() override { return InterlockedDecrement(&refs); }
    HRESULT STDMETHODCALLTYPE Invoke(IAsyncOperation<bool> *, AsyncStatus s) override
    {
        calls++;
        status = s;
        thread = GetCurrentThreadId();
        return S_OK;
    }
};

int main()
{
    HRESULT hr = RoInitialize(RO_INIT_MULTITHREADED);
    printf("roinit hr=%08lx\n", (unsigned long)hr);
    guid("IKeyCredentialManagerStatics", __uuidof(IKeyCredentialManagerStatics));
    guid("IAsyncOperation<bool>", __uuidof(IAsyncOperation<bool>));
    guid("IAsyncOperationCompletedHandler<bool>", __uuidof(IAsyncOperationCompletedHandler<bool>));
    guid("IAsyncInfo", __uuidof(IAsyncInfo));
    HSTRING cls = nullptr;
    const wchar_t *name = RuntimeClass_Windows_Security_Credentials_KeyCredentialManager;
    WindowsCreateString(name, (UINT32)wcslen(name), &cls);
    IKeyCredentialManagerStatics *statics = nullptr;
    hr = RoGetActivationFactory(cls, __uuidof(IKeyCredentialManagerStatics), (void **)&statics);
    printf("factory-statics hr=%08lx\n", (unsigned long)hr);
    IActivationFactory *activation = nullptr;
    hr = RoGetActivationFactory(cls, __uuidof(IActivationFactory), (void **)&activation);
    printf("factory-activation hr=%08lx\n", (unsigned long)hr);
    if (activation) {
        IInspectable *instance = nullptr;
        hr = activation->ActivateInstance(&instance);
        printf("activate-instance hr=%08lx\n", (unsigned long)hr);
    }
    if (!statics)
        return 0;
    IAsyncOperation<bool> *op = nullptr;
    hr = statics->IsSupportedAsync(&op);
    printf("issupported hr=%08lx op=%s\n", (unsigned long)hr, op ? "nonzero" : "0");
    if (!op)
        return 0;
    IAsyncInfo *info = nullptr;
    hr = op->QueryInterface(__uuidof(IAsyncInfo), (void **)&info);
    printf("qi-asyncinfo hr=%08lx\n", (unsigned long)hr);
    IAgileObject *agile = nullptr;
    printf("qi-agile hr=%08lx\n", (unsigned long)op->QueryInterface(__uuidof(IAgileObject), (void **)&agile));
    AsyncStatus status = AsyncStatus::Started;
    info->get_Status(&status);
    printf("status-at-once=%d\n", (int)status);
    Handler handler;
    hr = op->put_Completed(&handler);
    printf("put-completed hr=%08lx calls-at-once=%d\n", (unsigned long)hr, handler.calls);
    for (int i = 0; i < 1000 && handler.calls == 0; i++)
        Sleep(10);
    info->get_Status(&status);
    printf("status=%d handler-calls=%d handler-status=%d handler-on-caller-thread=%d\n", (int)status, handler.calls, (int)handler.status, handler.thread == GetCurrentThreadId());
    hr = op->put_Completed(&handler);
    printf("put-completed-again hr=%08lx\n", (unsigned long)hr);
    IAsyncOperationCompletedHandler<bool> *got = nullptr;
    hr = op->get_Completed(&got);
    printf("get-completed hr=%08lx same=%d\n", (unsigned long)hr, got == &handler);
    boolean result = 2;
    hr = op->GetResults(&result);
    printf("results hr=%08lx value=%d\n", (unsigned long)hr, (int)result);
    HRESULT code = 1;
    info->get_ErrorCode(&code);
    unsigned int id = 0;
    info->get_Id(&id);
    printf("errorcode=%08lx id-nonzero=%d\n", (unsigned long)code, id != 0);
    HSTRING runtime = nullptr;
    hr = op->GetRuntimeClassName(&runtime);
    printf("class hr=%08lx name=%ls\n", (unsigned long)hr, runtime ? WindowsGetStringRawBuffer(runtime, nullptr) : L"(none)");
    TrustLevel trust = BaseTrust;
    op->GetTrustLevel(&trust);
    printf("trust=%d\n", (int)trust);
    hr = info->Close();
    printf("close hr=%08lx\n", (unsigned long)hr);
    hr = op->GetResults(&result);
    printf("results-after-close hr=%08lx\n", (unsigned long)hr);
    return 0;
}
