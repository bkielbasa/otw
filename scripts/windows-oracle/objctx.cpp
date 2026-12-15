/* COM's object contexts as CoreCLR's runtime callable wrappers use them
 * (#466): CoGetContextToken and CoGetObjectContext outside an apartment,
 * in a single-threaded one, in the multithreaded one (explicit and
 * implicit), on two threads; which interfaces the context object
 * answers; what its AddRef and Release return; and
 * IContextCallback::ContextCallback called from inside the context.
 * Output: inline in the unit tests of nt6/clr.rs
 * (crates/otw-win32-core/src/win32).
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <objbase.h>
#include <ctxtcall.h>
#include <stdio.h>

/* IObjContext (objidl.idl has it only in its private part). */
static const IID IID_IObjContext_ = {0x000001c6, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

static void *main_sta_token;

static const char *iname(REFIID iid) {
    if (iid == IID_IUnknown) return "IUnknown";
    if (iid == IID_IContextCallback) return "IContextCallback";
    if (iid == IID_IObjContext_) return "IObjContext";
    if (iid == IID_IComThreadingInfo) return "IComThreadingInfo";
    if (iid == IID_IMarshal) return "IMarshal";
    if (iid == IID_IAgileObject) return "IAgileObject";
    if (iid == IID_IDispatch) return "IDispatch";
    return "?";
}

static void tokens(const char *who) {
    ULONG_PTR token = 0x1111;
    HRESULT h = CoGetContextToken(&token);
    IUnknown *ctx = (IUnknown *)0x2222;
    HRESULT h2 = CoGetObjectContext(IID_IUnknown, (void **)&ctx);
    printf("%s CoGetContextToken %lx token %s CoGetObjectContext(IUnknown) %lx out %s same %d\n", who, h,
           token == 0 ? "0" : token == 0x1111 ? "untouched" : "set", h2, ctx == NULL ? "0" : ctx == (IUnknown *)0x2222 ? "untouched" : "set",
           SUCCEEDED(h) && SUCCEEDED(h2) && (void *)token == (void *)ctx);
    if (SUCCEEDED(h) && main_sta_token) printf("%s same token as the main thread's STA %d\n", who, (void *)token == main_sta_token);
    if (SUCCEEDED(h2) && ctx) {
        const IID *iids[] = {&IID_IUnknown, &IID_IContextCallback, &IID_IObjContext_, &IID_IComThreadingInfo, &IID_IMarshal, &IID_IAgileObject, &IID_IDispatch};
        for (int i = 0; i < 7; i++) {
            void *p = (void *)1;
            HRESULT q = ctx->QueryInterface(*iids[i], &p);
            printf("%s context QI(%s) %lx %s\n", who, iname(*iids[i]), q, p == NULL ? "0" : p == (void *)ctx ? "itself" : p == (void *)1 ? "untouched" : "other");
            if (SUCCEEDED(q)) ((IUnknown *)p)->Release();
        }
        ULONG a = ctx->AddRef(), b = ctx->AddRef(), c = ctx->Release(), d = ctx->Release();
        printf("%s context AddRef %lu %lu Release %lu %lu\n", who, a, b, c, d);
        ctx->Release();
    }
}

static HRESULT __stdcall callback(ComCallData *data) {
    printf("callback on thread same %d param %d\n", GetCurrentThreadId() == (DWORD)(ULONG_PTR)data->pUserDefined, data->pUserDefined != NULL);
    return 0x12345;
}

static DWORD WINAPI implicit_mta(LPVOID) {
    tokens("implicit-mta");
    return 0;
}
static DWORD WINAPI no_apartment(LPVOID) {
    tokens("other-thread-no-mta");
    return 0;
}
static DWORD WINAPI sta2(LPVOID) {
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    tokens("sta2");
    CoUninitialize();
    return 0;
}
static DWORD WINAPI mta(LPVOID) {
    CoInitializeEx(NULL, COINIT_MULTITHREADED);
    tokens("mta");
    HANDLE t = CreateThread(NULL, 0, implicit_mta, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CoUninitialize();
    return 0;
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    tokens("none");
    HANDLE t = CreateThread(NULL, 0, no_apartment, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    printf("CoInitializeEx STA %lx\n", CoInitializeEx(NULL, COINIT_APARTMENTTHREADED));
    ULONG_PTR token = 0;
    CoGetContextToken(&token);
    main_sta_token = (void *)token;
    tokens("sta");
    IContextCallback *cb = NULL;
    HRESULT h = CoGetObjectContext(IID_IContextCallback, (void **)&cb);
    printf("CoGetObjectContext(IContextCallback) %lx same as token %d\n", h, (void *)cb == main_sta_token);
    if (cb) {
        ComCallData data = {};
        data.pUserDefined = (void *)(ULONG_PTR)GetCurrentThreadId();
        h = cb->ContextCallback(callback, &data, IID_IEnumVARIANT, 3, NULL);
        printf("ContextCallback(IID_IEnumVARIANT, 3) %lx\n", h);
        cb->Release();
    }
    t = CreateThread(NULL, 0, sta2, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    t = CreateThread(NULL, 0, mta, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CoUninitialize();
    tokens("after-uninit");
    return 0;
}
