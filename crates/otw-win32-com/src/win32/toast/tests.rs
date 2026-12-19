#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::Sparse;

/// A process whose calls into its code are noted (AddRef, Release,
/// get_Value: each answers S_OK; a get_Value writes `value`).
struct Program {
    memory: Sparse,
    calls: Vec<(u64, Vec<u64>)>,
    value: u64,
}

impl GuestMemory for Program {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.memory.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.memory.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.memory.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.memory.ptr_size()
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        self.calls.push((func, args.to_vec()));
        if func == GET_VALUE {
            let _ = self.memory.write_u64(args[1] as u32, self.value);
        }
        Some(0)
    }
}

/// A program's object at `at` whose vtable's methods are at these
/// addresses (QueryInterface, AddRef, Release, then its own).
const ADD_REF: u64 = 0x6000_0010;
const RELEASE: u64 = 0x6000_0020;
const INVOKE: u64 = 0x6000_0030;
const GET_VALUE: u64 = 0x6000_0040;

fn guest_object(m: &mut Program, at: u32) -> u64 {
    let size = m.ptr_size();
    let vtable = at + 0x100;
    let _ = m.write_ptr(at, u64::from(vtable));
    for (i, f) in [0x6000_0000, ADD_REF, RELEASE, INVOKE, 0, 0, GET_VALUE].into_iter().enumerate() {
        let _ = m.write_ptr(vtable + size * i as u32, f);
    }
    u64::from(at)
}

fn process(ptr_size: u32) -> (ApiContext, Program) {
    let mut ctx = ApiContext::default();
    ctx.shared.borrow_mut().x64 = ptr_size == 8;
    ctx.shared.borrow_mut().needs_nt = true;
    let procs: HashMap<String, u32> = entry_names().into_iter().enumerate().map(|(i, name)| (name, 0x7100_0000 + 4 * i as u32)).collect();
    ctx.builtin = std::rc::Rc::new(procs);
    (ctx, Program { memory: Sparse::new(ptr_size), calls: Vec::new(), value: 0 })
}

/// An HSTRING of `text` made at `at` (WindowsCreateString's).
fn hstring(ctx: &ApiContext, m: &mut Program, text: &str) -> u64 {
    u64::from(new_hstring(ctx, m, text))
}

fn text_of(m: &mut Program, string: u64) -> String {
    hstring_text(m, string as u32)
}

/// Method `name` of interface pointer `this`.
fn method(ctx: &ApiContext, m: &mut Program, this: u32, name: &str, args: &[u64]) -> u64 {
    let face = ctx.shared.borrow().ext.get::<State>().objects[&this].1;
    let all: Vec<u64> = core::iter::once(u64::from(this)).chain(args.iter().copied()).collect();
    call(ctx, m, &format!("{}{name}", prefix(face)), &all).unwrap().wide.unwrap()
}

fn iid_at(m: &mut Program, at: u32, iid: &str) -> u64 {
    let _ = m.write_bytes(at, &guid_bytes(iid));
    u64::from(at)
}

fn ptr(m: &mut Program, at: u32) -> u32 {
    m.read_ptr(at).unwrap() as u32
}

/// RoGetActivationFactory(class, iid).
fn factory(ctx: &ApiContext, m: &mut Program, class: &str, iid: &str) -> u32 {
    let wanted = iid_at(m, 0x9000, iid) as u32;
    assert_eq!(activation_factory(ctx, m, class, wanted, 0x9100), S_OK, "{class}");
    ptr(m, 0x9100)
}

fn qi(ctx: &ApiContext, m: &mut Program, this: u32, iid: &str) -> Option<u32> {
    let wanted = iid_at(m, 0x9200, iid);
    (method(ctx, m, this, "QueryInterface", &[wanted, 0x9300]) == S_OK).then(|| ptr(m, 0x9300))
}

