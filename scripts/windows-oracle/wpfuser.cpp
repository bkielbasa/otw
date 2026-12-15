/* What WPF's dispatcher and automation peers ask of user32 and
 * UIAutomationCore (#457, #460), and how Windows keeps a window's title
 * (#461):
 *  - SetMessageExtraInfo / GetMessageExtraInfo: per thread, the value
 *    returned, 64-bit values, and what taking a posted message and a real
 *    input message (SendInput's dwExtraInfo) does to it.
 *  - UiaGetReservedMixedAttributeValue / UiaGetReservedNotSupportedValue:
 *    the HRESULT, whether each call hands out the same object, which
 *    interfaces it answers and what AddRef/Release return.
 *  - A window whose class procedure is DefWindowProcW itself (WPF's
 *    HwndWrapper class) subclassed by a Unicode procedure that passes
 *    WM_SETTEXT on with CallWindowProcW: what GetWindowTextW/A read back.
 * Output: inline in the unit tests of nt6/display.rs, user.rs, xp_user.rs
 * and unicode.rs (crates/otw-win32-core/src/win32).
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <unknwn.h>
#include <oaidl.h>

extern "C" HRESULT WINAPI UiaGetReservedMixedAttributeValue(IUnknown **);
extern "C" HRESULT WINAPI UiaGetReservedNotSupportedValue(IUnknown **);

static DWORD WINAPI other_thread(LPVOID) {
    printf("thread2 Get initial %llx\n", (unsigned long long)GetMessageExtraInfo());
    printf("thread2 Set(7) -> %llx\n", (unsigned long long)SetMessageExtraInfo(7));
    printf("thread2 Get %llx\n", (unsigned long long)GetMessageExtraInfo());
    return 0;
}

static WNDPROC old_proc;
static LRESULT CALLBACK subclass(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_SETTEXT && lp)
        printf("subclass WM_SETTEXT IsWindowUnicode=%d text[0..2]=%04x %04x\n", IsWindowUnicode(hwnd), ((WCHAR *)lp)[0], ((WCHAR *)lp)[1]);
    return CallWindowProcW(old_proc, hwnd, msg, wp, lp);
}

static void extra_info(void) {
    printf("Get initial %llx\n", (unsigned long long)GetMessageExtraInfo());
    printf("Set(1234) -> %llx\n", (unsigned long long)SetMessageExtraInfo(0x1234));
    printf("Get %llx\n", (unsigned long long)GetMessageExtraInfo());
    printf("Set(0123456789abcdef) -> %llx\n", (unsigned long long)SetMessageExtraInfo((LPARAM)0x0123456789abcdefLL));
    printf("Get %llx\n", (unsigned long long)GetMessageExtraInfo());
    HANDLE t = CreateThread(NULL, 0, other_thread, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    printf("Get after thread2 %llx\n", (unsigned long long)GetMessageExtraInfo());

    HWND w = CreateWindowExW(0, L"STATIC", L"x", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 0, 200, 100, NULL, NULL, NULL, NULL);
    MSG m;
    SetMessageExtraInfo(0x55);
    PostMessageW(w, WM_USER, 0, 0);
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
        if (m.message == WM_USER) printf("after taking posted WM_USER: Get %llx\n", (unsigned long long)GetMessageExtraInfo());
        DispatchMessageW(&m);
    }
    SetMessageExtraInfo(0x55);
    PostMessageW(w, WM_KEYDOWN, 'A', 0);
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) {
        if (m.message == WM_KEYDOWN) printf("after taking posted WM_KEYDOWN: Get %llx\n", (unsigned long long)GetMessageExtraInfo());
        DispatchMessageW(&m);
    }
    SetForegroundWindow(w);
    SetFocus(w);
    SetMessageExtraInfo(0x55);
    INPUT in[2] = {};
    in[0].type = INPUT_KEYBOARD; in[0].ki.wVk = 'B'; in[0].ki.dwExtraInfo = 0x99;
    in[1].type = INPUT_KEYBOARD; in[1].ki.wVk = 'B'; in[1].ki.dwFlags = KEYEVENTF_KEYUP; in[1].ki.dwExtraInfo = 0x98;
    printf("SendInput %u\n", SendInput(2, in, sizeof(INPUT)));
    DWORD until = GetTickCount() + 2000;
    int seen = 0;
    while (GetTickCount() < until && seen < 2) {
        if (!PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) { Sleep(10); continue; }
        if (m.message == WM_KEYDOWN || m.message == WM_KEYUP) {
            printf("after taking input %s: Get %llx\n", m.message == WM_KEYDOWN ? "WM_KEYDOWN" : "WM_KEYUP", (unsigned long long)GetMessageExtraInfo());
            seen++;
        }
        DispatchMessageW(&m);
    }
    printf("after the queue: Get %llx\n", (unsigned long long)GetMessageExtraInfo());
    DestroyWindow(w);
}

static void reserved(const char *name, HRESULT (WINAPI *get)(IUnknown **), IUnknown **keep) {
    IUnknown *a = NULL, *b = NULL;
    HRESULT h1 = get(&a), h2 = get(&b);
    printf("%s hr %lx %lx same %d null %d\n", name, h1, h2, a == b, a == NULL);
    *keep = a;
    if (!a) return;
    IUnknown *u = NULL;
    HRESULT q = a->QueryInterface(IID_IUnknown, (void **)&u);
    printf("%s QI(IUnknown) %lx same %d\n", name, q, u == a);
    IDispatch *d = NULL;
    q = a->QueryInterface(IID_IDispatch, (void **)&d);
    printf("%s QI(IDispatch) %lx out %d\n", name, q, d != NULL);
    IMarshal *mm = NULL;
    q = a->QueryInterface(IID_IMarshal, (void **)&mm);
    printf("%s QI(IMarshal) %lx out %d\n", name, q, mm != NULL);
    void *any = (void *)1;
    static const GUID other = {0x12345678, 0x1234, 0x1234, {1, 2, 3, 4, 5, 6, 7, 8}};
    q = a->QueryInterface(other, &any);
    printf("%s QI(other) %lx out %p\n", name, q, any);
    printf("%s AddRef %lu %lu\n", name, a->AddRef(), a->AddRef());
    printf("%s Release %lu %lu %lu %lu\n", name, a->Release(), a->Release(), a->Release(), a->Release());
}

static void titles(void) {
    WNDCLASSEXW wc = {sizeof wc};
    wc.lpfnWndProc = (WNDPROC)GetProcAddress(GetModuleHandleW(L"user32.dll"), "DefWindowProcW");
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"OtwDefProcW";
    printf("RegisterClassExW %d\n", RegisterClassExW(&wc) != 0);
    HWND w = CreateWindowExW(0, L"OtwDefProcW", L"", WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, NULL, NULL, wc.hInstance, NULL);
    printf("IsWindowUnicode %d\n", IsWindowUnicode(w));
    old_proc = (WNDPROC)SetWindowLongPtrW(w, GWLP_WNDPROC, (LONG_PTR)subclass);
    printf("old proc is DefWindowProcW %d\n", old_proc == wc.lpfnWndProc);
    printf("SetWindowTextW %d\n", SetWindowTextW(w, L"OTW WPF"));
    WCHAR wide[64] = {};
    char narrow[64] = {};
    int nw = GetWindowTextW(w, wide, 64), na = GetWindowTextA(w, narrow, 64);
    printf("GetWindowTextW %d %ls\nGetWindowTextA %d %s\n", nw, wide, na, narrow);
    printf("SetWindowTextA %d\n", SetWindowTextA(w, "Plain A"));
    nw = GetWindowTextW(w, wide, 64);
    printf("GetWindowTextW %d %ls\n", nw, wide);
    DestroyWindow(w);
}

int main(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    extra_info();
    IUnknown *mixed, *unsupported;
    reserved("Mixed", UiaGetReservedMixedAttributeValue, &mixed);
    reserved("NotSupported", UiaGetReservedNotSupportedValue, &unsupported);
    printf("Mixed == NotSupported %d\n", mixed == unsupported);
    titles();
    return 0;
}
