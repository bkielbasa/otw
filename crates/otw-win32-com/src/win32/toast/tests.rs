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
    /// The program's own boxed value (`PV_OBJECT`): its type and string.
    pv_type: u32,
    pv_string: u64,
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
        match func {
            PV_QI => {
                let wanted = self.memory.read_bytes(args[1] as u32, 16).unwrap_or_default();
                let found = wanted == guid_bytes(iid(Face::Boxed));
                let _ = self.memory.write_ptr(args[2] as u32, if found { PV_OBJECT } else { 0 });
                return Some(if found { 0 } else { E_NOINTERFACE });
            }
            PV_GET_TYPE => {
                let _ = self.memory.write_u32(args[1] as u32, self.pv_type);
            }
            PV_GET_STRING => {
                let _ = self.memory.write_ptr(args[1] as u32, self.pv_string);
            }
            _ => {}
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
/// A program's boxed value (its own IPropertyValue).
const PV_QI: u64 = 0x6000_0050;
const PV_GET_TYPE: u64 = 0x6000_0060;
const PV_GET_STRING: u64 = 0x6000_0070;
const PV_OBJECT: u64 = 0x5000;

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
    let mut m = Program { memory: Sparse::new(ptr_size), calls: Vec::new(), value: 0, pv_type: 0, pv_string: 0 };
    // The program's boxed value: QueryInterface, AddRef, Release, ...,
    // get_Type (6), ..., GetString (19).
    let size = m.ptr_size();
    let vtable = PV_OBJECT as u32 + 0x100;
    let _ = m.write_ptr(PV_OBJECT as u32, u64::from(vtable));
    let _ = m.write_ptr(vtable, PV_QI);
    let _ = m.write_ptr(vtable + 2 * size, RELEASE);
    let _ = m.write_ptr(vtable + 6 * size, PV_GET_TYPE);
    let _ = m.write_ptr(vtable + 19 * size, PV_GET_STRING);
    (ctx, m)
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
    assert!(!toast.logo_circle);
    // #1015: a logo cropped to a circle.
    let circle = "<toast><visual><binding template=\"ToastGeneric\"><text>T</text><image placement=\"appLogoOverride\" hint-crop=\"circle\" src=\"file:///C:/me.png\"/></binding></visual></toast>";
    let toast2 = toast_of(&load_xml(circle).unwrap(), 1, "A").unwrap();
    assert_eq!((toast2.logo.as_str(), toast2.logo_circle), ("file:///C:/me.png", true));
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
    // In the future: shown, and the desktop told when it goes (#1016:
    // out of the list then, measured with exp1016.cpp).
    let (notifier, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", GOOD);
    method(&ctx, &mut m, toast, "put_ExpirationTime", &[expires]);
    m.value = 200_000_000_000_000_000;
    assert_eq!(method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]), S_OK);
    let shown = ctx.shared.borrow_mut().gui.take_toast_requests();
    let [Request::Show(shown)] = shown.as_slice() else { panic!("{shown:?}") };
    assert_eq!(shown.expires_us, unix_us(200_000_000_000_000_000));
    assert_eq!(unix_us(UNIX_EPOCH + 10_000_000), 1_000_000, "a second after 1970");
    // Without one: none.
    let (notifier, toast) = notifier_and_toast(&ctx, &mut m, "App.Id", GOOD);
    method(&ctx, &mut m, notifier, "Show", &[u64::from(toast)]);
    let shown = ctx.shared.borrow_mut().gui.take_toast_requests();
    assert!(matches!(shown.as_slice(), [Request::Show(t)] if t.expires_us == 0));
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

// ── The DOM (#1014), as measured with dom1014.cpp ─────────────────────────

/// Where results go.
const OUT: u32 = 0xA000;

/// Method `name` with `args` and a place for its result: the HRESULT and
/// what was put there.
fn give(ctx: &ApiContext, m: &mut Program, this: u32, name: &str, args: &[u64]) -> (u64, u32) {
    let _ = m.write_ptr(OUT, 0x55);
    let all: Vec<u64> = args.iter().copied().chain([u64::from(OUT)]).collect();
    let hr = method(ctx, m, this, name, &all);
    (hr, ptr(m, OUT))
}

