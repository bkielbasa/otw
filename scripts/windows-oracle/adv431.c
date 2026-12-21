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
 *
 * Then (#1200) each bit from 0x200 up alone, with flag 1 and with 0x10, a
 * few masks, the same numbers spelt differently, and what RunSetupCommand
 * and LaunchINFSectionEx do with a section whose custom folder fails (its
 * AddReg writes one value without the folder and one with it).
 *
 * `adv431 1222` (#1222): only a [Dirs] line with no flags field and other
 * empty fields, and what RegInstall (the INF in a REGINST resource of a
 * copy of this program), ExecuteCab and LaunchINFSection do with such a
 * section.
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>

typedef HRESULT(WINAPI *Translate)(LPCSTR, LPCSTR, LPCSTR, LPCSTR, LPSTR, DWORD, DWORD *, void *);

static const char *values1178[] = { "C:\\Windows", "C:\\otw1178\\none", "", NULL };
static const DWORD flags1178[] = { 0, 1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100, 3, 5, 6, 9, 0xa, 0xc, 0x11, 0x12, 0x14, 0x18, 0x15, 0x21, 0xffffffff };

static BOOL CALLBACK texts(HWND hwnd, LPARAM pid);

/* #1200: single bits above 0x100 alone and with flag 1 and 0x10, then a
 * few masks. */
static const DWORD flags1200[] = { 0x1ff, 0xfffffe00, 0xfffffffe, 0xfffffffd, 0xffffffef, 0x7fffffff, 0x3ff, 0x7ff };
/* #1200: the same number spelt differently in the INF. */
static const char *spellings1200[] = { "4294967295", "0xffffffff", "0xFFFFFFFF", "-1", "2147483648", "0x80000000", "-2147483648",
                                       "2147483647", "4294967296", "0x100000000", "99999999999", "4294967297", "0x10", "16", "0x12", " 18", "18 ", "-2", "-3", "-17", "+18", "18abc", "abc", "", "0", "4294967313", NULL };

/* The registry value the [Dir] line reads, and the INF with FLAGS written
 * as given; AddReg writes `Plain` (no custom folder) and `Where` (one). */
static void case_inf(char *inf, const char *flags, int value)
{
    HKEY key;
    FILE *f;
    RegCreateKeyA(HKEY_CURRENT_USER, "Software\\Otw1178", &key);
    if (value < 3)
        RegSetValueExA(key, "Path", 0, REG_SZ, (const BYTE *)values1178[value], lstrlenA(values1178[value]) + 1);
    else
        RegDeleteValueA(key, "Path");
    RegCloseKey(key);
    RegDeleteKeyA(HKEY_CURRENT_USER, "Software\\Otw1200");
    GetTempPathA(MAX_PATH, inf);
    lstrcatA(inf, "adv1178.inf");
    f = fopen(inf, "wb");
    /* #1222: NONE is a line with no flags field at all. */
    fprintf(f, "[Version]\r\nSignature=\"$CHICAGO$\"\r\n[Install]\r\nCustomDestination=Dirs\r\nAddReg=Reg\r\n[Dirs]\r\n49000=Dir%s%s\r\n"
               "[Dir]\r\nHKCU,\"Software\\Otw1178\",\"Path\",\"Prompt1178\",\"C:\\default1178\"\r\n"
               "[Names]\r\nWhere=\"%%49000%%\\sub\"\r\n"
               "[Reg]\r\nHKCU,\"Software\\Otw1200\",\"Plain\",,\"x\"\r\nHKCU,\"Software\\Otw1200\",\"Where\",,\"%%49000%%\\sub\"\r\n",
            lstrcmpA(flags, "NONE") ? "," : "", lstrcmpA(flags, "NONE") ? flags : "");
    fclose(f);
}

static void print_value(const char *path, const char *name)
{
    char buf[512];
    DWORD size = sizeof buf - 1, type = 0;
    HKEY key;
    memset(buf, 0, sizeof buf);
    if (RegOpenKeyA(HKEY_CURRENT_USER, path, &key)) {
        printf(" %s=<no key>", name);
        return;
    }
    if (RegQueryValueExA(key, name, NULL, &type, (BYTE *)buf, &size))
        printf(" %s=<none>", name);
    else
        printf(" %s=[%s]", name, buf);
    RegCloseKey(key);
}

typedef HRESULT(WINAPI *RunSetup)(HWND, LPCSTR, LPCSTR, LPCSTR, LPCSTR, HANDLE *, DWORD, LPVOID);
typedef HRESULT(WINAPI *LaunchEx)(HWND, HINSTANCE, LPSTR, INT);
/* ExecuteCab's CABINFOA. */
typedef struct {
    LPSTR cab, inf, section;
    char path[MAX_PATH];
    DWORD flags;
} Cabinfo;
typedef HRESULT(WINAPI *ExecCab)(HWND, Cabinfo *, LPVOID);
typedef HRESULT(WINAPI *RegInst)(HMODULE, LPCSTR, const void *);

/* MODE: "case" TranslateInfString, "run" RunSetupCommand (RSC_FLAG_INF |
 * RSC_FLAG_QUIET | RSC_FLAG_NGCONV), "launch" LaunchINFSectionEx quiet,
 * "loud" RunSetupCommand without RSC_FLAG_QUIET. */
static int child(Translate translate, const char *mode, const char *flags, int value)
{
    char inf[MAX_PATH], buf[512], dir[MAX_PATH];
    DWORD needed = 0;
    HRESULT hr;
    HMODULE adv = GetModuleHandleA("advpack.dll");
    case_inf(inf, flags, value);
    GetTempPathA(MAX_PATH, dir);
    if (!lstrcmpA(mode, "case")) {
        memset(buf, 0, sizeof buf);
        hr = translate(inf, "Install", "Names", "Where", buf, sizeof buf, &needed, NULL);
        printf("hr=0x%lx where=[%s]", hr, buf);
        return 0;
    }
    if (!lstrcmpA(mode, "launch")) {
        LaunchEx launch = (LaunchEx)GetProcAddress(adv, "LaunchINFSectionEx");
        sprintf(buf, "%s,Install,,4,N", inf);
        hr = launch(NULL, NULL, buf, SW_HIDE);
    } else if (!lstrcmpA(mode, "lis1") || !lstrcmpA(mode, "lis4")) {
        /* #1222: LaunchINFSection (not Ex), "file,section,flags". */
        LaunchEx launch = (LaunchEx)GetProcAddress(adv, "LaunchINFSection");
        sprintf(buf, "%s,Install,%c", inf, mode[3]);
        hr = launch(NULL, NULL, buf, SW_HIDE);
    } else if (!lstrcmpA(mode, "cab") || !lstrcmpA(mode, "cab0")) {
        /* #1222: ExecuteCab, no cabinet, ALINF_QUIET (cab) or no flags (cab0). */
        Cabinfo info;
        ExecCab cab = (ExecCab)GetProcAddress(adv, "ExecuteCab");
        memset(&info, 0, sizeof info);
        info.inf = inf;
        info.section = "Install";
        lstrcpyA(info.path, dir);
        info.flags = mode[3] ? 0 : 4;
        hr = cab(NULL, &info, NULL);
    } else if (!lstrcmpA(mode, "reginstall")) {
        /* #1222: RegInstall reads the INF out of the module's REGINST
         * resource: a copy of this program with the INF put in it. */
        char module[MAX_PATH], exe[MAX_PATH], text[2048];
        DWORD got = 0;
        HANDLE file, update;
        HMODULE mod;
        RegInst reginstall = (RegInst)GetProcAddress(adv, "RegInstall");
        GetModuleFileNameA(NULL, exe, MAX_PATH);
        lstrcpyA(module, dir);
        lstrcatA(module, "adv1222mod.exe");
        if (!CopyFileA(exe, module, FALSE)) {
            printf("no copy %lu", GetLastError());
            return 0;
        }
        file = CreateFileA(inf, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        ReadFile(file, text, sizeof text, &got, NULL);
        CloseHandle(file);
        update = BeginUpdateResourceA(module, FALSE);
        if (!update || !UpdateResourceA(update, "REGINST", "REGINST", MAKELANGID(LANG_NEUTRAL, SUBLANG_NEUTRAL), text, got) || !EndUpdateResourceA(update, FALSE)) {
            printf("no resource %lu", GetLastError());
            return 0;
        }
        mod = LoadLibraryExA(module, NULL, DONT_RESOLVE_DLL_REFERENCES);
        if (!mod) {
            printf("no module %lu", GetLastError());
            return 0;
        }
        hr = reginstall(mod, "Install", NULL);
    } else {
        RunSetup run = (RunSetup)GetProcAddress(adv, "RunSetupCommand");
        hr = run(NULL, inf, "Install", dir, "Otw1200", NULL, !lstrcmpA(mode, "loud") ? 1 | 8 : 1 | 4 | 8, NULL);
    }
    printf("hr=0x%lx", hr);
    print_value("Software\\Otw1200", "Plain");
    print_value("Software\\Otw1200", "Where");
    print_value("Software\\Otw1178", "Path");
    return 0;
}

/* Run `adv431 MODE FLAGS VALUE` in a child with the current folder, 20 s,
 * and print what it printed. */
static void run_child(const char *mode, const char *flags, int value)
{
    STARTUPINFOA si = { sizeof si };
    PROCESS_INFORMATION pi;
    HANDLE rd, wr;
    SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
    DWORD got = 0;
    char exe[MAX_PATH], cmd[2 * MAX_PATH], buf[600];
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    CreatePipe(&rd, &wr, &sa, 0);
    SetHandleInformation(rd, HANDLE_FLAG_INHERIT, 0);
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = wr;
    si.hStdError = wr;
    sprintf(cmd, "\"%s\" %s \"%s\" %d", exe, mode, flags, value);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("no child %lu\n", GetLastError());
        return;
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
    static const char *modes[] = { "run", "launch", "loud", NULL };
    static const DWORD install1200[] = { 0, 2, 0x11, 0x200, 0xffffffff };
    char cwd[MAX_PATH], text[32];
    int f, v, b, m;
    GetTempPathA(MAX_PATH, cwd);
    lstrcatA(cwd, "otw1178cwd");
    CreateDirectoryA(cwd, NULL);
    SetCurrentDirectoryA(cwd);
    GetCurrentDirectoryA(MAX_PATH, cwd);
    printf("#1178 cwd=[%s]\n", cwd);
    for (f = 0; f < (int)(sizeof flags1178 / sizeof *flags1178); f++)
        for (v = 0; v < 4; v++) {
            sprintf(text, "%lu", flags1178[f]);
            printf("flags 0x%lx %s: ", flags1178[f], names[v]);
            run_child("case", text, v);
        }
    /* #1200: each bit from 0x200 up alone, with flag 1 and with 0x10. */
    printf("#1200 bits\n");
    for (b = 9; b < 32; b++)
        for (m = 0; m < 3; m++) {
            DWORD flags = (1ul << b) | (m == 1 ? 1 : m == 2 ? 0x10 : 0);
            for (v = 0; v < 4; v++) {
                sprintf(text, "%lu", flags);
                printf("flags 0x%lx %s: ", flags, names[v]);
                run_child("case", text, v);
            }
        }
    for (f = 0; f < (int)(sizeof flags1200 / sizeof *flags1200); f++)
        for (v = 0; v < 4; v++) {
            sprintf(text, "%lu", flags1200[f]);
            printf("flags 0x%lx %s: ", flags1200[f], names[v]);
            run_child("case", text, v);
        }
    /* The bits up to 0x100 change answers together (0x1ff, 0xffffffef):
     * every one of their 512 combinations. */
    printf("#1200 low\n");
    for (f = 0; f < 0x200; f++)
        for (v = 0; v < 4; v++) {
            sprintf(text, "%d", f);
            printf("flags 0x%x %s: ", f, names[v]);
            run_child("case", text, v);
        }
    printf("#1200 spellings\n");
    for (f = 0; spellings1200[f]; f++)
        for (v = 0; v < 4; v++) {
            printf("spelling [%s] %s: ", spellings1200[f], names[v]);
            run_child("case", spellings1200[f], v);
        }
    /* #1200: a section that installs (AddReg) with a custom folder that fails. */
    printf("#1200 install\n");
    for (m = 0; modes[m]; m++)
        for (f = 0; f < (int)(sizeof install1200 / sizeof *install1200); f++)
            for (v = 0; v < 4; v++) {
                sprintf(text, "%lu", install1200[f]);
                printf("%s flags 0x%lx %s: ", modes[m], install1200[f], names[v]);
                run_child(modes[m], text, v);
            }
    RegDeleteKeyA(HKEY_CURRENT_USER, "Software\\Otw1178");
    RegDeleteKeyA(HKEY_CURRENT_USER, "Software\\Otw1200");
}

/* #1222: a line with no flags field (NONE), other empty-ish fields, and
 * what RegInstall, ExecuteCab and LaunchINFSection do with a section
 * whose custom folder fails. */
static void cases1222(void)
{
    static const char *names[] = { "there", "missing", "empty", "novalue" };
    static const char *spellings[] = { "NONE", "", " ", ",", ",5", "1", NULL };
    static const char *modes[] = { "reginstall", "cab", "lis4", "lis1", "cab0", NULL };
    static const char *flags[] = { "0", "2", "17", "512", "4294967295", "NONE", NULL };
    char cwd[MAX_PATH];
    int f, v, m;
    GetTempPathA(MAX_PATH, cwd);
    lstrcatA(cwd, "otw1178cwd");
    CreateDirectoryA(cwd, NULL);
    SetCurrentDirectoryA(cwd);
    GetCurrentDirectoryA(MAX_PATH, cwd);
    printf("#1222 cwd=[%s]\n", cwd);
    printf("#1222 spellings\n");
    for (f = 0; spellings[f]; f++)
        for (v = 0; v < 4; v++) {
            printf("spelling [%s] %s: ", spellings[f], names[v]);
            run_child("case", spellings[f], v);
        }
    printf("#1222 install\n");
    for (m = 0; modes[m]; m++)
        for (f = 0; flags[f]; f++)
            for (v = 0; v < 4; v++) {
                printf("%s flags %s %s: ", modes[m], flags[f], names[v]);
                run_child(modes[m], flags[f], v);
            }
    RegDeleteKeyA(HKEY_CURRENT_USER, "Software\\Otw1178");
    RegDeleteKeyA(HKEY_CURRENT_USER, "Software\\Otw1200");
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
        return child(translate, argv[1], argv[2], atoi(argv[3]));
    /* `adv431 1222`: only the #1222 round. */
    if (argc == 2 && !lstrcmpA(argv[1], "1222")) {
        cases1222();
        return 0;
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
    cases1178();
    return 0;
}
