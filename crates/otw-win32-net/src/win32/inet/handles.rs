//! A process's HINTERNETs: sessions (`InternetOpen`), connections to a
//! server (`InternetConnect`) and requests (`HttpOpenRequest`,
//! `InternetOpenUrl`), each with the options set on it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;
use std::fmt;

use super::client::{Body, Proxy};
use super::http::{Headers, ResponseHead};
use super::url::HttpUrl;

/// INTERNET_HANDLE_TYPE_*.
pub const TYPE_INTERNET: u32 = 1;
pub const TYPE_CONNECT_HTTP: u32 = 3;
pub const TYPE_HTTP_REQUEST: u32 = 13;

pub struct Session {
    pub agent: String,
    pub proxy: Proxy,
    pub flags: u32,
    /// The status callback set (InternetSetStatusCallback).
    pub callback: u64,
}

pub struct Connect {
    pub session: u32,
    pub host: String,
    /// The port asked for (0: the scheme's).
    pub port: u16,
    pub user: String,
    pub password: String,
    /// INTERNET_OPTION_PROXY_USERNAME and _PASSWORD (#1005): its
    /// requests take them.
    pub proxy_user: String,
    pub proxy_password: String,
    pub flags: u32,
}

/// Where a request is.
pub enum Stage {
    /// Opened: headers may be added.
    Opened,
    /// HttpSendRequestEx: the body being written (InternetWriteFile).
    Writing(Vec<u8>),
    /// Sent, and the response's head received.
    Answered(Box<Answer>),
    /// Busy on another thread (a call waiting for the network).
    Busy,
}

/// A response, as a request has it.
pub struct Answer {
    pub head: ResponseHead,
    pub url: HttpUrl,
    pub body: Body,
}

pub struct Request {
    /// Its connection (none for InternetOpenUrl's, which has its own).
    pub connect: Option<u32>,
    pub session: u32,
    pub verb: String,
    pub url: HttpUrl,
    pub version: String,
    pub headers: Headers,
    pub flags: u32,
    pub stage: Stage,
    /// INTERNET_OPTION_PROXY_USERNAME and _PASSWORD (#1005).
    pub proxy_user: String,
    pub proxy_password: String,
}

pub enum Item {
    Session(Session),
    Connect(Connect),
    Request(Request),
}

impl Item {
    pub fn kind(&self) -> u32 {
        match self {
            Item::Session(_) => TYPE_INTERNET,
            Item::Connect(_) => TYPE_CONNECT_HTTP,
            Item::Request(_) => TYPE_HTTP_REQUEST,
        }
    }

    pub fn parent(&self) -> u32 {
        match self {
            Item::Session(_) => 0,
            Item::Connect(c) => c.session,
            Item::Request(r) => r.connect.unwrap_or(r.session),
        }
    }
}

/// A handle's entry: what it is, its options and its context value.
pub struct Entry {
    pub item: Item,
    /// DWORD options set (INTERNET_OPTION_*), looked up from the handle
    /// up through its parents.
    pub options: HashMap<u32, u32>,
    pub context: u64,
    /// The status callback InternetSetStatusCallback set on it, whole (a
    /// 64-bit program's is above 4 GiB, #2028).
    pub callback: u64,
}

/// A HINTERNET a program hands back, whole: OTW's are below 4 GiB, so one
/// above is none of them (u32::MAX, never one: they are multiples of 4),
/// though its low half may be one, which it must not close or use (OTW's
/// choice: ERROR_INVALID_HANDLE, as for any handle it never gave, #2028).
pub fn handle_arg(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[derive(Default)]
pub struct Handles {
    next: u32,
    pub entries: HashMap<u32, Entry>,
}

impl fmt::Debug for Handles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Handles({} open)", self.entries.len())
    }
}

impl Handles {
    pub fn add(&mut self, item: Item, context: u64) -> u32 {
        // HINTERNETs look like Windows' (small, multiples of 4), apart
        // from kernel handles.
        self.next = if self.next == 0 { 0x00CC_0004 } else { self.next + 4 };
        let handle = self.next;
        self.entries.insert(handle, Entry { item, options: HashMap::new(), context, callback: 0 });
        handle
    }

    pub fn get(&self, handle: u32) -> Option<&Entry> {
        self.entries.get(&handle)
    }

    pub fn get_mut(&mut self, handle: u32) -> Option<&mut Entry> {
        self.entries.get_mut(&handle)
    }

    /// An option set on the handle or one of its parents.
    pub fn option(&self, handle: u32, option: u32) -> Option<u32> {
        let mut at = handle;
        for _ in 0..4 {
            let entry = self.entries.get(&at)?;
            if let Some(&value) = entry.options.get(&option) {
                return Some(value);
            }
            at = entry.item.parent();
        }
        None
    }

    /// Close a handle and those under it (a session's connections and
    /// their requests). (A program's, whole: [`handle_arg`].)
    pub fn close(&mut self, handle: u32) -> bool {
        if self.entries.remove(&handle).is_none() {
            return false;
        }
        let children: Vec<u32> = self.entries.iter().filter(|(_, e)| e.item.parent() == handle).map(|(&h, _)| h).collect();
        for child in children {
            self.close(child);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;

    #[test]
    fn options_are_inherited_and_closing_a_session_closes_its_children() {
        let mut handles = Handles::default();
        let session = handles.add(Item::Session(Session { agent: "a".into(), proxy: Proxy::Direct, flags: 0, callback: 0 }), 0);
        let connect = handles.add(
            Item::Connect(Connect { session, host: "h".into(), port: 0, user: String::new(), password: String::new(), proxy_user: String::new(), proxy_password: String::new(), flags: 0 }),
            7,
        );
        assert_eq!(session, 0x00CC_0004);
        assert_eq!(connect, 0x00CC_0008);
        handles.get_mut(session).unwrap().options.insert(6, 5000);
        assert_eq!(handles.option(connect, 6), Some(5000));
        handles.get_mut(connect).unwrap().options.insert(6, 100);
        assert_eq!(handles.option(connect, 6), Some(100));
        assert_eq!(handles.option(connect, 2), None);
        assert_eq!(handles.get(connect).unwrap().item.kind(), TYPE_CONNECT_HTTP);
        assert!(handles.close(session));
        assert!(handles.get(connect).is_none());
        assert!(!handles.close(session));
    }
}
