/* What VirtualQuery says of a loaded image's pages before and after the
 * program writes them, and what VirtualProtect answers there, measured for
 * #1448: the program's own EXE, the DLL `img1448d.c` loaded at its base
 * (`fixed`), the same DLL copied and loaded while its base is taken (so
 * NTDLL relocates it: `moved`), the DLL built with /DYNAMICBASE (`aslr`),
 * and a system DLL (version.dll, only walked).
 *
 * Lines, every address an offset from the module's base:
 *
 *   MOD sec NAME rva 0xR vsize 0xV ch 0xC
 *   MOD sym NAME +0xOFF                     (a page of data, code, ...)
 *   MOD iat +0xOFF size 0xS                  (the IAT, data directory 12)
 *   MOD walk STEP: +0xB ap 0xAP size 0xS state 0xST prot 0xP type 0xT
 *                                            (one line per region)
 *   MOD q STEP +0xADDR: +0xB a=img ap 0xAP size 0xS state 0xST prot 0xP type 0xT
 *   MOD vp STEP +0xADDR new 0xN: ok old 0xO | err N
 *   MOD w STEP +0xADDR                       (a byte written there)
 *
 * cl /nologo /W3 /MT img1448.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#pragma section(".rwx", read, write)
#pragma section(".ptrs", read, write)
#pragma section(".rodat", read)

__declspec(align(4096)) unsigned char data[0x5000] = {1, 2, 3};
__declspec(align(4096)) unsigned char zeros[0x3000];
__declspec(allocate(".rwx")) __declspec(align(4096)) unsigned char rwx[0x3000] = {0xC3};
__declspec(allocate(".ptrs")) __declspec(align(4096)) void *ptrs[0x2000 / sizeof(void *)] = {data, zeros, rwx};
__declspec(allocate(".rodat")) __declspec(align(4096)) const unsigned char rdata[0x2000] = {9};

DWORD code(void) {
    return GetTickCount();
}

typedef struct {
    const char *name;
    unsigned char *base;
    unsigned char *data, *zeros, *rwx, *ptrs, *rdata, *code;
} MODULE;

static void query(MODULE *m, const char *step, unsigned char *at) {
    MEMORY_BASIC_INFORMATION mbi;
    if (!VirtualQuery(at, &mbi, sizeof mbi)) {
        printf("%s q %s +0x%llx: err %lu\n", m->name, step, (unsigned long long)(at - m->base), GetLastError());
        return;
    }
    printf("%s q %s +0x%llx: +0x%llx a=%s ap 0x%lx size 0x%llx state 0x%lx prot 0x%lx type 0x%lx\n", m->name, step,
           (unsigned long long)(at - m->base), (unsigned long long)((unsigned char *)mbi.BaseAddress - m->base),
           mbi.AllocationBase == m->base ? "img" : "other", mbi.AllocationProtect, (unsigned long long)mbi.RegionSize,
           mbi.State, mbi.Protect, mbi.Type);
}

static void walk(MODULE *m, const char *step) {
    unsigned char *at = m->base;
    MEMORY_BASIC_INFORMATION mbi;
    while (VirtualQuery(at, &mbi, sizeof mbi) && mbi.AllocationBase == m->base) {
        printf("%s walk %s: +0x%llx ap 0x%lx size 0x%llx state 0x%lx prot 0x%lx type 0x%lx\n", m->name, step,
               (unsigned long long)((unsigned char *)mbi.BaseAddress - m->base), mbi.AllocationProtect,
               (unsigned long long)mbi.RegionSize, mbi.State, mbi.Protect, mbi.Type);
        at = (unsigned char *)mbi.BaseAddress + mbi.RegionSize;
    }
}

static void protect(MODULE *m, const char *step, unsigned char *at, DWORD size, DWORD new_protect) {
    DWORD old = 0xDEAD;
    if (VirtualProtect(at, size, new_protect, &old)) {
        printf("%s vp %s +0x%llx new 0x%lx: ok old 0x%lx\n", m->name, step, (unsigned long long)(at - m->base), new_protect, old);
    } else {
        printf("%s vp %s +0x%llx new 0x%lx: err %lu\n", m->name, step, (unsigned long long)(at - m->base), new_protect, GetLastError());
    }
    query(m, step, at);
}

static void poke(MODULE *m, const char *step, unsigned char *at) {
    __try {
        *(volatile unsigned char *)at = (unsigned char)(*(volatile unsigned char *)at + 1);
        printf("%s w %s +0x%llx\n", m->name, step, (unsigned long long)(at - m->base));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("%s w %s +0x%llx: fault 0x%lx\n", m->name, step, (unsigned long long)(at - m->base), GetExceptionCode());
    }
    query(m, step, at);
}

static void layout(MODULE *m) {
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)m->base;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(m->base + dos->e_lfanew);
    IMAGE_SECTION_HEADER *s = IMAGE_FIRST_SECTION(nt);
    WORD i;
    for (i = 0; i < nt->FileHeader.NumberOfSections; i++) {
        char name[9] = {0};
        memcpy(name, s[i].Name, 8);
        printf("%s sec %s rva 0x%lx vsize 0x%lx ch 0x%lx\n", m->name, name, s[i].VirtualAddress, s[i].Misc.VirtualSize, s[i].Characteristics);
    }
    printf("%s iat +0x%lx size 0x%lx\n", m->name, nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IAT].VirtualAddress,
           nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IAT].Size);
    printf("%s base %s\n", m->name, (ULONG_PTR)m->base == nt->OptionalHeader.ImageBase ? "preferred" : "moved");
}

static void sym(MODULE *m, const char *name, unsigned char *at) {
    printf("%s sym %s +0x%llx\n", m->name, name, (unsigned long long)(at - m->base));
}

static void probe(MODULE *m) {
    unsigned char *iat;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(m->base + ((IMAGE_DOS_HEADER *)m->base)->e_lfanew);
    layout(m);
    sym(m, "data", m->data);
    sym(m, "zeros", m->zeros);
    sym(m, "rwx", m->rwx);
    sym(m, "ptrs", m->ptrs);
    sym(m, "rdata", m->rdata);
    sym(m, "code", m->code);
    walk(m, "loaded");
    iat = m->base + nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IAT].VirtualAddress;
    query(m, "iat", iat);
    query(m, "ptrs", m->ptrs);
    /* The first write to a page of .data, .bss and the writable code. */
    poke(m, "data1", m->data + 0x1000);
    poke(m, "data1-again", m->data + 0x1000 + 8);
    poke(m, "zeros1", m->zeros + 0x1000);
    poke(m, "rwx1", m->rwx + 0x1000);
    poke(m, "ptrs1", m->ptrs + 0x1000);
    walk(m, "written");
    /* VirtualProtect on unwritten .data pages. */
    protect(m, "data2-rw", m->data + 0x2000, 1, PAGE_READWRITE);
    protect(m, "data2-ro", m->data + 0x2000, 1, PAGE_READONLY);
    protect(m, "data2-rw2", m->data + 0x2000, 1, PAGE_READWRITE);
    poke(m, "data2-write", m->data + 0x2000);
    protect(m, "data2-wc", m->data + 0x2000, 1, PAGE_WRITECOPY);
    protect(m, "data2-ro2", m->data + 0x2000, 1, PAGE_READONLY);
    protect(m, "data3-wc", m->data + 0x3000, 1, PAGE_WRITECOPY);
    protect(m, "data3-xrw", m->data + 0x3000, 1, PAGE_EXECUTE_READWRITE);
    protect(m, "data3-xwc", m->data + 0x3000, 1, PAGE_EXECUTE_WRITECOPY);
    protect(m, "data3-x", m->data + 0x3000, 1, PAGE_EXECUTE_READ);
    protect(m, "data3-rw", m->data + 0x3000, 1, PAGE_READWRITE);
    /* Several pages at once: one written, one not (old: the first's). */
    protect(m, "data12-ro", m->data + 0x1000, 0x2000, PAGE_READONLY);
    protect(m, "data12-rw", m->data + 0x1000, 0x2000, PAGE_READWRITE);
    query(m, "data12-rw-2", m->data + 0x2000);
    protect(m, "data4-noaccess", m->data + 0x4000, 1, PAGE_NOACCESS);
    protect(m, "data4-rw", m->data + 0x4000, 1, PAGE_READWRITE);
    /* A written page given back to PAGE_READWRITE after PAGE_READONLY. */
    protect(m, "zeros1-ro", m->zeros + 0x1000, 1, PAGE_READONLY);
    protect(m, "zeros1-rw", m->zeros + 0x1000, 1, PAGE_READWRITE);
    /* Read-only and code pages made writable. */
    protect(m, "rdata-rw", m->rdata + 0x1000, 1, PAGE_READWRITE);
    poke(m, "rdata-write", m->rdata + 0x1000);
    protect(m, "rdata-ro", m->rdata + 0x1000, 1, PAGE_READONLY);
    protect(m, "rdata0-wc", m->rdata, 1, PAGE_WRITECOPY);
    protect(m, "code-xrw", m->code, 1, PAGE_EXECUTE_READWRITE);
    protect(m, "code-x", m->code, 1, PAGE_EXECUTE_READ);
    protect(m, "rwx2-x", m->rwx + 0x2000, 1, PAGE_EXECUTE_READ);
    protect(m, "rwx2-xrw", m->rwx + 0x2000, 1, PAGE_EXECUTE_READWRITE);
    protect(m, "rwx0-rw", m->rwx, 1, PAGE_READWRITE);
    protect(m, "head-rw", m->base, 1, PAGE_READWRITE);
    protect(m, "head-ro", m->base, 1, PAGE_READONLY);
    protect(m, "iat-rw", iat, 1, PAGE_READWRITE);
    walk(m, "end");
}

