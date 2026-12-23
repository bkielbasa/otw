/* dbg1613.c: DBGHELP's symbol handler and stack walk, and KERNEL32's
 * debugging API (#1613).
 *
 * Part "sym": the layouts of SYMBOL_INFO, IMAGEHLP_MODULE64,
 * IMAGEHLP_SYMBOL64, IMAGEHLP_LINE64, STACKFRAME64 and STACKFRAME_EX;
 * ImagehlpApiVersion(Ex); SymGetOptions/SymSetOptions; SymInitialize(W)
 * and SymCleanup twice; the calls before SymInitialize and on a handle
 * never initialized; SymGetModuleBase64, SymGetModuleInfo(W)64,
 * SymLoadModuleEx(W), SymUnloadModule64, SymRefreshModuleList;
 * SymFromAddr(W) and SymGetSymFromAddr64 on the probe's own exports (it
 * has no PDB: the symbols are its export table's), between and before
 * them, outside every module, with a short MaxNameLen; SymFromName;
 * SymGetLineFromAddr64; SymFunctionTableAccess64; EnumerateLoadedModules
 * (W)64 and SymEnumerateModules64; RtlCaptureStackBackTrace; StackWalk64
 * and StackWalkEx from a chain of the probe's functions;
 * UnDecorateSymbolName(W); MakeSureDirectoryPathExists.
 *
 * Part "dbg": IsDebuggerPresent, CheckRemoteDebuggerPresent and
 * NtQueryInformationProcess's debug classes in a process not debugged and
 * in one that is; the debugging calls of a process that debugs nothing;
 * the events of a child started with DEBUG_ONLY_THIS_PROCESS (a thread,
 * debug strings, an exception caught and one breakpoint, a DLL loaded
 * and freed, its exit), and of one attached to with DebugActiveProcess,
 * broken into with DebugBreakProcess and detached.
 *
 * cl /nologo /W3 /MT /Oy- /O1 dbg1613.c dbghelp.lib, built x86 and x64.
 * Prints relations and names, never addresses: an address is named by
 * the probe's function it is in ("f2+"), its module ("ntdll"), or as
 * "0". */
#include <windows.h>
#include <dbghelp.h>
#include <stdio.h>
#include <string.h>
#include <stddef.h>

#pragma comment(lib, "dbghelp.lib")

#ifdef _WIN64
#define ARCH "x64"
#define MACHINE IMAGE_FILE_MACHINE_AMD64
#else
#define ARCH "x86"
#define MACHINE IMAGE_FILE_MACHINE_I386
#endif

typedef LONG(NTAPI *QIP)(HANDLE, ULONG, PVOID, ULONG, PULONG);
static QIP query_process;

/* The probe's exports: its only symbols. */
__declspec(dllexport) volatile int probe_data = 5;
__declspec(dllexport) __declspec(noinline) int probe_alpha(int x) { return x * 3 + probe_data; }
__declspec(dllexport) __declspec(noinline) int probe_beta(int x) { return x * 7 - probe_data; }

static HMODULE self;
static DWORD64 self_size;

static char ring[8][MAX_PATH];
static int ring_at;

static const char *mod_of(DWORD64 a) {
    char *name = ring[ring_at++ & 7];
    HMODULE m = 0;
    char *slash;
    if (a == 0) return "0";
    if (!GetModuleHandleExA(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, (LPCSTR)(ULONG_PTR)a, &m)) return "nomodule";
    if (m == self) return "probe";
    GetModuleFileNameA(m, name, MAX_PATH);
    slash = strrchr(name, '\\');
    return slash ? slash + 1 : name;
}

/* The chain StackWalk64 walks: main -> walk_f1 -> walk_f2 -> walk_f3. */
static __declspec(noinline) void walk(int ex);
static __declspec(noinline) void capture(void);
static ULONG_PTR f1_start, f2_start, f3_start;

static const char *label(DWORD64 a) {
    char *text = ring[ring_at++ & 7];
    const char *m = mod_of(a);
    if (strcmp(m, "probe")) return m;
    /* The nearest of the probe's chain at or below. */
    {
        ULONG_PTR best = 0;
        const char *name = "probe";
        if (f1_start && a >= f1_start && f1_start > best) best = f1_start, name = "f1";
        if (f2_start && a >= f2_start && f2_start > best) best = f2_start, name = "f2";
        if (f3_start && a >= f3_start && f3_start > best) best = f3_start, name = "f3";
        if (a - best > 0x400) name = "probe";
        sprintf(text, "%s%s", name, a == best ? "" : "+");
        return text;
    }
}

__declspec(dllexport) __declspec(noinline) int walk_f3(int mode) {
    if (mode == 0) walk(0);
    else if (mode == 1) walk(1);
    else capture();
    return mode + 1;
}
__declspec(dllexport) __declspec(noinline) int walk_f2(int mode) { return walk_f3(mode) + 2; }
__declspec(dllexport) __declspec(noinline) int walk_f1(int mode) { return walk_f2(mode) + 3; }

static void print_sym(const char *what, DWORD64 a, int max) {
    char buf[sizeof(SYMBOL_INFO) + 256];
    SYMBOL_INFO *s = (SYMBOL_INFO *)buf;
    DWORD64 disp = 0xAAAA;
    BOOL r;
    memset(buf, 0xCC, sizeof buf);
    s->SizeOfStruct = sizeof(SYMBOL_INFO);
    s->MaxNameLen = max;
    SetLastError(0xBEEF);
    r = SymFromAddr(GetCurrentProcess(), a, &disp, s);
    if (!r) {
        printf("SymFromAddr %s max=%d -> 0 err=%lu disp=%s\n", what, max, GetLastError(), disp == 0xAAAA ? "untouched" : "set");
        return;
    }
    printf("SymFromAddr %s max=%d -> 1 err=%lu name=\"%.*s\" namelen=%lu disp=%llu size=%lu flags=0x%lx tag=%lu index=%lu typeindex=%lu modbase=%s address=%s value=%s register=%lu scope=%lu sizeofstruct=%lu reserved0=%llx\n",
           what, max, GetLastError(), (int)(max + 1), s->Name, s->NameLen, disp, s->Size, s->Flags, s->Tag, s->Index, s->TypeIndex,
           s->ModBase == (DWORD64)(ULONG_PTR)self ? "self" : s->ModBase ? "other" : "0",
           s->Address == a - disp ? "a-disp" : "other", s->Value == s->Address ? "address" : s->Value == 0 ? "0" : "other",
           s->Register, s->Scope, s->SizeOfStruct, s->Reserved[0]);
    /* What was after the name. */
    printf("  name bytes:");
    {
        int i;
        for (i = 0; i < (int)max + 2 && i < 40; i++) printf(" %02x", (unsigned char)s->Name[i]);
    }
    printf("\n");
}

static void print_symw(const char *what, DWORD64 a) {
    char buf[sizeof(SYMBOL_INFOW) + 512];
    SYMBOL_INFOW *s = (SYMBOL_INFOW *)buf;
    DWORD64 disp = 0;
    BOOL r;
    memset(buf, 0, sizeof buf);
    s->SizeOfStruct = sizeof(SYMBOL_INFOW);
    s->MaxNameLen = 200;
    SetLastError(0xBEEF);
    r = SymFromAddrW(GetCurrentProcess(), a, &disp, s);
    printf("SymFromAddrW %s -> %d err=%lu name=\"%ls\" namelen=%lu disp=%llu flags=0x%lx tag=%lu\n", what, r, GetLastError(), r ? s->Name : L"", s->NameLen, disp, s->Flags, s->Tag);
}

