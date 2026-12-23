//! MSXML's DOM (`Msxml2.DOMDocument`, `CLSID_DOMDocument`): documents
//! loaded from files or strings, their nodes, node lists and attribute
//! maps, and parse errors, as COM objects over the trees in [`xml`].
//!
//! Each object is a vtable pointer in guest memory; the host keeps what it
//! stands for (a document, or a node of one), keyed by its address. Node
//! objects are made as programs ask for nodes, several per node if they
//! ask again, as MSXML's are; a document lives while any of its objects
//! does. The vtables are MSXML's interface layouts: `IXMLDOMNode`'s
//! methods after `IDispatch`, then the node type's own (`IXMLDOMDocument2`,
//! `IXMLDOMElement`, `IXMLDOMAttribute`, `IXMLDOMCharacterData`, ...).
//! `IDispatch` itself is not offered (no type library).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{
    nt6::typeinfo::write_ptr,
    unicode,
    xml::{Document, Kind, ParseError},
    ApiContext, ApiOutcome, GuestMemory,
};

const S_OK: u32 = 0;
const S_FALSE: u32 = 1;
const E_NOTIMPL: u32 = 0x8000_4001;
const E_NOINTERFACE: u32 = 0x8000_4002;
const E_POINTER: u32 = 0x8000_4003;
const E_FAIL: u32 = 0x8000_4005;
const E_INVALIDARG: u32 = 0x8007_0057;
/// The error code of a document that did not parse (XML_E_* family).
const XML_E_PARSE: u32 = 0xC00C_E500;

const VT_NULL: u16 = 1;
const VT_I4: u16 = 3;
const VT_BSTR: u16 = 8;
const VT_BOOL: u16 = 11;
const VT_I2: u16 = 2;
const VT_UI4: u16 = 19;
const VT_INT: u16 = 22;
const VT_UINT: u16 = 23;
const VT_UI1: u16 = 17;
const VT_ARRAY: u16 = 0x2000;
const VARIANT_TRUE: u16 = 0xFFFF;

/// `{2933BF90-7B36-11D2-B20E-00C04F983E60}`: DOMDocument (MSXML 2 and 3).
pub const CLSID_DOMDOCUMENT: [u8; 16] = msxml_guid(0x2933_BF90);
/// DOMDocument30, DOMDocument40, DOMDocument60, FreeThreadedDOMDocument.
pub const OTHER_CLSIDS: [&str; 5] = [
    "{F5078F32-C551-11D3-89B9-0000F81FE221}",
    "{88D969C0-F192-11D4-A65F-0040963251E5}",
    "{88D96A05-F192-11D4-A65F-0040963251E5}",
    "{F6D90F11-9C73-11D3-B32E-00C04F990BB4}",
    "{2933BF91-7B36-11D2-B20E-00C04F983E60}",
];
/// ProgIDs MSXML registers for its documents.
pub const PROGIDS: [&str; 8] = [
    "Msxml2.DOMDocument",
    "Msxml2.DOMDocument.3.0",
    "Msxml2.DOMDocument.4.0",
    "Msxml2.DOMDocument.6.0",
    "Msxml2.FreeThreadedDOMDocument",
    "MSXML.DOMDocument",
    "Microsoft.XMLDOM",
    "MSXML2.DOMDocument",
];

/// The XMLDOM interfaces' GUIDs: `{2933BFxx-7B36-11D2-B20E-00C04F983E60}`.
const fn msxml_guid(first: u32) -> [u8; 16] {
    let b = first.to_le_bytes();
    [b[0], b[1], b[2], b[3], 0x36, 0x7B, 0xD2, 0x11, 0xB2, 0x0E, 0x00, 0xC0, 0x4F, 0x98, 0x3E, 0x60]
}

const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
const IID_IDISPATCH: [u8; 16] = [0, 4, 2, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46];
/// IXMLDOMParseError `{3EFAA426-272F-11D2-836F-0000F87A7782}`.
const IID_PARSE_ERROR: [u8; 16] = [0x26, 0xA4, 0xFA, 0x3E, 0x2F, 0x27, 0xD2, 0x11, 0x83, 0x6F, 0x00, 0x00, 0xF8, 0x7A, 0x77, 0x82];

/// IUnknown and IDispatch, first in every vtable.
const BASE: [&str; 7] = [
    "Xml_QueryInterface",
    "Xml_AddRef",
    "Xml_Release",
    "Xml_GetTypeInfoCount",
    "Xml_GetTypeInfo",
    "Xml_GetIDsOfNames",
    "Xml_Invoke",
];

const NODE: [&str; 36] = [
    "XmlNode_get_nodeName",
    "XmlNode_get_nodeValue",
    "XmlNode_put_nodeValue",
    "XmlNode_get_nodeType",
    "XmlNode_get_parentNode",
    "XmlNode_get_childNodes",
    "XmlNode_get_firstChild",
    "XmlNode_get_lastChild",
    "XmlNode_get_previousSibling",
    "XmlNode_get_nextSibling",
    "XmlNode_get_attributes",
    "XmlNode_insertBefore",
    "XmlNode_replaceChild",
    "XmlNode_removeChild",
    "XmlNode_appendChild",
    "XmlNode_hasChildNodes",
    "XmlNode_get_ownerDocument",
    "XmlNode_cloneNode",
    "XmlNode_get_nodeTypeString",
    "XmlNode_get_text",
    "XmlNode_put_text",
    "XmlNode_get_specified",
    "XmlNode_get_definition",
    "XmlNode_get_nodeTypedValue",
    "XmlNode_put_nodeTypedValue",
    "XmlNode_get_dataType",
    "XmlNode_put_dataType",
    "XmlNode_get_xml",
    "XmlNode_transformNode",
    "XmlNode_selectNodes",
    "XmlNode_selectSingleNode",
    "XmlNode_get_parsed",
    "XmlNode_get_namespaceURI",
    "XmlNode_get_prefix",
    "XmlNode_get_baseName",
    "XmlNode_transformNodeToObject",
];

/// IXMLDOMDocument's own methods, then IXMLDOMDocument2's.
const DOCUMENT: [&str; 39] = [
    "XmlDoc_get_doctype",
    "XmlDoc_get_implementation",
    "XmlDoc_get_documentElement",
    "XmlDoc_putref_documentElement",
    "XmlDoc_createElement",
    "XmlDoc_createDocumentFragment",
    "XmlDoc_createTextNode",
    "XmlDoc_createComment",
    "XmlDoc_createCDATASection",
    "XmlDoc_createProcessingInstruction",
    "XmlDoc_createAttribute",
    "XmlDoc_createEntityReference",
    "XmlDoc_getElementsByTagName",
    "XmlDoc_createNode",
    "XmlDoc_nodeFromID",
    "XmlDoc_load",
    "XmlDoc_get_readyState",
    "XmlDoc_get_parseError",
    "XmlDoc_get_url",
    "XmlDoc_get_async",
    "XmlDoc_put_async",
    "XmlDoc_abort",
    "XmlDoc_loadXML",
    "XmlDoc_save",
    "XmlDoc_get_validateOnParse",
    "XmlDoc_put_validateOnParse",
    "XmlDoc_get_resolveExternals",
    "XmlDoc_put_resolveExternals",
    "XmlDoc_get_preserveWhiteSpace",
    "XmlDoc_put_preserveWhiteSpace",
    "XmlDoc_put_onreadystatechange",
    "XmlDoc_put_ondataavailable",
    "XmlDoc_put_ontransformnode",
    "XmlDoc_get_namespaces",
    "XmlDoc_get_schemas",
    "XmlDoc_putref_schemas",
    "XmlDoc_validate",
    "XmlDoc_setProperty",
    "XmlDoc_getProperty",
];