static void dll(const char *name, const char *file) {
    MODULE m = {name};
    HMODULE h = LoadLibraryA(file);
    if (!h) {
        printf("%s load err %lu\n", name, GetLastError());
        return;
    }
    m.base = (unsigned char *)h;
    m.data = (unsigned char *)GetProcAddress(h, "data");
    m.zeros = (unsigned char *)GetProcAddress(h, "zeros");
    m.rwx = (unsigned char *)GetProcAddress(h, "rwx");
    m.ptrs = (unsigned char *)GetProcAddress(h, "ptrs");
    m.rdata = (unsigned char *)GetProcAddress(h, "rdata");
    m.code = (unsigned char *)GetProcAddress(h, "code");
    if (!m.data || !m.zeros || !m.rwx || !m.ptrs || !m.rdata || !m.code) {
        printf("%s exports missing\n", name);
        return;
    }
    probe(&m);
}

int main(void) {
    MODULE exe = {"exe"};
    HMODULE version;
    setvbuf(stdout, NULL, _IONBF, 0);
    exe.base = (unsigned char *)GetModuleHandleA(NULL);
    exe.data = data;
    exe.zeros = zeros;
    exe.rwx = rwx;
    exe.ptrs = (unsigned char *)ptrs;
    exe.rdata = (unsigned char *)rdata;
    exe.code = (unsigned char *)code;
    probe(&exe);
    dll("fixed", "img1448-fixed.dll");
    {
        /* The same DLL from another file, its base taken by the first. */
        HMODULE first = GetModuleHandleA("img1448-fixed.dll");
        printf("moved base-taken %s\n", first ? "yes" : "no");
    }
    dll("moved", "img1448-moved.dll");
    dll("aslr", "img1448-aslr.dll");
    version = LoadLibraryA("version.dll");
    if (version) {
        MODULE v = {"version"};
        v.base = (unsigned char *)version;
        layout(&v);
        walk(&v, "loaded");
    }
    printf("done\n");
    return 0;
}