static void print_module(const char *what, DWORD64 a) {
    IMAGEHLP_MODULE64 m;
    BOOL r;
    char *slash;
    memset(&m, 0xCC, sizeof m);
    m.SizeOfStruct = sizeof m;
    SetLastError(0xBEEF);
    r = SymGetModuleInfo64(GetCurrentProcess(), a, &m);
    if (!r) {
        printf("SymGetModuleInfo64 %s -> 0 err=%lu\n", what, GetLastError());
        return;
    }
    slash = strrchr(m.ImageName, '\\');
    printf("SymGetModuleInfo64 %s -> 1 err=%lu base=%s size=%s timestamp=%s checksum=%s numsyms=%lu symtype=%lu module=\"%s\" image=\"%s\" image_full=%d loaded=\"%s\" pdb=\"%s\" cvsig=0x%lx cvdata=\"%.20s\" pdbsig=%lu pdbage=%lu pdbunmatched=%d dbgunmatched=%d lines=%d globals=%d types=%d sourceindexed=%d publics=%d machine=0x%lx reserved=%lu\n",
           what, GetLastError(), m.BaseOfImage == (DWORD64)(ULONG_PTR)self ? "self" : "other", m.ImageSize == self_size ? "image" : "other",
           m.TimeDateStamp ? "set" : "0", m.CheckSum ? "set" : "0", m.NumSyms, (unsigned long)m.SymType, m.ModuleName, slash ? slash + 1 : m.ImageName,
           m.ImageName[1] == ':', m.LoadedImageName[0] ? (strrchr(m.LoadedImageName, '\\') ? strrchr(m.LoadedImageName, '\\') + 1 : m.LoadedImageName) : "",
           m.LoadedPdbName, m.CVSig, m.CVData, m.PdbSig, m.PdbAge, m.PdbUnmatched, m.DbgUnmatched, m.LineNumbers, m.GlobalSymbols, m.TypeInfo,
           m.SourceIndexed, m.Publics, m.MachineType, m.Reserved);
    {
        IMAGEHLP_MODULEW64 w;
        memset(&w, 0, sizeof w);
        w.SizeOfStruct = sizeof w;
        r = SymGetModuleInfoW64(GetCurrentProcess(), a, &w);
        printf("SymGetModuleInfoW64 %s -> %d module=\"%ls\" symtype=%lu\n", what, r, w.ModuleName, (unsigned long)w.SymType);
    }
    /* Old, smaller sizes. */
    {
        DWORD sizes[] = {0x248, 0x548, 0x690, 0x200, 0};
        int i;
        for (i = 0; i < 5; i++) {
            memset(&m, 0, sizeof m);
            m.SizeOfStruct = sizes[i];
            SetLastError(0xBEEF);
            r = SymGetModuleInfo64(GetCurrentProcess(), a, &m);
            printf("SymGetModuleInfo64 %s size=0x%lx -> %d err=%lu symtype=%lu\n", what, sizes[i], r, GetLastError(), (unsigned long)m.SymType);
        }
    }
}

static BOOL CALLBACK enum_loaded(PCSTR name, DWORD64 base, ULONG size, PVOID user) {
    int *n = (int *)user;
    const char *slash = strrchr(name, '\\');
    if ((*n)++ < 4)
        printf("  EnumerateLoadedModules64 #%d name=\"%s\" full=%d base=%s size=%s\n", *n - 1, slash ? slash + 1 : name, name[1] == ':', base == (DWORD64)(ULONG_PTR)GetModuleHandleA(slash ? slash + 1 : name) ? "module" : "other",
               base == (DWORD64)(ULONG_PTR)self ? (size == self_size ? "image" : "other") : (size ? "set" : "0"));
    return *n < 100;
}

static BOOL CALLBACK enum_loaded_w(PCWSTR name, DWORD64 base, ULONG size, PVOID user) {
    int *n = (int *)user;
    const wchar_t *slash = wcsrchr(name, L'\\');
    (void)base, (void)size;
    if ((*n)++ < 2) printf("  EnumerateLoadedModulesW64 #%d name=\"%ls\"\n", *n - 1, slash ? slash + 1 : name);
    return TRUE;
}

static BOOL CALLBACK enum_stop(PCSTR name, DWORD64 base, ULONG size, PVOID user) {
    (void)name, (void)base, (void)size;
    ++*(int *)user;
    return FALSE;
}

static BOOL CALLBACK enum_sym_modules(PCSTR name, DWORD64 base, PVOID user) {
    int *n = (int *)user;
    if ((*n)++ < 4) printf("  SymEnumerateModules64 #%d name=\"%s\" base=%s\n", *n - 1, name, base == (DWORD64)(ULONG_PTR)self ? "self" : "other");
    return TRUE;
}

static STACKFRAME64 prev;

static void print_frame(const char *what, int i, STACKFRAME64 *f, CONTEXT *c, BOOL r) {
    DWORD64 pc, sp, fp;
    if (i > 0 && r) {
        int home = 1, k;
        for (k = 0; k < 4; k++) {
#ifdef _WIN64
            if (prev.Params[k] != *(DWORD64 *)(ULONG_PTR)(f->AddrStack.Offset + 8 * k)) home = 0;
#else
            if (prev.Params[k] != *(DWORD *)(ULONG_PTR)(prev.AddrFrame.Offset + 8 + 4 * k)) home = 0;
#endif
        }
        printf("  between: stack-prevframe=%lld stack-prevstack=%lld prevret=%s prevparams=%s\n", (long long)(f->AddrStack.Offset - prev.AddrFrame.Offset),
               (long long)(f->AddrStack.Offset - prev.AddrStack.Offset), prev.AddrReturn.Offset == f->AddrPC.Offset ? "pc" : "other", home ? "home" : "other");
    }
    prev = *f;
#ifdef _WIN64
    pc = c->Rip, sp = c->Rsp, fp = c->Rbp;
#else
    pc = c->Eip, sp = c->Esp, fp = c->Ebp;
#endif
    printf("%s #%d -> %d err=%lu pc=%s ret=%s pcmode=%lu retmode=%lu ctxpc=%s ctxsp=%s frame-stack=%lld frame-ctxfp=%s stack-ctxsp=%lld far=%d virtual=%d functable=%s params0=%s kdhelp_thread=%s reserved0=%llx\n",
           what, i, r, GetLastError(), label(f->AddrPC.Offset), label(f->AddrReturn.Offset), (unsigned long)f->AddrPC.Mode, (unsigned long)f->AddrReturn.Mode,
           pc == f->AddrPC.Offset ? "pc" : label(pc), sp == f->AddrStack.Offset ? "stack" : "other",
           (long long)(f->AddrFrame.Offset - f->AddrStack.Offset), fp == f->AddrFrame.Offset ? "same" : "other",
           (long long)(f->AddrStack.Offset - sp), f->Far, f->Virtual, f->FuncTableEntry ? "set" : "0",
           f->Params[0] ? "set" : "0", f->KdHelp.Thread ? "set" : "0", f->Reserved[0]);
}

static __declspec(noinline) void walk(int ex) {
    CONTEXT c;
    STACKFRAME64 f;
    STACKFRAME_EX fx;
    int i;
    BOOL r;
    RtlCaptureContext(&c);
    memset(&f, 0, sizeof f);
#ifdef _WIN64
    f.AddrPC.Offset = c.Rip;
    f.AddrFrame.Offset = c.Rsp;
    f.AddrStack.Offset = c.Rsp;
#else
    f.AddrPC.Offset = c.Eip;
    f.AddrFrame.Offset = c.Ebp;
    f.AddrStack.Offset = c.Esp;
#endif
    f.AddrPC.Mode = f.AddrFrame.Mode = f.AddrStack.Mode = AddrModeFlat;
    if (!ex) {
        for (i = 0; i < 24; i++) {
            SetLastError(0xBEEF);
            r = StackWalk64(MACHINE, GetCurrentProcess(), GetCurrentThread(), &f, &c, NULL, SymFunctionTableAccess64, SymGetModuleBase64, NULL);
            print_frame("StackWalk64", i, &f, &c, r);
            if (!r) break;
        }
        /* With no callbacks at all. */
        RtlCaptureContext(&c);
        memset(&f, 0, sizeof f);
#ifdef _WIN64
        f.AddrPC.Offset = c.Rip; f.AddrFrame.Offset = c.Rsp; f.AddrStack.Offset = c.Rsp;
#else
        f.AddrPC.Offset = c.Eip; f.AddrFrame.Offset = c.Ebp; f.AddrStack.Offset = c.Esp;
#endif
        f.AddrPC.Mode = f.AddrFrame.Mode = f.AddrStack.Mode = AddrModeFlat;
        for (i = 0; i < 24; i++) {
            SetLastError(0xBEEF);
            r = StackWalk64(MACHINE, GetCurrentProcess(), GetCurrentThread(), &f, &c, NULL, NULL, NULL, NULL);
            print_frame("StackWalk64-nocb", i, &f, &c, r);
            if (!r) break;
        }
        /* Not flat; a zero PC. */
        RtlCaptureContext(&c);
        memset(&f, 0, sizeof f);
        SetLastError(0xBEEF);
        r = StackWalk64(MACHINE, GetCurrentProcess(), GetCurrentThread(), &f, &c, NULL, SymFunctionTableAccess64, SymGetModuleBase64, NULL);
        print_frame("StackWalk64-zero", 0, &f, &c, r);
        SetLastError(0xBEEF);
        r = StackWalk64(0x1234, GetCurrentProcess(), GetCurrentThread(), &f, &c, NULL, NULL, NULL, NULL);
        printf("StackWalk64 machine=0x1234 -> %d err=%lu\n", r, GetLastError());
    } else {
        memset(&fx, 0, sizeof fx);
        fx.StackFrameSize = sizeof fx;
#ifdef _WIN64
        fx.AddrPC.Offset = c.Rip; fx.AddrFrame.Offset = c.Rsp; fx.AddrStack.Offset = c.Rsp;
#else
        fx.AddrPC.Offset = c.Eip; fx.AddrFrame.Offset = c.Ebp; fx.AddrStack.Offset = c.Esp;
#endif
        fx.AddrPC.Mode = fx.AddrFrame.Mode = fx.AddrStack.Mode = AddrModeFlat;
        for (i = 0; i < 24; i++) {
            SetLastError(0xBEEF);
            r = StackWalkEx(MACHINE, GetCurrentProcess(), GetCurrentThread(), &fx, &c, NULL, SymFunctionTableAccess64, SymGetModuleBase64, NULL, 0);
            print_frame("StackWalkEx", i, (STACKFRAME64 *)&fx, &c, r);
            printf("  inline=0x%lx size=%lu\n", fx.InlineFrameContext, fx.StackFrameSize);
            if (!r) break;
        }
        fx.StackFrameSize = 12;
        SetLastError(0xBEEF);
        r = StackWalkEx(MACHINE, GetCurrentProcess(), GetCurrentThread(), &fx, &c, NULL, NULL, NULL, NULL, 0);
        printf("StackWalkEx size=12 -> %d err=%lu\n", r, GetLastError());
    }
}