const GOOD: &str = "<toast launch=\"app-args\" duration=\"long\" scenario=\"reminder\"><visual><binding template=\"ToastGeneric\"><text>Title</text><text>Line one</text><text>Line two</text></binding></visual><actions><action content=\"Yes\" arguments=\"yes\"/><action content=\"No\" arguments=\"no\" activationType=\"background\"/></actions><audio silent=\"true\"/></toast>";

/// An XmlDocument loaded with `xml` (its IXmlDocument).
fn document(ctx: &ApiContext, m: &mut Program, xml: &str) -> u32 {
    let docs = factory(ctx, m, XML_DOCUMENT, "00000035-0000-0000-c000-000000000046");
    assert_eq!(method(ctx, m, docs, "ActivateInstance", &[0x9400]), S_OK);
    let doc = ptr(m, 0x9400);
    let io = qi(ctx, m, doc, iid(Face::DocumentIO)).unwrap();
    let text = hstring(ctx, m, xml);
    assert_eq!(method(ctx, m, io, "LoadXml", &[text]), S_OK);
    qi(ctx, m, doc, iid(Face::Document)).unwrap()
}

/// A notifier for `id` and a toast of `xml`.
fn notifier_and_toast(ctx: &ApiContext, m: &mut Program, id: &str, xml: &str) -> (u32, u32) {
    let manager = factory(ctx, m, MANAGER, iid(Face::Statics));
    let id = hstring(ctx, m, id);
    assert_eq!(method(ctx, m, manager, "CreateToastNotifierWithId", &[id, 0x9500]), S_OK);
    let notifier = ptr(m, 0x9500);
    let doc = document(ctx, m, xml);
    let toasts = factory(ctx, m, NOTIFICATION, iid(Face::NotificationFactory));
    assert_eq!(method(ctx, m, toasts, "CreateToastNotification", &[u64::from(doc), 0x9600]), S_OK);
    (notifier, ptr(m, 0x9600))
}

#[test]
fn the_interfaces_are_windows_ids_and_methods_in_its_order() {
    // The IIDs and the vtables' order as the SDK has them (measured,
    // toast584.cpp and vtbl584.py).
    assert_eq!(iid(Face::Notification), "997e2675-059e-4e60-8b06-1760917c8b80");
    assert_eq!(iid(Face::FailedArgs), "35176862-cfd4-44f8-ad64-f500fd896c3b");
    let order = |face: Face| methods(face).iter().map(|m| m.0).collect::<Vec<_>>().join(" ");
    assert_eq!(order(Face::Statics), "CreateToastNotifier CreateToastNotifierWithId GetTemplateContent");
    assert_eq!(order(Face::Notifier), "Show Hide get_Setting AddToSchedule RemoveFromSchedule GetScheduledToastNotifications");
    assert_eq!(order(Face::Notification), "get_Content put_ExpirationTime get_ExpirationTime add_Dismissed remove_Dismissed add_Activated remove_Activated add_Failed remove_Failed");
    assert_eq!(order(Face::Notification2), "put_Tag get_Tag put_Group get_Group put_SuppressPopup get_SuppressPopup");
    assert_eq!(order(Face::History), "RemoveGroup RemoveGroupWithId RemoveGroupedTagWithId RemoveGroupedTag Remove Clear ClearWithId");
    assert_eq!(order(Face::DocumentIO), "LoadXml LoadXmlWithSettings SaveToFileAsync");
    assert_eq!(order(Face::Serializer), "GetXml get_InnerText put_InnerText");
    assert_eq!(methods(Face::Document).len(), 17);
    assert_eq!(methods(Face::Document)[10].0, "GetElementsByTagName");
    // A 32-bit caller's stack slots: an event token is two.
    assert_eq!(arg_count32("WT_Notification_add_Activated"), Some(3));
    assert_eq!(arg_count32("WT_Notification_remove_Activated"), Some(3));
    assert_eq!(arg_count32("WT_History_Clear"), Some(1));
    assert_eq!(arg_count32("WT_History_RemoveGroupedTagWithId"), Some(4));
    assert_eq!(arg_count32("WT_Document_CreateProcessingInstruction"), Some(4));
    assert_eq!(arg_count32("WT_Notifier_QueryInterface"), Some(3));
    assert_eq!(arg_count32("WR_Settings_AddRef"), None, "UISettings' are winrt's");
}

