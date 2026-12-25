/* RtlUnwindEx and the target frame's language handler (#2196): whether
 * what the handler of the frame an unwind ends in writes into the
 * CONTEXT it is given (at EXCEPTION_TARGET_UNWIND) is what the target
 * resumes with. llvm-mingw's libunwind puts a C++ catch's selector in
 * Rdx that way; GIMP 3 looped for good in a catch when it was lost.
 *
 * F, a function made here and registered with RtlAddFunctionTable, has
 * a language handler (UNW_FLAG_UHANDLER). It calls `unwinder` with its
 * own frame and the address of its label L; unwinder calls RtlUnwindEx
 * to that frame and label, ReturnValue 0x1234. At L, F returns Rdx; the
 * caller also reads Rax' value it was given (the ReturnValue). x64 only. */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static int mode;           /* what the handler does: 0 nothing, 1 Rdx, 2 Rdx and Rax, 3 Rbx */
static int calls;
static DWORD flags_seen[8];
static ULONG64 rax_at_label;

static void unwinder(ULONG64 frame, ULONG64 target)
{
    EXCEPTION_RECORD rec = {0};
    CONTEXT scratch;
    rec.ExceptionCode = 0xE0002196;
    RtlUnwindEx((PVOID)frame, (PVOID)target, &rec, (PVOID)0x1234, &scratch, NULL);
    printf("RtlUnwindEx returned\n");
}

static EXCEPTION_DISPOSITION handler(EXCEPTION_RECORD *rec, ULONG64 frame, CONTEXT *context, DISPATCHER_CONTEXT *dc)
{
    (void)frame;
    (void)dc;
    if (calls < 8)
        flags_seen[calls] = rec->ExceptionFlags;
    calls++;
    if (rec->ExceptionFlags & EXCEPTION_TARGET_UNWIND) {
        if (mode == 1 || mode == 2)
            context->Rdx = 0x5E1EC7;
        if (mode == 2)
            context->Rax = 0xABCD;
        if (mode == 3)
            context->Rbx = 0xB0B;
    }
    return ExceptionContinueSearch;
}

typedef ULONG64 (*F)(void);

int main(void)
{
    unsigned char *base = VirtualAlloc(NULL, 0x1000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    unsigned char *f = base;
    RUNTIME_FUNCTION *table = (RUNTIME_FUNCTION *)(base + 0x100);
    ULONG64 address;
    int m;

    /* F at +0: it saves Rbx and clears it, calls unwinder(its frame, L);
       at L it keeps Rax, then returns Rbx if the handler set it (mode 3),
       else Rdx. */
    static const unsigned char code[] = {
        0x53,                         /* 0: push rbx */
        0x48, 0x83, 0xEC, 0x20,       /* 1: sub rsp,20h (prolog ends at 5) */
        0x31, 0xDB,                   /* 5: xor ebx,ebx */
        0x48, 0x89, 0xE1,             /* 7: mov rcx,rsp */
        0x48, 0x8D, 0x15, 12, 0, 0, 0,/* 10: lea rdx,[rip+12] -> 29 */
        0x48, 0xB8, 0, 0, 0, 0, 0, 0, 0, 0, /* 17: mov rax,imm64 */
        0xFF, 0xD0,                   /* 27: call rax */
        /* 29: L */
        0x48, 0xA3, 0, 0, 0, 0, 0, 0, 0, 0, /* 29: mov [moffs64],rax */
        0x48, 0x89, 0xD0,             /* 39: mov rax,rdx */
        0x48, 0x85, 0xDB,             /* 42: test rbx,rbx */
        0x74, 0x03,                   /* 45: jz +3 */
        0x48, 0x89, 0xD8,             /* 47: mov rax,rbx */
        0x48, 0x83, 0xC4, 0x20,       /* 50: add rsp,20h */
        0x5B,                         /* 54: pop rbx */
        0xC3,                         /* 55: ret */
    };
    memcpy(f, code, sizeof code);
    address = (ULONG64)unwinder;
    memcpy(f + 19, &address, 8);
    address = (ULONG64)&rax_at_label;
    memcpy(f + 31, &address, 8);

    /* UNWIND_INFO at +0x40: version 1, UNW_FLAG_UHANDLER; prolog 5 bytes;
       two codes: at 5 UWOP_ALLOC_SMALL (0x20 = (3+1)*8), at 1
       UWOP_PUSH_NONVOL rbx (3); then the handler's RVA (+0x80). */
    {
        unsigned char info[] = { 0x01 | (UNW_FLAG_UHANDLER << 3), 5, 2, 0, 5, 0x32, 1, 0x30, 0x80, 0, 0, 0 };
        memcpy(base + 0x40, info, sizeof info);
    }
    /* The handler's trampoline at +0x80: mov rax,handler; jmp rax. */
    base[0x80] = 0x48;
    base[0x81] = 0xB8;
    address = (ULONG64)handler;
    memcpy(base + 0x82, &address, 8);
    base[0x8A] = 0xFF;
    base[0x8B] = 0xE0;

    table->BeginAddress = 0;
    table->EndAddress = sizeof code;
    table->UnwindData = 0x40;
    if (!RtlAddFunctionTable(table, 1, (ULONG64)base)) {
        printf("RtlAddFunctionTable failed\n");
        return 1;
    }
    for (m = 0; m < 4; m++) {
        ULONG64 r;
        int i;
        mode = m;
        calls = 0;
        rax_at_label = 0;
        r = ((F)f)();
        printf("mode %d: F returned %#llx, rax at L %#llx, handler calls %d, flags", m, (unsigned long long)r, (unsigned long long)rax_at_label, calls);
        for (i = 0; i < calls && i < 8; i++)
            printf(" %#lx", flags_seen[i]);
        printf("\n");
    }
    return 0;
}