/// Method `name` with a string argument and a place for its result.
fn give_text(ctx: &ApiContext, m: &mut Program, this: u32, name: &str, text: &str) -> (u64, u32) {
    let text = hstring(ctx, m, text);
    give(ctx, m, this, name, &[text])
}

fn read_text(ctx: &ApiContext, m: &mut Program, this: u32, name: &str) -> String {
    let (hr, string) = give(ctx, m, this, name, &[]);
    assert_eq!(hr, S_OK, "{name}");
    text_of(m, u64::from(string))
}

fn read_u32(ctx: &ApiContext, m: &mut Program, this: u32, name: &str) -> u32 {
    let _ = m.write_u32(OUT, 0x55);
    assert_eq!(method(ctx, m, this, name, &[u64::from(OUT)]), S_OK, "{name}");
    m.read_u32(OUT).unwrap()
}

fn read_bool(ctx: &ApiContext, m: &mut Program, this: u32, name: &str) -> bool {
    let _ = m.write_bytes(OUT, &[0x55]);
    assert_eq!(method(ctx, m, this, name, &[u64::from(OUT)]), S_OK, "{name}");
    m.read_bytes(OUT, 1).unwrap()[0] != 0
}

fn xml_text(ctx: &ApiContext, m: &mut Program, node: u32) -> String {
    let serializer = qi(ctx, m, node, iid(Face::Serializer)).unwrap();
    read_text(ctx, m, serializer, "GetXml")
}

fn as_node(ctx: &ApiContext, m: &mut Program, this: u32) -> u32 {
    qi(ctx, m, this, iid(Face::Node)).unwrap()
}

fn template_document(ctx: &ApiContext, m: &mut Program, kind: u64) -> u32 {
    let manager = factory(ctx, m, MANAGER, iid(Face::Statics));
    let (hr, doc) = give(ctx, m, manager, "GetTemplateContent", &[kind]);
    assert_eq!(hr, S_OK);
    doc
}

/// `doc.GetElementsByTagName(tag).Item(i)`.
fn element(ctx: &ApiContext, m: &mut Program, doc: u32, tag: &str, i: u64) -> u32 {
    let (_, list) = give_text(ctx, m, doc, "GetElementsByTagName", tag);
    give(ctx, m, list, "Item", &[i]).1
}

fn class_name(ctx: &ApiContext, m: &mut Program, this: u32) -> String {
    read_text(ctx, m, this, "GetRuntimeClassName")
}

/// Which of the DOM's interfaces an object answers to.
fn answers_to(ctx: &ApiContext, m: &mut Program, this: u32) -> Vec<Face> {
    [Face::Document, Face::DocumentIO, Face::Node, Face::Serializer, Face::Selector, Face::Element, Face::Attribute, Face::Text, Face::CharData, Face::NodeList, Face::NamedMap, Face::View, Face::Iterable, Face::Iterator, Face::Boxed]
        .into_iter()
        .filter(|&f| qi(ctx, m, this, iid(f)).is_some())
        .collect()
}

const FILLED: &str = "<toast><visual><binding template=\"ToastImageAndText04\"><image id=\"1\" src=\"file:///C:/a.png\"/><text id=\"1\">Line 0</text><text id=\"2\">Line 1</text><text id=\"3\">Line 2</text></binding></visual></toast>";