const ELEMENT: [&str; 9] = [
    "XmlElem_get_tagName",
    "XmlElem_getAttribute",
    "XmlElem_setAttribute",
    "XmlElem_removeAttribute",
    "XmlElem_getAttributeNode",
    "XmlElem_setAttributeNode",
    "XmlElem_removeAttributeNode",
    "XmlElem_getElementsByTagName",
    "XmlElem_normalize",
];

const ATTRIBUTE: [&str; 3] = ["XmlAttr_get_name", "XmlAttr_get_value", "XmlAttr_put_value"];

/// IXMLDOMCharacterData (text, CDATA, comments), with IXMLDOMText's
/// splitText last.
const CHARACTERS: [&str; 9] = [
    "XmlChars_get_data",
    "XmlChars_put_data",
    "XmlChars_get_length",
    "XmlChars_substringData",
    "XmlChars_appendData",
    "XmlChars_insertData",
    "XmlChars_deleteData",
    "XmlChars_replaceData",
    "XmlChars_splitText",
];

const PI: [&str; 3] = ["XmlPi_get_target", "XmlPi_get_data", "XmlPi_put_data"];

const LIST: [&str; 5] = ["XmlList_get_item", "XmlList_get_length", "XmlList_nextNode", "XmlList_reset", "XmlList_get__newEnum"];

const MAP: [&str; 10] = [
    "XmlMap_getNamedItem",
    "XmlMap_setNamedItem",
    "XmlMap_removeNamedItem",
    "XmlMap_get_item",
    "XmlMap_get_length",
    "XmlMap_getQualifiedItem",
    "XmlMap_removeQualifiedItem",
    "XmlMap_nextNode",
    "XmlMap_reset",
    "XmlMap_get__newEnum",
];

const ERROR: [&str; 7] = [
    "XmlErr_get_errorCode",
    "XmlErr_get_url",
    "XmlErr_get_reason",
    "XmlErr_get_srcText",
    "XmlErr_get_line",
    "XmlErr_get_linepos",
    "XmlErr_get_filepos",
];

/// Every method, for the OLE32 thunk table.
pub fn methods() -> impl Iterator<Item = &'static &'static str> {
    BASE.iter()
        .chain(NODE.iter())
        .chain(DOCUMENT.iter())
        .chain(ELEMENT.iter())
        .chain(ATTRIBUTE.iter())
        .chain(CHARACTERS.iter())
        .chain(PI.iter())
        .chain(LIST.iter())
        .chain(MAP.iter())
        .chain(ERROR.iter())
}

/// Arguments of each method, `this` included.
pub fn arg_count(name: &str) -> Option<usize> {
    let (interface, method) = name.split_once('_')?;
    if !interface.starts_with("Xml") || !methods().any(|m| *m == name) {
        return None;
    }
    Some(match method {
        "AddRef" | "Release" | "abort" | "normalize" | "reset" => 1,
        "GetTypeInfoCount" | "get_nodeName" | "get_nodeType" | "get_parentNode" | "get_childNodes" | "get_firstChild"
        | "get_lastChild" | "get_previousSibling" | "get_nextSibling" | "get_attributes" | "hasChildNodes"
        | "get_ownerDocument" | "get_nodeTypeString" | "get_text" | "put_text" | "get_specified" | "get_definition"
        | "get_dataType" | "put_dataType" | "get_xml" | "get_parsed" | "get_namespaceURI" | "get_prefix"
        | "get_baseName" | "get_doctype" | "get_implementation" | "get_documentElement" | "putref_documentElement"
        | "get_readyState" | "get_parseError" | "get_url" | "get_async" | "put_async" | "get_validateOnParse"
        | "put_validateOnParse" | "get_resolveExternals" | "put_resolveExternals" | "get_preserveWhiteSpace"
        | "put_preserveWhiteSpace"
        | "get_namespaces" | "get_schemas" | "get_tagName" | "removeAttribute" | "get_name" | "get_data"
        | "put_data" | "get_length" | "get_target" | "get_value" | "nextNode" | "get__newEnum"
        | "get_errorCode" | "get_reason" | "get_srcText" | "get_line" | "get_linepos" | "get_filepos"
        | "validate" => 2,
        "QueryInterface" | "removeChild" | "appendChild" | "cloneNode" | "transformNode" | "selectNodes"
        | "selectSingleNode" | "createElement" | "createDocumentFragment" | "createTextNode" | "createComment"
        | "createCDATASection" | "createAttribute" | "createEntityReference" | "getElementsByTagName" | "nodeFromID"
        | "loadXML" | "getAttribute" | "setAttribute" | "getAttributeNode" | "setAttributeNode"
        | "removeAttributeNode" | "appendData" | "splitText" | "get_item" | "getNamedItem" | "setNamedItem"
        | "removeNamedItem" | "setProperty" | "getProperty" | "transformNodeToObject"
        | "get_nodeValue" | "put_nodeValue" | "get_nodeTypedValue" | "put_nodeTypedValue" | "putref_schemas" => match method {
            "get_nodeValue" | "get_nodeTypedValue" => 2,
            // VARIANTs are passed by value: 16 bytes (four slots).
            "put_nodeValue" | "put_nodeTypedValue" | "putref_schemas" => 5,
            "setAttribute" | "setProperty" => 6,
            "transformNodeToObject" => 6,
            _ => 3,
        },
        // (VARIANT): an attribute's value, the document's event sinks.
        "put_value" | "put_onreadystatechange" | "put_ondataavailable" | "put_ontransformnode" => 5,
        "insertData" | "deleteData" => 3,
        "GetTypeInfo" | "replaceChild" | "createProcessingInstruction" | "substringData" | "replaceData"
        | "getQualifiedItem" | "removeQualifiedItem" => 4,
        // (VARIANT source, &success)
        "load" => 6,
        "save" => 5,
        // (new child, VARIANT reference child, &result)
        "insertBefore" => 7,
        // (VARIANT type, name, namespace, &node)
        "createNode" => 8,
        "GetIDsOfNames" => 6,
        "Invoke" => 9,
        _ => return None,
    })
}

/// What a guest object stands for.
#[derive(Clone, Debug)]
enum Target {
    Node(usize),
    /// A node list: its nodes and the next one `nextNode` gives.
    List(Vec<usize>, usize),
    /// An element's attributes.
    Map(usize, usize),
    Error,
}

#[derive(Clone, Debug)]
struct Object {
    doc: u32,
    target: Target,
    refs: u32,
}

#[derive(Debug)]
struct Doc {
    tree: Document,
    error: Option<ParseError>,
    url: String,
    preserve_space: bool,
    /// Objects of the document alive.
    objects: u32,
}

#[derive(Debug, Default)]
pub struct XmlState {
    docs: HashMap<u32, Doc>,
    objects: HashMap<u32, Object>,
    /// Vtables, made once per interface layout.
    vtables: HashMap<&'static str, u32>,
    next_doc: u32,
}

fn vtable_names(layout: &str) -> Vec<&'static str> {
    let mut names: Vec<&'static str> = BASE.to_vec();
    match layout {
        "list" => names.extend(LIST),
        "map" => names.extend(MAP),
        "error" => names.extend(ERROR),
        _ => {
            names.extend(NODE);
            names.extend(match layout {
                "document" => &DOCUMENT[..],
                "element" => &ELEMENT[..],
                "attribute" => &ATTRIBUTE[..],
                "characters" => &CHARACTERS[..],
                "pi" => &PI[..],
                _ => &[][..],
            });
        }
    }
    names
}

fn layout_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Document => "document",
        Kind::Element => "element",
        Kind::Attribute => "attribute",
        Kind::Text | Kind::CData | Kind::Comment => "characters",
        Kind::Pi => "pi",
    }
}