#[test]
fn the_templates_are_as_windows_writes_them() {
    assert_eq!(template(5).unwrap(), "<toast><visual><binding template=\"ToastText02\"><text id=\"1\"></text><text id=\"2\"></text></binding></visual></toast>");
    assert_eq!(
        template(3).unwrap(),
        "<toast><visual><binding template=\"ToastImageAndText04\"><image id=\"1\" src=\"\"/><text id=\"1\"></text><text id=\"2\"></text><text id=\"3\"></text></binding></visual></toast>"
    );
    assert_eq!(template(8), None);
}

#[test]
fn loadxml_answers_msxmls_errors() {
    assert!(load_xml(GOOD).is_ok());
    assert!(load_xml("<note><text>x</text></note>").is_ok(), "any element");
    assert_eq!(load_xml("<toast><visual>").err(), Some(XML_BAD));
    assert_eq!(load_xml("").err(), Some(XML_MISSING_ROOT));
    assert_eq!(load_xml("plain text").err(), Some(XML_TEXT_AT_ROOT));
}

#[test]
fn a_toasts_xml_becomes_what_the_notice_shows() {
    let doc = load_xml(GOOD).unwrap();
    let toast = toast_of(&doc, 7, "App.Id").unwrap();
    assert_eq!((toast.key, toast.app_id.as_str(), toast.title.as_str()), (7, "App.Id", "Title"));
    assert_eq!(toast.lines, ["Line one", "Line two"]);
    assert_eq!(toast.launch, "app-args");
    assert!(toast.long && toast.silent && toast.urgent && toast.sticky);
    let labels: Vec<(&str, &str, Activation)> = toast.actions.iter().map(|a| (a.label.as_str(), a.arguments.as_str(), a.activation)).collect();
    assert_eq!(labels, [("Yes", "yes", Activation::Foreground), ("No", "no", Activation::Background)]);
    // A legacy one-text template's text is the body; an image its logo.
    let legacy = load_xml("<toast><visual><binding template=\"ToastImageAndText01\"><image id=\"1\" src=\"file:///C:/a.png\"/><text id=\"1\">Body</text></binding></visual></toast>").unwrap();
    let toast = toast_of(&legacy, 1, "A").unwrap();
    assert_eq!((toast.title.as_str(), toast.lines.as_slice(), toast.logo.as_str()), ("", &["Body".to_string()][..], "file:///C:/a.png"));
    // Images by placement; attribution; a fourth text left out; five
    // buttons at most, a context menu's item none; a link; the system's.
    let rich = "<toast scenario=\"alarm\"><visual><binding template=\"ToastGeneric\"><text>T</text><text>1</text><text>2</text><text>3</text><text placement=\"attribution\">Via SMS</text><image placement=\"appLogoOverride\" src=\"logo.png\"/><image placement=\"hero\" src=\"hero.png\"/><image src=\"inline.png\"/></binding></visual><actions><action content=\"Menu\" arguments=\"m\" placement=\"contextMenu\"/><action content=\"Web\" arguments=\"https://example.com/\" activationType=\"protocol\"/><action content=\"Close\" arguments=\"dismiss\" activationType=\"system\"/><action content=\"c\" arguments=\"c\"/><action content=\"d\" arguments=\"d\"/><action content=\"e\" arguments=\"e\"/><action content=\"f\" arguments=\"f\"/></actions></toast>";
    let toast = toast_of(&load_xml(rich).unwrap(), 1, "A").unwrap();
    assert_eq!(toast.lines, ["1", "2"]);
    assert_eq!(toast.attribution, "Via SMS");
    assert_eq!((toast.logo.as_str(), toast.hero.as_str(), toast.inline.as_str()), ("logo.png", "hero.png", "inline.png"));
    assert_eq!(toast.actions.len(), toasts::ACTIONS);
    assert_eq!(toast.actions[0].activation, Activation::Protocol);
    assert_eq!(toast.actions[1].activation, Activation::System);
    assert_eq!(toast.actions[4].label, "e");
    assert!(toast.urgent && toast.sticky && !toast.long && !toast.silent);
    // Not a toast: nothing.
    assert_eq!(toast_of(&load_xml("<note><text>x</text></note>").unwrap(), 1, "A"), None);
}