/// The classic C++ sample: texts appended to the template's `<text>`s,
/// the image's `src` through its attribute map.
fn fill_as_the_cpp_sample_does(ptr_size: u32) {
    let (ctx, mut m) = process(ptr_size);
    let m = &mut m;
    let doc = template_document(&ctx, m, 3);
    let (hr, texts) = give_text(&ctx, m, doc, "GetElementsByTagName", "text");
    assert_eq!(hr, S_OK);
    assert_eq!(read_u32(&ctx, m, texts, "get_Length"), 3);
    for i in 0..3 {
        let (hr, text) = give(&ctx, m, texts, "Item", &[i]);
        assert_eq!(hr, S_OK);
        let (hr, words) = give_text(&ctx, m, doc, "CreateTextNode", &format!("Line {i}"));
        assert_eq!(hr, S_OK);
        let words = as_node(&ctx, m, words);
        let (hr, appended) = give(&ctx, m, text, "AppendChild", &[u64::from(words)]);
        assert_eq!((hr, appended), (S_OK, words), "the child is the result");
    }
    let image = element(&ctx, m, doc, "image", 0);
    let (_, attributes) = give(&ctx, m, image, "get_Attributes", &[]);
    let (hr, src) = give_text(&ctx, m, attributes, "GetNamedItem", "src");
    assert_eq!(hr, S_OK);
    let (_, path) = give_text(&ctx, m, doc, "CreateTextNode", "file:///C:/a.png");
    let path = as_node(&ctx, m, path);
    assert_eq!(give(&ctx, m, src, "AppendChild", &[u64::from(path)]).0, S_OK, "text appended to an attribute is its value");
    assert_eq!(xml_text(&ctx, m, doc), FILLED);
    // And the toast shows it.
    let toasts = factory(&ctx, m, NOTIFICATION, iid(Face::NotificationFactory));
    let (_, toast) = give(&ctx, m, toasts, "CreateToastNotification", &[u64::from(doc)]);
    let manager = factory(&ctx, m, MANAGER, iid(Face::Statics));
    let (_, notifier) = give_text(&ctx, m, manager, "CreateToastNotifierWithId", "App.Id");
    assert_eq!(method(&ctx, m, notifier, "Show", &[u64::from(toast)]), S_OK);
    let shown = ctx.shared.borrow_mut().gui.take_toast_requests();
    let [Request::Show(shown)] = shown.as_slice() else { panic!("{shown:?}") };
    assert_eq!((shown.title.as_str(), shown.lines.as_slice(), shown.logo.as_str()), ("Line 0", &["Line 1".to_string(), "Line 2".to_string()][..], "file:///C:/a.png"));
}

#[test]
fn a_template_filled_in_as_the_cpp_sample_does_shows_its_texts_and_image() {
    fill_as_the_cpp_sample_does(8);
    fill_as_the_cpp_sample_does(4);
}

#[test]
fn a_nodes_value_is_a_boxed_string_as_the_cs_sample_sets_it() {
    let (ctx, mut m) = process(8);
    let m = &mut m;
    let doc = template_document(&ctx, m, 1);
    let image = element(&ctx, m, doc, "image", 0);
    let (_, attributes) = give(&ctx, m, image, "get_Attributes", &[]);
    let (_, src) = give_text(&ctx, m, attributes, "GetNamedItem", "src");
    // The program's boxed string (PropertyValue.CreateString's).
    m.pv_type = dom::STRING_TYPE;
    m.pv_string = hstring(&ctx, m, "file:///C:/b.png");
    assert_eq!(method(&ctx, m, src, "put_NodeValue", &[PV_OBJECT]), S_OK);
    let (hr, value) = give(&ctx, m, src, "get_NodeValue", &[]);
    assert_eq!(hr, S_OK);
    assert_eq!(class_name(&ctx, m, value), "Windows.Foundation.IReference`1<String>");
    assert_eq!(answers_to(&ctx, m, value), [Face::Boxed]);
    assert_eq!(read_u32(&ctx, m, value, "get_Type"), 12);
    assert_eq!(read_text(&ctx, m, value, "GetString"), "file:///C:/b.png");
    // Our own boxed value goes back in too.
    assert_eq!(method(&ctx, m, src, "put_NodeValue", &[u64::from(value)]), S_OK);
    // An element's value, or a value not a string: E_INVALIDARG.
    let text = element(&ctx, m, doc, "text", 0);
    assert_eq!(method(&ctx, m, text, "put_NodeValue", &[PV_OBJECT]), E_INVALIDARG);
    assert_eq!(give(&ctx, m, text, "get_NodeValue", &[]), (S_OK, 0), "an element's is null");
    m.pv_type = 4;
    assert_eq!(method(&ctx, m, src, "put_NodeValue", &[PV_OBJECT]), E_INVALIDARG);
    let (_, value) = give(&ctx, m, src, "get_NodeValue", &[]);
    assert_eq!(read_text(&ctx, m, value, "GetString"), "file:///C:/b.png", "unchanged");
    // Null: empty.
    assert_eq!(method(&ctx, m, src, "put_NodeValue", &[0]), S_OK);
    let (_, value) = give(&ctx, m, src, "get_NodeValue", &[]);
    assert_eq!(give(&ctx, m, value, "GetString", &[]), (S_OK, 0), "a null string");
    // InnerText of an element.
    let serializer = qi(&ctx, m, text, iid(Face::Serializer)).unwrap();
    let inner = hstring(&ctx, m, "Inner");
    assert_eq!(method(&ctx, m, serializer, "put_InnerText", &[inner]), S_OK);
    assert_eq!(xml_text(&ctx, m, text), "<text id=\"1\">Inner</text>");
    assert_eq!(xml_text(&ctx, m, doc), "<toast><visual><binding template=\"ToastImageAndText02\"><image id=\"1\" src=\"\"/><text id=\"1\">Inner</text><text id=\"2\"></text></binding></visual></toast>");
}