static __declspec(noinline) void capture(void) {
    void *frames[64];
    ULONG hash = 0, sum = 0;
    USHORT n, i;
    n = RtlCaptureStackBackTrace(0, 64, frames, &hash);
    for (i = 0; i < n; i++) sum += (ULONG)(ULONG_PTR)frames[i];
    printf("RtlCaptureStackBackTrace(0,64) -> %u hash=%s\n", n, hash == sum ? "sum" : hash ? "other" : "0");
    for (i = 0; i < n && i < 12; i++) printf("  #%u %s\n", i, label((DWORD64)(ULONG_PTR)frames[i]));
    n = RtlCaptureStackBackTrace(2, 2, frames, NULL);
    printf("RtlCaptureStackBackTrace(2,2) -> %u first=%s\n", n, n ? label((DWORD64)(ULONG_PTR)frames[0]) : "-");
    n = RtlCaptureStackBackTrace(0, 0, frames, &hash);
    printf("RtlCaptureStackBackTrace(0,0) -> %u\n", n);
    n = RtlCaptureStackBackTrace(100, 10, frames, &hash);
    printf("RtlCaptureStackBackTrace(100,10) -> %u\n", n);
    n = CaptureStackBackTrace(1, 1, frames, NULL);
    printf("CaptureStackBackTrace(1,1) -> %u first=%s\n", n, n ? label((DWORD64)(ULONG_PTR)frames[0]) : "-");
}

static void undecorate(const char *name, DWORD flags) {
    char out[512];
    DWORD r;
    memset(out, 0, sizeof out);
    SetLastError(0xBEEF);
    r = UnDecorateSymbolName(name, out, sizeof out, flags);
    printf("UnDecorate 0x%04lx \"%s\" -> %lu err=%lu \"%s\"\n", flags, name, r, GetLastError(), out);
}

