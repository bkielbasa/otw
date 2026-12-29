//! The errors threads keep, step by step as Windows answered
//! (`scripts/windows-oracle/rterr2683.cpp`, run 52459540671, all four
//! machines alike), in 64-bit and 32-bit processes. A scenario starts a
//! process ("# N"); the steps are described in the probe.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::kernel::pe::ImportName;
use crate::win32::nt6::apartment;
use crate::win32::nt6::apartment_world::{ole, World, OUT, PERSIST};

const WINDOWS: &str = include_str!("testdata/rterr2683-windows.txt");
/// Where the steps' texts and answers are.
const AT: u64 = 0x2_0000;
const TEXT_AT: u64 = 0x3_0000;

const NAMES: &[(&str, [u8; 16])] = &[
    ("unknown", ole(0)),
    ("errorinfo", IID_ERROR_INFO),
    ("restricted", IID_RESTRICTED),
    ("language", IID_LANGUAGE),
    ("language2", IID_LANGUAGE2),
    ("marshal", ole(3)),
    // (No interface of an error object's: any other IID does.)
    ("agile", ole(0x1001)),
    ("nomarshal", ole(0x1002)),
    ("inspectable", ole(0x1003)),
    ("support", ole(0x1004)),
    ("create", ole(0x1005)),
];

/// The program's own object has IErrorInfo.
fn own_has(w: &mut World, kind: u64, slot: u64, args: &[u64]) -> Option<u64> {
    (kind == PERSIST && slot == 0 && git::guid_at(w, args[1]) == IID_ERROR_INFO).then(|| {
        w.objects.get_mut(&args[0]).unwrap().refs += 1;
        w.put(args[2], args[0]);
        S_OK
    })
}

struct Process {
    w: World,
    own: u64,
    slots: [u64; 3],
}

impl Process {
    fn new(ptr_size: u32) -> Self {
        let mut w = World::new(ptr_size);
        w.hook = Some(own_has);
        let own = w.object();
        Self { w, own, slots: [0; 3] }
    }

    fn slot(&self, name: &str) -> u64 {
        match name {
            "own" => self.own,
            "none" => 0,
            _ => self.slots[Self::index(name)],
        }
    }

    fn index(name: &str) -> usize {
        usize::from(name.as_bytes()[0] - b'a')
    }

    /// A step's text in the program's memory (0: "-").
    fn text(&mut self, token: &str) -> (u64, u64) {
        let text = match token.strip_prefix("my*") {
            _ if token == "-" => return (0, 0),
            Some(length) => format!("my{}", "x".repeat(length.parse::<usize>().unwrap() - 2)),
            None => token.to_string(),
        };
        let mut bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes.extend([0, 0]);
        self.w.write_bytes(TEXT_AT as u32, &bytes).unwrap();
        (TEXT_AT, text.len() as u64)
    }

    /// A function of the Windows Runtime's that `nt` has.
    fn runtime(&mut self, name: &str, args: &[u64]) -> u64 {
        let ctx = self.w.ctx.clone();
        crate::win32::nt::call(&ctx, &mut self.w, name, args).unwrap().wide.unwrap()
    }

    fn string(&mut self, token: &str) -> u64 {
        let (at, length) = self.text(token);
        self.w.put(OUT, 0);
        assert_eq!(self.runtime("WindowsCreateString", &[at, length, OUT]), S_OK);
        self.w.get(OUT)
    }

    /// What a string given back is, in the probe's words; the string freed.
    fn word(&mut self, at: u64, error: u32) -> String {
        let bstr = self.w.get(at);
        if bstr == 0 {
            return "null".into();
        }
        let length = self.w.read_u32(bstr as u32 - 4).unwrap();
        let bytes = self.w.read_bytes(bstr as u32, length as usize).unwrap();
        let units: Vec<u16> = bytes.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let text = String::from_utf16(&units).unwrap();
        let ctx = self.w.ctx.clone();
        crate::win32::ole::free_bstr(&ctx, bstr);
        if text.starts_with("my") {
            return if units.len() <= 40 { text } else { format!("my*{}", units.len()) };
        }
        match crate::win32::sysmsg::message(&ctx, error, 0) {
            Ok(system) if system == text => "system+".into(),
            _ => "other".into(),
        }
    }

    /// The object's interface `iid`, a reference of it, and the answer.
    fn query(&mut self, object: u64, iid: &[u8; 16]) -> (u64, u64) {
        self.w.write_bytes(AT as u32, iid).unwrap();
        self.w.put(OUT, 0x77);
        let hr = self.w.api("RtError_QueryInterface", &[object, AT, OUT]);
        (hr, self.w.get(OUT))
    }

