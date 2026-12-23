/* lbdir1566: what a list box's LB_DIR and LB_ADDFILE, a combo box's CB_DIR
 * and the dialog helpers built on them (DlgDirList, DlgDirListComboBox,
 * DlgDirSelectEx, DlgDirSelectComboBoxEx) give (#1566).
 *
 *   lbdir1566.exe
 *
 * makes C:\lbdir1566 with known files (plain, read-only, hidden, system,
 * without the archive bit, subdirectories, a hidden one, long names, mixed
 * case, a name with spaces, non-ASCII names), maps X: to it
 * (DefineDosDevice, a drive's root has no ".."), and prints one line a
 * case:
 *
 *   KIND FORM STYLE ATTR "PATH" ret=R err=E [N] "item" "item" ...
 *
 * KIND lb (LB_DIR), cb (CB_DIR), add (LB_ADDFILE); FORM W or A (the box
 * made with CreateWindowExW / A and sent the W / A message); STYLE u
 * (unsorted) or s (LBS_SORT / CBS_SORT), with `+` when the box held the
 * item "existing" before; ATTR the DDL_* flags in hex. Every case starts
 * in the current directory C:\lbdir1566. Texts: printable ASCII as is,
 * other UTF-16 units \uXXXX (W), other bytes \xXX (A). Then the DlgDir*
 * lines (dl, dlc, sel, selc) with what each changes: the path buffer, the
 * static control's text, the current directory.
 *
 * Build: cl /nologo /W3 /MT lbdir1566.c user32.lib gdi32.lib
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <direct.h>
#include <errno.h>

#define ROOT L"C:\\lbdir1566"

static HWND parent;

static void put_w(const WCHAR *s, int n) {
    int i;
    for (i = 0; i < n; i++) {
        WCHAR u = s[i];
        if (u >= 0x20 && u < 0x7f && u != '"' && u != '\\') putchar(u);
        else if (u == '\\') printf("\\\\");
        else if (u == '"') printf("\\\"");
        else printf("\\u%04x", u);
    }
}

static void put_a(const char *s, int n) {
    int i;
    for (i = 0; i < n; i++) {
        unsigned char u = (unsigned char)s[i];
        if (u >= 0x20 && u < 0x7f && u != '"' && u != '\\') putchar(u);
        else if (u == '\\') printf("\\\\");
        else if (u == '"') printf("\\\"");
        else printf("\\x%02x", u);
    }
}

static void q_w(const WCHAR *s) {
    putchar('"');
    if (s) put_w(s, lstrlenW(s));
    putchar('"');
}

static void q_a(const char *s) {
    putchar('"');
    if (s) put_a(s, lstrlenA(s));
    putchar('"');
}

/* The items of a list (combo: its CB_ messages). */
static void items(HWND box, BOOL wide, BOOL combo) {
    UINT count = combo ? CB_GETCOUNT : LB_GETCOUNT;
    UINT get = combo ? CB_GETLBTEXT : LB_GETTEXT;
    LRESULT n = wide ? SendMessageW(box, count, 0, 0) : SendMessageA(box, count, 0, 0);
    LRESULT i;
    printf("[%d]", (int)n);
    for (i = 0; i < n && i < 200; i++) {
        putchar(' ');
        if (wide) {
            WCHAR buf[600];
            buf[0] = 0;
            SendMessageW(box, get, i, (LPARAM)buf);
            q_w(buf);
        } else {
            char buf[600];
            buf[0] = 0;
            SendMessageA(box, get, i, (LPARAM)buf);
            q_a(buf);
        }
    }
    printf("\n");
}

static HWND make_box(BOOL wide, BOOL combo, BOOL sorted, int id) {
    DWORD style = WS_CHILD | WS_VISIBLE | WS_VSCROLL;
    if (combo) style |= CBS_DROPDOWNLIST | (sorted ? CBS_SORT : 0);
    else style |= LBS_NOTIFY | (sorted ? LBS_SORT : 0);
    if (wide)
        return CreateWindowExW(0, combo ? L"COMBOBOX" : L"LISTBOX", L"", style, 0, 0, 300, 300, parent, (HMENU)(INT_PTR)id, NULL, NULL);
    return CreateWindowExA(0, combo ? "COMBOBOX" : "LISTBOX", "", style, 0, 0, 300, 300, parent, (HMENU)(INT_PTR)id, NULL, NULL);
}

/* One LB_DIR / CB_DIR / LB_ADDFILE case. */
static void one(const char *kind, BOOL wide, BOOL sorted, BOOL existing, UINT attr, const WCHAR *path) {
    BOOL combo = kind[0] == 'c';
    BOOL add = kind[0] == 'a';
    HWND box = make_box(wide, combo, sorted, 100);
    UINT msg = add ? LB_ADDFILE : combo ? CB_DIR : LB_DIR;
    LRESULT r;
    DWORD e;
    char apath[600];
    SetCurrentDirectoryW(ROOT);
    WideCharToMultiByte(CP_ACP, 0, path, -1, apath, sizeof apath, NULL, NULL);
    if (existing) {
        if (wide) SendMessageW(box, combo ? CB_ADDSTRING : LB_ADDSTRING, 0, (LPARAM)L"existing");
        else SendMessageA(box, combo ? CB_ADDSTRING : LB_ADDSTRING, 0, (LPARAM)"existing");
    }
    SetLastError(0);
    if (wide) r = SendMessageW(box, msg, add ? 0 : attr, (LPARAM)path);
    else r = SendMessageA(box, msg, add ? 0 : attr, (LPARAM)apath);
    e = GetLastError();
    printf("%s %c %c%s %04x ", kind, wide ? 'W' : 'A', sorted ? 's' : 'u', existing ? "+" : "", attr);
    if (wide) q_w(path); else q_a(apath);
    printf(" ret=%d err=%u ", (int)r, e);
    items(box, wide, combo);
    DestroyWindow(box);
}

