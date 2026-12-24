/* Pictures on WinRT toasts of a desktop program (#1015): which image
 * sources Windows takes and what a source it cannot load does to the
 * toast. The program registers its AppUserModelID with a Start-menu
 * shortcut (as Microsoft's desktop toast sample does), then shows one
 * toast per source, each with a tag of its own, and prints Show's
 * HRESULT, the events that come in 3 s (a Failed event, its error) and
 * which tags the history holds afterwards (a toast Windows dropped is not
 * there).
 * Each toast is looked for on the screen 2 s after Show (its picture's
 * red and blue pixels counted), then hidden.
 * Build: cl /nologo /EHsc pic1015.cpp runtimeobject.lib shell32.lib ole32.lib propsys.lib user32.lib gdi32.lib
 * Run: pic1015.exe (it writes pic1015.png and pic1015.bmp next to itself).
 * Output: inline in src/shell/notifications.rs' tests.
 */
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <roapi.h>
#include <winstring.h>
#include <wrl/client.h>
#include <wrl/event.h>
#include <wrl/wrappers/corewrappers.h>
#include <windows.ui.notifications.h>
#include <windows.data.xml.dom.h>
#include <windows.foundation.collections.h>
#include <stdio.h>
#include <string.h>
#include <string>
#include <shobjidl.h>
#include <shlobj.h>
#include <propkey.h>
#include <propvarutil.h>

using namespace ABI::Windows::UI::Notifications;
using namespace ABI::Windows::Data::Xml::Dom;
using namespace ABI::Windows::Foundation;
using namespace ABI::Windows::Foundation::Collections;
using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Callback;
using Microsoft::WRL::Wrappers::HStringReference;
using Microsoft::WRL::Wrappers::HString;

static const wchar_t *AUMID = L"OTW.Probe1015";
static HANDLE event_seen;

typedef ITypedEventHandler<ToastNotification *, IInspectable *> Activated;
typedef ITypedEventHandler<ToastNotification *, ToastDismissedEventArgs *> Dismissed;
typedef ITypedEventHandler<ToastNotification *, ToastFailedEventArgs *> Failed;

// A 64 x 64 PNG: red, green / blue, white quarters.
static const unsigned char PNG[] = {0x89,0x50,0x4e,0x47,0x0d,0x0a,0x1a,0x0a,0x00,0x00,0x00,0x0d,0x49,0x48,0x44,0x52,0x00,0x00,0x00,0x40,0x00,0x00,0x00,0x40,0x08,0x02,0x00,0x00,0x00,0x25,0x0b,0xe6,0x89,0x00,0x00,0x00,0x54,0x49,0x44,0x41,0x54,0x78,0xda,0xed,0xcf,0xb1,0x0d,0x00,0x40,0x0c,0x02,0x31,0xf6,0x5f,0x3a,0x3f,0x43,0x0a,0x8a,0xbc,0x8c,0xae,0x47,0xce,0x24,0xd5,0x32,0xc7,0x03,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0xf8,0x10,0xd0,0x7e,0x68,0x0f,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x60,0xbd,0x07,0x44,0xb5,0xe9,0x5a,0xa7,0x7f,0x50,0x77,0x00,0x00,0x00,0x00,0x49,0x45,0x4e,0x44,0xae,0x42,0x60,0x82};

static void look(const char *tag);

static void write_files(std::wstring dir) {
    look("before any toast");
    FILE *f = _wfopen((dir + L"pic1015.png").c_str(), L"wb");
    if (f) { fwrite(PNG, 1, sizeof PNG, f); fclose(f); }
    // 2 x 2, 24 bits.
    unsigned char bmp[70] = {'B','M', 70,0,0,0, 0,0,0,0, 54,0,0,0, 40,0,0,0, 2,0,0,0, 2,0,0,0, 1,0, 24,0, 0,0,0,0, 16,0,0,0};
    unsigned char px[16] = {255,0,0, 255,255,255, 0,0, 0,0,255, 0,255,0, 0,0};
    memcpy(bmp + 54, px, 16);
    f = _wfopen((dir + L"pic1015.bmp").c_str(), L"wb");
    if (f) { fwrite(bmp, 1, sizeof bmp, f); fclose(f); }
}

