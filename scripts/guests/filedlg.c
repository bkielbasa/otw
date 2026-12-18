/* FILEDLG.EXE (64-bit) and FILEDLG32.EXE (32-bit): what the common file
 * dialogs do for a program that hooks them (#740). Its hooks drive the
 * dialogs themselves (CDM_SETCONTROLTEXT, then a posted IDOK), so no
 * input is needed beyond the dialogs being allowed up.
 *
 *   multi     GetOpenFileNameW, Explorer-style, OFN_ENABLEHOOK |
 *             OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST: WM_INITDIALOG's
 *             lParam, the CDN_* notifications in order, CDM_GETFOLDERPATH,
 *             CDM_HIDECONTROL, CDM_GETSPEC and lpstrFile at CDN_FILEOK;
 *             "a.txt" "b.txt" come back as the folder and two names, and
 *             the current directory is their folder.
 *   reject    the hook refuses CDN_FILEOK once (DWLP_MSGRESULT 1), the
 *             dialog stays; OFN_NOCHANGEDIR keeps the current directory.
 *   small     GetSaveFileNameA with an lpstrFile of 8: FALSE,
 *             FNERR_BUFFERTOOSMALL and the size needed in its first WORD.
 *   old       GetOpenFileNameA, old style (a hook, several files, no
 *             OFN_EXPLORER): the hook is the dialog's procedure,
 *             CDM_GETFILEPATH fails, FILEOKSTRING comes, the names are
 *             space-separated after the folder.
 *   template  GetOpenFileNameW with OFN_ENABLETEMPLATEHANDLE: the
 *             template's static is below the standard controls.
 *
 * Each line: "CASE WORD VALUE" (numbers in hex, text as is); "done" last. */
#include "win.h"

typedef unsigned short WCHAR;
typedef const WCHAR *LPCWSTR;
typedef WCHAR *LPWSTR;
typedef char *LPSTR;
typedef UINT_PTR(WINAPI *HOOKPROC)(HWND, UINT, WPARAM, LPARAM);

typedef struct {
    DWORD lStructSize;
    HWND hwndOwner;
    HINSTANCE hInstance;
    const void *lpstrFilter;
    void *lpstrCustomFilter;
    DWORD nMaxCustFilter;
    DWORD nFilterIndex;
    void *lpstrFile;
    DWORD nMaxFile;
    void *lpstrFileTitle;
    DWORD nMaxFileTitle;
    const void *lpstrInitialDir;
    const void *lpstrTitle;
    DWORD Flags;
    WORD nFileOffset;
    WORD nFileExtension;
    const void *lpstrDefExt;
    LPARAM lCustData;
    HOOKPROC lpfnHook;
    const void *lpTemplateName;
    void *pvReserved;
    DWORD dwReserved;
    DWORD FlagsEx;
} OPENFILENAME;

typedef struct {
    HWND hwndFrom;
    UINT_PTR idFrom;
    UINT code;
} NMHDR;

typedef struct {
    NMHDR hdr;
    OPENFILENAME *lpOFN;
    void *pszFile;
} OFNOTIFY;

IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT BOOL WINAPI CreateDirectoryA(LPCSTR, void *);
IMPORT HANDLE WINAPI CreateFileA(LPCSTR, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
IMPORT BOOL WINAPI CloseHandle(HANDLE);
IMPORT DWORD WINAPI GetCurrentDirectoryA(DWORD, LPSTR);
IMPORT BOOL WINAPI SetCurrentDirectoryA(LPCSTR);
IMPORT BOOL WINAPI GetOpenFileNameW(OPENFILENAME *);
IMPORT BOOL WINAPI GetOpenFileNameA(OPENFILENAME *);
IMPORT BOOL WINAPI GetSaveFileNameA(OPENFILENAME *);
IMPORT DWORD WINAPI CommDlgExtendedError(void);
IMPORT LRESULT WINAPI SendMessageW(HWND, UINT, WPARAM, LPARAM);
IMPORT LRESULT WINAPI SendMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI PostMessageW(HWND, UINT, WPARAM, LPARAM);
IMPORT BOOL WINAPI PostMessageA(HWND, UINT, WPARAM, LPARAM);
IMPORT HWND WINAPI GetParent(HWND);
IMPORT HWND WINAPI GetDlgItem(HWND, int);
IMPORT BOOL WINAPI IsWindowVisible(HWND);
IMPORT BOOL WINAPI GetWindowRect(HWND, RECT *);
IMPORT BOOL WINAPI SetDlgItemTextA(HWND, int, LPCSTR);
IMPORT UINT WINAPI RegisterWindowMessageA(LPCSTR);
#ifdef _WIN64
IMPORT LONG_PTR WINAPI SetWindowLongPtrW(HWND, int, LONG_PTR);
#define SET_MSG_RESULT(dlg, value) SetWindowLongPtrW(dlg, 0, value)
#else
IMPORT LONG WINAPI SetWindowLongW(HWND, int, LONG);
#define SET_MSG_RESULT(dlg, value) SetWindowLongW(dlg, 0, value)
#endif

#define WM_INITDIALOG 0x0110
#define WM_COMMAND 0x0111
#define WM_NOTIFY 0x004E
#define IDOK 1
#define IDCANCEL 2
#define OFN_HIDEREADONLY 0x4
#define OFN_NOCHANGEDIR 0x8
#define OFN_ENABLEHOOK 0x20
#define OFN_ENABLETEMPLATEHANDLE 0x80
#define OFN_ALLOWMULTISELECT 0x200
#define OFN_PATHMUSTEXIST 0x800
#define OFN_FILEMUSTEXIST 0x1000
#define OFN_EXPLORER 0x80000
#define CDN_INITDONE ((UINT)-601)
#define CDN_SELCHANGE ((UINT)-602)
#define CDN_FOLDERCHANGE ((UINT)-603)
#define CDN_FILEOK ((UINT)-606)
#define CDM_GETSPEC 0x464
#define CDM_GETFILEPATH 0x465
#define CDM_GETFOLDERPATH 0x466
#define CDM_SETCONTROLTEXT 0x468
#define CDM_HIDECONTROL 0x469
#define edt1 0x480
#define cmb1 0x470
#define WS_CHILD 0x40000000
#define DS_3DLOOK 0x4
#define DS_CONTROL 0x400

void *memset(void *d, int c, UINT_PTR n) {
    BYTE *p = d;
    while (n--) *p++ = (BYTE)c;
    return d;
}
void *memcpy(void *d, const void *s, UINT_PTR n) {
    BYTE *p = d;
    const BYTE *q = s;
    while (n--) *p++ = *q++;
    return d;
}

static const char *case_name = "";

static void out(const char *text, int length) {
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), text, (DWORD)length, &written, 0);
}

/* "CASE WORD TEXT". */
static void say_text(const char *word, const char *text) {
    char line[600];
    int used = 0;
    for (const char *r = case_name; *r; r++) line[used++] = *r;
    line[used++] = ' ';
    while (*word) line[used++] = *word++;
    line[used++] = ' ';
    while (*text && used < 590) line[used++] = *text++;
    line[used++] = '\n';
    out(line, used);
}

/* "CASE WORD X", X in hex. */
static void say(const char *word, UINT_PTR value) {
    char digits[24];
    char text[24];
    int n = 0, used = 0;
    do {
        digits[n++] = "0123456789abcdef"[value & 0xF];
        value >>= 4;
    } while (value);
    while (n) text[used++] = digits[--n];
    text[used] = 0;
    say_text(word, text);
}

/* UTF-16 text as ASCII ('?' past it), NUL shown as '|' up to `units`. */
static void say_wide(const char *word, const WCHAR *text, int units) {
    char line[520];
    int used = 0;
    for (int i = 0; (units < 0 ? text[i] != 0 : i < units) && used < 510; i++) {
        line[used++] = text[i] == 0 ? '|' : text[i] < 0x80 ? (char)text[i] : '?';
    }
    line[used] = 0;
    say_text(word, line);
}

/* The strings of a NUL-separated list up to the empty one, as "a|b|". */
static void say_list(const char *word, const void *list, int wide) {
    char line[520];
    int used = 0;
    if (wide) {
        const WCHAR *p = list;
        while (*p && used < 500) {
            while (*p) line[used++] = *p < 0x80 ? (char)*p : '?', p++;
            line[used++] = '|';
            p++;
        }
    } else {
        const char *p = list;
        while (*p && used < 500) {
            while (*p) line[used++] = *p++;
            line[used++] = '|';
            p++;
        }
    }
    line[used] = 0;
    say_text(word, line);
}

static void say_directory(void) {
    char dir[260];
    GetCurrentDirectoryA(260, dir);
    say_text("cwd", dir);
}

static void make_file(const char *path) {
    HANDLE file = CreateFileA(path, 0x40000000, 0, 0, 2, 0x80, 0);
    CloseHandle(file);
}

static const WCHAR FILTER_W[] = L"Text\0*.txt\0All\0*.*\0";
static const char FILTER_A[] = "Text\0*.txt\0All\0*.*\0";
static OPENFILENAME ofn;
static WCHAR file_w[1024];
static char file_a[1024];
static int file_oks;

