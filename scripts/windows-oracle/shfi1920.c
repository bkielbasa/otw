/* What SHGetFileInfoW answers a file manager's list (#1920, #1921): for a
 * folder, an .exe, a .dll, a .txt, a .map, an extension nobody registered
 * and a name with no extension, on real files and by name alone
 * (SHGFI_USEFILEATTRIBUTES), with the flags WinSCP 6.7.2's panels pass:
 * the return value (which system image list, or 1), iIcon, dwAttributes,
 * the display and type names; which handle SHGFI_SYSICONIMAGELIST and
 * SHGetImageList give; the stock icons' system indexes.
 *
 *   cl /nologo /W3 shfi1920.c shell32.lib comctl32.lib ole32.lib user32.lib advapi32.lib shlwapi.lib uuid.lib
 *   shfi1920.exe > shfi1920.txt
 *
 * Rounds of later issues by an argument: icons1991, icons2016, icons2037,
 * names2067 (the names a file is shown by, #2067).
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <commctrl.h>
#include <commoncontrols.h>
#include <shlwapi.h>
#include <stdio.h>
#include <string.h>

#define SMALL_LIST (SHGFI_SYSICONINDEX | SHGFI_SMALLICON)

static DWORD_PTR small_list, large_list;
/* Round 2037 prints the return value in hex too (a program type word). */
static int show_return;

static void text(const char *label, const WCHAR *s) {
    printf(" %s=\"", label);
    for (; *s; s++) {
        if (*s >= 0x20 && *s < 0x7F)
            putchar((char)*s);
        else
            printf("\\u%04X", *s);
    }
    putchar('"');
}

static void ask(const char *what, const WCHAR *path, DWORD attributes, UINT flags) {
    SHFILEINFOW info;
    memset(&info, 0xCC, sizeof info);
    info.hIcon = (HICON)(INT_PTR)-1;
    DWORD_PTR ret = SHGetFileInfoW(path, attributes, &info, sizeof info, flags);
    if (show_return)
        printf("%s attrs=%04lx flags=%04x return=%08Ix ret=", what, attributes, flags, ret);
    else
        printf("%s attrs=%04lx flags=%04x ret=", what, attributes, flags);
    if (ret == small_list)
        printf("small-list");
    else if (ret == large_list)
        printf("large-list");
    else
        printf("%Iu", ret);
    printf(" iIcon=%d dwAttributes=%08lx hIcon=%s", info.iIcon, info.dwAttributes,
           info.hIcon == (HICON)(INT_PTR)-1 ? "untouched" : info.hIcon ? "icon" : "null");
    if (info.szDisplayName[0] == 0xCCCC)
        printf(" display=untouched");
    else
        text("display", info.szDisplayName);
    if (info.szTypeName[0] == 0xCCCC)
        printf(" type=untouched");
    else
        text("type", info.szTypeName);
    printf("\n");
    if (info.hIcon && info.hIcon != (HICON)(INT_PTR)-1)
        DestroyIcon(info.hIcon);
}

/* Round 1991 (`shfi1920.exe icons1991`): the icons a file brings to the
 * system image lists. Copies of cmd.exe (icon resources) and of this
 * probe (none), asked twice and in both sizes; kinds registered under
 * HKCU\Software\Classes whose DefaultIcon is "%1", "FILE,0", "FILE",
 * "\"FILE\",0", "FILE,1", a missing file, REG_EXPAND_SZ and an
 * iconless program; the small list's count after each. */
static void count(const char *what) {
    printf("  count after %s: %d\n", what, ImageList_GetImageCount((HIMAGELIST)small_list));
}

static void kind(const WCHAR *ext, const WCHAR *prog, DWORD type, const WCHAR *icon) {
    WCHAR key[MAX_PATH];
    wsprintfW(key, L"Software\\Classes\\%s", ext);
    RegSetKeyValueW(HKEY_CURRENT_USER, key, NULL, REG_SZ, prog, (lstrlenW(prog) + 1) * 2);
    wsprintfW(key, L"Software\\Classes\\%s\\DefaultIcon", prog);
    RegSetKeyValueW(HKEY_CURRENT_USER, key, NULL, type, icon, (lstrlenW(icon) + 1) * 2);
}

static void unkind(const WCHAR *ext, const WCHAR *prog) {
    WCHAR key[MAX_PATH];
    wsprintfW(key, L"Software\\Classes\\%s", ext);
    RegDeleteTreeW(HKEY_CURRENT_USER, key);
    wsprintfW(key, L"Software\\Classes\\%s", prog);
    RegDeleteTreeW(HKEY_CURRENT_USER, key);
}