static HRESULT shortcut() {
    wchar_t exe[MAX_PATH];
    GetModuleFileNameW(nullptr, exe, MAX_PATH);
    PWSTR programs = nullptr;
    HRESULT h = SHGetKnownFolderPath(FOLDERID_Programs, 0, nullptr, &programs);
    if (FAILED(h)) return h;
    std::wstring link = std::wstring(programs) + L"\\OTW Probe 1015.lnk";
    CoTaskMemFree(programs);
    ComPtr<IShellLinkW> sl;
    h = CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&sl));
    if (FAILED(h)) return h;
    sl->SetPath(exe);
    ComPtr<IPropertyStore> store;
    sl.As(&store);
    PROPVARIANT v;
    InitPropVariantFromString(AUMID, &v);
    h = store->SetValue(PKEY_AppUserModel_ID, v);
    PropVariantClear(&v);
    if (FAILED(h)) return h;
    store->Commit();
    ComPtr<IPersistFile> file;
    sl.As(&file);
    return file->Save(link.c_str(), TRUE);
}

static ComPtr<IXmlDocument> load(const std::wstring &xml) {
    ComPtr<IInspectable> inst;
    RoActivateInstance(HStringReference(RuntimeClass_Windows_Data_Xml_Dom_XmlDocument).Get(), &inst);
    ComPtr<IXmlDocument> doc;
    inst.As(&doc);
    ComPtr<IXmlDocumentIO> io;
    inst.As(&io);
    HRESULT h = io->LoadXml(HStringReference(xml.c_str()).Get());
    if (FAILED(h)) printf("LoadXml %08lx\n", h);
    return doc;
}


// The screen's pixels of exactly red and of exactly blue (the picture's
// quarters), 2 s after a toast showed: whether its picture is on it.
static void look(const char *tag) {
    Sleep(2000);
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    HDC screen = GetDC(nullptr), mem = CreateCompatibleDC(screen);
    BITMAPINFO bi = {};
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    void *bits = nullptr;
    HBITMAP dib = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
    HGDIOBJ old = SelectObject(mem, dib);
    BitBlt(mem, 0, 0, w, h, screen, 0, 0, SRCCOPY | CAPTUREBLT);
    unsigned red = 0, blue = 0, x0 = w, y0 = h, x1 = 0, y1 = 0;
    for (int y = 0; y < h; y++)
        for (int x = 0; x < w; x++) {
            unsigned p = ((unsigned *)bits)[y * w + x] & 0xFFFFFF;
            if (p == 0xFF0000 || p == 0x0000FF) {
                if (p == 0xFF0000) red++; else blue++;
                if ((unsigned)x < x0) x0 = x;
                if ((unsigned)y < y0) y0 = y;
                if ((unsigned)x > x1) x1 = x;
                if ((unsigned)y > y1) y1 = y;
            }
        }
    printf("%s on screen %dx%d: red %u blue %u", tag, w, h, red, blue);
    if (red + blue) printf(" in (%u,%u)-(%u,%u)", x0, y0, x1, y1);
    printf("\n");
    SelectObject(mem, old);
    DeleteObject(dib);
    DeleteDC(mem);
    ReleaseDC(nullptr, screen);
}

