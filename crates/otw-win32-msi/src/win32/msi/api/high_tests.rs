//! MSI.DLL's calls of a 64-bit program whose strings, buffers and outs
//! are above 4 GiB (#2028): read and written at their whole addresses
//! (each at an address whose low half is a multiple of 64 KiB, the first
//! 0, which was NULL), the previous record handler 8 bytes, and nothing
//! written in the low 64 KiB. MSIHANDLE is an unsigned long, 4 bytes in
//! both widths; INSTALLUI_HANDLER_RECORD a pointer.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::win32::nt6::testing::High;

const HEAP: u64 = 0x8_0000_0000;

struct Program {
    ctx: ApiContext,
    memory: High,
    next: u64,
}

impl Program {
    fn new() -> Self {
        let ctx = ApiContext::default();
        ctx.shared.borrow_mut().x64 = true;
        Self { ctx, memory: High::new(), next: HEAP }
    }
    /// The next 64 KiB above 4 GiB (the first one's low half 0).
    fn room(&mut self) -> u64 {
        let at = self.next;
        self.next += 0x1_0000;
        at
    }
    fn wide(&mut self, text: &str) -> u64 {
        let at = self.room();
        unicode::write_wide_at(&mut self.memory, at, &text.encode_utf16().collect::<Vec<_>>(), true);
        at
    }
    fn ansi(&mut self, text: &str) -> u64 {
        let at = self.room();
        self.memory.write_bytes_at(at, &[text.as_bytes(), &[0]].concat()).unwrap();
        at
    }
    /// A length in and out (characters), with `room` in it.
    fn length(&mut self, room: u32) -> u64 {
        let at = self.room();
        self.memory.write_u32_at(at, room).unwrap();
        at
    }
    fn text(&mut self, at: u64) -> String {
        String::from_utf16_lossy(&unicode::read_wstr_at(&mut self.memory, at))
    }
    fn u32_at(&mut self, at: u64) -> u32 {
        self.memory.read_u32_at(at).unwrap()
    }
    fn call(&mut self, name: &str, args: &[u64]) -> u32 {
        let narrow: Vec<u32> = args.iter().map(|&a| a as u32).collect();
        let (ctx, memory) = (&self.ctx, &mut self.memory);
        crate::win32::x64::as_call(ctx, args, || dispatch(ctx, memory, name, &narrow)).unwrap().value
    }
}

fn low_half_untouched(m: &High) {
    let written: Vec<u32> = (0..0x1_0000u32).filter(|a| m.low.memory.0.contains_key(a)).take(4).collect();
    assert!(written.is_empty(), "written at the low halves: {written:x?}");
}

/// Records: a string set from above 4 GiB, given back there with its
/// length (and ERROR_MORE_DATA with the length needed), W and A, a record
/// formatted; the record handler's previous one 8 bytes; the log's path.
#[test]
fn records_handlers_and_the_log_take_their_strings_and_outs_whole() {
    let mut p = Program::new();
    let record = p.call("MsiCreateRecord", &[2]);
    assert_ne!(record, 0);
    let hello = p.wide("hello");
    assert_eq!(p.call("MsiRecordSetStringW", &[u64::from(record), 1, hello]), ERROR_SUCCESS);
    let ansi = p.ansi("[1]!");
    assert_eq!(p.call("MsiRecordSetStringA", &[u64::from(record), 0, ansi]), ERROR_SUCCESS);
    let (buffer, length) = (p.room(), p.length(64));
    assert_eq!(p.call("MsiRecordGetStringW", &[u64::from(record), 1, buffer, length]), ERROR_SUCCESS);
    assert_eq!((p.text(buffer), p.u32_at(length)), ("hello".to_string(), 5));
    let small = p.length(3);
    assert_eq!(p.call("MsiRecordGetStringW", &[u64::from(record), 1, buffer + 0x100, small]), ERROR_MORE_DATA);
    assert_eq!((p.text(buffer + 0x100), p.u32_at(small)), ("he".to_string(), 5));
    let (bytes, length) = (p.room(), p.length(64));
    assert_eq!(p.call("MsiRecordGetStringA", &[u64::from(record), 0, bytes, length]), ERROR_SUCCESS);
    assert_eq!(p.memory.read_bytes_at(bytes, 5), Some(b"[1]!\0".to_vec()));
    // No session: the record's fields alone.
    let (formatted, length) = (p.room(), p.length(64));
    assert_eq!(p.call("MsiFormatRecordW", &[0, u64::from(record), formatted, length]), ERROR_SUCCESS);
    assert_eq!(p.text(formatted), "hello!");
    // The previous record handler: none, then the one set, whole.
    let previous = p.room();
    p.memory.write_u64_at(previous, u64::MAX).unwrap();
    assert_eq!(p.call("MsiSetExternalUIRecord", &[0x40_1000, 0x7, 0, previous]), ERROR_SUCCESS);
    assert_eq!(p.memory.read_u64_at(previous), Some(0));
    assert_eq!(p.call("MsiSetExternalUIRecord", &[0, 0, 0, previous]), ERROR_SUCCESS);
    assert_eq!(p.memory.read_u64_at(previous), Some(0x40_1000));
    let log = p.wide("C:\\msi.log");
    assert_eq!(p.call("MsiEnableLogW", &[1, log, 0]), ERROR_SUCCESS);
    assert_eq!(p.ctx.shared.borrow().ext.find::<MsiState>().and_then(|s| s.log.clone()).as_deref(), Some("C:\\msi.log"));
    low_half_untouched(&p.memory);
}