static void sym_part(void) {
    API_VERSION *v, want;
    DWORD options;
    BOOL r;
    DWORD64 a, b, base;
    int n;
    char path[MAX_PATH], dir[MAX_PATH];

    printf("sizeof SYMBOL_INFO=%u Index@%u Size@%u ModBase@%u Flags@%u Value@%u Address@%u Register@%u Scope@%u Tag@%u NameLen@%u MaxNameLen@%u Name@%u\n",
           (unsigned)sizeof(SYMBOL_INFO), (unsigned)offsetof(SYMBOL_INFO, Index), (unsigned)offsetof(SYMBOL_INFO, Size), (unsigned)offsetof(SYMBOL_INFO, ModBase),
           (unsigned)offsetof(SYMBOL_INFO, Flags), (unsigned)offsetof(SYMBOL_INFO, Value), (unsigned)offsetof(SYMBOL_INFO, Address), (unsigned)offsetof(SYMBOL_INFO, Register),
           (unsigned)offsetof(SYMBOL_INFO, Scope), (unsigned)offsetof(SYMBOL_INFO, Tag), (unsigned)offsetof(SYMBOL_INFO, NameLen), (unsigned)offsetof(SYMBOL_INFO, MaxNameLen),
           (unsigned)offsetof(SYMBOL_INFO, Name));
    printf("sizeof SYMBOL_INFOW=%u Name@%u\n", (unsigned)sizeof(SYMBOL_INFOW), (unsigned)offsetof(SYMBOL_INFOW, Name));
    printf("sizeof IMAGEHLP_MODULE64=%u ImageSize@%u TimeDateStamp@%u CheckSum@%u NumSyms@%u SymType@%u ModuleName@%u ImageName@%u LoadedImageName@%u LoadedPdbName@%u CVSig@%u CVData@%u PdbSig@%u PdbSig70@%u PdbAge@%u PdbUnmatched@%u DbgUnmatched@%u LineNumbers@%u GlobalSymbols@%u TypeInfo@%u SourceIndexed@%u Publics@%u MachineType@%u Reserved@%u\n",
           (unsigned)sizeof(IMAGEHLP_MODULE64), (unsigned)offsetof(IMAGEHLP_MODULE64, ImageSize), (unsigned)offsetof(IMAGEHLP_MODULE64, TimeDateStamp),
           (unsigned)offsetof(IMAGEHLP_MODULE64, CheckSum), (unsigned)offsetof(IMAGEHLP_MODULE64, NumSyms), (unsigned)offsetof(IMAGEHLP_MODULE64, SymType),
           (unsigned)offsetof(IMAGEHLP_MODULE64, ModuleName), (unsigned)offsetof(IMAGEHLP_MODULE64, ImageName), (unsigned)offsetof(IMAGEHLP_MODULE64, LoadedImageName),
           (unsigned)offsetof(IMAGEHLP_MODULE64, LoadedPdbName), (unsigned)offsetof(IMAGEHLP_MODULE64, CVSig), (unsigned)offsetof(IMAGEHLP_MODULE64, CVData),
           (unsigned)offsetof(IMAGEHLP_MODULE64, PdbSig), (unsigned)offsetof(IMAGEHLP_MODULE64, PdbSig70), (unsigned)offsetof(IMAGEHLP_MODULE64, PdbAge),
           (unsigned)offsetof(IMAGEHLP_MODULE64, PdbUnmatched), (unsigned)offsetof(IMAGEHLP_MODULE64, DbgUnmatched), (unsigned)offsetof(IMAGEHLP_MODULE64, LineNumbers),
           (unsigned)offsetof(IMAGEHLP_MODULE64, GlobalSymbols), (unsigned)offsetof(IMAGEHLP_MODULE64, TypeInfo), (unsigned)offsetof(IMAGEHLP_MODULE64, SourceIndexed),
           (unsigned)offsetof(IMAGEHLP_MODULE64, Publics), (unsigned)offsetof(IMAGEHLP_MODULE64, MachineType), (unsigned)offsetof(IMAGEHLP_MODULE64, Reserved));
    printf("sizeof IMAGEHLP_MODULEW64=%u ModuleName@%u ImageName@%u LoadedImageName@%u LoadedPdbName@%u CVSig@%u CVData@%u PdbSig@%u PdbSig70@%u PdbAge@%u Publics@%u MachineType@%u\n",
           (unsigned)sizeof(IMAGEHLP_MODULEW64), (unsigned)offsetof(IMAGEHLP_MODULEW64, ModuleName), (unsigned)offsetof(IMAGEHLP_MODULEW64, ImageName),
           (unsigned)offsetof(IMAGEHLP_MODULEW64, LoadedImageName), (unsigned)offsetof(IMAGEHLP_MODULEW64, LoadedPdbName), (unsigned)offsetof(IMAGEHLP_MODULEW64, CVSig),
           (unsigned)offsetof(IMAGEHLP_MODULEW64, CVData), (unsigned)offsetof(IMAGEHLP_MODULEW64, PdbSig), (unsigned)offsetof(IMAGEHLP_MODULEW64, PdbSig70),
           (unsigned)offsetof(IMAGEHLP_MODULEW64, PdbAge), (unsigned)offsetof(IMAGEHLP_MODULEW64, Publics), (unsigned)offsetof(IMAGEHLP_MODULEW64, MachineType));
    printf("sizeof IMAGEHLP_SYMBOL64=%u Address@%u Size@%u Flags@%u MaxNameLength@%u Name@%u\n", (unsigned)sizeof(IMAGEHLP_SYMBOL64),
           (unsigned)offsetof(IMAGEHLP_SYMBOL64, Address), (unsigned)offsetof(IMAGEHLP_SYMBOL64, Size), (unsigned)offsetof(IMAGEHLP_SYMBOL64, Flags),
           (unsigned)offsetof(IMAGEHLP_SYMBOL64, MaxNameLength), (unsigned)offsetof(IMAGEHLP_SYMBOL64, Name));
    printf("sizeof IMAGEHLP_LINE64=%u\n", (unsigned)sizeof(IMAGEHLP_LINE64));
    printf("sizeof STACKFRAME64=%u AddrReturn@%u AddrFrame@%u AddrStack@%u AddrBStore@%u FuncTableEntry@%u Params@%u Far@%u Virtual@%u Reserved@%u KdHelp@%u sizeof ADDRESS64=%u Mode@%u sizeof KDHELP64=%u\n",
           (unsigned)sizeof(STACKFRAME64), (unsigned)offsetof(STACKFRAME64, AddrReturn), (unsigned)offsetof(STACKFRAME64, AddrFrame), (unsigned)offsetof(STACKFRAME64, AddrStack),
           (unsigned)offsetof(STACKFRAME64, AddrBStore), (unsigned)offsetof(STACKFRAME64, FuncTableEntry), (unsigned)offsetof(STACKFRAME64, Params), (unsigned)offsetof(STACKFRAME64, Far),
           (unsigned)offsetof(STACKFRAME64, Virtual), (unsigned)offsetof(STACKFRAME64, Reserved), (unsigned)offsetof(STACKFRAME64, KdHelp), (unsigned)sizeof(ADDRESS64),
           (unsigned)offsetof(ADDRESS64, Mode), (unsigned)sizeof(KDHELP64));
    printf("sizeof STACKFRAME_EX=%u StackFrameSize@%u InlineFrameContext@%u\n", (unsigned)sizeof(STACKFRAME_EX), (unsigned)offsetof(STACKFRAME_EX, StackFrameSize),
           (unsigned)offsetof(STACKFRAME_EX, InlineFrameContext));

    v = ImagehlpApiVersion();
    printf("ImagehlpApiVersion -> %u.%u.%u reserved=%u\n", v->MajorVersion, v->MinorVersion, v->Revision, v->Reserved);
    want.MajorVersion = 4, want.MinorVersion = 0, want.Revision = 5, want.Reserved = 0;
    v = ImagehlpApiVersionEx(&want);
    printf("ImagehlpApiVersionEx(4.0.5) -> %u.%u.%u reserved=%u same=%d given=%u.%u.%u.%u\n", v->MajorVersion, v->MinorVersion, v->Revision, v->Reserved, v == &want, want.MajorVersion, want.MinorVersion, want.Revision, want.Reserved);
    want.MajorVersion = 6, want.MinorVersion = 1, want.Revision = 11, want.Reserved = 0;
    v = ImagehlpApiVersionEx(&want);
    printf("ImagehlpApiVersionEx(6.1.11) -> %u.%u.%u reserved=%u\n", v->MajorVersion, v->MinorVersion, v->Revision, v->Reserved);
    v = ImagehlpApiVersion();
    printf("ImagehlpApiVersion after -> %u.%u.%u reserved=%u\n", v->MajorVersion, v->MinorVersion, v->Revision, v->Reserved);

    a = (DWORD64)(ULONG_PTR)probe_alpha;
    b = (DWORD64)(ULONG_PTR)probe_beta;
    printf("exports alpha<beta=%d beta-alpha<0x100=%d\n", a < b, (b > a ? b - a : a - b) < 0x100);

    options = SymGetOptions();
    printf("SymGetOptions before -> 0x%lx\n", options);
    SetLastError(0xBEEF);
    printf("SymFromAddr before init: ");
    print_sym("alpha", a, 64);
    SetLastError(0xBEEF);
    base = SymGetModuleBase64(GetCurrentProcess(), a);
    printf("SymGetModuleBase64 before init -> %s err=%lu\n", base ? "set" : "0", GetLastError());
    SetLastError(0xBEEF);
    r = SymCleanup(GetCurrentProcess());
    printf("SymCleanup before init -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    printf("SymFunctionTableAccess64 before init -> %s err=%lu\n", SymFunctionTableAccess64(GetCurrentProcess(), a) ? "set" : "0", GetLastError());

    /* Not invading: no modules. */
    SetLastError(0xBEEF);
    r = SymInitialize(GetCurrentProcess(), NULL, FALSE);
    printf("SymInitialize(NULL, FALSE) -> %d err=%lu options=0x%lx\n", r, GetLastError(), SymGetOptions());
    SetLastError(0xBEEF);
    r = SymInitialize(GetCurrentProcess(), NULL, FALSE);
    printf("SymInitialize again -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    base = SymGetModuleBase64(GetCurrentProcess(), a);
    printf("SymGetModuleBase64 not invaded -> %s err=%lu\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0", GetLastError());
    print_sym("alpha not invaded", a, 64);
    print_module("not invaded", a);
    SetLastError(0xBEEF);
    r = SymRefreshModuleList(GetCurrentProcess());
    printf("SymRefreshModuleList -> %d err=%lu\n", r, GetLastError());
    base = SymGetModuleBase64(GetCurrentProcess(), a);
    printf("SymGetModuleBase64 after refresh -> %s\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0");
    SetLastError(0xBEEF);
    r = SymUnloadModule64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)self);
    printf("SymUnloadModule64 self -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = SymUnloadModule64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)self);
    printf("SymUnloadModule64 self again -> %d err=%lu\n", r, GetLastError());
    base = SymGetModuleBase64(GetCurrentProcess(), a);
    printf("SymGetModuleBase64 after unload -> %s\n", base ? "set" : "0");
    GetModuleFileNameA(self, path, MAX_PATH);
    SetLastError(0xBEEF);
    base = SymLoadModuleEx(GetCurrentProcess(), NULL, path, NULL, (DWORD64)(ULONG_PTR)self, (DWORD)self_size, NULL, 0);
    printf("SymLoadModuleEx self -> %s err=%lu\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0", GetLastError());
    SetLastError(0xBEEF);
    base = SymLoadModuleEx(GetCurrentProcess(), NULL, path, NULL, (DWORD64)(ULONG_PTR)self, (DWORD)self_size, NULL, 0);
    printf("SymLoadModuleEx self again -> %s err=%lu\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0", GetLastError());
    SetLastError(0xBEEF);
    base = SymLoadModuleEx(GetCurrentProcess(), NULL, "C:\\nowhere\\none.dll", NULL, 0x10000000, 0x1000, NULL, 0);
    printf("SymLoadModuleEx missing file -> %s err=%lu\n", base ? "set" : "0", GetLastError());
    SetLastError(0xBEEF);
    base = SymLoadModuleEx(GetCurrentProcess(), NULL, "kernel32.dll", NULL, 0, 0, NULL, 0);
    printf("SymLoadModuleEx kernel32 by name, base 0 -> %s err=%lu\n", base == (DWORD64)(ULONG_PTR)GetModuleHandleA("kernel32.dll") ? "loaded" : base ? "other" : "0", GetLastError());
    {
        wchar_t wpath[MAX_PATH];
        GetModuleFileNameW(self, wpath, MAX_PATH);
        SymUnloadModule64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)self);
        SetLastError(0xBEEF);
        base = SymLoadModuleExW(GetCurrentProcess(), NULL, wpath, L"Renamed", (DWORD64)(ULONG_PTR)self, 0, NULL, 0);
        printf("SymLoadModuleExW self as Renamed, size 0 -> %s err=%lu\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0", GetLastError());
        print_module("renamed", a);
        SymUnloadModule64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)self);
        base = SymLoadModuleEx(GetCurrentProcess(), NULL, path, NULL, (DWORD64)(ULONG_PTR)self, (DWORD)self_size, NULL, 0);
    }
    SetLastError(0xBEEF);
    r = SymCleanup(GetCurrentProcess());
    printf("SymCleanup -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = SymCleanup(GetCurrentProcess());
    printf("SymCleanup again -> %d err=%lu\n", r, GetLastError());

    /* A handle never initialized. */
    SetLastError(0xBEEF);
    base = SymGetModuleBase64((HANDLE)(ULONG_PTR)0x1234, a);
    printf("SymGetModuleBase64 other handle -> %s err=%lu\n", base ? "set" : "0", GetLastError());

    /* Invading. */
    SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS);
    SetLastError(0xBEEF);
    r = SymInitializeW(GetCurrentProcess(), NULL, TRUE);
    printf("SymInitializeW(NULL, TRUE) -> %d err=%lu options=0x%lx\n", r, GetLastError(), SymGetOptions());
    printf("SymSetOptions(0x%x) -> 0x%lx\n", SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES, SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES));
    printf("SymSetOptions(0xFFFFFFFF) -> 0x%lx\n", SymSetOptions(0xFFFFFFFF));
    SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES);
    base = SymGetModuleBase64(GetCurrentProcess(), a);
    printf("SymGetModuleBase64 alpha -> %s\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0");
    base = SymGetModuleBase64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)GetProcAddress(GetModuleHandleA("kernel32.dll"), "GetTickCount"));
    printf("SymGetModuleBase64 GetTickCount -> %s\n", base == (DWORD64)(ULONG_PTR)GetModuleHandleA("kernel32.dll") ? "kernel32" : base ? "other" : "0");
    base = SymGetModuleBase64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)self);
    printf("SymGetModuleBase64 base itself -> %s\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0");
    base = SymGetModuleBase64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)self + self_size);
    printf("SymGetModuleBase64 end -> %s\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0");
    base = SymGetModuleBase64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)self + self_size - 1);
    printf("SymGetModuleBase64 end-1 -> %s\n", base == (DWORD64)(ULONG_PTR)self ? "self" : base ? "other" : "0");
    SetLastError(0xBEEF);
    base = SymGetModuleBase64(GetCurrentProcess(), 0x10);
    printf("SymGetModuleBase64 0x10 -> %s err=%lu\n", base ? "set" : "0", GetLastError());

    print_module("alpha", a);
    print_module("kernel32", (DWORD64)(ULONG_PTR)GetModuleHandleA("kernel32.dll"));
    print_module("0x10", 0x10);

    print_sym("alpha", a, 64);
    print_sym("alpha+1", a + 1, 64);
    print_sym("beta", b, 64);
    print_sym("beta+3", b + 3, 64);
    print_sym("data", (DWORD64)(ULONG_PTR)&probe_data, 64);
    print_sym("walk_f1", (DWORD64)(ULONG_PTR)walk_f1, 64);
    print_sym("alpha max=4", a, 4);
    print_sym("alpha max=10", a, 10);
    print_sym("alpha max=11", a, 11);
    print_sym("alpha max=0", a, 0);
    print_sym("base", (DWORD64)(ULONG_PTR)self, 64);
    print_sym("base+0x100", (DWORD64)(ULONG_PTR)self + 0x100, 64);
    print_sym("0x10", 0x10, 64);
    print_sym("GetTickCount", (DWORD64)(ULONG_PTR)GetProcAddress(GetModuleHandleA("kernel32.dll"), "GetTickCount"), 64);
    print_sym("Sleep+2", (DWORD64)(ULONG_PTR)GetProcAddress(GetModuleHandleA("kernel32.dll"), "Sleep") + 2, 64);
    print_sym("ntdll NtClose", (DWORD64)(ULONG_PTR)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtClose"), 64);
    print_sym("main image end-1", (DWORD64)(ULONG_PTR)self + self_size - 1, 64);
    print_symw("alpha", a);
    print_symw("0x10", 0x10);
    {
        char buf[sizeof(IMAGEHLP_SYMBOL64) + 128];
        IMAGEHLP_SYMBOL64 *s = (IMAGEHLP_SYMBOL64 *)buf;
        DWORD64 disp = 0;
        memset(buf, 0, sizeof buf);
        s->SizeOfStruct = sizeof(IMAGEHLP_SYMBOL64);
        s->MaxNameLength = 100;
        SetLastError(0xBEEF);
        r = SymGetSymFromAddr64(GetCurrentProcess(), b + 3, &disp, s);
        printf("SymGetSymFromAddr64 beta+3 -> %d err=%lu name=\"%s\" disp=%llu address=%s size=%lu flags=0x%lx\n", r, GetLastError(), s->Name, disp, s->Address == b ? "beta" : "other", s->Size, s->Flags);
        s->MaxNameLength = 3;
        memset(s->Name, 0x41, 64);
        r = SymGetSymFromAddr64(GetCurrentProcess(), b, &disp, s);
        printf("SymGetSymFromAddr64 beta max=3 -> %d name bytes %02x %02x %02x %02x %02x\n", r, (unsigned char)s->Name[0], (unsigned char)s->Name[1], (unsigned char)s->Name[2], (unsigned char)s->Name[3], (unsigned char)s->Name[4]);
        s->MaxNameLength = 100;
        SetLastError(0xBEEF);
        r = SymGetSymFromAddr64(GetCurrentProcess(), 0x10, &disp, s);
        printf("SymGetSymFromAddr64 0x10 -> %d err=%lu\n", r, GetLastError());
        SetLastError(0xBEEF);
        r = SymGetSymFromAddr64(GetCurrentProcess(), b, NULL, s);
        printf("SymGetSymFromAddr64 beta disp=NULL -> %d err=%lu\n", r, GetLastError());
    }
    {
        char buf[sizeof(SYMBOL_INFO) + 128];
        SYMBOL_INFO *s = (SYMBOL_INFO *)buf;
        memset(buf, 0, sizeof buf);
        s->SizeOfStruct = sizeof(SYMBOL_INFO);
        s->MaxNameLen = 100;
        SetLastError(0xBEEF);
        r = SymFromName(GetCurrentProcess(), "probe_beta", s);
        printf("SymFromName probe_beta -> %d err=%lu name=\"%s\" address=%s flags=0x%lx tag=%lu\n", r, GetLastError(), s->Name, s->Address == b ? "beta" : "other", s->Flags, s->Tag);
        SetLastError(0xBEEF);
        r = SymFromName(GetCurrentProcess(), "dbg1613-" ARCH "!probe_alpha", s);
        printf("SymFromName module!probe_alpha -> %d err=%lu name=\"%s\" address=%s\n", r, GetLastError(), s->Name, s->Address == a ? "alpha" : "other");
        SetLastError(0xBEEF);
        r = SymFromName(GetCurrentProcess(), "no_such_symbol_1613", s);
        printf("SymFromName none -> %d err=%lu\n", r, GetLastError());
    }
    {
        IMAGEHLP_LINE64 line;
        DWORD disp = 0xAAAA;
        memset(&line, 0, sizeof line);
        line.SizeOfStruct = sizeof line;
        SetLastError(0xBEEF);
        r = SymGetLineFromAddr64(GetCurrentProcess(), a, &disp, &line);
        printf("SymGetLineFromAddr64 alpha -> %d err=%lu disp=%s\n", r, GetLastError(), disp == 0xAAAA ? "untouched" : "set");
        SetLastError(0xBEEF);
        r = SymGetLineFromAddr64(GetCurrentProcess(), 0x10, &disp, &line);
        printf("SymGetLineFromAddr64 0x10 -> %d err=%lu\n", r, GetLastError());
        {
            IMAGEHLP_LINEW64 w;
            memset(&w, 0, sizeof w);
            w.SizeOfStruct = sizeof w;
            SetLastError(0xBEEF);
            r = SymGetLineFromAddrW64(GetCurrentProcess(), a, &disp, &w);
            printf("SymGetLineFromAddrW64 alpha -> %d err=%lu\n", r, GetLastError());
        }
    }
    {
        void *entry;
        SetLastError(0xBEEF);
        entry = SymFunctionTableAccess64(GetCurrentProcess(), a);
#ifdef _WIN64
        {
            DWORD64 image = 0;
            PRUNTIME_FUNCTION rf = RtlLookupFunctionEntry(a, &image, NULL);
            printf("SymFunctionTableAccess64 alpha -> %s err=%lu same_as_rtl=%d copy=%d\n", entry ? "set" : "0", GetLastError(),
                   entry && rf && ((PRUNTIME_FUNCTION)entry)->BeginAddress == rf->BeginAddress && ((PRUNTIME_FUNCTION)entry)->EndAddress == rf->EndAddress && ((PRUNTIME_FUNCTION)entry)->UnwindData == rf->UnwindData,
                   entry != (void *)rf);
            printf("  rtl entry in image=%d\n", rf && (ULONG_PTR)rf > (ULONG_PTR)self && (ULONG_PTR)rf < (ULONG_PTR)self + self_size);
            if (entry) printf("  entry in image=%d begin=%s\n", (ULONG_PTR)entry > (ULONG_PTR)self && (ULONG_PTR)entry < (ULONG_PTR)self + self_size,
                              ((PRUNTIME_FUNCTION)entry)->BeginAddress == (DWORD)(a - (DWORD64)(ULONG_PTR)self) ? "alpha" : "other");
            entry = SymFunctionTableAccess64(GetCurrentProcess(), a + 1);
            printf("SymFunctionTableAccess64 alpha+1 -> %s\n", entry ? "set" : "0");
            {
                DWORD64 f2 = (DWORD64)(ULONG_PTR)walk_f2 + 2;
                rf = RtlLookupFunctionEntry(f2, &image, NULL);
                SetLastError(0xBEEF);
                entry = SymFunctionTableAccess64(GetCurrentProcess(), f2);
                printf("SymFunctionTableAccess64 walk_f2+2 -> %s err=%lu rtl=%s same_as_rtl=%d copy=%d\n", entry ? "set" : "0", GetLastError(), rf ? "set" : "0",
                       entry && rf && ((PRUNTIME_FUNCTION)entry)->BeginAddress == rf->BeginAddress && ((PRUNTIME_FUNCTION)entry)->EndAddress == rf->EndAddress && ((PRUNTIME_FUNCTION)entry)->UnwindData == rf->UnwindData,
                       entry != (void *)rf);
                if (entry) printf("  entry in image=%d\n", (ULONG_PTR)entry > (ULONG_PTR)self && (ULONG_PTR)entry < (ULONG_PTR)self + self_size);
                entry = SymFunctionTableAccess64(GetCurrentProcess(), (DWORD64)(ULONG_PTR)GetProcAddress(GetModuleHandleA("kernel32.dll"), "CreateFileW"));
                printf("SymFunctionTableAccess64 CreateFileW -> %s\n", entry ? "set" : "0");
            }
        }
#else
        printf("SymFunctionTableAccess64 alpha -> %s err=%lu\n", entry ? "set" : "0", GetLastError());
#endif
        SetLastError(0xBEEF);
        entry = SymFunctionTableAccess64(GetCurrentProcess(), 0x10);
        printf("SymFunctionTableAccess64 0x10 -> %s err=%lu\n", entry ? "set" : "0", GetLastError());
    }

    n = 0;
    SetLastError(0xBEEF);
    r = EnumerateLoadedModules64(GetCurrentProcess(), enum_loaded, &n);
    printf("EnumerateLoadedModules64 -> %d err=%lu count>3=%d\n", r, GetLastError(), n > 3);
    n = 0;
    r = EnumerateLoadedModulesW64(GetCurrentProcess(), enum_loaded_w, &n);
    printf("EnumerateLoadedModulesW64 -> %d\n", r);
    n = 0;
    SetLastError(0xBEEF);
    r = EnumerateLoadedModules64(GetCurrentProcess(), enum_stop, &n);
    printf("EnumerateLoadedModules64 stop -> %d err=%lu calls=%d\n", r, GetLastError(), n);
    n = 0;
    SetLastError(0xBEEF);
    r = EnumerateLoadedModules64((HANDLE)(ULONG_PTR)0x1234, enum_loaded, &n);
    printf("EnumerateLoadedModules64 bad handle -> %d err=%lu calls=%d\n", r, GetLastError(), n);
    n = 0;
    SetLastError(0xBEEF);
    r = SymEnumerateModules64(GetCurrentProcess(), enum_sym_modules, &n);
    printf("SymEnumerateModules64 -> %d err=%lu count>3=%d\n", r, GetLastError(), n > 3);

    walk_f1(2);
    walk_f1(0);
    walk_f1(1);

    {
        static const char *names[] = {
            "?f@@YAHH@Z", "?g@@YGXPAD@Z", "?Method@Class@@QAEXXZ", "?Method@Class@@QEAAXXZ", "??0Class@@QAE@XZ", "??1Class@@UAE@XZ",
            "?x@@3HA", "?s@ns@@YAXPBD@Z", "??2@YAPAXI@Z", "??3@YAXPAX@Z", "??_7Class@@6B@", "?get@Box@@QBEHXZ", "?h@@YAXAAH@Z",
            "??$max@H@std@@YAHHH@Z", "?push@?$Stack@H@@QAEXH@Z", "?cmp@@YAHPBD0@Z", "?run@Task@@MAEXXZ", "?count@Class@@2HA",
            "??4Class@@QAEAAV0@ABV0@@Z", "?f@@YA_NXZ", "?f@@YA_JXZ", "?f@@YAXP6AXH@Z@Z", "?f@@YAXUA@@0@Z", "?w@@YAXPB_W@Z",
            "?d@@YANMN@Z", "?e@@YAXW4Color@@@Z", "?v@@YAXPAX@Z", "?u@@YAXEFGIJK@Z", "?q@@YAXPEAH@Z", "?Inner@Outer@ns@@SAHXZ",
            "?ptr@@3PAHA", "?c@@3QBHB", "??8Class@@QBE_NABV0@@Z", "??RFunctor@@QAEHH@Z", "?f@@YAXZZ", "?f@@YAXHZZ",
            "_main", "main", "?bad@@", "?", "", "?@@YAXXZ",
        };
        static const DWORD flags[] = {0, 0x1000, 0x0002, 0x0004, 0x0080, 0x0800};
        int i, j;
        for (i = 0; i < (int)(sizeof names / sizeof *names); i++)
            for (j = 0; j < (int)(sizeof flags / sizeof *flags); j++) undecorate(names[i], flags[j]);
        {
            char out[8];
            DWORD r2;
            memset(out, 'Z', sizeof out);
            SetLastError(0xBEEF);
            r2 = UnDecorateSymbolName("?f@@YAHH@Z", out, 5, 0);
            printf("UnDecorate size=5 -> %lu err=%lu bytes %02x %02x %02x %02x %02x %02x\n", r2, GetLastError(), (unsigned char)out[0], (unsigned char)out[1], (unsigned char)out[2], (unsigned char)out[3], (unsigned char)out[4], (unsigned char)out[5]);
            memset(out, 'Z', sizeof out);
            SetLastError(0xBEEF);
            r2 = UnDecorateSymbolName("plain_name", out, 5, 0);
            printf("UnDecorate plain size=5 -> %lu err=%lu bytes %02x %02x %02x %02x %02x %02x\n", r2, GetLastError(), (unsigned char)out[0], (unsigned char)out[1], (unsigned char)out[2], (unsigned char)out[3], (unsigned char)out[4], (unsigned char)out[5]);
            SetLastError(0xBEEF);
            r2 = UnDecorateSymbolName("?f@@YAHH@Z", out, 0, 0);
            printf("UnDecorate size=0 -> %lu err=%lu\n", r2, GetLastError());
            SetLastError(0xBEEF);
            r2 = UnDecorateSymbolName(NULL, out, 8, 0);
            printf("UnDecorate NULL -> %lu err=%lu\n", r2, GetLastError());
        }
        {
            wchar_t out[256];
            DWORD r2;
            SetLastError(0xBEEF);
            r2 = UnDecorateSymbolNameW(L"?Method@Class@@QAEXXZ", out, 256, 0);
            printf("UnDecorateW -> %lu err=%lu \"%ls\"\n", r2, GetLastError(), out);
        }
    }

    GetTempPathA(MAX_PATH, dir);
    strcat(dir, "otw1613");
    sprintf(path, "%s\\a\\b\\", dir);
    SetLastError(0xBEEF);
    r = MakeSureDirectoryPathExists(path);
    printf("MakeSureDirectoryPathExists a\\b\\ -> %d err=%lu a=%lx b=%lx\n", r, GetLastError(), GetFileAttributesA((sprintf(path, "%s\\a", dir), path)), GetFileAttributesA((sprintf(path, "%s\\a\\b", dir), path)));
    sprintf(path, "%s\\c\\d\\file.txt", dir);
    SetLastError(0xBEEF);
    r = MakeSureDirectoryPathExists(path);
    printf("MakeSureDirectoryPathExists c\\d\\file.txt -> %d err=%lu d=%lx file=%lx\n", r, GetLastError(), GetFileAttributesA((sprintf(path, "%s\\c\\d", dir), path)), GetFileAttributesA((sprintf(path, "%s\\c\\d\\file.txt", dir), path)));
    sprintf(path, "%s\\a\\b\\", dir);
    SetLastError(0xBEEF);
    r = MakeSureDirectoryPathExists(path);
    printf("MakeSureDirectoryPathExists exists -> %d err=%lu\n", r, GetLastError());
    sprintf(path, "%s\\f.txt", dir);
    CloseHandle(CreateFileA(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL));
    sprintf(path, "%s\\f.txt\\g\\", dir);
    SetLastError(0xBEEF);
    r = MakeSureDirectoryPathExists(path);
    printf("MakeSureDirectoryPathExists through a file -> %d err=%lu\n", r, GetLastError());
    sprintf(path, "%s/s1/s2/", dir);
    SetLastError(0xBEEF);
    r = MakeSureDirectoryPathExists(path);
    printf("MakeSureDirectoryPathExists slashes -> %d err=%lu s2=%lx\n", r, GetLastError(), GetFileAttributesA((sprintf(path, "%s\\s1\\s2", dir), path)));
    SetLastError(0xBEEF);
    r = MakeSureDirectoryPathExists("");
    printf("MakeSureDirectoryPathExists empty -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = MakeSureDirectoryPathExists("Q:\\nodrive\\x\\");
    printf("MakeSureDirectoryPathExists no drive -> %d err=%lu\n", r, GetLastError());

    SymCleanup(GetCurrentProcess());
}

/* ---- The debugging API ---- */

static void debug_info(char *out) {
    BOOL remote = 7;
    ULONG_PTR port = 0x77;
    HANDLE object = (HANDLE)0x77;
    ULONG flags = 0x77, len = 0;
    LONG s1, s2, s3;
    BOOL r = CheckRemoteDebuggerPresent(GetCurrentProcess(), &remote);
    s1 = query_process(GetCurrentProcess(), 7, &port, sizeof port, &len);
    s2 = query_process(GetCurrentProcess(), 30, &object, sizeof object, &len);
    s3 = query_process(GetCurrentProcess(), 31, &flags, sizeof flags, &len);
    sprintf(out, "isdebugger=%d remote=%d,%d port=%08lx,%s object=%08lx,%s flags=%08lx,%lu peb=%d",
            IsDebuggerPresent(), r, remote, s1, port == (ULONG_PTR)-1 ? "-1" : port == 0 ? "0" : "other", s2, object == 0 ? "0" : object == (HANDLE)0x77 ? "untouched" : "handle",
            s3, flags,
#ifdef _WIN64
            ((BYTE *)__readgsqword(0x60))[2]
#else
            ((BYTE *)__readfsdword(0x30))[2]
#endif
    );
}

static DWORD WINAPI child_thread(LPVOID p) {
    (void)p;
    OutputDebugStringA("thread says hi");
    return 5;
}

static int child(void) {
    char text[300];
    HANDLE t;
    HMODULE v;
    debug_info(text);
    OutputDebugStringA(text);
    OutputDebugStringW(L"wide text");
    t = CreateThread(NULL, 0, child_thread, NULL, 0, NULL);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    __try {
        RaiseException(0xE0001613, 0, 0, NULL);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        OutputDebugStringA("caught");
    }
    DebugBreak();
    OutputDebugStringA("after break");
    v = LoadLibraryA("version.dll");
    FreeLibrary(v);
    ExitProcess(7);
}

static int spin(void) {
    char text[300];
    int i;
    for (i = 0; i < 400 && !IsDebuggerPresent(); i++) Sleep(25);
    debug_info(text);
    OutputDebugStringA(text);
    for (i = 0; i < 40; i++) Sleep(25);
    OutputDebugStringA("spin still here");
    for (i = 0; i < 400 && IsDebuggerPresent(); i++) Sleep(25);
    return 9;
}

static ULONG_PTR child_base, child_entry;

static void name_of_file(HANDLE file, char *out) {
    wchar_t w[MAX_PATH];
    wchar_t *slash;
    if (!file) { strcpy(out, "nofile"); return; }
    if (!GetFinalPathNameByHandleW(file, w, MAX_PATH, 0)) { strcpy(out, "?"); return; }
    slash = wcsrchr(w, L'\\');
    sprintf(out, "%ls", slash ? slash + 1 : w);
    _strlwr(out);
}

static const char *child_place(HANDLE process, ULONG_PTR a) {
    (void)process;
    if (!a) return "0";
    if (child_base && a >= child_base && a < child_base + 0x100000) return a == child_entry ? "entry" : "image";
    /* System DLLs are at the same place in every process of a boot. */
    return mod_of(a);
}

/* Log events until EXIT_PROCESS (or `limit`); `detach` after the
 * OUTPUT_DEBUG_STRING numbered `detach_at`. */
static void debug_loop(PROCESS_INFORMATION *pi, int limit, int break_at, int detach_at) {
    DEBUG_EVENT e;
    int i, strings = 0, dlls = 0;
    char name[MAX_PATH];
    for (i = 0; i < limit; i++) {
        DWORD status = DBG_CONTINUE;
        SetLastError(0xBEEF);
        if (!WaitForDebugEvent(&e, 10000)) {
            printf("  WaitForDebugEvent -> 0 err=%lu\n", GetLastError());
            return;
        }
        switch (e.dwDebugEventCode) {
        case CREATE_PROCESS_DEBUG_EVENT:
            child_base = (ULONG_PTR)e.u.CreateProcessInfo.lpBaseOfImage;
            {
                IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)self;
                IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)((BYTE *)self + dos->e_lfanew);
                child_entry = child_base + nt->OptionalHeader.AddressOfEntryPoint;
            }
            name_of_file(e.u.CreateProcessInfo.hFile, name);
            printf("  CREATE_PROCESS pid=%s tid=%s file=%s process=%s thread=%s start=%s debuginfo=%lu,%lu imagename=%s unicode=%d tls=%s\n",
                   e.dwProcessId == pi->dwProcessId ? "child" : "other", e.dwThreadId == pi->dwThreadId ? "first" : "other", name,
                   e.u.CreateProcessInfo.hProcess ? "set" : "0", e.u.CreateProcessInfo.hThread ? "set" : "0",
                   child_place(pi->hProcess, (ULONG_PTR)e.u.CreateProcessInfo.lpStartAddress), e.u.CreateProcessInfo.dwDebugInfoFileOffset, e.u.CreateProcessInfo.nDebugInfoSize,
                   e.u.CreateProcessInfo.lpImageName ? "set" : "0", e.u.CreateProcessInfo.fUnicode, e.u.CreateProcessInfo.lpThreadLocalBase ? "set" : "0");
            if (e.u.CreateProcessInfo.hFile) CloseHandle(e.u.CreateProcessInfo.hFile);
            break;
        case CREATE_THREAD_DEBUG_EVENT:
            printf("  CREATE_THREAD start=%s handle=%s tls=%s\n", child_place(pi->hProcess, (ULONG_PTR)e.u.CreateThread.lpStartAddress), e.u.CreateThread.hThread ? "set" : "0", e.u.CreateThread.lpThreadLocalBase ? "set" : "0");
            break;
        case EXIT_THREAD_DEBUG_EVENT:
            printf("  EXIT_THREAD code=%lu first=%d\n", e.u.ExitThread.dwExitCode, e.dwThreadId == pi->dwThreadId);
            break;
        case EXIT_PROCESS_DEBUG_EVENT:
            printf("  EXIT_PROCESS code=%lu first=%d\n", e.u.ExitProcess.dwExitCode, e.dwThreadId == pi->dwThreadId);
            break;
        case LOAD_DLL_DEBUG_EVENT:
            name_of_file(e.u.LoadDll.hFile, name);
            {
                void *image_name = NULL;
                SIZE_T got = 0;
                if (e.u.LoadDll.lpImageName) ReadProcessMemory(pi->hProcess, e.u.LoadDll.lpImageName, &image_name, sizeof image_name, &got);
                printf("  LOAD_DLL #%d %s base=%s debuginfo=%lu,%lu imagename=%s unicode=%d\n", dlls++, name, (ULONG_PTR)e.u.LoadDll.lpBaseOfDll == (ULONG_PTR)GetModuleHandleA(name) ? "same" : "other",
                       e.u.LoadDll.dwDebugInfoFileOffset, e.u.LoadDll.nDebugInfoSize, !e.u.LoadDll.lpImageName ? "0" : image_name ? "set" : "null", e.u.LoadDll.fUnicode);
            }
            if (e.u.LoadDll.hFile) CloseHandle(e.u.LoadDll.hFile);
            break;
        case UNLOAD_DLL_DEBUG_EVENT:
            printf("  UNLOAD_DLL base=%s\n", (ULONG_PTR)e.u.UnloadDll.lpBaseOfDll == (ULONG_PTR)GetModuleHandleA("version.dll") ? "version" : "other");
            break;
        case OUTPUT_DEBUG_STRING_EVENT: {
            char text[400];
            SIZE_T got = 0;
            WORD len = e.u.DebugString.nDebugStringLength;
            memset(text, 0, sizeof text);
            ReadProcessMemory(pi->hProcess, e.u.DebugString.lpDebugStringData, text, len < sizeof text - 2 ? len : sizeof text - 2, &got);
            if (e.u.DebugString.fUnicode) printf("  OUTPUT_DEBUG_STRING unicode=1 len=%u \"%ls\"\n", len, (wchar_t *)text);
            else printf("  OUTPUT_DEBUG_STRING unicode=0 len=%u \"%s\"\n", len, text);
            strings++;
            if (strings == detach_at) {
                BOOL r;
                SetLastError(0xBEEF);
                r = DebugSetProcessKillOnExit(FALSE);
                printf("  DebugSetProcessKillOnExit(FALSE) -> %d err=%lu\n", r, GetLastError());
                ContinueDebugEvent(e.dwProcessId, e.dwThreadId, DBG_CONTINUE);
                SetLastError(0xBEEF);
                r = DebugActiveProcessStop(pi->dwProcessId);
                printf("  DebugActiveProcessStop -> %d err=%lu\n", r, GetLastError());
                SetLastError(0xBEEF);
                r = WaitForDebugEvent(&e, 100);
                printf("  WaitForDebugEvent after stop -> %d err=%lu\n", r, GetLastError());
                return;
            }
            if (strings == break_at) {
                BOOL r;
                SetLastError(0xBEEF);
                r = DebugBreakProcess(pi->hProcess);
                printf("  DebugBreakProcess -> %d err=%lu\n", r, GetLastError());
            }
            break;
        }
        case EXCEPTION_DEBUG_EVENT: {
            EXCEPTION_RECORD *x = &e.u.Exception.ExceptionRecord;
            printf("  EXCEPTION code=%08lx first=%lu flags=%lx at=%s params=%lu first_thread=%d\n", x->ExceptionCode, e.u.Exception.dwFirstChance, x->ExceptionFlags,
                   child_place(pi->hProcess, (ULONG_PTR)x->ExceptionAddress), x->NumberParameters, e.dwThreadId == pi->dwThreadId);
            if (x->ExceptionCode != EXCEPTION_BREAKPOINT && x->ExceptionCode != 0x4000001F) status = DBG_EXCEPTION_NOT_HANDLED;
            break;
        }
        case RIP_EVENT:
            printf("  RIP\n");
            break;
        default:
            printf("  event %lu\n", e.dwDebugEventCode);
        }
        SetLastError(0xBEEF);
        if (!ContinueDebugEvent(e.dwProcessId, e.dwThreadId, status)) printf("  ContinueDebugEvent -> 0 err=%lu\n", GetLastError());
        if (e.dwDebugEventCode == EXIT_PROCESS_DEBUG_EVENT) return;
    }
    printf("  (limit)\n");
}

