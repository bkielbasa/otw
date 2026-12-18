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
 *   pattern FindFirstFileA/W's patterns match a file's 8.3 name too
 *          (#775): *.htm finds page.html (PAGE~1.HTM), README~1.* the
 *          long name it stands for.
 *   times  SetFileTime's times read back by GetFileTime, FindFirstFile
 *          and GetFileAttributesExW (#738, #753: on an NTFS drive too);
 *          a time of -1 stops the handle's own writes changing it until
 *          it closes, -2 lets them again (#752); times with parts of a
 *          second to the 100 ns read back through GetFileTime,
 *          GetFileInformationByHandle, FindFirstFile and
 *          GetFileAttributesExW as the drive keeps them (#778): all of
 *          them on NTFS and a host drive, on FAT the creation time to 10
 *          ms, the access date and the write time rounded up to 2 s;
 *          times before 1970 (1965, 1601-01-01) and on 1979-12-31
 *          (#784): NTFS keeps them, FAT refuses one before 1980
 *          (ERROR_INVALID_PARAMETER, the file's times kept) and sets
 *          1979-12-31 as 1980-01-01, a host drive as the host keeps
 *          them.
 *
 *   msvcrt, ucrt  the C runtime's file times (#789), from msvcrt.dll and
 *          ucrtbase.dll: _stat64, _wstat64, _findfirst64 and their
 *          32-bit-time forms (_stat32, _findfirst32; MSVCRT's _stat,
 *          _findfirst, whose time_t is 32-bit in a 32-bit program) give
 *          -1 for a file written in 1965, as the Microsoft C runtime
 *          does (it takes no time before 1970); _utime64 and _utime32 (or
 *          _utime) refuse 1965 with EINVAL and leave the file's times,
 *          and set a time after 1970.
 *
 * pattern and times run again on drive D: when there is one (an NTFS
 * drive on the bare-metal kernel), their lines as d-pattern, d-times.
 *
 * Each line: "CASE WORD VALUE" (numbers in hex, text as is); "done" last.
 * The lines go to standard output and to C:\ATTRTEST\RESULT64.LOG (or
 * RESULT32.LOG), read back from a bare-metal drive.
 *
 * OTW's unit test of the attr, short, pattern and times lines on a host
 * drive, without the program:
 * `attrib_guest_lines_attributes_8_3_names_patterns_and_times` in
 * crates/otw-win32-core/src/win32/fileattr.rs; the msvcrt and ucrt lines
 * are the tests of ucrt/stat.rs, msvcrt.rs and msvcrt64.rs. */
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
IMPORT BOOL WINAPI FindNextFileA(HANDLE, void *);
IMPORT BOOL WINAPI SetFileTime(HANDLE, const void *, const void *, const void *);
IMPORT BOOL WINAPI GetFileTime(HANDLE, void *, void *, void *);
IMPORT BOOL WINAPI GetFileInformationByHandle(HANDLE, void *);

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

/* A 64-bit value, 16 hex digits. */
static void say64(const char *word, unsigned long long value) {
    char text[17];
    for (int i = 15; i >= 0; i--) {
        text[i] = "0123456789abcdef"[value & 0xF];
        value >>= 4;
    }
    text[16] = 0;
    say_text(word, text);
}

static unsigned long long u64_at(const BYTE *at) {
    unsigned long long value = 0;
    for (int i = 7; i >= 0; i--) value = value << 8 | at[i];
    return value;
}

/* `root` ("C:") and `rest` ("\\ATTRTEST\\x") as one path in `out`. */
static char *join(char *out, const char *root, const char *rest) {
    char *p = out;
    while (*root) *p++ = *root++;
    while (*rest) *p++ = *rest++;
    *p = 0;
    return out;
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


/* The names a search finds, in its order, comma-separated; or "-" and
 * the error. */
static void say_found(const char *word, const char *pattern) {
    BYTE find[600];
    char names[400];
    int used = 0;
    SetLastError(0);
    HANDLE search = FindFirstFileA(pattern, find);
    if (search == INVALID) {
        say(word, 0x10000 | GetLastError());
        return;
    }
    do {
        if (used) names[used++] = ',';
        for (const char *n = (const char *)find + 44; *n && used < 380; n++) names[used++] = *n;
    } while (FindNextFileA(search, find));
    FindClose(search);
    names[used] = 0;
    say_text(word, names);
}

static void case_pattern(const char *root, const char *name) {
    char path[300], pattern[300];
    case_name = name;
    CreateDirectoryA(join(path, root, "\\ATTRTEST\\PATTERNS"), 0);
    CreateDirectoryA(join(path, root, "\\ATTRTEST\\PATTERNS\\Program Files"), 0);
    make_file(join(path, root, "\\ATTRTEST\\PATTERNS\\page.html"));
    make_file(join(path, root, "\\ATTRTEST\\PATTERNS\\index.htm"));
    make_file(join(path, root, "\\ATTRTEST\\PATTERNS\\Readme first.txt"));
    make_file(join(path, root, "\\ATTRTEST\\PATTERNS\\notes.txt"));
    say_found("htm", join(pattern, root, "\\ATTRTEST\\PATTERNS\\*.htm"));
    say_found("tilde", join(pattern, root, "\\ATTRTEST\\PATTERNS\\*~1*"));
    say_found("readme", join(pattern, root, "\\ATTRTEST\\PATTERNS\\README~1.*"));
    say_found("exact", join(pattern, root, "\\ATTRTEST\\PATTERNS\\progra~1"));
    say_found("none", join(pattern, root, "\\ATTRTEST\\PATTERNS\\*.doc"));
    WCHAR wide[MAXW];
    BYTE find[600];
    widen(join(pattern, root, "\\ATTRTEST\\PATTERNS\\PAGE~1.HTM"), wide);
    HANDLE search = FindFirstFileW(wide, find);
    say_wide("w", search == INVALID ? (const WCHAR *)L"-" : (const WCHAR *)(find + 44));
    if (search != INVALID) FindClose(search);
}

/* 2011-01-02 03:04:06.12, 2012-07-01 00:00, 2012-06-15 12:34:56 (UTC):
 * what FAT keeps too (the creation time to 10 ms, the access date, the
 * write time to 2 seconds). */
#define CREATED 0x01cbaa29b79ea680ULL
#define ACCESSED 0x01cd571c752a0000ULL
#define WRITTEN 0x01cd4af345131800ULL

/* The same with parts of a second (#778): 03:04:06.2434567,
 * 00:00:00.9876543, 12:34:57.5555555. */
#define SUB_CREATED (CREATED + 1234567ULL)
#define SUB_ACCESSED (ACCESSED + 9876543ULL)
#define SUB_WRITTEN (WRITTEN + 15555555ULL)

/* Before 1970 (#784): 1965-06-15 12:00:00.1234567, 1601-01-01
 * 00:00:00.0000001 (the first time a FILETIME names: 0 is "leave it"),
 * and 1979-12-31 12:00, which Windows' FAT driver sets as 1980-01-01
 * 00:00 (any earlier time it refuses: ERROR_INVALID_PARAMETER). */
#define OLD_WRITTEN 0x0198990b3a637687ULL
#define FIRST 1ULL
#define DEC_1979 0x01a8e73b4ca0a000ULL

/* A time set on an open file, read back through GetFileTime, and
 * through FindFirstFile and GetFileAttributesExW once closed: its
 * write time, or "kept" for the one it had (a time refused). */
static void say_old(const char *root, const char *word, unsigned long long created, unsigned long long written) {
    char path[300], line[40];
    join(path, root, "\\ATTRTEST\\old.txt");
    make_file(path);
    HANDLE file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 3, 0, 3, 0x80, 0);
    unsigned long long before[3] = {0, 0, 0}, got[3] = {0, 0, 0};
    GetFileTime(file, &before[0], &before[1], &before[2]);
    join(line, word, "-set");
    say_result(line, SetFileTime(file, created ? &created : 0, 0, &written));
    GetFileTime(file, &got[0], &got[1], &got[2]);
    join(line, word, "-created");
    if (created) {
        if (got[0] == before[0]) say_text(line, "kept"); else say64(line, got[0]);
    }
    join(line, word, "-written");
    if (got[2] == before[2]) say_text(line, "kept"); else say64(line, got[2]);
    CloseHandle(file);
    BYTE find[600];
    HANDLE search = FindFirstFileA(path, find);
    join(line, word, "-find");
    if (search != INVALID && u64_at(find + 20) == before[2]) say_text(line, "kept"); else say64(line, search == INVALID ? 0 : u64_at(find + 20));
    if (search != INVALID) FindClose(search);
    WCHAR wide[MAXW];
    BYTE data[40];
    widen(path, wide);
    memset(data, 0, sizeof data);
    GetFileAttributesExW(wide, 0, data);
    join(line, word, "-ex");
    if (u64_at(data + 20) == before[2]) say_text(line, "kept"); else say64(line, u64_at(data + 20));
    DeleteFileA(path);
}

/* A file's times as FindFirstFile and GetFileAttributesExW give them. */
static void say_listed(const char *word_find, const char *word_ex, const char *path) {
    BYTE find[600];
    HANDLE search = FindFirstFileA(path, find);
    say64(word_find, search == INVALID ? 0 : u64_at(find + 20));
    if (search != INVALID) FindClose(search);
    if (word_ex) {
        WCHAR wide[MAXW];
        BYTE data[40];
        widen(path, wide);
        memset(data, 0, sizeof data);
        GetFileAttributesExW(wide, 0, data);
        say64(word_ex, u64_at(data + 20));
    }
}

static void case_times(const char *root, const char *name) {
    char path[300];
    case_name = name;
    join(path, root, "\\ATTRTEST\\times.txt");
    make_file(path);
    unsigned long long created = CREATED, accessed = ACCESSED, written = WRITTEN, keep = ~0ULL, resume = ~1ULL;
    unsigned long long got[3] = {0, 0, 0};
    HANDLE file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 3, 0, 3, 0x80, 0);
    say_result("set", SetFileTime(file, &created, &accessed, &written));
    GetFileTime(file, &got[0], &got[1], &got[2]);
    say64("get-created", got[0]);
    say64("get-accessed", got[1]);
    say64("get-written", got[2]);
    CloseHandle(file);
    say_listed("find-written", "ex-written", path);
    /* -1: this handle's writes leave the write time. */
    file = CreateFileA(path, GENERIC_WRITE, 3, 0, 3, 0x80, 0);
    say_result("keep", SetFileTime(file, 0, 0, &keep));
    DWORD done;
    WriteFile(file, "more data", 9, &done, 0);
    got[2] = 0;
    GetFileTime(file, 0, 0, &got[2]);
    say64("kept-get", got[2]);
    CloseHandle(file);
    say_listed("kept-closed", 0, path);
    /* -2 after it: they change it again. */
    file = CreateFileA(path, GENERIC_WRITE, 3, 0, 3, 0x80, 0);
    SetFileTime(file, 0, 0, &keep);
    say_result("resume", SetFileTime(file, 0, 0, &resume));
    WriteFile(file, "and more", 8, &done, 0);
    CloseHandle(file);
    BYTE find[600];
    HANDLE search = FindFirstFileA(path, find);
    say("resumed-moved", search != INVALID && u64_at(find + 20) > WRITTEN);
    if (search != INVALID) FindClose(search);
    /* A folder's times. */
    join(path, root, "\\ATTRTEST\\PATTERNS");
    file = CreateFileA(path, GENERIC_WRITE, 3, 0, 3, 0x02000000, 0); /* FILE_FLAG_BACKUP_SEMANTICS */
    say_result("folder-set", SetFileTime(file, 0, 0, &written));
    CloseHandle(file);
    say_listed("folder-written", 0, path);
    /* Parts of a second (#778), through every call that reads them. */
    join(path, root, "\\ATTRTEST\\subsec.txt");
    make_file(path);
    created = SUB_CREATED, accessed = SUB_ACCESSED, written = SUB_WRITTEN;
    file = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 3, 0, 3, 0x80, 0);
    say_result("sub-set", SetFileTime(file, &created, &accessed, &written));
    got[0] = got[1] = got[2] = 0;
    GetFileTime(file, &got[0], &got[1], &got[2]);
    say64("sub-get-created", got[0]);
    say64("sub-get-accessed", got[1]);
    say64("sub-get-written", got[2]);
    CloseHandle(file);
    file = CreateFileA(path, GENERIC_READ, 3, 0, 3, 0x80, 0);
    BYTE info[60];
    memset(info, 0, sizeof info);
    GetFileInformationByHandle(file, info);
    say64("sub-info-created", u64_at(info + 4));
    say64("sub-info-accessed", u64_at(info + 12));
    say64("sub-info-written", u64_at(info + 20));
    CloseHandle(file);
    say_listed("sub-find-written", "sub-ex-written", path);
    WCHAR wide[MAXW];
    BYTE data[40];
    widen(path, wide);
    memset(data, 0, sizeof data);
    GetFileAttributesExW(wide, 0, data);
    say64("sub-ex-created", u64_at(data + 4));
    say64("sub-ex-accessed", u64_at(data + 12));
    /* Before 1970 and in 1601 (#784); 1979-12-31 (FAT's edge). */
    say_old(root, "y1965", OLD_WRITTEN, OLD_WRITTEN);
    say_old(root, "y1601", 0, FIRST);
    say_old(root, "y1979", 0, DEC_1979);
}

typedef int(__cdecl *path_fn)(const char *, void *);
typedef int(__cdecl *wpath_fn)(const WCHAR *, void *);
typedef LONG_PTR(__cdecl *find_fn)(const char *, void *);
typedef int(__cdecl *close_fn)(LONG_PTR);
typedef int *(__cdecl *errno_fn)(void);

/* A time_t of a C runtime structure, 32- or 64-bit, as 64 bits. */
static long long time_at(const BYTE *at, int wide) {
    if (wide) return (long long)u64_at(at);
    return (int)(at[0] | at[1] << 8 | at[2] << 16 | (unsigned)at[3] << 24);
}

/* A file's write time as GetFileTime gives it. */
static unsigned long long written_time(const char *path) {
    unsigned long long written = 0;
    HANDLE file = CreateFileA(path, GENERIC_READ, 3, 0, 3, 0x80, 0);
    GetFileTime(file, 0, 0, &written);
    CloseHandle(file);
    return written;
}

/* `_utime` of the 1965 file with `times` (two time_t of `wide`): its
 * result, errno, and whether the file kept its write time. */
static void say_utime(const char *word, path_fn utime, errno_fn err, const char *path, int wide) {
    char line[40];
    long long old = -143467200; /* 1965-06-15 12:00:00 UTC */
    BYTE times[16];
    for (int i = 0; i < 2; i++) {
        if (wide) memcpy(times + 8 * i, &old, 8); else memcpy(times + 4 * i, &old, 4);
    }
    unsigned long long before = written_time(path);
    *err() = 0;
    say64(word, (unsigned long long)(long long)utime(path, times));
    join(line, word, "-errno");
    say(line, (UINT_PTR)*err());
    join(line, word, "-file");
    if (written_time(path) == before) say_text(line, "kept"); else say64(line, written_time(path));
}

/* The C runtime's file times (#789) from `dll`: msvcrt.dll or
 * ucrtbase.dll. */
static void case_crt(const char *dll, const char *name) {
    case_name = name;
    HMODULE crt = LoadLibraryA(dll);
    say("loaded", crt != 0);
    if (!crt) return;
    int ucrt = name[0] == 'u';
    /* MSVCRT's _stat, _findfirst and _utime: its time_t, 64-bit in a
     * 64-bit program. */
    int short_wide = !ucrt && sizeof(void *) == 8;
    path_fn stat64 = (path_fn)GetProcAddress(crt, "_stat64");
    path_fn stat32 = (path_fn)GetProcAddress(crt, ucrt ? "_stat32" : "_stat");
    wpath_fn wstat64 = (wpath_fn)GetProcAddress(crt, "_wstat64");
    find_fn find64 = (find_fn)GetProcAddress(crt, "_findfirst64");
    find_fn find32 = (find_fn)GetProcAddress(crt, ucrt ? "_findfirst32" : "_findfirst");
    close_fn find_close = (close_fn)GetProcAddress(crt, "_findclose");
    path_fn utime64 = (path_fn)GetProcAddress(crt, "_utime64");
    path_fn utime32 = (path_fn)GetProcAddress(crt, ucrt ? "_utime32" : "_utime");
    errno_fn err = (errno_fn)GetProcAddress(crt, "_errno");
    say("found", stat64 && stat32 && wstat64 && find64 && find32 && find_close && utime64 && utime32 && err);
    if (!(stat64 && stat32 && wstat64 && find64 && find32 && find_close && utime64 && utime32 && err)) return;
    const char *old = "C:\\ATTRTEST\\crt-old.txt", *recent = "C:\\ATTRTEST\\crt-new.txt";
    unsigned long long old_time = OLD_WRITTEN, recent_time = WRITTEN;
    make_file(old);
    make_file(recent);
    HANDLE file = CreateFileA(old, GENERIC_READ | GENERIC_WRITE, 3, 0, 3, 0x80, 0);
    SetFileTime(file, 0, &old_time, &old_time);
    CloseHandle(file);
    file = CreateFileA(recent, GENERIC_READ | GENERIC_WRITE, 3, 0, 3, 0x80, 0);
    SetFileTime(file, 0, &recent_time, &recent_time);
    CloseHandle(file);
    BYTE buffer[600];
    /* _stat64: the size at 24, st_mtime at 40. */
    say("stat64-old", (UINT_PTR)stat64(old, buffer));
    say64("stat64-old-size", u64_at(buffer + 24));
    say64("stat64-old-mtime", (unsigned long long)time_at(buffer + 40, 1));
    stat64(recent, buffer);
    say64("stat64-new-mtime", (unsigned long long)time_at(buffer + 40, 1));
    /* _stat32 (or MSVCRT's _stat): st_mtime at 28, or at 32 as _stat64i32. */
    say("stat-old", (UINT_PTR)stat32(old, buffer));
    say64("stat-old-mtime", (unsigned long long)time_at(buffer + (short_wide ? 32 : 28), short_wide));
    stat32(recent, buffer);
    say64("stat-new-mtime", (unsigned long long)time_at(buffer + (short_wide ? 32 : 28), short_wide));
    WCHAR wide[MAXW];
    widen(old, wide);
    wstat64(wide, buffer);
    say64("wstat64-old-mtime", (unsigned long long)time_at(buffer + 40, 1));
    /* _findfirst64: time_write at 24; _findfirst32 (or MSVCRT's
     * _findfirst): at 12, or at 24 as _finddata64i32_t. */
    LONG_PTR search = find64(old, buffer);
    say64("find64-old-write", search == -1 ? 0 : (unsigned long long)time_at(buffer + 24, 1));
    if (search != -1) find_close(search);
    search = find32(old, buffer);
    say64("find-old-write", search == -1 ? 0 : (unsigned long long)time_at(buffer + (short_wide ? 24 : 12), short_wide));
    if (search != -1) find_close(search);
    search = find32(recent, buffer);
    say64("find-new-write", search == -1 ? 0 : (unsigned long long)time_at(buffer + (short_wide ? 24 : 12), short_wide));
    if (search != -1) find_close(search);
    /* _utime: 1965 refused, the file kept. */
    say_utime("utime64-old", utime64, err, recent, 1);
    say_utime("utime-old", utime32, err, recent, short_wide);
    /* 10^9 seconds (2001-09-09 01:46:40) set. */
    long long billion[2] = {1000000000, 1000000000};
    say("utime64-set", (UINT_PTR)utime64(recent, billion));
    say64("utime64-set-file", written_time(recent));
    DeleteFileA(old);
    DeleteFileA(recent);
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
    case_pattern("C:", "pattern");
    case_times("C:", "times");
    case_crt("msvcrt.dll", "msvcrt");
    case_crt("ucrtbase.dll", "ucrt");
    /* An NTFS drive D: (on the bare-metal kernel). */
    if (GetFileAttributesA("D:\\") != 0xFFFFFFFF) {
        CreateDirectoryA("D:\\ATTRTEST", 0);
        case_pattern("D:", "d-pattern");
        case_times("D:", "d-times");
    }
    case_name = "end";
    say("done", 0);
    if (log_file != INVALID) CloseHandle(log_file);
    ExitProcess(0);
}