#[test]
fn node_lists_are_live_and_end_as_windows_s_do() {
    let (ctx, mut m) = process(8);
    let m = &mut m;
    let doc = template_document(&ctx, m, 3);
    let (_, texts) = give_text(&ctx, m, doc, "GetElementsByTagName", "text");
    for i in 0..3 {
        let text = element(&ctx, m, doc, "text", i);
        let (_, words) = give_text(&ctx, m, doc, "CreateTextNode", &format!("Line {i}"));
        give(&ctx, m, text, "AppendChild", &[u64::from(words)]);
    }
    // Past the end: S_OK and null (Item), E_BOUNDS (the vector's GetAt).
    assert_eq!(give(&ctx, m, texts, "Item", &[3]), (S_OK, 0));
    let view = qi(&ctx, m, texts, iid(Face::View)).unwrap();
    assert_eq!(give(&ctx, m, view, "GetAt", &[3]), (dom::E_BOUNDS, 0));
    assert_ne!(give(&ctx, m, view, "GetAt", &[1]).1, 0);
    assert_eq!(read_u32(&ctx, m, view, "get_Size"), 3);
    // Its iterator: three, then E_BOUNDS.
    let iterable = qi(&ctx, m, texts, iid(Face::Iterable)).unwrap();
    let (_, iterator) = give(&ctx, m, iterable, "First", &[]);
    assert_eq!(class_name(&ctx, m, iterator), "Windows.Foundation.Collections.IIterator`1<Windows.Data.Xml.Dom.IXmlNode>");
    let mut seen = 0;
    while read_bool(&ctx, m, iterator, "get_HasCurrent") {
        assert_ne!(give(&ctx, m, iterator, "get_Current", &[]).1, 0);
        seen += 1;
        read_bool(&ctx, m, iterator, "MoveNext");
    }
    assert_eq!(seen, 3);
    assert_eq!(give(&ctx, m, iterator, "get_Current", &[]), (dom::E_BOUNDS, 0));
    // A new <text> appended: the list has it (live).
    let binding = element(&ctx, m, doc, "binding", 0);
    let (_, fresh) = give_text(&ctx, m, doc, "CreateElement", "text");
    let fresh = as_node(&ctx, m, fresh);
    assert_eq!(give(&ctx, m, fresh, "get_ParentNode", &[]), (S_OK, 0));
    assert_eq!(give(&ctx, m, binding, "AppendChild", &[u64::from(fresh)]).0, S_OK);
    assert_eq!(read_u32(&ctx, m, texts, "get_Length"), 4);
    // A node in the tree appended again moves.
    let first = give(&ctx, m, texts, "Item", &[0]).1;
    assert_eq!(give(&ctx, m, binding, "AppendChild", &[u64::from(first)]).0, S_OK);
    assert_eq!(
        xml_text(&ctx, m, doc),
        "<toast><visual><binding template=\"ToastImageAndText04\"><image id=\"1\" src=\"\"/><text id=\"2\">Line 1</text><text id=\"3\">Line 2</text><text/><text id=\"1\">Line 0</text></binding></visual></toast>"
    );
    // Another document's node; null; a node not a child.
    let other = template_document(&ctx, m, 4);
    let (_, foreign) = give_text(&ctx, m, other, "CreateTextNode", "foreign");
    assert_eq!(give(&ctx, m, binding, "AppendChild", &[u64::from(foreign)]), (dom::WRONG_DOCUMENT, 0));
    assert_eq!(give(&ctx, m, binding, "AppendChild", &[0]).0, E_INVALIDARG);
    assert_eq!(give(&ctx, m, binding, "RemoveChild", &[u64::from(fresh)]), (S_OK, fresh));
    assert_eq!(give(&ctx, m, binding, "RemoveChild", &[u64::from(fresh)]), (dom::NOT_A_CHILD, 0));
    assert!(read_bool(&ctx, m, binding, "HasChildNodes"));
}