/* multi: Explorer-style, several files. */
static UINT_PTR WINAPI hook_multi(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    HWND parent = GetParent(dlg);
    WCHAR text[260];
    if (msg == WM_INITDIALOG) say("init-lparam-is-ofn", (OPENFILENAME *)lparam == &ofn);
    if (msg != WM_NOTIFY) return 0;
    OFNOTIFY *note = (OFNOTIFY *)lparam;
    switch (note->hdr.code) {
    case CDN_INITDONE:
        say("initdone-from-parent", note->hdr.hwndFrom == parent && note->lpOFN == &ofn);
        say("folder-size", (UINT)SendMessageW(parent, CDM_GETFOLDERPATH, 260, (LPARAM)text));
        say_wide("folder", text, -1);
        SendMessageW(parent, CDM_HIDECONTROL, cmb1, 0);
        say("types-visible", IsWindowVisible(GetDlgItem(parent, cmb1)));
        SendMessageW(parent, CDM_SETCONTROLTEXT, edt1, (LPARAM)L"\"a.txt\" \"b.txt\"");
        PostMessageW(parent, WM_COMMAND, IDOK, 0);
        break;
    case CDN_FOLDERCHANGE:
        say("folderchange", 1);
        break;
    case CDN_SELCHANGE:
        say("selchange", 1);
        break;
    case CDN_FILEOK:
        SendMessageW(parent, CDM_GETSPEC, 260, (LPARAM)text);
        say_wide("fileok-spec", text, -1);
        say_list("fileok-file", note->lpOFN->lpstrFile, 1);
        break;
    }
    return 0;
}

static void case_multi(void) {
    case_name = "multi";
    memset(&ofn, 0, sizeof ofn);
    memset(file_w, 0, sizeof file_w);
    ofn.lStructSize = sizeof ofn;
    ofn.lpstrFilter = FILTER_W;
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file_w;
    ofn.nMaxFile = 1024;
    ofn.lpstrInitialDir = L"C:\\FDTEST";
    ofn.Flags = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY;
    ofn.lpfnHook = hook_multi;
    BOOL chosen = GetOpenFileNameW(&ofn);
    say("result", chosen);
    say_list("file", file_w, 1);
    say("offset", ofn.nFileOffset);
    say("pathmustexist", (ofn.Flags & OFN_PATHMUSTEXIST) != 0);
    say_directory();
}

/* reject: CDN_FILEOK refused once. */
static UINT_PTR WINAPI hook_reject(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    HWND parent = GetParent(dlg);
    if (msg != WM_NOTIFY) return 0;
    OFNOTIFY *note = (OFNOTIFY *)lparam;
    if (note->hdr.code == CDN_INITDONE) {
        SendMessageW(parent, CDM_SETCONTROLTEXT, edt1, (LPARAM)L"a");
        PostMessageW(parent, WM_COMMAND, IDOK, 0);
    }
    if (note->hdr.code == CDN_FILEOK && ++file_oks == 1) {
        say("refused", 1);
        SET_MSG_RESULT(dlg, 1);
        PostMessageW(parent, WM_COMMAND, IDOK, 0);
        return 1;
    }
    return 0;
}

static void case_reject(void) {
    case_name = "reject";
    SetCurrentDirectoryA("C:\\");
    memset(&ofn, 0, sizeof ofn);
    memset(file_w, 0, sizeof file_w);
    ofn.lStructSize = sizeof ofn;
    ofn.lpstrFilter = FILTER_W;
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file_w;
    ofn.nMaxFile = 1024;
    ofn.lpstrInitialDir = L"C:\\FDTEST";
    ofn.lpstrDefExt = L"txt";
    ofn.Flags = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_HIDEREADONLY;
    ofn.lpfnHook = hook_reject;
    BOOL chosen = GetOpenFileNameW(&ofn);
    say("result", chosen);
    say("fileoks", (UINT_PTR)file_oks);
    say_wide("file", file_w, -1);
    say("offsets", (UINT_PTR)ofn.nFileOffset << 8 | ofn.nFileExtension);
    say_directory();
}

/* small: an lpstrFile of 8. */
static UINT_PTR WINAPI hook_small(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    HWND parent = GetParent(dlg);
    if (msg == WM_NOTIFY && ((OFNOTIFY *)lparam)->hdr.code == CDN_INITDONE) {
        SendMessageA(parent, CDM_SETCONTROLTEXT, edt1, (LPARAM) "long_name.txt");
        PostMessageA(parent, WM_COMMAND, IDOK, 0);
    }
    return 0;
}