/// A new guest object for `target` of document `doc`.
fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, target: Target) -> u32 {
    let layout = match &target {
        Target::Node(node) => {
            let kind = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).map(|d| d.tree.nodes[*node].kind).unwrap_or(Kind::Element);
            layout_of(kind)
        }
        Target::List(..) => "list",
        Target::Map(..) => "map",
        Target::Error => "error",
    };
    let size = memory.ptr_size();
    let object = ctx.shared.borrow_mut().heap.alloc(size).unwrap_or(0);
    if object == 0 {
        return 0;
    }
    let cached = ctx.shared.borrow().ext.get::<XmlState>().vtables.get(layout).copied();
    match cached {
        Some(table) => {
            let _ = memory.write_ptr(object, u64::from(table));
        }
        None => {
            crate::win32::set_vtable(ctx, memory, object, &vtable_names(layout));
            let table = memory.read_ptr(object).unwrap_or(0) as u32;
            ctx.shared.borrow_mut().ext.get_mut::<XmlState>().vtables.insert(layout, table);
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    if let Some(entry) = shared.ext.get_mut::<XmlState>().docs.get_mut(&doc) {
        entry.objects += 1;
    }
    shared.ext.get_mut::<XmlState>().objects.insert(object, Object { doc, target, refs: 1 });
    object
}

fn new_document(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let doc = {
        let mut shared = ctx.shared.borrow_mut();
        shared.ext.get_mut::<XmlState>().next_doc += 1;
        let id = shared.ext.get_mut::<XmlState>().next_doc;
        shared.ext.get_mut::<XmlState>().docs.insert(
            id,
            Doc { tree: Document::new(), error: None, url: String::new(), preserve_space: false, objects: 0 },
        );
        id
    };
    new_object(ctx, memory, doc, Target::Node(0))
}

/// CoCreateInstance of a DOMDocument class.
pub fn create(ctx: &ApiContext, memory: &mut dyn GuestMemory, iid: &[u8], out: u32) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let _ = memory.write_ptr(out, 0);
    let object = new_document(ctx, memory);
    if object == 0 {
        return 0x8007_000E; // E_OUTOFMEMORY
    }
    let status = query_interface(ctx, memory, object, iid, u64::from(out));
    release(ctx, object);
    status
}

/// Whether a CLSID is one of MSXML's document classes.
pub fn is_document_class(clsid: &[u8]) -> bool {
    clsid == CLSID_DOMDOCUMENT
        || OTHER_CLSIDS.iter().any(|text| crate::win32::shell::parse_guid(text).is_some_and(|g| g == clsid))
}

/// The class of a ProgID MSXML registers.
pub fn class_of_progid(progid: &str) -> Option<[u8; 16]> {
    PROGIDS.iter().any(|p| p.eq_ignore_ascii_case(progid)).then_some(CLSID_DOMDOCUMENT)
}

fn release(ctx: &ApiContext, object: u32) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let Some(entry) = shared.ext.get_mut::<XmlState>().objects.get_mut(&object) else {
        return 0;
    };
    entry.refs = entry.refs.saturating_sub(1);
    let left = entry.refs;
    if left == 0 {
        let doc = entry.doc;
        shared.ext.get_mut::<XmlState>().objects.remove(&object);
        shared.heap.free(object);
        let gone = shared.ext.get_mut::<XmlState>().docs.get_mut(&doc).is_some_and(|d| {
            d.objects -= 1;
            d.objects == 0
        });
        if gone {
            shared.ext.get_mut::<XmlState>().docs.remove(&doc);
        }
    }
    left
}

/// `out` the program's whole address (#1689).
fn query_interface(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, iid: &[u8], out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    write_ptr(memory, out, 0);
    let Some(entry) = ctx.shared.borrow().ext.get::<XmlState>().objects.get(&object).cloned() else {
        return E_FAIL;
    };
    let kind = match entry.target {
        Target::Node(node) => ctx.shared.borrow().ext.get::<XmlState>().docs.get(&entry.doc).map(|d| d.tree.nodes[node].kind),
        _ => None,
    };
    let node_iid = |n: u32| iid == msxml_guid(n);
    let fits = iid == IID_IUNKNOWN
        || iid == IID_IDISPATCH
        || match (&entry.target, kind) {
            (Target::List(..), _) => node_iid(0x2933_BF82),
            (Target::Map(..), _) => node_iid(0x2933_BF83),
            (Target::Error, _) => iid == IID_PARSE_ERROR,
            (Target::Node(_), Some(kind)) => {
                node_iid(0x2933_BF80)
                    || match kind {
                        // IXMLDOMDocument, 2 and 3.
                        Kind::Document => node_iid(0x2933_BF81) || node_iid(0x2933_BF95) || node_iid(0x2933_BF96),
                        Kind::Element => node_iid(0x2933_BF86),
                        Kind::Attribute => node_iid(0x2933_BF85),
                        Kind::Text => node_iid(0x2933_BF84) || node_iid(0x2933_BF87),
                        Kind::Comment => node_iid(0x2933_BF84) || node_iid(0x2933_BF88),
                        Kind::CData => node_iid(0x2933_BF84) || node_iid(0x2933_BF87) || node_iid(0x2933_BF8A),
                        Kind::Pi => node_iid(0x2933_BF89),
                    }
            }
            _ => false,
        };
    if !fits {
        return E_NOINTERFACE;
    }
    if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().objects.get_mut(&object) {
        entry.refs += 1;
    }
    write_ptr(memory, out, u64::from(object));
    S_OK
}

/// A BSTR holding `text` (in the process heap, as SysAllocString makes
/// them).
fn bstr(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let block = ctx.shared.borrow_mut().heap.alloc(units.len() as u32 + 6).unwrap_or(0);
    if block == 0 {
        return 0;
    }
    let _ = memory.write_u32(block, units.len() as u32);
    let _ = memory.write_bytes(block + 4, &units);
    let _ = memory.write_bytes(block + 4 + units.len() as u32, &[0, 0]);
    block + 4
}

/// A string of the program's (a BSTR) at its whole address: a 64-bit
/// program's may be above 4 GiB (#1689).
fn read_text(memory: &mut dyn GuestMemory, va: u64) -> String {
    match u32::try_from(va) {
        Ok(0) => String::new(),
        Ok(low) => String::from_utf16_lossy(&unicode::read_wstr(memory, low)),
        Err(_) => {
            // (As long as it is: a document given to loadXML is.)
            let mut units = Vec::new();
            'read: while units.len() < 1 << 26 {
                let Some(chunk) = memory.read_bytes_at(va + 2 * units.len() as u64, 256).filter(|b| b.len() == 256) else { break };
                for pair in chunk.chunks(2) {
                    match u16::from_le_bytes([pair[0], pair[1]]) {
                        0 => break 'read,
                        unit => units.push(unit),
                    }
                }
            }
            String::from_utf16_lossy(&units)
        }
    }
}

/// Where a method's VARIANT passed by value is, `this` counted (#1689):
/// four stack slots of a 32-bit program's; in a 64-bit call, as one
/// larger than 8 bytes is, a pointer to the program's copy of it.
fn variant_at(method: &str) -> Option<usize> {
    match method {
        "put_nodeValue" | "put_nodeTypedValue" | "putref_schemas" | "put_value" | "load" | "save" | "createNode"
        | "put_onreadystatechange" | "put_ondataavailable" | "put_ontransformnode" => Some(1),
        "setAttribute" | "setProperty" | "transformNodeToObject" | "insertBefore" => Some(2),
        _ => None,
    }
}

/// A call's arguments whole (#1689), as a 32-bit program's stack has
/// them: a VARIANT passed by value as its four DWORDs (type, reserved,
/// the value's halves), read in a 64-bit call from where the program's
/// pointer to it points, and the arguments after it one for one.
fn arguments(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, args: &[u32], count: usize) -> Vec<u64> {
    let whole = crate::win32::x64::whole_args(ctx, &args[..count]);
    let Some(at) = variant_at(method).filter(|_| memory.ptr_size() == 8) else {
        return whole;
    };
    let bytes = memory.read_bytes_at(whole[at], 16).filter(|b| b.len() == 16).unwrap_or_else(|| vec![0; 16]);
    let mut shaped = whole[..at].to_vec();
    shaped.extend(bytes.chunks(4).map(|d| u64::from(u32::from_le_bytes([d[0], d[1], d[2], d[3]]))));
    shaped.extend_from_slice(&whole[at + 1..]);
    shaped.truncate(count);
    shaped
}

