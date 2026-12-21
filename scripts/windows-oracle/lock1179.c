/* Byte-range locks against the I/O lock1110.c left out (#1179): the C
 * runtime's own file I/O (_read, _write, fread, fwrite and fflush) in a
 * locked range; an append-only handle (FILE_APPEND_DATA, the OVERLAPPED
 * offset 0xFFFFFFFF:0xFFFFFFFF, the CRT's _O_APPEND) when the end of the
 * file is locked; zero-byte reads and writes in a locked range; reads and
 * writes that only partly overlap a lock or start past the end of the file;
 * SetEndOfFile across a lock; writes and reads through a mapped view of a
 * locked range; and where a refused read or write leaves the file position.
 *
 * Each result is `ok` or `err N` (GetLastError), with the bytes moved
 * (12345: not written), the file's size and the handle's position after;
 * the CRT's are the return value with errno and _doserrno.
 *
 * cl /nologo /W3 lock1179.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <io.h>
#include <fcntl.h>
#include <errno.h>
#include <stdlib.h>

#define DIR L"C:\\Lock1179Dir"
#define FILE0 DIR L"\\target.data"

static const char *res(BOOL ok) {
    static char buf[16][32];
    static int at;
    char *b = buf[at++ & 15];
    if (ok)
        strcpy(b, "ok");
    else
        sprintf(b, "err %lu", GetLastError());
    return b;
}

static HANDLE open_rw(void) {
    return CreateFileW(FILE0, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                       OPEN_EXISTING, 0, NULL);
}

static LONGLONG size_of(HANDLE h) {
    LARGE_INTEGER s = {0};
    GetFileSizeEx(h, &s);
    return s.QuadPart;
}

static LONGLONG pos_of(HANDLE h) {
    LARGE_INTEGER zero = {0}, at = {0};
    SetFilePointerEx(h, zero, &at, FILE_CURRENT);
    return at.QuadPart;
}

static void seek(HANDLE h, LONGLONG to) {
    LARGE_INTEGER at;
    at.QuadPart = to;
    SetFilePointerEx(h, at, NULL, FILE_BEGIN);
}

/* Sets the file's size through `h` (which holds no conflicting lock). */
static void resize(HANDLE h, LONGLONG to) {
    seek(h, to);
    SetEndOfFile(h);
}

static char buffer[8192];
static DWORD n;

static BOOL read_at(HANDLE h, DWORD at, DWORD len) {
    OVERLAPPED o = {0};
    o.Offset = at;
    return ReadFile(h, buffer, len, &n, &o);
}

static BOOL write_at(HANDLE h, DWORD at, DWORD len) {
    OVERLAPPED o = {0};
    memset(buffer, 'W', sizeof buffer);
    o.Offset = at;
    return WriteFile(h, buffer, len, &n, &o);
}

/* One call, then its result, the bytes moved, the file's size (through
 * `holder`) and `h`'s position, in that order. */
#define STEP(h, label, call)                                                                                            \
    do {                                                                                                                \
        n = 12345;                                                                                                      \
        BOOL ok_ = (call);                                                                                              \
        const char *r_ = res(ok_);                                                                                      \
        LONGLONG size_ = size_of(holder), pos_ = pos_of(h);                                                             \
        printf("  %s: %s, moved %lu, size %lld, position %lld\n", label, r_, n, size_, pos_);                           \
    } while (0)

#define LOCK(call, label)                                                                                               \
    do {                                                                                                                \
        BOOL ok_ = (call);                                                                                              \
        printf("holder: %s %s\n", label, res(ok_));                                                                     \
    } while (0)

static void crt(const char *what, int r) {
    int e = errno;
    unsigned long d = _doserrno;
    printf("  %s: %d, errno %d, _doserrno %lu\n", what, r, r < 0 ? e : 0, r < 0 ? d : 0);
}

