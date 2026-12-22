//! Tests of the interpreter mode (#1323, `interpret`): the interpreter
//! runs the program's code, Unicorn what is hooked and what the
//! interpreter stops at, and both end where Unicorn alone would.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::interpret::Interpreter;
use super::*;

const CODE: u64 = 0x0040_0000;
const DATA: u64 = 0x0060_0000;
const STACK: u64 = 0x0050_0000;
/// An "import": hooked, as OTW's thunks are.
const THUNK: u64 = 0x0040_0800;

/// What a run left: its result, the registers (EAX..EDI, EIP), the
/// data page, the interpreter's counts.
struct Ran {
    result: Result<(), uc_error>,
    registers: Vec<u64>,
    data: Vec<u8>,
    interpreter: Option<Rc<Interpreter>>,
}

/// A 32-bit CPU with `code` at CODE, a stack and a data page; the
/// thunk hooked (EAX = 42 plus its argument, a stdcall return); with
/// the interpreter or without.
fn run(code: &[u8], interpret: bool) -> Ran {
    let process = ProcessShared::new(false);
    let mut uc = thread_cpu(false).unwrap();
    let state = Rc::new(RefCell::new(RunState::new(process.clone())));
    let cursor = process.space.attach(&mut uc);
    state.borrow_mut().cursor = Some(cursor);
    let flags = state.borrow().flags.clone();
    process.space.register(cursor, uc.get_handle() as usize, flags);
    map_in(&mut uc, &state, CODE, 0x1000).unwrap();
    map_in(&mut uc, &state, STACK, 0x1_0000).unwrap();
    map_in(&mut uc, &state, DATA, 0x1000).unwrap();
    uc.mem_write(CODE, code).unwrap();
    // The thunk: `ret 4`, which the hook never lets run.
    uc.mem_write(THUNK, &[0xC2, 0x04, 0x00]).unwrap();
    uc.add_code_hook(THUNK, THUNK, |uc, _, _| {
        let esp = uc.reg_read(Reg::ESP).unwrap();
        let mut words = [0u8; 8];
        uc.mem_read(esp, &mut words).unwrap();
        let back = u32::from_le_bytes(words[..4].try_into().unwrap()) as u64;
        let argument = u32::from_le_bytes(words[4..].try_into().unwrap()) as u64;
        uc.reg_write(Reg::EAX, 42 + argument).unwrap();
        uc.reg_write(Reg::ESP, esp + 8).unwrap();
        uc.reg_write(Reg::EIP, back).unwrap();
    })
    .unwrap();
    uc.reg_write(Reg::ESP, STACK + 0x8000).unwrap();
    // A thread's x87 state, as OTW starts one: masked, empty.
    uc.reg_write(Reg::FPCW, 0x027F).unwrap();
    uc.reg_write(Reg::FPTAG, 0xFFFF).unwrap();
    let interpreter = interpret.then(|| Rc::new(Interpreter::new(vec![(THUNK, THUNK + 3)], 0)));
    state.borrow_mut().interpreter = interpreter.clone();
    let result = emulate(&mut uc, &state, CODE, (CODE + code.len() as u64) as u32, 0, 0);
    let registers = [Reg::EAX, Reg::ECX, Reg::EDX, Reg::EBX, Reg::ESP, Reg::EBP, Reg::ESI, Reg::EDI, Reg::EIP].iter().map(|&r| uc.reg_read(r).unwrap()).collect();
    let data = uc.mem_read_as_vec(DATA, 0x100).unwrap();
    process.space.detach(cursor);
    Ran { result, registers, data, interpreter }
}