/// A custom action's session: a property read and set, its database's
/// view opened, executed and fetched, its columns, a feature's and a
/// component's states, a folder's path and a condition.
#[test]
fn a_sessions_properties_views_and_states_take_their_strings_and_outs_whole() {
    let mut sys = super::super::testing::MemSystem::default();
    let package = super::tests::package_with_dll_action(super::super::testing::PRODUCT, Vec::new());
    let mut session = Session::new(Database::open(package).unwrap(), "C:\\pkg\\test.msi", &super::super::testing::system(), &[]);
    session.begin();
    assert!(matches!(session.step(&mut sys), Step::Custom { ref action, .. } if action == "ServerAction"));
    let mut p = Program::new();
    let session = u64::from(new_handle(&p.ctx, Handle::Session(Rc::new(RefCell::new(session)))));
    let (name, value) = (p.wide("OTWHIGH"), p.wide("up there"));
    assert_eq!(p.call("MsiSetPropertyW", &[session, name, value]), ERROR_SUCCESS);
    let (buffer, length) = (p.room(), p.length(64));
    assert_eq!(p.call("MsiGetPropertyW", &[session, name, buffer, length]), ERROR_SUCCESS);
    assert_eq!((p.text(buffer), p.u32_at(length)), ("up there".to_string(), 8));
    let condition = p.wide("OTWHIGH = \"up there\"");
    assert_eq!(p.call("MsiEvaluateConditionW", &[session, condition]), 1);
    let (folder, buffer, length) = (p.wide("APPDIR"), p.room(), p.length(260));
    assert_eq!(p.call("MsiGetTargetPathW", &[session, folder, buffer, length]), ERROR_SUCCESS);
    assert!(p.text(buffer).ends_with("Test App\\"), "{}", p.text(buffer));
    // The database: a view, its rows and columns, each out whole.
    let database = u64::from(p.call("MsiGetActiveDatabase", &[session]));
    let (query, view_at) = (p.wide("SELECT `Feature` FROM `Feature` ORDER BY `Feature`"), p.room());
    assert_eq!(p.call("MsiDatabaseOpenViewW", &[database, query, view_at]), ERROR_SUCCESS);
    let view = u64::from(p.u32_at(view_at));
    assert_eq!(p.call("MsiViewExecute", &[view, 0]), ERROR_SUCCESS);
    let record_at = p.room();
    assert_eq!(p.call("MsiViewFetch", &[view, record_at]), ERROR_SUCCESS);
    let (buffer, length) = (p.room(), p.length(64));
    let row = u64::from(p.u32_at(record_at));
    assert_eq!(p.call("MsiRecordGetStringW", &[row, 1, buffer, length]), ERROR_SUCCESS);
    assert_eq!(p.text(buffer), "Main");
    let columns_at = p.room();
    assert_eq!(p.call("MsiViewGetColumnInfo", &[view, 0, columns_at]), ERROR_SUCCESS);
    assert_ne!(p.u32_at(columns_at), 0);
    // NULL outs: a bad parameter.
    assert_eq!(p.call("MsiDatabaseOpenViewW", &[database, query, 0]), ERROR_INVALID_PARAMETER);
    assert_eq!(p.call("MsiViewFetch", &[view, 0]), ERROR_INVALID_PARAMETER);
    // States: the feature's and the component's, both outs whole.
    let (feature, installed, action) = (p.wide("Main"), p.room(), p.room());
    assert_eq!(p.call("MsiGetFeatureStateW", &[session, feature, installed, action]), ERROR_SUCCESS);
    assert_eq!((p.u32_at(installed) as i32, p.u32_at(action) as i32), (2, 3));
    let component = p.wide("Runtime");
    assert_eq!(p.call("MsiGetComponentStateW", &[session, component, installed, action]), ERROR_SUCCESS);
    assert_eq!((p.u32_at(installed) as i32, p.u32_at(action) as i32), (2, 3));
    let never = p.wide("Never");
    assert_eq!(p.call("MsiSetFeatureStateW", &[session, never, 3]), ERROR_SUCCESS);
    assert_eq!(p.call("MsiGetFeatureStateW", &[session, never, installed, action]), ERROR_SUCCESS);
    assert_eq!(p.u32_at(action) as i32, 3);
    low_half_untouched(&p.memory);
}

