//! A 64-bit program's task dialog whose TASKDIALOGCONFIG, strings,
//! button arrays and outs are above 4 GiB (#2170): TaskDialogIndirect
//! reads the configuration (packed, 160 bytes on x64) at its whole
//! address, its strings and TASKDIALOG_BUTTONs (12 bytes each) whole, and
//! writes pnButton, pnRadioButton and pfVerificationFlagChecked whole;
//! TaskDialog takes its strings and writes pnButton whole. The callback
//! (code above 4 GiB) hears a button chosen with lpCallbackData whole,
//! and TDM_SET_ELEMENT_TEXT sent with a text up there sets it. Every
//! address's low half is under 0x10000; nothing lands in the low 64 KiB.
//!
//! x64 TASKDIALOGCONFIG: cbSize 0, hwndParent 4, hInstance 12, dwFlags
//! 20, dwCommonButtons 24, pszWindowTitle 28, pszMainIcon 36,
//! pszMainInstruction 44, pszContent 52, cButtons 60, pButtons 64,
//! nDefaultButton 72, cRadioButtons 76, pRadioButtons 80,
//! nDefaultRadioButton 88, pszVerificationText 92,
//! pszExpandedInformation 100, pszExpandedControlText 108,
//! pszCollapsedControlText 116, pszFooterIcon 124, pszFooter 132,
//! pfCallback 140, lpCallbackData 148, cxWidth 156.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};

const HEAP: u64 = 0x8_0000_0000;
const CONFIG: u64 = HEAP + 0x1000;
const BUTTONS: u64 = HEAP + 0x2000;
const RADIOS: u64 = HEAP + 0x2100;
const OUTS: u64 = HEAP + 0x3000;
/// The program's callback: code above 4 GiB.
const CALLBACK: u64 = 0x1_4000_5000;
const DATA: u64 = 0x9_1234_5678;

/// A 64-bit process's memory anywhere, made as it is written: the
/// callback's calls (code, wParam, lpCallbackData), and the dialog's
/// procedure run as a program's call would run it.
struct Memory {
    bytes: std::collections::BTreeMap<u64, u8>,
    next_region: u32,
    told: Vec<(u32, u32, u64)>,
    ctx: Option<ApiContext>,
}

impl Memory {
    fn low_half_untouched(&self) {
        let written: Vec<u64> = self.bytes.range(..0x1_0000).map(|(&a, _)| a).take(4).collect();
        assert!(written.is_empty(), "written at the low halves: {written:x?}");
    }
}

impl GuestMemory for Memory {
    fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
        self.read_bytes_at(u64::from(va), len)
    }
    fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
        self.write_bytes_at(u64::from(va), bytes)
    }
    fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
        self.write_bytes(va, &value.to_le_bytes())
    }
    fn ptr_size(&self) -> u32 {
        8
    }
    fn read_bytes_at(&mut self, va: u64, len: usize) -> Option<Vec<u8>> {
        Some((0..len as u64).map(|i| self.bytes.get(&(va + i)).copied().unwrap_or(0)).collect())
    }
    fn write_bytes_at(&mut self, va: u64, bytes: &[u8]) -> Option<()> {
        for (i, &b) in bytes.iter().enumerate() {
            self.bytes.insert(va + i as u64, b);
        }
        Some(())
    }
    fn map_region(&mut self, _preferred: u32, size: u32) -> Option<u32> {
        let at = self.next_region;
        self.next_region += (size + 0xFFFF) & !0xFFFF;
        Some(at)
    }
    fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
        let ctx = self.ctx.clone()?;
        if ctx.procs.get(&func).map(String::as_str) != Some("OTW_TaskDialogProc") {
            return None;
        }
        Some(u64::from(task_proc(&ctx, self, args[0] as u32, args[1] as u32, args[2] as u32, args[3] as u32)))
    }
    fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
        if func != CALLBACK {
            return self.call_guest_wide(u32::try_from(func).ok()?, args);
        }
        self.told.push((args[1] as u32, args[2] as u32, args[4]));
        Some(0)
    }
}

fn process() -> (ApiContext, Memory) {
    let procs: Vec<(u32, &str)> = crate::win32::BUILTIN_PROCS.iter().enumerate().map(|(i, &name)| (0x7000_0000 + i as u32 * 4, name)).collect();
    let ctx = ApiContext {
        procs: std::rc::Rc::new(procs.iter().map(|&(va, name)| (va, name.to_string())).collect()),
        builtin: std::rc::Rc::new(procs.iter().map(|&(va, name)| (name.to_string(), va)).collect()),
        ..ApiContext::default()
    };
    ctx.shared.borrow_mut().x64 = true;
    ctx.shared.borrow_mut().gui.screen = (1024, 768);
    let memory = Memory { bytes: Default::default(), next_region: 0x3000_0000, told: Vec::new(), ctx: Some(ctx.clone()) };
    (ctx, memory)
}

fn call(ctx: &ApiContext, m: &mut Memory, dll: &str, name: &str, args: &[u64]) -> u64 {
    let outcome = SystemCalls::call(ctx, m, dll, &ImportName::ByName(name.into()), &Args::new(args.to_vec(), true), 0);
    let outcome = outcome.unwrap_or_else(|| panic!("{name} not handled"));
    outcome.wide.unwrap_or(u64::from(outcome.value))
}

fn put(m: &mut Memory, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    m.write_bytes_at(at, &units).unwrap();
    at
}

