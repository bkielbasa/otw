/* When what a writable view of a file's mapping holds reaches the file,
 * and what the file and its views see of each other, measured for #1369.
 *
 * Each case makes `f1369.bin` afresh: 0x2000 bytes of '.' (0x2e), and
 * prints one line, `CASE key=value ...`. A byte is printed in hex (`2e`),
 * `--` where there is none (past the end), `!!` where it could not be
 * read. `same` is ReadFile through the handle the mapping was made with,
 * `other` through a second handle open since before the write, `fresh`
 * through a handle opened then. A call's result is `ok` or `err N`
 * (GetLastError, set to 0 before the call).
 *
 * Run with an argument, it is the child of the `exit`, `crash` and `kill`
 * cases: it maps the file, writes a byte through a view and ends without
 * unmapping or closing anything.
 *
 * cl /nologo /W3 /MT fmap1369.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define NAME "f1369.bin"
#define SHARE (FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)

static char result_text[8][32];
static int result_next;

/* `ok` or `err N` for a call that returned `ok`. */
static const char *R(BOOL ok) {
    char *text = result_text[result_next++ & 7];
    if (ok) {
        strcpy(text, "ok");
    } else {
        sprintf(text, "err %lu", GetLastError());
    }
    return text;
}

static HANDLE open_with(DWORD access) {
    return CreateFileA(NAME, access, SHARE, NULL, OPEN_EXISTING, 0, NULL);
}

static void make(DWORD size) {
    HANDLE h = CreateFileA(NAME, GENERIC_READ | GENERIC_WRITE, SHARE, NULL, CREATE_ALWAYS, 0, NULL);
    static char dots[0x4000];
    DWORD n;
    memset(dots, '.', sizeof dots);
    if (size) {
        WriteFile(h, dots, size, &n, NULL);
    }
    CloseHandle(h);
}

static char byte_text[16][4];
static int byte_next;

static const char *at(HANDLE h, DWORD offset) {
    char *text = byte_text[byte_next++ & 15];
    BYTE b;
    DWORD n = 0;
    SetFilePointer(h, (LONG)offset, NULL, FILE_BEGIN);
    if (!ReadFile(h, &b, 1, &n, NULL)) {
        strcpy(text, "!!");
    } else if (n == 0) {
        strcpy(text, "--");
    } else {
        sprintf(text, "%02x", b);
    }
    return text;
}

static const char *fresh(DWORD offset) {
    HANDLE h = open_with(GENERIC_READ);
    const char *text = at(h, offset);
    CloseHandle(h);
    return text;
}

static const char *in(const BYTE *view, DWORD offset) {
    char *text = byte_text[byte_next++ & 15];
    sprintf(text, "%02x", view[offset]);
    return text;
}

static DWORD size_of(void) {
    WIN32_FILE_ATTRIBUTE_DATA data;
    if (!GetFileAttributesExA(NAME, GetFileExInfoStandard, &data)) {
        return 0xFFFFFFFF;
    }
    return data.nFileSizeLow;
}

static void put(HANDLE h, DWORD offset, BYTE b) {
    DWORD n;
    SetFilePointer(h, (LONG)offset, NULL, FILE_BEGIN);
    WriteFile(h, &b, 1, &n, NULL);
}

static BOOL end_at(HANDLE h, DWORD size) {
    SetFilePointer(h, (LONG)size, NULL, FILE_BEGIN);
    SetLastError(0);
    return SetEndOfFile(h);
}

static FILETIME last_write(void) {
    WIN32_FILE_ATTRIBUTE_DATA data;
    FILETIME none = {0, 0};
    return GetFileAttributesExA(NAME, GetFileExInfoStandard, &data) ? data.ftLastWriteTime : none;
}

static const char *changed(FILETIME old) {
    FILETIME now = last_write();
    return CompareFileTime(&now, &old) == 0 ? "same" : "changed";
}

/* The child: map, write `b` at 0x10, then end as `how` says. */
static int child(const char *how) {
    HANDLE h = open_with(GENERIC_READ | GENERIC_WRITE);
    HANDLE m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    BYTE *v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    BYTE b = how[0] == 'e' ? 'E' : how[0] == 'c' ? 'R' : 'K';
    if (!v) {
        return 3;
    }
    v[0x10] = b;
    if (how[0] == 'c') {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        *(volatile int *)0 = 0;
    }
    if (how[0] == 'k') {
        HANDLE ready = OpenEventA(EVENT_MODIFY_STATE, FALSE, "f1369-ready");
        SetEvent(ready);
        Sleep(INFINITE);
    }
    ExitProcess(0);
}

static void run_child(const char *how) {
    char self[MAX_PATH], line[MAX_PATH + 16];
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    HANDLE ready = CreateEventA(NULL, TRUE, FALSE, "f1369-ready");
    DWORD code = 0;
    make(0x2000);
    GetModuleFileNameA(NULL, self, MAX_PATH);
    sprintf(line, "\"%s\" %s", self, how);
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("%s start %s\n", how, R(FALSE));
        return;
    }
    if (how[0] == 'k') {
        WaitForSingleObject(ready, 10000);
        TerminateProcess(pi.hProcess, 7);
    }
    WaitForSingleObject(pi.hProcess, 20000);
    GetExitCodeProcess(pi.hProcess, &code);
    printf("%s code=%lx fresh=%s\n", how, code, fresh(0x10));
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    CloseHandle(ready);
}