#[test]
fn the_factories_answer_as_windows_s_do() {
    let (ctx, mut m) = process(8);
    // The manager: its statics, IActivationFactory (whose ActivateInstance
    // is E_NOTIMPL) and Statics2; no class name.
    let manager = factory(&ctx, &mut m, MANAGER, IINSPECTABLE);
    for (iid_text, answers) in [(iid(Face::Statics), true), (iid(Face::Statics2), true), ("00000035-0000-0000-c000-000000000046", true), (IAGILEOBJECT, false), (iid(Face::Notifier), false)] {
        assert_eq!(qi(&ctx, &mut m, manager, iid_text).is_some(), answers, "{iid_text}");
    }
    assert_eq!(method(&ctx, &mut m, manager, "GetRuntimeClassName", &[0x8000]), E_ILLEGAL_METHOD_CALL);
    let activation = qi(&ctx, &mut m, manager, "00000035-0000-0000-c000-000000000046").unwrap();
    assert_eq!(method(&ctx, &mut m, activation, "ActivateInstance", &[0x8000]), E_NOTIMPL);
    // One factory object per class.
    assert_eq!(factory(&ctx, &mut m, MANAGER, iid(Face::Statics)), qi(&ctx, &mut m, manager, iid(Face::Statics)).unwrap());
    // Another class: not registered.
    let wanted = iid_at(&mut m, 0x9000, IINSPECTABLE) as u32;
    assert_eq!(activation_factory(&ctx, &mut m, "Windows.UI.Notifications.BadgeUpdateManager", wanted, 0x9100), REGDB_E_CLASSNOTREG);
    // A document: its class name, and its interfaces.
    let doc = document(&ctx, &mut m, GOOD);
    assert_eq!(method(&ctx, &mut m, doc, "GetRuntimeClassName", &[0x8000]), S_OK);
    let name = m.read_ptr(0x8000).unwrap();
    assert_eq!(text_of(&mut m, name), XML_DOCUMENT);
    assert!(qi(&ctx, &mut m, doc, IAGILEOBJECT).is_some());
    // GetXml gives the document back.
    let serializer = qi(&ctx, &mut m, doc, iid(Face::Serializer)).unwrap();
    assert_eq!(method(&ctx, &mut m, serializer, "GetXml", &[0x8000]), S_OK);
    let xml = m.read_ptr(0x8000).unwrap();
    assert_eq!(text_of(&mut m, xml), GOOD);
    // The DOM's methods: not here, their result null.
    let _ = m.write_ptr(0x8100, 0x55);
    let element = hstring(&ctx, &mut m, "text");
    assert_eq!(method(&ctx, &mut m, doc, "GetElementsByTagName", &[element, 0x8100]), E_NOTIMPL);
    assert_eq!(m.read_ptr(0x8100), Some(0));
    // A template: given back as Windows writes it.
    let manager = factory(&ctx, &mut m, MANAGER, iid(Face::Statics));
    assert_eq!(method(&ctx, &mut m, manager, "GetTemplateContent", &[4, 0x8200]), S_OK);
    let template_doc = ptr(&mut m, 0x8200);
    let serializer = qi(&ctx, &mut m, template_doc, iid(Face::Serializer)).unwrap();
    method(&ctx, &mut m, serializer, "GetXml", &[0x8000]);
    let xml = m.read_ptr(0x8000).unwrap();
    assert_eq!(text_of(&mut m, xml), template(4).unwrap());
}

