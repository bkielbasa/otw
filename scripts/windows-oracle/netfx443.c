/* What Windows answers to the calls a .NET Framework 4.8 WinForms program
 * made through OTW (#443):
 *   - RtlLookupFunctionEntry inside a piece of a function moved away from
 *     it (a .pdata entry whose UnwindData has bit 0 set): which entry it
 *     gives, in clr.dll and in ntdll.dll;
 *   - VerLanguageNameW's names;
 *   - CryptGetDefaultProviderW's providers;
 *   - BCryptGetFipsAlgorithmMode.
 * cl netfx443.c version.lib advapi32.lib bcrypt.lib
 */
#include <windows.h>
#include <bcrypt.h>
#include <stdio.h>

static void lookups(const wchar_t *path) {
    HMODULE module = LoadLibraryExW(path, NULL, DONT_RESOLVE_DLL_REFERENCES);
    if (!module) {
        printf("lookup %ls: not loaded (%lu)\n", path, GetLastError());
        return;
    }
    BYTE *base = (BYTE *)module;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXCEPTION];
    RUNTIME_FUNCTION *table = (RUNTIME_FUNCTION *)(base + dir.VirtualAddress);
    DWORD count = dir.Size / sizeof(RUNTIME_FUNCTION), pieces = 0, primary = 0, itself = 0, other = 0;
    for (DWORD i = 0; i < count; i++) {
        if (!(table[i].UnwindData & 1)) continue;
        pieces++;
        DWORD64 image = 0;
        RUNTIME_FUNCTION *found = RtlLookupFunctionEntry((DWORD64)(base + table[i].BeginAddress), &image, NULL);
        RUNTIME_FUNCTION *target = (RUNTIME_FUNCTION *)(base + (table[i].UnwindData & ~1u));
        if (found == target) primary++;
        else if (found == &table[i]) itself++;
        else other++;
        if (pieces <= 3)
            printf("lookup %ls: piece %08lx-%08lx -> entry %08lx-%08lx unwind %08lx (given %s)\n", path, table[i].BeginAddress,
                   table[i].EndAddress, found ? found->BeginAddress : 0, found ? found->EndAddress : 0, found ? found->UnwindData : 0,
                   found == target ? "the function's entry" : found == &table[i] ? "the piece's own entry" : "another");
    }
    printf("lookup %ls: %lu entries, %lu pieces; the function's entry %lu, the piece's own %lu, other %lu\n", path, count, pieces,
           primary, itself, other);
}

/* A table of generated code (RtlAddFunctionTable) with a piece: entry 1
 * at 0x200-0x240 names entry 0 (0x100-0x180) as its function. */
static void added_table(void) {
    BYTE *base = VirtualAlloc(NULL, 0x10000, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
    RUNTIME_FUNCTION *table = (RUNTIME_FUNCTION *)(base + 0x1000);
    /* UNWIND_INFO at 0x2000: version 1, a 4-byte prolog, sub rsp, 0x28. */
    BYTE info[] = {0x01, 0x04, 0x01, 0x00, 0x04, 0x42, 0x00, 0x00};
    memcpy(base + 0x2000, info, sizeof info);
    table[0].BeginAddress = 0x100; table[0].EndAddress = 0x180; table[0].UnwindData = 0x2000;
    table[1].BeginAddress = 0x200; table[1].EndAddress = 0x240; table[1].UnwindData = 0x1000 | 1;
    if (!RtlAddFunctionTable(table, 2, (DWORD64)base)) {
        printf("added: RtlAddFunctionTable failed\n");
        return;
    }
    DWORD64 image = 0;
    RUNTIME_FUNCTION *found = RtlLookupFunctionEntry((DWORD64)(base + 0x220), &image, NULL);
    printf("added: piece 0x200-0x240 -> %s (begin %lx, base %s)\n",
           found == &table[0] ? "the function's entry" : found == &table[1] ? "the piece's own entry" : found ? "another" : "none",
           found ? found->BeginAddress : 0, image == (DWORD64)base ? "the table's" : "other");
    /* Unwound from the piece: the function's whole frame. */
    CONTEXT context = {0};
    BYTE *stack = base + 0x8000;
    *(DWORD64 *)(stack + 0x28) = 0x12345678;
    context.Rip = (DWORD64)(base + 0x202);
    context.Rsp = (DWORD64)stack;
    PVOID data = NULL;
    DWORD64 frame = 0;
    RtlVirtualUnwind(UNW_FLAG_NHANDLER, (DWORD64)base, context.Rip, &table[1], &context, &data, &frame, NULL);
    printf("added: unwound from the piece's entry at +2: rip %llx rsp +%llx frame +%llx\n", context.Rip,
           context.Rsp - (DWORD64)stack, frame - (DWORD64)stack);
    RtlDeleteFunctionTable(table);
}

int main(void) {
    added_table();
    lookups(L"C:\\Windows\\Microsoft.NET\\Framework64\\v4.0.30319\\clr.dll");
    lookups(L"ntdll.dll");
    lookups(L"kernelbase.dll");

    static const WORD langs[] = {0x0000, 0x0400, 0x007F, 0x0401, 0x0404, 0x0405, 0x0406, 0x0407, 0x0408, 0x0409, 0x040B,
                                 0x040C, 0x040D, 0x040E, 0x0410, 0x0411, 0x0412, 0x0413, 0x0414, 0x0415, 0x0416, 0x0419,
                                 0x041D, 0x041F, 0x0804, 0x0809, 0x0816, 0x0C0A, 0x1234};
    for (int i = 0; i < sizeof langs / sizeof *langs; i++) {
        wchar_t name[128] = {0};
        DWORD n = VerLanguageNameW(langs[i], name, 128);
        DWORD none = VerLanguageNameW(langs[i], NULL, 0);
        char utf8[256] = {0};
        WideCharToMultiByte(CP_UTF8, 0, name, -1, utf8, sizeof utf8, NULL, NULL);
        printf("lang %04x %lu %lu %s\n", langs[i], n, none, utf8);
    }
    wchar_t shortbuf[8] = {0};
    DWORD cut = VerLanguageNameW(0x0409, shortbuf, 8);
    printf("lang cut 8: %lu \"%ls\"\n", cut, shortbuf);

    static const DWORD types[] = {1, 3, 12, 13, 24, 99};
    for (int i = 0; i < sizeof types / sizeof *types; i++) {
        DWORD size = 0;
        BOOL sized = CryptGetDefaultProviderW(types[i], NULL, CRYPT_MACHINE_DEFAULT, NULL, &size);
        DWORD sized_error = sized ? 0 : GetLastError();
        wchar_t name[256] = {0};
        DWORD room = sizeof name;
        BOOL got = CryptGetDefaultProviderW(types[i], NULL, CRYPT_MACHINE_DEFAULT, name, &room);
        printf("prov %lu sized %d %08lx size %lu got %d %08lx room %lu %ls\n", types[i], sized, sized_error, size, got,
               got ? 0 : GetLastError(), room, name);
    }
    DWORD tiny = 10;
    wchar_t buffer[8];
    BOOL short_ok = CryptGetDefaultProviderW(1, NULL, CRYPT_MACHINE_DEFAULT, buffer, &tiny);
    printf("prov small %d %lu size %lu\n", short_ok, short_ok ? 0 : GetLastError(), tiny);

    BOOLEAN fips = 0xAA;
    NTSTATUS status = BCryptGetFipsAlgorithmMode(&fips);
    printf("fips %08lx %d\n", status, fips);
    return 0;
}
