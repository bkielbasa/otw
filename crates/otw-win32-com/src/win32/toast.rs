//! WinRT toast notifications (#584): `Windows.UI.Notifications`'
//! `ToastNotificationManager`, `ToastNotifier`, `ToastNotification` and
//! `ToastNotificationHistory`, and the `Windows.Data.Xml.Dom.XmlDocument`
//! a toast's XML comes in. Programs on Windows 10 and 11 send their
//! notices this way (Electron, Chromium, Firefox, Teams, .NET's toolkit),
//! with an AppUserModelID of their own:
//!
//! ```text
//! doc = XmlDocument(); doc.LoadXml("<toast>...</toast>")
//! toast = ToastNotification(doc); toast.Activated += ...
//! ToastNotificationManager.CreateToastNotifierWithId(aumid).Show(toast)
//! ```
//!
//! A toast shown becomes a [`toasts::Toast`] for the desktop, which shows
//! it as a notice (its texts, buttons, scenario, duration and sound); what
//! the user does comes back as `Activated` (with the toast's `launch` or
//! the button's `arguments`) or `Dismissed`, on a thread of its own as
//! Windows calls them on one of its pool's.
//!
//! What Windows answers was measured (scripts/windows-oracle/toast584.cpp,
//! Server 2025 and 2022, the same): the IIDs and the methods' order;
//! `CreateToastNotifier()` of an unpackaged program is `ERROR_NOT_FOUND`
//! (its AppUserModelID set or not: no Start-menu shortcut registers it),
//! `...WithId` of an empty id `E_INVALIDARG`; a notifier's `Setting` is
//! `ERROR_NOT_FOUND` for an id no shortcut registers; `Show` of a toast
//! shown before is `0x803E0106`, `Hide` of one hidden `0x803E0107` and of
//! one never shown `0x803E0108`; `Hide` raises `Dismissed` with
//! `ApplicationHidden` on another thread, `Show` raises nothing; a tag or
//! group longer than 64 characters is `0x803E0116`; the history's methods
//! without an id are `ERROR_NOT_FOUND`. A document whose element is not
//! `<toast>` makes a toast whose `Show` succeeds and shows nothing.
//!
//! A document is edited through the DOM (`dom`, #1014): the classic
//! samples fill a template in with `GetElementsByTagName`,
//! `CreateTextNode`, `AppendChild`, `SetAttribute` and a node's
//! `NodeValue`.
//!
//! Its pictures' sources (the app logo, cropped to a circle or not, the
//! hero and an inline picture) go to the desktop, which reads them from
//! their files (#1015).
//!
//! A toast's `ExpirationTime` ahead goes to the desktop, which takes the
//! toast away then, its program told nothing; a `ScheduledToastNotification`
//! added to a notifier's schedule shows when it is due, while its program
//! runs (#1016, measured with scripts/windows-oracle/exp1016.cpp: a
//! delivery time in the past is `E_INVALIDARG`, a toast added twice is on
//! the schedule twice, `RemoveFromSchedule` of one not there is S_OK).
//!
//! Not here (yet, #1016): activating a program that has quit (its
//! `ToastActivatorCLSID`), ids from Start-menu shortcuts, inputs, progress
//! bars, and a schedule kept after its program ends.
//!
//! As the other WinRT objects (`winrt`): for 64-bit and 32-bit programs
//! (32-bit callers' methods are `stdcall`, each popping its own
//! arguments); objects live as long as the process; an event's handler is
//! held (AddRef) from `add_` to `remove_`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::nt::{hstring_text, new_hstring};
use crate::win32::toasts::{self, Activation, Event, Request, Toast};
use crate::win32::winrt::guid_bytes;
use crate::win32::xml::{self, Document};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_ILLEGAL_METHOD_CALL: u64 = 0x8000_000E;
const REGDB_E_CLASSNOTREG: u64 = 0x8004_0154;
/// HRESULT_FROM_WIN32(ERROR_NOT_FOUND).
pub const NOT_FOUND: u64 = 0x8007_0490;
/// `Show` of a toast shown before.
pub const ALREADY_POSTED: u64 = 0x803E_0106;
/// `Hide` of a toast hidden before.
pub const ALREADY_HIDDEN: u64 = 0x803E_0107;
/// `Hide` of a toast never shown.
pub const NOT_POSTED: u64 = 0x803E_0108;
/// A tag or group too long.
pub const TAG_TOO_LONG: u64 = 0x803E_0116;
/// The longest tag or group (UTF-16 units).
pub const TAG_MAX: usize = 64;
/// `LoadXml`'s errors (MSXML's): no element, text where the element
/// should be, the text ending inside an element (and anything else).
pub const XML_MISSING_ROOT: u64 = 0xC00C_E558;
pub const XML_TEXT_AT_ROOT: u64 = 0xC00C_E556;
pub const XML_BAD: u64 = 0xC00C_E553;

pub const MANAGER: &str = "Windows.UI.Notifications.ToastNotificationManager";
pub const NOTIFICATION: &str = "Windows.UI.Notifications.ToastNotification";
pub const XML_DOCUMENT: &str = "Windows.Data.Xml.Dom.XmlDocument";
pub const SCHEDULED: &str = "Windows.UI.Notifications.ScheduledToastNotification";

/// The classes served.
pub fn is_class(class: &str) -> bool {
    [MANAGER, NOTIFICATION, XML_DOCUMENT, SCHEDULED].contains(&class)
}

const IUNKNOWN: &str = "00000000-0000-0000-c000-000000000046";
const IINSPECTABLE: &str = "af86e2e0-b12d-4c6a-9c5a-d7aa65101e90";
const IAGILEOBJECT: &str = "94ea2b94-e9cc-49e0-c0ff-ee64ca8f5b90";

/// An interface of an object here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Face {
    /// `IActivationFactory` of each class.
    ManagerActivation,
    Statics,
    Statics2,
    NotificationActivation,
    NotificationFactory,
    DocumentActivation,
    Notifier,
    Notification,
    Notification2,
    Document,
    DocumentIO,
    Serializer,
    History,
    ActivatedArgs,
    DismissedArgs,
    FailedArgs,
    // The DOM's (`dom`).
    Node,
    Selector,
    Element,
    Attribute,
    Text,
    CharData,
    Comment,
    NodeList,
    NamedMap,
    /// `IVectorView<IXmlNode>`, `IIterable<IXmlNode>`, `IIterator<IXmlNode>`.
    View,
    Iterable,
    Iterator,
    /// `IPropertyValue` of a boxed string (a node's value).
    Boxed,
    // Scheduled toasts' (#1016).
    ScheduledFactory,
    Scheduled,
    Scheduled2,
    /// `IVectorView<ScheduledToastNotification>`.
    ScheduledView,
}

const FACES: [Face; 33] = [
    Face::ManagerActivation,
    Face::Statics,
    Face::Statics2,
    Face::NotificationActivation,
    Face::NotificationFactory,
    Face::DocumentActivation,
    Face::Notifier,
    Face::Notification,
    Face::Notification2,
    Face::Document,
    Face::DocumentIO,
    Face::Serializer,
    Face::History,
    Face::ActivatedArgs,
    Face::DismissedArgs,
    Face::FailedArgs,
    Face::Node,
    Face::Selector,
    Face::Element,
    Face::Attribute,
    Face::Text,
    Face::CharData,
    Face::Comment,
    Face::NodeList,
    Face::NamedMap,
    Face::View,
    Face::Iterable,
    Face::Iterator,
    Face::Boxed,
    Face::ScheduledFactory,
    Face::Scheduled,
    Face::Scheduled2,
    Face::ScheduledView,
];