/// A VARIANT's value, from its four DWORDs (`slots`): a pointer whole in
/// a 64-bit process (the low half alone in a 32-bit one's).
fn variant_value(memory: &dyn GuestMemory, slots: &[u64]) -> u64 {
    if memory.ptr_size() == 8 {
        slots[2] | slots[3] << 32
    } else {
        slots[2]
    }
}

/// A VARIANT's value as text (strings, numbers, booleans), from the
/// DWORDs it was passed in (type in the first, value from the third).
fn variant_text(memory: &mut dyn GuestMemory, slots: &[u64]) -> Option<String> {
    let vt = slots[0] as u16;
    let value = slots[2] as u32;
    Some(match vt {
        VT_BSTR => {
            let text = variant_value(memory, slots);
            read_text(memory, text)
        }
        VT_I4 | VT_INT => (value as i32).to_string(),
        VT_UI4 | VT_UINT => value.to_string(),
        VT_I2 => (value as u16 as i16).to_string(),
        VT_BOOL => if value as u16 == VARIANT_TRUE { "true" } else { "false" }.into(),
        _ => return None,
    })
}

/// Write a VARIANT at the program's whole address: a string, or VT_NULL.
fn write_variant(ctx: &ApiContext, memory: &mut dyn GuestMemory, va: u64, text: Option<&str>) {
    if va == 0 {
        return;
    }
    let _ = memory.write_bytes_at(va, &[0; 16]);
    match text {
        Some(text) => {
            let string = bstr(ctx, memory, text);
            let _ = memory.write_bytes_at(va, &VT_BSTR.to_le_bytes());
            write_ptr(memory, va + 8, u64::from(string));
        }
        None => {
            let _ = memory.write_bytes_at(va, &VT_NULL.to_le_bytes());
        }
    }
}

fn write_bool(memory: &mut dyn GuestMemory, va: u64, value: bool) {
    if va != 0 {
        let _ = memory.write_bytes_at(va, &(if value { VARIANT_TRUE } else { 0 }).to_le_bytes());
    }
}

/// Hand out a node object (or NULL with S_FALSE) at the program's whole
/// out pointer.
fn give_node(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, node: Option<usize>, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    match node {
        Some(node) => {
            let object = new_object(ctx, memory, doc, Target::Node(node));
            write_ptr(memory, out, u64::from(object));
            S_OK
        }
        None => {
            write_ptr(memory, out, 0);
            S_FALSE
        }
    }
}

fn give_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, nodes: Vec<usize>, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let object = new_object(ctx, memory, doc, Target::List(nodes, 0));
    write_ptr(memory, out, u64::from(object));
    S_OK
}

fn give_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let string = bstr(ctx, memory, text);
    write_ptr(memory, out, u64::from(string));
    S_OK
}

fn give_u32(memory: &mut dyn GuestMemory, value: u32, out: u64) -> u32 {
    if out == 0 {
        return E_POINTER;
    }
    let _ = memory.write_bytes_at(out, &value.to_le_bytes());
    S_OK
}

/// The node an interface pointer argument stands for, in document `doc`
/// (none for one above 4 GiB: the program's own, whatever its low half).
fn node_argument(ctx: &ApiContext, doc: u32, object: u64) -> Option<usize> {
    let object = u32::try_from(object).ok()?;
    let shared = ctx.shared.borrow();
    match shared.ext.get::<XmlState>().objects.get(&object) {
        Some(Object { doc: d, target: Target::Node(node), .. }) if *d == doc => Some(*node),
        _ => None,
    }
}

/// Load a document's tree from text; MSXML's result (VARIANT_TRUE when it
/// parsed).
fn load_text(ctx: &ApiContext, doc: u32, bytes: &[u8], url: &str) -> bool {
    let parsed = Document::parse(bytes);
    let mut shared = ctx.shared.borrow_mut();
    let Some(entry) = shared.ext.get_mut::<XmlState>().docs.get_mut(&doc) else {
        return false;
    };
    entry.url = url.into();
    match parsed {
        Ok(tree) => {
            entry.tree = tree;
            entry.error = None;
            true
        }
        Err(error) => {
            entry.tree = Document::new();
            entry.error = Some(error);
            false
        }
    }
}

/// The text of `node` as MSXML gives `nodeValue`: none for elements and
/// documents.
fn node_value(tree: &Document, node: usize) -> Option<String> {
    match tree.nodes[node].kind {
        Kind::Element | Kind::Document => None,
        _ => Some(tree.nodes[node].value.clone()),
    }
}

fn type_string(kind: Kind) -> &'static str {
    match kind {
        Kind::Element => "element",
        Kind::Attribute => "attribute",
        Kind::Text => "text",
        Kind::CData => "cdatasection",
        Kind::Pi => "processinginstruction",
        Kind::Comment => "comment",
        Kind::Document => "document",
    }
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |value: u32| Some(ApiOutcome::new(value, count));
    // MSXML's methods leave the thread's last error cleared (its own
    // TlsGetValue calls do): WiX's theme code checks it after selectNodes.
    ctx.shared.borrow_mut().last_error = 0;
    let this = args[0];
    let Some(entry) = ctx.shared.borrow().ext.get::<XmlState>().objects.get(&this).cloned() else {
        return ok(E_FAIL);
    };
    let doc = entry.doc;
    let (interface, method) = name.split_once('_')?;
    // The program's strings, out pointers and VARIANTs whole, as a 32-bit
    // program's stack has them (#1689).
    let a = arguments(ctx, memory, method, args, count);
    let a = a.as_slice();
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(a[1], 16).filter(|b| b.len() == 16).unwrap_or_default();
            return ok(query_interface(ctx, memory, this, &iid, a[2]));
        }
        "AddRef" => {
            let mut shared = ctx.shared.borrow_mut();
            let entry = shared.ext.get_mut::<XmlState>().objects.get_mut(&this).expect("checked above");
            entry.refs += 1;
            return ok(entry.refs);
        }
        "Release" => return ok(release(ctx, this)),
        "GetTypeInfoCount" => return ok(give_u32(memory, 0, a[1])),
        "GetTypeInfo" | "GetIDsOfNames" | "Invoke" => return ok(E_NOTIMPL),
        _ => {}
    }
    let value = match (interface, &entry.target) {
        ("XmlList", Target::List(nodes, position)) => {
            let (nodes, position) = (nodes.clone(), *position);
            match method {
                "get_item" => give_node(ctx, memory, doc, nodes.get(a[1] as usize).copied(), a[2]),
                "get_length" => give_u32(memory, nodes.len() as u32, a[1]),
                "nextNode" => {
                    if let Some(Object { target: Target::List(_, at), .. }) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().objects.get_mut(&this) {
                        *at += 1;
                    }
                    give_node(ctx, memory, doc, nodes.get(position).copied(), a[1])
                }
                "reset" => {
                    if let Some(Object { target: Target::List(_, at), .. }) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().objects.get_mut(&this) {
                        *at = 0;
                    }
                    S_OK
                }
                _ => E_NOTIMPL,
            }
        }
        ("XmlMap", Target::Map(element, position)) => {
            let (element, position) = (*element, *position);
            let attributes = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).map(|d| d.tree.nodes[element].attributes.clone()).unwrap_or_default();
            match method {
                "getNamedItem" | "getQualifiedItem" => {
                    let wanted = read_text(memory, a[1]);
                    let found = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).and_then(|d| d.tree.attribute_node(element, &wanted));
                    let out = if method == "getNamedItem" { a[2] } else { a[3] };
                    give_node(ctx, memory, doc, found, out)
                }
                "removeNamedItem" | "removeQualifiedItem" => {
                    let wanted = read_text(memory, a[1]);
                    let out = if method == "removeNamedItem" { a[2] } else { a[3] };
                    let found = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).and_then(|d| d.tree.attribute_node(element, &wanted));
                    if let Some(d) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().docs.get_mut(&doc) {
                        d.tree.remove_attribute(element, &wanted);
                    }
                    if out != 0 {
                        give_node(ctx, memory, doc, found, out)
                    } else {
                        S_OK
                    }
                }
                "get_item" => give_node(ctx, memory, doc, attributes.get(a[1] as usize).copied(), a[2]),
                "get_length" => give_u32(memory, attributes.len() as u32, a[1]),
                "nextNode" => {
                    if let Some(Object { target: Target::Map(_, at), .. }) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().objects.get_mut(&this) {
                        *at += 1;
                    }
                    give_node(ctx, memory, doc, attributes.get(position).copied(), a[1])
                }
                "reset" => {
                    if let Some(Object { target: Target::Map(_, at), .. }) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().objects.get_mut(&this) {
                        *at = 0;
                    }
                    S_OK
                }
                _ => E_NOTIMPL,
            }
        }
        ("XmlErr", Target::Error) => {
            let (error, url) = {
                let shared = ctx.shared.borrow();
                let d = shared.ext.get::<XmlState>().docs.get(&doc);
                (d.and_then(|d| d.error.clone()), d.map(|d| d.url.clone()).unwrap_or_default())
            };
            match method {
                "get_errorCode" => give_u32(memory, if error.is_some() { XML_E_PARSE } else { 0 }, a[1]),
                "get_url" => give_text(ctx, memory, &url, a[1]),
                "get_reason" => give_text(ctx, memory, &error.as_ref().map(|e| format!("{}\r\n", e.reason)).unwrap_or_default(), a[1]),
                "get_srcText" => give_text(ctx, memory, "", a[1]),
                "get_line" => give_u32(memory, error.as_ref().map_or(0, |e| e.line), a[1]),
                "get_linepos" => give_u32(memory, error.as_ref().map_or(0, |e| e.column), a[1]),
                "get_filepos" => give_u32(memory, 0, a[1]),
                _ => E_NOTIMPL,
            }
        }
        (_, Target::Node(node)) => node_method(ctx, memory, doc, *node, interface, method, a),
        _ => E_FAIL,
    };
    ok(value)
}