static void show(IToastNotifier *notifier, IToastNotificationFactory *toasts, const char *tag, const std::wstring &image) {
    std::wstring xml = L"<toast><visual><binding template=\"ToastGeneric\"><text>" + std::wstring(tag, tag + strlen(tag)) + L"</text>" + image + L"</binding></visual></toast>";
    ComPtr<IXmlDocument> doc = load(xml);
    ComPtr<IToastNotification> toast;
    toasts->CreateToastNotification(doc.Get(), &toast);
    ComPtr<IToastNotification2> toast2;
    toast.As(&toast2);
    std::wstring wtag(tag, tag + strlen(tag));
    toast2->put_Tag(HStringReference(wtag.c_str()).Get());
    EventRegistrationToken t;
    std::string name = tag;
    toast->add_Failed(Callback<Failed>([name](IToastNotification *, IToastFailedEventArgs *args) -> HRESULT {
        HRESULT code = 0;
        args->get_ErrorCode(&code);
        printf("%s event Failed %08lx\n", name.c_str(), code);
        SetEvent(event_seen);
        return S_OK;
    }).Get(), &t);
    toast->add_Dismissed(Callback<Dismissed>([name](IToastNotification *, IToastDismissedEventArgs *args) -> HRESULT {
        ToastDismissalReason r = (ToastDismissalReason)-1;
        args->get_Reason(&r);
        printf("%s event Dismissed %d\n", name.c_str(), (int)r);
        SetEvent(event_seen);
        return S_OK;
    }).Get(), &t);
    HRESULT h = notifier->Show(toast.Get());
    printf("%s Show %08lx\n", tag, h);
    look(tag);
    notifier->Hide(toast.Get());
    DWORD w = WaitForSingleObject(event_seen, 3000);
    printf("%s %s\n", tag, w == WAIT_OBJECT_0 ? "an event came" : "no event in 3 s");
    Sleep(1000);
}

static int lnk_round();
static int lnk_echo();

int main(int argc, char **argv) {
    if (argc >= 2 && !strcmp(argv[1], "lnk"))
        return lnk_round();
    if (argc >= 2 && !strcmp(argv[1], "echo"))
        return lnk_echo();
    setvbuf(stdout, nullptr, _IONBF, 0);
    event_seen = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    RoInitialize(RO_INIT_MULTITHREADED);
    printf("shortcut %08lx\n", shortcut());
    printf("SetCurrentProcessExplicitAppUserModelID %08lx\n", SetCurrentProcessExplicitAppUserModelID(AUMID));
    Sleep(3000);  // The Start menu picks the shortcut up.
    wchar_t exe[MAX_PATH];
    GetModuleFileNameW(nullptr, exe, MAX_PATH);
    std::wstring dir = exe;
    dir = dir.substr(0, dir.rfind(L'\\') + 1);
    write_files(dir);
    std::wstring slashed = dir;
    for (auto &c : slashed) if (c == L'\\') c = L'/';

    ComPtr<IToastNotificationManagerStatics> manager;
    RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotificationManager).Get(), IID_PPV_ARGS(&manager));
    ComPtr<IToastNotificationFactory> toasts;
    RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotification).Get(), IID_PPV_ARGS(&toasts));
    ComPtr<IToastNotifier> notifier;
    HRESULT h = manager->CreateToastNotifierWithId(HStringReference(AUMID).Get(), &notifier);
    printf("CreateToastNotifierWithId %08lx\n", h);
    if (!notifier) return 1;
    NotificationSetting setting = (NotificationSetting)-1;
    h = notifier->get_Setting(&setting);
    printf("Setting %08lx value %d\n", h, (int)setting);

    auto img = [](const std::wstring &attrs) { return L"<image " + attrs + L"/>"; };
    show(notifier.Get(), toasts.Get(), "none", L"");
    show(notifier.Get(), toasts.Get(), "fileuri", img(L"placement=\"appLogoOverride\" src=\"file:///" + slashed + L"pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "plainpath", img(L"placement=\"appLogoOverride\" src=\"" + dir + L"pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "hero", img(L"placement=\"hero\" src=\"file:///" + slashed + L"pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "bmp", img(L"placement=\"hero\" src=\"file:///" + slashed + L"pic1015.bmp\""));
    show(notifier.Get(), toasts.Get(), "circle", img(L"placement=\"appLogoOverride\" hint-crop=\"circle\" src=\"file:///" + slashed + L"pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "inline", img(L"src=\"file:///" + slashed + L"pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "missing", img(L"placement=\"appLogoOverride\" src=\"file:///" + slashed + L"nothere.png\""));
    show(notifier.Get(), toasts.Get(), "missinghero", img(L"placement=\"hero\" src=\"file:///C:/nothere/nothere.png\""));
    show(notifier.Get(), toasts.Get(), "notpicture", img(L"src=\"file:///" + slashed + L"pic1015.exe\""));
    show(notifier.Get(), toasts.Get(), "relative", img(L"src=\"pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "msappx", img(L"src=\"ms-appx:///pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "msappdata", img(L"src=\"ms-appdata:///local/pic1015.png\""));
    show(notifier.Get(), toasts.Get(), "http", img(L"src=\"https://raw.githubusercontent.com/github/explore/main/topics/rust/rust.png\""));
    show(notifier.Get(), toasts.Get(), "emptysrc", img(L"src=\"\""));
    Sleep(2000);

    ComPtr<IToastNotificationManagerStatics2> manager2;
    manager.As(&manager2);
    ComPtr<IToastNotificationHistory> history;
    manager2->get_History(&history);
    ComPtr<IToastNotificationHistory2> history2;
    history.As(&history2);
    if (!history2) { printf("no IToastNotificationHistory2\n"); return 0; }
    ComPtr<IVectorView<ToastNotification *>> list;
    h = history2->GetHistoryWithId(HStringReference(AUMID).Get(), &list);
    unsigned n = 0;
    if (list) list->get_Size(&n);
    printf("GetHistoryWithId %08lx count %u:", h, n);
    for (unsigned i = 0; i < n; i++) {
        ComPtr<IToastNotification> t;
        list->GetAt(i, &t);
        ComPtr<IToastNotification2> t2;
        t.As(&t2);
        HString tag;
        t2->get_Tag(tag.GetAddressOf());
        printf(" %ls", tag.GetRawBuffer(nullptr));
    }
    printf("\ndone\n");
    return 0;
}

