/* ATTRIB.EXE (64-bit) and ATTRIB32.EXE (32-bit): files' attributes
 * (#773) and 8.3 names (#772) as a program sees them, on a host drive or
 * on the bare-metal kernel's FAT32 drive C:.
 *
 *   attr   SetFileAttributes/GetFileAttributes(Ex)/FindFirstFile keep
 *          FILE_ATTRIBUTE_READONLY, HIDDEN and SYSTEM; a read-only file
 *          does not open for writing and is not deleted or replaced
 *          (ERROR_ACCESS_DENIED), CopyFile and MoveFile keep it, clearing
 *          it undoes that; a read-only folder still takes files.
 *   short  GetShortPathNameA/W, GetLongPathNameA/W, FindFirstFileA/W's
 *          cAlternateFileName, and a path naming a file by its 8.3 name.
 *
 * Each line: "CASE WORD VALUE" (numbers in hex, text as is); "done" last.
 * The lines go to standard output and to C:\ATTRTEST\RESULT64.LOG (or
 * RESULT32.LOG), read back from a bare-metal drive. */
#include "win.h"

typedef unsigned short WCHAR;
typedef const WCHAR *LPCWSTR;
typedef WCHAR *LPWSTR;
typedef char *LPSTR;

IMPORT HANDLE WINAPI GetStdHandle(DWORD);
IMPORT BOOL WINAPI WriteFile(HANDLE, const void *, DWORD, DWORD *, void *);
IMPORT BOOL WINAPI CreateDirectoryA(LPCSTR, void *);
IMPORT HANDLE WINAPI CreateFileA(LPCSTR, DWORD, DWORD, void *, DWORD, DWORD, HANDLE);
IMPORT BOOL WINAPI CloseHandle(HANDLE);
IMPORT BOOL WINAPI SetFileAttributesA(LPCSTR, DWORD);
IMPORT DWORD WINAPI GetFileAttributesA(LPCSTR);
IMPORT BOOL WINAPI GetFileAttributesExW(LPCWSTR, int, void *);
IMPORT BOOL WINAPI DeleteFileA(LPCSTR);
IMPORT BOOL WINAPI CopyFileA(LPCSTR, LPCSTR, BOOL);
IMPORT BOOL WINAPI MoveFileA(LPCSTR, LPCSTR);
IMPORT BOOL WINAPI MoveFileExA(LPCSTR, LPCSTR, DWORD);
IMPORT DWORD WINAPI GetLastError(void);
IMPORT void WINAPI SetLastError(DWORD);
IMPORT HANDLE WINAPI FindFirstFileA(LPCSTR, void *);
IMPORT HANDLE WINAPI FindFirstFileW(LPCWSTR, void *);
IMPORT BOOL WINAPI FindClose(HANDLE);
IMPORT DWORD WINAPI GetShortPathNameA(LPCSTR, LPSTR, DWORD);
IMPORT DWORD WINAPI GetShortPathNameW(LPCWSTR, LPWSTR, DWORD);
IMPORT DWORD WINAPI GetLongPathNameA(LPCSTR, LPSTR, DWORD);
IMPORT DWORD WINAPI GetLongPathNameW(LPCWSTR, LPWSTR, DWORD);

#define INVALID ((HANDLE)(LONG_PTR)-1)
#define MAXW 300
#define GENERIC_READ 0x80000000
#define GENERIC_WRITE 0x40000000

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
static HANDLE log_file;

static void out(const char *text, int length) {
    DWORD written;
    WriteFile(GetStdHandle((DWORD)-11), text, (DWORD)length, &written, 0);
    if (log_file != INVALID) WriteFile(log_file, text, (DWORD)length, &written, 0);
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
    line[used++] = '\r';
    line[used++] = '\n';
    out(line, used);
}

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

/* A wide string's ASCII. */
static void say_wide(const char *word, const WCHAR *text) {
    char narrow[300];
    int n = 0;
    while (text[n] && n < 299) {
        narrow[n] = (char)text[n];
        n++;
    }
    narrow[n] = 0;
    say_text(word, narrow);
}

static void widen(const char *text, WCHAR *wide) {
    while ((*wide++ = (BYTE)*text++)) {
    }
}

static void make_file(const char *path) {
    HANDLE file = CreateFileA(path, GENERIC_WRITE, 0, 0, 2, 0x80, 0);
    DWORD written;
    WriteFile(file, "data", 4, &written, 0);
    CloseHandle(file);
}