    fn release(&mut self, object: u64) -> u64 {
        self.w.api("RtError_Release", &[object])
    }

    /// `method` of the object's interface `iid`, its answers from AT on.
    fn ask(&mut self, object: u64, iid: &[u8; 16], method: &str) -> u64 {
        let (hr, face) = self.query(object, iid);
        assert_eq!(hr, S_OK);
        for i in 0..4 {
            self.w.put(AT + 8 * i, 0x77);
        }
        let hr = self.w.api(method, &[face, AT, AT + 8, AT + 16, AT + 24]);
        self.release(face);
        hr
    }

    fn details(&mut self, object: u64) -> String {
        let hr = self.ask(object, &IID_RESTRICTED, "RtError_GetErrorDetails");
        let error = self.w.read_u32(AT as u32 + 8).unwrap();
        let (description, text, sid) = (self.word(AT, error), self.word(AT + 16, error), self.word(AT + 24, error));
        format!("{hr:08x} error {error:08x} description {description} text {text} sid {sid}")
    }

    fn info(&mut self, object: u64) -> String {
        let error = code_of(&self.w.ctx.clone(), &mut self.w, object);
        let guid = self.ask(object, &IID_ERROR_INFO, "RtError_GetGUID");
        let zero = self.w.read_u32(AT as u32).unwrap();
        let mut texts = Vec::new();
        for method in ["RtError_GetSource", "RtError_GetDescription", "RtError_GetHelpFile"] {
            let hr = self.ask(object, &IID_ERROR_INFO, method);
            texts.push(format!("{hr:08x} {}", self.word(AT, error)));
        }
        let hr = self.ask(object, &IID_ERROR_INFO, "RtError_GetHelpContext");
        let context = self.w.read_u32(AT as u32).unwrap();
        format!("guid {guid:08x} {zero:08x} source {} description {} help {} context {hr:08x} {context:x}", texts[0], texts[1], texts[2])
    }

    /// An object a method of the language's interface gives: the answer.
    fn linked(&mut self, object: u64, method: &str) -> (String, u64) {
        let hr = self.ask(object, &IID_LANGUAGE2, method);
        let got = self.w.get(AT);
        (format!("{hr:08x} {}", if got == 0 { "null" } else { "some" }), got)
    }

    fn push(&mut self, object: u64, exception: u64) -> String {
        let (_, face) = self.query(object, &IID_LANGUAGE2);
        let hr = self.w.api("RtError_CapturePropagationContext", &[face, exception]);
        self.release(face);
        format!("{hr:08x}")
    }

