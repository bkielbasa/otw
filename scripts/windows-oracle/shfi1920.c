/* What SHGetFileInfoW answers a file manager's list (#1920, #1921): for a
 * folder, an .exe, a .dll, a .txt, a .map, an extension nobody registered
 * and a name with no extension, on real files and by name alone
 * (SHGFI_USEFILEATTRIBUTES), with the flags WinSCP 6.7.2's panels pass:
 * the return value (which system image list, or 1), iIcon, dwAttributes,
 * the display and type names; which handle SHGFI_SYSICONIMAGELIST and
 * SHGetImageList give; the stock icons' system indexes.
 *
 *   cl /nologo /W3 shfi1920.c shell32.lib comctl32.lib ole32.lib
 *   shfi1920.exe > shfi1920.txt
 */
#define UNICODE
#define _UNICODE
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <commctrl.h>
#include <commoncontrols.h>
#include <stdio.h>
#include <string.h>

#define SMALL_LIST (SHGFI_SYSICONINDEX | SHGFI_SMALLICON)

static DWORD_PTR small_list, large_list;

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

int main(int argc, char **argv) {
    SHFILEINFOW info;
    WCHAR dir[MAX_PATH], path[MAX_PATH];
    CoInitialize(NULL);
    small_list = SHGetFileInfoW(L"", 0, &info, sizeof info, SHGFI_SYSICONINDEX | SHGFI_SMALLICON);
    large_list = SHGetFileInfoW(L"", 0, &info, sizeof info, SHGFI_SYSICONINDEX);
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