#[test]
fn notifiers_need_an_id_and_their_setting_is_not_found() {
    let (ctx, mut m) = process(8);
    let manager = factory(&ctx, &mut m, MANAGER, iid(Face::Statics));
    // An unpackaged program: not found, its AppUserModelID set or not.
    ctx.shared.borrow_mut().app_user_model_id = Some("App.Id".into());
    let _ = m.write_ptr(0x8000, 0x55);
    assert_eq!(method(&ctx, &mut m, manager, "CreateToastNotifier", &[0x8000]), NOT_FOUND);
    assert_eq!(m.read_ptr(0x8000), Some(0));
    assert_eq!(method(&ctx, &mut m, manager, "CreateToastNotifierWithId", &[0, 0x8000]), E_INVALIDARG);
    let id = hstring(&ctx, &mut m, "App.Id");
    assert_eq!(method(&ctx, &mut m, manager, "CreateToastNotifierWithId", &[id, 0x8000]), S_OK);
    let notifier = ptr(&mut m, 0x8000);
    method(&ctx, &mut m, notifier, "GetRuntimeClassName", &[0x8100]);
    let name = m.read_ptr(0x8100).unwrap();
    assert_eq!(text_of(&mut m, name), "Windows.UI.Notifications.ToastNotifier");
    let _ = m.write_u32(0x8200, 7);
    assert_eq!(method(&ctx, &mut m, notifier, "get_Setting", &[0x8200]), NOT_FOUND);
    assert_eq!(m.read_u32(0x8200), Some(0));
}

#[test]
fn show_and_hide_go_to_the_desktop_and_hide_is_heard_as_application_hidden() {
    let (ctx, mut m) = process(8);
    let (notifier, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", GOOD);
    let toast2 = qi(&ctx, &mut m, toast, iid(Face::Notification2)).unwrap();
    let tag = hstring(&ctx, &mut m, "t1");
    assert_eq!(method(&ctx, &mut m, toast2, "put_Tag", &[tag]), S_OK);
    let long = hstring(&ctx, &mut m, &"x".repeat(70));
    assert_eq!(method(&ctx, &mut m, toast2, "put_Tag", &[long]), TAG_TOO_LONG);
    let sixty_four = hstring(&ctx, &mut m, &"g".repeat(64));
    assert_eq!(method(&ctx, &mut m, toast2, "put_Group", &[sixty_four]), S_OK);
    method(&ctx, &mut m, toast2, "get_Tag", &[0x8000]);
    let got = m.read_ptr(0x8000).unwrap();
    assert_eq!(text_of(&mut m, got), "t1");
    // Defaults as measured: no expiry, no suppression.
    let _ = m.write_ptr(0x8100, 0x55);
    assert_eq!(method(&ctx, &mut m, toast, "get_ExpirationTime", &[0x8100]), S_OK);
    assert_eq!(m.read_ptr(0x8100), Some(0));
    let _ = m.write_bytes(0x8200, &[7]);
    method(&ctx, &mut m, toast2, "get_SuppressPopup", &[0x8200]);
    assert_eq!(m.read_bytes(0x8200, 1), Some(vec![0]));
    // Its content is the document it was made of.
    method(&ctx, &mut m, toast, "get_Content", &[0x8300]);
    assert_eq!(ctx.shared.borrow().ext.get::<State>().classes.get(&ptr(&mut m, 0x8300)), Some(&Class::Document));
    // Hide before Show: never posted.
    assert_eq!(method(&ctx, &mut m, notifier, "Hide", &[u64::from(toast)]), NOT_POSTED);
    // Show: the desktop's request; nothing heard.
    assert_eq!(method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]), S_OK);
    let requests = ctx.shared.borrow_mut().gui.take_toast_requests();
    let [Request::Show(shown)] = requests.as_slice() else { panic!("{requests:?}") };
    assert_eq!((shown.key, shown.app_id.as_str(), shown.tag.as_str(), shown.title.as_str()), (toast, "App.Id", "t1", "Title"));
    assert_eq!(shown.group, "g".repeat(64));
    assert!(!ctx.shared.borrow().gui.has_toast_events());
    // Again: already posted.
    assert_eq!(method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]), ALREADY_POSTED);
    // Hide: taken back, and Dismissed (ApplicationHidden) heard.
    assert_eq!(method(&ctx, &mut m, notifier, "Hide", &[u64::from(toast)]), S_OK);
    assert_eq!(ctx.shared.borrow_mut().gui.take_toast_requests(), [Request::Hide(toast)]);
    assert_eq!(ctx.shared.borrow_mut().gui.take_toast_events(), [Event::Dismissed(toast, toasts::APPLICATION_HIDDEN)]);
    assert_eq!(method(&ctx, &mut m, notifier, "Hide", &[u64::from(toast)]), ALREADY_HIDDEN);
    assert_eq!(method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]), ALREADY_POSTED);
}