const INSPECTABLE: [&str; 6] = ["QueryInterface", "AddRef", "Release", "GetIids", "GetRuntimeClassName", "GetTrustLevel"];

/// Each interface's methods after IInspectable's, in vtable order (the
/// SDK's, measured), with the stack slots a 32-bit caller passes (`this`
/// included).
fn methods(face: Face) -> &'static [(&'static str, usize)] {
    match face {
        Face::ManagerActivation | Face::NotificationActivation | Face::DocumentActivation => &[("ActivateInstance", 2)],
        Face::Statics => &[("CreateToastNotifier", 2), ("CreateToastNotifierWithId", 3), ("GetTemplateContent", 3)],
        Face::Statics2 => &[("get_History", 2)],
        Face::NotificationFactory => &[("CreateToastNotification", 3)],
        Face::Notifier => &[("Show", 2), ("Hide", 2), ("get_Setting", 2), ("AddToSchedule", 2), ("RemoveFromSchedule", 2), ("GetScheduledToastNotifications", 2)],
        // An event token is an INT64: two slots.
        Face::Notification => &[
            ("get_Content", 2),
            ("put_ExpirationTime", 2),
            ("get_ExpirationTime", 2),
            ("add_Dismissed", 3),
            ("remove_Dismissed", 3),
            ("add_Activated", 3),
            ("remove_Activated", 3),
            ("add_Failed", 3),
            ("remove_Failed", 3),
        ],
        Face::Notification2 => &[("put_Tag", 2), ("get_Tag", 2), ("put_Group", 2), ("get_Group", 2), ("put_SuppressPopup", 2), ("get_SuppressPopup", 2)],
        Face::Document => &[
            ("get_Doctype", 2),
            ("get_Implementation", 2),
            ("get_DocumentElement", 2),
            ("CreateElement", 3),
            ("CreateDocumentFragment", 2),
            ("CreateTextNode", 3),
            ("CreateComment", 3),
            ("CreateProcessingInstruction", 4),
            ("CreateAttribute", 3),
            ("CreateEntityReference", 3),
            ("GetElementsByTagName", 3),
            ("CreateCDataSection", 3),
            ("get_DocumentUri", 2),
            ("CreateAttributeNS", 4),
            ("CreateElementNS", 4),
            ("GetElementById", 3),
            ("ImportNode", 4),
        ],
        Face::DocumentIO => &[("LoadXml", 2), ("LoadXmlWithSettings", 3), ("SaveToFileAsync", 3)],
        Face::Serializer => &[("GetXml", 2), ("get_InnerText", 2), ("put_InnerText", 2)],
        Face::History => &[
            ("RemoveGroup", 2),
            ("RemoveGroupWithId", 3),
            ("RemoveGroupedTagWithId", 4),
            ("RemoveGroupedTag", 3),
            ("Remove", 2),
            ("Clear", 1),
            ("ClearWithId", 2),
        ],
        Face::ActivatedArgs => &[("get_Arguments", 2)],
        Face::DismissedArgs => &[("get_Reason", 2)],
        Face::FailedArgs => &[("get_ErrorCode", 2)],
        Face::Node => &[
            ("get_NodeValue", 2),
            ("put_NodeValue", 2),
            ("get_NodeType", 2),
            ("get_NodeName", 2),
            ("get_ParentNode", 2),
            ("get_ChildNodes", 2),
            ("get_FirstChild", 2),
            ("get_LastChild", 2),
            ("get_PreviousSibling", 2),
            ("get_NextSibling", 2),
            ("get_Attributes", 2),
            ("HasChildNodes", 2),
            ("get_OwnerDocument", 2),
            ("InsertBefore", 4),
            ("ReplaceChild", 4),
            ("RemoveChild", 3),
            ("AppendChild", 3),
            ("CloneNode", 3),
            ("get_NamespaceUri", 2),
            ("get_LocalName", 2),
            ("get_Prefix", 2),
            ("Normalize", 1),
            ("put_Prefix", 2),
        ],
        Face::Selector => &[("SelectSingleNode", 3), ("SelectNodes", 3), ("SelectSingleNodeNS", 4), ("SelectNodesNS", 4)],
        Face::Element => &[
            ("get_TagName", 2),
            ("GetAttribute", 3),
            ("SetAttribute", 3),
            ("RemoveAttribute", 2),
            ("GetAttributeNode", 3),
            ("SetAttributeNode", 3),
            ("RemoveAttributeNode", 3),
            ("GetElementsByTagName", 3),
            ("SetAttributeNS", 4),
            ("GetAttributeNS", 4),
            ("RemoveAttributeNS", 3),
            ("SetAttributeNodeNS", 3),
            ("GetAttributeNodeNS", 4),
        ],
        Face::Attribute => &[("get_Name", 2), ("get_Specified", 2), ("get_Value", 2), ("put_Value", 2)],
        Face::Text => &[("SplitText", 3)],
        Face::CharData => &[
            ("get_Data", 2),
            ("put_Data", 2),
            ("get_Length", 2),
            ("SubstringData", 4),
            ("AppendData", 2),
            ("InsertData", 3),
            ("DeleteData", 3),
            ("ReplaceData", 4),
        ],
        Face::Comment => &[],
        Face::NodeList => &[("get_Length", 2), ("Item", 3)],
        Face::NamedMap => &[
            ("get_Length", 2),
            ("Item", 3),
            ("GetNamedItem", 3),
            ("SetNamedItem", 3),
            ("RemoveNamedItem", 3),
            ("GetNamedItemNS", 4),
            ("RemoveNamedItemNS", 4),
            ("SetNamedItemNS", 3),
        ],
        Face::View => &[("GetAt", 3), ("get_Size", 2), ("IndexOf", 4), ("GetMany", 5)],
        Face::Iterable => &[("First", 2)],
        Face::Iterator => &[("get_Current", 2), ("get_HasCurrent", 2), ("MoveNext", 2), ("GetMany", 4)],
        Face::Boxed => &BOXED,
        // A DateTime is an INT64: two slots for a 32-bit caller.
        Face::ScheduledFactory => &[("CreateScheduledToastNotification", 5), ("CreateScheduledToastNotificationRecurring", 8)],
        Face::Scheduled => &[("get_Content", 2), ("get_DeliveryTime", 2), ("get_SnoozeInterval", 2), ("get_MaximumSnoozeCount", 2), ("put_Id", 2), ("get_Id", 2)],
        Face::Scheduled2 => &[("put_Tag", 2), ("get_Tag", 2), ("put_Group", 2), ("get_Group", 2), ("put_SuppressPopup", 2), ("get_SuppressPopup", 2)],
        Face::ScheduledView => &[("GetAt", 3), ("get_Size", 2), ("IndexOf", 4), ("GetMany", 5)],
    }
}