static void make_file(const WCHAR *name, DWORD attr) {
    WCHAR full[MAX_PATH];
    HANDLE h;
    wsprintfW(full, L"%s\\%s", ROOT, name);
    h = CreateFileW(full, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    if (h != INVALID_HANDLE_VALUE) {
        DWORD w;
        WriteFile(h, "x", 1, &w, NULL);
        CloseHandle(h);
    }
    SetFileAttributesW(full, attr);
}

static void make_dir(const WCHAR *name, DWORD attr) {
    WCHAR full[MAX_PATH];
    wsprintfW(full, L"%s\\%s", ROOT, name);
    CreateDirectoryW(full, NULL);
    if (attr) SetFileAttributesW(full, attr);
}

static void cleanup(const WCHAR *dir) {
    WCHAR pat[MAX_PATH];
    WIN32_FIND_DATAW fd;
    HANDLE f;
    wsprintfW(pat, L"%s\\*", dir);
    f = FindFirstFileW(pat, &fd);
    if (f != INVALID_HANDLE_VALUE) {
        do {
            WCHAR full[MAX_PATH];
            if (!lstrcmpW(fd.cFileName, L".") || !lstrcmpW(fd.cFileName, L"..")) continue;
            wsprintfW(full, L"%s\\%s", dir, fd.cFileName);
            SetFileAttributesW(full, FILE_ATTRIBUTE_NORMAL);
            if (fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) cleanup(full);
            else DeleteFileW(full);
        } while (FindNextFileW(f, &fd));
        FindClose(f);
    }
    SetFileAttributesW(dir, FILE_ATTRIBUTE_NORMAL);
    RemoveDirectoryW(dir);
}

/* The directory listing as FindFirstFileW gives it, for comparison. */
static void listing(void) {
    WIN32_FIND_DATAW fd;
    HANDLE f = FindFirstFileW(ROOT L"\\*", &fd);
    if (f == INVALID_HANDLE_VALUE) return;
    do {
        printf("find %04x ", fd.dwFileAttributes);
        q_w(fd.cFileName);
        putchar(' ');
        q_w(fd.cAlternateFileName);
        printf("\n");
    } while (FindNextFileW(f, &fd));
    FindClose(f);
}

static void cur_dir(void) {
    WCHAR cur[MAX_PATH];
    GetCurrentDirectoryW(MAX_PATH, cur);
    printf(" cwd=");
    q_w(cur);
}

static void static_text(int id) {
    WCHAR t[600];
    t[0] = 0;
    GetDlgItemTextW(parent, id, t, 600);
    printf(" static=");
    q_w(t);
}

static void pump(void) {
    MSG m;
    while (PeekMessageW(&m, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&m);
}

/* DlgDirList(W/A) and DlgDirListComboBox(W/A): list 100 (or combo 102),
 * static 101 (narrow: 60 pixels; wide: 600). */
static void dl(BOOL combo, BOOL wide, BOOL sorted, BOOL existing, int idbox, int idstatic, BOOL narrow, UINT attr, const WCHAR *path) {
    HWND box = make_box(wide, combo, sorted, combo ? 102 : 100);
    HWND st = CreateWindowExW(0, L"STATIC", L"before", WS_CHILD | WS_VISIBLE, 0, 0, narrow ? 60 : 600, 20, parent, (HMENU)101, NULL, NULL);
    int r;
    DWORD e;
    SetCurrentDirectoryW(ROOT);
    if (existing) {
        SendMessageW(box, combo ? CB_ADDSTRING : LB_ADDSTRING, 0, (LPARAM)L"existing");
    }
    printf("%s %c %c%s box=%d static=%d%s %04x ", combo ? "dlc" : "dl", wide ? 'W' : 'A', sorted ? 's' : 'u', existing ? "+" : "", idbox, idstatic, narrow ? "n" : "w", attr);
    SetLastError(0);
    if (wide) {
        WCHAR buf[MAX_PATH];
        WCHAR *p = path ? buf : NULL;
        if (path) lstrcpyW(buf, path);
        q_w(path);
        r = combo ? DlgDirListComboBoxW(parent, p, idbox, idstatic, attr) : DlgDirListW(parent, p, idbox, idstatic, attr);
        e = GetLastError();
        printf(" ret=%d err=%u spec=", r, e);
        q_w(p);
    } else {
        char buf[MAX_PATH];
        char *p = path ? buf : NULL;
        if (path) WideCharToMultiByte(CP_ACP, 0, path, -1, buf, sizeof buf, NULL, NULL);
        q_a(p);
        r = combo ? DlgDirListComboBoxA(parent, p, idbox, idstatic, attr) : DlgDirListA(parent, p, idbox, idstatic, attr);
        e = GetLastError();
        printf(" ret=%d err=%u spec=", r, e);
        q_a(p);
    }
    static_text(101);
    cur_dir();
    printf(" ");
    items(box, wide, combo);
    if (attr & DDL_POSTMSGS) {
        pump();
        printf("  pumped ");
        items(box, wide, combo);
    }
    DestroyWindow(st);
    DestroyWindow(box);
}

/* DlgDirSelectEx(W/A) / DlgDirSelectComboBoxEx(W/A) of the item `sel`
 * (-1: none) of a box that DlgDirList filled from PATH with ATTR. */
static void sel(BOOL combo, BOOL wide, UINT attr, const WCHAR *path, int which, int room) {
    HWND box = make_box(wide, combo, FALSE, combo ? 102 : 100);
    int r, n;
    DWORD e;
    SetCurrentDirectoryW(ROOT);
    if (combo) SendMessageW(box, CB_DIR, attr, (LPARAM)path);
    else SendMessageW(box, LB_DIR, attr, (LPARAM)path);
    n = (int)SendMessageW(box, combo ? CB_GETCOUNT : LB_GETCOUNT, 0, 0);
    if (which >= n) which = n - 1;
    if (which == -2) which = n - 1; /* the last */
    SendMessageW(box, combo ? CB_SETCURSEL : LB_SETCURSEL, which, 0);
    printf("%s %c %04x ", combo ? "selc" : "sel", wide ? 'W' : 'A', attr);
    q_w(path);
    printf(" item=%d ", which);
    if (which >= 0) {
        WCHAR t[600];
        SendMessageW(box, combo ? CB_GETLBTEXT : LB_GETTEXT, which, (LPARAM)t);
        q_w(t);
    } else {
        printf("-");
    }
    printf(" room=%d", room);
    SetLastError(0);
    if (wide) {
        WCHAR out[MAX_PATH];
        lstrcpyW(out, L"untouched");
        r = combo ? DlgDirSelectComboBoxExW(parent, out, room, 102) : DlgDirSelectExW(parent, out, room, 100);
        e = GetLastError();
        printf(" ret=%d err=%u out=", r, e);
        q_w(out);
    } else {
        char out[MAX_PATH];
        lstrcpyA(out, "untouched");
        r = combo ? DlgDirSelectComboBoxExA(parent, out, room, 102) : DlgDirSelectExA(parent, out, room, 100);
        e = GetLastError();
        printf(" ret=%d err=%u out=", r, e);
        q_a(out);
    }
    cur_dir();
    printf("\n");
    DestroyWindow(box);
}

static const UINT attrs[] = {
    0x0000, 0x0001, 0x0002, 0x0004, 0x0010, 0x0020, 0x0006, 0x0017, 0x0037,
    0x4000, 0x4010, 0x8000, 0x8001, 0x8002, 0x8004, 0x8010, 0x8020, 0x8016,
    0xC000, 0xC010, 0x2000, 0x2010,
};

static int child5(void);
static void round5(void);

int main(int argc, char **argv) {
    int i, w, s;
    if (argc > 1 && !strcmp(argv[1], "child")) return child5();
    static const WCHAR *paths[] = {
        L"*.*",
        L"*",
        L"*.txt",
        ROOT L"\\*.*",
        L"SubDir\\*.*",
        L"subdir",
        L"Plain.txt",
        L"plain.TXT",
        L"",
        L"missing\\*.*",
        L"*.nomatch",
        L"X:\\*.*",
        L"X:*.*",
        L"..\\lbdir1566\\*.d*",
        L"?i*.txt",
    };
    WNDCLASSW wc = {0};
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"lbdir1566";
    RegisterClassW(&wc);
    parent = CreateWindowExW(0, L"lbdir1566", L"lbdir1566", WS_OVERLAPPEDWINDOW, 0, 0, 800, 600, NULL, NULL, NULL, NULL);

    printf("acp=%u sizeof(void*)=%d version=%08x\n", GetACP(), (int)sizeof(void *), GetVersion());
    cleanup(ROOT);
    CreateDirectoryW(ROOT, NULL);
    make_file(L"Plain.txt", FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"readonly.txt", FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"Hidden.txt", FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"system.txt", FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"NoArch.txt", FILE_ATTRIBUTE_NORMAL);
    make_file(L"MiXeD.TxT", FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"A Long File Name.document", FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"caf\x00e9.txt", FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"\x017c\x00f3\x0142w.dat", FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"b.dat", FILE_ATTRIBUTE_ARCHIVE);
    make_file(L"noext", FILE_ATTRIBUTE_ARCHIVE);
    make_dir(L"SubDir", 0);
    make_dir(L"hiddendir", FILE_ATTRIBUTE_HIDDEN);
    make_dir(L"dir.ext", 0);
    {
        WCHAR full[MAX_PATH];
        HANDLE h;
        wsprintfW(full, L"%s\\SubDir\\inner.txt", ROOT);
        h = CreateFileW(full, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_ARCHIVE, NULL);
        CloseHandle(h);
        wsprintfW(full, L"%s\\SubDir\\A Very Long Directory Name For The Static Text", ROOT);
        CreateDirectoryW(full, NULL);
    }
    DefineDosDeviceW(0, L"X:", ROOT);
    SetCurrentDirectoryW(ROOT);
    listing();
    fflush(stdout);

    /* LB_DIR: every attribute for *.*, W and A, unsorted and sorted. */
    for (w = 1; w >= 0; w--)
        for (s = 0; s < 2; s++)
            for (i = 0; i < (int)(sizeof attrs / sizeof attrs[0]); i++) one("lb", w, s, FALSE, attrs[i], L"*.*");
    /* Every path, with plain, directory and drive flags. */
    for (w = 1; w >= 0; w--)
        for (i = 0; i < (int)(sizeof paths / sizeof paths[0]); i++) {
            one("lb", w, FALSE, FALSE, 0x0000, paths[i]);
            one("lb", w, FALSE, FALSE, 0x0010, paths[i]);
            one("lb", w, FALSE, FALSE, 0x8010, paths[i]);
            one("lb", w, TRUE, FALSE, 0x4010, paths[i]);
        }
    /* The box's own items kept. */
    one("lb", TRUE, FALSE, TRUE, 0x0010, L"*.*");
    one("lb", TRUE, TRUE, TRUE, 0x0010, L"*.*");
    one("lb", TRUE, FALSE, TRUE, 0x0000, L"*.nomatch");
    one("lb", FALSE, TRUE, TRUE, 0x0010, L"*.*");
    fflush(stdout);

    /* CB_DIR. */
    for (w = 1; w >= 0; w--)
        for (s = 0; s < 2; s++)
            for (i = 0; i < (int)(sizeof attrs / sizeof attrs[0]); i++) one("cb", w, s, FALSE, attrs[i], L"*.*");
    for (w = 1; w >= 0; w--)
        for (i = 0; i < (int)(sizeof paths / sizeof paths[0]); i++) one("cb", w, FALSE, FALSE, 0x4010, paths[i]);
    one("cb", TRUE, FALSE, TRUE, 0x0010, L"*.*");
    one("cb", TRUE, TRUE, TRUE, 0x0010, L"*.*");
    fflush(stdout);

    /* LB_ADDFILE. */
    {
        static const WCHAR *names[] = {L"Plain.txt", L"plain.TXT", L"nothere.txt", L"*.txt", L"SubDir", L"Hidden.txt", L"SubDir\\inner.txt", ROOT L"\\b.dat", L"", L"caf\x00e9.txt"};
        for (w = 1; w >= 0; w--)
            for (s = 0; s < 2; s++)
                for (i = 0; i < (int)(sizeof names / sizeof names[0]); i++) one("add", w, s, TRUE, 0, names[i]);
    }
    fflush(stdout);

    /* DlgDirList. */
    for (w = 1; w >= 0; w--) {
        dl(FALSE, w, FALSE, TRUE, 100, 101, FALSE, 0x0010, L"*.txt");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x4010, ROOT L"\\*.d*");
        dl(FALSE, w, TRUE, FALSE, 100, 101, FALSE, 0x4010, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"SubDir");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"SubDir\\");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"SubDir\\*.txt");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"subdir\\a very long directory name for the static text");
        dl(FALSE, w, FALSE, FALSE, 100, 101, TRUE, 0x0010, L"subdir\\a very long directory name for the static text");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"Plain.txt");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"missing\\*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"missing");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, NULL);
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"..");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"X:\\");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"X:*.txt");
        dl(FALSE, w, FALSE, FALSE, 0, 101, FALSE, 0x0010, L"SubDir\\*.txt");
        dl(FALSE, w, FALSE, FALSE, 100, 0, FALSE, 0x0010, L"SubDir\\*.txt");
        dl(FALSE, w, FALSE, FALSE, 999, 101, FALSE, 0x0010, L"*.txt");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x8010, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x2010, L"*.*");
        dl(TRUE, w, FALSE, TRUE, 102, 101, FALSE, 0x4010, L"*.txt");
        dl(TRUE, w, FALSE, FALSE, 102, 101, FALSE, 0x0010, L"SubDir");
        dl(TRUE, w, FALSE, FALSE, 102, 101, FALSE, 0x0010, L"missing\\*.*");
    }
    fflush(stdout);

    /* DlgDirSelectEx: a file, a directory, "..", a drive, none; short room. */
    for (w = 1; w >= 0; w--) {
        sel(FALSE, w, 0x0010, L"*.*", 0, MAX_PATH);
        sel(FALSE, w, 0x0010, L"SubDir\\*.*", 0, MAX_PATH);
        sel(FALSE, w, 0x0010, L"SubDir\\*.*", -2, MAX_PATH);
        sel(FALSE, w, 0x8010, L"*.*", 0, MAX_PATH);
        sel(FALSE, w, 0x8010, L"*.*", 1, MAX_PATH);
        sel(FALSE, w, 0x4000, L"*.*", 0, MAX_PATH);
        sel(FALSE, w, 0x0010, L"*.*", -1, MAX_PATH);
        sel(FALSE, w, 0x0000, L"*.*", 0, 4);
        sel(FALSE, w, 0x8010, L"*.*", 0, 4);
        sel(FALSE, w, 0x0000, L"*.document", 0, MAX_PATH);
        sel(TRUE, w, 0x0010, L"*.*", 0, MAX_PATH);
        sel(TRUE, w, 0x8010, L"*.*", 0, MAX_PATH);
        sel(TRUE, w, 0x4000, L"*.*", 0, MAX_PATH);
        sel(TRUE, w, 0x0010, L"*.*", -1, MAX_PATH);
    }
    fflush(stdout);

    /* Round 2: where a sorted box puts bracketed texts it is given
     * (LB_ADDSTRING), what LB_DIR, LB_ADDFILE and CB_DIR answer and where
     * they put their items in a sorted box that holds some already. */
    for (w = 1; w >= 0; w--) {
        static const WCHAR *texts[] = {L"zz", L"[zz]", L"abc", L"[-a-]", L"[aa]", L"_x", L"!y", L"[x", L"]q", L"-b", L"[..]", L"Zebra", L"[-z-]"};
        static const WCHAR *held[] = {L"zzz", L"[aaa]", L"[-a-]", L"~"};
        {
            int c;
            for (c = 0; c < 2; c++) {
                HWND box = make_box(w, c, TRUE, 100);
                printf("addstring %c %s ", w ? 'W' : 'A', c ? "cb" : "lb");
                for (i = 0; i < (int)(sizeof texts / sizeof texts[0]); i++) {
                    LRESULT r;
                    char a[64];
                    UINT m = c ? CB_ADDSTRING : LB_ADDSTRING;
                    WideCharToMultiByte(CP_ACP, 0, texts[i], -1, a, sizeof a, NULL, NULL);
                    r = w ? SendMessageW(box, m, 0, (LPARAM)texts[i]) : SendMessageA(box, m, 0, (LPARAM)a);
                    printf("%d ", (int)r);
                }
                items(box, w, c);
                DestroyWindow(box);
            }
        }
        for (s = 0; s < 3; s++) {
            static const UINT a2[] = {0x4010, 0x0000, 0x0010};
            static const WCHAR *p2[] = {L"*.*", L"*.txt", L"SubDir\\*.*"};
            HWND box = make_box(w, FALSE, TRUE, 100);
            LRESULT r;
            char a[64];
            for (i = 0; i < 4; i++) SendMessageW(box, LB_ADDSTRING, 0, (LPARAM)held[i]);
            WideCharToMultiByte(CP_ACP, 0, p2[s], -1, a, sizeof a, NULL, NULL);
            SetLastError(0);
            r = w ? SendMessageW(box, LB_DIR, a2[s], (LPARAM)p2[s]) : SendMessageA(box, LB_DIR, a2[s], (LPARAM)a);
            printf("held lb %c s %04x ", w ? 'W' : 'A', a2[s]);
            q_w(p2[s]);
            printf(" ret=%d err=%u ", (int)r, GetLastError());
            items(box, w, FALSE);
            DestroyWindow(box);
        }
        {
            static const WCHAR *names[] = {L"SubDir", L"Plain.txt", L"zz.txt"};
            for (i = 0; i < 3; i++) {
                HWND box = make_box(w, FALSE, TRUE, 100);
                LRESULT r;
                int k;
                char a[64];
                for (k = 0; k < 4; k++) SendMessageW(box, LB_ADDSTRING, 0, (LPARAM)held[k]);
                WideCharToMultiByte(CP_ACP, 0, names[i], -1, a, sizeof a, NULL, NULL);
                r = w ? SendMessageW(box, LB_ADDFILE, 0, (LPARAM)names[i]) : SendMessageA(box, LB_ADDFILE, 0, (LPARAM)a);
                printf("held add %c s ", w ? 'W' : 'A');
                q_w(names[i]);
                printf(" ret=%d ", (int)r);
                items(box, w, FALSE);
                DestroyWindow(box);
            }
        }
        sel(FALSE, w, 0x4000, L"*.*", -2, MAX_PATH);
        sel(FALSE, w, 0x4000, L"*.*", -2, 2);
        sel(FALSE, w, 0xC000, L"*.*", 0, MAX_PATH);
        sel(TRUE, w, 0x4000, L"*.*", -2, MAX_PATH);
        sel(FALSE, w, 0x0010, L"SubDir\\*.*", 1, MAX_PATH);
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0000, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x4000, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0002, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0006, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0012, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0016, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x8000, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x8002, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x8012, L"*.*");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"SubDir\\*.zzz");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"SubDir\\inner.txt");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, ROOT L"\\SubDir\\*.t?t");
        dl(FALSE, w, FALSE, FALSE, 100, 101, FALSE, 0x0010, L"Sub*");
        dl(TRUE, w, FALSE, FALSE, 102, 101, FALSE, 0x0000, L"*.*");
        dl(TRUE, w, FALSE, FALSE, 102, 101, FALSE, 0x0002, L"*.*");
        dl(TRUE, w, FALSE, FALSE, 102, 101, FALSE, 0x8000, L"*.*");
    }
    /* The static's text for the long directory at widths, its font's
     * extent of each. */
    {
        static const int widths[] = {30, 60, 90, 120, 160, 200, 260, 320, 400, 600};
        for (i = 0; i < (int)(sizeof widths / sizeof widths[0]); i++) {
            WCHAR spec[MAX_PATH], t[600];
            HWND st = CreateWindowExW(0, L"STATIC", L"before", WS_CHILD | WS_VISIBLE, 0, 0, widths[i], 20, parent, (HMENU)101, NULL, NULL);
            HDC dc = GetDC(st);
            HGDIOBJ old = SelectObject(dc, (HGDIOBJ)SendMessageW(st, WM_GETFONT, 0, 0) ? (HGDIOBJ)SendMessageW(st, WM_GETFONT, 0, 0) : GetStockObject(SYSTEM_FONT));
            SIZE sz;
            TEXTMETRICW tm;
            SetCurrentDirectoryW(ROOT);
            lstrcpyW(spec, L"subdir\\a very long directory name for the static text\\*.*");
            DlgDirListW(parent, spec, 0, 101, 0x0010);
            t[0] = 0;
            GetDlgItemTextW(parent, 101, t, 600);
            GetTextExtentPoint32W(dc, t, lstrlenW(t), &sz);
            GetTextMetricsW(dc, &tm);
            printf("static width=%d font=%d/%d ", widths[i], tm.tmHeight, tm.tmAveCharWidth);
            q_w(t);
            printf(" extent=%d\n", sz.cx);
            SelectObject(dc, old);
            ReleaseDC(st, dc);
            DestroyWindow(st);
        }
    }
    fflush(stdout);

    /* Round 3: a sorted box's order of texts led by each symbol, beside
     * CompareStringW's (NORM_IGNORECASE) and lstrcmpiW's; the file calls
     * the box's paths go through. */
    {
        static const WCHAR *texts[] = {L"a", L"b", L"Z", L"[", L"]", L"_", L"-", L"~", L"!", L".", L"-b", L"[a", L"a]", L"^", L"{", L"|", L"}", L"`", L"@", L"#", L"$", L"%", L"&", L"'", L"(", L"*", L"+", L",", L"/", L":", L";", L"<", L"=", L">", L"?", L"0", L"9", L"\\", L"\x00e9", L"\x00c9t"};
        enum { N = sizeof texts / sizeof texts[0] };
        const WCHAR *order[N];
        int k, j, how;
        HWND box = make_box(TRUE, FALSE, TRUE, 100);
        for (k = 0; k < N; k++) SendMessageW(box, LB_ADDSTRING, 0, (LPARAM)texts[k]);
        printf("order lb ");
        items(box, TRUE, FALSE);
        DestroyWindow(box);
        for (how = 0; how < 3; how++) {
            for (k = 0; k < N; k++) order[k] = texts[k];
            for (k = 1; k < N; k++)
                for (j = k; j > 0; j--) {
                    int c = how == 0 ? CompareStringW(LOCALE_USER_DEFAULT, NORM_IGNORECASE, order[j - 1], -1, order[j], -1) - 2
                          : how == 1 ? lstrcmpiW(order[j - 1], order[j])
                          : CompareStringW(LOCALE_USER_DEFAULT, NORM_IGNORECASE | SORT_STRINGSORT, order[j - 1], -1, order[j], -1) - 2;
                    if (c > 0) { const WCHAR *t = order[j]; order[j] = order[j - 1]; order[j - 1] = t; }
                }
            printf("order %s [%d]", how == 0 ? "CompareStringW" : how == 1 ? "lstrcmpiW" : "CompareStringW-stringsort", N);
            for (k = 0; k < N; k++) { putchar(' '); q_w(order[k]); }
            printf("\n");
        }
        /* Round 4: two texts in a sorted box, each first: where the
         * second goes says how the box compares the two. */
        {
            static const WCHAR *pairs[][2] = {
                {L"[a]", L"zz"}, {L"[a]", L"0"}, {L"[a]", L"9z"}, {L"[a]", L"\x00e9"}, {L"[a]", L"\x017c"}, {L"[a]", L"_"},
                {L"[a]", L"!"}, {L"[a]", L"~"}, {L"[a]", L"-b"}, {L"[", L"a"}, {L"[a", L"b"}, {L"[a]", L"[b]"}, {L"[a]", L"A"},
                {L"[a]", L"\x0391"}, {L"[a]", L"\x4e00"}, {L"[a]", L"\x00aa"}, {L"[a]", L"\x00b2"}, {L"[a]", L" a"}, {L"x[", L"b"}, {L"]", L"a"},
            };
            for (k = 0; k < (int)(sizeof pairs / sizeof pairs[0]); k++) {
                int first;
                for (first = 0; first < 2; first++) {
                    HWND pb = make_box(TRUE, FALSE, TRUE, 100);
                    SendMessageW(pb, LB_ADDSTRING, 0, (LPARAM)pairs[k][first]);
                    printf("pair %d ", (int)SendMessageW(pb, LB_ADDSTRING, 0, (LPARAM)pairs[k][1 - first]));
                    items(pb, TRUE, FALSE);
                    DestroyWindow(pb);
                }
            }
        }
        printf("locale user=%04x box=%04x\n", GetUserDefaultLCID(), (unsigned)SendMessageW(make_box(TRUE, FALSE, TRUE, 100), LB_GETLOCALE, 0, 0));
    }
    {
        static const WCHAR *paths[] = {L"", L"missing", L"missing\\", L"missing\\sub", L"Plain.txt", L"X:", L"X:SubDir", L"C:"};
        WIN32_FIND_DATAW fd;
        for (i = 0; i < (int)(sizeof paths / sizeof paths[0]); i++) {
            HANDLE f;
            BOOL ok;
            DWORD e1, e2;
            WCHAR full[MAX_PATH], cur[MAX_PATH];
            SetCurrentDirectoryW(ROOT);
            SetLastError(0);
            f = FindFirstFileW(paths[i], &fd);
            e1 = GetLastError();
            if (f != INVALID_HANDLE_VALUE) FindClose(f);
            SetLastError(0);
            ok = SetCurrentDirectoryW(paths[i]);
            e2 = GetLastError();
            GetCurrentDirectoryW(MAX_PATH, cur);
            SetCurrentDirectoryW(ROOT);
            GetFullPathNameW(paths[i], MAX_PATH, full, NULL);
            printf("file ");
            q_w(paths[i]);
            printf(" find=%s err=%u", f != INVALID_HANDLE_VALUE ? "ok" : "fail", e1);
            if (f != INVALID_HANDLE_VALUE) { putchar(' '); q_w(fd.cFileName); }
            printf(" chdir=%d err=%u cwd=", ok, e2);
            q_w(cur);
            printf(" full=");
            q_w(full);
            printf("\n");
        }
        SetCurrentDirectoryW(ROOT);
        {
            HANDLE f = FindFirstFileW(L"X:*.txt", &fd);
            printf("file \"X:*.txt\" find=%s err=%u ", f != INVALID_HANDLE_VALUE ? "ok" : "fail", GetLastError());
            if (f != INVALID_HANDLE_VALUE) { q_w(fd.cFileName); FindClose(f); }
            printf("\n");
        }
    }
    fflush(stdout);
    round5();
    fflush(stdout);

    DefineDosDeviceW(DDD_REMOVE_DEFINITION, L"X:", NULL);
    SetCurrentDirectoryW(L"C:\\");
    cleanup(ROOT);
    DestroyWindow(parent);
    printf("done\n");
    return 0;
}