/// An installed product: its state, its information (W and Ex), the
/// products related to its upgrade code and all of them (Ex's context and
/// SID length outs), its component's path and product code.
#[test]
fn an_installed_products_codes_and_information_are_read_and_written_whole() {
    use super::super::testing::{package, PRODUCT, UPGRADE};
    let drive = crate::win32::crt::TestDir::drive("msi-high2028");
    std::fs::write(drive.join("runtime.msi"), package(PRODUCT, "14.44.35211", true)).unwrap();
    let mut p = Program::new();
    assert_eq!(install_package(&p.ctx, &mut p.memory, "C:\\runtime.msi", "", None), ERROR_SUCCESS);
    let code = p.wide(PRODUCT);
    assert_eq!(p.call("MsiQueryProductStateW", &[code]), INSTALLSTATE_DEFAULT);
    let (property, buffer, length) = (p.wide("VersionString"), p.room(), p.length(64));
    assert_eq!(p.call("MsiGetProductInfoW", &[code, property, buffer, length]), ERROR_SUCCESS);
    assert_eq!((p.text(buffer), p.u32_at(length)), ("14.44.35211".to_string(), 11));
    let (buffer, length) = (p.room(), p.length(64));
    assert_eq!(p.call("MsiGetProductInfoExW", &[code, 0, 4, property, buffer, length]), ERROR_SUCCESS);
    assert_eq!(p.text(buffer), "14.44.35211");
    let (upgrade, buffer) = (p.wide(UPGRADE), p.room());
    assert_eq!(p.call("MsiEnumRelatedProductsW", &[upgrade, 0, 0, buffer]), ERROR_SUCCESS);
    assert_eq!(p.text(buffer), PRODUCT);
    let buffer = p.room();
    assert_eq!(p.call("MsiEnumProductsW", &[0, buffer]), ERROR_SUCCESS);
    assert_eq!(p.text(buffer), PRODUCT);
    let (buffer, context, sid_length) = (p.room(), p.room(), p.length(0xAAAA));
    p.memory.write_u32_at(context, 0xAAAA).unwrap();
    assert_eq!(p.call("MsiEnumProductsExW", &[code, 0, 7, 0, buffer, context, 0, sid_length]), ERROR_SUCCESS);
    assert_eq!(p.text(buffer), PRODUCT);
    assert!(matches!(p.u32_at(context), 2 | 4), "{:#x}", p.u32_at(context));
    assert_eq!(p.u32_at(sid_length), 0);
    let (component, path, length) = (p.wide("{B33258FD-750C-3B42-8BE4-535B48E97DB4}"), p.room(), p.length(260));
    assert_eq!(p.call("MsiGetComponentPathW", &[code, component, path, length]), INSTALLSTATE_LOCAL);
    assert!(p.text(path).ends_with("runtime.dll"), "{}", p.text(path));
    let (path, length) = (p.room(), p.length(260));
    assert_eq!(p.call("MsiLocateComponentW", &[component, path, length]), INSTALLSTATE_LOCAL);
    assert!(p.text(path).ends_with("runtime.dll"), "{}", p.text(path));
    let product = p.room();
    assert_eq!(p.call("MsiGetProductCodeW", &[component, product]), ERROR_SUCCESS);
    assert_eq!(p.text(product), PRODUCT);
    let feature = p.wide("Main");
    assert_eq!(p.call("MsiQueryFeatureStateW", &[code, feature]), INSTALLSTATE_LOCAL);
    assert_eq!(remove_product(&p.ctx, &mut p.memory, PRODUCT, "", None), ERROR_SUCCESS);
    low_half_untouched(&p.memory);
}
