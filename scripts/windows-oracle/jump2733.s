// The machine code jump2733.c puts in a page of its own (its `code` array
// holds these instructions' words), as clang assembles it:
//
//   clang -target arm64-apple-macos -c jump2733.s
//
// round(fn, a0, a1, in, out, after, ctx): calls fn(a0, a1) with X19-X29,
// V8-V15, FPCR and FPSR from `in`, and stores what they are when it returns,
// with X0 and SP, at `out`, each return after the last. An a1 of 1 stands
// for the stack pointer round was entered with. When fn returned 0 and there
// is an `after`, after(ctx) is called: it jumps back to fn's return.

.p2align 2
_round:
    stp x29, x30, [sp, #-0x100]!
    stp x19, x20, [sp, #0x10]
    stp x21, x22, [sp, #0x20]
    stp x23, x24, [sp, #0x30]
    stp x25, x26, [sp, #0x40]
    stp x27, x28, [sp, #0x50]
    stp d8, d9, [sp, #0x60]
    stp d10, d11, [sp, #0x70]
    stp d12, d13, [sp, #0x80]
    stp d14, d15, [sp, #0x90]
    str x4, [sp, #0xA0]
    str x5, [sp, #0xA8]
    str x6, [sp, #0xB0]
    mrs x9, fpcr
    mrs x10, fpsr
    stp x9, x10, [sp, #0xC0]
    mov x16, x0
    mov x0, x1
    add x9, sp, #0x100
    cmp x2, #1
    csel x1, x9, x2, eq
    ldp x19, x20, [x3, #0x00]
    ldp x21, x22, [x3, #0x10]
    ldp x23, x24, [x3, #0x20]
    ldp x25, x26, [x3, #0x30]
    ldp x27, x28, [x3, #0x40]
    ldr x29, [x3, #0x50]
    ldp q8, q9, [x3, #0x80]
    ldp q10, q11, [x3, #0xA0]
    ldp q12, q13, [x3, #0xC0]
    ldp q14, q15, [x3, #0xE0]
    ldp x9, x10, [x3, #0x58]
    msr fpcr, x9
    msr fpsr, x10
    blr x16
    ldr x9, [sp, #0xA0]
    stp x19, x20, [x9, #0x00]
    stp x21, x22, [x9, #0x10]
    stp x23, x24, [x9, #0x20]
    stp x25, x26, [x9, #0x30]
    stp x27, x28, [x9, #0x40]
    str x29, [x9, #0x50]
    stp q8, q9, [x9, #0x80]
    stp q10, q11, [x9, #0xA0]
    stp q12, q13, [x9, #0xC0]
    stp q14, q15, [x9, #0xE0]
    mrs x10, fpcr
    mrs x11, fpsr
    stp x10, x11, [x9, #0x58]
    mov x10, sp
    stp x0, x10, [x9, #0x68]
    add x9, x9, #0x100
    str x9, [sp, #0xA0]
    cbnz x0, 1f
    ldr x16, [sp, #0xA8]
    cbz x16, 1f
    ldr x0, [sp, #0xB0]
    blr x16
1:  ldp x9, x10, [sp, #0xC0]
    msr fpcr, x9
    msr fpsr, x10
    ldp d14, d15, [sp, #0x90]
    ldp d12, d13, [sp, #0x80]
    ldp d10, d11, [sp, #0x70]
    ldp d8, d9, [sp, #0x60]
    ldp x27, x28, [sp, #0x50]
    ldp x25, x26, [sp, #0x40]
    ldp x23, x24, [sp, #0x30]
    ldp x21, x22, [sp, #0x20]
    ldp x19, x20, [sp, #0x10]
    ldp x29, x30, [sp], #0x100
    ret

// mid(fn, arg): fn(arg) under a frame whose handler jump2733.c gives.
_mid:
    stp x29, x30, [sp, #-0x10]!
    mov x16, x0
    mov x0, x1
    blr x16
    ldp x29, x30, [sp], #0x10
    ret

// enter(fn, where): fn(fn) with the stack pointer it is entered with stored.
_enter:
    mov x9, sp
    str x9, [x1]
    br x0

// The handler's place in the page: its address follows.
_handler:
    ldr x16, #8
    br x16
