/* WinRT toast notifications (#584): what an unpackaged desktop program
 * gets from Windows.UI.Notifications and Windows.Data.Xml.Dom, through
 * the raw ABI interfaces (no C++/WinRT):
 * - the IIDs of the interfaces and delegates OTW answers, from the SDK's
 *   headers;
 * - RoGetActivationFactory of the three classes, and the interfaces each
 *   factory and object answers to, and its runtime class name;
 * - XmlDocument.LoadXml of good and bad XML, GetXml of what was loaded;
 * - CreateToastNotifier() with no id and CreateToastNotifierWithId of an
 *   id no shortcut has, its Setting, Show of a toast, Hide of it, Show
 *   of a toast with no <toast> element, and the events that come (which
 *   thread, in which order), ExpirationTime, Tag, Group, SuppressPopup;
 * - ToastNotificationHistory's Remove/Clear of an id;
 * - GetTemplateContent(ToastText02)'s XML.
 * Build: cl /nologo /EHsc toast584.cpp runtimeobject.lib shell32.lib;
 * run plain, then as `toast584.exe aumid` (an explicit AppUserModelID,
 * toasts of one tag, an expired one, the history cleared).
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
#include <stdio.h>
#include <shobjidl.h>
#include <shellapi.h>

using namespace ABI::Windows::UI::Notifications;
using namespace ABI::Windows::Data::Xml::Dom;
using namespace ABI::Windows::Foundation;
using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Callback;
using Microsoft::WRL::Wrappers::HStringReference;
using Microsoft::WRL::Wrappers::HString;

static DWORD main_thread;

static void guid(const char *name, REFIID g) {
    printf("iid %s %08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x\n", name, g.Data1, g.Data2, g.Data3, g.Data4[0], g.Data4[1], g.Data4[2], g.Data4[3], g.Data4[4], g.Data4[5], g.Data4[6], g.Data4[7]);
}

typedef ITypedEventHandler<ToastNotification *, IInspectable *> Activated;
typedef ITypedEventHandler<ToastNotification *, ToastDismissedEventArgs *> Dismissed;
typedef ITypedEventHandler<ToastNotification *, ToastFailedEventArgs *> Failed;

static void iids() {
    guid("IToastNotificationManagerStatics", __uuidof(IToastNotificationManagerStatics));
    guid("IToastNotificationManagerStatics2", __uuidof(IToastNotificationManagerStatics2));
    guid("IToastNotificationManagerStatics4", __uuidof(IToastNotificationManagerStatics4));
    guid("IToastNotifier", __uuidof(IToastNotifier));
    guid("IToastNotifier2", __uuidof(IToastNotifier2));
    guid("IToastNotificationFactory", __uuidof(IToastNotificationFactory));
    guid("IToastNotification", __uuidof(IToastNotification));
    guid("IToastNotification2", __uuidof(IToastNotification2));
    guid("IToastNotification3", __uuidof(IToastNotification3));
    guid("IToastNotification4", __uuidof(IToastNotification4));
    guid("IToastActivatedEventArgs", __uuidof(IToastActivatedEventArgs));
    guid("IToastActivatedEventArgs2", __uuidof(IToastActivatedEventArgs2));
    guid("IToastDismissedEventArgs", __uuidof(IToastDismissedEventArgs));
    guid("IToastFailedEventArgs", __uuidof(IToastFailedEventArgs));
    guid("IToastNotificationHistory", __uuidof(IToastNotificationHistory));
    guid("IXmlDocument", __uuidof(IXmlDocument));
    guid("IXmlDocumentIO", __uuidof(IXmlDocumentIO));
    guid("IXmlNodeSerializer", __uuidof(IXmlNodeSerializer));
    guid("IXmlNode", __uuidof(IXmlNode));
    guid("Activated", __uuidof(Activated));
    guid("Dismissed", __uuidof(Dismissed));
    guid("Failed", __uuidof(Failed));
}

static void answers(const char *what, IUnknown *o) {
    struct { const char *name; IID iid; } list[] = {
        {"IInspectable", __uuidof(IInspectable)},
        {"IAgileObject", __uuidof(IAgileObject)},
        {"IMarshal", IID_IMarshal},
        {"IActivationFactory", __uuidof(IActivationFactory)},
        {"IToastNotificationManagerStatics", __uuidof(IToastNotificationManagerStatics)},
        {"IToastNotificationManagerStatics2", __uuidof(IToastNotificationManagerStatics2)},
        {"IToastNotificationManagerStatics4", __uuidof(IToastNotificationManagerStatics4)},
        {"IToastNotifier", __uuidof(IToastNotifier)},
        {"IToastNotifier2", __uuidof(IToastNotifier2)},
        {"IToastNotificationFactory", __uuidof(IToastNotificationFactory)},
        {"IToastNotification", __uuidof(IToastNotification)},
        {"IToastNotification2", __uuidof(IToastNotification2)},
        {"IToastNotification3", __uuidof(IToastNotification3)},
        {"IToastNotification4", __uuidof(IToastNotification4)},
        {"IToastNotificationHistory", __uuidof(IToastNotificationHistory)},
        {"IXmlDocument", __uuidof(IXmlDocument)},
        {"IXmlDocumentIO", __uuidof(IXmlDocumentIO)},
        {"IXmlNodeSerializer", __uuidof(IXmlNodeSerializer)},
        {"IXmlNode", __uuidof(IXmlNode)},
    };
    printf("%s answers:", what);
    for (auto &e : list) {
        IUnknown *u = nullptr;
        if (SUCCEEDED(o->QueryInterface(e.iid, (void **)&u)) && u) {
            printf(" %s", e.name);
            u->Release();
        }
    }
    printf("\n");
    ComPtr<IInspectable> i;
    if (SUCCEEDED(o->QueryInterface(IID_PPV_ARGS(&i)))) {
        HSTRING name = nullptr;
        HRESULT h = i->GetRuntimeClassName(&name);
        printf("%s GetRuntimeClassName %08lx \"%ls\"\n", what, h, name ? WindowsGetStringRawBuffer(name, nullptr) : L"");
        WindowsDeleteString(name);
    }
}

static const char *thread() {
    return GetCurrentThreadId() == main_thread ? "main" : "other";
}

static HANDLE event_seen;

static void hook(const char *name, IToastNotification *toast) {
    EventRegistrationToken a = {}, d = {}, f = {};
    HRESULT h1 = toast->add_Activated(Callback<Activated>([name](IToastNotification *, IInspectable *args) -> HRESULT {
        printf("%s event Activated on %s thread\n", name, thread());
        SetEvent(event_seen);
        return S_OK;
    }).Get(), &a);
    HRESULT h2 = toast->add_Dismissed(Callback<Dismissed>([name](IToastNotification *, IToastDismissedEventArgs *args) -> HRESULT {
        ToastDismissalReason reason = (ToastDismissalReason)-1;
        HRESULT h = args->get_Reason(&reason);
        printf("%s event Dismissed reason %d (%08lx) on %s thread\n", name, (int)reason, h, thread());
        SetEvent(event_seen);
        return S_OK;
    }).Get(), &d);
    HRESULT h3 = toast->add_Failed(Callback<Failed>([name](IToastNotification *, IToastFailedEventArgs *args) -> HRESULT {
        HRESULT code = 0;
        HRESULT h = args->get_ErrorCode(&code);
        printf("%s event Failed error %08lx (%08lx) on %s thread\n", name, code, h, thread());
        SetEvent(event_seen);
        return S_OK;
    }).Get(), &f);
    printf("%s add_Activated %08lx token %lld add_Dismissed %08lx token %lld add_Failed %08lx token %lld\n", name, h1, a.value, h2, d.value, h3, f.value);
}

static void wait(const char *what) {
    DWORD w = WaitForSingleObject(event_seen, 3000);
    printf("%s: %s\n", what, w == WAIT_OBJECT_0 ? "an event came" : "no event in 3 s");
    Sleep(500);
}

static ComPtr<IXmlDocument> load(const wchar_t *xml, const char *name) {
    ComPtr<IInspectable> inst;
    HRESULT h = RoActivateInstance(HStringReference(RuntimeClass_Windows_Data_Xml_Dom_XmlDocument).Get(), &inst);
    ComPtr<IXmlDocument> doc;
    inst.As(&doc);
    ComPtr<IXmlDocumentIO> io;
    inst.As(&io);
    HRESULT h2 = io ? io->LoadXml(HStringReference(xml).Get()) : E_POINTER;
    printf("LoadXml %s: activate %08lx load %08lx\n", name, h, h2);
    return doc;
}

static void xml_of(const char *name, IUnknown *node) {
    ComPtr<IXmlNodeSerializer> s;
    if (FAILED(node->QueryInterface(IID_PPV_ARGS(&s)))) {
        printf("%s: no IXmlNodeSerializer\n", name);
        return;
    }
    HSTRING text = nullptr;
    HRESULT h = s->GetXml(&text);
    printf("%s GetXml %08lx [%ls]\n", name, h, text ? WindowsGetStringRawBuffer(text, nullptr) : L"");
    WindowsDeleteString(text);
}

static int second_round(IToastNotificationManagerStatics *manager, IToastNotificationFactory *toasts) {
    PWSTR id = (PWSTR)1;
    HRESULT h = GetCurrentProcessExplicitAppUserModelID(&id);
    printf("GetCurrentProcessExplicitAppUserModelID before %08lx %s\n", h, id == nullptr ? "null" : id == (PWSTR)1 ? "untouched" : "set");
    h = SetCurrentProcessExplicitAppUserModelID(L"OTW.Probe584b");
    printf("SetCurrentProcessExplicitAppUserModelID %08lx\n", h);
    h = GetCurrentProcessExplicitAppUserModelID(&id);
    printf("GetCurrentProcessExplicitAppUserModelID after %08lx [%ls]\n", h, SUCCEEDED(h) && id ? id : L"");
    ComPtr<IToastNotifier> notifier;
    h = manager->CreateToastNotifier(&notifier);
    printf("CreateToastNotifier() with an explicit id %08lx\n", h);
    h = manager->CreateToastNotifierWithId(HStringReference(L"OTW.Probe584b").Get(), &notifier);
    printf("CreateToastNotifierWithId(the explicit id) %08lx\n", h);
    if (!notifier) return 1;
    NotificationSetting setting = (NotificationSetting)-1;
    h = notifier->get_Setting(&setting);
    printf("Setting %08lx value %d\n", h, (int)setting);
    ComPtr<IXmlDocument> doc = load(L"<toast><visual><binding template=\"ToastGeneric\"><text>A</text></binding></visual></toast>", "simple");
    // Two toasts of one tag: the second replaces the first.
    ComPtr<IToastNotification> a, b;
    toasts->CreateToastNotification(doc.Get(), &a);
    toasts->CreateToastNotification(doc.Get(), &b);
    ComPtr<IToastNotification2> a2, b2;
    a.As(&a2);
    b.As(&b2);
    a2->put_Tag(HStringReference(L"r").Get());
    b2->put_Tag(HStringReference(L"r").Get());
    hook("A", a.Get());
    hook("B", b.Get());
    printf("Show A %08lx\n", notifier->Show(a.Get()));
    wait("after Show A");
    printf("Show B (same tag) %08lx\n", notifier->Show(b.Get()));
    wait("after Show B");
    printf("Hide A (replaced) %08lx\n", notifier->Hide(a.Get()));
    wait("after Hide A");
    ComPtr<IToastNotificationManagerStatics2> manager2;
    manager->QueryInterface(IID_PPV_ARGS(&manager2));
    ComPtr<IToastNotificationHistory> history;
    manager2->get_History(&history);
    printf("history Remove(r) %08lx\n", history->Remove(HStringReference(L"r").Get()));
    printf("history RemoveGroupedTagWithId(r, \"\", id) %08lx\n", history->RemoveGroupedTagWithId(HStringReference(L"r").Get(), HStringReference(L"").Get(), HStringReference(L"OTW.Probe584b").Get()));
    wait("after history Remove(r)");
    printf("Hide B (removed) %08lx\n", notifier->Hide(b.Get()));
    wait("after Hide B");
    // A toast expired before it is shown.
    ComPtr<IToastNotification> c;
    toasts->CreateToastNotification(doc.Get(), &c);
    hook("C", c.Get());
    ComPtr<IPropertyValueStatics> values;
    RoGetActivationFactory(HStringReference(RuntimeClass_Windows_Foundation_PropertyValue).Get(), IID_PPV_ARGS(&values));
    DateTime past = {130000000000000000LL};  // 2012
    ComPtr<IInspectable> boxed;
    values->CreateDateTime(past, &boxed);
    ComPtr<IReference<DateTime>> when;
    boxed.As(&when);
    printf("put_ExpirationTime past %08lx\n", c->put_ExpirationTime(when.Get()));
    printf("Show expired %08lx\n", notifier->Show(c.Get()));
    wait("after Show expired");
    // A toast shown, then the history cleared.
    ComPtr<IToastNotification> d;
    toasts->CreateToastNotification(doc.Get(), &d);
    hook("D", d.Get());
    printf("Show D %08lx\n", notifier->Show(d.Get()));
    wait("after Show D");
    printf("history Clear() %08lx\n", history->Clear());
    printf("history ClearWithId %08lx\n", history->ClearWithId(HStringReference(L"OTW.Probe584b").Get()));
    wait("after history Clear");
    printf("Hide D (cleared) %08lx\n", notifier->Hide(d.Get()));
    wait("after Hide D");
    printf("done\n");
    return 0;
}

int main(int argc, char **argv) {
    main_thread = GetCurrentThreadId();
    event_seen = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    setvbuf(stdout, nullptr, _IONBF, 0);
    HRESULT h = RoInitialize(RO_INIT_MULTITHREADED);
    printf("RoInitialize %08lx\n", h);
    iids();

    ComPtr<IToastNotificationManagerStatics> manager;
    h = RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotificationManager).Get(), IID_PPV_ARGS(&manager));
    printf("factory ToastNotificationManager %08lx\n", h);
    if (manager) answers("ToastNotificationManager", manager.Get());
    ComPtr<IActivationFactory> plain;
    h = RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotificationManager).Get(), IID_PPV_ARGS(&plain));
    printf("factory ToastNotificationManager as IActivationFactory %08lx\n", h);
    if (plain) {
        ComPtr<IInspectable> none;
        printf("ToastNotificationManager ActivateInstance %08lx\n", plain->ActivateInstance(&none));
    }
    ComPtr<IToastNotificationFactory> toasts;
    h = RoGetActivationFactory(HStringReference(RuntimeClass_Windows_UI_Notifications_ToastNotification).Get(), IID_PPV_ARGS(&toasts));
    printf("factory ToastNotification %08lx\n", h);
    if (toasts) answers("ToastNotification factory", toasts.Get());
    ComPtr<IActivationFactory> docs;
    h = RoGetActivationFactory(HStringReference(RuntimeClass_Windows_Data_Xml_Dom_XmlDocument).Get(), IID_PPV_ARGS(&docs));
    printf("factory XmlDocument %08lx\n", h);
    if (docs) answers("XmlDocument factory", docs.Get());
    if (!manager || !toasts) return 1;
    if (argc > 1) return second_round(manager.Get(), toasts.Get());

    // The templates.
    for (int t = 0; t <= 7; t++) {
        ComPtr<IXmlDocument> doc;
        h = manager->GetTemplateContent((ToastTemplateType)t, &doc);
        char name[32];
        sprintf_s(name, "template %d", t);
        printf("%s %08lx\n", name, h);
        if (doc) xml_of(name, doc.Get());
    }

    // XML.
    const wchar_t *good = L"<toast launch=\"app-args\" duration=\"long\" scenario=\"reminder\"><visual><binding template=\"ToastGeneric\"><text>Title</text><text>Line one</text><text>Line two</text></binding></visual><actions><action content=\"Yes\" arguments=\"yes\"/><action content=\"No\" arguments=\"no\" activationType=\"background\"/></actions><audio silent=\"true\"/></toast>";
    ComPtr<IXmlDocument> doc = load(good, "good");
    if (doc) {
        answers("XmlDocument", doc.Get());
        xml_of("good", doc.Get());
    }
    load(L"<toast><visual>", "unclosed");
    load(L"", "empty");
    load(L"plain text", "text");
    ComPtr<IXmlDocument> other = load(L"<note><text>x</text></note>", "not a toast");

    // Notifiers.
    ComPtr<IToastNotifier> nobody;
    h = manager->CreateToastNotifier(&nobody);
    printf("CreateToastNotifier() %08lx notifier %s\n", h, nobody ? "set" : "null");
    ComPtr<IToastNotifier> notifier;
    h = manager->CreateToastNotifierWithId(HStringReference(L"OTW.Probe584").Get(), &notifier);
    printf("CreateToastNotifierWithId(OTW.Probe584) %08lx\n", h);
    ComPtr<IToastNotifier> empty_id;
    h = manager->CreateToastNotifierWithId(HStringReference(L"").Get(), &empty_id);
    printf("CreateToastNotifierWithId(\"\") %08lx\n", h);
    ComPtr<IToastNotifier> null_id;
    h = manager->CreateToastNotifierWithId(nullptr, &null_id);
    printf("CreateToastNotifierWithId(null) %08lx\n", h);
    if (!notifier) return 1;
    answers("ToastNotifier", notifier.Get());
    NotificationSetting setting = (NotificationSetting)-1;
    h = notifier->get_Setting(&setting);
    printf("Setting %08lx value %d\n", h, (int)setting);

    // A toast.
    ComPtr<IToastNotification> toast;
    h = toasts->CreateToastNotification(doc.Get(), &toast);
    printf("CreateToastNotification good %08lx\n", h);
    ComPtr<IToastNotification> null_toast;
    h = toasts->CreateToastNotification(nullptr, &null_toast);
    printf("CreateToastNotification null %08lx\n", h);
    ComPtr<IToastNotification> bad_toast;
    h = toasts->CreateToastNotification(other.Get(), &bad_toast);
    printf("CreateToastNotification not a toast %08lx\n", h);
    if (!toast) return 1;
    answers("ToastNotification", toast.Get());
    ComPtr<IXmlDocument> content;
    h = toast->get_Content(&content);
    printf("get_Content %08lx same document %d\n", h, content.Get() == doc.Get());
    IReference<DateTime> *expires = (IReference<DateTime> *)1;
    h = toast->get_ExpirationTime(&expires);
    printf("get_ExpirationTime %08lx %s\n", h, expires ? "set" : "null");
    ComPtr<IToastNotification2> toast2;
    toast.As(&toast2);
    if (toast2) {
        HString tag, group;
        h = toast2->get_Tag(tag.GetAddressOf());
        printf("get_Tag %08lx [%ls]\n", h, tag.GetRawBuffer(nullptr));
        h = toast2->get_Group(group.GetAddressOf());
        printf("get_Group %08lx [%ls]\n", h, group.GetRawBuffer(nullptr));
        boolean suppress = 7;
        h = toast2->get_SuppressPopup(&suppress);
        printf("get_SuppressPopup %08lx %d\n", h, suppress);
        h = toast2->put_Tag(HStringReference(L"t1").Get());
        printf("put_Tag %08lx\n", h);
        h = toast2->put_Tag(HStringReference(L"0123456789012345678901234567890123456789012345678901234567890123456789").Get());
        printf("put_Tag 70 chars %08lx\n", h);
        h = toast2->put_Tag(HStringReference(L"t1").Get());
        h = toast2->put_Group(HStringReference(L"g1").Get());
        printf("put_Group %08lx\n", h);
    }

    hook("toast", toast.Get());
    h = notifier->Show(toast.Get());
    printf("Show %08lx\n", h);
    wait("after Show");
    h = notifier->Hide(toast.Get());
    printf("Hide %08lx\n", h);
    wait("after Hide");
    h = notifier->Hide(toast.Get());
    printf("Hide again %08lx\n", h);
    wait("after Hide again");
    h = notifier->Show(toast.Get());
    printf("Show again %08lx\n", h);
    wait("after Show again");
    h = notifier->Hide(toast.Get());
    printf("Hide (2) %08lx\n", h);
    wait("after Hide (2)");

    // A toast never shown, hidden.
    ComPtr<IToastNotification> fresh;
    toasts->CreateToastNotification(doc.Get(), &fresh);
    hook("fresh", fresh.Get());
    h = notifier->Hide(fresh.Get());
    printf("Hide never shown %08lx\n", h);
    wait("after Hide never shown");

    // The <note> document's toast, if it was made, shown.
    if (bad_toast) {
        hook("bad", bad_toast.Get());
        h = notifier->Show(bad_toast.Get());
        printf("Show not a toast %08lx\n", h);
        wait("after Show not a toast");
    }

    // The no-id notifier.
    if (nobody) {
        ComPtr<IToastNotification> t;
        toasts->CreateToastNotification(doc.Get(), &t);
        hook("noid", t.Get());
        h = nobody->Show(t.Get());
        printf("Show by CreateToastNotifier() %08lx\n", h);
        wait("after Show by CreateToastNotifier()");
    }

    // The history.
    ComPtr<IToastNotificationManagerStatics2> manager2;
    manager.As(&manager2);
    if (manager2) {
        ComPtr<IToastNotificationHistory> history;
        h = manager2->get_History(&history);
        printf("get_History %08lx\n", h);
        if (history) {
            answers("ToastNotificationHistory", history.Get());
            printf("history Remove(t1) %08lx\n", history->Remove(HStringReference(L"t1").Get()));
            printf("history RemoveGroupedTagWithId %08lx\n", history->RemoveGroupedTagWithId(HStringReference(L"t1").Get(), HStringReference(L"g1").Get(), HStringReference(L"OTW.Probe584").Get()));
            printf("history ClearWithId %08lx\n", history->ClearWithId(HStringReference(L"OTW.Probe584").Get()));
            printf("history Clear() %08lx\n", history->Clear());
        }
    }
    printf("done\n");
    return 0;
}