/// `IPropertyValue`'s methods (measured, vtbl1014.py): the scalar
/// getters take one place, the arrays' two.
const BOXED: [(&str, usize); 39] = [
    ("get_Type", 2),
    ("get_IsNumericScalar", 2),
    ("GetUInt8", 2),
    ("GetInt16", 2),
    ("GetUInt16", 2),
    ("GetInt32", 2),
    ("GetUInt32", 2),
    ("GetInt64", 2),
    ("GetUInt64", 2),
    ("GetSingle", 2),
    ("GetDouble", 2),
    ("GetChar16", 2),
    ("GetBoolean", 2),
    ("GetString", 2),
    ("GetGuid", 2),
    ("GetDateTime", 2),
    ("GetTimeSpan", 2),
    ("GetPoint", 2),
    ("GetSize", 2),
    ("GetRect", 2),
    ("GetUInt8Array", 3),
    ("GetInt16Array", 3),
    ("GetUInt16Array", 3),
    ("GetInt32Array", 3),
    ("GetUInt32Array", 3),
    ("GetInt64Array", 3),
    ("GetUInt64Array", 3),
    ("GetSingleArray", 3),
    ("GetDoubleArray", 3),
    ("GetChar16Array", 3),
    ("GetBooleanArray", 3),
    ("GetStringArray", 3),
    ("GetInspectableArray", 3),
    ("GetGuidArray", 3),
    ("GetDateTimeArray", 3),
    ("GetTimeSpanArray", 3),
    ("GetPointArray", 3),
    ("GetSizeArray", 3),
    ("GetRectArray", 3),
];

/// The IID an interface answers to.
fn iid(face: Face) -> &'static str {
    match face {
        Face::ManagerActivation | Face::NotificationActivation | Face::DocumentActivation => "00000035-0000-0000-c000-000000000046",
        Face::Statics => "50ac103f-d235-4598-bbef-98fe4d1a3ad4",
        Face::Statics2 => "7ab93c52-0e48-4750-ba9d-1a4113981847",
        Face::NotificationFactory => "04124b20-82c6-4229-b109-fd9ed4662b53",
        Face::Notifier => "75927b93-03f3-41ec-91d3-6e5bac1b38e7",
        Face::Notification => "997e2675-059e-4e60-8b06-1760917c8b80",
        Face::Notification2 => "9dfb9fd1-143a-490e-90bf-b9fba7132de7",
        Face::Document => "f7f3a506-1e87-42d6-bcfb-b8c809fa5494",
        Face::DocumentIO => "6cd0e74e-ee65-4489-9ebf-ca43e87ba637",
        Face::Serializer => "5cc5b382-e6dd-4991-abef-06d8d2e7bd0c",
        Face::History => "5caddc63-01d3-4c97-986f-0533483fee14",
        Face::ActivatedArgs => "e3bf92f3-c197-436f-8265-0625824f8dac",
        Face::DismissedArgs => "3f89d935-d9cb-4538-a0f0-ffe7659938f8",
        Face::FailedArgs => "35176862-cfd4-44f8-ad64-f500fd896c3b",
        Face::Node => "1c741d59-2122-47d5-a856-83f3d4214875",
        Face::Selector => "63dbba8b-d0db-4fe1-b745-f9433afdc25b",
        Face::Element => "2dfb8a1f-6b10-4ef8-9f83-efcce8faec37",
        Face::Attribute => "ac144aa4-b4f1-4db6-b206-8a22c308db0a",
        Face::Text => "f931a4cb-308d-4760-a1d5-43b67450ac7e",
        Face::CharData => "132e42ab-4e36-4df6-b1c8-0ce62fd88b26",
        Face::Comment => "bca474d5-b61f-4611-9cac-2e92e3476d47",
        Face::NodeList => "8c60ad77-83a4-4ec1-9c54-7ba429e13da6",
        Face::NamedMap => "b3a69eb0-aab0-4b82-a6fa-b1453f7c021b",
        Face::View => "139d959e-e7b5-5cb6-a596-4b544478da9b",
        Face::Iterable => "f1146ffc-8c92-56e8-93f1-711f86722633",
        Face::Iterator => "3833a35e-2c61-56bd-b093-3694165f8898",
        Face::Boxed => "4bd682dd-7554-40e9-9a9b-82654ede7e62",
        Face::ScheduledFactory => "e7bed191-0bb9-4189-8394-31761b476fd7",
        Face::Scheduled => "79f577f8-0de7-48cd-9740-9b370490c838",
        Face::Scheduled2 => "a66ea09c-31b4-43b0-b5dd-7a40e85363b1",
        Face::ScheduledView => "ba0aff1f-6a8a-5a7e-a9f7-505b6266a436",
    }
}

/// What an object is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Manager,
    NotificationFactory,
    DocumentFactory,
    Notifier,
    Notification,
    Document,
    History,
    Activated,
    Dismissed,
    Failed,
    /// A node of a document (not the document's own: that is the
    /// document), by what it is.
    Node(xml::Kind),
    NodeList,
    NamedMap,
    Iterator,
    Boxed,
    ScheduledFactory,
    Scheduled,
    ScheduledList,
}

impl Class {
    /// The interfaces it answers to, the first for IUnknown and
    /// IInspectable; and whether it answers IAgileObject (as measured).
    fn faces(self) -> (&'static [Face], bool) {
        match self {
            Class::Manager => (&[Face::Statics, Face::ManagerActivation, Face::Statics2], false),
            Class::NotificationFactory => (&[Face::NotificationFactory, Face::NotificationActivation], false),
            Class::DocumentFactory => (&[Face::DocumentActivation], true),
            Class::Notifier => (&[Face::Notifier], false),
            Class::Notification => (&[Face::Notification, Face::Notification2], true),
            Class::Document => (&[Face::Document, Face::DocumentIO, Face::Serializer, Face::Node, Face::Selector], true),
            // What each answers, measured (dom1014.cpp).
            Class::Node(xml::Kind::Element) => (&[Face::Node, Face::Serializer, Face::Selector, Face::Element], true),
            Class::Node(xml::Kind::Attribute) => (&[Face::Node, Face::Serializer, Face::Selector, Face::Attribute], true),
            Class::Node(xml::Kind::Text | xml::Kind::CData) => (&[Face::Node, Face::Serializer, Face::Selector, Face::Text, Face::CharData], true),
            Class::Node(xml::Kind::Comment) => (&[Face::Node, Face::Serializer, Face::Selector, Face::CharData, Face::Comment], true),
            Class::Node(_) => (&[Face::Node, Face::Serializer, Face::Selector], true),
            Class::NodeList => (&[Face::NodeList, Face::View, Face::Iterable], true),
            Class::NamedMap => (&[Face::NamedMap, Face::View, Face::Iterable], true),
            Class::Iterator => (&[Face::Iterator], true),
            Class::Boxed => (&[Face::Boxed], true),
            Class::ScheduledFactory => (&[Face::ScheduledFactory], false),
            Class::Scheduled => (&[Face::Scheduled, Face::Scheduled2], true),
            Class::ScheduledList => (&[Face::ScheduledView], true),
            Class::History => (&[Face::History], false),
            Class::Activated => (&[Face::ActivatedArgs], true),
            Class::Dismissed => (&[Face::DismissedArgs], true),
            Class::Failed => (&[Face::FailedArgs], true),
        }
    }