#[test]
fn each_kind_of_node_answers_and_is_named_as_windows_s() {
    let (ctx, mut m) = process(8);
    let m = &mut m;
    let doc = template_document(&ctx, m, 3);
    assert_eq!(answers_to(&ctx, m, doc), [Face::Document, Face::DocumentIO, Face::Node, Face::Serializer, Face::Selector]);
    let doc_node = as_node(&ctx, m, doc);
    assert_eq!((read_text(&ctx, m, doc_node, "get_NodeName"), read_u32(&ctx, m, doc_node, "get_NodeType")), ("#document".into(), 9));
    assert_eq!(give(&ctx, m, doc_node, "get_NodeValue", &[]), (S_OK, 0));
    assert_eq!(give(&ctx, m, doc_node, "get_OwnerDocument", &[]), (S_OK, 0), "the document has no owner");
    assert_eq!(give(&ctx, m, doc_node, "get_Attributes", &[]), (S_OK, 0));
    let (_, root) = give(&ctx, m, doc, "get_DocumentElement", &[]);
    assert_eq!(class_name(&ctx, m, root), "Windows.Data.Xml.Dom.XmlElement");
    assert_eq!(answers_to(&ctx, m, root), [Face::Node, Face::Serializer, Face::Selector, Face::Element]);
    assert_eq!(read_text(&ctx, m, root, "get_TagName"), "toast");
    let root_node = as_node(&ctx, m, root);
    assert_eq!((read_text(&ctx, m, root_node, "get_NodeName"), read_u32(&ctx, m, root_node, "get_NodeType")), ("toast".into(), 1));
    assert_ne!(give(&ctx, m, root_node, "get_ParentNode", &[]).1, 0, "the document");
    let (_, owner) = give(&ctx, m, root_node, "get_OwnerDocument", &[]);
    assert_eq!(answers_to(&ctx, m, owner)[0], Face::Document);
    let (_, texts) = give_text(&ctx, m, doc, "GetElementsByTagName", "text");
    assert_eq!(class_name(&ctx, m, texts), "Windows.Data.Xml.Dom.XmlNodeList");
    assert_eq!(answers_to(&ctx, m, texts), [Face::NodeList, Face::View, Face::Iterable]);
    let (_, words) = give_text(&ctx, m, doc, "CreateTextNode", "Line 0");
    assert_eq!(class_name(&ctx, m, words), "Windows.Data.Xml.Dom.XmlText");
    assert_eq!(answers_to(&ctx, m, words), [Face::Node, Face::Serializer, Face::Selector, Face::Text, Face::CharData]);
    let words_node = as_node(&ctx, m, words);
    assert_eq!((read_text(&ctx, m, words_node, "get_NodeName"), read_u32(&ctx, m, words_node, "get_NodeType")), ("#text".into(), 3));
    let (_, value) = give(&ctx, m, words_node, "get_NodeValue", &[]);
    assert_eq!(read_text(&ctx, m, value, "GetString"), "Line 0");
    let chars = qi(&ctx, m, words, iid(Face::CharData)).unwrap();
    assert_eq!(read_text(&ctx, m, chars, "get_Data"), "Line 0");
    let text = element(&ctx, m, doc, "text", 0);
    let (_, attributes) = give(&ctx, m, text, "get_Attributes", &[]);
    assert_eq!(class_name(&ctx, m, attributes), "Windows.Data.Xml.Dom.XmlNamedNodeMap");
    assert_eq!(answers_to(&ctx, m, attributes), [Face::NamedMap, Face::View, Face::Iterable]);
    assert_eq!(read_u32(&ctx, m, attributes, "get_Length"), 1);
    let (_, id) = give(&ctx, m, attributes, "Item", &[0]);
    assert_eq!(class_name(&ctx, m, id), "Windows.Data.Xml.Dom.XmlAttribute");
    assert_eq!(answers_to(&ctx, m, id), [Face::Node, Face::Serializer, Face::Selector, Face::Attribute]);
    assert_eq!((read_text(&ctx, m, id, "get_NodeName"), read_u32(&ctx, m, id, "get_NodeType")), ("id".into(), 2));
    let (_, value) = give(&ctx, m, id, "get_NodeValue", &[]);
    assert_eq!(read_text(&ctx, m, value, "GetString"), "1");
    assert_eq!(give_text(&ctx, m, attributes, "GetNamedItem", "nope"), (S_OK, 0));
    // A text appended: its parent is the element, the element's InnerText
    // and GetXml have it.
    give(&ctx, m, text, "AppendChild", &[u64::from(words_node)]);
    assert_eq!(give(&ctx, m, words_node, "get_ParentNode", &[]).1, text);
    assert_eq!(give(&ctx, m, text, "get_FirstChild", &[]).1, words_node);
    assert_eq!(xml_text(&ctx, m, text), "<text id=\"1\">Line 0</text>");
    let serializer = qi(&ctx, m, text, iid(Face::Serializer)).unwrap();
    assert_eq!(read_text(&ctx, m, serializer, "get_InnerText"), "Line 0");
}

