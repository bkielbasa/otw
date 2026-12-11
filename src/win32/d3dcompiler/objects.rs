//! Buffers read and written by address (UAVs, structured and raw buffer
//! resources, group-shared memory), their atomics and methods, barriers,
//! and a geometry shader's output streams.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::dxbc;
use super::gen::{err, Addr, At, BufRef, Gen, Val, R};
use super::parse::Expr;
use super::types::{packed_size, BufKind, Counter, Ty, B, UINT};
use crate::win32::d3d11::dxbc::{file, op, Operand};

/// sync's flags: threads in group, group-shared memory, UAVs in the
/// group, UAVs everywhere.
const SYNC_THREADS: u8 = 1;
const SYNC_SHARED: u8 = 2;
const SYNC_UAV_GLOBAL: u8 = 8;

impl Gen {
    /// `a + b` as uint (constants folded).
    pub(super) fn add_uint(&mut self, a: &Val, b: &Val) -> R<Val> {
        match (a.as_imm(), b.as_imm()) {
            (Some(x), Some(y)) => Ok(Val::uint(x[0].wrapping_add(y[0]))),
            (_, Some([0, ..])) => Ok(a.clone()),
            (Some([0, ..]), _) => Ok(b.clone()),
            _ => self.op(op::IADD, UINT, &[a, b]),
        }
    }

    /// `a * b` as uint (constants folded).
    pub(super) fn mul_uint(&mut self, a: &Val, b: &Val) -> R<Val> {
        match (a.as_imm(), b.as_imm()) {
            (Some(x), Some(y)) => Ok(Val::uint(x[0].wrapping_mul(y[0]))),
            (_, Some([1, ..])) => Ok(a.clone()),
            (Some([1, ..]), _) => Ok(b.clone()),
            _ => self.op2(op::IMUL, UINT, false, &[a, b]),
        }
    }

    /// A value of `ty` `bytes` further on than `b`.
    pub(super) fn buf_offset(&mut self, ty: &Ty, b: &BufRef, bytes: u32) -> R<Val> {
        let mut b = b.clone();
        match &mut b.addr {
            Addr::Structured(_, byte) | Addr::Raw(byte) => *byte = self.add_uint(byte, &Val::uint(bytes))?,
            Addr::Typed(_) => return err("a structure in a typed buffer"),
        }
        b.whole = false;
        Ok(Val { ty: ty.clone(), at: At::Buf(Box::new(b)) })
    }

    /// The operand naming the buffer, reading its components in order or
    /// writing `mask`.
    fn buf_operand(b: &BufRef, mask: u8) -> Operand {
        dxbc::reg(b.file, 1, [b.slot, 0, 0], mask)
    }

    /// The address operands of a load or store.
    fn buf_address(&mut self, b: &BufRef) -> R<Vec<Operand>> {
        Ok(match &b.addr {
            Addr::Typed(coord) => vec![self.src(coord)?],
            Addr::Structured(index, byte) => vec![self.src(index)?, self.src(byte)?],
            Addr::Raw(byte) => vec![self.src(byte)?],
        })
    }

    /// The address as one operand (atomics): coordinates, (structure,
    /// byte) or a byte address.
    fn atomic_address(&mut self, b: &BufRef) -> R<Operand> {
        match &b.addr {
            Addr::Typed(coord) => self.src(coord),
            Addr::Raw(byte) => self.src(byte),
            Addr::Structured(index, byte) => {
                let pair = Val { ty: Ty::Vector(B::Uint, 2), at: At::Gather(vec![index.clone(), byte.clone()]) };
                let pair = self.materialize(&pair)?;
                self.src(&pair)
            }
        }
    }

    /// Read a scalar or vector of `ty` from a buffer.
    pub(super) fn buf_load(&mut self, ty: &Ty, b: &BufRef) -> R<Val> {
        if !ty.is_vector_like() {
            return err(format!("a {} read from a buffer as one value", ty.name()));
        }
        if b.whole {
            return err("group-shared array used as a value");
        }
        let stored = ty.with_base(if ty.base() == Some(B::Bool) { B::Uint } else { ty.base().unwrap_or(B::Uint) });
        let t = self.tmp(&stored);
        let d = self.dst(&t)?;
        let mut ops = vec![d];
        ops.extend(self.buf_address(b)?);
        ops.push(Gen::buf_operand(b, 0xF));
        let opcode = match b.addr {
            Addr::Typed(_) => op::LD_UAV_TYPED,
            Addr::Structured(..) => op::LD_STRUCTURED,
            Addr::Raw(_) => op::LD_RAW,
        };
        self.emit(opcode, &ops);
        if ty.base() == Some(B::Bool) {
            // A bool is stored as 0 or 1.
            return self.convert(&t, B::Bool);
        }
        Ok(t.retyped(ty.clone()))
    }