static void dbg_part(const char *exe) {
    char text[300], cmd[MAX_PATH + 20];
    DEBUG_EVENT e;
    BOOL r;
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    DWORD code = 0;

    debug_info(text);
    printf("self %s\n", text);
    {
        BOOL remote = 7;
        SetLastError(0xBEEF);
        r = CheckRemoteDebuggerPresent(NULL, &remote);
        printf("CheckRemoteDebuggerPresent(NULL) -> %d err=%lu out=%d\n", r, GetLastError(), remote);
        SetLastError(0xBEEF);
        r = CheckRemoteDebuggerPresent(GetCurrentProcess(), NULL);
        printf("CheckRemoteDebuggerPresent(out NULL) -> %d err=%lu\n", r, GetLastError());
        SetLastError(0xBEEF);
        r = CheckRemoteDebuggerPresent((HANDLE)(ULONG_PTR)0x1234, &remote);
        printf("CheckRemoteDebuggerPresent(bad) -> %d err=%lu out=%d\n", r, GetLastError(), remote);
    }
    {
        ULONG_PTR port = 0x77;
        ULONG len = 0x77;
        LONG s = query_process(GetCurrentProcess(), 7, &port, 4, &len);
        printf("NtQueryInformationProcess(7, 4 bytes) -> %08lx len=%lu\n", s, len);
        len = 0x77;
        s = query_process(GetCurrentProcess(), 31, &port, 8, &len);
        printf("NtQueryInformationProcess(31, 8 bytes) -> %08lx len=%lu\n", s, len);
        len = 0x77;
        s = query_process(GetCurrentProcess(), 30, &port, 4, &len);
        printf("NtQueryInformationProcess(30, 4 bytes) -> %08lx len=%lu\n", s, len);
    }
    SetLastError(0xBEEF);
    r = WaitForDebugEvent(&e, 0);
    printf("WaitForDebugEvent(0) not a debugger -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = WaitForDebugEventEx(&e, 0);
    printf("WaitForDebugEventEx(0) not a debugger -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = ContinueDebugEvent(GetCurrentProcessId(), GetCurrentThreadId(), DBG_CONTINUE);
    printf("ContinueDebugEvent not a debugger -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = DebugSetProcessKillOnExit(FALSE);
    printf("DebugSetProcessKillOnExit not a debugger -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = DebugActiveProcessStop(GetCurrentProcessId());
    printf("DebugActiveProcessStop(self) -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = DebugActiveProcess(GetCurrentProcessId());
    printf("DebugActiveProcess(self) -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = DebugActiveProcess(0);
    printf("DebugActiveProcess(0) -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = DebugActiveProcess(0xFFFFFFF0);
    printf("DebugActiveProcess(none) -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = DebugBreakProcess((HANDLE)(ULONG_PTR)0x1234);
    printf("DebugBreakProcess(bad) -> %d err=%lu\n", r, GetLastError());
    SetLastError(0xBEEF);
    r = WaitForDebugEvent(&e, 0);
    printf("WaitForDebugEvent(0) after attempts -> %d err=%lu\n", r, GetLastError());

    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    sprintf(cmd, "\"%s\" child", exe);
    printf("DEBUG_ONLY_THIS_PROCESS child:\n");
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, DEBUG_ONLY_THIS_PROCESS, NULL, NULL, &si, &pi)) {
        printf("  CreateProcess -> 0 err=%lu\n", GetLastError());
    } else {
        SetLastError(0xBEEF);
        r = WaitForDebugEvent(&e, 0);
        printf("  WaitForDebugEvent(0) at once -> %d err=%lu code=%lu\n", r, GetLastError(), r ? e.dwDebugEventCode : 0);
        if (r) ContinueDebugEvent(e.dwProcessId, e.dwThreadId, DBG_CONTINUE);
        SetLastError(0xBEEF);
        r = ContinueDebugEvent(pi.dwProcessId, pi.dwThreadId, DBG_CONTINUE);
        printf("  ContinueDebugEvent with no event pending -> %d err=%lu\n", r, GetLastError());
        debug_loop(&pi, 400, 0, 0);
        WaitForSingleObject(pi.hProcess, 5000);
        GetExitCodeProcess(pi.hProcess, &code);
        printf("  exit code %lu\n", code);
        SetLastError(0xBEEF);
        r = WaitForDebugEvent(&e, 0);
        printf("  WaitForDebugEvent(0) after exit -> %d err=%lu\n", r, GetLastError());
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }

    sprintf(cmd, "\"%s\" spin", exe);
    printf("attached child:\n");
    if (!CreateProcessA(NULL, cmd, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("  CreateProcess -> 0 err=%lu\n", GetLastError());
    } else {
        Sleep(300);
        child_base = 0;
        SetLastError(0xBEEF);
        r = DebugActiveProcess(pi.dwProcessId);
        printf("  DebugActiveProcess -> %d err=%lu\n", r, GetLastError());
        SetLastError(0xBEEF);
        r = DebugActiveProcess(pi.dwProcessId);
        printf("  DebugActiveProcess again -> %d err=%lu\n", r, GetLastError());
        debug_loop(&pi, 400, 1, 2);
        WaitForSingleObject(pi.hProcess, 20000);
        GetExitCodeProcess(pi.hProcess, &code);
        printf("  exit code %lu\n", code);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
    }
}

int main(int argc, char **argv) {
    IMAGE_DOS_HEADER *dos;
    IMAGE_NT_HEADERS *nt;
    self = GetModuleHandleA(NULL);
    dos = (IMAGE_DOS_HEADER *)self;
    nt = (IMAGE_NT_HEADERS *)((BYTE *)self + dos->e_lfanew);
    self_size = nt->OptionalHeader.SizeOfImage;
    query_process = (QIP)GetProcAddress(GetModuleHandleA("ntdll.dll"), "NtQueryInformationProcess");
    f1_start = (ULONG_PTR)walk_f1, f2_start = (ULONG_PTR)walk_f2, f3_start = (ULONG_PTR)walk_f3;
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 1 && !strcmp(argv[1], "child")) return child();
    if (argc > 1 && !strcmp(argv[1], "spin")) return spin();
    printf("arch %s\n", ARCH);
    if (argc < 2 || !strcmp(argv[1], "sym")) sym_part();
    if (argc < 2 || !strcmp(argv[1], "dbg")) {
        char exe[MAX_PATH];
        GetModuleFileNameA(NULL, exe, MAX_PATH);
        dbg_part(exe);
    }
    return 0;
}