static void icons1991(void) {
    WCHAR dir[MAX_PATH], path[MAX_PATH], cmd[MAX_PATH], self[MAX_PATH], icon[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    lstrcatW(dir, L"p1991");
    CreateDirectoryW(dir, NULL);
    GetSystemDirectoryW(cmd, MAX_PATH);
    lstrcatW(cmd, L"\\cmd.exe");
    GetModuleFileNameW(NULL, self, MAX_PATH);
    static const WCHAR *copies[] = {L"b.exe", L"c.exe", L"d.zz1", L"B2.EXE"};
    for (int i = 0; i < 4; i++) {
        wsprintfW(path, L"%s\\%s", dir, copies[i]);
        CopyFileW(cmd, path, FALSE);
    }
    wsprintfW(path, L"%s\\noicon.exe", dir);
    CopyFileW(self, path, FALSE);
    wsprintfW(path, L"%s\\x.zz1", dir);
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD n;
    WriteFile(h, "x", 1, &n, NULL);
    CloseHandle(h);
    for (int i = 2; i <= 9; i++) {
        wsprintfW(path, L"%s\\x.zz%d", dir, i);
        h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
        WriteFile(h, "x", 1, &n, NULL);
        CloseHandle(h);
    }
    kind(L".zz1", L"otw1991.one", REG_SZ, L"%1");
    wsprintfW(icon, L"%s\\b.exe,0", dir);
    kind(L".zz2", L"otw1991.two", REG_SZ, icon);
    wsprintfW(icon, L"%s\\b.exe", dir);
    kind(L".zz3", L"otw1991.three", REG_SZ, icon);
    wsprintfW(icon, L"\"%s\\b.exe\",0", dir);
    kind(L".zz4", L"otw1991.four", REG_SZ, icon);
    wsprintfW(icon, L"%s\\b.exe,1", dir);
    kind(L".zz5", L"otw1991.five", REG_SZ, icon);
    wsprintfW(icon, L"%s\\missing.exe,0", dir);
    kind(L".zz6", L"otw1991.six", REG_SZ, icon);
    kind(L".zz7", L"otw1991.seven", REG_EXPAND_SZ, L"%SystemRoot%\\System32\\cmd.exe,0");
    wsprintfW(icon, L"%s\\noicon.exe,0", dir);
    kind(L".zz8", L"otw1991.eight", REG_SZ, icon);
    wsprintfW(icon, L"%s\\c.exe,0", dir);
    kind(L".zz9", L"otw1991.nine", REG_SZ, icon);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
    printf("icons1991:\n");
    count("start");
    static const WCHAR *real[] = {L"b.exe", L"b.exe", L"c.exe", L"B2.EXE", L"noicon.exe", L"x.zz1", L"d.zz1", L"x.zz2", L"x.zz3", L"x.zz4",
                                  L"x.zz5", L"x.zz6", L"x.zz7", L"x.zz8", L"x.zz9", L"x.zz2"};
    for (int i = 0; i < sizeof real / sizeof *real; i++) {
        char what[64];
        wsprintfW(path, L"%s\\%s", dir, real[i]);
        wsprintfA(what, "real %ls", real[i]);
        ask(what, path, 0, SMALL_LIST | SHGFI_TYPENAME);
        count(what);
    }
    wsprintfW(path, L"%s\\b.exe", dir);
    ask("real b.exe large", path, 0, SHGFI_SYSICONINDEX);
    ask("real b.exe icon", path, 0, SHGFI_ICON | SHGFI_SMALLICON);
    ask("attrs b.exe", path, FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_USEFILEATTRIBUTES);
    ask("name y.zz2", L"y.zz2", FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_USEFILEATTRIBUTES);
    ask("name y.zz1", L"y.zz1", FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_USEFILEATTRIBUTES);
    ask("real system cmd.exe", cmd, 0, SMALL_LIST);
    count("all");
    static const WCHAR *exts[] = {L".zz1", L".zz2", L".zz3", L".zz4", L".zz5", L".zz6", L".zz7", L".zz8", L".zz9"};
    static const WCHAR *progs[] = {L"otw1991.one", L"otw1991.two", L"otw1991.three", L"otw1991.four", L"otw1991.five", L"otw1991.six", L"otw1991.seven", L"otw1991.eight", L"otw1991.nine"};
    for (int i = 0; i < 9; i++)
        unkind(exts[i], progs[i]);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
}

/* Round 2016 (`shfi1920.exe icons2016`): what decides the image a program
 * asked by its full path with SHGFI_USEFILEATTRIBUTES gets (round 1991 saw a
 * new one, 60, for a program that exists), and which flags fill
 * dwAttributes (SHGFI_ICON alone gave 0x40000145). Copies of cmd.exe in a
 * folder of their own, asked by name and from the disk, in varied order. */
static void icons2016(void) {
    WCHAR dir[MAX_PATH], path[MAX_PATH], cmd[MAX_PATH], self[MAX_PATH], rel[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    lstrcatW(dir, L"p2016");
    CreateDirectoryW(dir, NULL);
    wsprintfW(path, L"%s\\sub", dir);
    CreateDirectoryW(path, NULL);
    GetSystemDirectoryW(cmd, MAX_PATH);
    lstrcatW(cmd, L"\\cmd.exe");
    GetModuleFileNameW(NULL, self, MAX_PATH);
    static const WCHAR *copies[] = {L"e.exe", L"f.exe", L"g.exe", L"h.exe", L"i.exe", L"j.exe"};
    for (int i = 0; i < 6; i++) {
        wsprintfW(path, L"%s\\%s", dir, copies[i]);
        CopyFileW(cmd, path, FALSE);
    }
    wsprintfW(path, L"%s\\noicon.exe", dir);
    CopyFileW(self, path, FALSE);
    wsprintfW(path, L"%s\\x.txt", dir);
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD n;
    WriteFile(h, "x", 1, &n, NULL);
    CloseHandle(h);
    kind(L".zz1", L"otw2016.one", REG_SZ, L"%1");
    wsprintfW(path, L"%s\\d.zz1", dir);
    CopyFileW(cmd, path, FALSE);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
    printf("icons2016:\n");
    count("start");
    #define PATH_OF(name) (wsprintfW(path, L"%s\\%s", dir, name), path)
    #define BY_NAME (SMALL_LIST | SHGFI_USEFILEATTRIBUTES | SHGFI_TYPENAME)
    ask("attrs e.exe first", PATH_OF(L"e.exe"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs e.exe first");
    ask("attrs e.exe again", PATH_OF(L"e.exe"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs e.exe again");
    ask("real e.exe", PATH_OF(L"e.exe"), 0, SMALL_LIST | SHGFI_TYPENAME);
    count("real e.exe");
    ask("attrs e.exe after real", PATH_OF(L"e.exe"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs e.exe after real");
    ask("real f.exe", PATH_OF(L"f.exe"), 0, SMALL_LIST | SHGFI_TYPENAME);
    count("real f.exe");
    ask("attrs f.exe after real", PATH_OF(L"f.exe"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs f.exe after real");
    ask("attrs g.exe zero", PATH_OF(L"g.exe"), 0, BY_NAME);
    count("attrs g.exe zero");
    ask("attrs g.exe archive", PATH_OF(L"g.exe"), FILE_ATTRIBUTE_ARCHIVE, BY_NAME);
    count("attrs g.exe archive");
    ask("attrs h.exe no type", PATH_OF(L"h.exe"), FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_USEFILEATTRIBUTES);
    count("attrs h.exe no type");
    ask("attrs h.exe large", PATH_OF(L"h.exe"), FILE_ATTRIBUTE_NORMAL, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES);
    ask("attrs i.exe icon", PATH_OF(L"i.exe"), FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES);
    count("attrs i.exe icon");
    ask("attrs noicon.exe", PATH_OF(L"noicon.exe"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs noicon.exe");
    ask("attrs missing.exe", PATH_OF(L"missing.exe"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs missing.exe");
    ask("attrs missing dir", L"C:\\otw-no-dir-2016\\z.exe", FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs missing dir");
    ask("attrs bare e.exe", L"e.exe", FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs bare e.exe");
    ask("attrs bare cmd.exe", L"cmd.exe", FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs bare cmd.exe");
    SetCurrentDirectoryW(dir);
    ask("attrs bare j.exe in its folder", L"j.exe", FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs bare j.exe in its folder");
    ask("attrs relative sub", L".\\j.exe", FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs relative");
    ask("attrs system cmd.exe", cmd, FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs system cmd.exe");
    ask("real system cmd.exe", cmd, 0, SMALL_LIST | SHGFI_TYPENAME);
    count("real system cmd.exe");
    ask("attrs d.zz1", PATH_OF(L"d.zz1"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs d.zz1");
    ask("attrs x.txt", PATH_OF(L"x.txt"), FILE_ATTRIBUTE_NORMAL, BY_NAME);
    count("attrs x.txt");
    ask("attrs folder", PATH_OF(L"sub"), FILE_ATTRIBUTE_DIRECTORY, BY_NAME);
    count("attrs folder");
    /* dwAttributes of what is asked. */
    static const struct { const char *what; const WCHAR *name; DWORD attributes; UINT flags; } parts[] = {
        {"flags icon small", L"e.exe", 0, SHGFI_ICON | SHGFI_SMALLICON},
        {"flags icon large", L"e.exe", 0, SHGFI_ICON},
        {"flags icon+index", L"e.exe", 0, SHGFI_ICON | SHGFI_SYSICONINDEX},
        {"flags icon+type", L"e.exe", 0, SHGFI_ICON | SHGFI_TYPENAME},
        {"flags icon+display", L"e.exe", 0, SHGFI_ICON | SHGFI_DISPLAYNAME},
        {"flags icon+attributes", L"e.exe", 0, SHGFI_ICON | SHGFI_ATTRIBUTES},
        {"flags icon by name", L"e.exe", FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES},
        {"flags icon txt", L"x.txt", 0, SHGFI_ICON},
        {"flags icon txt by name", L"x.txt", FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES},
        {"flags icon folder", L"sub", 0, SHGFI_ICON},
        {"flags icon folder by name", L"sub", FILE_ATTRIBUTE_DIRECTORY, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES},
        {"flags icon missing", L"missing.exe", 0, SHGFI_ICON},
        {"flags icon noicon", L"noicon.exe", 0, SHGFI_ICON},
        {"flags icon zz1", L"d.zz1", 0, SHGFI_ICON},
        {"flags icon unknown ext", L"x.zzq", FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES},
        {"flags index real", L"e.exe", 0, SHGFI_SYSICONINDEX},
        {"flags index+type real", L"e.exe", 0, SHGFI_SYSICONINDEX | SHGFI_TYPENAME},
        {"flags openicon", L"sub", 0, SHGFI_ICON | SHGFI_OPENICON},
        {"flags selected", L"e.exe", 0, SHGFI_ICON | SHGFI_SELECTED},
        {"flags linkoverlay", L"e.exe", 0, SHGFI_ICON | SHGFI_LINKOVERLAY},
        {"flags iconlocation", L"e.exe", 0, SHGFI_ICONLOCATION},
        {"flags exetype", L"e.exe", 0, SHGFI_EXETYPE},
        {"flags attributes only", L"e.exe", 0, SHGFI_ATTRIBUTES},
        {"flags attributes by name", L"e.exe", FILE_ATTRIBUTE_NORMAL, SHGFI_ATTRIBUTES | SHGFI_USEFILEATTRIBUTES},
        {"flags type only", L"e.exe", 0, SHGFI_TYPENAME},
    };
    for (int i = 0; i < sizeof parts / sizeof *parts; i++)
        ask(parts[i].what, PATH_OF(parts[i].name), parts[i].attributes, parts[i].flags);
    ask("flags icon empty", L"", 0, SHGFI_ICON);
    ask("flags icon+attributes folder", PATH_OF(L"sub"), 0, SHGFI_ICON | SHGFI_ATTRIBUTES);
    ask("flags linkoverlay+attributes", PATH_OF(L"e.exe"), 0, SHGFI_ICON | SHGFI_LINKOVERLAY | SHGFI_ATTRIBUTES);
    ask("flags linkoverlay folder", PATH_OF(L"sub"), 0, SHGFI_ICON | SHGFI_LINKOVERLAY);
    /* Spellings of one file's path (the temporary folder's name has an 8.3
     * component): k.exe by name short, long, again; real short, long. l.exe
     * real long first. */
    {
        WCHAR lng[MAX_PATH], dirs[MAX_PATH];
        GetLongPathNameW(dir, lng, MAX_PATH);
        GetShortPathNameW(dir, dirs, MAX_PATH);
        printf("spellings: short==long %d\n", !lstrcmpW(dirs, lng));
        static const WCHAR *more[] = {L"k.exe", L"l.exe", L"m.exe"};
        for (int i = 0; i < 3; i++) {
            wsprintfW(path, L"%s\\%s", dir, more[i]);
            CopyFileW(cmd, path, FALSE);
        }
        WCHAR a[MAX_PATH];
        wsprintfW(a, L"%s\\k.exe", dirs);
        ask("spell k.exe attrs short", a, FILE_ATTRIBUTE_NORMAL, BY_NAME);
        count("spell k.exe attrs short");
        wsprintfW(a, L"%s\\k.exe", lng);
        ask("spell k.exe attrs long", a, FILE_ATTRIBUTE_NORMAL, BY_NAME);
        count("spell k.exe attrs long");
        wsprintfW(a, L"%s\\K.EXE", lng);
        ask("spell k.exe attrs upper", a, FILE_ATTRIBUTE_NORMAL, BY_NAME);
        count("spell k.exe attrs upper");
        wsprintfW(a, L"%s\\sub\\..\\k.exe", lng);
        ask("spell k.exe attrs dotdot", a, FILE_ATTRIBUTE_NORMAL, BY_NAME);
        count("spell k.exe attrs dotdot");
        wsprintfW(a, L"%s/k.exe", lng);
        ask("spell k.exe attrs slash", a, FILE_ATTRIBUTE_NORMAL, BY_NAME);
        count("spell k.exe attrs slash");
        wsprintfW(a, L"%s\\k.exe", dirs);
        ask("spell k.exe real short", a, 0, SMALL_LIST | SHGFI_TYPENAME);
        count("spell k.exe real short");
        wsprintfW(a, L"%s\\k.exe", lng);
        ask("spell k.exe real long", a, 0, SMALL_LIST | SHGFI_TYPENAME);
        count("spell k.exe real long");
        wsprintfW(a, L"%s\\L.EXE", lng);
        ask("spell l.exe real upper", a, 0, SMALL_LIST | SHGFI_TYPENAME);
        count("spell l.exe real upper");
        wsprintfW(a, L"%s\\l.exe", lng);
        ask("spell l.exe real long", a, 0, SMALL_LIST | SHGFI_TYPENAME);
        count("spell l.exe real long");
        wsprintfW(a, L"%s\\l.exe", dirs);
        ask("spell l.exe real short", a, 0, SMALL_LIST | SHGFI_TYPENAME);
        count("spell l.exe real short");
        wsprintfW(a, L"%s\\l.exe", lng);
        ask("spell l.exe attrs long", a, FILE_ATTRIBUTE_NORMAL, BY_NAME);
        count("spell l.exe attrs long");
        wsprintfW(a, L"%s\\m.exe", lng);
        ask("spell m.exe icon attrs long", a, FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES);
        ask("spell m.exe attrs long", a, FILE_ATTRIBUTE_NORMAL, BY_NAME);
        count("spell m.exe attrs long");
    }
    SetCurrentDirectoryW(L"C:\\");
    unkind(L".zz1", L"otw2016.one");
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
}

/* Round 2037 (`shfi1920.exe icons2037`): the answers round 2016 left
 * open. SHGFI_EXETYPE (the return value's type word of a GUI program, a
 * console program, a DLL, a DOS program, 16-bit programs, a file that is
 * not a program, a folder, a name that is not there, an empty path), and
 * SHGFI_ICONLOCATION (iIcon and the icon file's name in szDisplayName)
 * of a program with icons and one without, a text file, a class whose
 * DefaultIcon is `%1` and one whose is `FILE,3`, a folder, a name that is
 * not there, an empty path, by the disk and by name; and the empty path
 * and a missing name with other flags. */
static void put(const WCHAR *dir, const WCHAR *name, const BYTE *bytes, DWORD size) {
    WCHAR path[MAX_PATH];
    wsprintfW(path, L"%s\\%s", dir, name);
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD n;
    WriteFile(h, bytes, size, &n, NULL);
    CloseHandle(h);
}

static void icons2037(void) {
    WCHAR dir[MAX_PATH], path[MAX_PATH], cmd[MAX_PATH], self[MAX_PATH], sysdir[MAX_PATH], windir[MAX_PATH], shell[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    lstrcatW(dir, L"p2037");
    CreateDirectoryW(dir, NULL);
    wsprintfW(path, L"%s\\sub", dir);
    CreateDirectoryW(path, NULL);
    GetSystemDirectoryW(sysdir, MAX_PATH);
    GetWindowsDirectoryW(windir, MAX_PATH);
    wsprintfW(cmd, L"%s\\cmd.exe", sysdir);
    wsprintfW(shell, L"%s\\shell32.dll", sysdir);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    #define PATH_OF(name) (wsprintfW(path, L"%s\\%s", dir, name), path)
    CopyFileW(cmd, PATH_OF(L"console.exe"), FALSE);
    CopyFileW(cmd, PATH_OF(L"console.dat"), FALSE);
    CopyFileW(cmd, PATH_OF(L"console.txt"), FALSE);
    CopyFileW(self, PATH_OF(L"noicon.exe"), FALSE);
    wsprintfW(path, L"%s\\winver.exe", sysdir);
    WCHAR gui[MAX_PATH];
    lstrcpyW(gui, path);
    CopyFileW(gui, PATH_OF(L"gui.exe"), FALSE);
    wsprintfW(path, L"%s\\kernel32.dll", sysdir);
    CopyFileW(path, PATH_OF(L"k.dll"), FALSE);
    BYTE mz[0x100] = {'M', 'Z'};
    put(dir, L"dosonly.exe", mz, 0x40);
    mz[0x3C] = 0x40;
    put(dir, L"dosnohdr.exe", mz, 0x80);
    put(dir, L"dos.com", (const BYTE *)"\xB8\x00\x4C\xCD\x21", 5);
    memset(mz, 0, sizeof mz);
    mz[0] = 'M'; mz[1] = 'Z'; mz[0x3C] = 0x40;
    mz[0x40] = 'N'; mz[0x41] = 'E'; mz[0x40 + 0x36] = 2; mz[0x40 + 0x3E] = 0x0A; mz[0x40 + 0x3F] = 0x03;
    put(dir, L"ne_win.exe", mz, 0x100);
    mz[0x40 + 0x36] = 1; mz[0x40 + 0x3E] = 0; mz[0x40 + 0x3F] = 0;
    put(dir, L"ne_os2.exe", mz, 0x100);
    mz[0x40] = 'L'; mz[0x41] = 'E';
    put(dir, L"le.exe", mz, 0x100);
    /* NE headers: target OS (offset 0x36) and expected Windows version
     * (0x3E, minor then major). */
    static const struct { const WCHAR *name; BYTE os, minor, major; } nes[] = {
        {L"ne_win0.exe", 2, 0, 0}, {L"ne_os2v.exe", 1, 0x0A, 3}, {L"ne_dos4.exe", 3, 0x0A, 3}, {L"ne_w386.exe", 4, 0x0A, 3}, {L"ne_win4.exe", 2, 0x00, 4},
    };
    for (int i = 0; i < sizeof nes / sizeof *nes; i++) {
        mz[0x40] = 'N'; mz[0x41] = 'E';
        mz[0x40 + 0x36] = nes[i].os; mz[0x40 + 0x3E] = nes[i].minor; mz[0x40 + 0x3F] = nes[i].major;
        put(dir, nes[i].name, mz, 0x100);
    }
    /* Copies of cmd.exe with the subsystem and the three version pairs
     * patched (OS 1.2, image 3.4, subsystem 5.6): which one is the
     * type word's high half. */
    {
        static const struct { const WCHAR *name; WORD subsystem, osmajor, osminor, submajor, subminor; } pes[] = {
            {L"pe_gui.exe", 2, 1, 2, 5, 6}, {L"pe_gui2.exe", 2, 6, 1, 4, 0}, {L"pe_cui.exe", 3, 1, 2, 5, 6}, {L"pe_native.exe", 1, 1, 2, 5, 6},
            {L"pe_none.exe", 0, 1, 2, 5, 6}, {L"pe_cui10.exe", 3, 10, 0, 10, 0}, {L"pe_gui10.exe", 2, 10, 0, 10, 0},
        };
        HANDLE h = CreateFileW(cmd, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        static BYTE image[2 << 20];
        DWORD got = 0;
        ReadFile(h, image, sizeof image, &got, NULL);
        CloseHandle(h);
        DWORD pe = *(DWORD *)(image + 0x3C), opt = pe + 24;
        for (int i = 0; i < sizeof pes / sizeof *pes; i++) {
            *(WORD *)(image + opt + 40) = pes[i].osmajor;
            *(WORD *)(image + opt + 42) = pes[i].osminor;
            *(WORD *)(image + opt + 44) = 3;
            *(WORD *)(image + opt + 46) = 4;
            *(WORD *)(image + opt + 48) = pes[i].submajor;
            *(WORD *)(image + opt + 50) = pes[i].subminor;
            *(WORD *)(image + opt + 68) = pes[i].subsystem;
            put(dir, pes[i].name, image, got);
        }
        printf("cmd.exe size %lu pe at %lx\n", got, pe);
    }
    /* The system's own GUI programs: the version fields next to the answer. */
    {
        static const WCHAR *guis[] = {L"%s\\winver.exe", L"%s\\notepad.exe", L"%s\\mspaint.exe", L"%s\\write.exe", L"%s\\mstsc.exe", L"%s\\taskmgr.exe", L"%s\\regedt32.exe", L"%s\\calc.exe", L"%s\\cmd.exe", L"%s\\find.exe"};
        for (int i = 0; i < sizeof guis / sizeof *guis; i++) {
            WCHAR p[MAX_PATH];
            wsprintfW(p, guis[i], sysdir);
            HANDLE h = CreateFileW(p, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
            if (h == INVALID_HANDLE_VALUE) {
                printf("system %ls missing\n", p);
                continue;
            }
            BYTE head[0x200];
            DWORD n = 0;
            ReadFile(h, head, sizeof head, &n, NULL);
            CloseHandle(h);
            DWORD pe = *(DWORD *)(head + 0x3C), opt = pe + 24;
            if (pe + 100 < sizeof head)
                printf("system %ls os %u.%u image %u.%u subsystem %u.%u kind %u\n", p, *(WORD *)(head + opt + 40), *(WORD *)(head + opt + 42), *(WORD *)(head + opt + 44), *(WORD *)(head + opt + 46),
                       *(WORD *)(head + opt + 48), *(WORD *)(head + opt + 50), *(WORD *)(head + opt + 68));
            SHFILEINFOW info;
            DWORD_PTR r = SHGetFileInfoW(p, 0, &info, sizeof info, SHGFI_EXETYPE);
            printf("system %ls exetype %08Ix\n", p, r);
        }
    }
    put(dir, L"x.txt", (const BYTE *)"x", 1);
    put(dir, L"x.bat", (const BYTE *)"@echo off\r\n", 11);
    static const WCHAR *exts[] = {L"x.exe", L"x.com", L"x.dll", L"x.sys", L"x.log", L"x.cmd", L"x.ini", L"x.inf", L"x.lnk", L"x.chm", L"x.hlp", L"x.zzq", L"x", L"x.pif", L"x.msi", L"x.scr", L"x.vbs", L"x.js", L"x.png", L"x.ico", L"x.cpl", L"x.ocx"};
    for (int i = 0; i < sizeof exts / sizeof *exts; i++)
        put(dir, exts[i], (const BYTE *)"x", 1);
    put(dir, L"x.dat", (const BYTE *)"x", 1);
    wsprintfW(path, L"%s\\shell32.dll,3", sysdir);
    kind(L".zz1", L"otw2037.one", REG_SZ, L"%1");
    kind(L".zz2", L"otw2037.two", REG_SZ, path);
    put(dir, L"d.zz1", (const BYTE *)"x", 1);
    CopyFileW(cmd, PATH_OF(L"d.zz1"), FALSE);
    put(dir, L"d.zz2", (const BYTE *)"x", 1);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
    show_return = 1;
    printf("icons2037:\n");
    static const struct { const char *what; const WCHAR *name; DWORD attributes; UINT flags; } parts[] = {
        {"exetype console.exe", L"console.exe", 0, SHGFI_EXETYPE},
        {"exetype console.exe by name", L"console.exe", FILE_ATTRIBUTE_NORMAL, SHGFI_EXETYPE | SHGFI_USEFILEATTRIBUTES},
        {"exetype console.dat", L"console.dat", 0, SHGFI_EXETYPE},
        {"exetype console.txt", L"console.txt", 0, SHGFI_EXETYPE},
        {"exetype gui.exe", L"gui.exe", 0, SHGFI_EXETYPE},
        {"exetype k.dll", L"k.dll", 0, SHGFI_EXETYPE},
        {"exetype dosonly.exe", L"dosonly.exe", 0, SHGFI_EXETYPE},
        {"exetype dosnohdr.exe", L"dosnohdr.exe", 0, SHGFI_EXETYPE},
        {"exetype dos.com", L"dos.com", 0, SHGFI_EXETYPE},
        {"exetype ne_win.exe", L"ne_win.exe", 0, SHGFI_EXETYPE},
        {"exetype ne_os2.exe", L"ne_os2.exe", 0, SHGFI_EXETYPE},
        {"exetype le.exe", L"le.exe", 0, SHGFI_EXETYPE},
        {"exetype x.txt", L"x.txt", 0, SHGFI_EXETYPE},
        {"exetype x.bat", L"x.bat", 0, SHGFI_EXETYPE},
        {"exetype x.dat", L"x.dat", 0, SHGFI_EXETYPE},
        {"exetype folder", L"sub", 0, SHGFI_EXETYPE},
        {"exetype missing", L"missing.exe", 0, SHGFI_EXETYPE},
        {"exetype noicon.exe", L"noicon.exe", 0, SHGFI_EXETYPE},
        {"exetype console.exe+icon", L"console.exe", 0, SHGFI_EXETYPE | SHGFI_ICON},
        {"exetype console.exe+type", L"console.exe", 0, SHGFI_EXETYPE | SHGFI_TYPENAME},
        {"exetype ne_win0.exe", L"ne_win0.exe", 0, SHGFI_EXETYPE},
        {"exetype ne_os2v.exe", L"ne_os2v.exe", 0, SHGFI_EXETYPE},
        {"exetype ne_dos4.exe", L"ne_dos4.exe", 0, SHGFI_EXETYPE},
        {"exetype ne_w386.exe", L"ne_w386.exe", 0, SHGFI_EXETYPE},
        {"exetype ne_win4.exe", L"ne_win4.exe", 0, SHGFI_EXETYPE},
        {"exetype pe_gui.exe", L"pe_gui.exe", 0, SHGFI_EXETYPE},
        {"exetype pe_gui2.exe", L"pe_gui2.exe", 0, SHGFI_EXETYPE},
        {"exetype pe_cui.exe", L"pe_cui.exe", 0, SHGFI_EXETYPE},
        {"exetype pe_native.exe", L"pe_native.exe", 0, SHGFI_EXETYPE},
        {"exetype pe_none.exe", L"pe_none.exe", 0, SHGFI_EXETYPE},
        {"exetype pe_cui10.exe", L"pe_cui10.exe", 0, SHGFI_EXETYPE},
        {"exetype pe_gui10.exe", L"pe_gui10.exe", 0, SHGFI_EXETYPE},
        {"exetype x.exe", L"x.exe", 0, SHGFI_EXETYPE},
        {"exetype x.com", L"x.com", 0, SHGFI_EXETYPE},
        {"exetype x.cmd", L"x.cmd", 0, SHGFI_EXETYPE},
        {"exetype x.pif", L"x.pif", 0, SHGFI_EXETYPE},
        {"exetype x.scr", L"x.scr", 0, SHGFI_EXETYPE},
        {"exetype x.msi", L"x.msi", 0, SHGFI_EXETYPE},
        {"exetype x.vbs", L"x.vbs", 0, SHGFI_EXETYPE},
        {"exetype x.lnk", L"x.lnk", 0, SHGFI_EXETYPE},
        {"iconlocation x.exe", L"x.exe", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.com", L"x.com", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.dll", L"x.dll", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.dll by name", L"x.dll", FILE_ATTRIBUTE_NORMAL, SHGFI_ICONLOCATION | SHGFI_USEFILEATTRIBUTES},
        {"iconlocation x.sys", L"x.sys", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.log", L"x.log", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.cmd", L"x.cmd", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.ini", L"x.ini", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.inf", L"x.inf", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.lnk", L"x.lnk", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.chm", L"x.chm", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.hlp", L"x.hlp", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.zzq", L"x.zzq", 0, SHGFI_ICONLOCATION},
        {"iconlocation x", L"x", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.pif", L"x.pif", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.msi", L"x.msi", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.scr", L"x.scr", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.png", L"x.png", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.ico", L"x.ico", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.cpl", L"x.cpl", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.ocx", L"x.ocx", 0, SHGFI_ICONLOCATION},
        {"iconlocation txt again", L"x.txt", 0, SHGFI_ICONLOCATION},
        {"index x.txt", L"x.txt", 0, SHGFI_SYSICONINDEX},
        {"index x.bat", L"x.bat", 0, SHGFI_SYSICONINDEX},
        {"index x.dll", L"x.dll", 0, SHGFI_SYSICONINDEX},
        {"index x.ini", L"x.ini", 0, SHGFI_SYSICONINDEX},
        {"iconlocation console.exe", L"console.exe", 0, SHGFI_ICONLOCATION},
        {"iconlocation console.exe by name", L"console.exe", FILE_ATTRIBUTE_NORMAL, SHGFI_ICONLOCATION | SHGFI_USEFILEATTRIBUTES},
        {"iconlocation noicon.exe", L"noicon.exe", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.txt", L"x.txt", 0, SHGFI_ICONLOCATION},
        {"iconlocation x.txt by name", L"x.txt", FILE_ATTRIBUTE_NORMAL, SHGFI_ICONLOCATION | SHGFI_USEFILEATTRIBUTES},
        {"iconlocation x.bat", L"x.bat", 0, SHGFI_ICONLOCATION},
        {"iconlocation k.dll", L"k.dll", 0, SHGFI_ICONLOCATION},
        {"iconlocation d.zz1", L"d.zz1", 0, SHGFI_ICONLOCATION},
        {"iconlocation d.zz2", L"d.zz2", 0, SHGFI_ICONLOCATION},
        {"iconlocation d.zz2 by name", L"d.zz2", FILE_ATTRIBUTE_NORMAL, SHGFI_ICONLOCATION | SHGFI_USEFILEATTRIBUTES},
        {"iconlocation x.dat", L"x.dat", 0, SHGFI_ICONLOCATION},
        {"iconlocation folder", L"sub", 0, SHGFI_ICONLOCATION},
        {"iconlocation folder by name", L"sub", FILE_ATTRIBUTE_DIRECTORY, SHGFI_ICONLOCATION | SHGFI_USEFILEATTRIBUTES},
        {"iconlocation missing", L"missing.exe", 0, SHGFI_ICONLOCATION},
        {"iconlocation missing by name", L"missing.exe", FILE_ATTRIBUTE_NORMAL, SHGFI_ICONLOCATION | SHGFI_USEFILEATTRIBUTES},
        {"iconlocation console.exe+icon", L"console.exe", 0, SHGFI_ICONLOCATION | SHGFI_ICON},
        {"iconlocation console.exe+index", L"console.exe", 0, SHGFI_ICONLOCATION | SHGFI_SYSICONINDEX},
        {"iconlocation console.exe+display", L"console.exe", 0, SHGFI_ICONLOCATION | SHGFI_DISPLAYNAME},
        {"missing attributes", L"missing.exe", 0, SHGFI_ATTRIBUTES},
        {"missing display", L"missing.exe", 0, SHGFI_DISPLAYNAME},
        {"missing icon+attributes", L"missing.exe", 0, SHGFI_ICON | SHGFI_ATTRIBUTES},
        {"missing icon+type", L"missing.exe", 0, SHGFI_ICON | SHGFI_TYPENAME},
        {"missing icon+index", L"missing.exe", 0, SHGFI_ICON | SHGFI_SYSICONINDEX},
        {"missing index by name", L"missing.exe", FILE_ATTRIBUTE_NORMAL, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES},
        {"missing icon by name", L"missing.exe", FILE_ATTRIBUTE_NORMAL, SHGFI_ICON | SHGFI_USEFILEATTRIBUTES},
        {"missing dir icon", L"nodir\\missing.exe", 0, SHGFI_ICON},
        {"missing folder name icon", L"nodir", 0, SHGFI_ICON},
    };
    SetCurrentDirectoryW(dir);
    for (int i = 0; i < sizeof parts / sizeof *parts; i++)
        ask(parts[i].what, parts[i].name, parts[i].attributes, parts[i].flags);
    static const struct { const char *what; UINT flags; DWORD attributes; } empty[] = {
        {"empty icon", SHGFI_ICON, 0},
        {"empty icon+small", SHGFI_ICON | SHGFI_SMALLICON, 0},
        {"empty index", SHGFI_SYSICONINDEX, 0},
        {"empty index+small", SHGFI_SYSICONINDEX | SHGFI_SMALLICON, 0},
        {"empty type", SHGFI_TYPENAME, 0},
        {"empty display", SHGFI_DISPLAYNAME, 0},
        {"empty attributes", SHGFI_ATTRIBUTES, 0},
        {"empty icon+index", SHGFI_ICON | SHGFI_SYSICONINDEX, 0},
        {"empty icon+type", SHGFI_ICON | SHGFI_TYPENAME, 0},
        {"empty icon+display", SHGFI_ICON | SHGFI_DISPLAYNAME, 0},
        {"empty icon+attributes", SHGFI_ICON | SHGFI_ATTRIBUTES, 0},
        {"empty icon by name", SHGFI_ICON | SHGFI_USEFILEATTRIBUTES, FILE_ATTRIBUTE_NORMAL},
        {"empty index by name", SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES, FILE_ATTRIBUTE_NORMAL},
        {"empty iconlocation", SHGFI_ICONLOCATION, 0},
        {"empty exetype", SHGFI_EXETYPE, 0},
    };
    for (int i = 0; i < sizeof empty / sizeof *empty; i++)
        ask(empty[i].what, L"", empty[i].attributes, empty[i].flags);
    SetCurrentDirectoryW(L"C:\\");
    unkind(L".zz1", L"otw2037.one");
    unkind(L".zz2", L"otw2037.two");
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
}

/* Round 2067 (`shfi1920.exe names2067`): the name the shell shows a file
 * by, with or without its extension. For files of many kinds (registered by
 * Windows, by nobody, by this probe with NeverShowExt / AlwaysShowExt on the
 * class or on the extension's key), names with two dots, names that are only
 * an extension, upper case, shortcuts, folders with a dot: SHGetFileInfoW's
 * SHGFI_DISPLAYNAME (from the disk and by name), the parent folder's
 * IShellFolder::GetDisplayNameOf in each SHGDN form, SHGetNameFromIDList and
 * IShellItem::GetDisplayName in each SIGDN form; then the same after the
 * user's HideFileExt is set to 0 in the registry alone, and after
 * SHGetSetSettings(SSF_SHOWEXTENSIONS) shows extensions; both put back. The
 * probe's folder is printed as <dir>. */
static WCHAR dir_long[MAX_PATH], dir_short[MAX_PATH];

static void named(const char *label, const WCHAR *s) {
    int nl = lstrlenW(dir_long), ns = lstrlenW(dir_short);
    printf(" %s=", label);
    if (!s) {
        printf("null");
        return;
    }
    printf("\"");
    if (nl && !_wcsnicmp(s, dir_long, nl)) {
        printf("<dir>");
        s += nl;
    } else if (ns && !_wcsnicmp(s, dir_short, ns)) {
        printf("<shortdir>");
        s += ns;
    }
    for (; *s; s++) {
        if (*s >= 0x20 && *s < 0x7F)
            putchar((char)*s);
        else
            printf("\\u%04X", *s);
    }
    putchar('"');
}

static const UINT shgdns[] = {0x0000, 0x0001, 0x1000, 0x1001, 0x4000, 0x4001, 0x8000, 0x8001, 0xC000, 0x9001};
static const DWORD sigdns[] = {0x00000000, 0x80018001, 0x8001C001, 0x80031001, 0x80080001, 0x80094001, 0x80028000, 0x8002C000, 0x80058000};

static void names_of(const WCHAR *name, int folder) {
    WCHAR path[MAX_PATH], buf[MAX_PATH];
    char label[96];
    wsprintfW(path, L"%s\\%s", dir_long, name);
    wsprintfA(label, "file %ls", name);
    SHFILEINFOW info;
    memset(&info, 0xCC, sizeof info);
    DWORD_PTR r = SHGetFileInfoW(path, 0, &info, sizeof info, SHGFI_DISPLAYNAME);
    printf("%s shgfi ret=%Iu", label, r);
    named("disk", info.szDisplayName[0] == 0xCCCC ? L"<untouched>" : info.szDisplayName);
    memset(&info, 0xCC, sizeof info);
    r = SHGetFileInfoW(path, folder ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_NORMAL, &info, sizeof info, SHGFI_DISPLAYNAME | SHGFI_USEFILEATTRIBUTES);
    printf(" attrsret=%Iu", r);
    named("attrs", info.szDisplayName[0] == 0xCCCC ? L"<untouched>" : info.szDisplayName);
    memset(&info, 0xCC, sizeof info);
    r = SHGetFileInfoW(name, folder ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_NORMAL, &info, sizeof info, SHGFI_DISPLAYNAME | SHGFI_USEFILEATTRIBUTES);
    printf(" bareret=%Iu", r);
    named("bare", info.szDisplayName[0] == 0xCCCC ? L"<untouched>" : info.szDisplayName);
    printf("\n");
    PIDLIST_ABSOLUTE pidl = NULL;
    HRESULT hr = SHParseDisplayName(path, NULL, &pidl, 0, NULL);
    if (FAILED(hr)) {
        printf("%s parse hr=%08lx\n", label, hr);
        return;
    }
    IShellFolder *parent = NULL;
    PCUITEMID_CHILD child = NULL;
    hr = SHBindToParent(pidl, &IID_IShellFolder, (void **)&parent, &child);
    printf("%s shgdn", label);
    if (SUCCEEDED(hr)) {
        for (int i = 0; i < sizeof shgdns / sizeof *shgdns; i++) {
            STRRET sr;
            char key[16];
            wsprintfA(key, "%04x", shgdns[i]);
            hr = parent->lpVtbl->GetDisplayNameOf(parent, child, shgdns[i], &sr);
            if (FAILED(hr)) {
                printf(" %s=hr%08lx", key, hr);
                continue;
            }
            StrRetToBufW(&sr, child, buf, MAX_PATH);
            named(key, buf);
        }
        parent->lpVtbl->Release(parent);
    } else {
        printf(" bind hr=%08lx", hr);
    }
    printf("\n%s sigdn", label);
    for (int i = 0; i < sizeof sigdns / sizeof *sigdns; i++) {
        PWSTR s = NULL;
        char key[16];
        wsprintfA(key, "%08lx", sigdns[i]);
        hr = SHGetNameFromIDList(pidl, (SIGDN)sigdns[i], &s);
        if (FAILED(hr)) {
            printf(" %s=hr%08lx", key, hr);
            continue;
        }
        named(key, s);
        CoTaskMemFree(s);
    }
    printf("\n%s item", label);
    IShellItem *item = NULL;
    hr = SHCreateItemFromParsingName(path, NULL, &IID_IShellItem, (void **)&item);
    if (SUCCEEDED(hr)) {
        for (int i = 0; i < sizeof sigdns / sizeof *sigdns; i++) {
            PWSTR s = NULL;
            char key[16];
            wsprintfA(key, "%08lx", sigdns[i]);
            hr = item->lpVtbl->GetDisplayName(item, (SIGDN)sigdns[i], &s);
            if (FAILED(hr)) {
                printf(" %s=hr%08lx", key, hr);
                continue;
            }
            named(key, s);
            CoTaskMemFree(s);
        }
        item->lpVtbl->Release(item);
    } else {
        printf(" create hr=%08lx", hr);
    }
    printf("\n");
    CoTaskMemFree(pidl);
}

/* Whether an extension has a class and which of the two values its class
 * key and its own key hold (the class's name is not printed). */
static int has_value(const WCHAR *key, const WCHAR *value) {
    return RegGetValueW(HKEY_CLASSES_ROOT, key, value, RRF_RT_ANY, NULL, NULL, NULL) == ERROR_SUCCESS;
}

static void registration(const WCHAR *ext) {
    WCHAR prog[MAX_PATH];
    DWORD size = sizeof prog;
    HKEY key;
    int ext_key = RegOpenKeyExW(HKEY_CLASSES_ROOT, ext, 0, KEY_READ, &key) == ERROR_SUCCESS;
    if (ext_key)
        RegCloseKey(key);
    int has_prog = RegGetValueW(HKEY_CLASSES_ROOT, ext, NULL, RRF_RT_REG_SZ, NULL, prog, &size) == ERROR_SUCCESS && prog[0];
    int prog_key = 0, never = 0, always = 0;
    if (has_prog) {
        prog_key = RegOpenKeyExW(HKEY_CLASSES_ROOT, prog, 0, KEY_READ, &key) == ERROR_SUCCESS;
        if (prog_key)
            RegCloseKey(key);
        never = has_value(prog, L"NeverShowExt");
        always = has_value(prog, L"AlwaysShowExt");
    }
    printf("reg %ls extkey=%d class=%d classkey=%d never=%d always=%d extnever=%d extalways=%d", ext, ext_key, has_prog, prog_key, never, always,
           ext_key && has_value(ext, L"NeverShowExt"), ext_key && has_value(ext, L"AlwaysShowExt"));
    /* (Rounds keys2067 and rules2067: what else decides.) */
    WCHAR sub[MAX_PATH], perceived[64];
    wsprintfW(sub, L"SystemFileAssociations\\%s", ext);
    size = sizeof perceived;
    perceived[0] = 0;
    RegGetValueW(HKEY_CLASSES_ROOT, ext, L"PerceivedType", RRF_RT_REG_SZ, NULL, perceived, &size);
    int perceived_always = 0;
    if (perceived[0]) {
        WCHAR pk[MAX_PATH];
        wsprintfW(pk, L"SystemFileAssociations\\%s", perceived);
        perceived_always = has_value(pk, L"AlwaysShowExt");
    }
    int missing = 0, listed = 0;
    WCHAR owp[MAX_PATH];
    wsprintfW(owp, L"%s\\OpenWithProgids", ext);
    if (RegOpenKeyExW(HKEY_CLASSES_ROOT, owp, 0, KEY_READ, &key) == ERROR_SUCCESS) {
        for (DWORD i = 0;; i++) {
            WCHAR name[256];
            DWORD n = 256;
            if (RegEnumValueW(key, i, name, &n, NULL, NULL, NULL, NULL) != ERROR_SUCCESS)
                break;
            if (!name[0])
                continue;
            listed++;
            HKEY c;
            if (RegOpenKeyExW(HKEY_CLASSES_ROOT, name, 0, KEY_READ, &c) == ERROR_SUCCESS)
                RegCloseKey(c);
            else
                missing++;
        }
        RegCloseKey(key);
    }
    printf(" sfaalways=%d perceivedalways=%d openwith=%d openwithmissing=%d\n", has_value(sub, L"AlwaysShowExt"), perceived_always, listed, missing);
}

static void set_value(const WCHAR *key, const WCHAR *name, DWORD type, const void *data, DWORD size) {
    WCHAR full[MAX_PATH];
    wsprintfW(full, L"Software\\Classes\\%s", key);
    RegSetKeyValueW(HKEY_CURRENT_USER, full, name, type, data, size);
}

static const WCHAR ADVANCED[] = L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";

static void settings(const char *phase) {
    DWORD value = 0, size = sizeof value;
    LSTATUS st = RegGetValueW(HKEY_CURRENT_USER, ADVANCED, L"HideFileExt", RRF_RT_REG_DWORD, NULL, &value, &size);
    SHELLSTATEW ss;
    memset(&ss, 0, sizeof ss);
    SHGetSetSettings(&ss, SSF_SHOWEXTENSIONS, FALSE);
    printf("phase %s HideFileExt=", phase);
    if (st == ERROR_SUCCESS)
        printf("%lu", value);
    else
        printf("absent");
    printf(" fShowExtensions=%d\n", ss.fShowExtensions);
}

static void names2067(void) {
    WCHAR tmp[MAX_PATH], path[MAX_PATH], cmd[MAX_PATH];
    GetTempPathW(MAX_PATH, tmp);
    lstrcatW(tmp, L"p2067");
    CreateDirectoryW(tmp, NULL);
    GetLongPathNameW(tmp, dir_long, MAX_PATH);
    GetShortPathNameW(tmp, dir_short, MAX_PATH);
    if (!lstrcmpiW(dir_short, dir_long))
        dir_short[0] = 0;
    GetSystemDirectoryW(cmd, MAX_PATH);
    lstrcatW(cmd, L"\\cmd.exe");
    #define IN_DIR(name) (wsprintfW(path, L"%s\\%s", dir_long, name), path)
    static const WCHAR *files[] = {
        L"a.txt", L"a.dll", L"a.sys", L"a.ocx", L"a.drv", L"a.cpl", L"a.com", L"a.bat", L"a.cmd", L"a.ini", L"a.inf", L"a.log", L"a.png", L"a.jpg",
        L"a.htm", L"a.xml", L"a.zip", L"a.msi", L"a.scr", L"a.chm", L"a.hlp", L"a.ico", L"a.ttf", L"a.reg", L"a.vbs", L"a.js", L"a.pif", L"a.zzq",
        L"a.verylongextension", L"plain", L"a.b.txt", L"a.b.zzq", L"a.exe.txt", L"a.txt.zzq", L"a b.txt", L"a.txt.dll", L".gitignore", L".txt",
        L".zzq", L"U.TXT", L"U.DLL", L"Mixed.Txt", L"junk.lnk", L"junk.url", L"a.zz1", L"a.zz2", L"a.zz3", L"a.zz4", L"a.zz5", L"a.zz6", L"a.zz7",
        L"a.zz8", L"a.zz9", L"Up.ZZ1",
    };
    for (int i = 0; i < sizeof files / sizeof *files; i++)
        put(dir_long, files[i], (const BYTE *)"x", 1);
    CopyFileW(cmd, IN_DIR(L"e.exe"), FALSE);
    CopyFileW(cmd, IN_DIR(L"U.EXE"), FALSE);
    CopyFileW(cmd, IN_DIR(L"e.b.exe"), FALSE);
    static const char url[] = "[InternetShortcut]\r\nURL=https://example.com/\r\n";
    put(dir_long, L"site.url", (const BYTE *)url, sizeof url - 1);
    {
        IShellLinkW *link = NULL;
        if (SUCCEEDED(CoCreateInstance(&CLSID_ShellLink, NULL, CLSCTX_INPROC_SERVER, &IID_IShellLinkW, (void **)&link))) {
            IPersistFile *file = NULL;
            link->lpVtbl->SetPath(link, cmd);
            if (SUCCEEDED(link->lpVtbl->QueryInterface(link, &IID_IPersistFile, (void **)&file))) {
                printf("link save hr=%08lx\n", file->lpVtbl->Save(file, IN_DIR(L"real.lnk"), TRUE));
                file->lpVtbl->Release(file);
            }
            link->lpVtbl->Release(link);
        }
    }
    static const WCHAR *folders[] = {L"plaindir", L"dir.txt", L"dir.zzq", L"dir.exe", L"dir.zz1", L".hidden"};
    for (int i = 0; i < sizeof folders / sizeof *folders; i++)
        CreateDirectoryW(IN_DIR(folders[i]), NULL);
    /* Classes of the probe's own: .zz1 NeverShowExt on the class, .zz2
     * AlwaysShowExt on the class, .zz3 a class with neither, .zz4 a class
     * whose key is not there, .zz5 no class and NeverShowExt on the
     * extension's key, .zz6 AlwaysShowExt on the extension's key and the
     * plain class, .zz7 both on the class, .zz8 NeverShowExt on the
     * extension's key and the plain class, .zz9 NeverShowExt as a DWORD 0. */
    static const struct { const WCHAR *ext, *prog; } classes[] = {
        {L".zz1", L"otw2067.never"}, {L".zz2", L"otw2067.always"}, {L".zz3", L"otw2067.plain"}, {L".zz4", L"otw2067.gone"},
        {L".zz6", L"otw2067.plain"}, {L".zz7", L"otw2067.both"}, {L".zz8", L"otw2067.plain"}, {L".zz9", L"otw2067.never0"},
    };
    for (int i = 0; i < sizeof classes / sizeof *classes; i++)
        set_value(classes[i].ext, NULL, REG_SZ, classes[i].prog, (lstrlenW(classes[i].prog) + 1) * 2);
    static const WCHAR thing[] = L"A thing";
    set_value(L"otw2067.never", NULL, REG_SZ, thing, sizeof thing);
    set_value(L"otw2067.never", L"NeverShowExt", REG_SZ, L"", 2);
    set_value(L"otw2067.always", NULL, REG_SZ, thing, sizeof thing);
    set_value(L"otw2067.always", L"AlwaysShowExt", REG_SZ, L"", 2);
    set_value(L"otw2067.plain", NULL, REG_SZ, thing, sizeof thing);
    set_value(L"otw2067.both", NULL, REG_SZ, thing, sizeof thing);
    set_value(L"otw2067.both", L"NeverShowExt", REG_SZ, L"", 2);
    set_value(L"otw2067.both", L"AlwaysShowExt", REG_SZ, L"", 2);
    DWORD zero = 0;
    set_value(L"otw2067.never0", NULL, REG_SZ, thing, sizeof thing);
    set_value(L"otw2067.never0", L"NeverShowExt", REG_DWORD, &zero, sizeof zero);
    set_value(L".zz5", L"NeverShowExt", REG_SZ, L"", 2);
    set_value(L".zz6", L"AlwaysShowExt", REG_SZ, L"", 2);
    set_value(L".zz8", L"NeverShowExt", REG_SZ, L"", 2);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
    printf("names2067:\n");
    static const WCHAR *exts[] = {L".exe", L".txt", L".dll", L".sys", L".ocx", L".drv", L".cpl", L".com", L".bat", L".cmd", L".ini", L".inf", L".log",
                                  L".png", L".jpg", L".htm", L".xml", L".zip", L".msi", L".scr", L".chm", L".hlp", L".ico", L".ttf", L".reg", L".vbs",
                                  L".js", L".pif", L".lnk", L".url", L".zzq", L".gitignore", L".verylongextension", L".zz1", L".zz2", L".zz3",
                                  L".zz4", L".zz5", L".zz6", L".zz7", L".zz8", L".zz9"};
    for (int i = 0; i < sizeof exts / sizeof *exts; i++)
        registration(exts[i]);
    DWORD hide = 0, size = sizeof hide;
    int had_hide = RegGetValueW(HKEY_CURRENT_USER, ADVANCED, L"HideFileExt", RRF_RT_REG_DWORD, NULL, &hide, &size) == ERROR_SUCCESS;
    for (int phase = 0; phase < 3; phase++) {
        if (phase == 1) {
            DWORD show = 0;
            RegSetKeyValueW(HKEY_CURRENT_USER, ADVANCED, L"HideFileExt", REG_DWORD, &show, sizeof show);
        }
        if (phase == 2) {
            SHELLSTATEW ss;
            memset(&ss, 0, sizeof ss);
            ss.fShowExtensions = TRUE;
            SHGetSetSettings(&ss, SSF_SHOWEXTENSIONS, TRUE);
        }
        settings(phase == 0 ? "default" : phase == 1 ? "registry" : "setsettings");
        names_of(L"e.exe", 0);
        names_of(L"U.EXE", 0);
        names_of(L"e.b.exe", 0);
        for (int i = 0; i < sizeof files / sizeof *files; i++)
            names_of(files[i], 0);
        names_of(L"site.url", 0);
        names_of(L"real.lnk", 0);
        for (int i = 0; i < sizeof folders / sizeof *folders; i++)
            names_of(folders[i], 1);
        /* By name alone, of names that are not there. */
        static const WCHAR *absent[] = {L"q.txt", L"q.dll", L"q.exe", L"q.zzq", L"q.lnk", L"q.zz1", L"q.zz2"};
        for (int i = 0; i < sizeof absent / sizeof *absent; i++) {
            SHFILEINFOW info;
            memset(&info, 0xCC, sizeof info);
            DWORD_PTR r = SHGetFileInfoW(absent[i], FILE_ATTRIBUTE_NORMAL, &info, sizeof info, SHGFI_DISPLAYNAME | SHGFI_USEFILEATTRIBUTES);
            printf("absent %ls ret=%Iu", absent[i], r);
            named("bare", info.szDisplayName);
            wsprintfW(path, L"C:\\otw-no-dir-2067\\%s", absent[i]);
            memset(&info, 0xCC, sizeof info);
            r = SHGetFileInfoW(path, FILE_ATTRIBUTE_NORMAL, &info, sizeof info, SHGFI_DISPLAYNAME | SHGFI_USEFILEATTRIBUTES);
            printf(" fullret=%Iu", r);
            named("full", info.szDisplayName);
            printf("\n");
        }
    }
    /* Put the user's setting back as it was. */
    {
        SHELLSTATEW ss;
        memset(&ss, 0, sizeof ss);
        ss.fShowExtensions = had_hide ? !hide : FALSE;
        SHGetSetSettings(&ss, SSF_SHOWEXTENSIONS, TRUE);
        if (had_hide)
            RegSetKeyValueW(HKEY_CURRENT_USER, ADVANCED, L"HideFileExt", REG_DWORD, &hide, sizeof hide);
        else
            RegDeleteKeyValueW(HKEY_CURRENT_USER, ADVANCED, L"HideFileExt");
        settings("restored");
        names_of(L"a.txt", 0);
    }
    static const WCHAR *keys[] = {L".zz1", L".zz2", L".zz3", L".zz4", L".zz5", L".zz6", L".zz7", L".zz8", L".zz9",
                                  L"otw2067.never", L"otw2067.always", L"otw2067.plain", L"otw2067.both", L"otw2067.never0"};
    for (int i = 0; i < sizeof keys / sizeof *keys; i++) {
        WCHAR full[MAX_PATH];
        wsprintfW(full, L"Software\\Classes\\%s", keys[i]);
        RegDeleteTreeW(HKEY_CURRENT_USER, full);
        RegDeleteKeyW(HKEY_CURRENT_USER, full);
    }
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
}

/* Round 2067's second part (`shfi1920.exe keys2067`): for kinds that kept
 * their extension or lost it, the names (not the data) of the values and
 * subkeys of the extension's key, of its class's key, of the key of the
 * class the user chose (FileExts\.ext\UserChoice) and of
 * SystemFileAssociations\.ext: where the shell finds what decides. */
static void key_names(const char *what, HKEY root, const WCHAR *key) {
    HKEY h;
    printf("  %s", what);
    if (RegOpenKeyExW(root, key, 0, KEY_READ, &h) != ERROR_SUCCESS) {
        printf(" none\n");
        return;
    }
    WCHAR name[256];
    printf(" values:");
    for (DWORD i = 0;; i++) {
        DWORD n = 256, type = 0;
        if (RegEnumValueW(h, i, name, &n, NULL, &type, NULL, NULL) != ERROR_SUCCESS)
            break;
        printf(" %ls(%lu)", name[0] ? name : L"@", type);
    }
    printf(" keys:");
    for (DWORD i = 0;; i++) {
        DWORD n = 256;
        if (RegEnumKeyExW(h, i, name, &n, NULL, NULL, NULL, NULL) != ERROR_SUCCESS)
            break;
        printf(" %ls", name);
    }
    printf("\n");
    RegCloseKey(h);
}

static void keys2067(void) {
    static const WCHAR *exts[] = {L".sys", L".ocx", L".drv", L".cpl", L".ico", L".js", L".dll", L".txt", L".exe", L".png", L".xml", L".vbs",
                                  L".ttf", L".lnk", L".bat", L".scr", L".reg", L".msi"};
    printf("keys2067:\n");
    for (int i = 0; i < sizeof exts / sizeof *exts; i++) {
        WCHAR prog[MAX_PATH], key[MAX_PATH], choice[MAX_PATH];
        DWORD size = sizeof prog;
        printf("ext %ls\n", exts[i]);
        key_names("ext", HKEY_CLASSES_ROOT, exts[i]);
        prog[0] = 0;
        RegGetValueW(HKEY_CLASSES_ROOT, exts[i], NULL, RRF_RT_REG_SZ, NULL, prog, &size);
        if (prog[0])
            key_names("class", HKEY_CLASSES_ROOT, prog);
        wsprintfW(key, L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\%s\\UserChoice", exts[i]);
        size = sizeof choice;
        choice[0] = 0;
        RegGetValueW(HKEY_CURRENT_USER, key, L"ProgId", RRF_RT_REG_SZ, NULL, choice, &size);
        printf("  userchoice %s same=%d\n", choice[0] ? "yes" : "no", choice[0] && !lstrcmpiW(choice, prog));
        if (choice[0] && lstrcmpiW(choice, prog))
            key_names("chosen", HKEY_CLASSES_ROOT, choice);
        wsprintfW(key, L"SystemFileAssociations\\%s", exts[i]);
        key_names("sfa", HKEY_CLASSES_ROOT, key);
        WCHAR perceived[64];
        size = sizeof perceived;
        perceived[0] = 0;
        RegGetValueW(HKEY_CLASSES_ROOT, exts[i], L"PerceivedType", RRF_RT_REG_SZ, NULL, perceived, &size);
        if (perceived[0]) {
            wsprintfW(key, L"SystemFileAssociations\\%s", perceived);
            key_names("sfa-perceived", HKEY_CLASSES_ROOT, key);
        }
    }
}

/* Round 2067's third part (`shfi1920.exe rules2067`): which of the things
 * round keys2067 found decide, on kinds of the probe's own, each with the
 * plain class `otw2067r.plain` (a name, nothing else) unless said:
 * .zza PerceivedType system, .zzb OpenWithProgids naming the plain class,
 * .zzc an empty OpenWithProgids key, .zzd OpenWithProgids and no class,
 * .zze a Content Type, .zzf a class with an open command, .zzg that class
 * and OpenWithProgids, .zzh a class with NoOpen, .zzi PerceivedType image,
 * .zzj SystemFileAssociations\.zzj with AlwaysShowExt, .zzk
 * SystemFileAssociations\.zzk with NeverShowExt, .zzl the plain class
 * alone, .zzm a PerceivedType of the probe's own whose
 * SystemFileAssociations key has AlwaysShowExt, .zzn OpenWithProgids naming
 * a class that is not there. */
static void rules2067(void) {
    WCHAR tmp[MAX_PATH], dir[MAX_PATH], path[MAX_PATH], cmd[MAX_PATH];
    GetTempPathW(MAX_PATH, tmp);
    lstrcatW(tmp, L"p2067r");
    CreateDirectoryW(tmp, NULL);
    GetLongPathNameW(tmp, dir, MAX_PATH);
    GetSystemDirectoryW(cmd, MAX_PATH);
    wsprintfW(cmd + lstrlenW(cmd), L"\\notepad.exe \"%%1\"");
    static const WCHAR plain[] = L"otw2067r.plain", open[] = L"otw2067r.open", noopen[] = L"otw2067r.noopen", thing[] = L"A thing";
    set_value(plain, NULL, REG_SZ, thing, sizeof thing);
    set_value(open, NULL, REG_SZ, thing, sizeof thing);
    set_value(L"otw2067r.open\\shell\\open\\command", NULL, REG_SZ, cmd, (lstrlenW(cmd) + 1) * 2);
    set_value(noopen, NULL, REG_SZ, thing, sizeof thing);
    set_value(noopen, L"NoOpen", REG_SZ, L"", 2);
    static const WCHAR *with_plain[] = {L".zza", L".zzb", L".zzc", L".zze", L".zzi", L".zzj", L".zzk", L".zzl", L".zzm", L".zzn"};
    for (int i = 0; i < sizeof with_plain / sizeof *with_plain; i++)
        set_value(with_plain[i], NULL, REG_SZ, plain, sizeof plain);
    set_value(L".zza", L"PerceivedType", REG_SZ, L"system", sizeof L"system");
    set_value(L".zzb\\OpenWithProgids", plain, REG_NONE, NULL, 0);
    set_value(L".zzc\\OpenWithProgids", NULL, REG_NONE, NULL, 0);
    RegDeleteKeyValueW(HKEY_CURRENT_USER, L"Software\\Classes\\.zzc\\OpenWithProgids", NULL);
    set_value(L".zzd\\OpenWithProgids", plain, REG_NONE, NULL, 0);
    set_value(L".zze", L"Content Type", REG_SZ, L"text/plain", sizeof L"text/plain");
    set_value(L".zzf", NULL, REG_SZ, open, sizeof open);
    set_value(L".zzg", NULL, REG_SZ, open, sizeof open);
    set_value(L".zzg\\OpenWithProgids", open, REG_NONE, NULL, 0);
    set_value(L".zzh", NULL, REG_SZ, noopen, sizeof noopen);
    set_value(L".zzi", L"PerceivedType", REG_SZ, L"image", sizeof L"image");
    set_value(L"SystemFileAssociations\\.zzj", L"AlwaysShowExt", REG_SZ, L"", 2);
    set_value(L"SystemFileAssociations\\.zzk", L"NeverShowExt", REG_SZ, L"", 2);
    set_value(L".zzm", L"PerceivedType", REG_SZ, L"otw2067kind", sizeof L"otw2067kind");
    set_value(L"SystemFileAssociations\\otw2067kind", L"AlwaysShowExt", REG_SZ, L"", 2);
    set_value(L".zzn\\OpenWithProgids", L"otw2067r.gone", REG_NONE, NULL, 0);
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
    printf("rules2067:\n");
    static const WCHAR *exts[] = {L".zza", L".zzb", L".zzc", L".zzd", L".zze", L".zzf", L".zzg", L".zzh", L".zzi", L".zzj", L".zzk", L".zzl", L".zzm", L".zzn"};
    for (int i = 0; i < sizeof exts / sizeof *exts; i++) {
        WCHAR name[16];
        wsprintfW(name, L"a%s", exts[i]);
        put(dir, name, (const BYTE *)"x", 1);
        wsprintfW(path, L"%s\\%s", dir, name);
        SHFILEINFOW info;
        memset(&info, 0xCC, sizeof info);
        SHGetFileInfoW(path, 0, &info, sizeof info, SHGFI_DISPLAYNAME | SHGFI_TYPENAME);
        printf("rule %ls", name);
        text("display", info.szDisplayName);
        text("type", info.szTypeName);
        printf("\n");
    }
    static const WCHAR *keys[] = {L".zza", L".zzb", L".zzc", L".zzd", L".zze", L".zzf", L".zzg", L".zzh", L".zzi", L".zzj", L".zzk", L".zzl", L".zzm", L".zzn",
                                  L"SystemFileAssociations\\.zzj", L"SystemFileAssociations\\.zzk", L"SystemFileAssociations\\otw2067kind", plain, open, noopen};
    for (int i = 0; i < sizeof keys / sizeof *keys; i++) {
        WCHAR full[MAX_PATH];
        wsprintfW(full, L"Software\\Classes\\%s", keys[i]);
        RegDeleteTreeW(HKEY_CURRENT_USER, full);
        RegDeleteKeyW(HKEY_CURRENT_USER, full);
    }
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, NULL, NULL);
}

/* Round 2067's fourth part (`shfi1920.exe kinds2067`): more of the kinds
 * Windows registers itself, by name alone (SHGFI_USEFILEATTRIBUTES): the
 * display name, next to what round names2067's `reg` line says of their
 * keys. */
static void kinds2067(void) {
    static const WCHAR *exts[] = {
        L".bmp", L".gif", L".jpeg", L".jpe", L".jfif", L".tif", L".tiff", L".dib", L".emf", L".wmf", L".cur", L".ani", L".svg", L".webp",
        L".wav", L".mp3", L".mid", L".midi", L".wma", L".wmv", L".avi", L".mp4", L".mkv", L".m4a", L".html", L".mht", L".css", L".rtf",
        L".doc", L".pdf", L".csv", L".json", L".ps1", L".psm1", L".7z", L".cab", L".iso", L".vhd", L".msu", L".msp", L".otf", L".fon",
        L".ttc", L".theme", L".msc", L".hta", L".wsf", L".jse", L".vbe", L".wsh", L".crt", L".cer", L".pfx", L".xsl", L".eml", L".nfo",
        L".diagcab", L".scf", L".evtx", L".bin", L".dat", L".tmp", L".bak", L".manifest", L".mui", L".efi", L".cat", L".job",
        L".library-ms", L".search-ms", L".url", L".website", L".appref-ms", L".shs", L".xnk", L".contact", L".group", L".rdp", L".sct",
        L".xbap", L".application", L".gadget", L".mshxml", L".pyc", L".h", L".c", L".cpp", L".cs", L".py", L".md", L".sln",
    };
    printf("kinds2067:\n");
    for (int i = 0; i < sizeof exts / sizeof *exts; i++) {
        WCHAR name[64];
        wsprintfW(name, L"a%s", exts[i]);
        SHFILEINFOW info;
        memset(&info, 0xCC, sizeof info);
        SHGetFileInfoW(name, FILE_ATTRIBUTE_NORMAL, &info, sizeof info, SHGFI_DISPLAYNAME | SHGFI_USEFILEATTRIBUTES);
        printf("kind %ls", name);
        text("display", info.szDisplayName);
        printf("\n");
        registration(exts[i]);
    }
}

int main(int argc, char **argv) {
    SHFILEINFOW info;
    WCHAR dir[MAX_PATH], path[MAX_PATH];
    CoInitialize(NULL);
    small_list = SHGetFileInfoW(L"", 0, &info, sizeof info, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
    large_list = SHGetFileInfoW(L"", 0, &info, sizeof info, SHGFI_SYSICONINDEX);
    if (argc > 1 && !strcmp(argv[1], "kinds2067")) {
        kinds2067();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "rules2067")) {
        rules2067();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "keys2067")) {
        keys2067();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "names2067")) {
        names2067();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "icons2037")) {
        icons2037();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "icons2016")) {
        icons2016();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "icons1991")) {
        icons1991();
        return 0;
    }
    printf("lists: small %s large, same as SHGFI_SYSICONIMAGELIST: %d %d\n", small_list == large_list ? "==" : "!=",
           SHGetFileInfoW(L"x", 0, &info, sizeof info, SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES) == small_list,
           SHGetFileInfoW(L"x", 0, &info, sizeof info, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES) == large_list);
    IImageList *il = NULL;
    HRESULT hr = SHGetImageList(SHIL_SMALL, &IID_IImageList, (void **)&il);
    printf("SHGetImageList(SHIL_SMALL) hr=%08lx same=%d\n", hr, (DWORD_PTR)il == small_list);
    hr = SHGetImageList(SHIL_LARGE, &IID_IImageList, (void **)&il);
    printf("SHGetImageList(SHIL_LARGE) hr=%08lx same=%d\n", hr, (DWORD_PTR)il == large_list);
    int cx = 0, cy = 0;
    ImageList_GetIconSize((HIMAGELIST)small_list, &cx, &cy);
    printf("small icons %d x %d\n", cx, cy);
    ImageList_GetIconSize((HIMAGELIST)large_list, &cx, &cy);
    printf("large icons %d x %d\n", cx, cy);
    static const SHSTOCKICONID stock[] = {SIID_DOCNOASSOC, SIID_DOCASSOC, SIID_APPLICATION, SIID_FOLDER, SIID_FOLDEROPEN, SIID_DRIVEFIXED};
    for (int i = 0; i < sizeof stock / sizeof *stock; i++) {
        SHSTOCKICONINFO si = {sizeof si};
        hr = SHGetStockIconInfo(stock[i], SHGSI_SYSICONINDEX, &si);
        printf("stock %d hr=%08lx iSysImageIndex=%d\n", stock[i], hr, si.iSysImageIndex);
    }

    GetTempPathW(MAX_PATH, dir);
    lstrcatW(dir, L"p1920");
    CreateDirectoryW(dir, NULL);
    static const WCHAR *names[] = {L"Extensions", L"a.exe", L"a.dll", L"a.txt", L"a.map", L"a.zzq", L"plain", L"A.DLL.TXT"};
    for (int i = 0; i < sizeof names / sizeof *names; i++) {
        wsprintfW(path, L"%s\\%s", dir, names[i]);
        if (i == 0) {
            CreateDirectoryW(path, NULL);
        } else {
            HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
            DWORD n;
            WriteFile(h, "x", 1, &n, NULL);
            CloseHandle(h);
        }
    }
    for (int i = 0; i < sizeof names / sizeof *names; i++) {
        char what[64];
        DWORD attrs = i == 0 ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_NORMAL;
        wsprintfW(path, L"%s\\%s", dir, names[i]);
        wsprintfA(what, "real %ls", names[i]);
        ask(what, path, 0, SMALL_LIST | SHGFI_TYPENAME | SHGFI_DISPLAYNAME);
        ask(what, path, 0, SHGFI_TYPENAME);
        ask(what, path, 0, SHGFI_SYSICONINDEX);
        ask(what, path, 0, SHGFI_SYSICONINDEX | SHGFI_OPENICON | SHGFI_SMALLICON);
        ask(what, path, 0, SHGFI_ICON | SHGFI_SMALLICON | SHGFI_ATTRIBUTES);
        wsprintfA(what, "attrs %ls", names[i]);
        ask(what, path, attrs, SMALL_LIST | SHGFI_TYPENAME | SHGFI_DISPLAYNAME | SHGFI_USEFILEATTRIBUTES);
        ask(what, path, attrs | FILE_ATTRIBUTE_NORMAL, SHGFI_SYSICONINDEX | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
        ask(what, path, attrs, SHGFI_SYSICONINDEX | SHGFI_USEFILEATTRIBUTES);
        ask(what, path, attrs | FILE_ATTRIBUTE_NORMAL, SHGFI_SYSICONINDEX | SHGFI_OPENICON | SHGFI_USEFILEATTRIBUTES);
        wsprintfA(what, "name %ls", names[i]);
        ask(what, names[i], attrs, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    }
    /* A folder named like a file, a file named like a folder. */
    ask("attrs dir x.dll", L"x.dll", FILE_ATTRIBUTE_DIRECTORY, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    ask("attrs file Extensions", L"Extensions", FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    ask("attrs 0 x.dll", L"x.dll", 0, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    ask("attrs 80 .dll", L".dll", FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    ask("attrs 80 x.ZZQ", L"x.ZZQ", FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    ask("attrs 80 x.verylongextension", L"x.verylongextension", FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    static const WCHAR *more[] = {L"x.com", L"x.bat", L"x.cmd", L"x.ini", L"x.sys", L"x.log", L"x.inf", L"x.lnk", L"x.chm", L"x.hlp"};
    for (int i = 0; i < sizeof more / sizeof *more; i++) {
        char what[64];
        wsprintfA(what, "attrs 80 %ls", more[i]);
        ask(what, more[i], FILE_ATTRIBUTE_NORMAL, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    }
    ask("real C:\\", L"C:\\", 0, SMALL_LIST | SHGFI_TYPENAME | SHGFI_DISPLAYNAME);
    ask("attrs C:\\", L"C:\\", FILE_ATTRIBUTE_DIRECTORY, SMALL_LIST | SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES);
    ask("missing", L"C:\\no\\such.txt", 0, SMALL_LIST | SHGFI_TYPENAME);
    ask("missing typename", L"C:\\no\\such.txt", 0, SHGFI_TYPENAME);
    printf("small list count after: %d\n", ImageList_GetImageCount((HIMAGELIST)small_list));
    return 0;
}
