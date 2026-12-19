/* CLRHOST.EXE: a native program that starts the .NET Framework 4 runtime
 * itself through MSCOREE's hosting API (#444), as native hosts and
 * plug-in loaders do: CLRCreateInstance -> ICLRMetaHost::GetRuntime ->
 * ICLRRuntimeInfo::GetInterface(CLSID_CLRRuntimeHost) ->
 * ICLRRuntimeHost::Start -> ExecuteInDefaultAppDomain, which calls
 * `static int Greeter.Run(string)` in Greeter.dll next to the program
 * (scripts/guests/dotnet/clrhost). Its exit code is what Run returned.
 * Built for x86 and x64 by scripts/build-clrhost-guest.sh.
 *
 * A by-hand tool (#910): no test runs it and nothing builds it but that
 * script. What OTW's MSCOREE does for it is pinned by the unit tests of
 * crates/otw-win32-core/src/win32/mscoree.rs; run it to find and confirm
 * (`otw-vm C:\apps\clrhost64\CLRHOST.EXE --run` on a drive with the .NET
 * Framework). */
#include <windows.h>
#include <stdio.h>

typedef struct IUnknownish IUnknownish;

/* The interfaces' methods in vtable order (metahost.h, mscoree.h). */
typedef struct ICLRMetaHost {
    struct {
        HRESULT(STDMETHODCALLTYPE *QueryInterface)(void *, REFIID, void **);
        ULONG(STDMETHODCALLTYPE *AddRef)(void *);
        ULONG(STDMETHODCALLTYPE *Release)(void *);
        HRESULT(STDMETHODCALLTYPE *GetRuntime)(void *, LPCWSTR, REFIID, void **);
    } *v;
} ICLRMetaHost;

typedef struct ICLRRuntimeInfo {
    struct {
        HRESULT(STDMETHODCALLTYPE *QueryInterface)(void *, REFIID, void **);
        ULONG(STDMETHODCALLTYPE *AddRef)(void *);
        ULONG(STDMETHODCALLTYPE *Release)(void *);
        HRESULT(STDMETHODCALLTYPE *GetVersionString)(void *, LPWSTR, DWORD *);
        HRESULT(STDMETHODCALLTYPE *GetRuntimeDirectory)(void *, LPWSTR, DWORD *);
        HRESULT(STDMETHODCALLTYPE *IsLoaded)(void *, HANDLE, BOOL *);
        HRESULT(STDMETHODCALLTYPE *LoadErrorString)(void *, UINT, LPWSTR, DWORD *, LONG);
        HRESULT(STDMETHODCALLTYPE *LoadLibrary)(void *, LPCWSTR, HMODULE *);
        HRESULT(STDMETHODCALLTYPE *GetProcAddress)(void *, LPCSTR, LPVOID *);
        HRESULT(STDMETHODCALLTYPE *GetInterface)(void *, REFCLSID, REFIID, void **);
    } *v;
} ICLRRuntimeInfo;

typedef struct ICLRRuntimeHost {
    struct {
        HRESULT(STDMETHODCALLTYPE *QueryInterface)(void *, REFIID, void **);
        ULONG(STDMETHODCALLTYPE *AddRef)(void *);
        ULONG(STDMETHODCALLTYPE *Release)(void *);
        HRESULT(STDMETHODCALLTYPE *Start)(void *);
        HRESULT(STDMETHODCALLTYPE *Stop)(void *);
        HRESULT(STDMETHODCALLTYPE *SetHostControl)(void *, void *);
        HRESULT(STDMETHODCALLTYPE *GetCLRControl)(void *, void **);
        HRESULT(STDMETHODCALLTYPE *UnloadAppDomain)(void *, DWORD, BOOL);
        HRESULT(STDMETHODCALLTYPE *ExecuteInAppDomain)(void *, DWORD, void *, void *);
        HRESULT(STDMETHODCALLTYPE *GetCurrentAppDomainId)(void *, DWORD *);
        HRESULT(STDMETHODCALLTYPE *ExecuteApplication)(void *, LPCWSTR, DWORD, LPCWSTR *, DWORD, LPCWSTR *, int *);
        HRESULT(STDMETHODCALLTYPE *ExecuteInDefaultAppDomain)(void *, LPCWSTR, LPCWSTR, LPCWSTR, LPCWSTR, DWORD *);
    } *v;
} ICLRRuntimeHost;