    /// GetRuntimeClassName's answer (None: `E_ILLEGAL_METHOD_CALL`, as a
    /// factory's is).
    fn name(self) -> Option<&'static str> {
        match self {
            Class::Notifier => Some("Windows.UI.Notifications.ToastNotifier"),
            Class::Notification => Some(NOTIFICATION),
            Class::Document => Some(XML_DOCUMENT),
            Class::Activated => Some("Windows.UI.Notifications.ToastActivatedEventArgs"),
            Class::Dismissed => Some("Windows.UI.Notifications.ToastDismissedEventArgs"),
            Class::Failed => Some("Windows.UI.Notifications.ToastFailedEventArgs"),
            Class::Node(xml::Kind::Element) => Some("Windows.Data.Xml.Dom.XmlElement"),
            Class::Node(xml::Kind::Attribute) => Some("Windows.Data.Xml.Dom.XmlAttribute"),
            Class::Node(xml::Kind::Text) => Some("Windows.Data.Xml.Dom.XmlText"),
            Class::Node(xml::Kind::CData) => Some("Windows.Data.Xml.Dom.XmlCDataSection"),
            Class::Node(xml::Kind::Comment) => Some("Windows.Data.Xml.Dom.XmlComment"),
            Class::Node(_) => Some("Windows.Data.Xml.Dom.XmlProcessingInstruction"),
            Class::NodeList => Some("Windows.Data.Xml.Dom.XmlNodeList"),
            Class::NamedMap => Some("Windows.Data.Xml.Dom.XmlNamedNodeMap"),
            Class::Iterator => Some("Windows.Foundation.Collections.IIterator`1<Windows.Data.Xml.Dom.IXmlNode>"),
            Class::Boxed => Some("Windows.Foundation.IReference`1<String>"),
            Class::Scheduled => Some(SCHEDULED),
            Class::ScheduledList => Some("Windows.Foundation.Collections.IVectorView`1<Windows.UI.Notifications.ScheduledToastNotification>"),
            _ => None,
        }
    }
}

fn prefix(face: Face) -> String {
    format!("WT_{face:?}_")
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    FACES.iter().flat_map(|&face| INSPECTABLE.iter().copied().chain(methods(face).iter().map(|m| m.0)).map(move |m| format!("{}{m}", prefix(face)))).collect()
}

fn face_named(name: &str) -> Option<(Face, &str)> {
    let rest = name.strip_prefix("WT_")?;
    let (face, method) = rest.split_once('_')?;
    Some((FACES.into_iter().find(|f| format!("{f:?}") == face)?, method))
}

pub fn arg_count(name: &str) -> Option<usize> {
    name.starts_with("WT_").then_some(4)
}

/// The stack slots (4 bytes each, `this` first) a 32-bit caller passes.
pub fn arg_count32(name: &str) -> Option<usize> {
    let (face, method) = face_named(name)?;
    Some(match method {
        "AddRef" | "Release" => 1,
        "QueryInterface" | "GetIids" => 3,
        "GetRuntimeClassName" | "GetTrustLevel" => 2,
        _ => methods(face).iter().find(|m| m.0 == method)?.1,
    })
}

/// Where a toast is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Posted {
    #[default]
    New,
    Shown,
    /// Hidden by its program (what the user or the history does to it
    /// does not count: a later Hide still hides it, measured).
    Gone,
}

/// An event a toast raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Activated,
    Dismissed,
    Failed,
}

#[derive(Clone, Debug, Default)]
struct Notification {
    /// Its document (the object).
    document: u32,
    tag: String,
    group: String,
    suppress: bool,
    /// The program's `IReference<DateTime>` (held), or 0.
    expires: u64,
    /// Handlers by token.
    handlers: Vec<(u64, Which, u64)>,
    posted: Posted,
}


#[derive(Default, Debug)]
pub struct State {
    vtables: HashMap<Face, u32>,
    /// Interface pointers handed out: their object and interface.
    objects: HashMap<u32, (u32, Face)>,
    faces: HashMap<(u32, Face), u32>,
    classes: HashMap<u32, Class>,
    notifiers: HashMap<u32, String>,
    notifications: HashMap<u32, Notification>,
    /// Each XmlDocument's tree (its own node is node 0).
    documents: HashMap<u32, Document>,
    /// The DOM's objects (`dom`): a node's document and index, and the
    /// node's object (one per node); a list's document and what it
    /// holds; an iterator's list and place; a boxed string.
    nodes: HashMap<u32, (u32, usize)>,
    node_objects: HashMap<(u32, usize), u32>,
    lists: HashMap<u32, (u32, dom::ListOf)>,
    iterators: HashMap<u32, (u32, u32)>,
    boxed: HashMap<u32, String>,
    /// Scheduled toasts (#1016; their tag, group and document are in
    /// `notifications`): when each is due (a DateTime) and its id; each
    /// notifier's schedule (in order, one toast there twice if added
    /// twice, as measured); a schedule's list given out.
    scheduled: HashMap<u32, (i64, String)>,
    schedules: HashMap<u32, Vec<u32>>,
    scheduled_lists: HashMap<u32, Vec<u32>>,
    /// An event's arguments object: the text (Arguments) or the number
    /// (Reason, ErrorCode).
    args: HashMap<u32, (String, u32)>,
    next_token: u64,
}

fn state<R>(ctx: &ApiContext, f: impl FnOnce(&mut State) -> R) -> R {
    f(ctx.shared.borrow_mut().ext.get_mut::<State>())
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: Face) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&face) {
        return table;
    }
    let names: Vec<String> = INSPECTABLE.iter().copied().chain(methods(face).iter().map(|m| m.0)).map(|m| format!("{}{m}", prefix(face))).collect();
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, ctx.builtin_proc(name) as u64);
    }
    state(ctx, |s| s.vtables.insert(face, table));
    table
}

/// The pointer to `face` of `object` (0: a new object of `class`).
fn interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, face: Face, class: Class) -> u32 {
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().faces.get(&(object, face)) {
        return va;
    }
    let table = vtable(ctx, memory, face);
    let size = memory.ptr_size();
    let va = ctx.shared.borrow_mut().heap.alloc(2 * size).unwrap_or(0);
    let _ = memory.write_ptr(va, table as u64);
    let _ = memory.write_ptr(va + size, 0);
    let object = if object == 0 { va } else { object };
    state(ctx, |s| {
        s.objects.insert(va, (object, face));
        s.faces.insert((object, face), va);
        s.classes.entry(object).or_insert(class);
    });
    va
}

/// A new object of `class`: its first interface.
fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: Class) -> u32 {
    interface(ctx, memory, 0, class.faces().0[0], class)
}

/// A pointer out at its whole address (a 64-bit program's may be above
/// 4 GiB, #2028); NULL skipped.
fn put_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        let _ = memory.write_ptr_at(at, value);
    }
}

/// The interface of `class` an IID asks for.
fn answer(class: Class, iid: &[u8]) -> Option<Face> {
    let (faces, agile) = class.faces();
    if iid == guid_bytes(IUNKNOWN) || iid == guid_bytes(IINSPECTABLE) || (agile && iid == guid_bytes(IAGILEOBJECT)) {
        return Some(faces[0]);
    }
    faces.iter().copied().find(|&f| iid == guid_bytes(self::iid(f)))
}

/// RoGetActivationFactory(class, iid, &factory) of one of the classes.
pub fn activation_factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, class: &str, iid: u32, out: u32) -> u64 {
    // (The IID and out are staged below 4 GiB, `registry::activation_factory`.)
    let out = u64::from(out);
    let class = match class {
        MANAGER => Class::Manager,
        NOTIFICATION => Class::NotificationFactory,
        XML_DOCUMENT => Class::DocumentFactory,
        SCHEDULED => Class::ScheduledFactory,
        _ => {
            put_ptr(memory, out, 0);
            return REGDB_E_CLASSNOTREG;
        }
    };
    let wanted = memory.read_bytes(iid, 16).unwrap_or_default();
    let Some(face) = answer(class, &wanted) else {
        put_ptr(memory, out, 0);
        return E_NOINTERFACE;
    };
    // One factory object per class.
    let existing = ctx.shared.borrow().ext.get::<State>().classes.iter().find(|(_, c)| **c == class).map(|(o, _)| *o);
    let object = existing.unwrap_or_else(|| new_object(ctx, memory, class));
    let va = interface(ctx, memory, object, face, class);
    put_ptr(memory, out, va as u64);
    S_OK
}