#[test]
fn attributes_are_set_and_nodes_selected_as_windows_does() {
    let (ctx, mut m) = process(8);
    let m = &mut m;
    let doc = template_document(&ctx, m, 0);
    // Names match case; `*` is any element.
    let (_, upper) = give_text(&ctx, m, doc, "GetElementsByTagName", "IMAGE");
    assert_eq!(read_u32(&ctx, m, upper, "get_Length"), 0);
    let (_, all) = give_text(&ctx, m, doc, "GetElementsByTagName", "*");
    assert_eq!(read_u32(&ctx, m, all, "get_Length"), 5);
    let image = element(&ctx, m, doc, "image", 0);
    let image = qi(&ctx, m, image, iid(Face::Element)).unwrap();
    let set = |m: &mut Program, name: &str, value: &str| {
        let (name, value) = (hstring(&ctx, m, name), hstring(&ctx, m, value));
        method(&ctx, m, image, "SetAttribute", &[name, value])
    };
    assert_eq!(set(m, "src", "C:\\c.png"), S_OK);
    assert_eq!(set(m, "placement", "appLogoOverride"), S_OK);
    assert_eq!(set(m, "", "x"), E_INVALIDARG);
    assert_eq!(give_text(&ctx, m, image, "GetAttribute", "missing"), (S_OK, 0), "a null string");
    let (_, src) = give_text(&ctx, m, image, "GetAttribute", "src");
    assert_eq!(text_of(m, u64::from(src)), "C:\\c.png");
    let id = hstring(&ctx, m, "id");
    assert_eq!(method(&ctx, m, image, "RemoveAttribute", &[id]), S_OK);
    assert_eq!(method(&ctx, m, image, "RemoveAttribute", &[id]), S_OK, "a missing one too");
    let selector = qi(&ctx, m, doc, iid(Face::Selector)).unwrap();
    assert_ne!(give_text(&ctx, m, selector, "SelectSingleNode", "//text[@id='1']").1, 0);
    assert_eq!(give_text(&ctx, m, selector, "SelectSingleNode", "//nothing"), (S_OK, 0));
    let (_, selected) = give_text(&ctx, m, selector, "SelectNodes", "/toast/visual/binding/*");
    assert_eq!(read_u32(&ctx, m, selected, "get_Length"), 2);
    let node = as_node(&ctx, m, image);
    let (_, next) = give(&ctx, m, node, "get_NextSibling", &[]);
    assert_eq!(read_text(&ctx, m, next, "get_NodeName"), "text");
    assert_eq!(give(&ctx, m, node, "get_PreviousSibling", &[]), (S_OK, 0));
    let (_, local) = give(&ctx, m, node, "get_LocalName", &[]);
    assert_eq!(read_text(&ctx, m, local, "GetString"), "image");
    assert_eq!(give(&ctx, m, node, "get_NamespaceUri", &[]), (S_OK, 0));
    assert_eq!(xml_text(&ctx, m, doc), "<toast><visual><binding template=\"ToastImageAndText01\"><image src=\"C:\\c.png\" placement=\"appLogoOverride\"/><text id=\"1\"></text></binding></visual></toast>");
    // What the toast takes from it: the image placed as the logo.
    let toast = toast_of(&load_xml(&xml_text(&ctx, m, doc)).unwrap(), 1, "A").unwrap();
    assert_eq!(toast.logo, "C:\\c.png");
}