int wmain(void) {
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("Windows %lu.%lu.%lu\n", (DWORD)(*(ULONG *)0x7FFE026C), (DWORD)(*(ULONG *)0x7FFE0270),
           (DWORD)(*(ULONG *)0x7FFE0260));
    CreateDirectoryW(DIR, NULL);
    {
        HANDLE h = CreateFileW(FILE0, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        char zero[4096] = {0};
        WriteFile(h, zero, sizeof zero, &n, NULL);
        CloseHandle(h);
    }
    HANDLE holder = open_rw();

    printf("\n== the C runtime; the holder locks bytes 0-15 and 1000-1015 exclusively; file of 4096 bytes\n");
    LOCK(LockFile(holder, 0, 0, 16, 0), "lock 0-15");
    LOCK(LockFile(holder, 1000, 0, 16, 0), "lock 1000-1015");
    {
        char b[16] = {0};
        int fd = _wopen(FILE0, _O_RDWR | _O_BINARY);
        printf("_wopen: %d\n", fd);
        errno = 0, _doserrno = 0;
        _lseek(fd, 4, SEEK_SET);
        crt("_read 4 at 4", _read(fd, b, 4));
        printf("  position after: %ld\n", _tell(fd));
        errno = 0, _doserrno = 0;
        _lseek(fd, 4, SEEK_SET);
        crt("_write 4 at 4", _write(fd, "WXYZ", 4));
        printf("  position after: %ld\n", _tell(fd));
        errno = 0, _doserrno = 0;
        _lseek(fd, 4, SEEK_SET);
        crt("_read 0 at 4", _read(fd, b, 0));
        crt("_write 0 at 4", _write(fd, "", 0));
        errno = 0, _doserrno = 0;
        _lseek(fd, 100, SEEK_SET);
        crt("_read 4 at 100", _read(fd, b, 4));
        _lseek(fd, 100, SEEK_SET);
        crt("_write 4 at 100", _write(fd, "WXYZ", 4));
        errno = 0, _doserrno = 0;
        _lseek(fd, 12, SEEK_SET);
        crt("_read 8 at 12 (bytes 12-19, partly locked)", _read(fd, b, 8));
        _close(fd);
    }
    {
        int fd = _wopen(FILE0, _O_RDWR | _O_TEXT);
        char b[16] = {0};
        errno = 0, _doserrno = 0;
        _lseek(fd, 4, SEEK_SET);
        crt("text mode: _read 4 at 4", _read(fd, b, 4));
        errno = 0, _doserrno = 0;
        _lseek(fd, 4, SEEK_SET);
        crt("text mode: _write 4 at 4", _write(fd, "WX\nZ", 4));
        _close(fd);
    }
    {
        FILE *f = _wfopen(FILE0, L"r+b");
        char b[16] = {0};
        size_t got;
        int e, fe, r;
        unsigned long d;
        long at;
        printf("_wfopen r+b: %s\n", f ? "ok" : "failed");
        errno = 0, _doserrno = 0;
        fseek(f, 4, SEEK_SET);
        got = fread(b, 1, 4, f);
        e = errno, d = _doserrno, fe = ferror(f) != 0, at = ftell(f);
        printf("  fread 4 at 4: %zu, ferror %d, errno %d, _doserrno %lu, ftell %ld\n", got, fe, e, d, at);
        clearerr(f);
        errno = 0, _doserrno = 0;
        fseek(f, 100, SEEK_SET);
        got = fread(b, 1, 4, f);
        e = errno, d = _doserrno, fe = ferror(f) != 0, at = ftell(f);
        printf("  fread 4 at 100: %zu, ferror %d, errno %d, _doserrno %lu, ftell %ld\n", got, fe, e, d, at);
        clearerr(f);
        errno = 0, _doserrno = 0;
        fseek(f, 900, SEEK_SET);
        got = fread(b, 1, 4, f);
        e = errno, d = _doserrno, fe = ferror(f) != 0, at = ftell(f);
        printf("  fread 4 at 900 (its buffer would reach the lock at 1000): %zu, ferror %d, errno %d, _doserrno %lu, ftell %ld\n",
               got, fe, e, d, at);
        clearerr(f);
        errno = 0, _doserrno = 0;
        fseek(f, 4, SEEK_SET);
        got = fwrite("WXYZ", 1, 4, f);
        e = errno, fe = ferror(f) != 0;
        printf("  fwrite 4 at 4: %zu, ferror %d, errno %d\n", got, fe, e);
        r = fflush(f);
        e = errno, d = _doserrno, fe = ferror(f) != 0, at = ftell(f);
        printf("  then fflush: %d, ferror %d, errno %d, _doserrno %lu, ftell %ld\n", r, fe, e, d, at);
        clearerr(f);
        errno = 0, _doserrno = 0;
        fseek(f, 200, SEEK_SET);
        got = fwrite("WXYZ", 1, 4, f);
        r = fflush(f);
        fe = ferror(f) != 0;
        printf("  fwrite 4 at 200: %zu, fflush %d, ferror %d\n", got, r, fe);
        clearerr(f);
        setvbuf(f, NULL, _IONBF, 0);
        errno = 0, _doserrno = 0;
        fseek(f, 4, SEEK_SET);
        got = fwrite("WXYZ", 1, 4, f);
        e = errno, d = _doserrno, fe = ferror(f) != 0, at = ftell(f);
        printf("  unbuffered: fwrite 4 at 4: %zu, ferror %d, errno %d, _doserrno %lu, ftell %ld\n", got, fe, e, d, at);
        clearerr(f);
        errno = 0, _doserrno = 0;
        fseek(f, 4, SEEK_SET);
        got = fread(b, 1, 4, f);
        e = errno, d = _doserrno, fe = ferror(f) != 0, at = ftell(f);
        printf("  unbuffered: fread 4 at 4: %zu, ferror %d, errno %d, _doserrno %lu, ftell %ld\n", got, fe, e, d, at);
        errno = 0;
        r = fclose(f);
        e = errno;
        printf("  fclose: %d, errno %d\n", r, e);
    }
    {
        FILE *f = _wfopen(FILE0, L"r+b");
        int r, e;
        unsigned long d;
        fseek(f, 4, SEEK_SET);
        fwrite("WXYZ", 1, 4, f);
        errno = 0, _doserrno = 0;
        r = fclose(f);
        e = errno, d = _doserrno;
        printf("fclose with a buffered write at 4 not flushed: %d, errno %d, _doserrno %lu\n", r, e, d);
    }
    UnlockFile(holder, 1000, 0, 16, 0);

    printf("\n== append-only writes; the holder locks the 16 bytes past the end of the file exclusively (and 0-15)\n");
    {
        HANDLE app = CreateFileW(FILE0, FILE_APPEND_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                                 OPEN_EXISTING, 0, NULL);
        HANDLE rw = open_rw();
        LONGLONG end = size_of(holder);
        printf("FILE_APPEND_DATA handle: %s; size %lld\n", app != INVALID_HANDLE_VALUE ? "ok" : res(FALSE), end);
        LOCK(LockFile(holder, (DWORD)end, 0, 16, 0), "lock 4096-4111");
        STEP(app, "append-only WriteFile 4", WriteFile(app, "APPD", 4, &n, NULL));
        STEP(app, "append-only WriteFile 4 with an OVERLAPPED offset of 200", write_at(app, 200, 4));
        STEP(app, "append-only WriteFile 4 with an OVERLAPPED offset of 4 (locked)", write_at(app, 4, 4));
        {
            OVERLAPPED o = {0};
            o.Offset = o.OffsetHigh = 0xFFFFFFFF;
            STEP(rw, "read-write handle, WriteFile 4 at OVERLAPPED 0xFFFFFFFF:0xFFFFFFFF (the end)", WriteFile(rw, "ENDW", 4, &n, &o));
        }
        seek(rw, 200);
        STEP(rw, "read-write handle at 200, WriteFile 4", WriteFile(rw, "MIDW", 4, &n, NULL));
        {
            int fd = _wopen(FILE0, _O_WRONLY | _O_APPEND | _O_BINARY);
            errno = 0, _doserrno = 0;
            crt("_O_APPEND _write 4", _write(fd, "CRTA", 4));
            printf("  size %lld\n", size_of(holder));
            _close(fd);
        }
        {
            FILE *f = _wfopen(FILE0, L"ab");
            size_t got = fwrite("FAPP", 1, 4, f);
            int r, e, fe;
            unsigned long d;
            errno = 0, _doserrno = 0;
            r = fflush(f);
            e = errno, d = _doserrno, fe = ferror(f) != 0;
            printf("  fopen ab: fwrite 4: %zu, fflush %d, ferror %d, errno %d, _doserrno %lu, size %lld\n", got, r, fe, e, d,
                   size_of(holder));
            clearerr(f);
            fclose(f);
        }
        LOCK(UnlockFile(holder, (DWORD)end, 0, 16, 0), "unlock 4096-4111");
        STEP(app, "then append-only WriteFile 4 (bytes 0-15 still locked, the position 0)", WriteFile(app, "APPD", 4, &n, NULL));
        CloseHandle(rw);
        CloseHandle(app);
        resize(holder, 4096);
    }
    {
        /* Locked by the append-only handle itself: shared and exclusive. */
        HANDLE app = CreateFileW(FILE0, FILE_APPEND_DATA | FILE_READ_DATA, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                                 NULL, OPEN_EXISTING, 0, NULL);
        OVERLAPPED o = {0};
        BOOL ok;
        o.Offset = 4096;
        ok = LockFileEx(app, 0, 0, 16, 0, &o);
        printf("append-and-read handle: its own shared lock of 4096-4111 %s\n", res(ok));
        STEP(app, "its WriteFile 4", WriteFile(app, "APPD", 4, &n, NULL));
        UnlockFileEx(app, 0, 16, 0, &o);
        resize(holder, 4096);
        ok = LockFileEx(app, LOCKFILE_EXCLUSIVE_LOCK, 0, 16, 0, &o);
        printf("append-and-read handle: its own exclusive lock of 4096-4111 %s\n", res(ok));
        STEP(app, "its WriteFile 4", WriteFile(app, "APPD", 4, &n, NULL));
        UnlockFileEx(app, 0, 16, 0, &o);
        CloseHandle(app);
        resize(holder, 4096);
    }

    printf("\n== zero bytes, partial overlaps, past the end; the holder locks 0-15 (and 5000-5015) exclusively\n");
    {
        HANDLE other = open_rw();
        LOCK(LockFile(holder, 5000, 0, 16, 0), "lock 5000-5015");
        STEP(other, "ReadFile 0 at 4", read_at(other, 4, 0));
        STEP(other, "WriteFile 0 at 4", write_at(other, 4, 0));
        seek(other, 4);
        STEP(other, "ReadFile 0 at the position 4 (no OVERLAPPED)", ReadFile(other, buffer, 0, &n, NULL));
        seek(other, 4);
        STEP(other, "WriteFile 0 at the position 4 (no OVERLAPPED)", WriteFile(other, buffer, 0, &n, NULL));
        STEP(other, "ReadFile 8 at 12 (12-19)", read_at(other, 12, 8));
        STEP(other, "WriteFile 8 at 12 (12-19)", write_at(other, 12, 8));
        STEP(other, "ReadFile 4 at 16 (just past)", read_at(other, 16, 4));
        STEP(other, "ReadFile 4 at 5000 (locked, past the end at 4096)", read_at(other, 5000, 4));
        STEP(other, "ReadFile 4 at 4500 (free, past the end)", read_at(other, 4500, 4));
        STEP(other, "ReadFile 8192 at 0 (starting in the lock)", read_at(other, 0, 8192));
        STEP(other, "ReadFile 8000 at 100 (free bytes, then past the end over the lock at 5000)", read_at(other, 100, 8000));
        STEP(other, "ReadFile 900 at 100 (free bytes, then the lock at 1000... none: free)", read_at(other, 100, 900));
        STEP(other, "WriteFile 4 at 5000 (locked, past the end)", write_at(other, 5000, 4));
        STEP(other, "WriteFile 4 at 4500 (free, past the end)", write_at(other, 4500, 4));
        resize(holder, 4096);
        UnlockFile(holder, 5000, 0, 16, 0);

        printf("\n== where a refused read or write leaves the position (the other handle)\n");
        seek(other, 1000);
        STEP(other, "at 1000, ReadFile 4 with an OVERLAPPED offset of 4", read_at(other, 4, 4));
        seek(other, 1000);
        STEP(other, "at 1000, WriteFile 4 with an OVERLAPPED offset of 4", write_at(other, 4, 4));
        seek(other, 4);
        STEP(other, "at 4, ReadFile 4", ReadFile(other, buffer, 4, &n, NULL));
        seek(other, 4);
        STEP(other, "at 4, WriteFile 4", WriteFile(other, buffer, 4, &n, NULL));
        seek(other, 1000);
        STEP(other, "at 1000, ReadFile 4 with an OVERLAPPED offset of 200 (free)", read_at(other, 200, 4));

        printf("\n== SetEndOfFile across a lock (the other handle; file of 4096 bytes)\n");
        seek(other, 8);
        STEP(other, "to 8 (inside the lock 0-15)", SetEndOfFile(other));
        resize(holder, 4096);
        seek(other, 0);
        STEP(other, "to 0 (cutting off the whole lock 0-15)", SetEndOfFile(other));
        resize(holder, 4096);
        LOCK(LockFile(holder, 1000, 0, 16, 0), "lock 1000-1015");
        seek(other, 500);
        STEP(other, "to 500 (cutting off the lock 1000-1015)", SetEndOfFile(other));
        resize(holder, 4096);
        UnlockFile(holder, 1000, 0, 16, 0);
        LOCK(LockFile(holder, 5000, 0, 16, 0), "lock 5000-5015");
        seek(other, 8192);
        STEP(other, "to 8192 (growing over the lock 5000-5015)", SetEndOfFile(other));
        resize(holder, 4096);
        seek(other, 5008);
        STEP(other, "to 5008 (growing into it)", SetEndOfFile(other));
        resize(holder, 4096);
        {
            FILE_END_OF_FILE_INFO eof;
            eof.EndOfFile.QuadPart = 8;
            STEP(other, "SetFileInformationByHandle FileEndOfFileInfo to 8",
                 SetFileInformationByHandle(other, FileEndOfFileInfo, &eof, sizeof eof));
            resize(holder, 4096);
        }
        {
            int fd = _wopen(FILE0, _O_RDWR | _O_BINARY);
            errno = 0, _doserrno = 0;
            crt("_chsize to 8", _chsize(fd, 8));
            printf("  size %lld\n", size_of(holder));
            resize(holder, 4096);
            _close(fd);
        }
        UnlockFile(holder, 5000, 0, 16, 0);
        UnlockFile(holder, 0, 0, 16, 0);
        {
            OVERLAPPED o = {0};
            LOCK(LockFileEx(holder, 0, 0, 16, 0, &o), "a shared lock of 0-15 instead");
        }
        seek(other, 8);
        STEP(other, "other handle, to 8", SetEndOfFile(other));
        resize(holder, 4096);
        seek(holder, 8);
        STEP(holder, "the holder itself, to 8", SetEndOfFile(holder));
        resize(holder, 4096);
        STEP(holder, "the holder's own WriteFile 0 at 4", write_at(holder, 4, 0));
        STEP(holder, "the holder's own WriteFile 4 at 4", write_at(holder, 4, 4));
        UnlockFile(holder, 0, 0, 16, 0);
        LOCK(LockFile(holder, 0, 0, 16, 0), "an exclusive lock of 0-15 again");
        CloseHandle(other);
    }

    printf("\n== a mapped view of the other handle; the holder locks 0-15 exclusively\n");
    {
        HANDLE other = open_rw();
        HANDLE map = CreateFileMappingW(other, NULL, PAGE_READWRITE, 0, 0, NULL);
        unsigned char *view;
        printf("CreateFileMapping %s\n", res(map != NULL));
        view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, 0);
        printf("MapViewOfFile %s\n", res(view != NULL));
        if (view) {
            __try {
                unsigned char c = view[4];
                printf("  read byte 4 through the view: ok (%u)\n", c);
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                printf("  read byte 4 through the view: exception %08lX\n", GetExceptionCode());
            }
            __try {
                view[4] = 'M';
                printf("  write byte 4 through the view: ok\n");
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                printf("  write byte 4 through the view: exception %08lX\n", GetExceptionCode());
            }
            {
                BOOL ok = FlushViewOfFile(view, 0);
                printf("  FlushViewOfFile %s\n", res(ok));
            }
            {
                OVERLAPPED o = {0};
                char b[4] = {0};
                BOOL ok;
                o.Offset = 4;
                ok = ReadFile(holder, b, 1, &n, &o);
                printf("  the holder reads byte 4: %s, '%c'\n", res(ok), b[0] ? b[0] : '0');
            }
            UnmapViewOfFile(view);
        }
        CloseHandle(map);
        /* The lock taken while a view is mapped. */
        UnlockFile(holder, 0, 0, 16, 0);
        map = CreateFileMappingW(other, NULL, PAGE_READWRITE, 0, 0, NULL);
        view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, 0);
        LOCK(LockFile(holder, 0, 0, 16, 0), "mapped first, then lock 0-15");
        if (view) {
            __try {
                view[5] = 'N';
                printf("  write byte 5 through the view: ok\n");
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                printf("  write byte 5 through the view: exception %08lX\n", GetExceptionCode());
            }
            UnmapViewOfFile(view);
        }
        CloseHandle(map);
        CloseHandle(other);
    }
    CloseHandle(holder);
    return 0;
}