// ── Toast XML ────────────────────────────────────────────────────────────

/// The legacy templates (`ToastTemplateType`, 0-7): an image or not, and
/// how many texts.
const TEMPLATES: [(&str, bool, usize); 8] = [
    ("ToastImageAndText01", true, 1),
    ("ToastImageAndText02", true, 2),
    ("ToastImageAndText03", true, 2),
    ("ToastImageAndText04", true, 3),
    ("ToastText01", false, 1),
    ("ToastText02", false, 2),
    ("ToastText03", false, 2),
    ("ToastText04", false, 3),
];

/// `GetTemplateContent(type)`'s document, as Windows writes it.
pub fn template(kind: u32) -> Option<String> {
    let &(name, image, texts) = TEMPLATES.get(kind as usize)?;
    let mut out = format!("<toast><visual><binding template=\"{name}\">");
    if image {
        out.push_str("<image id=\"1\" src=\"\"/>");
    }
    for i in 1..=texts {
        out.push_str(&format!("<text id=\"{i}\"></text>"));
    }
    out.push_str("</binding></visual></toast>");
    Some(out)
}

/// LoadXml's text read (the HRESULT of what is wrong).
pub fn load_xml(text: &str) -> Result<Document, u64> {
    let start = text.trim_start_matches(['\u{FEFF}', ' ', '\t', '\r', '\n']);
    if start.is_empty() {
        return Err(XML_MISSING_ROOT);
    }
    if !start.starts_with('<') {
        return Err(XML_TEXT_AT_ROOT);
    }
    Document::parse_str(text).map_err(|_| XML_BAD)
}

fn children<'a>(doc: &'a Document, node: usize, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    doc.nodes[node].children.iter().copied().filter(move |&c| doc.nodes[c].kind == xml::Kind::Element && xml::local(&doc.nodes[c].name) == name)
}

/// The toast a document describes (None: its element is not `<toast>`,
/// which Windows shows nothing for). `key`, `app_id`: whose.
pub fn toast_of(doc: &Document, key: u32, app_id: &str) -> Option<Toast> {
    let root = doc.root()?;
    if xml::local(&doc.nodes[root].name) != "toast" {
        return None;
    }
    let attr = |node: usize, name: &str| doc.attribute(node, name).unwrap_or("").to_string();
    let mut toast = Toast { key, app_id: app_id.into(), launch: attr(root, "launch"), ..Toast::default() };
    toast.long = attr(root, "duration") == "long";
    match attr(root, "scenario").as_str() {
        "alarm" | "reminder" | "incomingCall" => {
            toast.urgent = true;
            toast.sticky = true;
        }
        "urgent" => toast.urgent = true,
        _ => {}
    }
    // The first binding: ToastGeneric's, or a legacy template's.
    let binding = children(doc, root, "visual").flat_map(|v| children(doc, v, "binding")).next();
    if let Some(binding) = binding {
        let legacy = TEMPLATES.iter().find(|t| t.0 == attr(binding, "template"));
        let mut texts = Vec::new();
        for text in children(doc, binding, "text") {
            let words = doc.text(text);
            if attr(text, "placement") == "attribution" {
                toast.attribution = words;
            } else {
                texts.push(words);
            }
        }
        // A one-text template's text is the body, not a title.
        if legacy.is_some_and(|t| t.2 == 1) {
            texts.insert(0, String::new());
        }
        let mut texts = texts.into_iter();
        toast.title = texts.next().unwrap_or_default();
        // The body: two lines at most.
        toast.lines = texts.take(2).collect();
        for image in children(doc, binding, "image") {
            let src = attr(image, "src");
            match attr(image, "placement").as_str() {
                "appLogoOverride" => {
                    toast.logo = src;
                    toast.logo_circle = attr(image, "hint-crop") == "circle";
                }
                "hero" => toast.hero = src,
                _ if legacy.is_some() => toast.logo = src,
                _ => toast.inline = src,
            }
        }
    }
    for actions in children(doc, root, "actions") {
        for action in children(doc, actions, "action") {
            // A context menu's item is not a button.
            if attr(action, "placement") == "contextMenu" || toast.actions.len() >= toasts::ACTIONS {
                continue;
            }
            let activation = match attr(action, "activationType").as_str() {
                "background" => Activation::Background,
                "protocol" => Activation::Protocol,
                "system" => Activation::System,
                _ => Activation::Foreground,
            };
            toast.actions.push(toasts::Action { label: attr(action, "content"), arguments: attr(action, "arguments"), activation });
        }
    }
    toast.silent = children(doc, root, "audio").any(|a| attr(a, "silent") == "true");
    Some(toast)
}

// ── Calls ────────────────────────────────────────────────────────────────

/// A method of a guest object (`index` in its vtable), `this` first.
/// The object, its vtable and the method whole: a 64-bit program's may be
/// above 4 GiB (#1653).
fn guest_method(memory: &mut dyn GuestMemory, object: u64, index: u32) -> u64 {
    use crate::win32::nt6::typeinfo::read_ptr;
    let size = u64::from(memory.ptr_size());
    let vtable = read_ptr(memory, object);
    if vtable == 0 {
        return 0;
    }
    read_ptr(memory, vtable + u64::from(index) * size)
}

/// AddRef (1) or Release (2) of a program's object, from inside a call.
fn hold(memory: &mut dyn GuestMemory, object: u64, method: u32) {
    if object == 0 {
        return;
    }
    let function = guest_method(memory, object, method);
    if function != 0 {
        let _ = memory.call_guest_at(function, &[object]);
    }
}

/// The text of an HSTRING argument.
/// (Whole: a 64-bit program's own HSTRING reference may be above 4 GiB,
/// #2028.)
fn text_arg(memory: &mut dyn GuestMemory, string: u64) -> String {
    hstring_text(memory, string)
}

fn put_hstring(ctx: &ApiContext, memory: &mut dyn GuestMemory, at: u64, text: &str) -> u64 {
    if at == 0 {
        return E_POINTER;
    }
    let string = new_hstring(ctx, memory, text);
    let _ = memory.write_ptr_at(at, u64::from(string));
    S_OK
}

/// The document object of an interface pointer (an IXmlDocument the
/// program got from here), or None.
fn document_of(ctx: &ApiContext, pointer: u32) -> Option<u32> {
    let s = ctx.shared.borrow();
    let state = s.ext.get::<State>();
    let (object, _) = state.objects.get(&pointer)?;
    (state.classes.get(object) == Some(&Class::Document)).then_some(*object)
}

/// The toast object of an interface pointer.
fn notification_of(ctx: &ApiContext, pointer: u32) -> Option<u32> {
    let s = ctx.shared.borrow();
    let state = s.ext.get::<State>();
    let (object, _) = state.objects.get(&pointer)?;
    (state.classes.get(object) == Some(&Class::Notification)).then_some(*object)
}