#[test]
fn a_document_that_is_not_a_toast_or_an_expired_toast_shows_nothing() {
    let (ctx, mut m) = process(8);
    let (notifier, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", "<note><text>x</text></note>");
    assert_eq!(method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]), S_OK);
    assert!(ctx.shared.borrow_mut().gui.take_toast_requests().is_empty());
    // Expired (2012): Show succeeds, nothing shows; its IReference held.
    let (notifier, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", GOOD);
    let expires = guest_object(&mut m, 0x7000);
    assert_eq!(method(&ctx, &mut m, toast, "put_ExpirationTime", &[expires]), S_OK);
    assert!(m.calls.contains(&(ADD_REF, vec![expires])));
    m.value = 130_000_000_000_000_000;
    assert_eq!(method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]), S_OK);
    assert!(ctx.shared.borrow_mut().gui.take_toast_requests().is_empty());
    // In the future: shown.
    let (notifier, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", GOOD);
    method(&ctx, &mut m, toast, "put_ExpirationTime", &[expires]);
    m.value = 200_000_000_000_000_000;
    assert_eq!(method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]), S_OK);
    assert_eq!(ctx.shared.borrow_mut().gui.take_toast_requests().len(), 1);
    assert!(is_past(UNIX_EPOCH - 1, 0) && !is_past(UNIX_EPOCH + 10, 1));
}

#[test]
fn the_history_needs_an_id() {
    let (ctx, mut m) = process(8);
    let manager = factory(&ctx, &mut m, MANAGER, iid(Face::Statics));
    let statics2 = qi(&ctx, &mut m, manager, iid(Face::Statics2)).unwrap();
    method(&ctx, &mut m, statics2, "get_History", &[0x8000]);
    let history = ptr(&mut m, 0x8000);
    let tag = hstring(&ctx, &mut m, "t1");
    let group = hstring(&ctx, &mut m, "g1");
    let id = hstring(&ctx, &mut m, "App.Id");
    assert_eq!(method(&ctx, &mut m, history, "Remove", &[tag]), NOT_FOUND);
    assert_eq!(method(&ctx, &mut m, history, "Clear", &[]), NOT_FOUND);
    assert_eq!(method(&ctx, &mut m, history, "RemoveGroupedTagWithId", &[tag, 0, id]), E_INVALIDARG, "an empty group");
    assert_eq!(method(&ctx, &mut m, history, "RemoveGroupedTagWithId", &[tag, group, id]), S_OK);
    assert_eq!(method(&ctx, &mut m, history, "ClearWithId", &[id]), S_OK);
    assert_eq!(
        ctx.shared.borrow_mut().gui.take_toast_requests(),
        [
            Request::Remove { app_id: "App.Id".into(), tag: Some("t1".into()), group: Some("g1".into()) },
            Request::Remove { app_id: "App.Id".into(), tag: None, group: None }
        ]
    );
    assert_eq!(method(&ctx, &mut m, history, "GetRuntimeClassName", &[0x8100]), E_ILLEGAL_METHOD_CALL);
}

