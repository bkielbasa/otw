; OTW (#297): setjmp/longjmp for an ARM64 Windows host (MSVC, armasm64).
;
; Unicorn leaves translated code with siglongjmp (cpu_loop_exit, from a
; helper the generated code called) back to the sigsetjmp in cpu_exec. The
; C runtime's longjmp on ARM64 Windows unwinds the stack with RtlUnwindEx,
; frame by frame, to the frame that called setjmp; the frames of generated
; code have no unwind data, so the unwind fails (the process dies). On x64
; the CRT skips the unwind when the jmp_buf's Frame is zero, which is what
; setjmp-wrapper-win32.asm arranges; on ARM64 there is no such variant.
;
; These two save and restore only what the ARM64 ABI says a call keeps:
; x19-x28, the frame pointer x29, the link register x30, sp, FPCR and
; d8-d15. No unwinding, as glibc's longjmp. The buffer is the CRT's jmp_buf
; (24 x 8 bytes on ARM64); 176 bytes are used:
;
;   0   x19 x20 x21 x22 x23 x24 x25 x26 x27 x28 x29 x30
;   96  sp
;   104 fpcr
;   112 d8 d9 d10 d11 d12 d13 d14 d15

        AREA    |.text|, CODE, READONLY, ALIGN=3

        EXPORT  otw_setjmp_arm64
        EXPORT  otw_longjmp_arm64

; int otw_setjmp_arm64(jmp_buf env)
otw_setjmp_arm64 PROC
        stp     x19, x20, [x0, #0]
        stp     x21, x22, [x0, #16]
        stp     x23, x24, [x0, #32]
        stp     x25, x26, [x0, #48]
        stp     x27, x28, [x0, #64]
        stp     x29, x30, [x0, #80]
        mov     x16, sp
        mrs     x17, fpcr
        stp     x16, x17, [x0, #96]
        stp     d8, d9, [x0, #112]
        stp     d10, d11, [x0, #128]
        stp     d12, d13, [x0, #144]
        stp     d14, d15, [x0, #160]
        mov     w0, #0
        ret
        ENDP

; void otw_longjmp_arm64(jmp_buf env, int value): returns from the
; otw_setjmp_arm64 call that filled env, with value (1 if value is 0).
otw_longjmp_arm64 PROC
        ldp     x19, x20, [x0, #0]
        ldp     x21, x22, [x0, #16]
        ldp     x23, x24, [x0, #32]
        ldp     x25, x26, [x0, #48]
        ldp     x27, x28, [x0, #64]
        ldp     x29, x30, [x0, #80]
        ldp     x16, x17, [x0, #96]
        mov     sp, x16
        msr     fpcr, x17
        ldp     d8, d9, [x0, #112]
        ldp     d10, d11, [x0, #128]
        ldp     d12, d13, [x0, #144]
        ldp     d14, d15, [x0, #160]
        cmp     w1, #0
        csinc   w0, w1, wzr, ne
        ret
        ENDP

        END
