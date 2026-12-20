//! Tests of delayed rendering: promised formats, their owner asked, destroyed or gone.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{Bytes, Guest, OffCpu, end, global, owner_and_other, process_with, promising_owner, user32, wide, wide_at};

#[test]
fn a_promised_format_is_rendered_by_its_owner_when_asked_for() {
    use std::{cell::RefCell, rc::Rc};
    let ctx = process_with(0x10);
    let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (log, owner) = (asked.clone(), ctx.clone());
    // The owner's window procedure: WM_RENDERFORMAT puts the format
    // there (SetClipboardData without opening the clipboard).
    let mut memory = Guest::new(4, move |bytes, _, args| {
        if args[1] == u64::from(WM_RENDERFORMAT) {
            log.borrow_mut().push(args[2]);
            let data = if args[2] == u64::from(CF_UNICODETEXT) { wide("rendered ż") } else { b"custom".to_vec() };
            let handle = global(&owner, bytes, &data);
            user32(&owner, bytes, "SetClipboardData", &[args[2] as u32, handle]);
        }
        0
    });
    let custom = id_of(&ctx, &ClipFormat::Named("otw custom".into()));
    user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
    user32(&ctx, &mut memory, "EmptyClipboard", &[]);
    assert_eq!(user32(&ctx, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]), 0);
    user32(&ctx, &mut memory, "SetClipboardData", &[custom, 0]);
    assert_eq!(user32(&ctx, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
    assert_eq!(user32(&ctx, &mut memory, "IsClipboardFormatAvailable", &[CF_TEXT]), 1, "synthesised from the promise");
    assert_eq!(user32(&ctx, &mut memory, "IsClipboardFormatAvailable", &[custom]), 1);
    assert!(asked.borrow().is_empty(), "nothing rendered yet");
    // Asked for its ANSI form: the owner renders the Unicode text.
    let text = user32(&ctx, &mut memory, "GetClipboardData", &[CF_TEXT]);
    assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_UNICODETEXT)]);
    assert_eq!(memory.read_bytes(text, 11), Some(b"rendered z\0".to_vec()));
    // What is still promised stays promised as it closes the
    // clipboard (#519): rendered only when someone asks.
    user32(&ctx, &mut memory, "CloseClipboard", &[]);
    assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_UNICODETEXT)]);
    let system = ctx.shared.borrow().clipboard.system.clone();
    assert_eq!(system.with(|s| s.delayed.clone()), vec![ClipFormat::Named("otw custom".into())]);
    let custom_data = user32(&ctx, &mut memory, "GetClipboardData", &[custom]);
    assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_UNICODETEXT), u64::from(custom)]);
    assert_eq!(memory.read_bytes(custom_data, 6), Some(b"custom".to_vec()));
    system.with(|s| {
        assert!(s.delayed.is_empty());
        // (The block as the heap gave it: rounded up.)
        assert!(s.entries.iter().any(|(f, b)| *f == ClipFormat::Named("otw custom".into()) && b.starts_with(b"custom")));
    });
    // Promising without the clipboard open fails.
    assert_eq!(user32(&ctx, &mut memory, "SetClipboardData", &[CF_TEXT, 0]), 0);
    assert!(ctx.shared.borrow().clipboard.delayed.is_empty());
}