/* #1820, a round of its own: `pic1015.exe lnk`. What ShellExecuteEx does
 * with a shortcut (.lnk) whose target is a program: the target's command
 * line, current directory and STARTUPINFO's show command (the target is
 * this program, `pic1015.exe echo ...`, which writes them down), with and
 * without lpParameters, lpDirectory, a show command of the caller's and
 * the shortcut's own, and through cmd's `start`. The probe's path is
 * printed as <exe>, its folder as <dir>. */
static std::wstring lnk_dir;

static std::wstring lnk_replace(std::wstring text, const std::wstring &what, const wchar_t *with) {
    for (size_t at; !what.empty() && (at = text.find(what)) != std::wstring::npos;)
        text.replace(at, what.size(), with);
    return text;
}

static int lnk_echo() {
    STARTUPINFOW si = {sizeof si};
    wchar_t cwd[MAX_PATH];
    GetStartupInfoW(&si);
    GetCurrentDirectoryW(MAX_PATH, cwd);
    wchar_t temp[MAX_PATH];
    GetTempPathW(MAX_PATH, temp);
    std::wstring file = std::wstring(temp) + L"otw-lnk1820\\echo.txt";
    FILE *f = _wfopen(file.c_str(), L"w, ccs=UTF-8");
    if (!f)
        return 1;
    fwprintf(f, L"line=[%ls] cwd=[%ls] flags=%#lx show=%d\n", GetCommandLineW(), cwd, si.dwFlags, si.wShowWindow);
    fclose(f);
    return 0;
}

static HRESULT lnk_make(const std::wstring &path, const wchar_t *args, const wchar_t *work, int show) {
    wchar_t exe[MAX_PATH];
    GetModuleFileNameW(nullptr, exe, MAX_PATH);
    ComPtr<IShellLinkW> sl;
    HRESULT h = CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&sl));
    if (FAILED(h)) return h;
    sl->SetPath(exe);
    sl->SetArguments(args);
    if (work)
        sl->SetWorkingDirectory(work);
    sl->SetShowCmd(show);
    ComPtr<IPersistFile> file;
    sl.As(&file);
    return file->Save(path.c_str(), TRUE);
}