/* Round 5 (#1586, #1587): drive-relative paths and each drive's current
 * directory (the `=X:` variables), and the order NTFS lists names in.
 * Lines: `dr` GetFullPathNameW, `drf` FindFirstFileW, `dra`
 * GetFileAttributesW, `dro` CreateFileW, `drc` SetCurrentDirectoryW,
 * `drv` a variable, `dre` the `=` entries of GetEnvironmentStringsW, `drt`
 * the C runtime's, `drk` a child's; `mk` making a name (80: one there
 * already by the volume's rules), `ord` FindFirstFileW's order. */
static void dr_full(const char *tag, const WCHAR *p) {
    WCHAR full[MAX_PATH];
    WCHAR *part = NULL;
    DWORD r;
    SetLastError(0);
    r = GetFullPathNameW(p, MAX_PATH, full, &part);
    printf("dr %s ", tag);
    q_w(p);
    printf(" ret=%u err=%u ", r, GetLastError());
    q_w(r ? full : L"");
    printf(" part=");
    q_w(part && r ? part : L"");
    printf("\n");
}

static void dr_var(const char *tag, const WCHAR *name) {
    WCHAR v[MAX_PATH];
    DWORD r;
    SetLastError(0);
    r = GetEnvironmentVariableW(name, v, MAX_PATH);
    printf("drv %s ", tag);
    q_w(name);
    printf(" ret=%u err=%u ", r, GetLastError());
    q_w(r ? v : L"");
    printf("\n");
}

