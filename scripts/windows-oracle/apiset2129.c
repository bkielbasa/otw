/* apiset2129: which DLL each API set name of this Windows resolves to
 * (#2129), as its loader resolves it: the process's API set map (the PEB's
 * ApiSetMap, schema version 6 of Windows 10 and later), each set's default
 * host and the hosts it gives particular importers. Then a check through
 * the loader itself: each set whose default host is uxtheme, comctl32 or
 * gdiplus loaded (without running anything of it) and its file named.
 *
 * Prints `set NAME -> HOST [IMPORTER=HOST ...]`, one per set, then
 * `loaded NAME -> FILE`.
 *
 * Build: cl /nologo /W3 apiset2129.c
 */
#include <windows.h>
#include <stdio.h>
#include <wchar.h>

typedef struct { ULONG Version, Size, Flags, Count, EntryOffset, HashOffset, HashFactor; } MAP;
typedef struct { ULONG Flags, NameOffset, NameLength, HashedLength, ValueOffset, ValueCount; } ENTRY;
typedef struct { ULONG Flags, NameOffset, NameLength, ValueOffset, ValueLength; } VALUE;

static void put(const char *map, ULONG offset, ULONG length) {
    printf("%.*ls", (int)(length / 2), (const wchar_t *)(map + offset));
}

int main(void) {
    const char *peb;
    const char *map;
    const MAP *header;
    ULONG i, j;
#ifdef _WIN64
    peb = (const char *)__readgsqword(0x60);
    map = *(const char *const *)(peb + 0x68);
#else
    peb = (const char *)__readfsdword(0x30);
    map = *(const char *const *)(peb + 0x38);
#endif
    header = (const MAP *)map;
    printf("apiset2129 %s schema %lu count %lu\n", sizeof(void *) == 8 ? "x64" : "x86", header->Version, header->Count);
    if (header->Version != 6) return 1;
    for (i = 0; i < header->Count; i++) {
        const ENTRY *entry = (const ENTRY *)(map + header->EntryOffset) + i;
        const VALUE *values = (const VALUE *)(map + entry->ValueOffset);
        printf("set ");
        put(map, entry->NameOffset, entry->NameLength);
        printf(" ->");
        for (j = 0; j < entry->ValueCount; j++) {
            printf(" ");
            if (values[j].NameLength) {
                put(map, values[j].NameOffset, values[j].NameLength);
                printf("=");
            }
            if (values[j].ValueLength) put(map, values[j].ValueOffset, values[j].ValueLength);
            else printf("(none)");
        }
        printf("\n");
    }
    for (i = 0; i < header->Count; i++) {
        const ENTRY *entry = (const ENTRY *)(map + header->EntryOffset) + i;
        const VALUE *values = (const VALUE *)(map + entry->ValueOffset);
        wchar_t name[256], host[64];
        HMODULE module;
        if (!entry->ValueCount || entry->NameLength / 2 > 240 || values[0].ValueLength / 2 > 60) continue;
        swprintf(host, 64, L"%.*ls", (int)(values[0].ValueLength / 2), (const wchar_t *)(map + values[0].ValueOffset));
        if (_wcsicmp(host, L"uxtheme.dll") && _wcsicmp(host, L"comctl32.dll") && _wcsicmp(host, L"gdiplus.dll")) continue;
        swprintf(name, 256, L"%.*ls.dll", (int)(entry->NameLength / 2), (const wchar_t *)(map + entry->NameOffset));
        module = LoadLibraryExW(name, NULL, DONT_RESOLVE_DLL_REFERENCES);
        if (module) {
            wchar_t file[MAX_PATH] = L"";
            GetModuleFileNameW(module, file, MAX_PATH);
            printf("loaded %ls -> %ls\n", name, wcsrchr(file, L'\\') ? wcsrchr(file, L'\\') + 1 : file);
        } else {
            printf("loaded %ls -> error %lu\n", name, GetLastError());
        }
    }
    /* Which part of the name counts: the same set with other versions. */
    {
        const wchar_t *tries[] = {
            L"ext-ms-win-uxtheme-themes-l1-1-0.dll", L"ext-ms-win-uxtheme-themes-l1-1-3.dll",
            L"ext-ms-win-uxtheme-themes-l1-1-9.dll", L"ext-ms-win-uxtheme-themes-l1-2-0.dll",
            L"ext-ms-win-uxtheme-themes-l2-1-0.dll", L"EXT-MS-WIN-UXTHEME-THEMES-L1-1-0.DLL",
            L"ext-ms-win-uxtheme-themes-l1-1-0", L"ext-ms-win-uxtheme-themes.dll",
            L"ext-ms-win-shell-comctl32-init-l1-1-0.dll", L"ext-ms-win-gdi-gdiplus-l1-1-7.dll",
        };
        for (i = 0; i < sizeof tries / sizeof *tries; i++) {
            HMODULE module = LoadLibraryExW(tries[i], NULL, DONT_RESOLVE_DLL_REFERENCES);
            wchar_t file[MAX_PATH] = L"";
            if (module) GetModuleFileNameW(module, file, MAX_PATH);
            printf("try %ls -> %ls (error %lu)\n", tries[i], module ? (wcsrchr(file, L'\\') ? wcsrchr(file, L'\\') + 1 : file) : L"none",
                   module ? 0 : GetLastError());
        }
    }
    return 0;
}
