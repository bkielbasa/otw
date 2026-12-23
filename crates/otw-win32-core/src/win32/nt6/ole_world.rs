//! A program's OLE objects for the tests of `moniker` and `oleobj`: the
//! probe objects of `scripts/windows-oracle/ole1624.c` (an object with
//! IOleObject, IPersistStorage, IPersistStream, IDataObject,
//! IRunnableObject, IOleItemContainer and, if asked, IOleCache; an
//! IUnknown-only one; class objects; a display-name parser; a client
//! site), streams and storages, each call logged in the probe's words so
//! a test compares the log with the probe's `log=`. A 64-bit program's
//! objects are above 4 GiB.

// (A fixture: not every test uses every part of it.)
#![allow(dead_code)]

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::BTreeMap;

use super::testing::Sparse;
use crate::win32::{ApiContext, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_NOTIMPL: u64 = 0x8000_4001;
const OLE_S_USEREG: u64 = 0x0004_0000;
const MK_E_NOSTORAGE: u64 = 0x8004_01ED;
const STG_E_FILENOTFOUND: u64 = 0x8003_0002;
const DV_E_FORMATETC: u64 = 0x8004_0064;

/// The probe's classes: {16241624-1624-1624-1624-1624162416NN}.
pub const fn probe_clsid(n: u8) -> [u8; 16] {
    [0x24, 0x16, 0x24, 0x16, 0x24, 0x16, 0x24, 0x16, 0x16, 0x24, 0x16, 0x24, 0x16, 0x24, 0x16, n]
}
pub const CLSID_P1: [u8; 16] = probe_clsid(0x01);
pub const CLSID_P2: [u8; 16] = probe_clsid(0x02);
pub const CLSID_P3: [u8; 16] = probe_clsid(0x03);
pub const CLSID_PX: [u8; 16] = probe_clsid(0x99);

const fn iid(a: u8, b: u8) -> [u8; 16] {
    [a, b, 0, 0, 0, 0, 0, 0, 0xC0, 0, 0, 0, 0, 0, 0, 0x46]
}

/// The IIDs the probe names.
pub const NAMES: &[([u8; 16], &str)] = &[
    (iid(0, 0), "IUnknown"),
    (iid(0x12, 1), "IOleObject"),
    (iid(0x0A, 1), "IPersistStorage"),
    (iid(0x09, 1), "IPersistStream"),
    (iid(0x0C, 1), "IPersist"),
    (iid(0x0E, 1), "IDataObject"),
    (iid(0x26, 1), "IRunnableObject"),
    (iid(0x1E, 1), "IOleCache"),
    (iid(0x1C, 1), "IOleItemContainer"),
    (iid(0x1B, 1), "IOleContainer"),
    (iid(0x1A, 1), "IParseDisplayName"),
    (iid(1, 0), "IClassFactory"),
    (iid(0x40, 1), "IClassActivator"),
    (iid(0x1D, 1), "IOleLink"),
    (iid(0x0F, 0), "IMoniker"),
    (iid(0x0B, 0), "IStorage"),
    (iid(0x0C, 0), "IStream"),
    (iid(0x18, 1), "IOleClientSite"),
];

pub fn iid_of(name: &str) -> [u8; 16] {
    NAMES.iter().find(|(_, n)| *n == name).map(|(i, _)| *i).unwrap_or_else(|| panic!("{name}"))
}

fn name_of(iid: &[u8; 16]) -> String {
    NAMES.iter().find(|(i, _)| i == iid).map_or_else(|| crate::win32::shell::guid_text(iid), |(_, n)| (*n).to_owned())
}

/// The interfaces of a probe object, in their order after its address.
const VIEWS: [&str; 7] = ["ole", "ps", "pstm", "data", "run", "cont", "cache"];

#[derive(Debug, Clone, PartialEq)]
pub enum Fake {
    /// A probe object: `full` 0 (IUnknown only), 1, 2 (with IOleCache).
    Object { id: u32, full: u8, site: u64 },
    /// A class object making objects of `full`; with IParseDisplayName
    /// (the parser) if `parse`.
    Factory { name: &'static str, full: u8, parse: bool },
    Parser,
    Site,
    Stream { data: Vec<u8>, pos: usize },
    Storage { clsid: [u8; 16], streams: BTreeMap<String, u64> },
    /// The probe's data object: its formats; the object whose
    /// IPersistStorage it answers (0: none); whether GetDataHere fills a
    /// storage (`g_fill`).
    Data { formats: Vec<u16>, persist: u64, fill: bool },
    /// Its format enumerator.
    Fmts { formats: Vec<u16>, at: usize },
}

pub struct World {
    pub ctx: ApiContext,
    low: Sparse,
    high: BTreeMap<u64, u8>,
    pub fakes: BTreeMap<u64, Fake>,
    pub refs: BTreeMap<u64, i64>,
    pub log: Vec<String>,
    next: u64,
    next_id: u32,
    /// GetMiscStatus's answer.
    pub misc: u32,
    pub parser: u64,
    funcs: u64,
}

/// Where a fake's methods are: `funcs + kind * 0x1000 + slot * 8` (above
/// 4 GiB for a 64-bit program).
const FUNCS64: u64 = 0x7_0000_0000;
const FUNCS32: u64 = 0x6000_0000;

impl World {
    /// A 64-bit (`ptr` 8, its objects above 4 GiB) or 32-bit program.
    pub fn new(ptr: u32) -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let next = if ptr == 8 { 0x2_0000_0000 } else { 0x0800_0000 };
        let mut world = World { ctx, low: Sparse::new(ptr), high: BTreeMap::new(), fakes: BTreeMap::new(), refs: BTreeMap::new(), log: Vec::new(), next, next_id: 0, misc: 0, parser: 0, funcs: if ptr == 8 { FUNCS64 } else { FUNCS32 } };
        world.parser = world.add(Fake::Parser);
        world
    }

    fn put_ptr(&mut self, at: u64, value: u64) {
        let size = self.ptr_size() as usize;
        let _ = self.write_bytes_at(at, &value.to_le_bytes()[..size]);
    }

    pub fn ptr(&mut self, at: u64) -> u64 {
        super::typeinfo::read_ptr(self, at)
    }

    /// A fake at a new address, its interfaces' vtables written.
    pub fn add(&mut self, fake: Fake) -> u64 {
        let at = self.next;
        self.next += 0x100;
        let views = if matches!(fake, Fake::Object { .. }) { VIEWS.len() } else { 1 };
        let size = u64::from(self.ptr_size());
        for view in 0..views as u64 {
            let kind = self.kind_number(&fake) + view;
            let vtable = self.funcs + kind * 0x1000;
            self.put_ptr(at + view * size, vtable);
            for slot in 0..32 {
                self.put_ptr(vtable + slot * size, vtable + slot * 8 + 0x800);
            }
        }
        self.fakes.insert(at, fake);
        self.refs.insert(at, 1);
        at
    }

    fn kind_number(&self, fake: &Fake) -> u64 {
        match fake {
            Fake::Object { .. } => 0,
            Fake::Factory { .. } => 10,
            Fake::Parser => 11,
            Fake::Site => 12,
            Fake::Stream { .. } => 13,
            Fake::Storage { .. } => 14,
            Fake::Data { .. } => 15,
            Fake::Fmts { .. } => 16,
        }
    }

    /// A new probe object (`obj{id}`).
    pub fn object(&mut self, full: u8) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.add(Fake::Object { id, full, site: 0 })
    }

    pub fn stream(&mut self, data: &[u8]) -> u64 {
        self.add(Fake::Stream { data: data.to_vec(), pos: 0 })
    }

    pub fn storage(&mut self) -> u64 {
        self.add(Fake::Storage { clsid: [0; 16], streams: BTreeMap::new() })
    }

    /// The probe's data object of `formats`.
    pub fn data(&mut self, formats: &[u16], persist: u64, fill: bool) -> u64 {
        self.add(Fake::Data { formats: formats.to_vec(), persist, fill })
    }

    /// RegisterClipboardFormat's number of `name`.
    pub fn format(&mut self, name: &str) -> u16 {
        crate::win32::xmsg::format_number(&mut self.ctx.shared.borrow_mut().gui.atoms, name) as u16
    }

    /// How the probe prints a clipboard format: a registered one's name.
    pub fn cf_name(&self, cf: u16) -> String {
        if cf >= 0xC000 {
            if let Some(name) = self.ctx.shared.borrow().gui.atoms.get(usize::from(cf - 0xC000)) {
                return name.clone();
            }
        }
        cf.to_string()
    }

    /// A FORMATETC's format, tymed, aspect and index.
    pub fn formatetc(&mut self, at: u64) -> (u16, u32, u32, i32) {
        let size = u64::from(self.ptr_size());
        let b = self.read_bytes_at(at, (2 * size + 12) as usize).unwrap();
        let dword = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let s = 2 * size as usize;
        (u16::from_le_bytes([b[0], b[1]]), dword(s + 8), dword(s), dword(s + 4) as i32)
    }

    /// The streams of a fake storage: name and bytes.
    pub fn storage_streams(&self, storage: u64) -> Vec<(String, Vec<u8>)> {
        match &self.fakes[&storage] {
            Fake::Storage { streams, .. } => streams.iter().map(|(name, &s)| (name.clone(), self.stream_data(s))).collect(),
            other => panic!("{other:?}"),
        }
    }

    pub fn stream_data(&self, stream: u64) -> Vec<u8> {
        match &self.fakes[&stream] {
            Fake::Stream { data, .. } => data.clone(),
            other => panic!("{other:?}"),
        }
    }

    pub fn rewind(&mut self, stream: u64) {
        if let Some(Fake::Stream { pos, .. }) = self.fakes.get_mut(&stream) {
            *pos = 0;
        }
    }

    pub fn storage_class(&self, storage: u64) -> [u8; 16] {
        match &self.fakes[&storage] {
            Fake::Storage { clsid, .. } => *clsid,
            other => panic!("{other:?}"),
        }
    }

    /// A class object of `clsid` registered as CoRegisterClassObject keeps it.
    pub fn register(&mut self, clsid: [u8; 16], name: &'static str, full: u8, parse: bool) -> u64 {
        let factory = self.add(Fake::Factory { name, full, parse });
        let cookie = self.ctx.shared.borrow_mut().alloc_handle();
        self.ctx.shared.borrow_mut().class_objects.push(crate::win32::com::ClassObject { clsid, object: factory, cookie });
        factory
    }

    /// The log since the last look, `;`-joined as the probe prints it.
    pub fn take_log(&mut self) -> String {
        let log = std::mem::take(&mut self.log);
        if log.is_empty() {
            "-".to_owned()
        } else {
            log.join(";")
        }
    }

    /// The fake and view `this` points at.
    fn view_of(&self, this: u64) -> Option<(u64, usize)> {
        let size = u64::from(self.low.ptr_size());
        let base = self.fakes.range(..=this).next_back().map(|(&at, _)| at)?;
        let view = (this - base) / size;
        (view < VIEWS.len() as u64).then_some((base, view as usize))
    }

    /// How the probe names an object: `obj3.ole`, `factory1`, ...
    pub fn who(&self, this: u64) -> String {
        if this == 0 {
            return "null".to_owned();
        }
        let Some((base, view)) = self.view_of(this) else { return "other".to_owned() };
        match &self.fakes[&base] {
            Fake::Object { id, .. } => format!("obj{id}.{}", VIEWS[view]),
            Fake::Factory { name, .. } => (*name).to_owned(),
            Fake::Site => "site".to_owned(),
            Fake::Parser => "parser".to_owned(),
            Fake::Data { .. } => "data".to_owned(),
            Fake::Fmts { .. } => "fmts".to_owned(),
            _ => "other".to_owned(),
        }
    }

    fn guid(&mut self, at: u64) -> [u8; 16] {
        self.read_bytes_at(at, 16).unwrap().try_into().unwrap()
    }

    fn wide(&mut self, at: u64) -> String {
        String::from_utf16_lossy(&super::guidstr::read_wide(self, at))
    }

    fn add_ref(&mut self, base: u64) -> u64 {
        let refs = self.refs.entry(base).or_insert(0);
        *refs += 1;
        *refs as u64
    }

    /// QueryInterface of a fake: the probe's answers, logged.
    fn query(&mut self, base: u64, label: String, riid: u64, out: u64) -> u64 {
        let iid = self.guid(riid);
        let name = name_of(&iid);
        // (The probe names an object's QueryInterface by its first view.)
        let label = match self.fakes[&base] {
            Fake::Object { id, .. } => format!("obj{id}.ole"),
            _ => label,
        };
        self.log.push(format!("{label}:QI({name})"));
        let size = u64::from(self.ptr_size());
        let found = match self.fakes[&base].clone() {
            Fake::Object { full, .. } => {
                let view = match name.as_str() {
                    "IUnknown" => Some(0),
                    _ if full == 0 => None,
                    "IOleObject" => Some(0),
                    "IPersistStorage" | "IPersist" => Some(1),
                    "IPersistStream" => Some(2),
                    "IDataObject" => Some(3),
                    "IRunnableObject" => Some(4),
                    "IOleItemContainer" | "IOleContainer" | "IParseDisplayName" => Some(5),
                    "IOleCache" if full == 2 => Some(6),
                    _ => None,
                };
                view.map(|v| base + v * size)
            }
            Fake::Factory { parse, .. } => match name.as_str() {
                "IUnknown" | "IClassFactory" => Some(base),
                "IParseDisplayName" if parse => Some(self.parser),
                _ => None,
            },
            Fake::Parser => matches!(name.as_str(), "IUnknown" | "IParseDisplayName").then_some(base),
            Fake::Site => matches!(name.as_str(), "IUnknown" | "IOleClientSite").then_some(base),
            Fake::Stream { .. } => matches!(name.as_str(), "IUnknown" | "IStream").then_some(base),
            Fake::Storage { .. } => matches!(name.as_str(), "IUnknown" | "IStorage").then_some(base),
            Fake::Fmts { .. } => Some(base),
            Fake::Data { persist, .. } => match name.as_str() {
                "IUnknown" | "IDataObject" => Some(base),
                "IPersistStorage" if persist != 0 => {
                    self.add_ref(persist);
                    self.put_ptr(out, persist + size);
                    return S_OK;
                }
                _ => None,
            },
        };
        self.put_ptr(out, found.unwrap_or(0));
        match found {
            Some(_) => {
                self.add_ref(base);
                S_OK
            }
            None => E_NOINTERFACE,
        }
    }

    fn method(&mut self, kind: u64, slot: u64, a: &[u64]) -> u64 {
        let this = a[0];
        let arg = |i: usize| a.get(i).copied().unwrap_or(0);
        let Some((base, _)) = self.view_of(this) else { return E_NOTIMPL };
        let label = self.who(this);
        let short = label.split('.').next().unwrap_or("").to_owned();
        match slot {
            0 => return self.query(base, label, arg(1), arg(2)),
            1 => return self.add_ref(base),
            2 => {
                let refs = self.refs.entry(base).or_insert(1);
                *refs -= 1;
                return *refs as u64;
            }
            _ => {}
        }
        match (kind, slot) {
            // IOleObject
            (0, 3) => {
                let site = arg(1);
                self.log.push(format!("{short}:SetClientSite({})", self.who(site)));
                if let Some(Fake::Object { site: s, .. }) = self.fakes.get_mut(&base) {
                    *s = site;
                }
                S_OK
            }
            (0, 6) => {
                self.log.push(format!("{short}:Close({})", arg(1)));
                S_OK
            }
            (0, 15) => {
                self.log.push(format!("{short}:GetUserClassID"));
                let _ = self.write_bytes_at(arg(1), &CLSID_P1);
                S_OK
            }
            (0, 22) => {
                self.log.push(format!("{short}:GetMiscStatus({})", arg(1)));
                let misc = self.misc;
                let _ = self.write_bytes_at(arg(2), &misc.to_le_bytes());
                S_OK
            }
            // IPersistStorage
            (1, 3) => {
                self.log.push(format!("{short}:PS.GetClassID"));
                let _ = self.write_bytes_at(arg(1), &CLSID_P1);
                S_OK
            }
            (1, 5) | (1, 6) => {
                let what = if slot == 5 { "InitNew" } else { "Load" };
                self.log.push(format!("{short}:PS.{what}({})", if arg(1) == 0 { "null" } else { "stg" }));
                S_OK
            }
            (1, 7) => {
                self.log.push(format!("{short}:PS.Save({},{})", if arg(1) == 0 { "null" } else { "stg" }, arg(2) as u32));
                S_OK
            }
            (1, 8) => {
                self.log.push(format!("{short}:PS.SaveCompleted({})", if arg(1) == 0 { "null" } else { "stg" }));
                S_OK
            }
            // IPersistStream
            (2, 3) => {
                self.log.push(format!("{short}:PSM.GetClassID"));
                let _ = self.write_bytes_at(arg(1), &CLSID_P1);
                S_OK
            }
            (2, 5) => {
                let (got, text) = self.read_stream(arg(1), 4);
                self.log.push(format!("{short}:PSM.Load({got}:{text})"));
                S_OK
            }
            (2, 6) => {
                self.log.push(format!("{short}:PSM.Save({})", arg(2) as u32));
                self.write_stream(arg(1), b"P624");
                S_OK
            }
            // IDataObject
            (3, 8) => {
                self.log.push(format!("{short}:EnumFormatEtc({})", arg(1)));
                self.put_ptr(arg(2), 0);
                OLE_S_USEREG
            }
            // IRunnableObject
            (4, 4) => {
                self.log.push(format!("{short}:Run({})", if arg(1) == 0 { "null" } else { "bc" }));
                S_OK
            }
            (4, 5) => {
                self.log.push(format!("{short}:IsRunning"));
                1
            }
            (4, 6) => {
                self.log.push(format!("{short}:LockRunning({},{})", arg(1) as u32, arg(2) as u32));
                S_OK
            }
            (4, 7) => {
                self.log.push(format!("{short}:SetContainedObject({})", arg(1) as u32));
                S_OK
            }
            // IOleItemContainer (an IParseDisplayName that parses none)
            (5, 3) => {
                let name = self.wide(arg(2));
                self.log.push(format!("{short}:ParseDisplayName({name})"));
                let _ = self.write_bytes_at(arg(3), &0u32.to_le_bytes());
                self.put_ptr(arg(4), 0);
                E_NOTIMPL
            }
            (5, 5) => {
                self.log.push(format!("{short}:LockContainer({})", arg(1) as u32));
                S_OK
            }
            (5, 6) => {
                let (item, iid) = (self.wide(arg(1)), self.guid(arg(4)));
                self.log.push(format!("{short}:GetObject({item},{},{},{})", arg(2), if arg(3) == 0 { "null" } else { "bc" }, name_of(&iid)));
                if item.eq_ignore_ascii_case("Missing") {
                    self.put_ptr(arg(5), 0);
                    return 0x8004_01E5; // MK_E_NOOBJECT
                }
                let object = self.object(1);
                self.refs.insert(object, 0);
                let label = self.who(object);
                self.query(object, label, arg(4), arg(5))
            }
            (5, 7) => {
                let (item, iid) = (self.wide(arg(1)), self.guid(arg(3)));
                self.log.push(format!("{short}:GetObjectStorage({item},{})", name_of(&iid)));
                self.put_ptr(arg(4), 0);
                MK_E_NOSTORAGE
            }
            (5, 8) => {
                let item = self.wide(arg(1));
                self.log.push(format!("{short}:ItemIsRunning({item})"));
                S_OK
            }
            // IOleCache::Cache(formatetc, advf, &connection)
            (6, 3) => {
                let fe = arg(1);
                let size = u64::from(self.ptr_size());
                let cf = self.read_bytes_at(fe, 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
                let ptd = self.ptr(fe + size);
                let rest = self.read_bytes_at(fe + 2 * size, 12).unwrap();
                let field = |i: usize| u32::from_le_bytes([rest[4 * i], rest[4 * i + 1], rest[4 * i + 2], rest[4 * i + 3]]);
                self.log.push(format!("{short}:Cache({cf},{},{},{},{},{})", if ptd == 0 { "null" } else { "ptd" }, field(0), field(1) as i32, field(2), arg(2)));
                if arg(3) != 0 {
                    let _ = self.write_bytes_at(arg(3), &77u32.to_le_bytes());
                }
                S_OK
            }
            // IClassFactory::CreateInstance(outer, iid, &object)
            (10, 3) => {
                let iid = self.guid(arg(2));
                self.log.push(format!("{label}:CreateInstance({},{})", if arg(1) == 0 { "null" } else { "outer" }, name_of(&iid)));
                let Fake::Factory { full, .. } = self.fakes[&base] else { return E_NOTIMPL };
                let object = self.object(full);
                self.refs.insert(object, 0);
                let label = self.who(object);
                self.query(object, label, arg(2), arg(3))
            }
            // IParseDisplayName::ParseDisplayName(bind, name, &eaten, &moniker)
            (11, 3) => {
                let name = self.wide(arg(2));
                self.log.push(format!("parser:ParseDisplayName({name})"));
                let _ = self.write_bytes_at(arg(3), &(name.encode_utf16().count() as u32).to_le_bytes());
                let ctx = self.ctx.clone();
                let text = |t: &str| t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
                let at = self.ctx.shared.borrow_mut().heap.alloc(32).unwrap();
                let _ = self.write_bytes(at, &text("!"));
                let _ = self.write_bytes(at + 0x10, &text("Parsed"));
                super::call(&ctx, self, "CreateItemMoniker", &[u64::from(at), u64::from(at) + 0x10, arg(4)]).map_or(E_NOTIMPL, |o| o.wide.unwrap())
            }
            // IOleClientSite::GetMoniker(assign, which, &moniker)
            (12, 4) => {
                self.log.push(format!("site:GetMoniker({},{})", arg(1), arg(2)));
                self.put_ptr(arg(3), 0);
                E_NOTIMPL
            }
            // IStream::Read(buffer, count, &read), Write(buffer, count, &written)
            (13, 3) => {
                let (bytes, _) = self.take_stream(base, arg(2) as usize);
                let _ = self.write_bytes_at(arg(1), &bytes);
                if arg(3) != 0 {
                    let _ = self.write_bytes_at(arg(3), &(bytes.len() as u32).to_le_bytes());
                }
                S_OK
            }
            (13, 4) => {
                let bytes = self.read_bytes_at(arg(1), arg(2) as usize).unwrap();
                self.write_stream(base, &bytes);
                if arg(3) != 0 {
                    let _ = self.write_bytes_at(arg(3), &(bytes.len() as u32).to_le_bytes());
                }
                S_OK
            }
            // IStorage::CreateStream(name, mode, 0, 0, &stream),
            // OpenStream(name, 0, mode, 0, &stream)
            (14, 3) | (14, 4) => {
                let name = self.wide(arg(1));
                let out = arg(5);
                let existing = match &self.fakes[&base] {
                    Fake::Storage { streams, .. } => streams.get(&name).copied(),
                    _ => None,
                };
                let stream = match (slot, existing) {
                    (4, None) => {
                        self.put_ptr(out, 0);
                        return STG_E_FILENOTFOUND;
                    }
                    (4, Some(stream)) => {
                        self.rewind(stream);
                        stream
                    }
                    _ => {
                        let stream = self.stream(&[]);
                        if let Some(Fake::Storage { streams, .. }) = self.fakes.get_mut(&base) {
                            streams.insert(name, stream);
                        }
                        stream
                    }
                };
                self.add_ref(stream);
                self.put_ptr(out, stream);
                S_OK
            }
            // IStorage::SetClass(clsid), Stat(&statstg, flags)
            (14, 15) => {
                let clsid = self.guid(arg(1));
                if let Some(Fake::Storage { clsid: c, .. }) = self.fakes.get_mut(&base) {
                    *c = clsid;
                }
                S_OK
            }
            (14, 17) => {
                let clsid = self.storage_class(base);
                let offset = if self.ptr_size() == 8 { 56 } else { 48 };
                let _ = self.write_bytes_at(arg(1), &[0; 80]);
                let _ = self.write_bytes_at(arg(1) + offset, &clsid);
                S_OK
            }
            // IDataObject::GetData(format, &medium), GetDataHere(format,
            // medium), QueryGetData(format), EnumFormatEtc(direction, &enum)
            (15, 3) => {
                let (cf, tymed, _, _) = self.formatetc(arg(1));
                let name = self.cf_name(cf);
                self.log.push(format!("data:GetData({name},{tymed})"));
                DV_E_FORMATETC
            }
            (15, 4) => {
                let (cf, tymed, _, _) = self.formatetc(arg(1));
                let name = self.cf_name(cf);
                let medium = self.read_u32(arg(2) as u32).unwrap_or(0);
                self.log.push(format!("data:GetDataHere({name},{tymed},{medium})"));
                let Fake::Data { formats, fill, .. } = self.fakes[&base].clone() else { return E_NOTIMPL };
                let size = u64::from(self.ptr_size());
                let storage = self.ptr(arg(2) + size);
                if fill && medium == 8 && formats.contains(&cf) && matches!(self.fakes.get(&storage), Some(Fake::Storage { .. })) {
                    let stream = self.stream(b"P624");
                    if let Some(Fake::Storage { clsid, streams }) = self.fakes.get_mut(&storage) {
                        *clsid = CLSID_P1;
                        streams.insert("Probe".to_owned(), stream);
                    }
                    return S_OK;
                }
                DV_E_FORMATETC
            }
            (15, 5) => {
                let (cf, tymed, aspect, lindex) = self.formatetc(arg(1));
                let Fake::Data { formats, .. } = self.fakes[&base].clone() else { return E_NOTIMPL };
                let hr = if formats.contains(&cf) { S_OK } else { DV_E_FORMATETC };
                let name = self.cf_name(cf);
                self.log.push(format!("data:QueryGetData({name},{tymed},{aspect},{lindex})={hr:x}"));
                hr
            }
            (15, 8) => {
                self.log.push(format!("data:EnumFormatEtc({})", arg(1)));
                let Fake::Data { formats, .. } = self.fakes[&base].clone() else { return E_NOTIMPL };
                let fmts = self.add(Fake::Fmts { formats, at: 0 });
                self.put_ptr(arg(2), fmts);
                S_OK
            }
            // IEnumFORMATETC::Next(count, formats, &fetched)
            (16, 3) => {
                self.log.push(format!("fmts:Next({})", arg(1)));
                let Some(Fake::Fmts { formats, at }) = self.fakes.get(&base).cloned() else { return E_NOTIMPL };
                let size = u64::from(self.ptr_size());
                let item = if size == 8 { 32 } else { 20 };
                let mut got = 0;
                while got < arg(1) as usize && at + got < formats.len() {
                    let cf = formats[at + got];
                    let tymed: u32 = match cf {
                        3 => 32,
                        14 => 64,
                        2 => 16,
                        _ if ["Embed Source", "Embedded Object"].contains(&self.cf_name(cf).as_str()) => 8,
                        _ if self.cf_name(cf) == "Link Source" => 4,
                        _ => 1,
                    };
                    let to = arg(2) + item * got as u64;
                    let _ = self.write_bytes_at(to, &vec![0; item as usize]);
                    let _ = self.write_bytes_at(to, &cf.to_le_bytes());
                    let _ = self.write_bytes_at(to + 2 * size, &1u32.to_le_bytes());
                    let _ = self.write_bytes_at(to + 2 * size + 4, &(-1i32).to_le_bytes());
                    let _ = self.write_bytes_at(to + 2 * size + 8, &tymed.to_le_bytes());
                    got += 1;
                }
                if let Some(Fake::Fmts { at: a, .. }) = self.fakes.get_mut(&base) {
                    *a = at + got;
                }
                if arg(3) != 0 {
                    let _ = self.write_bytes_at(arg(3), &(got as u32).to_le_bytes());
                }
                if got == arg(1) as usize { S_OK } else { S_FALSE }
            }
            _ => {
                self.log.push(format!("{short}:slot{slot}"));
                if kind == 0 || kind == 1 { S_OK } else { S_FALSE }
            }
        }
    }

    fn take_stream(&mut self, stream: u64, count: usize) -> (Vec<u8>, usize) {
        match self.fakes.get_mut(&stream) {
            Some(Fake::Stream { data, pos }) => {
                let n = count.min(data.len().saturating_sub(*pos));
                let bytes = data[*pos..*pos + n].to_vec();
                *pos += n;
                (bytes, n)
            }
            _ => (Vec::new(), 0),
        }
    }

    fn read_stream(&mut self, stream: u64, count: usize) -> (usize, String) {
        let (bytes, n) = self.take_stream(stream, count);
        (n, String::from_utf8_lossy(&bytes).into_owned())
    }

    fn write_stream(&mut self, stream: u64, bytes: &[u8]) {
        if let Some(Fake::Stream { data, pos }) = self.fakes.get_mut(&stream) {
            let end = *pos + bytes.len();
            if data.len() < end {
                data.resize(end, 0);
            }
            data[*pos..end].copy_from_slice(bytes);
            *pos = end;
        }
    }
}

impl GuestMemory for World {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.low.read_bytes(va, len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.low.write_bytes(va, bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.low.write_u32(va, value)
    }
    fn ptr_size(&self) -> u32 {
        self.low.ptr_size()
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        match u32::try_from(va) {
            Ok(low) => self.low.read_bytes(low, len),
            Err(_) => Some((0..len as u64).map(|i| self.high.get(&(va + i)).copied().unwrap_or(0)).collect()),
        }
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        match u32::try_from(va) {
            Ok(low) => self.low.write_bytes(low, bytes),
            Err(_) => {
                for (i, &b) in bytes.iter().enumerate() {
                    self.high.insert(va + i as u64, b);
                }
                Some(())
            }
        }
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        let funcs = self.funcs;
        if !(funcs..funcs + 0x10_0000).contains(&func) {
            return None;
        }
        let kind = (func - funcs) >> 12;
        let slot = ((func - funcs) & 0x7FF) / 8;
        Some(self.method(kind, slot, args))
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        self.call_guest_at(func.into(), args)
    }
}