static void case_small(void) {
    case_name = "small";
    memset(&ofn, 0, sizeof ofn);
    memset(file_a, 0, sizeof file_a);
    ofn.lStructSize = sizeof ofn;
    ofn.lpstrFilter = FILTER_A;
    ofn.lpstrFile = file_a;
    ofn.nMaxFile = 8;
    ofn.lpstrInitialDir = "C:\\FDTEST";
    ofn.Flags = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY;
    ofn.lpfnHook = hook_small;
    BOOL chosen = GetSaveFileNameA(&ofn);
    say("result", chosen);
    say("error", CommDlgExtendedError());
    say("needed", *(WORD *)file_a);
}

/* old: the old-style dialog, its hook its procedure. */
static UINT file_ok_message;

static UINT_PTR WINAPI hook_old(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    if (msg == WM_INITDIALOG) {
        say("init-lparam-is-ofn", (OPENFILENAME *)lparam == &ofn);
        say("getfilepath", (UINT)SendMessageA(dlg, CDM_GETFILEPATH, 0, 0));
        SetDlgItemTextA(dlg, edt1, "\"a.txt\" \"c.log\"");
        PostMessageA(dlg, WM_COMMAND, IDOK, 0);
        return 1;
    }
    if (msg == file_ok_message) {
        say("fileokstring", (OPENFILENAME *)lparam == &ofn);
        return 0;
    }
    return 0;
}

static void case_old(void) {
    case_name = "old";
    file_ok_message = RegisterWindowMessageA("commdlg_FileNameOK");
    memset(&ofn, 0, sizeof ofn);
    memset(file_a, 0, sizeof file_a);
    ofn.lStructSize = sizeof ofn;
    ofn.lpstrFilter = FILTER_A;
    ofn.nFilterIndex = 2;
    ofn.lpstrFile = file_a;
    ofn.nMaxFile = 1024;
    ofn.lpstrInitialDir = "C:\\FDTEST";
    ofn.Flags = OFN_ENABLEHOOK | OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY;
    ofn.lpfnHook = hook_old;
    BOOL chosen = GetOpenFileNameA(&ofn);
    say("result", chosen);
    say_text("file", file_a);
    say("offset", ofn.nFileOffset);
}

/* template: a DLGTEMPLATE of one static, 200 x 30 units. */
static struct {
    DWORD style, ex_style;
    WORD count;
    short x, y, cx, cy;
    WORD menu, class_, title;
    DWORD item_style, item_ex;
    short ix, iy, icx, icy;
    WORD id;
    WORD class_ord[2];
    WCHAR text[8];
    WORD extra;
} __attribute__((aligned(4))) dialog_template = {
    WS_CHILD | DS_3DLOOK | DS_CONTROL, 0, 1, 0, 0, 200, 30, 0, 0, 0,
    WS_CHILD | WS_VISIBLE, 0, 5, 5, 60, 10, 0x500, {0xFFFF, 0x0082}, L"Preview", 0,
};

static UINT_PTR WINAPI hook_template(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    HWND parent = GetParent(dlg);
    if (msg == WM_NOTIFY && ((OFNOTIFY *)lparam)->hdr.code == CDN_INITDONE) {
        RECT ours, ok;
        HWND preview = GetDlgItem(dlg, 0x500);
        say("preview", preview != 0);
        GetWindowRect(preview, &ours);
        GetWindowRect(GetDlgItem(parent, IDOK), &ok);
        say("preview-below-ok", ours.top > ok.bottom);
        PostMessageW(parent, WM_COMMAND, IDCANCEL, 0);
    }
    return 0;
}

static void case_template(void) {
    case_name = "template";
    memset(&ofn, 0, sizeof ofn);
    memset(file_w, 0, sizeof file_w);
    ofn.lStructSize = sizeof ofn;
    ofn.hInstance = (HINSTANCE)&dialog_template;
    ofn.lpstrFile = file_w;
    ofn.nMaxFile = 1024;
    ofn.lpstrInitialDir = L"C:\\FDTEST";
    ofn.Flags = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_ENABLETEMPLATEHANDLE | OFN_HIDEREADONLY;
    ofn.lpfnHook = hook_template;
    BOOL chosen = GetOpenFileNameW(&ofn);
    say("result", chosen);
    say("error", CommDlgExtendedError());
}

void start(void) {
    CreateDirectoryA("C:\\FDTEST", 0);
    make_file("C:\\FDTEST\\a.txt");
    make_file("C:\\FDTEST\\b.txt");
    make_file("C:\\FDTEST\\c.log");
    SetCurrentDirectoryA("C:\\");
    case_multi();
    case_reject();
    case_small();
    case_old();
    case_template();
    case_name = "end";
    say("done", 0);
    ExitProcess(0);
}