#[test]
fn another_processs_paste_asks_the_owner_and_waits_for_its_answer() {
    // #519: GetClipboardData of a promised format in another process
    // sends the owner WM_RENDERFORMAT and waits for it.
    use std::{cell::RefCell, rc::Rc};
    let (owner, other, hwnd) = owner_and_other();
    let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (mut owner_memory, _) = promising_owner(&owner, hwnd, asked.clone());
    let system = owner.shared.borrow().clipboard.system.clone();
    let (sequence, notified) = system.with(|s| (s.sequence, s.notified));
    let mut waiting = OffCpu(Bytes(Default::default(), 4));
    assert_eq!(user32(&other, &mut waiting, "IsClipboardFormatAvailable", &[CF_TEXT]), 1, "synthesised from the promise");
    assert_eq!(user32(&other, &mut waiting, "GetClipboardOwner", &[]), hwnd);
    user32(&other, &mut waiting, "OpenClipboard", &[0]);
    // Asked: the message is on its way, the thread off the CPU.
    assert_eq!(user32(&other, &mut waiting, "GetClipboardData", &[CF_UNICODETEXT]), 0);
    assert!(asked.borrow().is_empty());
    // The owner's thread looks for messages: its window renders.
    assert!(crate::win32::user::deliver_sent(&owner, &mut owner_memory));
    assert_eq!(asked.borrow().as_slice(), &[u64::from(WM_RENDERFORMAT) << 16 | u64::from(CF_UNICODETEXT)]);
    // The call made again takes the answer and the data, once.
    let handle = user32(&other, &mut waiting, "GetClipboardData", &[CF_UNICODETEXT]);
    assert_ne!(handle, 0);
    assert_eq!(wide_at(&mut waiting, handle), "from the owner ż");
    let text = user32(&other, &mut waiting, "GetClipboardData", &[CF_TEXT]);
    assert_eq!(waiting.read_bytes(text, 17), Some(b"from the owner z\0".to_vec()), "its ANSI form");
    assert_eq!(asked.borrow().len(), 1, "rendered once");
    user32(&other, &mut waiting, "CloseClipboard", &[]);
    // The contents did not change, they arrived: nobody is told again.
    assert_eq!(system.with(|s| (s.sequence, s.notified)), (sequence, notified));
    assert_eq!(system.with(|s| s.delayed.clone()), vec![ClipFormat::Named("otw custom".into())]);
    end(&owner);
    end(&other);
}

#[test]
fn the_shells_ask_is_rendered_by_the_owner_once_unless_rendered_meanwhile() {
    // #670: clipboard history's WM_RENDERFORMAT reaches the owner as
    // another process's does (a registered format by name, in the
    // owner's numbering), is not waited for, and is dropped if the
    // format was rendered before the owner took it.
    use std::{cell::RefCell, rc::Rc};
    let (owner, other, hwnd) = owner_and_other();
    let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (mut owner_memory, custom) = promising_owner(&owner, hwnd, asked.clone());
    let system = owner.shared.borrow().clipboard.system.clone();
    let mut ask = ShellAsk::send(hwnd, &ClipFormat::Standard(CF_UNICODETEXT)).expect("the owner runs");
    assert!(!ask.done());
    assert!(crate::win32::user::deliver_sent(&owner, &mut owner_memory));
    assert_eq!(asked.borrow().as_slice(), &[u64::from(WM_RENDERFORMAT) << 16 | u64::from(CF_UNICODETEXT)]);
    assert!(ask.done(), "answered");
    assert!(system.with(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Standard(CF_UNICODETEXT))));
    // The custom format, by name: the owner's number for it arrives.
    let named = ShellAsk::send(hwnd, &ClipFormat::Named("otw custom".into())).unwrap();
    crate::win32::user::deliver_sent(&owner, &mut owner_memory);
    assert_eq!(asked.borrow().last().copied(), Some(u64::from(WM_RENDERFORMAT) << 16 | u64::from(custom)));
    named.give_up();
    // Asked again for the text, rendered meanwhile: dropped.
    let mut again = ShellAsk::send(hwnd, &ClipFormat::Standard(CF_UNICODETEXT)).unwrap();
    crate::win32::user::deliver_sent(&owner, &mut owner_memory);
    assert_eq!(asked.borrow().len(), 2, "not rendered twice");
    assert!(again.done(), "answered all the same");
    end(&owner);
    end(&other);
}