static void dr_env(const char *tag) {
    WCHAR *block = GetEnvironmentStringsW(), *p;
    int index = 0;
    printf("dre %s", tag);
    for (p = block; *p; p += lstrlenW(p) + 1, index++)
        if (*p == '=') { printf(" %d:", index); q_w(p); }
    printf("\n");
    FreeEnvironmentStringsW(block);
}

static void dr_crt_env(const char *tag) {
    char **e;
    int all = 0, eq = 0;
    for (e = _environ; e && *e; e++) {
        all++;
        if (**e == '=') { eq++; printf("drt %s entry ", tag); q_a(*e); printf("\n"); }
    }
    printf("drt %s environ=%d with_eq=%d getenv(=C:)=", tag, all, eq);
    q_a(getenv("=C:"));
    printf(" getenv(=X:)=");
    q_a(getenv("=X:"));
    printf("\n");
}

static void dr_find(const char *tag, const WCHAR *p) {
    WIN32_FIND_DATAW fd;
    HANDLE f;
    SetLastError(0);
    f = FindFirstFileW(p, &fd);
    printf("drf %s ", tag);
    q_w(p);
    printf(" %s err=%u", f != INVALID_HANDLE_VALUE ? "ok" : "fail", GetLastError());
    if (f != INVALID_HANDLE_VALUE) {
        do { putchar(' '); q_w(fd.cFileName); } while (FindNextFileW(f, &fd));
        FindClose(f);
    }
    printf("\n");
}

