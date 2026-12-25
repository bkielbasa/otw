//! `Windows.Data.Xml.Dom`'s DOM over a toast's document (#1014): what
//! programs fill a template in with. The classic C++ sample appends text
//! nodes (`GetElementsByTagName("text").Item(i).AppendChild(
//! doc.CreateTextNode(..))`, and the image's `src` attribute the same
//! way, through `Attributes.GetNamedItem("src")`); the C# one sets an
//! attribute's `NodeValue` to a boxed string; others `SetAttribute` or
//! `SelectSingleNode`.
//!
//! A node is an object of its own for (its document, its index in the
//! document's tree, `xml::Document`); the document's own node is the
//! XmlDocument. What Windows answers was measured
//! (scripts/windows-oracle/dom1014.cpp, run 50516260284): the IIDs and
//! vtables, what each kind of node and collection answers to and its
//! runtime class name; a node list is live and `Item` past its end is
//! S_OK and null (a vector view's `GetAt` `E_BOUNDS`); a node's value is
//! a boxed string (`IReference<String>`: `IPropertyValue`, type 12) for
//! attributes and text and null for elements and the document;
//! `put_NodeValue` of an element, or of anything but a string, is
//! `E_INVALIDARG`, of null empties it; text appended to an attribute
//! becomes its value; `AppendChild` of another document's node is
//! `0xC00CF004`, of null `E_INVALIDARG`, `RemoveChild` of a node not a
//! child `0xC00CF008`; tag names match case and all, `*` any element; an
//! element's missing attribute is a null string, an empty attribute name
//! `E_INVALIDARG`, `RemoveAttribute` of a missing one S_OK; an element
//! read `<a></a>` is written back so (`xml::Node::end_tag`), a created
//! one `<a/>`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{interface, new_object, put_hstring, put_ptr, state, text_arg, Class, Face, State, E_INVALIDARG, E_NOTIMPL, S_OK};
use crate::win32::winrt::guid_bytes;
use crate::win32::xml::{self, Document, Kind};
use crate::win32::{ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// `AppendChild` (and the like) of another document's node.
pub const WRONG_DOCUMENT: u64 = 0xC00C_F004;
/// `RemoveChild` (and the like) of a node that is not a child.
pub const NOT_A_CHILD: u64 = 0xC00C_F008;
/// A vector view's index past its end.
pub const E_BOUNDS: u64 = 0x8000_000B;
/// `PropertyType_String`.
pub const STRING_TYPE: u32 = 12;

/// What a node list or attribute map holds: worked out at each call, so
/// a list stays live as Windows' does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListOf {
    /// Elements of a name (`*`: any) under a node.
    Tag(usize, String),
    Children(usize),
    Attributes(usize),
    /// What an XPath selected.
    Fixed(Vec<usize>),
}

/// Whether a face's calls are the DOM's.
pub fn is_dom(face: Face) -> bool {
    matches!(
        face,
        Face::Document
            | Face::Serializer
            | Face::Node
            | Face::Selector
            | Face::Element
            | Face::Attribute
            | Face::Text
            | Face::CharData
            | Face::Comment
            | Face::NodeList
            | Face::NamedMap
            | Face::View
            | Face::Iterable
            | Face::Iterator
            | Face::Boxed
    )
}

/// The nodes a list holds.
pub fn items(doc: &Document, of: &ListOf) -> Vec<usize> {
    fn under(doc: &Document, node: usize, name: &str, out: &mut Vec<usize>) {
        for &child in &doc.nodes[node].children {
            if doc.nodes[child].kind == Kind::Element {
                if name == "*" || doc.nodes[child].name == name {
                    out.push(child);
                }
                under(doc, child, name, out);
            }
        }
    }
    match of {
        ListOf::Tag(node, name) => {
            let mut out = Vec::new();
            if *node < doc.nodes.len() {
                under(doc, *node, name, &mut out);
            }
            out
        }
        ListOf::Children(node) => doc.nodes.get(*node).map(|n| n.children.clone()).unwrap_or_default(),
        ListOf::Attributes(node) => doc.nodes.get(*node).map(|n| n.attributes.clone()).unwrap_or_default(),
        ListOf::Fixed(nodes) => nodes.clone(),
    }
}

/// A node's value as `NodeValue` gives it (None: null, an element's or
/// the document's).
pub fn node_value(doc: &Document, node: usize) -> Option<String> {
    let n = &doc.nodes[node];
    matches!(n.kind, Kind::Attribute | Kind::Text | Kind::CData | Kind::Comment | Kind::Pi).then(|| n.value.clone())
}