#[test]
fn a_promise_of_an_owner_that_ended_is_gone() {
    use std::{cell::RefCell, rc::Rc};
    let (owner, other, hwnd) = owner_and_other();
    let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (_owner_memory, custom) = promising_owner(&owner, hwnd, asked.clone());
    let mut memory = OffCpu(Bytes(Default::default(), 4));
    assert_eq!(user32(&other, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
    // Its process ends without destroying its window.
    end(&owner);
    assert_eq!(user32(&other, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 0);
    assert_eq!(user32(&other, &mut memory, "IsClipboardFormatAvailable", &[custom]), 0);
    assert_eq!(user32(&other, &mut memory, "GetClipboardData", &[CF_UNICODETEXT]), 0, "and no wait for it");
    assert!(asked.borrow().is_empty());
    end(&other);
}

#[test]
fn the_owner_renders_everything_as_its_window_is_destroyed() {
    // #519: DestroyWindow of the owner sends WM_RENDERALLFORMATS before
    // WM_DESTROY; what it renders stays for the other processes, the
    // rest is gone, and nobody owns the clipboard any more.
    use std::{cell::RefCell, rc::Rc};
    let (owner, other, hwnd) = owner_and_other();
    let seen: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (log, me) = (seen.clone(), owner.clone());
    let mut memory = Guest::new(4, move |bytes, _, args| {
        log.borrow_mut().push(args[1]);
        if args[1] == u64::from(WM_RENDERALLFORMATS) {
            // As Microsoft's sample does it: open, check, render, close.
            assert_eq!(user32(&me, bytes, "OpenClipboard", &[args[0] as u32]), 1);
            assert_eq!(user32(&me, bytes, "GetClipboardOwner", &[]), args[0] as u32);
            let handle = global(&me, bytes, &wide("kept"));
            user32(&me, bytes, "SetClipboardData", &[CF_UNICODETEXT, handle]);
            user32(&me, bytes, "CloseClipboard", &[]);
        }
        0
    });
    let custom = id_of(&owner, &ClipFormat::Named("otw custom".into()));
    user32(&owner, &mut memory, "AddClipboardFormatListener", &[hwnd]);
    user32(&owner, &mut memory, "OpenClipboard", &[hwnd]);
    user32(&owner, &mut memory, "EmptyClipboard", &[]);
    user32(&owner, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]);
    user32(&owner, &mut memory, "SetClipboardData", &[custom, 0]);
    user32(&owner, &mut memory, "CloseClipboard", &[]);
    let system = owner.shared.borrow().clipboard.system.clone();
    let sequence = system.with(|s| s.sequence);
    seen.borrow_mut().clear();
    assert!(crate::win32::user::destroy_window(&owner, &mut memory, hwnd));
    let messages = seen.borrow().clone();
    let at = |m: u32| messages.iter().position(|&x| x == u64::from(m));
    assert!(at(WM_RENDERALLFORMATS).is_some() && at(WM_RENDERALLFORMATS) < at(crate::win32::user::WM_DESTROY), "{messages:x?}");
    assert_eq!(messages.iter().filter(|&&m| m == u64::from(WM_RENDERFORMAT)).count(), 0);
    assert_eq!(system.with(|s| (s.sequence, s.owner, s.delayed.is_empty())), (sequence, 0, true));
    let mut theirs = Bytes(Default::default(), 4);
    assert_eq!(user32(&other, &mut theirs, "GetClipboardOwner", &[]), 0);
    assert_eq!(user32(&other, &mut theirs, "IsClipboardFormatAvailable", &[custom]), 0, "not rendered: gone");
    user32(&other, &mut theirs, "OpenClipboard", &[0]);
    let handle = user32(&other, &mut theirs, "GetClipboardData", &[CF_UNICODETEXT]);
    assert_eq!(wide_at(&mut theirs, handle), "kept");
    // An owner with nothing promised is told nothing.
    let (owner2, other2, hwnd2) = owner_and_other();
    let seen2: Rc<RefCell<Vec<u64>>> = Rc::default();
    let log2 = seen2.clone();
    let mut memory2 = Guest::new(4, move |_, _, args| {
        log2.borrow_mut().push(args[1]);
        0
    });
    set_text(&owner2, &mut memory2, hwnd2, b"plain");
    crate::win32::user::destroy_window(&owner2, &mut memory2, hwnd2);
    assert!(!seen2.borrow().contains(&u64::from(WM_RENDERALLFORMATS)));
    assert_eq!(get_text(&owner2, &mut memory2).as_deref(), Some(&b"plain"[..]));
    end(&owner);
    end(&other);
    end(&owner2);
    end(&other2);
}

/// DELAYCB.EXE and DELAYCB32.EXE (delaycb.c until #1048, #519) step
/// by step, without the program or its two child processes: the owner
/// promises Unicode text and a format of its own; a second process
/// finds both (and CF_TEXT) there and its GetClipboardData asks the
/// owner for the text alone, once; the owner destroys its window and
/// renders its own format on WM_RENDERALLFORMATS, which comes once and
/// before WM_DESTROY; a third process finds both there and nobody
/// owning the clipboard. In a 32- and a 64-bit process.
#[test]
fn delaycb_guest_steps_promise_paste_elsewhere_and_the_owner_going() {
    use std::{cell::RefCell, rc::Rc};
    const TEXT: &str = "Za\u{17C}\u{F3}\u{142}\u{107} \u{1F600} delayed";
    const AT_THE_END: &[u8] = b"rendered at the end\0";
    for ptr_size in [4, 8] {
        let (owner, other, hwnd) = owner_and_other();
        owner.shared.borrow_mut().x64 = ptr_size == 8;
        other.shared.borrow_mut().x64 = ptr_size == 8;
        let custom = id_of(&owner, &ClipFormat::Named("DELAYCB custom".into()));
        // (asked for the text, the custom format, others, WM_RENDERALLFORMATS)
        let asked: Rc<RefCell<[u32; 4]>> = Rc::default();
        let messages: Rc<RefCell<Vec<u64>>> = Rc::default();
        let (counts, log, me) = (asked.clone(), messages.clone(), owner.clone());
        let mut memory = Guest::new(ptr_size, move |bytes, _, args| {
            log.borrow_mut().push(args[1]);
            if args[1] == u64::from(WM_RENDERFORMAT) {
                if args[2] == u64::from(CF_UNICODETEXT) {
                    counts.borrow_mut()[0] += 1;
                    let handle = global(&me, bytes, &wide(TEXT));
                    user32(&me, bytes, "SetClipboardData", &[CF_UNICODETEXT, handle]);
                } else if args[2] == u64::from(custom) {
                    counts.borrow_mut()[1] += 1;
                    let handle = global(&me, bytes, b"custom data\0");
                    user32(&me, bytes, "SetClipboardData", &[custom, handle]);
                } else {
                    counts.borrow_mut()[2] += 1;
                }
            } else if args[1] == u64::from(WM_RENDERALLFORMATS) {
                counts.borrow_mut()[3] += 1;
                if user32(&me, bytes, "OpenClipboard", &[args[0] as u32]) != 0 {
                    if user32(&me, bytes, "GetClipboardOwner", &[]) == args[0] as u32 {
                        let handle = global(&me, bytes, AT_THE_END);
                        user32(&me, bytes, "SetClipboardData", &[custom, handle]);
                    }
                    user32(&me, bytes, "CloseClipboard", &[]);
                }
            }
            0
        });
        assert_eq!(user32(&owner, &mut memory, "OpenClipboard", &[hwnd]), 1);
        user32(&owner, &mut memory, "EmptyClipboard", &[]);
        user32(&owner, &mut memory, "SetClipboardData", &[CF_UNICODETEXT, 0]);
        user32(&owner, &mut memory, "SetClipboardData", &[custom, 0]);
        user32(&owner, &mut memory, "CloseClipboard", &[]);
        // "promised: 1 1, owner mine: yes, rendered so far: 0"
        assert_eq!(user32(&owner, &mut memory, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
        assert_eq!(user32(&owner, &mut memory, "IsClipboardFormatAvailable", &[custom]), 1);
        assert_eq!(user32(&owner, &mut memory, "GetClipboardOwner", &[]), hwnd);
        assert_eq!(*asked.borrow(), [0, 0, 0, 0], "rendered before anyone asked");

        // "paste": the second process.
        let their_custom = id_of(&other, &ClipFormat::Named("DELAYCB custom".into()));
        let mut paste = OffCpu(Bytes(Default::default(), ptr_size));
        assert_eq!(user32(&other, &mut paste, "IsClipboardFormatAvailable", &[CF_UNICODETEXT]), 1);
        assert_eq!(user32(&other, &mut paste, "IsClipboardFormatAvailable", &[CF_TEXT]), 1);
        assert_eq!(user32(&other, &mut paste, "IsClipboardFormatAvailable", &[their_custom]), 1);
        assert_eq!(user32(&other, &mut paste, "OpenClipboard", &[0]), 1);
        // (Its thread waits; the owner, looking for messages, renders.)
        assert_eq!(user32(&other, &mut paste, "GetClipboardData", &[CF_UNICODETEXT]), 0);
        assert!(crate::win32::user::deliver_sent(&owner, &mut memory));
        let handle = user32(&other, &mut paste, "GetClipboardData", &[CF_UNICODETEXT]);
        assert_eq!(wide_at(&mut paste, handle), TEXT, "pointer size {ptr_size}");
        let handle = user32(&other, &mut paste, "GetClipboardData", &[CF_TEXT]);
        let ansi = paste.read_bytes(handle, 32).unwrap();
        let ansi = &ansi[..ansi.iter().position(|&b| b == 0).unwrap()];
        assert!(ansi.starts_with(b"Za") && ansi.ends_with(b" delayed"), "{ansi:x?}");
        user32(&other, &mut paste, "CloseClipboard", &[]);
        // "asked for the text 1 time(s), the custom format 0, others 0"
        assert_eq!(*asked.borrow(), [1, 0, 0, 0]);

        // DestroyWindow: "WM_DESTROY: WM_RENDERALLFORMATS came first:
        // yes", "WM_RENDERALLFORMATS: 1".
        messages.borrow_mut().clear();
        assert!(crate::win32::user::destroy_window(&owner, &mut memory, hwnd));
        let seen = messages.borrow().clone();
        let at = |m: u32| seen.iter().position(|&x| x == u64::from(m));
        assert!(at(WM_RENDERALLFORMATS).is_some() && at(WM_RENDERALLFORMATS) < at(crate::win32::user::WM_DESTROY), "{seen:x?}");
        assert_eq!(*asked.borrow(), [1, 0, 0, 1]);

        // "after": a third process. Nobody owns the clipboard; what the
        // owner rendered as it went and what it rendered when asked
        // are there.
        let third = ApiContext::default();
        third.shared.borrow_mut().pid = crate::win32::kobj::with(|k| k.new_pid(1, false));
        third.shared.borrow_mut().x64 = ptr_size == 8;
        third.shared.borrow_mut().clipboard.system = owner.shared.borrow().clipboard.system.clone();
        let third_custom = id_of(&third, &ClipFormat::Named("DELAYCB custom".into()));
        let mut after = Bytes(Default::default(), ptr_size);
        assert_eq!(user32(&third, &mut after, "GetClipboardOwner", &[]), 0);
        assert_eq!(user32(&third, &mut after, "OpenClipboard", &[0]), 1);
        let handle = user32(&third, &mut after, "GetClipboardData", &[third_custom]);
        assert_ne!(handle, 0);
        assert_eq!(after.read_bytes(handle, AT_THE_END.len()).unwrap(), AT_THE_END);
        let handle = user32(&third, &mut after, "GetClipboardData", &[CF_UNICODETEXT]);
        assert_eq!(wide_at(&mut after, handle), TEXT);
        user32(&third, &mut after, "CloseClipboard", &[]);
        end(&owner);
        end(&other);
        end(&third);
    }
}

#[test]
fn a_promised_bitmap_is_asked_for_as_a_bitmap_and_read_as_a_dib() {
    // A program that promises CF_BITMAP (Paint) is asked for CF_BITMAP
    // when CF_DIB is wanted, and its bitmap is there as a DIB.
    use std::{cell::RefCell, rc::Rc};
    let ctx = process_with(0x10);
    let asked: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (log, me) = (asked.clone(), ctx.clone());
    let mut memory = Guest::new(4, move |_, _, args| {
        if args[1] == u64::from(WM_RENDERFORMAT) {
            log.borrow_mut().push(args[2]);
            let mut surface = Surface::new(2, 2, 24);
            surface.put(1, 1, 0x00FF00);
            let bitmap = me.shared.borrow_mut().gdi.insert(GdiObject::Bitmap(Bitmap { surface, dib: None }));
            set_data(&me, &mut Bytes(Default::default(), 4), CF_BITMAP, bitmap);
        }
        0
    });
    user32(&ctx, &mut memory, "OpenClipboard", &[0x10]);
    user32(&ctx, &mut memory, "EmptyClipboard", &[]);
    user32(&ctx, &mut memory, "SetClipboardData", &[CF_BITMAP, 0]);
    user32(&ctx, &mut memory, "CloseClipboard", &[]);
    assert_eq!(available_formats(&ctx, &mut memory), vec![CF_BITMAP, CF_DIB, CF_DIBV5]);
    let dib = user32(&ctx, &mut memory, "GetClipboardData", &[CF_DIB]);
    assert_eq!(asked.borrow().as_slice(), &[u64::from(CF_BITMAP)]);
    let bytes = memory.read_bytes(dib, 40 + 16).unwrap();
    assert_eq!(dib_to_surface(&bytes).and_then(|s| s.get(1, 1)), Some(0x00FF00));
    assert!(ctx.shared.borrow().clipboard.delayed.is_empty());
}

#[test]
fn the_owner_hears_that_its_contents_went() {
    use std::{cell::RefCell, rc::Rc};
    let ctx = process_with(0x10);
    let seen: Rc<RefCell<Vec<u64>>> = Rc::default();
    let log = seen.clone();
    let mut memory = Guest::new(4, move |_, _, args| {
        log.borrow_mut().push(args[1]);
        0
    });
    set_text(&ctx, &mut memory, 0x10, b"mine");
    assert!(seen.borrow().is_empty());
    set_text(&ctx, &mut memory, 0, b"someone else's");
    assert_eq!(seen.borrow().as_slice(), &[u64::from(WM_DESTROYCLIPBOARD)]);
}