    /// One step's outcome, in the probe's words.
    fn step(&mut self, words: &[&str]) -> String {
        let number = |i: usize| u64::from_str_radix(words[i], 16).unwrap();
        let ctx = self.w.ctx.clone();
        if ["release", "details", "exception", "headof", "previousof", "push"].contains(&words[0]) && self.slot(words[1]) == 0 {
            return "nothing".into();
        }
        match words[0] {
            "iid" => {
                let b = NAMES.iter().find(|(name, _)| *name == words[1]).unwrap().1;
                let (first, second, third) = (u32::from_le_bytes([b[0], b[1], b[2], b[3]]), u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]]));
                let rest: String = b[10..].iter().map(|b| format!("{b:02X}")).collect();
                format!("{{{first:08X}-{second:04X}-{third:04X}-{:02X}{:02X}-{rest}}}", b[8], b[9])
            }
            // (The apartment: RoInitialize itself makes none in OTW.)
            "init" => format!("{:08x}", apartment::co_initialize(&ctx, self.w.thread, 0, 0)),
            "uninit" => {
                apartment::uninitialize(&ctx, &mut self.w);
                "done".into()
            }
            "originate" => {
                let text = self.string(words[2]);
                self.w.api("RoOriginateError", &[number(1), text]).to_string()
            }
            "originatew" => {
                let (text, _) = self.text(words[3]);
                self.w.api("RoOriginateErrorW", &[number(1), words[2].parse().unwrap(), text]).to_string()
            }
            "language" => {
                let text = self.string(words[2]);
                self.w.api("RoOriginateLanguageException", &[number(1), text, self.slot(words[3])]).to_string()
            }
            "transform" => {
                let text = self.string(words[3]);
                self.w.api("RoTransformError", &[number(1), number(2), text]).to_string()
            }
            "transformw" => {
                let (text, _) = self.text(words[4]);
                self.w.api("RoTransformErrorW", &[number(1), number(2), words[3].parse().unwrap(), text]).to_string()
            }
            "factory" | "activate" => {
                let class = self.string(words[1]);
                self.w.put(OUT, 0x77);
                let hr = if words[0] == "factory" { self.runtime("RoGetActivationFactory", &[class, AT, OUT]) } else { self.runtime("RoActivateInstance", &[class, OUT]) };
                format!("{hr:08x} {}", if self.w.get(OUT) == 0 { "null" } else { "some" })
            }
            "restricted" | "match" | "errorinfo" => {
                self.w.put(OUT, 0x77);
                let hr = match words[0] {
                    "restricted" => self.w.api("GetRestrictedErrorInfo", &[OUT]),
                    "match" => self.w.api("RoGetMatchingRestrictedErrorInfo", &[number(1), OUT]),
                    _ => self.w.api("GetErrorInfo", &[0, OUT]),
                };
                let object = self.w.get(OUT);
                if object == 0 {
                    return format!("{hr:08x} null");
                }
                let got = if words[0] == "errorinfo" { self.info(object) } else { self.details(object) };
                format!("{hr:08x} {got} left {}", self.release(object))
            }
            "take" | "takeinfo" => {
                self.w.put(OUT, 0x77);
                let hr = if words[0] == "take" { self.w.api("GetRestrictedErrorInfo", &[OUT]) } else { self.w.api("GetErrorInfo", &[0, OUT]) };
                let object = self.w.get(OUT);
                self.slots[Self::index(words[1])] = object;
                format!("{hr:08x} {}", if object == 0 { "null" } else { "some" })
            }
            "put" | "putinfo" => {
                let mut object = self.slot(words[1]);
                let iid = if words[0] == "put" { IID_RESTRICTED } else { IID_ERROR_INFO };
                if object != 0 && object != self.own {
                    object = self.query(object, &iid).1;
                    self.release(object);
                }
                let hr = if words[0] == "put" { self.w.api("SetRestrictedErrorInfo", &[object]) } else { self.w.api("SetErrorInfo", &[0, object]) };
                format!("{hr:08x}")
            }
            "query" => {
                let object = self.slot(words[1]);
                let iid = NAMES.iter().find(|(name, _)| *name == words[2]).unwrap().1;
                let (hr, got) = self.query(object, &iid);
                if got != 0 {
                    self.release(got);
                }
                format!("{hr:08x} {}", if got == 0 { "null" } else if got == object { "same" } else { "another" })
            }
            "same" => {
                let faces = [1, 2].map(|i| {
                    let object = self.slot(words[i]);
                    let (_, face) = self.query(object, &ole(0));
                    self.release(face);
                    face
                });
                if faces[0] == faces[1] { "yes".into() } else { "no".into() }
            }
            "details" => self.details(self.slot(words[1])),
            "info" => self.info(self.slot(words[1])),
            "reference" => {
                let hr = self.ask(self.slot(words[1]), &IID_RESTRICTED, "RtError_GetReference");
                format!("{hr:08x} {}", self.word(AT, 0))
            }
            "exception" => {
                let hr = self.ask(self.slot(words[1]), &IID_LANGUAGE, "RtError_GetLanguageException");
                let got = self.w.get(AT);
                if got == self.own {
                    self.w.objects.get_mut(&got).unwrap().refs -= 1;
                }
                format!("{hr:08x} {}", if got == 0 { "null" } else if got == self.own { "own" } else { "another" })
            }
            "chain" => {
                let object = self.slot(words[1]);
                let (previous, _) = self.linked(object, "RtError_GetPreviousLanguageExceptionErrorInfo");
                let (head, _) = self.linked(object, "RtError_GetPropagationContextHead");
                let captured = self.push(object, 0);
                let (previous_after, _) = self.linked(object, "RtError_GetPreviousLanguageExceptionErrorInfo");
                let (head_after, _) = self.linked(object, "RtError_GetPropagationContextHead");
                format!("previous {previous} head {head} captured {captured} previous {previous_after} head {head_after}")
            }
            "push" => self.push(self.slot(words[1]), self.slot(words[2])),
            "headof" | "previousof" => {
                let method = if words[0] == "headof" { "RtError_GetPropagationContextHead" } else { "RtError_GetPreviousLanguageExceptionErrorInfo" };
                let (answer, got) = self.linked(self.slot(words[1]), method);
                self.slots[Self::index(words[2])] = got;
                answer
            }
            "release" => self.release(self.slot(words[1])).to_string(),
            "own" => self.w.refs(self.own).to_string(),
            "clear" => {
                self.w.api("RoClearError", &[]);
                "done".into()
            }
            "capture" => format!("{:08x}", self.w.api("RoCaptureErrorContext", &[number(1)])),
            "flags" => {
                let hr = self.w.api("RoGetErrorReportingFlags", &[OUT]);
                format!("{hr:08x} {:x}", self.w.read_u32(OUT as u32).unwrap())
            }
            "setflags" => format!("{:08x}", self.w.api("RoSetErrorReportingFlags", &[number(1)])),
            "resolve" => {
                let (text, _) = self.text(words[1]);
                self.w.put(OUT, 0x77);
                let hr = self.w.api("RoResolveRestrictedErrorInfoReference", &[text, OUT]);
                format!("{hr:08x} {}", if self.w.get(OUT) == 0 { "null" } else { "some" })
            }
            "nullinfo" => format!("{:08x}", self.w.api("GetErrorInfo", &[0, 0])),
            "nullflags" => format!("{:08x}", self.w.api("RoGetErrorReportingFlags", &[0])),
            other => panic!("{other}"),
        }
    }
}