    /// Write a scalar or vector `value` of `ty` to a buffer.
    pub(super) fn buf_store(&mut self, ty: &Ty, b: &BufRef, value: &Val) -> R<()> {
        if b.file == file::RESOURCE {
            return err("X3025: a shader resource buffer is read-only");
        }
        let value = if ty.base() == Some(B::Bool) { self.convert(value, B::Uint)? } else { value.clone() };
        let n = ty.comps().max(1);
        let value = self.widen(&value, n)?;
        let value = self.materialize_value(&value)?;
        let typed = matches!(b.addr, Addr::Typed(_));
        // Typed: every component of the element (the format keeps what
        // it has); the others as many dwords as the value has.
        let mask = if typed { 0xF } else { super::gen::mask(n) };
        let mut ops = vec![Gen::buf_operand(b, mask)];
        ops.extend(self.buf_address(b)?);
        ops.push(self.src(&value)?);
        let opcode = match b.addr {
            Addr::Typed(_) => op::STORE_UAV_TYPED,
            Addr::Structured(..) => op::STORE_STRUCTURED,
            Addr::Raw(_) => op::STORE_RAW,
        };
        self.emit(opcode, &ops);
        Ok(())
    }

    /// The Interlocked* intrinsics and the barriers (None: not one).
    pub(super) fn compute_intrinsic(&mut self, name: &str, args: &[Expr]) -> R<Option<Val>> {
        let flags = match name {
            "GroupMemoryBarrier" => Some(SYNC_SHARED),
            "GroupMemoryBarrierWithGroupSync" => Some(SYNC_SHARED | SYNC_THREADS),
            "DeviceMemoryBarrier" => Some(SYNC_UAV_GLOBAL),
            "DeviceMemoryBarrierWithGroupSync" => Some(SYNC_UAV_GLOBAL | SYNC_THREADS),
            "AllMemoryBarrier" => Some(SYNC_UAV_GLOBAL | SYNC_SHARED),
            "AllMemoryBarrierWithGroupSync" => Some(SYNC_UAV_GLOBAL | SYNC_SHARED | SYNC_THREADS),
            _ => None,
        };
        if let Some(flags) = flags {
            if !args.is_empty() {
                return err(format!("'{name}' takes no arguments"));
            }
            let at = self.emit(op::SYNC, &[]);
            self.program.instructions[at].return_type = flags;
            return Ok(Some(Val::void()));
        }
        let Some(kind) = name.strip_prefix("Interlocked") else { return Ok(None) };
        if args.is_empty() {
            return err(format!("'{name}': no destination"));
        }
        let dest = self.expr(&args[0])?;
        let rest: Vec<Val> = args[1..].iter().map(|a| self.expr(a)).collect::<R<_>>()?;
        self.interlocked(name, kind, &dest, &rest).map(Some)
    }

