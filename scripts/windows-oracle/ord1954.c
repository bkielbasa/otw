/* SHELL32's exports by ordinal 186-196 (#1954): Sublime Text 4 imports
 * SHELL32 ordinal 190. For each ordinal: the name exported with it, if
 * any, and whether GetProcAddress of the ordinal gives the same address
 * as GetProcAddress of the names around it.
 *
 * Prints:
 * - ord-base N: the export directory's ordinal base.
 * - ord-N name=NAME | ord-N noname found=0|1: the named export with
 *   ordinal N, or that there is none (and whether the ordinal resolves).
 * - ord-N same-as-NAME=0|1: GetProcAddress(N) == GetProcAddress(NAME).
 */
#include <windows.h>
#include <stdio.h>

int main(void)
{
    static const char *names[] = {"ILCreateFromPathA", "ILCreateFromPathW", "ILCreateFromPath", "SHUpdateImageA", "SHUpdateImageW", "SHFree", "SHAlloc"};
    HMODULE shell = LoadLibraryW(L"shell32.dll");
    BYTE *base = (BYTE *)shell;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + ((IMAGE_DOS_HEADER *)base)->e_lfanew);
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT];
    IMAGE_EXPORT_DIRECTORY *ex = (IMAGE_EXPORT_DIRECTORY *)(base + dir.VirtualAddress);
    DWORD *exported = (DWORD *)(base + ex->AddressOfNames);
    WORD *ords = (WORD *)(base + ex->AddressOfNameOrdinals);
    DWORD i, want;
    size_t k;
    printf("ord-base %lu\n", ex->Base);
    for (want = 186; want <= 196; want++) {
        FARPROC at = GetProcAddress(shell, (LPCSTR)(ULONG_PTR)want);
        int found = 0;
        for (i = 0; i < ex->NumberOfNames; i++) {
            if (ords[i] + ex->Base == want) {
                printf("ord-%lu name=%s\n", want, (char *)(base + exported[i]));
                found = 1;
            }
        }
        if (!found)
            printf("ord-%lu noname found=%d\n", want, at != NULL);
        for (k = 0; k < sizeof names / sizeof names[0]; k++) {
            FARPROC named = GetProcAddress(shell, names[k]);
            if (at && named == at)
                printf("ord-%lu same-as-%s=1\n", want, names[k]);
        }
    }
    return 0;
}