int main(int argc, char **argv) {
    HANDLE h, h2, m, m2;
    BYTE *v, *v2, *v3, local[16];
    FILETIME old;

    if (argc > 1) {
        return child(argv[1]);
    }
    printf("pointer=%u\n", (unsigned)sizeof(void *));

    /* A view's write, ReadFile and other views; WriteFile and the views. */
    make(0x2000);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    h2 = open_with(GENERIC_READ | GENERIC_WRITE);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    v2 = (BYTE *)MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
    m2 = CreateFileMappingA(h2, NULL, PAGE_READONLY, 0, 0, NULL);
    v3 = (BYTE *)MapViewOfFile(m2, FILE_MAP_READ, 0, 0, 0);
    v[0x10] = 'V';
    printf("viewwrite same=%s other=%s fresh=%s view2=%s mapping2=%s\n", at(h, 0x10), at(h2, 0x10), fresh(0x10), in(v2, 0x10), in(v3, 0x10));
    put(h2, 0x1020, 'W');
    printf("filewrite view=%s view2=%s mapping2=%s\n", in(v, 0x1020), in(v2, 0x1020), in(v3, 0x1020));
    put(h, 0x18, 'w');
    printf("filewrite-dirtypage view=%s at10=%s fresh10=%s\n", in(v, 0x18), in(v, 0x10), fresh(0x10));
    SetLastError(0);
    printf("flush whole=%s", R(FlushViewOfFile(v, 0)));
    SetLastError(0);
    printf(" inside=%s", R(FlushViewOfFile(v + 0x10, 1)));
    SetLastError(0);
    printf(" pastview=%s", R(FlushViewOfFile(v + 0x1F00, 0x1000)));
    SetLastError(0);
    printf(" readonly=%s", R(FlushViewOfFile(v2, 0)));
    SetLastError(0);
    printf(" notview=%s", R(FlushViewOfFile(local, 0)));
    SetLastError(0);
    printf(" null=%s\n", R(FlushViewOfFile(NULL, 0)));
    printf("setend-view shrink=%s size=%lx", R(end_at(h, 0x1000)), size_of());
    printf(" same=%s", R(end_at(h, 0x2000)));
    printf(" grow=%s size=%lx\n", R(end_at(h, 0x3000)), size_of());
    SetLastError(0);
    printf("unmap first=%s", R(UnmapViewOfFile(v)));
    SetLastError(0);
    printf(" again=%s\n", R(UnmapViewOfFile(v)));
    UnmapViewOfFile(v2);
    UnmapViewOfFile(v3);
    printf("setend-mappings shrink=%s size=%lx\n", R(end_at(h, 0x1000)), size_of());
    CloseHandle(m);
    CloseHandle(m2);
    printf("setend-none shrink=%s size=%lx\n", R(end_at(h, 0x800)), size_of());
    CloseHandle(h);
    CloseHandle(h2);

    /* A mapping without a view: SetEndOfFile, then a view. */
    make(0x2000);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    printf("noview shrink=%s size=%lx", R(end_at(h, 0x1000)), size_of());
    SetLastError(0);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    printf(" map=%s", R(v != NULL));
    if (v) {
        MEMORY_BASIC_INFORMATION mbi;
        VirtualQuery(v, &mbi, sizeof mbi);
        printf(" region=%lx", (unsigned long)mbi.RegionSize);
        UnmapViewOfFile(v);
    }
    printf("\n");
    CloseHandle(m);
    CloseHandle(h);

    /* Unmapped: in the file. Closed while its view stays. */
    make(0x2000);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    v[0x40] = 'U';
    UnmapViewOfFile(v);
    printf("unmapped fresh=%s\n", fresh(0x40));
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    CloseHandle(m);
    v[0x50] = 'M';
    printf("mappingclosed fresh=%s", fresh(0x50));
    CloseHandle(h);
    v[0x60] = 'H';
    printf(" fileclosed fresh=%s", fresh(0x60));
    UnmapViewOfFile(v);
    printf(" unmapped=%s\n", fresh(0x60));

    /* The file's handle closed before the view is made. */
    make(0x2000);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    CloseHandle(h);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    printf("closedfirst read=%s", v ? in(v, 0x10) : "none");
    if (v) {
        v[0x10] = 'C';
        UnmapViewOfFile(v);
    }
    CloseHandle(m);
    printf(" fresh=%s\n", fresh(0x10));

    /* FILE_MAP_COPY: never the file's; the file's writes after. */
    make(0x2000);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_COPY, 0, 0, 0);
    v[0x10] = 'K';
    printf("copy same=%s", at(h, 0x10));
    put(h, 0x20, 'L');
    put(h, 0x1020, 'M');
    printf(" writtenpage=%s otherpage=%s", in(v, 0x20), in(v, 0x1020));
    SetLastError(0);
    printf(" flush=%s", R(FlushViewOfFile(v, 0)));
    UnmapViewOfFile(v);
    printf(" fresh=%s\n", fresh(0x10));
    CloseHandle(m);
    m = CreateFileMappingA(h, NULL, PAGE_WRITECOPY, 0, 0, NULL);
    SetLastError(0);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    printf("writecopy write=%s", R(v != NULL));
    if (v) {
        UnmapViewOfFile(v);
    }
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_COPY, 0, 0, 0);
    v[0x30] = 'P';
    UnmapViewOfFile(v);
    CloseHandle(m);
    printf(" fresh=%s\n", fresh(0x30));
    CloseHandle(h);

    /* Bigger than the file. */
    make(0x2000);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0x3000, NULL);
    printf("grow rw=%s size=%lx", R(m != NULL), size_of());
    v = m ? (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0) : NULL;
    if (v) {
        printf(" past=%s", in(v, 0x2800));
        v[0x2800] = 'G';
        UnmapViewOfFile(v);
    }
    CloseHandle(m);
    CloseHandle(h);
    printf(" fresh=%s zero=%s size=%lx\n", fresh(0x2800), fresh(0x2400), size_of());
    make(0x2000);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READONLY, 0, 0x3000, NULL);
    printf("grow ro=%s size=%lx", R(m != NULL), size_of());
    CloseHandle(m);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_WRITECOPY, 0, 0x3000, NULL);
    printf(" wc=%s size=%lx", R(m != NULL), size_of());
    CloseHandle(m);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0x1000, NULL);
    printf(" smaller=%s size=%lx", R(m != NULL), size_of());
    v = m ? (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0) : NULL;
    if (v) {
        MEMORY_BASIC_INFORMATION mbi;
        VirtualQuery(v, &mbi, sizeof mbi);
        printf(" region=%lx", (unsigned long)mbi.RegionSize);
        UnmapViewOfFile(v);
    }
    printf("\n");
    CloseHandle(m);
    CloseHandle(h);
    make(0);
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    printf("empty whole=%s", R(m != NULL));
    CloseHandle(m);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0x1000, NULL);
    printf(" sized=%s size=%lx\n", R(m != NULL), size_of());
    CloseHandle(m);
    CloseHandle(h);

    /* The file's handle's access. */
    make(0x2000);
    h = open_with(GENERIC_READ);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    printf("access readhandle-rw=%s", R(m != NULL));
    CloseHandle(m);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_WRITECOPY, 0, 0, NULL);
    printf(" readhandle-wc=%s", R(m != NULL));
    CloseHandle(m);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READONLY, 0, 0x3000, NULL);
    printf(" readhandle-ro-grow=%s size=%lx", R(m != NULL), size_of());
    CloseHandle(m);
    CloseHandle(h);
    h = open_with(GENERIC_WRITE);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READONLY, 0, 0, NULL);
    printf(" writehandle-ro=%s", R(m != NULL));
    CloseHandle(m);
    SetLastError(0);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    printf(" writehandle-rw=%s\n", R(m != NULL));
    CloseHandle(m);
    CloseHandle(h);

    /* The file's last-write time. */
    make(0x2000);
    {
        SYSTEMTIME st = {2000, 1, 6, 1, 0, 0, 0, 0};
        FILETIME ft;
        SystemTimeToFileTime(&st, &ft);
        h = open_with(GENERIC_READ | GENERIC_WRITE);
        SetFileTime(h, NULL, NULL, &ft);
        CloseHandle(h);
        old = last_write();
    }
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    printf("time mapped=%s", changed(old));
    v[0] = 'T';
    printf(" written=%s", changed(old));
    FlushViewOfFile(v, 0);
    printf(" flushed=%s", changed(old));
    UnmapViewOfFile(v);
    printf(" unmapped=%s", changed(old));
    CloseHandle(m);
    printf(" mappingclosed=%s", changed(old));
    CloseHandle(h);
    printf(" fileclosed=%s\n", changed(old));
    /* A view only read: the time stays. */
    make(0x2000);
    {
        SYSTEMTIME st = {2000, 1, 6, 1, 0, 0, 0, 0};
        FILETIME ft;
        SystemTimeToFileTime(&st, &ft);
        h = open_with(GENERIC_READ | GENERIC_WRITE);
        SetFileTime(h, NULL, NULL, &ft);
        CloseHandle(h);
        old = last_write();
    }
    h = open_with(GENERIC_READ | GENERIC_WRITE);
    m = CreateFileMappingA(h, NULL, PAGE_READWRITE, 0, 0, NULL);
    v = (BYTE *)MapViewOfFile(m, FILE_MAP_WRITE, 0, 0, 0);
    printf("time-unwritten read=%s", in(v, 0));
    UnmapViewOfFile(v);
    CloseHandle(m);
    CloseHandle(h);
    printf(" fileclosed=%s\n", changed(old));

    /* A process that ends without unmapping. */
    run_child("exit");
    run_child("crash");
    run_child("kill");
    DeleteFileA(NAME);
    return 0;
}