#[test]
fn character_data_and_the_tree_edits() {
    assert_eq!(dom::splice("Line", 4, 0, " 1").as_deref(), Some("Line 1"));
    assert_eq!(dom::splice("Line 1", 0, 5, "").as_deref(), Some("1"));
    assert_eq!(dom::splice("a\u{1F600}b", 1, 2, "x").as_deref(), Some("axb"), "UTF-16 units");
    assert_eq!(dom::splice("ab", 3, 0, "x"), None);
    let mut doc = load_xml("<toast><text a=\"\"/></toast>").unwrap();
    let root = doc.root().unwrap();
    let text = doc.nodes[root].children[0];
    let attribute = doc.attribute_node(text, "a").unwrap();
    let words = doc.add(xml::Kind::Text, "#text", "x");
    assert_eq!(dom::insert(&mut doc, attribute, words, None), Ok(()));
    assert_eq!(doc.attribute(text, "a"), Some("x"));
    assert_eq!(dom::insert(&mut doc, text, attribute, None), Err(E_INVALIDARG), "an attribute is no child");
    assert_eq!(dom::insert(&mut doc, text, root, None), Err(E_INVALIDARG), "not under itself");
    let copy = dom::clone_node(&mut doc, root, true);
    assert_eq!(doc.xml(copy), doc.xml(root));
    assert_eq!(dom::items(&doc, &dom::ListOf::Tag(0, "*".into())), [root, text]);
    assert_eq!(dom::node_value(&doc, root), None);
    assert_eq!(dom::node_value(&doc, attribute).as_deref(), Some("x"));
}

// ── Scheduled toasts (#1016), as measured with exp1016.cpp ─────────────────