static void dr_attr_open(const char *tag, const WCHAR *p) {
    DWORD a, e;
    HANDLE h;
    SetLastError(0);
    a = GetFileAttributesW(p);
    e = GetLastError();
    printf("dra %s ", tag);
    q_w(p);
    printf(" attr=%08x err=%u\n", a, e);
    SetLastError(0);
    h = CreateFileW(p, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    e = GetLastError();
    printf("dro %s ", tag);
    q_w(p);
    if (h != INVALID_HANDLE_VALUE) {
        WCHAR name[MAX_PATH];
        DWORD n = GetFinalPathNameByHandleW(h, name, MAX_PATH, 0);
        printf(" ok ");
        q_w(n ? name : L"");
        CloseHandle(h);
    } else {
        printf(" fail err=%u", e);
    }
    printf("\n");
}

static void dr_cd(const char *tag, const WCHAR *p) {
    WCHAR cur[MAX_PATH];
    BOOL ok;
    DWORD e;
    SetLastError(0);
    ok = SetCurrentDirectoryW(p);
    e = GetLastError();
    GetCurrentDirectoryW(MAX_PATH, cur);
    printf("drc %s ", tag);
    q_w(p);
    printf(" ret=%d err=%u cwd=", ok, e);
    q_w(cur);
    printf("\n");
}

static void dr_clear(void) {
    static const WCHAR *names[] = {L"=C:", L"=D:", L"=X:", L"=Q:"};
    int i;
    for (i = 0; i < 4; i++) SetEnvironmentVariableW(names[i], NULL);
}

static void dr_forms(const char *tag) {
    static const WCHAR *forms[] = {L"X:", L"X:SubDir", L"X:*.txt", L"X:..\\a", L"X:.", L"x:SubDir", L"X:inner.txt",
                                   L"C:", L"C:SubDir", L"C:..\\a", L"c:SubDir", L"D:", L"D:a", L"Q:", L"Q:a"};
    int i;
    for (i = 0; i < (int)(sizeof forms / sizeof forms[0]); i++) dr_full(tag, forms[i]);
}

static void dr_child(const char *tag, const WCHAR *dir) {
    WCHAR exe[MAX_PATH], line[MAX_PATH + 20];
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    BOOL ok;
    GetModuleFileNameW(NULL, exe, MAX_PATH);
    wsprintfW(line, L"\"%s\" child", exe);
    fflush(stdout);
    ok = CreateProcessW(exe, line, NULL, NULL, TRUE, 0, NULL, dir, &si, &pi);
    if (!ok) { printf("drk %s create failed err=%u\n", tag, GetLastError()); return; }
    WaitForSingleObject(pi.hProcess, 20000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    printf("drk %s done\n", tag);
}

static int child5(void) {
    WCHAR cur[MAX_PATH];
    setvbuf(stdout, NULL, _IONBF, 0);
    GetCurrentDirectoryW(MAX_PATH, cur);
    printf("drk child cwd=");
    q_w(cur);
    printf("\n");
    dr_env("child");
    dr_crt_env("child");
    dr_full("child", L"X:a");
    dr_full("child", L"C:a");
    return 0;
}

static void ord_make(const WCHAR *name) {
    WCHAR full[MAX_PATH];
    HANDLE h;
    wsprintfW(full, L"%s\\ord\\%s", ROOT, name);
    SetLastError(0);
    h = CreateFileW(full, GENERIC_WRITE, 0, NULL, CREATE_NEW, FILE_ATTRIBUTE_ARCHIVE, NULL);
    printf("mk ");
    q_w(name);
    printf(" %s err=%u\n", h != INVALID_HANDLE_VALUE ? "ok" : "fail", GetLastError());
    if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
}

static void dr_invalid(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r) {
    (void)e; (void)f; (void)file; (void)line; (void)r;
    printf("(invalid parameter) ");
}

static void round5(void) {
    WCHAR gone[MAX_PATH];
    _set_invalid_parameter_handler(dr_invalid);
    setvbuf(stdout, NULL, _IONBF, 0);
    /* What the process was started with, then none. */
    dr_env("start");
    dr_crt_env("start");
    dr_clear();
    SetCurrentDirectoryW(ROOT);
    dr_env("cleared");

    /* No `=X:`: each form, and the file calls on some. */
    dr_forms("none");
    dr_find("none", L"X:*.txt");
    dr_find("none", L"C:Sub*");
    dr_find("none", L"X:SubDir\\*.txt");
    dr_attr_open("none", L"X:SubDir");
    dr_attr_open("none", L"C:Plain.txt");
    dr_attr_open("none", L"X:Plain.txt");
    dr_attr_open("none", L"X:");
    dr_attr_open("none", L"C:");

    /* SetCurrentDirectoryW alone: does it set or read any `=X:`? */
    dr_cd("plain", L"X:\\SubDir");
    dr_var("plain", L"=X:");
    dr_var("plain", L"=C:");
    dr_env("plain");
    dr_full("plain", L"C:");
    dr_full("plain", L"C:a");
    dr_full("plain", L"X:");
    dr_full("plain", L"X:a");
    dr_cd("plain", L"C:");
    dr_cd("plain", L"X:");
    dr_cd("plain", L"D:");
    dr_cd("plain", L"X:SubDir");
    dr_cd("plain", L"C:lbdir1566");
    dr_var("plain", L"=X:");
    dr_var("plain", L"=C:");
    dr_var("plain", L"=D:");
    SetCurrentDirectoryW(ROOT);

    /* `=X:` given: each form against it. */
    SetEnvironmentVariableW(L"=X:", L"X:\\SubDir");
    dr_env("set");
    dr_forms("set");
    dr_find("set", L"X:*.txt");
    dr_find("set", L"X:*");
    dr_attr_open("set", L"X:inner.txt");
    dr_attr_open("set", L"X:");
    dr_cd("set", L"X:");
    dr_var("set", L"=X:");
    dr_var("set", L"=C:");
    dr_full("set", L"C:a");
    dr_cd("set", L"C:");
    dr_cd("set", L"X:\\");
    dr_full("set", L"X:a");
    dr_var("set", L"=X:");
    SetCurrentDirectoryW(ROOT);
    dr_full("set-after", L"X:a");
    /* What the variable may say. */
    SetEnvironmentVariableW(L"=X:", L"x:\\subdir");
    dr_full("lower", L"X:a");
    SetEnvironmentVariableW(L"=X:", L"X:\\SubDir\\");
    dr_full("slash", L"X:a");
    dr_full("slash", L"X:");
    SetEnvironmentVariableW(L"=X:", L"C:\\Windows");
    dr_full("otherdrive", L"X:a");
    dr_cd("otherdrive", L"X:");
    SetCurrentDirectoryW(ROOT);
    SetEnvironmentVariableW(L"=X:", L"junk");
    dr_full("junk", L"X:a");
    dr_cd("junk", L"X:");
    SetCurrentDirectoryW(ROOT);
    SetEnvironmentVariableW(L"=X:", L"X:SubDir");
    dr_full("relative", L"X:a");
    SetEnvironmentVariableW(L"=X:", L"\\\\?\\X:\\SubDir");
    dr_full("prefixed", L"X:a");
    SetEnvironmentVariableW(L"=X:", NULL);
    SetEnvironmentVariableW(L"=x:", L"X:\\SubDir");
    dr_env("lowername");
    dr_full("lowername", L"X:a");
    dr_clear();
    SetEnvironmentVariableW(L"=x:", NULL);
    SetEnvironmentVariableW(L"=C:", L"C:\\Windows");
    dr_full("cvar", L"C:a");
    dr_full("cvar", L"C:");
    dr_cd("cvar", L"X:\\");
    dr_full("cvar-away", L"C:a");
    dr_cd("cvar-away", L"C:");
    SetCurrentDirectoryW(ROOT);
    dr_clear();

    /* `=X:` naming a folder since removed; a drive there is not. */
    wsprintfW(gone, L"%s\\gone", ROOT);
    CreateDirectoryW(gone, NULL);
    SetEnvironmentVariableW(L"=X:", L"X:\\gone");
    RemoveDirectoryW(gone);
    dr_full("gone", L"X:");
    dr_full("gone", L"X:a");
    dr_find("gone", L"X:*");
    dr_attr_open("gone", L"X:a");
    dr_cd("gone", L"X:");
    SetCurrentDirectoryW(ROOT);
    dr_clear();
    SetEnvironmentVariableW(L"=Q:", L"Q:\\foo");
    dr_full("nodrive", L"Q:a");
    dr_find("nodrive", L"Q:*");
    dr_cd("nodrive", L"Q:");
    dr_cd("nodrive", L"Q:\\");
    SetEnvironmentVariableW(L"=Q:", NULL);
    dr_full("nodrive-none", L"Q:a");
    dr_find("nodrive-none", L"Q:*");
    dr_cd("nodrive-none", L"Q:");
    SetCurrentDirectoryW(ROOT);
    dr_clear();

    /* The C runtime's. */
    {
        WCHAR buf[MAX_PATH], *r;
        int d;
        static const int drives[] = {0, 3, 4, 17, 24};
        FILE *f;
        printf("drt chdir X:\\SubDir ret=%d\n", _wchdir(L"X:\\SubDir"));
        dr_var("crt", L"=X:");
        dr_var("crt", L"=C:");
        for (d = 0; d < 5; d++) {
            errno = 0;
            r = _wgetdcwd(drives[d], buf, MAX_PATH);
            printf("drt getdcwd %d ", drives[d]);
            q_w(r ? buf : L"(null)");
            printf(" errno=%d\n", errno);
        }
        r = _wfullpath(buf, L"X:a", MAX_PATH);
        printf("drt fullpath X:a ");
        q_w(r ? buf : L"(null)");
        printf("\n");
        r = _wfullpath(buf, L"C:a", MAX_PATH);
        printf("drt fullpath C:a ");
        q_w(r ? buf : L"(null)");
        printf("\n");
        printf("drt chdir C: ret=%d\n", _wchdir(L"C:"));
        GetCurrentDirectoryW(MAX_PATH, buf);
        printf("drt cwd ");
        q_w(buf);
        printf("\n");
        dr_var("crt", L"=C:");
        dr_var("crt", L"=X:");
        printf("drt chdir ROOT ret=%d\n", _wchdir(ROOT));
        dr_var("crt", L"=C:");
        f = _wfopen(L"X:inner.txt", L"rb");
        printf("drt fopen X:inner.txt %s\n", f ? "ok" : "fail");
        if (f) fclose(f);
        printf("drt chdrive 24 ret=%d getdrive=%d\n", _chdrive(24), _getdrive());
        GetCurrentDirectoryW(MAX_PATH, buf);
        printf("drt cwd ");
        q_w(buf);
        printf("\n");
        dr_env("crt");
        SetCurrentDirectoryW(ROOT);
    }

    /* A child: what it inherits. */
    dr_clear();
    SetEnvironmentVariableW(L"=X:", L"X:\\SubDir");
    dr_child("inherit", NULL);
    dr_child("dir-X:", L"X:");
    dr_child("dir-C:", L"C:");
    dr_clear();
    dr_child("cleared", NULL);
    SetCurrentDirectoryW(ROOT);

    /* #1587: the order NTFS lists names in. */
    {
        static const WCHAR *names[] = {
            L"a", L"B", L"c", L"_a", L"-a", L"[a", L"]a", L"^a", L"`a", L"{a", L"~a", L"!a", L"#a", L"+a", L" a",
            L"0", L"10", L"9", L"2a", L"aa", L"aZ", L"a_", L"a-", L"a0", L"a.b", L"\x00e9", L"\x00c8", L"f", L"Z",
            L"\x00df", L"\x00ff", L"\x0131x", L"\x017fx", L"\x03c2x", L"\x00b5x", L"\x01c5x", L"\xff41", L"\xff22",
            L"\xd83d\xde00", L"\xd801\xdc28", L"\xe000", L"\x4e00", L"\x0410", L"\x0430b", L"\x212a", L"k",
        };
        /* Pairs: the second made after the first (80: the same name). */
        static const WCHAR *pairs[][2] = {
            {L"\x03c2p", L"\x03c3p"}, {L"\x0131p", L"Ip"}, {L"\x017fp", L"Sp"}, {L"\x00b5p", L"\x039cp"},
            {L"\x00dfp", L"\x1e9ep"}, {L"\x00ffp", L"\x0178p"}, {L"\x01c5p", L"\x01c4p"}, {L"\x01c6p", L"\x01c5q"},
            {L"\xd801\xdc28p", L"\xd801\xdc00p"}, {L"\xff41p", L"\xff21p"}, {L"\x212ap", L"kp"}, {L"\x212bp", L"\x00e5p"},
            {L"\x00e9p", L"\x00c9p"}, {L"\x0101p", L"\x0100p"}, {L"\x1f00p", L"\x1f08p"}, {L"\x24d0p", L"\x24b6p"},
            {L"\x2170p", L"\x2160p"}, {L"\x0561p", L"\x0531p"}, {L"\x10d0p", L"\x1c90p"}, {L"\x13f8p", L"\x13f0p"},
        };
        WCHAR dir[MAX_PATH];
        int i;
        wsprintfW(dir, L"%s\\ord", ROOT);
        CreateDirectoryW(dir, NULL);
        for (i = 0; i < (int)(sizeof names / sizeof names[0]); i++) ord_make(names[i]);
        {
            WIN32_FIND_DATAW fd;
            WCHAR pat[MAX_PATH];
            HANDLE f;
            wsprintfW(pat, L"%s\\*", dir);
            f = FindFirstFileW(pat, &fd);
            printf("ord");
            if (f != INVALID_HANDLE_VALUE) {
                do { putchar(' '); q_w(fd.cFileName); } while (FindNextFileW(f, &fd));
                FindClose(f);
            }
            printf("\n");
        }
        cleanup(dir);
        CreateDirectoryW(dir, NULL);
        for (i = 0; i < (int)(sizeof pairs / sizeof pairs[0]); i++) {
            ord_make(pairs[i][0]);
            ord_make(pairs[i][1]);
        }
        cleanup(dir);
    }
}
