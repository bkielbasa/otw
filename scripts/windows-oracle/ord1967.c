/* Which function each export ordinal of WS2_32 and WSOCK32 is (#1967):
 * libcurl in OBS Studio imports WS2_32 by ordinal, and ordinal 10 there
 * was taken for WSOCK32's inet_addr.
 *
 * Prints `DLL ORDINAL NAME` for every named export of each (as its
 * export table has it), and `DLL ORDINAL -` for the unnamed ones.
 *
 *   cl /nologo /W3 /MT ord1967.c
 */
#include <windows.h>
#include <stdio.h>

static void exports(const char *dll)
{
    HMODULE m = LoadLibraryA(dll);
    IMAGE_DOS_HEADER *dos;
    IMAGE_NT_HEADERS *nt;
    IMAGE_EXPORT_DIRECTORY *exp;
    DWORD *names, *functions, i, j;
    WORD *ords;
    if (!m) {
        printf("%s load-failed %lu\n", dll, GetLastError());
        return;
    }
    dos = (IMAGE_DOS_HEADER *)m;
    nt = (IMAGE_NT_HEADERS *)((char *)m + dos->e_lfanew);
    exp = (IMAGE_EXPORT_DIRECTORY *)((char *)m + nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT].VirtualAddress);
    names = (DWORD *)((char *)m + exp->AddressOfNames);
    ords = (WORD *)((char *)m + exp->AddressOfNameOrdinals);
    functions = (DWORD *)((char *)m + exp->AddressOfFunctions);
    for (i = 0; i < exp->NumberOfFunctions; i++) {
        const char *name = "-";
        if (!functions[i])
            continue;
        for (j = 0; j < exp->NumberOfNames; j++) {
            if (ords[j] == i) {
                name = (const char *)m + names[j];
                break;
            }
        }
        printf("%s %lu %s\n", dll, exp->Base + i, name);
    }
}

int main(void)
{
    exports("ws2_32.dll");
    exports("wsock32.dll");
    return 0;
}