/// Whether `node` is `ancestor` or under it.
fn within(doc: &Document, mut node: usize, ancestor: usize) -> bool {
    loop {
        if node == ancestor {
            return true;
        }
        match doc.nodes[node].parent {
            Some(p) if doc.nodes[p].kind != Kind::Attribute || doc.nodes[node].kind != Kind::Attribute => node = p,
            _ => return false,
        }
    }
}

/// Put `child` under `parent` (before `before`, or last): the tree's
/// part of `AppendChild` and `InsertBefore`. An attribute takes text as
/// its value; nothing takes an attribute; a node does not go under
/// itself.
pub fn insert(doc: &mut Document, parent: usize, child: usize, before: Option<usize>) -> Result<(), u64> {
    let kind = doc.nodes[child].kind;
    if kind == Kind::Attribute || kind == Kind::Document {
        return Err(E_INVALIDARG);
    }
    if let Some(b) = before {
        if doc.nodes[b].parent != Some(parent) || !doc.nodes[parent].children.contains(&b) {
            return Err(NOT_A_CHILD);
        }
    }
    match doc.nodes[parent].kind {
        Kind::Attribute => {
            if !matches!(kind, Kind::Text | Kind::CData) {
                return Err(E_INVALIDARG);
            }
            doc.detach(child);
            let text = doc.nodes[child].value.clone();
            doc.nodes[parent].value.push_str(&text);
            Ok(())
        }
        Kind::Element | Kind::Document => {
            if within(doc, parent, child) {
                return Err(E_INVALIDARG);
            }
            if doc.nodes[parent].kind == Kind::Document && matches!(kind, Kind::Text | Kind::CData) {
                return Err(E_INVALIDARG);
            }
            match before {
                Some(b) => doc.insert_before(parent, child, b),
                None => doc.append(parent, child),
            }
            Ok(())
        }
        _ => Err(E_INVALIDARG),
    }
}

/// A copy of `node` (with what is under it when `deep`), in no place yet.
pub fn clone_node(doc: &mut Document, node: usize, deep: bool) -> usize {
    let n = doc.nodes[node].clone();
    let copy = doc.add(n.kind, &n.name, &n.value);
    doc.nodes[copy].end_tag = n.end_tag;
    for a in n.attributes {
        let (name, value) = (doc.nodes[a].name.clone(), doc.nodes[a].value.clone());
        doc.set_attribute(copy, &name, &value);
    }
    if deep {
        for child in n.children {
            let c = clone_node(doc, child, true);
            doc.append(copy, c);
        }
    }
    copy
}

/// A node's text in UTF-16 units, for the character data's methods.
fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// Character data's edit: `count` units at `offset` replaced by `with`
/// (None: the offset is past the end, `E_INVALIDARG`).
pub fn splice(text: &str, offset: u32, count: u32, with: &str) -> Option<String> {
    let mut u = units(text);
    let offset = offset as usize;
    if offset > u.len() {
        return None;
    }
    let end = offset.saturating_add(count as usize).min(u.len());
    u.splice(offset..end, with.encode_utf16());
    Some(String::from_utf16_lossy(&u))
}

// ── Objects ──────────────────────────────────────────────────────────────

/// The (document, node) an object stands for.
fn node_of_object(s: &State, object: u32) -> Option<(u32, usize)> {
    if s.classes.get(&object) == Some(&Class::Document) {
        return Some((object, 0));
    }
    s.nodes.get(&object).copied()
}

/// The (document, node) an interface pointer the program passes stands
/// for.
fn node_arg(ctx: &ApiContext, pointer: u32) -> Option<(u32, usize)> {
    let s = ctx.shared.borrow();
    let state = s.ext.get::<State>();
    let (object, _) = state.objects.get(&pointer)?;
    node_of_object(state, *object)
}

/// The pointer to `face` of node `node` of document `doc` (the
/// document's own node: the XmlDocument).
fn node_pointer(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, node: usize, face: Face) -> u32 {
    if node == 0 {
        return interface(ctx, memory, doc, face, Class::Document);
    }
    let Some(kind) = ctx.shared.borrow().ext.get::<State>().documents.get(&doc).and_then(|d| d.nodes.get(node)).map(|n| n.kind) else {
        return 0;
    };
    let class = Class::Node(kind);
    let existing = ctx.shared.borrow().ext.get::<State>().node_objects.get(&(doc, node)).copied();
    let object = existing.unwrap_or_else(|| {
        let object = new_object(ctx, memory, class);
        state(ctx, |s| {
            s.nodes.insert(object, (doc, node));
            s.node_objects.insert((doc, node), object);
        });
        object
    });
    if class.faces().0.contains(&face) {
        interface(ctx, memory, object, face, class)
    } else {
        interface(ctx, memory, object, Face::Node, class)
    }
}