fn node_method(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    doc: u32,
    node: usize,
    interface: &str,
    method: &str,
    // The call's arguments whole, shaped as [`arguments`] gives them.
    a: &[u64],
) -> u32 {
    let tree = |f: &dyn Fn(&Document) -> u32| ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).map_or(E_FAIL, |d| f(&d.tree));
    let read = |ctx: &ApiContext| -> Option<Document> { ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).map(|d| d.tree.clone()) };
    let edit = |f: &mut dyn FnMut(&mut Document)| {
        if let Some(d) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().docs.get_mut(&doc) {
            f(&mut d.tree);
        }
    };
    // What the methods read about the node, taken out of the state first.
    let (kind, name, parent, children, text) = {
        let shared = ctx.shared.borrow();
        let Some(d) = shared.ext.get::<XmlState>().docs.get(&doc) else {
            return E_FAIL;
        };
        let Some(n) = d.tree.nodes.get(node) else {
            return E_FAIL;
        };
        (n.kind, n.name.clone(), n.parent, n.children.clone(), d.tree.text(node))
    };
    let _ = tree;
    match (interface, method) {
        ("XmlNode", "get_nodeName") => give_text(ctx, memory, &name, a[1]),
        ("XmlNode", "get_baseName") => give_text(ctx, memory, crate::win32::xml::local(&name), a[1]),
        ("XmlNode", "get_prefix") => {
            let prefix = name.rsplit_once(':').map(|(p, _)| p).unwrap_or("");
            give_text(ctx, memory, prefix, a[1])
        }
        ("XmlNode", "get_namespaceURI") => {
            // The nearest declaration of the node's prefix (or the default).
            let Some(tree) = read(ctx) else { return E_FAIL };
            let prefix = name.rsplit_once(':').map(|(p, _)| p);
            let wanted = match prefix {
                Some(p) => format!("xmlns:{p}"),
                None => "xmlns".into(),
            };
            let mut at = Some(node);
            let mut uri = String::new();
            while let Some(n) = at {
                if tree.nodes[n].kind == Kind::Element {
                    if let Some(value) = tree.attribute(n, &wanted) {
                        uri = value.into();
                        break;
                    }
                }
                at = tree.nodes[n].parent;
            }
            if kind != Kind::Element {
                uri.clear();
            }
            give_text(ctx, memory, &uri, a[1])
        }
        ("XmlNode", "get_nodeValue") | ("XmlNode", "get_nodeTypedValue") => {
            let Some(tree) = read(ctx) else { return E_FAIL };
            let value = if method == "get_nodeTypedValue" && kind == Kind::Element { Some(text.clone()) } else { node_value(&tree, node) };
            write_variant(ctx, memory, a[1], value.as_deref());
            if value.is_some() {
                S_OK
            } else {
                S_FALSE
            }
        }
        ("XmlNode", "put_nodeValue") | ("XmlNode", "put_nodeTypedValue") => {
            let Some(value) = variant_text(memory, &a[1..5]) else {
                return E_INVALIDARG;
            };
            edit(&mut |t| t.set_text(node, &value));
            S_OK
        }
        ("XmlNode", "get_nodeType") => give_u32(memory, kind as u32, a[1]),
        ("XmlNode", "get_nodeTypeString") => give_text(ctx, memory, type_string(kind), a[1]),
        ("XmlNode", "get_parentNode") => give_node(ctx, memory, doc, if kind == Kind::Attribute { None } else { parent }, a[1]),
        ("XmlNode", "get_childNodes") => give_list(ctx, memory, doc, children, a[1]),
        ("XmlNode", "get_firstChild") => give_node(ctx, memory, doc, children.first().copied(), a[1]),
        ("XmlNode", "get_lastChild") => give_node(ctx, memory, doc, children.last().copied(), a[1]),
        ("XmlNode", "get_previousSibling") | ("XmlNode", "get_nextSibling") => {
            let Some(tree) = read(ctx) else { return E_FAIL };
            let sibling = parent.filter(|_| kind != Kind::Attribute).and_then(|p| {
                let siblings = &tree.nodes[p].children;
                let at = siblings.iter().position(|&c| c == node)?;
                if method == "get_nextSibling" {
                    siblings.get(at + 1).copied()
                } else {
                    at.checked_sub(1).map(|i| siblings[i])
                }
            });
            give_node(ctx, memory, doc, sibling, a[1])
        }
        ("XmlNode", "get_attributes") => {
            if kind != Kind::Element {
                write_ptr(memory, a[1], 0);
                return S_FALSE;
            }
            let object = new_object(ctx, memory, doc, Target::Map(node, 0));
            write_ptr(memory, a[1], u64::from(object));
            S_OK
        }
        ("XmlNode", "appendChild") | ("XmlNode", "insertBefore") => {
            let Some(child) = node_argument(ctx, doc, a[1]) else {
                return E_INVALIDARG;
            };
            let out = if method == "appendChild" { a[2] } else { a[6] };
            // insertBefore's reference child: a VARIANT holding a node, or
            // empty for the end.
            let before = if method == "insertBefore" && matches!(a[2] as u16, 9 | 13) { node_argument(ctx, doc, variant_value(memory, &a[2..6])) } else { None };
            if !matches!(kind, Kind::Element | Kind::Document) {
                return E_FAIL;
            }
            edit(&mut |t| match before {
                Some(before) => t.insert_before(node, child, before),
                None => t.append(node, child),
            });
            if out != 0 {
                give_node(ctx, memory, doc, Some(child), out)
            } else {
                S_OK
            }
        }
        ("XmlNode", "removeChild") => {
            let Some(child) = node_argument(ctx, doc, a[1]).filter(|c| children.contains(c)) else {
                return E_INVALIDARG;
            };
            edit(&mut |t| t.detach(child));
            if a[2] != 0 {
                give_node(ctx, memory, doc, Some(child), a[2])
            } else {
                S_OK
            }
        }
        ("XmlNode", "replaceChild") => {
            let (Some(new), Some(old)) = (node_argument(ctx, doc, a[1]), node_argument(ctx, doc, a[2]).filter(|c| children.contains(c))) else {
                return E_INVALIDARG;
            };
            edit(&mut |t| {
                t.insert_before(node, new, old);
                t.detach(old);
            });
            if a[3] != 0 {
                give_node(ctx, memory, doc, Some(old), a[3])
            } else {
                S_OK
            }
        }
        ("XmlNode", "hasChildNodes") => {
            write_bool(memory, a[1], !children.is_empty());
            if children.is_empty() {
                S_FALSE
            } else {
                S_OK
            }
        }
        ("XmlNode", "get_ownerDocument") => give_node(ctx, memory, doc, if kind == Kind::Document { None } else { Some(0) }, a[1]),
        ("XmlNode", "get_text") => give_text(ctx, memory, &text, a[1]),
        ("XmlNode", "put_text") => {
            let value = read_text(memory, a[1]);
            edit(&mut |t| t.set_text(node, &value));
            S_OK
        }
        ("XmlNode", "get_specified") => {
            write_bool(memory, a[1], true);
            S_OK
        }
        ("XmlNode", "get_parsed") => {
            write_bool(memory, a[1], true);
            S_OK
        }
        ("XmlNode", "get_xml") => {
            let Some(tree) = read(ctx) else { return E_FAIL };
            give_text(ctx, memory, &tree.xml(node), a[1])
        }
        ("XmlNode", "get_dataType") => {
            write_variant(ctx, memory, a[1], None);
            S_FALSE
        }
        ("XmlNode", "selectNodes") | ("XmlNode", "selectSingleNode") => {
            let path = read_text(memory, a[1]);
            let Some(tree) = read(ctx) else { return E_FAIL };
            let found = match tree.select(node, &path) {
                Ok(found) => found,
                Err(why) => {
                    if std::env::var_os("OTW_TRACE_XML").is_some() {
                        eprintln!("[xml] '{path}': {why}");
                    }
                    write_ptr(memory, a[2], 0);
                    return E_FAIL;
                }
            };
            if std::env::var_os("OTW_TRACE_XML").is_some() {
                eprintln!("[xml] {method} '{path}' from {name}: {} found", found.len());
            }
            if method == "selectNodes" {
                give_list(ctx, memory, doc, found, a[2])
            } else {
                give_node(ctx, memory, doc, found.first().copied(), a[2])
            }
        }
        ("XmlNode", "cloneNode") => {
            // A copy of the node (and its subtree when deep), not in the tree.
            let deep = a[1] as u16 != 0;
            let mut copy = None;
            edit(&mut |t| copy = Some(clone_node(t, node, deep)));
            give_node(ctx, memory, doc, copy, a[2])
        }
        ("XmlNode", _) => E_NOTIMPL,
        ("XmlDoc", _) => document_method(ctx, memory, doc, method, a),
        ("XmlElem", "get_tagName") => give_text(ctx, memory, &name, a[1]),
        ("XmlElem", "getAttribute") => {
            let wanted = read_text(memory, a[1]);
            let value = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).and_then(|d| d.tree.attribute(node, &wanted).map(str::to_owned));
            write_variant(ctx, memory, a[2], value.as_deref());
            if value.is_some() {
                S_OK
            } else {
                S_FALSE
            }
        }
        ("XmlElem", "setAttribute") => {
            let attribute = read_text(memory, a[1]);
            let Some(value) = variant_text(memory, &a[2..6]) else {
                return E_INVALIDARG;
            };
            edit(&mut |t| t.set_attribute(node, &attribute, &value));
            S_OK
        }
        ("XmlElem", "removeAttribute") => {
            let attribute = read_text(memory, a[1]);
            edit(&mut |t| t.remove_attribute(node, &attribute));
            S_OK
        }
        ("XmlElem", "getAttributeNode") => {
            let wanted = read_text(memory, a[1]);
            let found = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).and_then(|d| d.tree.attribute_node(node, &wanted));
            give_node(ctx, memory, doc, found, a[2])
        }
        ("XmlElem", "setAttributeNode") => {
            let Some(attribute) = node_argument(ctx, doc, a[1]) else {
                return E_INVALIDARG;
            };
            edit(&mut |t| {
                let (name, value) = (t.nodes[attribute].name.clone(), t.nodes[attribute].value.clone());
                t.set_attribute(node, &name, &value);
            });
            if a[2] != 0 {
                write_ptr(memory, a[2], 0);
            }
            S_OK
        }
        ("XmlElem", "getElementsByTagName") => {
            let wanted = read_text(memory, a[1]);
            let Some(tree) = read(ctx) else { return E_FAIL };
            let found = elements_named(&tree, node, &wanted);
            give_list(ctx, memory, doc, found, a[2])
        }
        ("XmlElem", "normalize") => S_OK,
        ("XmlAttr", "get_name") => give_text(ctx, memory, &name, a[1]),
        ("XmlAttr", "get_value") => {
            write_variant(ctx, memory, a[1], Some(&text));
            S_OK
        }
        ("XmlAttr", "put_value") => {
            let Some(value) = variant_text(memory, &a[1..5]) else {
                return E_INVALIDARG;
            };
            edit(&mut |t| t.set_text(node, &value));
            S_OK
        }
        ("XmlChars", "get_data") | ("XmlPi", "get_data") => give_text(ctx, memory, &text, a[1]),
        ("XmlChars", "put_data") | ("XmlPi", "put_data") => {
            let value = read_text(memory, a[1]);
            edit(&mut |t| t.set_text(node, &value));
            S_OK
        }
        ("XmlChars", "get_length") => give_u32(memory, text.encode_utf16().count() as u32, a[1]),
        ("XmlChars", "appendData") => {
            let more = read_text(memory, a[1]);
            edit(&mut |t| t.nodes[node].value.push_str(&more));
            S_OK
        }
        ("XmlPi", "get_target") => give_text(ctx, memory, &name, a[1]),
        _ => E_NOTIMPL,
    }
}