/* Whether a file opens (1), else the error. */
static void say_made(const char *word, const char *path, DWORD access, DWORD disposition) {
    SetLastError(0);
    HANDLE file = CreateFileA(path, access, 3, 0, disposition, 0x80, 0);
    if (file == INVALID) {
        say(word, 0x10000 | GetLastError());
    } else {
        CloseHandle(file);
        say(word, 1);
    }
}

static void say_open(const char *word, const char *path, DWORD access) {
    say_made(word, path, access, 3);
}

/* A call's result and, when it failed, its error ("0 5"). */
static void say_result(const char *word, BOOL done) {
    if (done) {
        say(word, 1);
    } else {
        say(word, 0x10000 | GetLastError());
    }
}

static void case_attr(void) {
    case_name = "attr";
    say("plain", GetFileAttributesA("C:\\ATTRTEST\\plain.txt"));
    say("folder", GetFileAttributesA("C:\\ATTRTEST\\Sub Folder"));
    say_result("set-ro", SetFileAttributesA("C:\\ATTRTEST\\ro.txt", 1));
    say("ro", GetFileAttributesA("C:\\ATTRTEST\\ro.txt"));
    DWORD data[9];
    WCHAR wide[MAXW];
    widen("C:\\ATTRTEST\\ro.txt", wide);
    data[0] = 0;
    GetFileAttributesExW(wide, 0, data);
    say("ro-ex", data[0]);
    BYTE find[600];
    HANDLE search = FindFirstFileA("C:\\ATTRTEST\\ro.txt", find);
    say("ro-find", search == INVALID ? 0xFFFFFFFF : *(DWORD *)find);
    if (search != INVALID) FindClose(search);
    say_open("ro-write", "C:\\ATTRTEST\\ro.txt", GENERIC_WRITE);
    say_open("ro-read", "C:\\ATTRTEST\\ro.txt", GENERIC_READ);
    SetLastError(0);
    say_result("ro-delete", DeleteFileA("C:\\ATTRTEST\\ro.txt"));
    say_result("ro-replace", MoveFileExA("C:\\ATTRTEST\\plain.txt", "C:\\ATTRTEST\\ro.txt", 1));
    say_result("ro-copy-over", CopyFileA("C:\\ATTRTEST\\plain.txt", "C:\\ATTRTEST\\ro.txt", 0));
    say_result("ro-copy", CopyFileA("C:\\ATTRTEST\\ro.txt", "C:\\ATTRTEST\\copy.txt", 0));
    say("copy", GetFileAttributesA("C:\\ATTRTEST\\copy.txt"));
    say_result("ro-move", MoveFileA("C:\\ATTRTEST\\copy.txt", "C:\\ATTRTEST\\moved.txt"));
    say("moved", GetFileAttributesA("C:\\ATTRTEST\\moved.txt"));
    say_result("set-hidden", SetFileAttributesA("C:\\ATTRTEST\\plain.txt", 2 | 4));
    say("hidden", GetFileAttributesA("C:\\ATTRTEST\\plain.txt"));
    search = FindFirstFileA("C:\\ATTRTEST\\pl*", find);
    say("hidden-find", search == INVALID ? 0xFFFFFFFF : *(DWORD *)find);
    if (search != INVALID) FindClose(search);
    say_result("set-normal", SetFileAttributesA("C:\\ATTRTEST\\ro.txt", 0x80));
    say("normal", GetFileAttributesA("C:\\ATTRTEST\\ro.txt"));
    say_open("normal-write", "C:\\ATTRTEST\\ro.txt", GENERIC_WRITE);
    say_result("normal-delete", DeleteFileA("C:\\ATTRTEST\\ro.txt"));
    SetFileAttributesA("C:\\ATTRTEST\\moved.txt", 0);
    say_result("moved-delete", DeleteFileA("C:\\ATTRTEST\\moved.txt"));
    say_result("set-folder-ro", SetFileAttributesA("C:\\ATTRTEST\\Sub Folder", 1));
    say("folder-ro", GetFileAttributesA("C:\\ATTRTEST\\Sub Folder"));
    say_made("in-ro-folder", "C:\\ATTRTEST\\Sub Folder\\in.txt", GENERIC_WRITE, 2);
    SetFileAttributesA("C:\\ATTRTEST\\Sub Folder", 0x10);
    say("folder-again", GetFileAttributesA("C:\\ATTRTEST\\Sub Folder"));
    SetFileAttributesA("C:\\ATTRTEST\\plain.txt", 0x20);
    say("missing", GetFileAttributesA("C:\\ATTRTEST\\none.txt") == 0xFFFFFFFF ? GetLastError() : 0);
}