/// The program's TASKDIALOGCONFIG at CONFIG: its title at HEAP itself
/// (its low half 0, NULL if cut), two buttons (101 the default), two
/// radio buttons (201 the default), a verification box checked, a
/// footer, the callback and its data; of `size` bytes.
fn config(m: &mut Memory, size: u32) {
    let title = put(m, HEAP, "Zapisać zmiany?");
    let main = put(m, HEAP + 0x100, "Dokument został zmieniony");
    let content = put(m, HEAP + 0x200, "Zmiany przepadną.");
    let verification = put(m, HEAP + 0x300, "Nie pytaj więcej");
    let footer = put(m, HEAP + 0x400, "Stopka");
    let labels = [put(m, HEAP + 0x500, "Zapisz"), put(m, HEAP + 0x580, "Nie zapisuj"), put(m, HEAP + 0x600, "Raz"), put(m, HEAP + 0x680, "Zawsze")];
    for (array, ids, texts) in [(BUTTONS, [100u32, 101], [labels[0], labels[1]]), (RADIOS, [200, 201], [labels[2], labels[3]])] {
        for i in 0..2 {
            let entry = array + 12 * i as u64;
            m.write_bytes_at(entry, &ids[i].to_le_bytes()).unwrap();
            m.write_bytes_at(entry + 4, &texts[i].to_le_bytes()).unwrap();
        }
    }
    let fields: [(u64, bool); 24] = [
        (u64::from(size), false),
        (0, true),
        (0, true),
        (u64::from(TDF_VERIFICATION_FLAG_CHECKED), false),
        (0, false),
        (title, true),
        (0xFFFD, true),
        (main, true),
        (content, true),
        (2, false),
        (BUTTONS, true),
        (101, false),
        (2, false),
        (RADIOS, true),
        (201, false),
        (verification, true),
        (0, true),
        (0, true),
        (0, true),
        (0, true),
        (footer, true),
        (CALLBACK, true),
        (DATA, true),
        (0, false),
    ];
    let mut at = CONFIG;
    for (value, pointer) in fields {
        let width = if pointer { 8 } else { 4 };
        m.write_bytes_at(at, &value.to_le_bytes()[..width]).unwrap();
        at += width as u64;
    }
    assert_eq!(at - CONFIG, 160, "packed");
}

#[test]
fn a_taskdialogconfig_above_4_gib_is_read_whole_and_its_outs_written_there() {
    let (ctx, mut m) = process();
    config(&mut m, 160);
    let read = read_config_at(&ctx, &mut m, CONFIG).expect("read");
    assert_eq!((read.title, read.main, read.content), (units("Zapisać zmiany?"), units("Dokument został zmieniony"), units("Zmiany przepadną.")));
    assert_eq!(read.buttons, [(100, units("Zapisz")), (101, units("Nie zapisuj"))]);
    assert_eq!(read.radios, [(200, units("Raz")), (201, units("Zawsze"))]);
    assert_eq!((read.verification, read.footer, read.icon), (units("Nie pytaj więcej"), units("Stopka"), 0xFFFD));
    assert_eq!((read.callback, read.data), (CALLBACK, DATA), "whole");
    // Headless: the default button and radio button, the box as checked.
    m.write_bytes_at(OUTS, &[0xEE; 12]).unwrap();
    let hr = call(&ctx, &mut m, "COMCTL32.dll", "TaskDialogIndirect", &[CONFIG, OUTS, OUTS + 4, OUTS + 8]);
    assert_eq!(hr as u32, S_OK);
    assert_eq!((m.read_u32_at(OUTS), m.read_u32_at(OUTS + 4), m.read_u32_at(OUTS + 8)), (Some(101), Some(201), Some(1)));
    // Another cbSize: E_INVALIDARG, pnButton 0.
    config(&mut m, 96);
    let hr = call(&ctx, &mut m, "COMCTL32.dll", "TaskDialogIndirect", &[CONFIG, OUTS, 0, 0]);
    assert_eq!((hr as u32, m.read_u32_at(OUTS)), (E_INVALIDARG, Some(0)));
    // TaskDialog: Yes and No, Yes first (headless: chosen).
    let hr = call(&ctx, &mut m, "COMCTL32.dll", "TaskDialog", &[0, 0, HEAP, HEAP + 0x100, HEAP + 0x200, 0x2 | 0x4, 0xFFFF, OUTS + 0x10]);
    assert_eq!((hr as u32, m.read_u32_at(OUTS + 0x10)), (S_OK, Some(6)));
    m.low_half_untouched();
}

#[test]
fn the_callback_above_4_gib_hears_the_button_chosen_with_its_data_whole() {
    let (ctx, mut m) = process();
    config(&mut m, 160);
    let read = read_config_at(&ctx, &mut m, CONFIG).expect("read");
    let dialog = open(&ctx, &mut m, read);
    assert_ne!(dialog, 0);
    assert_eq!(ctx.shared.borrow().gui.window(dialog).map(|w| w.title.clone()), Some("Zapisać zmiany?".to_string()));
    // The program sets the content with a text above 4 GiB.
    let text = put(&mut m, HEAP + 0x5000, "Nowa treść");
    call(&ctx, &mut m, "USER32.dll", "SendMessageW", &[u64::from(dialog), u64::from(TDM_SET_ELEMENT_TEXT), 0, text]);
    let content = with_task(&ctx, dialog, |t| t.config.content.clone());
    assert_eq!(content, Some(units("Nowa treść")));
    task_proc(&ctx, &mut m, dialog, TDM_CLICK_BUTTON, 100, 0);
    assert_eq!(result(&ctx, dialog), Some(100));
    assert!(m.told.contains(&(TDN_BUTTON_CLICKED, 100, DATA)), "{:x?}", m.told);
    assert!(m.told.iter().all(|t| t.2 == DATA), "lpCallbackData whole each time");
    m.low_half_untouched();
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn result(ctx: &ApiContext, dialog: u32) -> Option<u32> {
    ctx.shared.borrow().gui.window(dialog).and_then(|w| w.dlg_result)
}
