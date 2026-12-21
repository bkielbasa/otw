/* ADVPACK's CustomDestination when the registry value it reads holds a
 * semicolon, as IE5's App Paths\IEXPLORE.EXE "Path" does ("C:\...\;"),
 * through TranslateInfString (#431). cl /nologo /W3 adv431.c advapi32.lib user32.lib
 *
 * Then (#1178) each flag bit of `49000=Dir,FLAGS` alone and in pairs, for a
 * registry folder that is there, one that is not, an empty value and no
 * value; every field of the [Dir] line is told apart. Each case runs in a
 * child process (`adv431 case FLAGS VALUE`) with the current folder set to
 * %TEMP%\otw1178cwd, killed after 20 s, the titles and texts of the
 * windows it had open printed (a flag could ask for a folder).
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>

typedef HRESULT(WINAPI *Translate)(LPCSTR, LPCSTR, LPCSTR, LPCSTR, LPSTR, DWORD, DWORD *, void *);

static const char *values1178[] = { "C:\\Windows", "C:\\otw1178\\none", "", NULL };
static const DWORD flags1178[] = { 0, 1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100, 3, 5, 6, 9, 0xa, 0xc, 0x11, 0x12, 0x14, 0x18, 0x15, 0x21, 0xffffffff };

static int child(Translate translate, DWORD flags, int value)
{
    char inf[MAX_PATH], buf[512];
    HKEY key;
    DWORD needed = 0;
    HRESULT hr;
    FILE *f;
    RegCreateKeyA(HKEY_CURRENT_USER, "Software\\Otw1178", &key);
    if (value < 3)
        RegSetValueExA(key, "Path", 0, REG_SZ, (const BYTE *)values1178[value], lstrlenA(values1178[value]) + 1);
    else
        RegDeleteValueA(key, "Path");
    RegCloseKey(key);
    GetTempPathA(MAX_PATH, inf);
    lstrcatA(inf, "adv1178.inf");
    f = fopen(inf, "wb");
    fprintf(f, "[Version]\r\nSignature=\"$CHICAGO$\"\r\n[Install]\r\nCustomDestination=Dirs\r\n[Dirs]\r\n49000=Dir,%lu\r\n"
               "[Dir]\r\nHKCU,\"Software\\Otw1178\",\"Path\",\"Prompt1178\",\"C:\\default1178\"\r\n"
               "[Names]\r\nWhere=\"%%49000%%\\sub\"\r\n", flags);
    fclose(f);
    memset(buf, 0, sizeof buf);
    hr = translate(inf, "Install", "Names", "Where", buf, sizeof buf, &needed, NULL);
    printf("hr=0x%lx where=[%s]", hr, buf);
    return 0;
}

static BOOL CALLBACK texts(HWND hwnd, LPARAM pid)
{
    char text[256];
    DWORD owner = 0;
    GetWindowThreadProcessId(hwnd, &owner);
    if (pid && owner != (DWORD)pid)
        return TRUE;
    text[0] = 0;
    GetWindowTextA(hwnd, text, sizeof text);
    if (text[0])
        printf(" window=[%s]", text);
    if (pid)
        EnumChildWindows(hwnd, texts, 0);
    return TRUE;
}

static void cases1178(void)
{
    static const char *names[] = { "there", "missing", "empty", "novalue" };
    char exe[MAX_PATH], cmd[2 * MAX_PATH], cwd[MAX_PATH], buf[600];
    int f, v;
    GetTempPathA(MAX_PATH, cwd);
    lstrcatA(cwd, "otw1178cwd");
    CreateDirectoryA(cwd, NULL);
    SetCurrentDirectoryA(cwd);
    GetCurrentDirectoryA(MAX_PATH, cwd);
    printf("#1178 cwd=[%s]\n", cwd);
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    for (f = 0; f < (int)(sizeof flags1178 / sizeof *flags1178); f++)
        for (v = 0; v < 4; v++) {
            STARTUPINFOA si = { sizeof si };
            PROCESS_INFORMATION pi;
            HANDLE rd, wr;
            SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
            DWORD got = 0;
            CreatePipe(&rd, &wr, &sa, 0);
            SetHandleInformation(rd, HANDLE_FLAG_INHERIT, 0);
            si.dwFlags = STARTF_USESTDHANDLES;
            si.hStdOutput = wr;
            si.hStdError = wr;
            sprintf(cmd, "\"%s\" case %lx %d", exe, flags1178[f], v);
            printf("flags 0x%lx %s: ", flags1178[f], names[v]);
            if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
                printf("no child %lu\n", GetLastError());
                continue;
            }
            CloseHandle(wr);
            if (WaitForSingleObject(pi.hProcess, 20000) != WAIT_OBJECT_0) {
                printf("timeout");
                EnumWindows(texts, (LPARAM)pi.dwProcessId);
                TerminateProcess(pi.hProcess, 1);
                printf(" ");
            }
            memset(buf, 0, sizeof buf);
            ReadFile(rd, buf, sizeof buf - 1, &got, NULL);
            CloseHandle(rd);
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            printf("%s\n", buf);
        }
    RegDeleteKeyA(HKEY_CURRENT_USER, "Software\\Otw1178");
}

int main(int argc, char **argv)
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
    if (argc == 4)
        return child(translate, strtoul(argv[2], NULL, 16), atoi(argv[3]));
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
    cases1178();
    return 0;
}