/// A new XmlDocument object (with `text` loaded, a template's).
fn new_document(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: Option<String>) -> u32 {
    let va = new_object(ctx, memory, Class::Document);
    let doc = text.as_deref().and_then(|t| Document::parse_str(t).ok()).unwrap_or_default();
    state(ctx, |s| s.documents.insert(va, doc));
    va
}

/// `NotificationSetting` of a notifier: for an AppUserModelID no
/// Start-menu shortcut registers, Windows answers `ERROR_NOT_FOUND`; OTW
/// keeps no shortcut's id, so every id is one.
fn setting(_app_id: &str) -> Result<u32, u64> {
    Err(NOT_FOUND)
}

/// Whether a tag or group may be set.
fn tag_ok(text: &str) -> bool {
    text.encode_utf16().count() <= TAG_MAX
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let count = if memory.ptr_size() == 8 { 4 } else { arg_count32(name)? };
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let (_, method) = face_named(name)?;
    let this = p(0);
    let Some((object, face)) = ctx.shared.borrow().ext.get::<State>().objects.get(&this).copied() else {
        return ok(E_INVALIDARG);
    };
    let class = ctx.shared.borrow().ext.get::<State>().classes.get(&object).copied()?;
    if std::env::var_os("OTW_TRACE_COM").is_some() {
        eprintln!("[toast] {face:?}.{method}");
    }
    // A 64-bit token is one argument; a 32-bit caller's two slots.
    let token_arg = |i: usize| if memory.ptr_size() == 8 { arg(i) } else { arg(i) | (arg(i + 1) << 32) };
    if dom::is_dom(face) && !matches!(method, "QueryInterface" | "AddRef" | "Release" | "GetIids" | "GetRuntimeClassName" | "GetTrustLevel") {
        return dom::call(ctx, memory, object, face, method, a, count);
    }
    match method {
        "QueryInterface" => {
            let wanted = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
            match answer(class, &wanted) {
                Some(found) => {
                    let va = interface(ctx, memory, object, found, class);
                    put_ptr(memory, arg(2), va as u64);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, arg(2), 0);
                    ok(E_NOINTERFACE)
                }
            }
        }
        "AddRef" | "Release" => ok(1),
        "GetIids" => {
            let _ = memory.write_u32_at(arg(1), 0);
            put_ptr(memory, arg(2), 0);
            ok(S_OK)
        }
        "GetRuntimeClassName" => match class.name() {
            Some(name) => ok(put_hstring(ctx, memory, arg(1), name)),
            None => {
                put_ptr(memory, arg(1), 0);
                ok(E_ILLEGAL_METHOD_CALL)
            }
        },
        "GetTrustLevel" => {
            let _ = memory.write_u32_at(arg(1), 0);
            ok(S_OK)
        }
        "ActivateInstance" => {
            if class == Class::DocumentFactory {
                let doc = new_document(ctx, memory, None);
                put_ptr(memory, arg(1), doc as u64);
                ok(S_OK)
            } else {
                put_ptr(memory, arg(1), 0);
                ok(E_NOTIMPL)
            }
        }
        // ── The manager ──
        "CreateToastNotifier" => {
            // An unpackaged program has no id Windows knows, explicit or
            // not (measured).
            put_ptr(memory, arg(1), 0);
            ok(NOT_FOUND)
        }
        "CreateToastNotifierWithId" => {
            let id = text_arg(memory, arg(1));
            if id.is_empty() {
                put_ptr(memory, arg(2), 0);
                return ok(E_INVALIDARG);
            }
            let notifier = new_object(ctx, memory, Class::Notifier);
            state(ctx, |s| s.notifiers.insert(notifier, id));
            put_ptr(memory, arg(2), notifier as u64);
            ok(S_OK)
        }
        "GetTemplateContent" => match template(p(1)) {
            Some(text) => {
                let doc = new_document(ctx, memory, Some(text));
                put_ptr(memory, arg(2), doc as u64);
                ok(S_OK)
            }
            None => {
                put_ptr(memory, arg(2), 0);
                ok(E_INVALIDARG)
            }
        },
        "get_History" => {
            let existing = ctx.shared.borrow().ext.get::<State>().classes.iter().find(|(_, c)| **c == Class::History).map(|(o, _)| *o);
            let history = existing.unwrap_or_else(|| new_object(ctx, memory, Class::History));
            put_ptr(memory, arg(1), history as u64);
            ok(S_OK)
        }
        // ── The history ──
        "Remove" | "RemoveGroup" | "RemoveGroupedTag" | "Clear" => ok(NOT_FOUND),
        "RemoveGroupWithId" | "RemoveGroupedTagWithId" | "ClearWithId" => {
            let (tag, group, id) = match method {
                "RemoveGroupWithId" => (None, Some(text_arg(memory, arg(1))), text_arg(memory, arg(2))),
                "RemoveGroupedTagWithId" => (Some(text_arg(memory, arg(1))), Some(text_arg(memory, arg(2))), text_arg(memory, arg(3))),
                _ => (None, None, text_arg(memory, arg(1))),
            };
            // An empty id, tag or group: E_INVALIDARG (measured for the
            // group of RemoveGroupedTagWithId).
            if id.is_empty() || tag.as_deref() == Some("") || group.as_deref() == Some("") {
                return ok(E_INVALIDARG);
            }
            ctx.shared.borrow_mut().gui.toast_request(Request::Remove { app_id: id, tag, group });
            ok(S_OK)
        }
        // ── The notifier ──
        "Show" | "Hide" => {
            let Some(toast) = notification_of(ctx, p(1)) else { return ok(E_INVALIDARG) };
            let app_id = ctx.shared.borrow().ext.get::<State>().notifiers.get(&object).cloned().unwrap_or_default();
            ok(if method == "Show" { show(ctx, memory, toast, &app_id) } else { hide(ctx, toast) })
        }
        "get_Setting" => {
            let app_id = ctx.shared.borrow().ext.get::<State>().notifiers.get(&object).cloned().unwrap_or_default();
            match setting(&app_id) {
            Ok(value) => {
                let _ = memory.write_u32_at(arg(1), value);
                ok(S_OK)
            }
            Err(error) => {
                let _ = memory.write_u32_at(arg(1), 0);
                ok(error)
            }
            }
        }
        // ── The schedule (#1016) ──
        "AddToSchedule" | "RemoveFromSchedule" => {
            let scheduled = {
                let s = ctx.shared.borrow();
                let state = s.ext.get::<State>();
                state.objects.get(&p(1)).map(|o| o.0).filter(|o| state.scheduled.contains_key(o))
            };
            let Some(scheduled) = scheduled else { return ok(E_INVALIDARG) };
            state(ctx, |s| {
                let list = s.schedules.entry(object).or_default();
                if method == "AddToSchedule" {
                    list.push(scheduled);
                } else {
                    list.retain(|&t| t != scheduled);
                }
            });
            ok(S_OK)
        }
        "GetScheduledToastNotifications" => {
            let list = ctx.shared.borrow().ext.get::<State>().schedules.get(&object).cloned().unwrap_or_default();
            let view = new_object(ctx, memory, Class::ScheduledList);
            state(ctx, |s| s.scheduled_lists.insert(view, list));
            put_ptr(memory, arg(1), view as u64);
            ok(S_OK)
        }
        "CreateScheduledToastNotification" => {
            // A DateTime: one argument, or a 32-bit caller's two slots.
            let (when, out) = if memory.ptr_size() == 8 { (arg(2) as i64, arg(3)) } else { ((arg(2) | (arg(3) << 32)) as i64, arg(4)) };
            let doc = document_of(ctx, p(1));
            // Due in the past: E_INVALIDARG (measured).
            let (Some(doc), false) = (doc, is_past(when, crate::win32::clock::now_us())) else {
                put_ptr(memory, out, 0);
                return ok(E_INVALIDARG);
            };
            let toast = new_object(ctx, memory, Class::Scheduled);
            state(ctx, |s| {
                s.notifications.insert(toast, Notification { document: doc, ..Notification::default() });
                s.scheduled.insert(toast, (when, String::new()));
            });
            put_ptr(memory, out, toast as u64);
            ok(S_OK)
        }
        "CreateScheduledToastNotificationRecurring" => {
            let out = arg(if memory.ptr_size() == 8 { 5 } else { 7 });
            put_ptr(memory, out, 0);
            ok(E_NOTIMPL)
        }
        "get_DeliveryTime" => {
            let when = ctx.shared.borrow().ext.get::<State>().scheduled.get(&object).map_or(0, |s| s.0);
            let _ = memory.write_bytes_at(arg(1), &when.to_le_bytes());
            ok(S_OK)
        }
        "get_SnoozeInterval" => {
            put_ptr(memory, arg(1), 0);
            ok(S_OK)
        }
        "get_MaximumSnoozeCount" => {
            let _ = memory.write_u32_at(arg(1), 0);
            ok(S_OK)
        }
        "put_Id" => {
            let id = text_arg(memory, arg(1));
            state(ctx, |s| s.scheduled.get_mut(&object).map(|t| t.1 = id));
            ok(S_OK)
        }
        "get_Id" => {
            let id = ctx.shared.borrow().ext.get::<State>().scheduled.get(&object).map(|t| t.1.clone()).unwrap_or_default();
            ok(put_hstring(ctx, memory, arg(1), &id))
        }
        "GetAt" | "get_Size" | "IndexOf" | "GetMany" => {
            let list = ctx.shared.borrow().ext.get::<State>().scheduled_lists.get(&object).cloned().unwrap_or_default();
            match method {
                "get_Size" => {
                    let _ = memory.write_u32_at(arg(1), list.len() as u32);
                    ok(S_OK)
                }
                "GetAt" => match list.get(p(1) as usize) {
                    Some(&t) => {
                        put_ptr(memory, arg(2), t as u64);
                        ok(S_OK)
                    }
                    None => {
                        put_ptr(memory, arg(2), 0);
                        ok(dom::E_BOUNDS)
                    }
                },
                "IndexOf" => {
                    let wanted = ctx.shared.borrow().ext.get::<State>().objects.get(&p(1)).map(|o| o.0);
                    let at = list.iter().position(|&t| Some(t) == wanted);
                    let _ = memory.write_u32_at(arg(2), at.unwrap_or(0) as u32);
                    let _ = memory.write_bytes_at(arg(3), &[u8::from(at.is_some())]);
                    ok(S_OK)
                }
                _ => {
                    let start = (p(1) as usize).min(list.len());
                    let taken = (list.len() - start).min(p(2) as usize);
                    let size = u64::from(memory.ptr_size());
                    for (i, &t) in list[start..start + taken].iter().enumerate() {
                        let _ = memory.write_ptr_at(arg(3) + size * i as u64, t as u64);
                    }
                    let _ = memory.write_u32_at(arg(4), taken as u32);
                    ok(S_OK)
                }
            }
        }
        // ── The toast factory ──
        "CreateToastNotification" => {
            let Some(doc) = document_of(ctx, p(1)) else {
                put_ptr(memory, arg(2), 0);
                return ok(E_INVALIDARG);
            };
            let toast = new_object(ctx, memory, Class::Notification);
            state(ctx, |s| s.notifications.insert(toast, Notification { document: doc, ..Notification::default() }));
            put_ptr(memory, arg(2), toast as u64);
            ok(S_OK)
        }
        // ── A toast ──
        "get_Content" => {
            let doc = ctx.shared.borrow().ext.get::<State>().notifications.get(&object).map_or(0, |n| n.document);
            put_ptr(memory, arg(1), doc as u64);
            ok(S_OK)
        }
        "put_ExpirationTime" => {
            hold(memory, arg(1), 1);
            let old = state(ctx, |s| s.notifications.get_mut(&object).map(|n| core::mem::replace(&mut n.expires, arg(1)))).unwrap_or(0);
            hold(memory, old, 2);
            ok(S_OK)
        }
        "get_ExpirationTime" => {
            let expires = ctx.shared.borrow().ext.get::<State>().notifications.get(&object).map_or(0, |n| n.expires);
            hold(memory, expires, 1);
            put_ptr(memory, arg(1), expires);
            ok(S_OK)
        }
        "add_Dismissed" | "add_Activated" | "add_Failed" => {
            if arg(1) == 0 {
                return ok(E_INVALIDARG);
            }
            let which = match method {
                "add_Dismissed" => Which::Dismissed,
                "add_Activated" => Which::Activated,
                _ => Which::Failed,
            };
            hold(memory, arg(1), 1);
            let token = state(ctx, |s| {
                s.next_token += 1;
                let token = s.next_token;
                if let Some(n) = s.notifications.get_mut(&object) {
                    n.handlers.push((token, which, arg(1)));
                }
                token
            });
            let _ = memory.write_bytes_at(arg(2), &token.to_le_bytes());
            ok(S_OK)
        }
        "remove_Dismissed" | "remove_Activated" | "remove_Failed" => {
            let token = token_arg(1);
            let handler = state(ctx, |s| {
                let n = s.notifications.get_mut(&object)?;
                let at = n.handlers.iter().position(|h| h.0 == token)?;
                Some(n.handlers.remove(at).2)
            });
            if let Some(handler) = handler {
                hold(memory, handler, 2);
            }
            ok(S_OK)
        }
        "put_Tag" | "put_Group" => {
            let text = text_arg(memory, arg(1));
            if !tag_ok(&text) {
                return ok(TAG_TOO_LONG);
            }
            state(ctx, |s| {
                if let Some(n) = s.notifications.get_mut(&object) {
                    if method == "put_Tag" {
                        n.tag = text;
                    } else {
                        n.group = text;
                    }
                }
            });
            ok(S_OK)
        }
        "get_Tag" | "get_Group" => {
            let text = ctx.shared.borrow().ext.get::<State>().notifications.get(&object).map(|n| if method == "get_Tag" { n.tag.clone() } else { n.group.clone() }).unwrap_or_default();
            ok(put_hstring(ctx, memory, arg(1), &text))
        }
        "put_SuppressPopup" => {
            state(ctx, |s| s.notifications.get_mut(&object).map(|n| n.suppress = arg(1) & 0xFF != 0));
            ok(S_OK)
        }
        "get_SuppressPopup" => {
            let on = ctx.shared.borrow().ext.get::<State>().notifications.get(&object).is_some_and(|n| n.suppress);
            let _ = memory.write_bytes_at(arg(1), &[u8::from(on)]);
            ok(S_OK)
        }
        // ── A document ──
        "LoadXml" | "LoadXmlWithSettings" => {
            let text = text_arg(memory, arg(1));
            match load_xml(&text) {
                Ok(doc) => {
                    // A new tree: the old one's nodes are no longer its.
                    state(ctx, |s| {
                        s.documents.insert(object, doc);
                        s.nodes.retain(|_, n| n.0 != object);
                        s.node_objects.retain(|k, _| k.0 != object);
                    });
                    ok(S_OK)
                }
                Err(error) => ok(error),
            }
        }
        // ── An event's arguments ──
        "get_Arguments" => {
            let text = ctx.shared.borrow().ext.get::<State>().args.get(&object).map(|a| a.0.clone()).unwrap_or_default();
            ok(put_hstring(ctx, memory, arg(1), &text))
        }
        "get_Reason" | "get_ErrorCode" => {
            let value = ctx.shared.borrow().ext.get::<State>().args.get(&object).map_or(0, |a| a.1);
            let _ = memory.write_u32_at(arg(1), value);
            ok(S_OK)
        }
        // SaveToFileAsync: its operation's place is left null.
        _ => {
            if method == "SaveToFileAsync" {
                put_ptr(memory, arg(2), 0);
            }
            ok(E_NOTIMPL)
        }
    }
}

