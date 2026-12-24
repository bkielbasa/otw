/* SHSetValueW and SHDeleteValueW (#1849; SumatraPDF's installer writes
 * its uninstall entry and file associations with them): a subkey that is
 * not there, a NULL or empty subkey, types other than REG_SZ, a NULL
 * value name, and what is read back with RegGetValueW.
 *
 *   cl /nologo /W3 /MT shval1849.c shlwapi.lib advapi32.lib
 */
#include <windows.h>
#include <shlwapi.h>
#include <stdio.h>

#define BASE L"Software\\OTW-shval1849"

static void show(const char *label, LONG status, const wchar_t *subkey, const wchar_t *value) {
    BYTE data[64] = {0};
    DWORD type = 0, size = sizeof data;
    LONG got = RegGetValueW(HKEY_CURRENT_USER, subkey, value, RRF_RT_ANY | RRF_NOEXPAND, &type, data, &size);
    printf("%s: status=%ld read=%ld type=%lu size=%lu", label, status, got, type, size);
    if (got == 0) {
        DWORD i;
        printf(" data=");
        for (i = 0; i < size && i < 16; i++) printf("%02x", data[i]);
    }
    printf("\n");
}

int main(void) {
    DWORD dword = 0x12345678;
    const wchar_t *text = L"hi";
    HKEY key;
    LONG s;
    printf("pointer=%d\n", (int)sizeof(void *));
    SHDeleteKeyW(HKEY_CURRENT_USER, BASE);

    s = SHSetValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"sz", REG_SZ, text, 6);
    show("missing-subkeys-sz", s, BASE L"\\A\\B", L"sz");
    s = SHSetValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"dw", REG_DWORD, &dword, 4);
    show("dword", s, BASE L"\\A\\B", L"dw");
    s = SHSetValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"bin", REG_BINARY, &dword, 3);
    show("binary", s, BASE L"\\A\\B", L"bin");
    s = SHSetValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", NULL, REG_SZ, text, 6);
    show("null-name", s, BASE L"\\A\\B", NULL);
    s = SHSetValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"nodata", REG_SZ, NULL, 0);
    show("null-data", s, BASE L"\\A\\B", L"nodata");
    s = SHSetValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"sz", REG_SZ, L"again", 12);
    show("overwrite", s, BASE L"\\A\\B", L"sz");
    RegOpenKeyExW(HKEY_CURRENT_USER, BASE, 0, KEY_ALL_ACCESS, &key);
    s = SHSetValueW(key, NULL, L"top", REG_DWORD, &dword, 4);
    show("null-subkey", s, BASE, L"top");
    s = SHSetValueW(key, L"", L"top2", REG_DWORD, &dword, 4);
    show("empty-subkey", s, BASE, L"top2");
    RegCloseKey(key);

    s = SHDeleteValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"dw");
    show("delete", s, BASE L"\\A\\B", L"dw");
    s = SHDeleteValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"dw");
    printf("delete-again: status=%ld\n", s);
    s = SHDeleteValueW(HKEY_CURRENT_USER, BASE L"\\Nope", L"dw");
    printf("delete-missing-subkey: status=%ld\n", s);
    {
        HKEY probe;
        LONG open = RegOpenKeyExW(HKEY_CURRENT_USER, BASE L"\\Nope", 0, KEY_READ, &probe);
        printf("missing-subkey-made: %d\n", open == 0);
        if (open == 0) RegCloseKey(probe);
    }
    s = SHDeleteValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", NULL);
    show("delete-null-name", s, BASE L"\\A\\B", NULL);
    s = SHDeleteValueW(HKEY_CURRENT_USER, BASE L"\\A\\B", L"sz");
    {
        HKEY probe;
        LONG open = RegOpenKeyExW(HKEY_CURRENT_USER, BASE L"\\A\\B", 0, KEY_READ, &probe);
        printf("delete-last: status=%ld key-stays=%d\n", s, open == 0);
        if (open == 0) RegCloseKey(probe);
    }
    SHDeleteKeyW(HKEY_CURRENT_USER, BASE);
    return 0;
}