    /// An atomic operation `kind` (Add, Max, CompareExchange, ...) on the
    /// buffer place `dest` with the arguments after it (the original
    /// value's place last, when asked for).
    fn interlocked(&mut self, name: &str, kind: &str, dest: &Val, args: &[Val]) -> R<Val> {
        let At::Buf(b) = &dest.at else {
            return err(format!("'{name}': the destination must be in a UAV or group-shared memory"));
        };
        let b = (**b).clone();
        if b.file == file::RESOURCE {
            return err(format!("'{name}': a shader resource buffer is read-only"));
        }
        let signed = dest.ty.base() == Some(B::Int);
        if dest.ty.comps() != 1 || !matches!(dest.ty.base(), Some(B::Int | B::Uint)) {
            return err(format!("'{name}': the destination must be an int or a uint"));
        }
        let (plain, immediate, values) = match kind {
            "Add" => (op::ATOMIC_IADD, op::IMM_ATOMIC_IADD, 1),
            "And" => (op::ATOMIC_AND, op::IMM_ATOMIC_AND, 1),
            "Or" => (op::ATOMIC_OR, op::IMM_ATOMIC_OR, 1),
            "Xor" => (op::ATOMIC_XOR, op::IMM_ATOMIC_XOR, 1),
            "Max" if signed => (op::ATOMIC_IMAX, op::IMM_ATOMIC_IMAX, 1),
            "Max" => (op::ATOMIC_UMAX, op::IMM_ATOMIC_UMAX, 1),
            "Min" if signed => (op::ATOMIC_IMIN, op::IMM_ATOMIC_IMIN, 1),
            "Min" => (op::ATOMIC_UMIN, op::IMM_ATOMIC_UMIN, 1),
            "Exchange" => (0, op::IMM_ATOMIC_EXCH, 1),
            "CompareStore" => (op::ATOMIC_CMP_STORE, 0, 2),
            "CompareExchange" => (0, op::IMM_ATOMIC_CMP_EXCH, 2),
            _ => return err(format!("unknown intrinsic '{name}'")),
        };
        if args.len() != values && args.len() != values + 1 {
            return err(format!("'{name}': wrong number of arguments"));
        }
        let original = args.get(values).cloned();
        let mut sources = Vec::new();
        for v in &args[..values] {
            let v = self.coerce(v, &dest.ty)?;
            let v = self.materialize_value(&v)?;
            sources.push(self.src(&v)?);
        }
        let address = self.atomic_address(&b)?;
        let target = Gen::buf_operand(&b, 1);
        match original {
            None if plain != 0 => {
                let mut ops = vec![target, address];
                ops.extend(sources);
                self.emit(plain, &ops);
            }
            None => return err(format!("'{name}' needs the original value's place")),
            Some(out) if immediate != 0 => {
                let t = self.tmp(&dest.ty);
                let d = self.dst(&t)?;
                let mut ops = vec![d, target, address];
                ops.extend(sources);
                self.emit(immediate, &ops);
                let v = self.coerce(&t, &out.ty)?;
                self.store(&out, &v)?;
            }
            Some(_) => return err(format!("'{name}': wrong number of arguments")),
        }
        Ok(Val::void())
    }