static void case_short(void) {
    case_name = "short";
    char buffer[300];
    WCHAR wide[MAXW], wide_out[MAXW];
    DWORD n = GetShortPathNameA("C:\\ATTRTEST\\Long File Name.txt", buffer, sizeof buffer);
    say("a-length", n);
    say_text("a", buffer);
    widen("C:\\ATTRTEST\\Sub Folder\\in.txt", wide);
    n = GetShortPathNameW(wide, wide_out, MAXW);
    say("w-length", n);
    say_wide("w", wide_out);
    say("small", GetShortPathNameA("C:\\ATTRTEST\\Long File Name.txt", buffer, 5));
    GetShortPathNameA("C:\\ATTRTEST\\plain.txt", buffer, sizeof buffer);
    say_text("plain", buffer);
    SetLastError(0);
    say("missing", GetShortPathNameA("C:\\ATTRTEST\\No Such File.txt", buffer, sizeof buffer) | (GetLastError() << 16));
    n = GetLongPathNameA("C:\\ATTRTEST\\LONGFI~1.TXT", buffer, sizeof buffer);
    say("long-a-length", n);
    say_text("long-a", buffer);
    widen("c:\\attrtest\\subfol~1\\IN.TXT", wide);
    GetLongPathNameW(wide, wide_out, MAXW);
    say_wide("long-w", wide_out);
    BYTE find[600];
    HANDLE search = FindFirstFileA("C:\\ATTRTEST\\Long*", find);
    say_text("find-a", search == INVALID ? "-" : (char *)find + 44);
    say_text("find-a-alt", search == INVALID ? "-" : (char *)find + 304);
    if (search != INVALID) FindClose(search);
    widen("C:\\ATTRTEST\\Sub*", wide);
    search = FindFirstFileW(wide, find);
    say_wide("find-w", search == INVALID ? (const WCHAR *)L"-" : (const WCHAR *)(find + 44));
    say_wide("find-w-alt", search == INVALID ? (const WCHAR *)L"-" : (const WCHAR *)(find + 564));
    if (search != INVALID) FindClose(search);
    search = FindFirstFileA("C:\\ATTRTEST\\plain.txt", find);
    say("find-plain-alt", search == INVALID ? 0xFFFF : find[304]);
    if (search != INVALID) FindClose(search);
    say_open("open-short", "C:\\ATTRTEST\\LONGFI~1.TXT", GENERIC_READ);
    say_open("open-short-folder", "C:\\ATTRTEST\\SUBFOL~1\\in.txt", GENERIC_READ);
}

void start(void) {
    CreateDirectoryA("C:\\ATTRTEST", 0);
    CreateDirectoryA("C:\\ATTRTEST\\Sub Folder", 0);
    /* (Left by an earlier run: made writable to be made again.) */
    SetFileAttributesA("C:\\ATTRTEST\\ro.txt", 0x80);
    SetFileAttributesA("C:\\ATTRTEST\\plain.txt", 0x80);
    SetFileAttributesA("C:\\ATTRTEST\\copy.txt", 0x80);
    DeleteFileA("C:\\ATTRTEST\\copy.txt");
    SetFileAttributesA("C:\\ATTRTEST\\moved.txt", 0x80);
    DeleteFileA("C:\\ATTRTEST\\moved.txt");
    make_file("C:\\ATTRTEST\\plain.txt");
    make_file("C:\\ATTRTEST\\ro.txt");
    make_file("C:\\ATTRTEST\\Long File Name.txt");
    /* (In the test's folder: a standard user may not make files in C:\.) */
    log_file = CreateFileA(sizeof(void *) == 8 ? "C:\\ATTRTEST\\RESULT64.LOG" : "C:\\ATTRTEST\\RESULT32.LOG", GENERIC_WRITE, 3, 0, 2, 0x80, 0);
    case_attr();
    case_short();
    case_name = "end";
    say("done", 0);
    if (log_file != INVALID) CloseHandle(log_file);
    ExitProcess(0);
}
