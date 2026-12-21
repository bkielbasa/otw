/* The C runtime's _chsize and _chsize_s (#1190): growing a file (and what
 * the new bytes hold), shrinking it, the same size, where the descriptor's
 * position is afterwards (before, inside and past the new end), a
 * read-only, write-only, text-mode and appending descriptor, a closed or
 * invalid descriptor and a negative size.
 *
 * Each line: the return value, errno and _doserrno, the file's size
 * (_filelengthi64) and the descriptor's position (_telli64) after; for a
 * grown file whether the new bytes are all zero.
 *
 * cl /nologo /W3 chsize1190.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <io.h>
#include <fcntl.h>
#include <errno.h>
#include <stdlib.h>
#include <sys/stat.h>

#define PATH "C:\\Chsize1190.data"

static void quiet(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t r) {
    (void)e; (void)f; (void)file; (void)line; (void)r;
}

static int make(int flags, int size, const char *fill) {
    FILE *f;
    int i;
    _chmod(PATH, _S_IREAD | _S_IWRITE);
    remove(PATH);
    f = fopen(PATH, "wb");
    for (i = 0; i < size; i++) fputc(fill[i % strlen(fill)], f);
    fclose(f);
    return _open(PATH, flags);
}

static void after(int fd) {
    printf(" size %lld, position %lld\n", _filelengthi64(fd), _telli64(fd));
}

static void zeros(int fd, long from, long to) {
    char buf[256];
    long at;
    int bad = 0, n, i;
    long long keep = _telli64(fd);
    _lseeki64(fd, from, SEEK_SET);
    for (at = from; at < to; at += n) {
        n = _read(fd, buf, (unsigned)(to - at < 256 ? to - at : 256));
        if (n <= 0) { bad = -1; break; }
        for (i = 0; i < n; i++) if (buf[i] != 0) bad++;
    }
    printf("  bytes %ld-%ld: %s\n", from, to - 1, bad == 0 ? "all zero" : bad < 0 ? "short read" : "not zero");
    _lseeki64(fd, keep, SEEK_SET);
}

static void head(int fd, int n) {
    char buf[64];
    long long keep = _telli64(fd);
    int got, i;
    _lseeki64(fd, 0, SEEK_SET);
    got = _read(fd, buf, n);
    printf("  first bytes:");
    for (i = 0; i < got; i++) printf(" %02x", (unsigned char)buf[i]);
    printf("\n");
    _lseeki64(fd, keep, SEEK_SET);
}

static void try_chsize(const char *what, int fd, long size) {
    int r;
    errno = 0; _doserrno = 0;
    r = _chsize(fd, size);
    printf("%s: _chsize(%ld) %d, errno %d, _doserrno %lu,", what, size, r, errno, _doserrno);
    if (fd >= 0 && _telli64(fd) >= 0) after(fd); else printf("\n");
}

static void try_chsize_s(const char *what, int fd, long long size) {
    int r;
    errno = 0; _doserrno = 0;
    r = _chsize_s(fd, size);
    printf("%s: _chsize_s(%lld) %d, errno %d, _doserrno %lu,", what, size, r, errno, _doserrno);
    if (fd >= 0 && _telli64(fd) >= 0) after(fd); else printf("\n");
}

int main(void) {
    int fd, round;
    _set_invalid_parameter_handler(quiet);
    printf("Windows %lu.%lu.%lu\n", (DWORD)(LOBYTE(LOWORD(GetVersion()))),
           (DWORD)(HIBYTE(LOWORD(GetVersion()))), (DWORD)(HIWORD(GetVersion())));

    for (round = 0; round < 2; round++) {
        printf("\n== %s\n", round == 0 ? "_chsize" : "_chsize_s");
#define CUT(w, fd, n) (round == 0 ? try_chsize(w, fd, n) : try_chsize_s(w, fd, n))

        fd = make(_O_RDWR | _O_BINARY, 10, "abcdefghij");
        _lseeki64(fd, 4, SEEK_SET);
        CUT("grow 10 to 100, position 4", fd, 100);
        zeros(fd, 10, 100);
        head(fd, 12);
        CUT("same size 100", fd, 100);
        CUT("shrink to 6, position 4", fd, 6);
        head(fd, 8);
        _lseeki64(fd, 50, SEEK_SET);
        CUT("shrink to 3, position 50", fd, 3);
        CUT("grow to 20, position 50", fd, 20);
        zeros(fd, 3, 20);
        _lseeki64(fd, 0, SEEK_END);
        CUT("grow to 70000, position at the end 20", fd, 70000);
        zeros(fd, 20, 70000);
        CUT("to 0", fd, 0);
        CUT("size -1", fd, -1);
        CUT("size -100", fd, -100);
        _close(fd);

        fd = make(_O_RDONLY | _O_BINARY, 10, "abcdefghij");
        CUT("read-only descriptor, grow to 20", fd, 20);
        CUT("read-only descriptor, shrink to 5", fd, 5);
        CUT("read-only descriptor, same size 10", fd, 10);
        _close(fd);

        fd = make(_O_WRONLY | _O_BINARY, 10, "abcdefghij");
        CUT("write-only descriptor, grow to 30", fd, 30);
        CUT("write-only descriptor, shrink to 5", fd, 5);
        _close(fd);

        fd = make(_O_RDWR | _O_TEXT, 4, "ab\n");
        _lseeki64(fd, 2, SEEK_SET);
        CUT("text descriptor, grow 4 to 12, position 2", fd, 12);
        head(fd, 12);
        _close(fd);

        fd = make(_O_RDWR | _O_APPEND | _O_BINARY, 10, "abcdefghij");
        _lseeki64(fd, 3, SEEK_SET);
        CUT("appending descriptor, grow to 25, position 3", fd, 25);
        zeros(fd, 10, 25);
        CUT("appending descriptor, shrink to 4", fd, 4);
        _close(fd);

        _chmod(PATH, _S_IREAD | _S_IWRITE);
        fd = make(_O_RDWR | _O_BINARY, 10, "abcdefghij");
        _chmod(PATH, _S_IREAD);
        CUT("read-write descriptor of a file made read-only after, grow to 20", fd, 20);
        _close(fd);
        _chmod(PATH, _S_IREAD | _S_IWRITE);

        CUT("closed descriptor", fd, 10);
        CUT("descriptor -1", -1, 10);
        CUT("descriptor 5000", 5000, 10);
#undef CUT
    }
    remove(PATH);
    return 0;
}