/// `Show` of toast `object` by a notifier of `app_id`.
fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, app_id: &str) -> u64 {
    let Some(n) = ctx.shared.borrow().ext.get::<State>().notifications.get(&object).cloned() else { return E_INVALIDARG };
    if n.posted != Posted::New {
        return ALREADY_POSTED;
    }
    state(ctx, |s| s.notifications.get_mut(&object).map(|n| n.posted = Posted::Shown));
    // Expired: shown as done, and nothing shows (measured); ahead: it
    // goes then.
    let expires = if n.expires != 0 { expiry(ctx, memory, n.expires) } else { None };
    if expires.is_some_and(|when| is_past(when, crate::win32::clock::now_us())) {
        return S_OK;
    }
    let toast = {
        let s = ctx.shared.borrow();
        let doc = s.ext.get::<State>().documents.get(&n.document);
        doc.and_then(|d| toast_of(d, object, app_id))
    };
    // Not a toast's document: nothing shows (and nothing is heard).
    if let Some(mut toast) = toast {
        toast.tag = n.tag;
        toast.group = n.group;
        toast.suppress_popup = n.suppress;
        toast.expires_us = expires.map_or(0, unix_us);
        ctx.shared.borrow_mut().gui.toast_request(Request::Show(toast));
    }
    S_OK
}