fn new_list(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, of: ListOf, class: Class) -> u32 {
    let list = new_object(ctx, memory, class);
    state(ctx, |s| s.lists.insert(list, (doc, of)));
    list
}

/// A boxed string (`IReference<String>`), as a node's value is given.
fn new_boxed(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: String) -> u32 {
    let boxed = new_object(ctx, memory, Class::Boxed);
    state(ctx, |s| s.boxed.insert(boxed, text));
    boxed
}

/// The text of a value a program passes (an `IInspectable`): a boxed
/// string, ours or its own (its `IPropertyValue`'s `GetString`); None
/// when it is not a string.
fn value_arg(ctx: &ApiContext, memory: &mut dyn GuestMemory, value: u64) -> Option<String> {
    let ours = {
        let s = ctx.shared.borrow();
        let state = s.ext.get::<State>();
        state.objects.get(&(value as u32)).and_then(|(o, _)| state.boxed.get(o).cloned())
    };
    if ours.is_some() {
        return ours;
    }
    // QueryInterface(IPropertyValue), get_Type, GetString, Release.
    let scratch = ctx.shared.borrow_mut().heap.alloc(32)?;
    let iid = scratch + 16;
    let _ = memory.write_bytes(iid, &guid_bytes(super::iid(Face::Boxed)));
    let _ = memory.write_u64(scratch, 0);
    let qi = super::guest_method(memory, value, 0);
    let mut text = None;
    if qi != 0 && memory.call_guest_at(qi, &[value, u64::from(iid), u64::from(scratch)]).is_some_and(|hr| hr as u32 == 0) {
        let pv = memory.read_ptr(scratch).unwrap_or(0);
        if pv != 0 {
            let _ = memory.write_u64(scratch + 8, 0);
            let get_type = super::guest_method(memory, pv, 6);
            let typed = get_type != 0 && memory.call_guest_at(get_type, &[pv, u64::from(scratch + 8)]).is_some_and(|hr| hr as u32 == 0);
            if typed && memory.read_u32(scratch + 8) == Some(STRING_TYPE) {
                let _ = memory.write_u64(scratch + 8, 0);
                let get_string = super::guest_method(memory, pv, 19);
                if get_string != 0 && memory.call_guest_at(get_string, &[pv, u64::from(scratch + 8)]).is_some_and(|hr| hr as u32 == 0) {
                    let string = memory.read_ptr(scratch + 8).unwrap_or(0);
                    text = Some(crate::win32::nt::hstring_text(memory, string));
                }
            }
            super::hold(memory, pv, 2);
        }
    }
    ctx.shared.borrow_mut().heap.free(scratch);
    text
}