/// Elements below `node` named `name` (`*` for all), in document order.
fn elements_named(tree: &Document, node: usize, name: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut stack: Vec<usize> = tree.nodes[node].children.iter().rev().copied().collect();
    while let Some(n) = stack.pop() {
        if tree.nodes[n].kind == Kind::Element {
            if name == "*" || tree.nodes[n].name == name {
                found.push(n);
            }
            stack.extend(tree.nodes[n].children.iter().rev().copied());
        }
    }
    found
}

fn clone_node(tree: &mut Document, node: usize, deep: bool) -> usize {
    let source = tree.nodes[node].clone();
    let copy = tree.add(source.kind, &source.name, &source.value);
    for attribute in source.attributes {
        let (name, value) = (tree.nodes[attribute].name.clone(), tree.nodes[attribute].value.clone());
        tree.set_attribute(copy, &name, &value);
    }
    if deep {
        for child in source.children {
            let child = clone_node(tree, child, true);
            tree.append(copy, child);
        }
    }
    copy
}

/// `a` the call's arguments whole, shaped as [`arguments`] gives them.
fn document_method(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, method: &str, a: &[u64]) -> u32 {
    let create = |ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, name: &str, value: &str, out: u64| -> u32 {
        let mut node = None;
        if let Some(d) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().docs.get_mut(&doc) {
            node = Some(d.tree.add(kind, name, value));
        }
        give_node(ctx, memory, doc, node, out)
    };
    match method {
        "get_documentElement" => {
            let root = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).and_then(|d| d.tree.root());
            give_node(ctx, memory, doc, root, a[1])
        }
        "putref_documentElement" => {
            let Some(element) = node_argument(ctx, doc, a[1]) else {
                return E_INVALIDARG;
            };
            if let Some(d) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().docs.get_mut(&doc) {
                if let Some(old) = d.tree.root() {
                    d.tree.detach(old);
                }
                d.tree.append(0, element);
            }
            S_OK
        }
        "createElement" => {
            let name = read_text(memory, a[1]);
            create(ctx, memory, Kind::Element, &name, "", a[2])
        }
        "createTextNode" => {
            let text = read_text(memory, a[1]);
            create(ctx, memory, Kind::Text, "#text", &text, a[2])
        }
        "createComment" => {
            let text = read_text(memory, a[1]);
            create(ctx, memory, Kind::Comment, "#comment", &text, a[2])
        }
        "createCDATASection" => {
            let text = read_text(memory, a[1]);
            create(ctx, memory, Kind::CData, "#cdata-section", &text, a[2])
        }
        "createProcessingInstruction" => {
            let (target, data) = (read_text(memory, a[1]), read_text(memory, a[2]));
            create(ctx, memory, Kind::Pi, &target, &data, a[3])
        }
        "createAttribute" => {
            let name = read_text(memory, a[1]);
            create(ctx, memory, Kind::Attribute, &name, "", a[2])
        }
        // (VARIANT type, name, namespace, &node)
        "createNode" => {
            let kind = match variant_text(memory, &a[1..5]).as_deref() {
                Some("1" | "element") => Kind::Element,
                Some("2" | "attribute") => Kind::Attribute,
                Some("3" | "text") => Kind::Text,
                Some("4" | "cdatasection") => Kind::CData,
                Some("7" | "processinginstruction") => Kind::Pi,
                Some("8" | "comment") => Kind::Comment,
                _ => return E_INVALIDARG,
            };
            let name = read_text(memory, a[5]);
            create(ctx, memory, kind, &name, "", a[7])
        }
        "getElementsByTagName" => {
            let wanted = read_text(memory, a[1]);
            let found = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).map(|d| elements_named(&d.tree, 0, &wanted)).unwrap_or_default();
            give_list(ctx, memory, doc, found, a[2])
        }
        // (VARIANT source: a file name, &success)
        "load" => {
            let value = variant_value(memory, &a[1..5]);
            let source = if a[1] as u16 == VT_BSTR { read_text(memory, value) } else { String::new() };
            let bytes = if a[1] as u16 == VT_ARRAY | VT_UI1 {
                // A SAFEARRAY of bytes: the data pointer after cDims,
                // fFeatures, cbElements and cLocks (+12, in a 64-bit
                // process +16), then the element count (+16, +24), all at
                // the program's whole addresses (#1689).
                let wide = memory.ptr_size() == 8;
                let data = crate::win32::nt6::typeinfo::read_ptr(memory, value + if wide { 16 } else { 12 });
                let length = memory.read_bytes_at(value + if wide { 24 } else { 16 }, 4).filter(|b| b.len() == 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                memory.read_bytes_at(data, length as usize)
            } else if source.is_empty() {
                None
            } else {
                let path = source.as_bytes().to_vec();
                crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::read(host).ok())
            };
            let parsed = match bytes {
                Some(bytes) => load_text(ctx, doc, &bytes, &source),
                None => {
                    if let Some(d) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().docs.get_mut(&doc) {
                        d.tree = Document::new();
                        d.url = source.clone();
                        d.error = Some(ParseError { reason: "The system cannot locate the object specified.".into(), line: 0, column: 0 });
                    }
                    false
                }
            };
            if std::env::var_os("OTW_TRACE_XML").is_some() {
                eprintln!("[xml] load '{source}': {parsed}");
            }
            write_bool(memory, a[5], parsed);
            if parsed {
                S_OK
            } else {
                S_FALSE
            }
        }
        "loadXML" => {
            let text = read_text(memory, a[1]);
            let parsed = load_text(ctx, doc, text.as_bytes(), "");
            if std::env::var_os("OTW_TRACE_XML").is_some() {
                eprintln!("[xml] loadXML of {} characters: {parsed}", text.len());
            }
            write_bool(memory, a[2], parsed);
            if parsed {
                S_OK
            } else {
                S_FALSE
            }
        }
        // (VARIANT destination: a file name)
        "save" => {
            if a[1] as u16 != VT_BSTR {
                return E_INVALIDARG;
            }
            let target = variant_value(memory, &a[1..5]);
            let target = read_text(memory, target);
            let text = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).map(|d| d.tree.xml(0)).unwrap_or_default();
            let path = target.as_bytes().to_vec();
            match crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write) {
                Ok(host) if std::fs::write(&host, text.as_bytes()).is_ok() => S_OK,
                _ => E_FAIL,
            }
        }
        "get_readyState" => give_u32(memory, 4, a[1]),
        "get_parseError" => {
            let object = new_object(ctx, memory, doc, Target::Error);
            write_ptr(memory, a[1], u64::from(object));
            S_OK
        }
        "get_url" => {
            let url = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).map(|d| d.url.clone()).unwrap_or_default();
            give_text(ctx, memory, &url, a[1])
        }
        // Loading is done before load returns.
        "get_async" | "get_validateOnParse" | "get_resolveExternals" => {
            write_bool(memory, a[1], false);
            S_OK
        }
        "get_preserveWhiteSpace" => {
            let preserve = ctx.shared.borrow().ext.get::<XmlState>().docs.get(&doc).is_some_and(|d| d.preserve_space);
            write_bool(memory, a[1], preserve);
            S_OK
        }
        "put_preserveWhiteSpace" => {
            if let Some(d) = ctx.shared.borrow_mut().ext.get_mut::<XmlState>().docs.get_mut(&doc) {
                d.preserve_space = a[1] as u16 != 0;
            }
            S_OK
        }
        "put_async" | "put_validateOnParse" | "put_resolveExternals" | "abort" | "put_onreadystatechange"
        | "put_ondataavailable" | "put_ontransformnode" => S_OK,
        // SelectionLanguage (XPath), SelectionNamespaces, ProhibitDTD, ...:
        // the XPath here is what every one of them gives.
        "setProperty" => S_OK,
        "getProperty" => {
            write_variant(ctx, memory, a[2], Some(""));
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
#[path = "msxml_high_tests.rs"]
mod high_tests;

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::win32::nt6::testing::{read_wide, wide, Sparse};

    /// A WiX standard bootstrapper application's theme, cut down.
    const THEME: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<Theme xmlns="http://wixtoolset.org/schemas/thmutil/2010">
  <Window Width="485" Height="300" HexStyle="100a0000" FontId="0">#(loc.Caption)</Window>
  <Font Height="-12" Weight="500" Foreground="000000">Segoe UI</Font>
  <Page Name="Install">
    <Checkbox Name="EulaAcceptCheckbox" X="-11" Y="-41" TabStop="yes">#(loc.InstallAcceptCheckbox)</Checkbox>
    <Button Name="InstallButton" TabStop="yes">#(loc.InstallInstallButton)</Button>
  </Page>
  <Page Name="Success"><Button Name="SuccessCancelButton">#(loc.SuccessCloseButton)</Button></Page>
</Theme>"##;

    /// The Visual C++ redistributable's user interface (WiX's standard
    /// bootstrapper application) reads its theme with MSXML: a
    /// DOMDocument made by CoCreateInstance, loadXML, the document
    /// element, selectSingleNode and selectNodes with relative paths,
    /// getAttribute into a VARIANT, get_text, and a node list walked with
    /// nextNode. Each call leaves the thread's last error cleared (WiX
    /// checks it after selectNodes).
    #[test]
    fn a_theme_is_loaded_and_its_nodes_attributes_and_text_are_read_through_the_dom() {
        let (ctx, mut m) = (ApiContext::default(), Sparse::new(4));
        let call = |m: &mut Sparse, name: &str, args: &[u32]| dispatch(&ctx, m, name, args).unwrap_or_else(|| panic!("{name}")).value;
        const OUT: u32 = 0x100;
        const VARIANT: u32 = 0x200;
        const PATH: u32 = 0x400;
        const TEXT: u32 = 0x1000;
        let text = |m: &mut Sparse, at: u32, text: &str| {
            let _ = m.write_bytes(at, &wide(text));
            at
        };
        // A BSTR: its length in bytes before its characters.
        let bstr_at = |m: &mut Sparse, va: u32| {
            let string = m.read_u32(va).unwrap();
            let text = read_wide(m, string);
            assert_eq!(m.read_u32(string - 4), Some(text.encode_utf16().count() as u32 * 2));
            text
        };

        // IXMLDOMDocument; a document is no element.
        assert_eq!(create(&ctx, &mut m, &msxml_guid(0x2933_BF86), OUT), E_NOINTERFACE);
        assert_eq!(create(&ctx, &mut m, &msxml_guid(0x2933_BF81), OUT), S_OK);
        let document = m.read_u32(OUT).unwrap();
        assert_ne!(document, 0);
        assert_eq!(call(&mut m, "XmlDoc_put_async", &[document, 0]), S_OK);
        assert_eq!(call(&mut m, "XmlDoc_put_validateOnParse", &[document, 0]), S_OK);
        assert_eq!(call(&mut m, "XmlDoc_put_resolveExternals", &[document, 0]), S_OK);

        // Not well formed: S_FALSE, VARIANT_FALSE and a parse error.
        text(&mut m, TEXT, "<Theme><Window></Theme>");
        assert_eq!(call(&mut m, "XmlDoc_loadXML", &[document, TEXT, OUT]), S_FALSE);
        assert_eq!(m.read_bytes(OUT, 2).unwrap(), [0, 0]);
        assert_eq!(call(&mut m, "XmlDoc_get_parseError", &[document, OUT]), S_OK);
        let error = m.read_u32(OUT).unwrap();
        assert_eq!(call(&mut m, "XmlErr_get_errorCode", &[error, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(XML_E_PARSE));
        assert_eq!(call(&mut m, "XmlErr_get_reason", &[error, OUT]), S_OK);
        assert!(bstr_at(&mut m, OUT).ends_with("\r\n"));
        assert_eq!(call(&mut m, "Xml_Release", &[error]), 0);

        text(&mut m, TEXT, THEME);
        ctx.shared.borrow_mut().last_error = 5;
        assert_eq!(call(&mut m, "XmlDoc_loadXML", &[document, TEXT, OUT]), S_OK);
        assert_eq!(m.read_bytes(OUT, 2).unwrap(), [0xFF, 0xFF], "VARIANT_TRUE");
        assert_eq!(ctx.shared.borrow().last_error, 0);
        assert_eq!(call(&mut m, "XmlDoc_get_documentElement", &[document, OUT]), S_OK);
        let theme = m.read_u32(OUT).unwrap();
        assert_eq!(call(&mut m, "XmlNode_get_nodeName", &[theme, OUT]), S_OK);
        assert_eq!(bstr_at(&mut m, OUT), "Theme");

        // The window: attributes as VARIANTs (VT_BSTR, or VT_NULL and
        // S_FALSE for one it lacks), its text.
        text(&mut m, PATH, "Window");
        assert_eq!(call(&mut m, "XmlNode_selectSingleNode", &[theme, PATH, OUT]), S_OK);
        let window = m.read_u32(OUT).unwrap();
        text(&mut m, PATH, "Width");
        assert_eq!(call(&mut m, "XmlElem_getAttribute", &[window, PATH, VARIANT]), S_OK);
        assert_eq!(m.read_bytes(VARIANT, 2).unwrap(), VT_BSTR.to_le_bytes());
        assert_eq!(bstr_at(&mut m, VARIANT + 8), "485");
        text(&mut m, PATH, "SourceX");
        assert_eq!(call(&mut m, "XmlElem_getAttribute", &[window, PATH, VARIANT]), S_FALSE);
        assert_eq!(m.read_bytes(VARIANT, 2).unwrap(), VT_NULL.to_le_bytes());
        assert_eq!(call(&mut m, "XmlNode_get_text", &[window, OUT]), S_OK);
        assert_eq!(bstr_at(&mut m, OUT), "#(loc.Caption)");
        text(&mut m, PATH, "Nothing");
        assert_eq!(call(&mut m, "XmlNode_selectSingleNode", &[theme, PATH, OUT]), S_FALSE);
        assert_eq!(m.read_u32(OUT), Some(0));

        // The pages, walked with nextNode; their controls by a union.
        text(&mut m, PATH, "Page");
        ctx.shared.borrow_mut().last_error = 5;
        assert_eq!(call(&mut m, "XmlNode_selectNodes", &[theme, PATH, OUT]), S_OK);
        assert_eq!(ctx.shared.borrow().last_error, 0);
        let pages = m.read_u32(OUT).unwrap();
        assert_eq!(call(&mut m, "XmlList_get_length", &[pages, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(2));
        let mut names = Vec::new();
        let mut controls = Vec::new();
        while call(&mut m, "XmlList_nextNode", &[pages, OUT]) == S_OK {
            let page = m.read_u32(OUT).unwrap();
            text(&mut m, PATH, "Name");
            assert_eq!(call(&mut m, "XmlElem_getAttribute", &[page, PATH, VARIANT]), S_OK);
            names.push(bstr_at(&mut m, VARIANT + 8));
            text(&mut m, PATH, "Button|Checkbox");
            assert_eq!(call(&mut m, "XmlNode_selectNodes", &[page, PATH, OUT]), S_OK);
            let list = m.read_u32(OUT).unwrap();
            assert_eq!(call(&mut m, "XmlList_get_length", &[list, OUT]), S_OK);
            for index in 0..m.read_u32(OUT).unwrap() {
                assert_eq!(call(&mut m, "XmlList_get_item", &[list, index, OUT]), S_OK);
                let control = m.read_u32(OUT).unwrap();
                assert_eq!(call(&mut m, "XmlNode_get_nodeName", &[control, OUT]), S_OK);
                let kind = bstr_at(&mut m, OUT);
                assert_eq!(call(&mut m, "XmlNode_get_text", &[control, OUT]), S_OK);
                controls.push((kind, bstr_at(&mut m, OUT)));
            }
        }
        assert_eq!(m.read_u32(OUT), Some(0), "past the last node: NULL and S_FALSE");
        assert_eq!(names, ["Install", "Success"]);
        assert_eq!(
            controls,
            [
                ("Checkbox".to_string(), "#(loc.InstallAcceptCheckbox)".to_string()),
                ("Button".into(), "#(loc.InstallInstallButton)".into()),
                ("Button".into(), "#(loc.SuccessCloseButton)".into()),
            ]
        );
        assert_eq!(call(&mut m, "XmlList_reset", &[pages]), S_OK);
        assert_eq!(call(&mut m, "XmlList_nextNode", &[pages, OUT]), S_OK);

        // The attribute map.
        assert_eq!(call(&mut m, "XmlNode_get_attributes", &[window, OUT]), S_OK);
        let map = m.read_u32(OUT).unwrap();
        assert_eq!(call(&mut m, "XmlMap_get_length", &[map, OUT]), S_OK);
        assert_eq!(m.read_u32(OUT), Some(4));
        text(&mut m, PATH, "HexStyle");
        assert_eq!(call(&mut m, "XmlMap_getNamedItem", &[map, PATH, OUT]), S_OK);
        let style = m.read_u32(OUT).unwrap();
        assert_eq!(call(&mut m, "XmlNode_get_text", &[style, OUT]), S_OK);
        assert_eq!(bstr_at(&mut m, OUT), "100a0000");

        // An object that is gone answers nothing.
        assert_eq!(call(&mut m, "Xml_Release", &[style]), 0);
        assert_eq!(call(&mut m, "XmlNode_get_text", &[style, OUT]), E_FAIL);
    }
}