static void lnk_report(const char *name, BOOL ok, DWORD error, HANDLE process) {
    wchar_t exe[MAX_PATH];
    GetModuleFileNameW(nullptr, exe, MAX_PATH);
    std::wstring echo = lnk_dir + L"\\echo.txt";
    if (process) {
        WaitForSingleObject(process, 10000);
        CloseHandle(process);
    } else {
        Sleep(3000);
    }
    std::wstring text = L"(nothing)";
    FILE *f = _wfopen(echo.c_str(), L"r, ccs=UTF-8");
    if (f) {
        wchar_t line[2048] = L"";
        fgetws(line, 2048, f);
        fclose(f);
        text = line;
        while (!text.empty() && (text.back() == L'\n' || text.back() == L'\r'))
            text.pop_back();
    }
    DeleteFileW(echo.c_str());
    text = lnk_replace(text, exe, L"<exe>");
    text = lnk_replace(text, lnk_dir, L"<dir>");
    printf("%s: ok=%d error=%lu process=%d | %ls\n", name, ok, ok ? 0 : error, process != nullptr, text.c_str());
}

static void lnk_run(const char *name, const std::wstring &file, const wchar_t *verb, const wchar_t *params, const wchar_t *directory, int show) {
    SHELLEXECUTEINFOW info = {sizeof info};
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = verb;
    info.lpFile = file.c_str();
    info.lpParameters = params;
    info.lpDirectory = directory;
    info.nShow = show;
    BOOL ok = ShellExecuteExW(&info);
    DWORD error = GetLastError();
    lnk_report(name, ok, error, ok ? info.hProcess : nullptr);
}

static int lnk_round() {
    wchar_t temp[MAX_PATH];
    setvbuf(stdout, nullptr, _IONBF, 0);
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    GetTempPathW(MAX_PATH, temp);
    lnk_dir = std::wstring(temp) + L"otw-lnk1820";
    CreateDirectoryW(lnk_dir.c_str(), nullptr);
    CreateDirectoryW((lnk_dir + L"\\work").c_str(), nullptr);
    CreateDirectoryW((lnk_dir + L"\\other").c_str(), nullptr);
    std::wstring full = lnk_dir + L"\\full.lnk", bare = lnk_dir + L"\\bare.lnk";
    printf("make full %08lx\n", lnk_make(full, L"echo \"a b\" c", (lnk_dir + L"\\work").c_str(), SW_SHOWMAXIMIZED));
    printf("make bare %08lx\n", lnk_make(bare, L"echo", nullptr, SW_SHOWNORMAL));
    SetCurrentDirectoryW((lnk_dir + L"\\other").c_str());
    lnk_run("full", full, nullptr, nullptr, nullptr, SW_SHOWNORMAL);
    lnk_run("full open", full, L"open", nullptr, nullptr, SW_SHOWNORMAL);
    lnk_run("full params", full, nullptr, L"extra x", nullptr, SW_SHOWNORMAL);
    lnk_run("full directory", full, nullptr, nullptr, temp, SW_SHOWNORMAL);
    lnk_run("full show-min", full, nullptr, nullptr, nullptr, SW_SHOWMINNOACTIVE);
    lnk_run("full show-hide", full, nullptr, nullptr, nullptr, SW_HIDE);
    lnk_run("bare", bare, nullptr, nullptr, nullptr, SW_SHOWNORMAL);
    lnk_run("bare show-min", bare, nullptr, nullptr, nullptr, SW_SHOWMINNOACTIVE);
    lnk_run("bare directory", bare, nullptr, nullptr, temp, SW_SHOWNORMAL);
    lnk_run("bare params", bare, nullptr, L"extra x", nullptr, SW_SHOWNORMAL);
    {
        /* cmd's start (cmd /c start "" "full.lnk" [extra]). */
        static const wchar_t *tails[] = {L"", L" extra x"};
        for (int i = 0; i < 2; i++) {
            std::wstring command = L"cmd.exe /c start \"\" \"" + full + L"\"" + tails[i];
            STARTUPINFOW si = {sizeof si};
            PROCESS_INFORMATION pi;
            BOOL ok = CreateProcessW(nullptr, &command[0], nullptr, nullptr, FALSE, 0, nullptr, nullptr, &si, &pi);
            DWORD code = 0;
            if (ok) {
                WaitForSingleObject(pi.hProcess, 10000);
                GetExitCodeProcess(pi.hProcess, &code);
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
            }
            printf("cmd exit %lu: ", code);
            lnk_report(i ? "cmd start params" : "cmd start", ok, GetLastError(), nullptr);
        }
    }
    printf("end\n");
    return 0;
}