// ── Calls ────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u32, face: Face, method: &str, a: &[u64], count: usize) -> Option<ApiOutcome> {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    // Where the method's result goes (its last argument), null first. The
    // program's outs are at their whole addresses (a 64-bit program's may
    // be above 4 GiB, #2028); `p` is for OTW's own objects and numbers.
    let last = super::methods(face).iter().find(|m| m.0 == method).map_or(0, |m| m.1 - 1);
    let out = arg(last);
    let result = |memory: &mut dyn GuestMemory, va: u32| put_ptr(memory, out, u64::from(va));
    let empty = |memory: &mut dyn GuestMemory| put_ptr(memory, out, 0);

    match face {
        Face::Boxed => {
            let text = ctx.shared.borrow().ext.get::<State>().boxed.get(&object).cloned().unwrap_or_default();
            return match method {
                "get_Type" => {
                    let _ = memory.write_u32_at(arg(1), STRING_TYPE);
                    ok(S_OK)
                }
                "get_IsNumericScalar" => {
                    let _ = memory.write_bytes_at(arg(1), &[0]);
                    ok(S_OK)
                }
                "GetString" => ok(put_hstring(ctx, memory, arg(1), &text)),
                _ => ok(E_NOTIMPL),
            };
        }
        Face::Iterator => {
            let (list, at) = ctx.shared.borrow().ext.get::<State>().iterators.get(&object).copied().unwrap_or((0, 0));
            let (doc, nodes) = list_items(ctx, list);
            return match method {
                "get_Current" => match nodes.get(at as usize) {
                    Some(&node) => {
                        let va = node_pointer(ctx, memory, doc, node, Face::Node);
                        result(memory, va);
                        ok(S_OK)
                    }
                    None => {
                        empty(memory);
                        ok(E_BOUNDS)
                    }
                },
                "get_HasCurrent" => {
                    let _ = memory.write_bytes_at(arg(1), &[u8::from((at as usize) < nodes.len())]);
                    ok(S_OK)
                }
                "MoveNext" => {
                    let next = (at + 1).min(nodes.len() as u32);
                    state(ctx, |s| s.iterators.insert(object, (list, next)));
                    let _ = memory.write_bytes_at(arg(1), &[u8::from((next as usize) < nodes.len())]);
                    ok(S_OK)
                }
                "GetMany" => {
                    let taken = get_many(ctx, memory, doc, &nodes[(at as usize).min(nodes.len())..], arg(1) as u32, arg(2));
                    state(ctx, |s| s.iterators.insert(object, (list, at + taken)));
                    let _ = memory.write_u32_at(arg(3), taken);
                    ok(S_OK)
                }
                _ => ok(E_NOTIMPL),
            };
        }
        Face::NodeList | Face::NamedMap | Face::View | Face::Iterable => {
            let (doc, nodes) = list_items(ctx, object);
            return match method {
                "get_Length" | "get_Size" => {
                    let _ = memory.write_u32_at(arg(1), nodes.len() as u32);
                    ok(S_OK)
                }
                // Past the end: null (Item) or E_BOUNDS (GetAt).
                "Item" | "GetAt" => match nodes.get(arg(1) as u32 as usize) {
                    Some(&node) => {
                        let va = node_pointer(ctx, memory, doc, node, Face::Node);
                        result(memory, va);
                        ok(S_OK)
                    }
                    None => {
                        empty(memory);
                        ok(if method == "GetAt" { E_BOUNDS } else { S_OK })
                    }
                },
                "IndexOf" => {
                    let wanted = node_arg(ctx, p(1));
                    let at = nodes.iter().position(|&n| Some((doc, n)) == wanted);
                    let _ = memory.write_u32_at(arg(2), at.unwrap_or(0) as u32);
                    let _ = memory.write_bytes_at(arg(3), &[u8::from(at.is_some())]);
                    ok(S_OK)
                }
                "GetMany" => {
                    let start = (arg(1) as u32 as usize).min(nodes.len());
                    let taken = get_many(ctx, memory, doc, &nodes[start..], arg(2) as u32, arg(3));
                    let _ = memory.write_u32_at(arg(4), taken);
                    ok(S_OK)
                }
                "First" => {
                    let iterator = new_object(ctx, memory, Class::Iterator);
                    state(ctx, |s| s.iterators.insert(iterator, (object, 0)));
                    result(memory, iterator);
                    ok(S_OK)
                }
                "GetNamedItem" => {
                    let name = text_arg(memory, arg(1));
                    let found = with_doc(ctx, doc, |d| nodes.iter().copied().find(|&n| d.nodes[n].name == name)).flatten();
                    match found {
                        Some(node) => {
                            let va = node_pointer(ctx, memory, doc, node, Face::Node);
                            result(memory, va);
                        }
                        None => empty(memory),
                    }
                    ok(S_OK)
                }
                "SetNamedItem" | "RemoveNamedItem" => {
                    let owner = match ctx.shared.borrow().ext.get::<State>().lists.get(&object) {
                        Some((_, ListOf::Attributes(owner))) => Some(*owner),
                        _ => None,
                    };
                    let Some(owner) = owner else {
                        empty(memory);
                        return ok(E_NOTIMPL);
                    };
                    if method == "SetNamedItem" {
                        set_attribute_node(ctx, memory, doc, owner, p(1), out, count)
                    } else {
                        let name = text_arg(memory, arg(1));
                        let found = with_doc(ctx, doc, |d| d.attribute_node(owner, &name)).flatten();
                        remove_attribute_node(ctx, memory, doc, owner, found, out, count)
                    }
                }
                _ => {
                    empty(memory);
                    ok(E_NOTIMPL)
                }
            };
        }
        _ => {}
    }

    // A node (the document's own, or one in it).
    let Some((doc, node)) = node_of_object(ctx.shared.borrow().ext.get::<State>(), object) else { return ok(E_INVALIDARG) };
    let Some(kind) = with_doc(ctx, doc, |d| d.nodes.get(node).map(|n| n.kind)).flatten() else { return ok(E_INVALIDARG) };
    let give = |memory: &mut dyn GuestMemory, found: Option<usize>, face: Face| {
        let va = found.map_or(0, |n| node_pointer(ctx, memory, doc, n, face));
        result(memory, va);
    };
    let read = |f: &dyn Fn(&Document) -> String| with_doc(ctx, doc, |d| f(d)).unwrap_or_default();
    match method {
        // ── IXmlDocument ──
        "get_Doctype" | "get_DocumentUri" | "GetElementById" => {
            empty(memory);
            ok(S_OK)
        }
        "get_DocumentElement" => {
            let root = with_doc(ctx, doc, |d| d.root()).flatten();
            give(memory, root, Face::Element);
            ok(S_OK)
        }
        "CreateElement" | "CreateTextNode" | "CreateComment" | "CreateAttribute" | "CreateCDataSection" => {
            let text = text_arg(memory, arg(1));
            let (kind, name, value, face) = match method {
                "CreateElement" => (Kind::Element, text.as_str(), "", Face::Element),
                "CreateAttribute" => (Kind::Attribute, text.as_str(), "", Face::Attribute),
                "CreateTextNode" => (Kind::Text, "#text", text.as_str(), Face::Text),
                "CreateCDataSection" => (Kind::CData, "#cdata-section", text.as_str(), Face::Text),
                _ => (Kind::Comment, "#comment", text.as_str(), Face::Comment),
            };
            if matches!(kind, Kind::Element | Kind::Attribute) && name.is_empty() {
                empty(memory);
                return ok(E_INVALIDARG);
            }
            let made = edit(ctx, doc, |d| d.add(kind, name, value));
            give(memory, made, face);
            ok(S_OK)
        }
        "GetElementsByTagName" => {
            let name = text_arg(memory, arg(1));
            let list = new_list(ctx, memory, doc, ListOf::Tag(node, name), Class::NodeList);
            result(memory, list);
            ok(S_OK)
        }
        // ── IXmlNode ──
        "get_NodeValue" => {
            match with_doc(ctx, doc, |d| node_value(d, node)).flatten() {
                Some(text) => {
                    let boxed = new_boxed(ctx, memory, text);
                    result(memory, boxed);
                }
                None => empty(memory),
            }
            ok(S_OK)
        }
        "put_NodeValue" => {
            if matches!(kind, Kind::Element | Kind::Document) {
                return ok(E_INVALIDARG);
            }
            let text = if arg(1) == 0 { Some(String::new()) } else { value_arg(ctx, memory, arg(1)) };
            let Some(text) = text else { return ok(E_INVALIDARG) };
            edit(ctx, doc, |d| d.nodes[node].value = text);
            ok(S_OK)
        }
        "get_NodeType" => {
            let _ = memory.write_u32_at(arg(1), kind as u32);
            ok(S_OK)
        }
        "get_NodeName" | "get_TagName" | "get_Name" => {
            let name = read(&|d| d.nodes[node].name.clone());
            ok(put_hstring(ctx, memory, arg(1), &name))
        }
        "get_ParentNode" => {
            // An attribute has none (it is its element's, not a child).
            let parent = with_doc(ctx, doc, |d| if kind == Kind::Attribute { None } else { d.nodes[node].parent }).flatten();
            give(memory, parent, Face::Node);
            ok(S_OK)
        }
        "get_ChildNodes" | "get_Attributes" => {
            if method == "get_Attributes" && kind != Kind::Element {
                empty(memory);
                return ok(S_OK);
            }
            let (of, class) = if method == "get_ChildNodes" { (ListOf::Children(node), Class::NodeList) } else { (ListOf::Attributes(node), Class::NamedMap) };
            let list = new_list(ctx, memory, doc, of, class);
            result(memory, list);
            ok(S_OK)
        }
        "get_FirstChild" | "get_LastChild" | "get_PreviousSibling" | "get_NextSibling" => {
            let found = with_doc(ctx, doc, |d| {
                let n = &d.nodes[node];
                match method {
                    "get_FirstChild" => n.children.first().copied(),
                    "get_LastChild" => n.children.last().copied(),
                    _ if kind == Kind::Attribute => None,
                    _ => {
                        let siblings = &d.nodes[n.parent?].children;
                        let at = siblings.iter().position(|&c| c == node)?;
                        if method == "get_NextSibling" { siblings.get(at + 1).copied() } else { at.checked_sub(1).map(|i| siblings[i]) }
                    }
                }
            })
            .flatten();
            give(memory, found, Face::Node);
            ok(S_OK)
        }
        "HasChildNodes" => {
            let has = with_doc(ctx, doc, |d| !d.nodes[node].children.is_empty()).unwrap_or(false);
            let _ = memory.write_bytes_at(arg(1), &[u8::from(has)]);
            ok(S_OK)
        }
        "get_OwnerDocument" => {
            // The document's own: null (measured).
            let owner = if node == 0 { 0 } else { interface(ctx, memory, doc, Face::Document, Class::Document) };
            result(memory, owner);
            ok(S_OK)
        }
        "AppendChild" | "InsertBefore" | "ReplaceChild" | "RemoveChild" => {
            let child = node_arg(ctx, p(1));
            if arg(1) == 0 || child.is_none() {
                empty(memory);
                return ok(E_INVALIDARG);
            }
            let (child_doc, child) = child.unwrap();
            if child_doc != doc {
                empty(memory);
                return ok(WRONG_DOCUMENT);
            }
            let reference = if matches!(method, "InsertBefore" | "ReplaceChild") && arg(2) != 0 {
                match node_arg(ctx, p(2)) {
                    Some((d, n)) if d == doc => Some(n),
                    _ => {
                        empty(memory);
                        return ok(NOT_A_CHILD);
                    }
                }
            } else {
                None
            };
            let outcome = edit(ctx, doc, |d| match method {
                "AppendChild" => insert(d, node, child, None).map(|_| child),
                "InsertBefore" => insert(d, node, child, reference).map(|_| child),
                "RemoveChild" => {
                    if d.nodes[child].parent != Some(node) || !d.nodes[node].children.contains(&child) {
                        return Err(NOT_A_CHILD);
                    }
                    d.detach(child);
                    Ok(child)
                }
                _ => {
                    let Some(old) = reference else { return Err(E_INVALIDARG) };
                    insert(d, node, child, Some(old))?;
                    d.detach(old);
                    Ok(old)
                }
            });
            match outcome {
                Some(Ok(n)) => {
                    give(memory, Some(n), Face::Node);
                    ok(S_OK)
                }
                Some(Err(error)) => {
                    empty(memory);
                    ok(error)
                }
                None => ok(E_INVALIDARG),
            }
        }
        "CloneNode" => {
            if node == 0 {
                empty(memory);
                return ok(E_NOTIMPL);
            }
            let deep = arg(1) & 0xFF != 0;
            let copy = edit(ctx, doc, |d| clone_node(d, node, deep));
            give(memory, copy, Face::Node);
            ok(S_OK)
        }
        "get_NamespaceUri" => {
            empty(memory);
            ok(S_OK)
        }
        "get_LocalName" | "get_Prefix" => {
            let name = read(&|d| d.nodes[node].name.clone());
            let part = if !matches!(kind, Kind::Element | Kind::Attribute) {
                None
            } else if method == "get_LocalName" {
                Some(xml::local(&name).to_string())
            } else {
                name.split_once(':').map(|(prefix, _)| prefix.to_string())
            };
            match part {
                Some(text) => {
                    let boxed = new_boxed(ctx, memory, text);
                    result(memory, boxed);
                }
                None => empty(memory),
            }
            ok(S_OK)
        }
        "Normalize" => ok(S_OK),
        // ── IXmlNodeSelector ──
        "SelectSingleNode" | "SelectNodes" => {
            let expression = text_arg(memory, arg(1));
            let found = with_doc(ctx, doc, |d| d.select(node, &expression)).unwrap_or_else(|| Err(String::new()));
            match found {
                Ok(nodes) if method == "SelectSingleNode" => {
                    give(memory, nodes.first().copied(), Face::Node);
                    ok(S_OK)
                }
                Ok(nodes) => {
                    let list = new_list(ctx, memory, doc, ListOf::Fixed(nodes), Class::NodeList);
                    result(memory, list);
                    ok(S_OK)
                }
                Err(_) => {
                    empty(memory);
                    ok(E_INVALIDARG)
                }
            }
        }
        // ── IXmlNodeSerializer ──
        "GetXml" => {
            let text = read(&|d| if node == 0 { d.root().map(|r| d.xml(r)).unwrap_or_default() } else { d.xml(node) });
            ok(put_hstring(ctx, memory, arg(1), &text))
        }
        "get_InnerText" => {
            let text = read(&|d| d.text(node));
            ok(put_hstring(ctx, memory, arg(1), &text))
        }
        "put_InnerText" => {
            let text = text_arg(memory, arg(1));
            edit(ctx, doc, |d| d.set_text(node, &text));
            ok(S_OK)
        }
        // ── IXmlElement ──
        "GetAttribute" => {
            let name = text_arg(memory, arg(1));
            let value = read(&|d| d.attribute(node, &name).unwrap_or("").to_string());
            ok(put_hstring(ctx, memory, arg(2), &value))
        }
        "SetAttribute" => {
            let (name, value) = (text_arg(memory, arg(1)), text_arg(memory, arg(2)));
            if name.is_empty() {
                return ok(E_INVALIDARG);
            }
            edit(ctx, doc, |d| d.set_attribute(node, &name, &value));
            ok(S_OK)
        }
        "RemoveAttribute" => {
            let name = text_arg(memory, arg(1));
            edit(ctx, doc, |d| d.remove_attribute(node, &name));
            ok(S_OK)
        }
        "GetAttributeNode" => {
            let name = text_arg(memory, arg(1));
            let found = with_doc(ctx, doc, |d| d.attribute_node(node, &name)).flatten();
            give(memory, found, Face::Attribute);
            ok(S_OK)
        }
        "SetAttributeNode" => set_attribute_node(ctx, memory, doc, node, p(1), out, count),
        "RemoveAttributeNode" => {
            let attribute = node_arg(ctx, p(1)).filter(|(d, _)| *d == doc).map(|(_, n)| n);
            remove_attribute_node(ctx, memory, doc, node, attribute, out, count)
        }
        // ── IXmlAttribute ──
        "get_Specified" => {
            let _ = memory.write_bytes_at(arg(1), &[1]);
            ok(S_OK)
        }
        "get_Value" | "get_Data" => {
            let value = read(&|d| d.nodes[node].value.clone());
            ok(put_hstring(ctx, memory, arg(1), &value))
        }
        "put_Value" | "put_Data" => {
            let value = text_arg(memory, arg(1));
            edit(ctx, doc, |d| d.nodes[node].value = value);
            ok(S_OK)
        }
        // ── IXmlCharacterData, IXmlText ──
        "get_Length" => {
            let length = read(&|d| d.nodes[node].value.clone()).encode_utf16().count();
            let _ = memory.write_u32_at(arg(1), length as u32);
            ok(S_OK)
        }
        "SubstringData" => {
            let u = units(&read(&|d| d.nodes[node].value.clone()));
            let offset = arg(1) as u32 as usize;
            if offset > u.len() {
                return ok(E_INVALIDARG);
            }
            let end = offset.saturating_add(arg(2) as u32 as usize).min(u.len());
            ok(put_hstring(ctx, memory, arg(3), &String::from_utf16_lossy(&u[offset..end])))
        }
        "AppendData" | "InsertData" | "DeleteData" | "ReplaceData" => {
            let value = read(&|d| d.nodes[node].value.clone());
            let length = value.encode_utf16().count() as u32;
            let edited = match method {
                "AppendData" => splice(&value, length, 0, &text_arg(memory, arg(1))),
                "InsertData" => splice(&value, arg(1) as u32, 0, &text_arg(memory, arg(2))),
                "DeleteData" => splice(&value, arg(1) as u32, arg(2) as u32, ""),
                _ => splice(&value, arg(1) as u32, arg(2) as u32, &text_arg(memory, arg(3))),
            };
            let Some(edited) = edited else { return ok(E_INVALIDARG) };
            edit(ctx, doc, |d| d.nodes[node].value = edited);
            ok(S_OK)
        }
        "SplitText" => {
            let value = read(&|d| d.nodes[node].value.clone());
            let u = units(&value);
            let at = arg(1) as u32 as usize;
            if at > u.len() {
                empty(memory);
                return ok(E_INVALIDARG);
            }
            let (head, tail) = (String::from_utf16_lossy(&u[..at]), String::from_utf16_lossy(&u[at..]));
            let made = edit(ctx, doc, |d| {
                d.nodes[node].value = head;
                let name = d.nodes[node].name.clone();
                let rest = d.add(kind, &name, &tail);
                if let Some(parent) = d.nodes[node].parent {
                    let next = d.nodes[parent].children.iter().position(|&c| c == node).and_then(|i| d.nodes[parent].children.get(i + 1).copied());
                    match next {
                        Some(n) => d.insert_before(parent, rest, n),
                        None => d.append(parent, rest),
                    }
                }
                rest
            });
            give(memory, made, Face::Text);
            ok(S_OK)
        }
        // The namespaces' (no toast uses them), a fragment, an entity
        // reference, a processing instruction, ImportNode,
        // put_Prefix, get_Implementation.
        _ => {
            if last > 0 && (method.starts_with("get_") || method.starts_with("Get") || method.starts_with("Create") || method.starts_with("Select") || method.starts_with("Set") || method.starts_with("Remove") || method == "ImportNode") {
                empty(memory);
            }
            ok(E_NOTIMPL)
        }
    }
}