    /// A method of a buffer object at u# or t# `slot`.
    pub(super) fn buffer_method(&mut self, uav: bool, kind: &BufKind, slot: u32, name: &str, args: &[Expr]) -> R<Val> {
        let f = if uav { file::UNORDERED_ACCESS_VIEW } else { file::RESOURCE };
        let object = Operand { swizzle: [0, 1, 2, 3], ..dxbc::reg(f, 1, [slot, 0, 0], 0xF) };
        let raw_at = |g: &mut Gen, e: &Expr| -> R<BufRef> {
            let a = g.expr(e)?;
            let a = g.coerce(&a, &UINT)?;
            let a = g.materialize(&a)?;
            Ok(BufRef { file: f, slot, addr: Addr::Raw(a), whole: false })
        };
        match (kind, name) {
            (BufKind::Raw, "Load" | "Load2" | "Load3" | "Load4") => {
                let n = name[4..].parse::<u8>().unwrap_or(1);
                let b = raw_at(self, args.first().ok_or("Load needs an address")?)?;
                self.buf_load(&Ty::vec(B::Uint, n), &b)
            }
            (BufKind::Raw, "Store" | "Store2" | "Store3" | "Store4") => {
                let n = name[5..].parse::<u8>().unwrap_or(1);
                if args.len() != 2 {
                    return err(format!("'{name}' takes an address and a value"));
                }
                let b = raw_at(self, &args[0])?;
                let ty = Ty::vec(B::Uint, n);
                let v = self.expr(&args[1])?;
                let v = self.coerce(&v, &ty)?;
                self.buf_store(&ty, &b, &v)?;
                Ok(Val::void())
            }
            (BufKind::Raw, _) if name.starts_with("Interlocked") => {
                let b = raw_at(self, args.first().ok_or("an atomic needs an address")?)?;
                let dest = Val { ty: UINT, at: At::Buf(Box::new(b)) };
                let rest: Vec<Val> = args[1..].iter().map(|a| self.expr(a)).collect::<R<_>>()?;
                self.interlocked(name, &name["Interlocked".len()..], &dest, &rest)
            }
            (BufKind::Typed(_) | BufKind::Structured(..), "Load") => {
                let index = self.expr(args.first().ok_or("Load needs an address")?)?;
                let object = Val { ty: Ty::Buf(uav, Box::new(kind.clone())), at: At::Object(slot) };
                let place = self.element(&object, &index)?;
                self.copy(&place)
            }
            (BufKind::Structured(ty, Counter::Append), "Append") => {
                let v = self.expr(args.first().ok_or("Append needs a value")?)?;
                let v = self.coerce(&v, ty)?;
                let index = self.tmp(&UINT);
                let d = self.dst(&index)?;
                self.emit(op::IMM_ATOMIC_ALLOC, &[d, dxbc::reg(f, 1, [slot, 0, 0], 0)]);
                let place = Val { ty: ty.clone(), at: At::Buf(Box::new(BufRef { file: f, slot, addr: Addr::Structured(index, Val::uint(0)), whole: false })) };
                self.store(&place, &v)?;
                Ok(Val::void())
            }
            (BufKind::Structured(ty, Counter::Consume), "Consume") => {
                let index = self.tmp(&UINT);
                let d = self.dst(&index)?;
                self.emit(op::IMM_ATOMIC_CONSUME, &[d, dxbc::reg(f, 1, [slot, 0, 0], 0)]);
                let place = Val { ty: ty.clone(), at: At::Buf(Box::new(BufRef { file: f, slot, addr: Addr::Structured(index, Val::uint(0)), whole: false })) };
                self.copy(&place)
            }
            (BufKind::Structured(..), "IncrementCounter" | "DecrementCounter") if uav => {
                let t = self.tmp(&UINT);
                let d = self.dst(&t)?;
                let opcode = if name == "IncrementCounter" { op::IMM_ATOMIC_ALLOC } else { op::IMM_ATOMIC_CONSUME };
                self.emit(opcode, &[d, dxbc::reg(f, 1, [slot, 0, 0], 0)]);
                Ok(t)
            }
            (_, "GetDimensions") => {
                let mut outs: Vec<Val> = Vec::new();
                for a in args {
                    outs.push(self.expr(a)?);
                }
                let t = self.tmp(&Ty::Vector(B::Uint, 4));
                let d = self.dst(&t)?;
                let mut values: Vec<Val> = Vec::new();
                match kind {
                    BufKind::Typed(info) if info.dim != 1 => {
                        let mip = self.src(&Val::uint(0))?;
                        let at = self.emit(op::RESINFO, &[d, mip, object]);
                        self.program.instructions[at].return_type = 2;
                        let dims = info.load_comps();
                        for c in 0..dims {
                            values.push(self.component(&t, c)?);
                        }
                    }
                    BufKind::Structured(ty, _) => {
                        self.emit(op::BUFINFO, &[d, object]);
                        values.push(self.component(&t, 0)?);
                        values.push(Val::uint(packed_size(ty)));
                    }
                    _ => {
                        self.emit(op::BUFINFO, &[d, object]);
                        values.push(self.component(&t, 0)?);
                    }
                }
                if outs.len() != values.len() {
                    return err(format!("GetDimensions takes {} arguments here", values.len()));
                }
                for (out, v) in outs.iter().zip(values) {
                    let v = self.coerce(&v, &out.ty)?;
                    self.store(out, &v)?;
                }
                Ok(Val::void())
            }
            _ => err(format!("'{name}' is not a method of this buffer")),
        }
    }

    /// Append and RestartStrip on output stream `index`.
    pub(super) fn stream_method(&mut self, index: u32, name: &str, args: &[Expr]) -> R<Val> {
        let place = self.stream_place(index)?;
        let several = self.stream_count() > 1;
        let stream = dxbc::reg(file::STREAM, 1, [index, 0, 0], 0);
        match name {
            "Append" => {
                let v = self.expr_for(args.first().ok_or("Append needs a vertex")?, &place.ty)?;
                let v = self.coerce(&v, &place.ty)?;
                self.store(&place, &v)?;
                if several {
                    self.emit(op::EMIT_STREAM, &[stream]);
                } else {
                    self.emit(op::EMIT, &[]);
                }
                Ok(Val::void())
            }
            "RestartStrip" => {
                if several {
                    self.emit(op::CUT_STREAM, &[stream]);
                } else {
                    self.emit(op::CUT, &[]);
                }
                Ok(Val::void())
            }
            _ => err(format!("'{name}' is not a method of a stream")),
        }
    }
}