/// Windows' line without the lengths of the texts OTW has its own words
/// for.
fn without_lengths(line: &str) -> String {
    line.split(' ').map(|word| if word.starts_with("other(") { "other" } else { word }).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_threads_error_is_kept_and_given_back_as_on_windows() {
    for ptr_size in [8, 4] {
        let mut process = Process::new(ptr_size);
        let (mut scenario, mut steps) = ("", 0);
        for line in WINDOWS.lines() {
            if line.starts_with('#') {
                process = Process::new(ptr_size);
                scenario = line;
                continue;
            }
            // (OTW's have no IMarshal.)
            if line.starts_with("query a marshal") {
                continue;
            }
            let (step, answer) = line.split_once(" = ").unwrap();
            let mut words: Vec<&str> = step.split(' ').collect();
            process.w.thread = 1;
            if words[0] == "other" {
                words.remove(0);
                process.w.thread = 2;
            }
            assert_eq!(process.step(&words), without_lengths(answer), "{scenario}: {step} ({ptr_size})");
            steps += 1;
        }
        assert!(steps > 400, "{steps}");
    }
}

#[test]
fn both_widths_have_them() {
    for (name, count) in [
        ("GetRestrictedErrorInfo", 1),
        ("SetRestrictedErrorInfo", 1),
        ("RoOriginateError", 2),
        ("RoOriginateErrorW", 3),
        ("RoOriginateLanguageException", 3),
        ("RoTransformError", 3),
        ("RoTransformErrorW", 4),
        ("RoGetMatchingRestrictedErrorInfo", 2),
        ("RoResolveRestrictedErrorInfoReference", 2),
        ("RoCaptureErrorContext", 1),
        ("RoClearError", 0),
        ("RoGetErrorReportingFlags", 1),
        ("RoSetErrorReportingFlags", 1),
    ] {
        let import = ImportName::ByName(name.into());
        for dll in ["api-ms-win-core-winrt-error-l1-1-0.dll", "api-ms-win-core-winrt-error-l1-1-1.dll", "combase.dll"] {
            assert_eq!(crate::win32::arg_count(dll, &import), Some(count), "{dll} {name}");
            let ctx = ApiContext::default();
            ctx.shared.borrow_mut().x64 = true;
            assert_eq!(crate::win32::x64::arg_count(&ctx, dll, &import), Some(count), "{dll} {name}");
        }
    }
}

#[test]
fn every_method_is_an_entry_point_with_its_arguments() {
    let entries = crate::win32::entry_points();
    for method in FACES.iter().flat_map(|face| face.iter()) {
        assert_eq!(entries.iter().filter(|(_, name)| name == method).count(), 1, "{method}");
        assert!(arg_count(method).is_some(), "{method}");
    }
}

#[test]
fn an_answer_without_a_place_takes_nothing() {
    for ptr_size in [8, 4] {
        let mut p = Process::new(ptr_size);
        assert_eq!(p.step(&["originate", "80004005", "my-first"]), "1");
        assert_eq!(p.w.api("GetRestrictedErrorInfo", &[0]), E_POINTER);
        assert_eq!(p.w.api("RoGetMatchingRestrictedErrorInfo", &[0x8000_4005, 0]), E_POINTER);
        p.step(&["take", "a"]);
        assert_ne!(p.slots[0], 0);
        assert_eq!(p.w.api("RtError_GetErrorDetails", &[p.slots[0], 0, 0, 0, 0]), E_POINTER);
        assert_eq!(p.release(p.slots[0]), 0);
    }
}