fn with_doc<R>(ctx: &ApiContext, doc: u32, f: impl FnOnce(&Document) -> R) -> Option<R> {
    ctx.shared.borrow().ext.get::<State>().documents.get(&doc).map(f)
}

fn edit<R>(ctx: &ApiContext, doc: u32, f: impl FnOnce(&mut Document) -> R) -> Option<R> {
    state(ctx, |s| s.documents.get_mut(&doc).map(f))
}

/// A list's document and nodes, now.
fn list_items(ctx: &ApiContext, list: u32) -> (u32, Vec<usize>) {
    let s = ctx.shared.borrow();
    let state = s.ext.get::<State>();
    let Some((doc, of)) = state.lists.get(&list) else { return (0, Vec::new()) };
    (*doc, state.documents.get(doc).map(|d| items(d, of)).unwrap_or_default())
}

/// `GetMany`: up to `capacity` of `nodes` into the program's array.
fn get_many(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, nodes: &[usize], capacity: u32, array: u64) -> u32 {
    let size = u64::from(memory.ptr_size());
    let taken = nodes.len().min(capacity as usize);
    for (i, &node) in nodes[..taken].iter().enumerate() {
        let va = node_pointer(ctx, memory, doc, node, Face::Node);
        let _ = memory.write_ptr_at(array + size * i as u64, u64::from(va));
    }
    taken as u32
}

