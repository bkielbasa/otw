/* ADVPACK's CustomDestination when the registry value it reads holds a
 * semicolon, as IE5's App Paths\IEXPLORE.EXE "Path" does ("C:\...\;"),
 * through TranslateInfString (#431). cl /nologo /W3 adv431.c advapi32.lib
 */
#include <windows.h>
#include <stdio.h>

typedef HRESULT(WINAPI *Translate)(LPCSTR, LPCSTR, LPCSTR, LPCSTR, LPSTR, DWORD, DWORD *, void *);

int main(void)
{
    static const char *values[] = { "C:\\otw431\\IE\\;", "C:\\otw431\\IE\\", "C:\\otw431\\IE;", "C:\\otw431\\A;C:\\B", "C:\\otw431\\plain", ";C:\\x", "C:\\otw431\\sp ;", "C:\\Windows\\;", "C:\\Windows", NULL };
    static const char *flags[] = { "5", "0", "1", "21", NULL };
    char inf[MAX_PATH], buf[512];
    HKEY key;
    DWORD needed;
    int i, j;
    Translate translate = (Translate)GetProcAddress(LoadLibraryA("advpack.dll"), "TranslateInfString");
    if (!translate) {
        printf("no TranslateInfString\n");
        return 1;
    }
    GetTempPathA(MAX_PATH, inf);
    lstrcatA(inf, "adv431.inf");
    for (i = 0; values[i]; i++) {
        RegCreateKeyA(HKEY_CURRENT_USER, "Software\\Otw431", &key);
        RegSetValueExA(key, "Path", 0, REG_SZ, (const BYTE *)values[i], lstrlenA(values[i]) + 1);
        RegCloseKey(key);
        for (j = 0; flags[j]; j++) {
            FILE *f = fopen(inf, "wb");
            fprintf(f, "[Version]\r\nSignature=\"$CHICAGO$\"\r\n[Install]\r\nCustomDestination=Dirs\r\n[Dirs]\r\n49000=Dir,%s\r\n"
                       "[Dir]\r\nHKCU,\"Software\\Otw431\",\"Path\",,\"C:\\default\"\r\n[Names]\r\nWhere=\"%%49000%%\\sub\"\r\nBare=\"%%49000%%\"\r\n",
                    flags[j]);
            fclose(f);
            needed = 0;
            memset(buf, 0, sizeof buf);
            printf("value [%s] flags %s: hr=0x%lx", values[i], flags[j], translate(inf, "Install", "Names", "Where", buf, sizeof buf, &needed, NULL));
            printf(" where=[%s]", buf);
            memset(buf, 0, sizeof buf);
            translate(inf, "Install", "Names", "Bare", buf, sizeof buf, &needed, NULL);
            printf(" bare=[%s]\n", buf);
        }
    }
    RegDeleteKeyA(HKEY_CURRENT_USER, "Software\\Otw431");
    DeleteFileA(inf);
    return 0;
}