static const GUID CLSID_CLRMetaHost = {0x9280188d, 0x0e8e, 0x4867, {0xb3, 0x0c, 0x7f, 0xa8, 0x38, 0x84, 0xe8, 0xde}};
static const GUID IID_ICLRMetaHost = {0xd332db9e, 0xb9b3, 0x4125, {0x82, 0x07, 0xa1, 0x48, 0x84, 0xf5, 0x32, 0x16}};
static const GUID IID_ICLRRuntimeInfo = {0xbd39d1d2, 0xba2f, 0x486a, {0x89, 0xb0, 0xb4, 0xb0, 0xcb, 0x46, 0x68, 0x91}};
static const GUID CLSID_CLRRuntimeHost = {0x90f1a06e, 0x7712, 0x4762, {0x86, 0xb5, 0x7a, 0x5e, 0xba, 0x6b, 0xdb, 0x02}};
static const GUID IID_ICLRRuntimeHost = {0x90f1a06c, 0x7712, 0x4762, {0x86, 0xb5, 0x7a, 0x5e, 0xba, 0x6b, 0xdb, 0x02}};

typedef HRESULT(WINAPI *CreateInstance)(REFCLSID, REFIID, void **);

static int fail(const char *what, HRESULT hr) {
    printf("%s failed: 0x%08lx\n", what, (unsigned long)hr);
    fflush(stdout);
    return 1;
}

int main(void) {
    HMODULE mscoree = LoadLibraryW(L"mscoree.dll");
    CreateInstance create = mscoree ? (CreateInstance)(void *)GetProcAddress(mscoree, "CLRCreateInstance") : NULL;
    if (!create)
        return fail("CLRCreateInstance lookup", (HRESULT)GetLastError());
    ICLRMetaHost *meta = NULL;
    HRESULT hr = create(&CLSID_CLRMetaHost, &IID_ICLRMetaHost, (void **)&meta);
    if (FAILED(hr))
        return fail("CLRCreateInstance", hr);
    ICLRRuntimeInfo *info = NULL;
    hr = meta->v->GetRuntime(meta, L"v4.0.30319", &IID_ICLRRuntimeInfo, (void **)&info);
    if (FAILED(hr))
        return fail("ICLRMetaHost::GetRuntime", hr);
    WCHAR version[64];
    DWORD length = 64;
    hr = info->v->GetVersionString(info, version, &length);
    if (FAILED(hr))
        return fail("ICLRRuntimeInfo::GetVersionString", hr);
    printf("runtime %ls\n", version);
    ICLRRuntimeHost *host = NULL;
    hr = info->v->GetInterface(info, &CLSID_CLRRuntimeHost, &IID_ICLRRuntimeHost, (void **)&host);
    if (FAILED(hr))
        return fail("ICLRRuntimeInfo::GetInterface", hr);
    hr = host->v->Start(host);
    if (FAILED(hr))
        return fail("ICLRRuntimeHost::Start", hr);
    WCHAR path[MAX_PATH];
    DWORD n = GetModuleFileNameW(NULL, path, MAX_PATH);
    while (n > 0 && path[n - 1] != L'\\')
        n--;
    lstrcpyW(path + n, L"Greeter.dll");
    DWORD result = 0;
    fflush(stdout);
    hr = host->v->ExecuteInDefaultAppDomain(host, path, L"Greeter", L"Run", L"a native host", &result);
    if (FAILED(hr))
        return fail("ICLRRuntimeHost::ExecuteInDefaultAppDomain", hr);
    printf("Run returned %lu\n", (unsigned long)result);
    fflush(stdout);
    host->v->Stop(host);
    return (int)result;
}