/// `SetAttributeNode`, `SetNamedItem`: an attribute of the document
/// (made by `CreateAttribute`, or another element's) on `element`; the
/// one of its name it replaces is the result.
fn set_attribute_node(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, element: usize, pointer: u32, out: u64, count: usize) -> Option<ApiOutcome> {
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let Some((d, attribute)) = node_arg(ctx, pointer) else {
        put_ptr(memory, out, 0);
        return ok(E_INVALIDARG);
    };
    if d != doc {
        put_ptr(memory, out, 0);
        return ok(WRONG_DOCUMENT);
    }
    let replaced = edit(ctx, doc, |d| {
        if d.nodes[attribute].kind != Kind::Attribute || d.nodes[element].kind != Kind::Element {
            return Err(E_INVALIDARG);
        }
        let name = d.nodes[attribute].name.clone();
        let old = d.attribute_node(element, &name).filter(|&o| o != attribute);
        if let Some(from) = d.nodes[attribute].parent {
            d.nodes[from].attributes.retain(|&a| a != attribute);
        }
        match old {
            Some(o) => {
                let at = d.nodes[element].attributes.iter().position(|&a| a == o).unwrap_or(0);
                d.nodes[element].attributes[at] = attribute;
                d.nodes[o].parent = None;
            }
            None if !d.nodes[element].attributes.contains(&attribute) => d.nodes[element].attributes.push(attribute),
            None => {}
        }
        d.nodes[attribute].parent = Some(element);
        Ok(old)
    });
    match replaced {
        Some(Ok(old)) => {
            let va = old.map_or(0, |o| node_pointer(ctx, memory, doc, o, Face::Attribute));
            put_ptr(memory, out, u64::from(va));
            ok(S_OK)
        }
        Some(Err(error)) => {
            put_ptr(memory, out, 0);
            ok(error)
        }
        None => ok(E_INVALIDARG),
    }
}

/// `RemoveAttributeNode`, `RemoveNamedItem`: the attribute off its
/// element, and the result.
fn remove_attribute_node(ctx: &ApiContext, memory: &mut dyn GuestMemory, doc: u32, element: usize, attribute: Option<usize>, out: u64, count: usize) -> Option<ApiOutcome> {
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let removed = attribute.and_then(|a| {
        edit(ctx, doc, |d| {
            let had = d.nodes[element].attributes.contains(&a);
            d.nodes[element].attributes.retain(|&x| x != a);
            d.nodes[a].parent = None;
            had
        })
    });
    if removed == Some(true) {
        let va = node_pointer(ctx, memory, doc, attribute.unwrap(), Face::Attribute);
        put_ptr(memory, out, u64::from(va));
        ok(S_OK)
    } else {
        put_ptr(memory, out, 0);
        ok(NOT_A_CHILD)
    }
}