#[test]
fn handlers_are_held_and_called_with_the_toast_and_their_arguments() {
    let (ctx, mut m) = process(8);
    let (notifier, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", GOOD);
    let activated = guest_object(&mut m, 0x7000);
    let dismissed = guest_object(&mut m, 0x7400);
    assert_eq!(method(&ctx, &mut m, toast, "add_Activated", &[activated, 0x8000]), S_OK);
    assert_eq!(method(&ctx, &mut m, toast, "add_Dismissed", &[dismissed, 0x8008]), S_OK);
    assert_eq!(method(&ctx, &mut m, toast, "add_Failed", &[0, 0x8010]), E_INVALIDARG);
    assert!(m.calls.contains(&(ADD_REF, vec![activated])) && m.calls.contains(&(ADD_REF, vec![dismissed])));
    let token = m.read_u64(0x8000).unwrap();
    assert_ne!(token, m.read_u64(0x8008).unwrap());
    method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]);
    // Clicked: the Activated handler, (handler, the toast, its arguments).
    let calls = calls_for(&ctx, &mut m, &Event::Activated(toast, "yes".into()));
    let [[handler, sender, args]] = calls.as_slice() else { panic!("{calls:?}") };
    assert_eq!((*handler, *sender), (activated, u64::from(toast)));
    method(&ctx, &mut m, *args as u32, "get_Arguments", &[0x8100]);
    let text = m.read_ptr(0x8100).unwrap();
    assert_eq!(text_of(&mut m, text), "yes");
    assert!(qi(&ctx, &mut m, *args as u32, iid(Face::ActivatedArgs)).is_some());
    // Closed by the user: Dismissed, UserCanceled.
    let calls = calls_for(&ctx, &mut m, &Event::Dismissed(toast, toasts::USER_CANCELED));
    assert_eq!(calls.len(), 1);
    let _ = m.write_u32(0x8200, 9);
    method(&ctx, &mut m, calls[0][2] as u32, "get_Reason", &[0x8200]);
    assert_eq!(m.read_u32(0x8200), Some(toasts::USER_CANCELED));
    // A click after it was used still hides it (as one the history
    // removed: measured).
    assert_eq!(method(&ctx, &mut m, notifier, "Hide", &[u64::from(toast)]), S_OK);
    // Removed: released, not called.
    assert_eq!(method(&ctx, &mut m, toast, "remove_Activated", &[token]), S_OK);
    assert!(m.calls.contains(&(RELEASE, vec![activated])));
    assert!(calls_for(&ctx, &mut m, &Event::Activated(toast, String::new())).is_empty());
    // No toast events waiting: the poll does nothing.
    ctx.shared.borrow_mut().gui.take_toast_events();
    let before = m.calls.len();
    poll(&ctx, &mut m);
    assert_eq!(m.calls.len(), before);
}

#[test]
fn a_32_bit_program_passes_an_event_token_in_two_slots() {
    let (ctx, mut m) = process(4);
    let (_, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", GOOD);
    let handler = guest_object(&mut m, 0x7000);
    let outcome = call(&ctx, &mut m, "WT_Notification_add_Dismissed", &[u64::from(toast), handler, 0x8000]).unwrap();
    assert_eq!((outcome.wide, outcome.arg_count), (Some(S_OK), 3));
    let token = m.read_u64(0x8000).unwrap();
    let outcome = call(&ctx, &mut m, "WT_Notification_remove_Dismissed", &[u64::from(toast), token & 0xFFFF_FFFF, token >> 32]).unwrap();
    assert_eq!((outcome.wide, outcome.arg_count), (Some(S_OK), 3));
    assert!(m.calls.contains(&(RELEASE, vec![handler])));
    // 4-byte interface pointers.
    assert_eq!(m.read_u32(u32::try_from(toast).unwrap() + 4), Some(0));
}