/// A loop with memory, flags, a string instruction and the x87, and a
/// call through the hooked thunk: the interpreter runs all of it but the
/// thunk, and ends with Unicorn's registers and memory.
#[test]
fn the_interpreter_runs_the_program_and_unicorn_the_hooked_call() {
    let mut code = vec![
        0xB9, 0x10, 0x00, 0x00, 0x00, // mov ecx, 16
        0xBF, 0x00, 0x00, 0x60, 0x00, // mov edi, DATA
        0x31, 0xC0, // xor eax, eax
        // again: add eax, ecx; stosd; loop again
        0x01, 0xC8, 0xAB, 0xE2, 0xFB,
        0x89, 0xC3, // mov ebx, eax
        0xD9, 0xE8, // fld1
        0xD8, 0xC0, // fadd st0, st0
        0xDB, 0x1D, 0x80, 0x00, 0x60, 0x00, // fistp dword [DATA + 0x80]
        0x6A, 0x07, // push 7
    ];
    // call THUNK
    let call_at = CODE + code.len() as u64;
    code.push(0xE8);
    code.extend_from_slice(&((THUNK as i64 - (call_at as i64 + 5)) as i32).to_le_bytes());
    code.extend_from_slice(&[0x8D, 0x34, 0x18]); // lea esi, [eax + ebx]
    let (plain, interpreted) = (run(&code, false), run(&code, true));
    assert_eq!(plain.result, Ok(()));
    assert_eq!(interpreted.result, Ok(()));
    assert_eq!(interpreted.registers, plain.registers);
    assert_eq!(interpreted.registers[6], 49 + 136, "ESI: the call's result and the loop's sum");
    assert_eq!(interpreted.data, plain.data);
    assert_eq!(interpreted.data[0x80..0x84], 2u32.to_le_bytes());
    let interpreter = interpreted.interpreter.unwrap();
    assert_eq!(interpreter.hooks.get(), 1, "Unicorn ran the thunk");
    assert_eq!(interpreter.interpreted.get(), 3 + 3 * 16 + 7, "and nothing else");
    assert_eq!((interpreter.missing.get(), interpreter.faults.get()), (0, 0));
}

/// A read of unmapped memory: Unicorn makes the fault (its hooks would
/// raise it in the program), at the instruction, as without the
/// interpreter.
#[test]
fn a_fault_is_left_to_unicorn() {
    // mov eax, 5; mov eax, [0x10]; nop
    let code = [0xB8, 0x05, 0, 0, 0, 0xA1, 0x10, 0, 0, 0, 0x90];
    let (plain, interpreted) = (run(&code, false), run(&code, true));
    assert_eq!(plain.result, Err(uc_error::READ_UNMAPPED));
    assert_eq!(interpreted.result, plain.result);
    assert_eq!(interpreted.registers, plain.registers);
    assert_eq!(interpreted.registers[8], CODE + 5, "EIP at the faulting instruction");
    assert_eq!(interpreted.interpreter.unwrap().faults.get(), 1);
}

/// An instruction the interpreter does not have (SSE3's `haddps`; it
/// reports SSE2 and no later): Unicorn runs it, the interpreter goes on
/// after it, and it is counted (and logged) as one it lacks.
#[test]
fn an_instruction_the_interpreter_lacks_runs_in_unicorn() {
    let code = [
        0xB8, 0x00, 0x00, 0x80, 0x3F, // mov eax, 1.0f
        0x66, 0x0F, 0x6E, 0xC0, // movd xmm0, eax
        0xF2, 0x0F, 0x7C, 0xC0, // haddps xmm0, xmm0
        0x66, 0x0F, 0x7E, 0xC1, // movd ecx, xmm0
    ];
    let (plain, interpreted) = (run(&code, false), run(&code, true));
    assert_eq!((plain.result, interpreted.result), (Ok(()), Ok(())));
    assert_eq!(interpreted.registers[1], 0x3F80_0000, "ECX: 1.0 + 0.0");
    assert_eq!(interpreted.registers, plain.registers);
    let interpreter = interpreted.interpreter.unwrap();
    assert_eq!((interpreter.missing.get(), interpreter.interpreted.get()), (1, 3));
}

/// Threads that take turns (#1107) change at the end of a time slice
/// counted in instructions the interpreter ran, as Unicorn counts its
/// own: a thread spinning in its own code gives the others their turn.
#[test]
fn the_interpreter_keeps_the_time_slice() {
    let interpreter = Interpreter::new(Vec::new(), 3);
    assert!(!interpreter.take_slice());
    let ran: Vec<bool> = (0..4).map(|_| interpreter.tick()).collect();
    assert_eq!(ran, [true, true, false, true], "the third ends the slice, the next one begins");
    assert!(interpreter.take_slice(), "the run says why it stopped");
    assert!(!interpreter.take_slice(), "once");
    let unsliced = Interpreter::new(Vec::new(), 0);
    assert!((0..10).all(|_| unsliced.tick()) && !unsliced.take_slice(), "0: no slices");
}
