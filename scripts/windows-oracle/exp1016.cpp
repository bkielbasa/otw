/* A toast's future ExpirationTime and scheduled toasts of a desktop
 * program (#1016). The program registers its AppUserModelID with a
 * Start-menu shortcut (as pic1015.cpp), then:
 * - shows a toast whose ExpirationTime is 6 s ahead and prints the
 *   events that come and the history's tags at 2 s and at 10 s;
 * - schedules a toast (ScheduledToastNotification) 5 s ahead and one in
 *   the past, prints AddToSchedule's HRESULTs, the schedule's count,
 *   the events and the history before and after its time; removes one
 *   from the schedule;
 * - prints the IIDs of the scheduled toast's interfaces.
 * Build: cl /nologo /EHsc exp1016.cpp runtimeobject.lib shell32.lib ole32.lib propsys.lib
 * Output: inline in crates/otw-win32-com/src/win32/toast/tests.rs.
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

static const wchar_t *AUMID = L"OTW.Probe1016";
static DWORD start;

typedef ITypedEventHandler<ToastNotification *, ToastDismissedEventArgs *> Dismissed;
typedef ITypedEventHandler<ToastNotification *, ToastFailedEventArgs *> Failed;

static void guid(const char *name, REFIID g) {
    printf("iid %s %08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x\n", name, g.Data1, g.Data2, g.Data3, g.Data4[0], g.Data4[1], g.Data4[2], g.Data4[3], g.Data4[4], g.Data4[5], g.Data4[6], g.Data4[7]);
}

static double secs() { return (GetTickCount() - start) / 1000.0; }

static HRESULT shortcut() {
    wchar_t exe[MAX_PATH];
    GetModuleFileNameW(nullptr, exe, MAX_PATH);
    PWSTR programs = nullptr;
    HRESULT h = SHGetKnownFolderPath(FOLDERID_Programs, 0, nullptr, &programs);
    if (FAILED(h)) return h;
    std::wstring link = std::wstring(programs) + L"\\OTW Probe 1016.lnk";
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

static ComPtr<IToastNotificationHistory2> history2;

static void history(const char *when) {
    ComPtr<IVectorView<ToastNotification *>> list;
    HRESULT h = history2->GetHistoryWithId(HStringReference(AUMID).Get(), &list);
    unsigned n = 0;
    if (list) list->get_Size(&n);
    printf("%5.1f %s: history %08lx count %u:", secs(), when, h, n);
    for (unsigned i = 0; i < n; i++) {
        ComPtr<IToastNotification> t;
        list->GetAt(i, &t);
        ComPtr<IToastNotification2> t2;
        t.As(&t2);
        HString tag;
        t2->get_Tag(tag.GetAddressOf());
        printf(" %ls", tag.GetRawBuffer(nullptr));
    }
    printf("\n");
}

static void schedule_count(IToastNotifier *notifier, const char *when) {
    ComPtr<IVectorView<ScheduledToastNotification *>> list;
    HRESULT h = notifier->GetScheduledToastNotifications(&list);
    unsigned n = 0;
    if (list) list->get_Size(&n);
    printf("%5.1f %s: GetScheduledToastNotifications %08lx count %u\n", secs(), when, h, n);
}

static DateTime now_plus(int seconds) {
    FILETIME ft;
    GetSystemTimeAsFileTime(&ft);
    DateTime d;
    d.UniversalTime = (((INT64)ft.dwHighDateTime << 32) | ft.dwLowDateTime) + (INT64)seconds * 10000000;
    return d;
}

static std::wstring xml_of(const wchar_t *text) {
    return std::wstring(L"<toast><visual><binding template=\"ToastGeneric\"><text>") + text + L"</text></binding></visual></toast>";
}

int main() {
    setvbuf(stdout, nullptr, _IONBF, 0);
    start = GetTickCount();
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    RoInitialize(RO_INIT_MULTITHREADED);
    guid("IScheduledToastNotification", __uuidof(IScheduledToastNotification));
    guid("IScheduledToastNotification2", __uuidof(IScheduledToastNotification2));
    guid("IScheduledToastNotification3", __uuidof(IScheduledToastNotification3));
    guid("IScheduledToastNotificationFactory", __uuidof(IScheduledToastNotificationFactory));
    guid("IVectorView<ScheduledToastNotification>", __uuidof(IVectorView<ScheduledToastNotification *>));
    guid("IToastNotifier2", __uuidof(IToastNotifier2));
    guid("IToastNotification4", __uuidof(IToastNotification4));
    guid("IToastActivatedEventArgs2", __uuidof(IToastActivatedEventArgs2));
    printf("shortcut %08lx\n", shortcut());
    printf("SetCurrentProcessExplicitAppUserModelID %08lx\n", SetCurrentProcessExplicitAppUserModelID(AUMID));
    Sleep(3000);
    ComPtr<IToastNotificationManagerStatics> manager;
    RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotificationManager).Get(), IID_PPV_ARGS(&manager));
    ComPtr<IToastNotificationFactory> toasts;
    RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotification).Get(), IID_PPV_ARGS(&toasts));
    ComPtr<IScheduledToastNotificationFactory> scheduled;
    HRESULT h = RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ScheduledToastNotification).Get(), IID_PPV_ARGS(&scheduled));
    printf("ScheduledToastNotification factory %08lx\n", h);
    ComPtr<IPropertyValueStatics> values;
    RoGetActivationFactory(HStringReference(RuntimeClass_Windows_Foundation_PropertyValue).Get(), IID_PPV_ARGS(&values));
    ComPtr<IToastNotifier> notifier;
    h = manager->CreateToastNotifierWithId(HStringReference(AUMID).Get(), &notifier);
    printf("CreateToastNotifierWithId %08lx\n", h);
    if (!notifier) return 1;
    ComPtr<IToastNotificationManagerStatics2> manager2;
    manager.As(&manager2);
    ComPtr<IToastNotificationHistory> hist;
    manager2->get_History(&hist);
    hist.As(&history2);
    if (!history2) { printf("no IToastNotificationHistory2\n"); return 0; }
    history("start");

    // ── ExpirationTime 6 s ahead ──
    {
        ComPtr<IToastNotification> toast;
        toasts->CreateToastNotification(load(xml_of(L"expires")).Get(), &toast);
        ComPtr<IToastNotification2> t2;
        toast.As(&t2);
        t2->put_Tag(HStringReference(L"expires").Get());
        ComPtr<IInspectable> when;
        values->CreateDateTime(now_plus(6), &when);
        ComPtr<IReference<DateTime>> ref;
        when.As(&ref);
        h = toast->put_ExpirationTime(ref.Get());
        printf("put_ExpirationTime(+6 s) %08lx\n", h);
        EventRegistrationToken t;
        toast->add_Dismissed(Callback<Dismissed>([](IToastNotification *, IToastDismissedEventArgs *args) -> HRESULT {
            ToastDismissalReason r = (ToastDismissalReason)-1;
            args->get_Reason(&r);
            printf("%5.1f expires event Dismissed %d\n", secs(), (int)r);
            return S_OK;
        }).Get(), &t);
        toast->add_Failed(Callback<Failed>([](IToastNotification *, IToastFailedEventArgs *args) -> HRESULT {
            HRESULT code = 0;
            args->get_ErrorCode(&code);
            printf("%5.1f expires event Failed %08lx\n", secs(), code);
            return S_OK;
        }).Get(), &t);
        h = notifier->Show(toast.Get());
        printf("%5.1f expires Show %08lx\n", secs(), h);
        Sleep(2000);
        history("expires +2 s");
        Sleep(8000);
        history("expires +10 s");
        h = notifier->Hide(toast.Get());
        printf("Hide after expiry %08lx\n", h);
        Sleep(1000);
    }

    // ── Scheduled toasts ──
    {
        ComPtr<IScheduledToastNotification> soon, past;
        h = scheduled->CreateScheduledToastNotification(load(xml_of(L"scheduled")).Get(), now_plus(5), &soon);
        printf("CreateScheduledToastNotification(+5 s) %08lx\n", h);
        h = scheduled->CreateScheduledToastNotification(load(xml_of(L"past")).Get(), now_plus(-60), &past);
        printf("CreateScheduledToastNotification(-60 s) %08lx\n", h);
        HString runtime;
        ComPtr<IInspectable> insp;
        soon.As(&insp);
        insp->GetRuntimeClassName(runtime.GetAddressOf());
        printf("scheduled GetRuntimeClassName %ls\n", runtime.GetRawBuffer(nullptr));
        DateTime got = {};
        soon->get_DeliveryTime(&got);
        printf("DeliveryTime matches %d\n", got.UniversalTime != 0);
        HString id;
        h = soon->get_Id(id.GetAddressOf());
        printf("get_Id %08lx [%ls]\n", h, id.GetRawBuffer(nullptr));
        h = soon->put_Id(HStringReference(L"soon-id").Get());
        printf("put_Id %08lx\n", h);
        ComPtr<IScheduledToastNotification2> s2;
        soon.As(&s2);
        if (s2) {
            h = s2->put_Tag(HStringReference(L"scheduled").Get());
            printf("scheduled put_Tag %08lx\n", h);
        }
        ComPtr<IScheduledToastNotification2> p2;
        if (past) { past.As(&p2); if (p2) p2->put_Tag(HStringReference(L"past").Get()); }
        if (past) {
            h = notifier->AddToSchedule(past.Get());
            printf("AddToSchedule(past) %08lx\n", h);
        }
        schedule_count(notifier.Get(), "after past");
        h = notifier->AddToSchedule(soon.Get());
        printf("%5.1f AddToSchedule(+5 s) %08lx\n", secs(), h);
        h = notifier->AddToSchedule(soon.Get());
        printf("AddToSchedule again %08lx\n", h);
        schedule_count(notifier.Get(), "after soon");
        history("scheduled +0 s");
        Sleep(8000);
        schedule_count(notifier.Get(), "scheduled +8 s");
        history("scheduled +8 s");
        // One removed before its time.
        ComPtr<IScheduledToastNotification> later;
        scheduled->CreateScheduledToastNotification(load(xml_of(L"later")).Get(), now_plus(60), &later);
        h = notifier->AddToSchedule(later.Get());
        printf("AddToSchedule(+60 s) %08lx\n", h);
        schedule_count(notifier.Get(), "later added");
        h = notifier->RemoveFromSchedule(later.Get());
        printf("RemoveFromSchedule %08lx\n", h);
        h = notifier->RemoveFromSchedule(later.Get());
        printf("RemoveFromSchedule again %08lx\n", h);
        schedule_count(notifier.Get(), "later removed");
    }
    printf("done\n");
    return 0;
}