fn schedule_for(ptr_size: u32) {
    let (ctx, mut m) = process(ptr_size);
    let m = &mut m;
    let (notifier, _) = notifier_and_toast(&ctx, m, "App.Id", GOOD);
    let doc = document(&ctx, m, GOOD);
    let factory_ = factory(&ctx, m, SCHEDULED, iid(Face::ScheduledFactory));
    let now = crate::win32::clock::now_us();
    let filetime = |us: i64| us * 10 + UNIX_EPOCH;
    let create = |m: &mut Program, when: i64| {
        let args: Vec<u64> = if ptr_size == 8 { vec![u64::from(doc), when as u64] } else { vec![u64::from(doc), when as u64 & 0xFFFF_FFFF, (when as u64) >> 32] };
        give(&ctx, m, factory_, "CreateScheduledToastNotification", &args)
    };
    // Due in the past: E_INVALIDARG.
    assert_eq!(create(m, filetime(now - 60_000_000)), (E_INVALIDARG, 0));
    let due = filetime(now + 3_600_000_000);
    let (hr, scheduled) = create(m, due);
    assert_eq!(hr, S_OK);
    assert_eq!(class_name(&ctx, m, scheduled), SCHEDULED);
    let _ = m.write_u64(OUT, 0);
    assert_eq!(method(&ctx, m, scheduled, "get_DeliveryTime", &[u64::from(OUT)]), S_OK);
    assert_eq!(m.read_u64(OUT), Some(due as u64));
    assert_eq!(give(&ctx, m, scheduled, "get_Id", &[]), (S_OK, 0), "empty");
    let id = hstring(&ctx, m, "soon-id");
    assert_eq!(method(&ctx, m, scheduled, "put_Id", &[id]), S_OK);
    assert_eq!(read_text(&ctx, m, scheduled, "get_Id"), "soon-id");
    let second = qi(&ctx, m, scheduled, iid(Face::Scheduled2)).unwrap();
    let tag = hstring(&ctx, m, "scheduled");
    assert_eq!(method(&ctx, m, second, "put_Tag", &[tag]), S_OK);
    // Added twice: there twice.
    assert_eq!(method(&ctx, m, notifier, "AddToSchedule", &[u64::from(scheduled)]), S_OK);
    assert_eq!(method(&ctx, m, notifier, "AddToSchedule", &[u64::from(scheduled)]), S_OK);
    let (hr, list) = give(&ctx, m, notifier, "GetScheduledToastNotifications", &[]);
    assert_eq!(hr, S_OK);
    assert_eq!(read_u32(&ctx, m, list, "get_Size"), 2);
    assert_eq!(give(&ctx, m, list, "GetAt", &[0]), (S_OK, scheduled));
    assert_eq!(give(&ctx, m, list, "GetAt", &[2]).0, dom::E_BOUNDS);
    // Removed (again: S_OK), added again.
    assert_eq!(method(&ctx, m, notifier, "RemoveFromSchedule", &[u64::from(scheduled)]), S_OK);
    assert_eq!(method(&ctx, m, notifier, "RemoveFromSchedule", &[u64::from(scheduled)]), S_OK);
    let (_, list) = give(&ctx, m, notifier, "GetScheduledToastNotifications", &[]);
    assert_eq!(read_u32(&ctx, m, list, "get_Size"), 0);
    method(&ctx, m, notifier, "AddToSchedule", &[u64::from(scheduled)]);
    // Not due: nothing; due: shown once, and off the schedule.
    deliver_scheduled(&ctx, m, now);
    assert!(ctx.shared.borrow_mut().gui.take_toast_requests().is_empty());
    deliver_scheduled(&ctx, m, now + 3_600_000_000);
    let shown = ctx.shared.borrow_mut().gui.take_toast_requests();
    let [Request::Show(shown)] = shown.as_slice() else { panic!("{shown:?}") };
    assert_eq!((shown.title.as_str(), shown.tag.as_str(), shown.app_id.as_str()), ("Title", "scheduled", "App.Id"));
    let (_, list) = give(&ctx, m, notifier, "GetScheduledToastNotifications", &[]);
    assert_eq!(read_u32(&ctx, m, list, "get_Size"), 0);
    // Something not a scheduled toast: E_INVALIDARG.
    assert_eq!(method(&ctx, m, notifier, "AddToSchedule", &[u64::from(doc)]), E_INVALIDARG);
}

#[test]
fn a_scheduled_toast_shows_when_it_is_due() {
    schedule_for(8);
    schedule_for(4);
    assert_eq!(arg_count32("WT_ScheduledFactory_CreateScheduledToastNotification"), Some(5), "a DateTime is two slots");
}

#[test]
fn a_64_bit_program_s_object_above_4_gib_has_its_methods_found_whole() {
    // #1653: the vtable and the method were read at the low 32 bits of
    // the object's and the vtable's addresses.
    use crate::win32::nt6::testing::High;
    const OBJECT: u64 = 0x2_0000_4000;
    let methods: Vec<u64> = (0..4).map(|i| 0x3_0000_0000 + 0x10 * i).collect();
    let mut m = High::new();
    m.object(OBJECT, 0x2_0000_4100, &methods);
    assert_eq!(guest_method(&mut m, OBJECT, 3), methods[3]);
    assert_eq!(guest_method(&mut m, 0x2_0000_8000, 3), 0, "no vtable");
}