/// The scheduled toasts due by `now_us` (Unix microseconds): shown, as
/// their notifiers would, and off the schedule (measured: in the history
/// after their time, the schedule empty).
pub fn deliver_scheduled(ctx: &ApiContext, memory: &mut dyn GuestMemory, now_us: i64) {
    let due: Vec<(u32, u32)> = {
        let s = ctx.shared.borrow();
        let state = s.ext.get::<State>();
        if state.schedules.values().all(Vec::is_empty) {
            return;
        }
        state
            .schedules
            .iter()
            .flat_map(|(&notifier, list)| list.iter().filter(|t| state.scheduled.get(*t).is_some_and(|d| is_past(d.0, now_us + 1))).map(move |&t| (notifier, t)))
            .collect()
    };
    for (notifier, toast) in due {
        state(ctx, |s| s.schedules.get_mut(&notifier).map(|l| l.retain(|&t| t != toast)));
        let app_id = ctx.shared.borrow().ext.get::<State>().notifiers.get(&notifier).cloned().unwrap_or_default();
        // A toast added twice shows once.
        show(ctx, memory, toast, &app_id);
    }
}

/// FILETIME's count (100 ns since 1601) at Unix time 0.
const UNIX_EPOCH: i64 = 116_444_736_000_000_000;

/// The DateTime (FILETIME's count) an `IReference<DateTime>` holds (the
/// program's: its `get_Value` is the seventh method).
fn expiry(ctx: &ApiContext, memory: &mut dyn GuestMemory, reference: u64) -> Option<i64> {
    let get_value = guest_method(memory, reference, 6);
    let scratch = ctx.shared.borrow_mut().heap.alloc(8)?;
    let _ = memory.write_u64(scratch, 0);
    let read = get_value != 0 && memory.call_guest_at(get_value, &[reference, u64::from(scratch)]).is_some_and(|hr| hr as u32 == 0);
    let when = memory.read_u64(scratch).unwrap_or(0) as i64;
    ctx.shared.borrow_mut().heap.free(scratch);
    read.then_some(when)
}

/// A DateTime (FILETIME's count) as Unix microseconds.
pub fn unix_us(when: i64) -> i64 {
    when.saturating_sub(UNIX_EPOCH) / 10
}

/// Whether a DateTime (FILETIME's count) is before `now_us` (Unix
/// microseconds).
pub fn is_past(when: i64, now_us: i64) -> bool {
    when < now_us.saturating_mul(10).saturating_add(UNIX_EPOCH)
}

/// `Hide` of toast `object`: gone from the screen and the list, and its
/// program hears `Dismissed` (`ApplicationHidden`).
fn hide(ctx: &ApiContext, object: u32) -> u64 {
    let Some(posted) = ctx.shared.borrow().ext.get::<State>().notifications.get(&object).map(|n| n.posted) else { return E_INVALIDARG };
    match posted {
        Posted::New => NOT_POSTED,
        Posted::Gone => ALREADY_HIDDEN,
        Posted::Shown => {
            state(ctx, |s| s.notifications.get_mut(&object).map(|n| n.posted = Posted::Gone));
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.toast_request(Request::Hide(object));
            shared.gui.toast_event(Event::Dismissed(object, toasts::APPLICATION_HIDDEN));
            S_OK
        }
    }
}

/// The handlers to call for `event` (each `Invoke(handler, sender,
/// args)`), its arguments object made.
fn calls_for(ctx: &ApiContext, memory: &mut dyn GuestMemory, event: &Event) -> Vec<[u64; 3]> {
    let key = event.key();
    let Some(n) = ctx.shared.borrow().ext.get::<State>().notifications.get(&key).cloned() else { return Vec::new() };
    let (which, class, value) = match event {
        Event::Activated(_, arguments) => (Which::Activated, Class::Activated, (arguments.clone(), 0)),
        Event::Dismissed(_, reason) => (Which::Dismissed, Class::Dismissed, (String::new(), *reason)),
        Event::Failed(_, error) => (Which::Failed, Class::Failed, (String::new(), *error)),
    };
    let handlers: Vec<u64> = n.handlers.iter().filter(|h| h.1 == which).map(|h| h.2).collect();
    if handlers.is_empty() {
        return Vec::new();
    }
    let args = new_object(ctx, memory, class);
    state(ctx, |s| s.args.insert(args, value));
    handlers.into_iter().map(|h| [h, u64::from(key), u64::from(args)]).collect()
}

/// Each step of the process (the leaf's poll): what became of its toasts
/// is heard, each handler called on a thread of its own.
pub fn poll(ctx: &ApiContext, memory: &mut dyn GuestMemory) {
    deliver_scheduled(ctx, memory, crate::win32::clock::now_us());
    if !ctx.shared.borrow().gui.has_toast_events() {
        return;
    }
    let events = ctx.shared.borrow_mut().gui.take_toast_events();
    for event in events {
        for call in calls_for(ctx, memory, &event) {
            // ITypedEventHandler::Invoke: the fourth method.
            let invoke = guest_method(memory, call[0], 3);
            if invoke != 0 {
                crate::win32::workers::submit_call(ctx, memory, invoke, &call);
            }
        }
    }
}

mod dom;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod high_tests;
