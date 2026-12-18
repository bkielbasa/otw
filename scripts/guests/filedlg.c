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
 *   idlist    CDM_GETFOLDERIDLIST: the folder's item ID list, which
 *             SHGetPathFromIDListW reads back (#748).
 *   readonly  GetSaveFileNameW with OFN_NOREADONLYRETURN over a
 *             read-only file: a message box ("This file is set to
 *             read-only."), which a timer answers; the dialog stays up and
 *             the next name is taken (#748).
 *   share     a file this program has open without sharing: the hook
 *             gets CDN_SHAREVIOLATION (pszFile the file) and takes it with
 *             OFN_SHARENOWARN; with OFN_SHAREAWARE nothing is asked (#748).
 *   old31     GetOpenFileNameA with an old-style template (Windows 3.1's
 *             controls: lst1, lst2, stc1, cmb1, cmb2) and several files:
 *             the template is the dialog, lst1 lists the files, stc1 the
 *             folder; a name with a space comes back as its 8.3 name,
 *             which opens the file (#748).
 *   item      IFileOpenDialog with an IFileDialogEvents sink: the folder
 *             and type events as it comes up, its window through
 *             IOleWindow; OnFileOk while it is up, GetResult the choice,
 *             S_FALSE once keeps it up for another name (#749).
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
IMPORT BOOL WINAPI SetFileAttributesA(LPCSTR, DWORD);
IMPORT UINT WINAPI GetDlgItemTextA(HWND, int, LPSTR, int);
IMPORT BOOL WINAPI SetDlgItemTextW(HWND, int, LPCWSTR);
IMPORT HWND WINAPI GetActiveWindow(void);
IMPORT UINT_PTR WINAPI SetTimer(HWND, UINT_PTR, UINT, void *);
IMPORT BOOL WINAPI KillTimer(HWND, UINT_PTR);
IMPORT BOOL WINAPI GetSaveFileNameW(OPENFILENAME *);
IMPORT BOOL WINAPI SHGetPathFromIDListW(const void *, WCHAR *);
typedef struct {
    DWORD a;
    WORD b, c;
    BYTE d[8];
} GUID;
typedef long HRESULT;
IMPORT HRESULT WINAPI CoInitialize(void *);
IMPORT HRESULT WINAPI CoCreateInstance(const GUID *, void *, DWORD, const GUID *, void **);
IMPORT HRESULT WINAPI SHCreateItemFromParsingName(LPCWSTR, void *, const GUID *, void **);
IMPORT void WINAPI CoTaskMemFree(void *);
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
#define CDM_GETFOLDERIDLIST 0x467
#define OFN_SHAREAWARE 0x4000
#define OFN_NOREADONLYRETURN 0x8000
#define OFN_ENABLETEMPLATE 0x40
#define CDN_SHAREVIOLATION ((UINT)-604)
#define OFN_SHARENOWARN 1
#define LB_GETCOUNT 0x018B
#define lst1 0x460
#define lst2 0x461
#define stc1 0x440
#define cmb2 0x471
#define WS_POPUP 0x80000000
#define WS_CAPTION 0x00C00000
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

/* A file made only if it is not there (CREATE_NEW). */
static void make_new_file(const char *path) {
    HANDLE file = CreateFileA(path, 0x40000000, 0, 0, 1, 0x80, 0);
    if (file != (HANDLE)(LONG_PTR)-1) CloseHandle(file);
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
        {
            BYTE list[512];
            WCHAR path[260];
            UINT size = (UINT)SendMessageW(parent, CDM_GETFOLDERIDLIST, 0, 0);
            UINT copied = (UINT)SendMessageW(parent, CDM_GETFOLDERIDLIST, sizeof list, (LPARAM)list);
            case_name = "idlist";
            say("same-size", size > 2 && size == copied);
            path[0] = 0;
            SHGetPathFromIDListW(list, path);
            say_wide("path", path, -1);
            case_name = "multi";
        }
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


/* readonly: a message box refuses ro.txt; a timer answers it and gives
 * the next name. */
static HWND file_dialog;
static int boxes;

static void WINAPI answer_box(HWND unused, UINT msg, UINT_PTR id, DWORD time) {
    (void)unused, (void)msg, (void)time;
    HWND active = GetActiveWindow();
    if (!active || active == file_dialog) return;
    KillTimer(0, id);
    boxes++;
    PostMessageW(active, WM_COMMAND, IDOK, 0);
    SetDlgItemTextW(file_dialog, edt1, L"b.txt");
    PostMessageW(file_dialog, WM_COMMAND, IDOK, 0);
}

static UINT_PTR WINAPI hook_readonly(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    if (msg != WM_NOTIFY) return 0;
    OFNOTIFY *note = (OFNOTIFY *)lparam;
    if (note->hdr.code == CDN_INITDONE) {
        file_dialog = GetParent(dlg);
        SendMessageW(file_dialog, CDM_SETCONTROLTEXT, edt1, (LPARAM)L"ro.txt");
        SetTimer(0, 0, 50, answer_box);
        PostMessageW(file_dialog, WM_COMMAND, IDOK, 0);
    }
    if (note->hdr.code == CDN_FILEOK) say_wide("fileok", note->lpOFN->lpstrFile, -1);
    return 0;
}

static void case_readonly(void) {
    case_name = "readonly";
    memset(&ofn, 0, sizeof ofn);
    memset(file_w, 0, sizeof file_w);
    ofn.lStructSize = sizeof ofn;
    ofn.lpstrFilter = FILTER_W;
    ofn.lpstrFile = file_w;
    ofn.nMaxFile = 1024;
    ofn.lpstrInitialDir = L"C:\\FDTEST";
    ofn.Flags = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_NOREADONLYRETURN | OFN_HIDEREADONLY;
    ofn.lpfnHook = hook_readonly;
    BOOL chosen = GetSaveFileNameW(&ofn);
    say("result", chosen);
    say("boxes", (UINT_PTR)boxes);
    say_wide("file", file_w, -1);
}

/* share: busy.txt open here with no sharing. */
static int violations;

static UINT_PTR WINAPI hook_share(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    HWND parent = GetParent(dlg);
    if (msg != WM_NOTIFY) return 0;
    OFNOTIFY *note = (OFNOTIFY *)lparam;
    if (note->hdr.code == CDN_INITDONE) {
        SendMessageW(parent, CDM_SETCONTROLTEXT, edt1, (LPARAM)L"busy.txt");
        PostMessageW(parent, WM_COMMAND, IDOK, 0);
    }
    if (note->hdr.code == CDN_SHAREVIOLATION) {
        violations++;
        say_wide("violation-file", note->pszFile, -1);
        SET_MSG_RESULT(dlg, OFN_SHARENOWARN);
        return 1;
    }
    return 0;
}

static void case_share(DWORD flags) {
    case_name = flags ? "shareaware" : "share";
    violations = 0;
    memset(&ofn, 0, sizeof ofn);
    memset(file_w, 0, sizeof file_w);
    ofn.lStructSize = sizeof ofn;
    ofn.lpstrFilter = FILTER_W;
    ofn.lpstrFile = file_w;
    ofn.nMaxFile = 1024;
    ofn.lpstrInitialDir = L"C:\\FDTEST";
    ofn.Flags = OFN_EXPLORER | OFN_ENABLEHOOK | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | flags;
    ofn.lpfnHook = hook_share;
    BOOL chosen = GetOpenFileNameW(&ofn);
    say("result", chosen);
    say("violations", (UINT_PTR)violations);
    say_wide("file", file_w, -1);
}

/* old31: Windows 3.1's Open dialog as a template: edt1, lst1, stc1,
 * lst2, cmb1, cmb2, OK, Cancel and a static of the program's. */
#define ITEM(style, x, y, cx, cy, id, cls) \
    {WS_CHILD | WS_VISIBLE | (style), 0, x, y, cx, cy, id, {0xFFFF, cls}, 0, 0}
typedef struct {
    DWORD style, ex_style;
    short x, y, cx, cy;
    WORD id;
    WORD class_ord[2];
    WORD text, extra;
} __attribute__((aligned(4))) TEMPLATE_ITEM;

static struct {
    DWORD style, ex_style;
    WORD count;
    short x, y, cx, cy;
    WORD menu, class_, title;
    TEMPLATE_ITEM items[9];
} __attribute__((aligned(4))) old_template = {
    WS_POPUP | WS_CAPTION, 0, 9, 0, 0, 280, 150, 0, 0, 0,
    {
        ITEM(0x00010000, 6, 16, 90, 12, edt1, 0x81),
        ITEM(0x10 | 0x40 | 0x1, 6, 32, 90, 68, lst1, 0x83),
        ITEM(0, 110, 18, 92, 9, stc1, 0x82),
        ITEM(0x10 | 0x40 | 0x1, 110, 32, 92, 68, lst2, 0x83),
        ITEM(0x3, 6, 114, 90, 36, cmb1, 0x85),
        ITEM(0x3 | 0x10 | 0x200, 110, 114, 92, 68, cmb2, 0x85),
        ITEM(0x00010001, 208, 6, 50, 14, IDOK, 0x80),
        ITEM(0x00010000, 208, 24, 50, 14, IDCANCEL, 0x80),
        ITEM(0, 6, 136, 60, 10, 0x500, 0x82),
    },
};

static UINT_PTR WINAPI hook_old31(HWND dlg, UINT msg, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    if (msg == WM_INITDIALOG) {
        char text[260];
        say("init-lparam-is-ofn", (OPENFILENAME *)lparam == &ofn);
        say("own-static", GetDlgItem(dlg, 0x500) != 0);
        say("folders-list", GetDlgItem(dlg, lst2) != 0);
        say("files", (UINT_PTR)SendMessageA(GetDlgItem(dlg, lst1), LB_GETCOUNT, 0, 0));
        GetDlgItemTextA(dlg, stc1, text, sizeof text);
        say_text("folder", text);
        GetDlgItemTextA(dlg, edt1, text, sizeof text);
        say_text("spec", text);
        SetDlgItemTextA(dlg, edt1, "\"my file.txt\" \"a.txt\"");
        PostMessageA(dlg, WM_COMMAND, IDOK, 0);
        return 1;
    }
    return 0;
}

static void case_old31(void) {
    case_name = "old31";
    memset(&ofn, 0, sizeof ofn);
    memset(file_a, 0, sizeof file_a);
    ofn.lStructSize = sizeof ofn;
    ofn.hInstance = (HINSTANCE)&old_template;
    ofn.lpstrFilter = FILTER_A;
    ofn.nFilterIndex = 2;
    ofn.lpstrFile = file_a;
    ofn.nMaxFile = 1024;
    ofn.lpstrInitialDir = "C:\\FDTEST";
    ofn.Flags = OFN_ENABLEHOOK | OFN_ENABLETEMPLATEHANDLE | OFN_ALLOWMULTISELECT | OFN_HIDEREADONLY;
    ofn.lpfnHook = hook_old31;
    BOOL chosen = GetOpenFileNameA(&ofn);
    say("result", chosen);
    say_text("file", file_a);
    /* The short name opens the file. */
    char path[300];
    int used = 0;
    for (const char *p = "C:\\FDTEST\\"; *p; p++) path[used++] = *p;
    for (const char *p = file_a + ofn.nFileOffset; *p && *p != ' '; p++) path[used++] = *p;
    path[used] = 0;
    HANDLE file = CreateFileA(path, 0x80000000, 1, 0, 3, 0x80, 0);
    say("short-opens", file != (HANDLE)(LONG_PTR)-1);
    if (file != (HANDLE)(LONG_PTR)-1) CloseHandle(file);
}

/* item: IFileOpenDialog and an IFileDialogEvents sink. */
static const GUID CLSID_FileOpenDialog = {0xDC1C5A9C, 0xE88A, 0x4DDE, {0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7}};
static const GUID IID_IFileOpenDialog = {0xD57C7288, 0xD4AD, 0x4768, {0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60}};
static const GUID IID_IShellItem = {0x43826D1E, 0xE718, 0x42EE, {0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE}};
static const GUID IID_IOleWindow = {0x00000114, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

typedef struct { void **vtbl; } OBJECT;
/* The method at `slot` of `object`, as a function of `type`. */
#define METHOD(object, slot, type) ((type)((OBJECT *)(object))->vtbl[slot])
typedef HRESULT(WINAPI *M0)(void *);
typedef HRESULT(WINAPI *M1)(void *, void *);
typedef HRESULT(WINAPI *M2)(void *, void *, void *);
typedef HRESULT(WINAPI *MU)(void *, UINT);
typedef HRESULT(WINAPI *MUP)(void *, UINT, void *);
typedef HRESULT(WINAPI *MUPP)(void *, UINT, void *, void *);
/* IFileDialog's: Show 3, SetFileTypes 4, Advise 7, SetFolder 12,
 * SetFileName 15, GetResult 20; IShellItem's GetDisplayName 5;
 * IOleWindow's GetWindow 3. */
enum { SHOW = 3, SET_FILE_TYPES = 4, ADVISE = 7, SET_FOLDER = 12, SET_FILE_NAME = 15, GET_RESULT = 20 };

static int item_counts[7]; /* FileOk, FolderChanging, FolderChange, SelectionChange, ShareViolation, TypeChange, Overwrite */

static void say_result(void *dialog, const char *word) {
    void *item = 0;
    WCHAR *path = 0;
    if (METHOD(dialog, GET_RESULT, M1)(dialog, &item) != 0 || !item) {
        say_text(word, "none");
        return;
    }
    METHOD(item, 5, MUP)(item, 0x80058000u, &path);
    say_wide(word, path, -1);
    CoTaskMemFree(path);
}

static HRESULT WINAPI sink_query(void *self, const GUID *iid, void **out) {
    (void)iid;
    *out = self;
    return 0;
}
static HRESULT WINAPI sink_ref(void *self) {
    (void)self;
    return 1;
}
static HRESULT WINAPI sink_file_ok(void *self, void *dialog) {
    (void)self;
    say_result(dialog, item_counts[0] == 0 ? "fileok-first" : "fileok-second");
    if (++item_counts[0] == 1) {
        /* Not this one: another name, OK again; the dialog stays up. */
        METHOD(dialog, SET_FILE_NAME, M1)(dialog, (void *)L"b.txt");
        PostMessageW(file_dialog, WM_COMMAND, IDOK, 0);
        return 1; /* S_FALSE */
    }
    return 0;
}
static HRESULT WINAPI sink_folder_changing(void *self, void *dialog, void *folder) {
    (void)self, (void)dialog, (void)folder;
    item_counts[1]++;
    return 0;
}
static HRESULT WINAPI sink_folder_change(void *self, void *dialog) {
    (void)self;
    if (item_counts[2]++ == 0) {
        void *window = 0;
        METHOD(dialog, 0, M2)(dialog, (void *)&IID_IOleWindow, &window);
        file_dialog = 0;
        if (window) METHOD(window, 3, M1)(window, &file_dialog);
        say("window", file_dialog != 0);
        METHOD(dialog, SET_FILE_NAME, M1)(dialog, (void *)L"a.txt");
        PostMessageW(file_dialog, WM_COMMAND, IDOK, 0);
    }
    return 0;
}
static HRESULT WINAPI sink_selection(void *self, void *dialog) {
    (void)self, (void)dialog;
    item_counts[3]++;
    return 0;
}
static HRESULT WINAPI sink_share(void *self, void *dialog, void *item, void *response) {
    (void)self, (void)dialog, (void)item, (void)response;
    item_counts[4]++;
    return 0;
}
static HRESULT WINAPI sink_type(void *self, void *dialog) {
    (void)self, (void)dialog;
    item_counts[5]++;
    return 0;
}
static HRESULT WINAPI sink_overwrite(void *self, void *dialog, void *item, void *response) {
    (void)self, (void)dialog, (void)item, (void)response;
    item_counts[6]++;
    return 0;
}
static void *sink_vtbl[] = {
    sink_query, sink_ref, sink_ref, sink_file_ok, sink_folder_changing, sink_folder_change,
    sink_selection, sink_share, sink_type, sink_overwrite,
};
static OBJECT sink = {sink_vtbl};

typedef struct {
    LPCWSTR name, spec;
} FILTERSPEC;
static const FILTERSPEC item_types[] = {{L"Text", L"*.txt"}, {L"All", L"*.*"}};

static void case_item(void) {
    case_name = "item";
    void *dialog = 0, *folder = 0;
    DWORD cookie = 0;
    CoInitialize(0);
    HRESULT hr = CoCreateInstance(&CLSID_FileOpenDialog, 0, 1, &IID_IFileOpenDialog, &dialog);
    say("created", hr == 0 && dialog != 0);
    if (!dialog) return;
    METHOD(dialog, SET_FILE_TYPES, MUP)(dialog, 2, (void *)item_types);
    SHCreateItemFromParsingName(L"C:\\FDTEST", 0, &IID_IShellItem, &folder);
    METHOD(dialog, SET_FOLDER, M1)(dialog, folder);
    METHOD(dialog, ADVISE, M2)(dialog, &sink, &cookie);
    hr = METHOD(dialog, SHOW, M1)(dialog, 0);
    say("show", (UINT)hr);
    say("fileoks", (UINT_PTR)item_counts[0]);
    say("folderchanging", (UINT_PTR)item_counts[1]);
    say("folderchange", (UINT_PTR)item_counts[2]);
    say("typechange", (UINT_PTR)item_counts[5]);
    say_result(dialog, "result");
}

void start(void) {
    CreateDirectoryA("C:\\FDTEST", 0);
    make_file("C:\\FDTEST\\a.txt");
    make_file("C:\\FDTEST\\b.txt");
    make_file("C:\\FDTEST\\c.log");
    make_file("C:\\FDTEST\\busy.txt");
    make_file("C:\\FDTEST\\my file.txt");
    /* (OTW keeps no attributes: the test made ro.txt read-only on its
     * drive.) */
    make_new_file("C:\\FDTEST\\ro.txt");
    SetFileAttributesA("C:\\FDTEST\\ro.txt", 1);
    SetCurrentDirectoryA("C:\\");
    case_multi();
    case_reject();
    case_small();
    case_old();
    case_template();
    case_readonly();
    HANDLE busy = CreateFileA("C:\\FDTEST\\busy.txt", 0x80000000, 0, 0, 3, 0x80, 0);
    case_share(0);
    case_share(OFN_SHAREAWARE);
    CloseHandle(busy);
    case_old31();
    case_item();
    case_name = "end";
    say("done", 0);
    ExitProcess(0);
}
