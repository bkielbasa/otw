/* How long a named section's name lasts: while a handle to it is open, or
 * while a view of it is mapped too (#1504).
 *
 * Each case prints one line, `CASE key=value ...`. A call's result is
 * `ok` or `err N` (GetLastError, set to 0 before the call). `open` is
 * OpenFileMapping of the name, `create` CreateFileMapping of the name
 * again (`err 183` there: ERROR_ALREADY_EXISTS, it gave the existing
 * section), `byte` the first byte of a view of what `create` gave (the
 * old section's 'A', or 00 for a new one), `old` the first byte of the
 * old view after the new view wrote 'B' to its first byte.
 *
 * Run with an argument (the name), it is the child of the `child` cases:
 * it opens the name and prints what it got.
 *
 * cl /nologo /W3 /MT sec1504.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

static char result_text[8][32];
static int result_next;

static const char *R(BOOL ok) {
    char *text = result_text[result_next++ & 7];
    if (ok)
        strcpy(text, "ok");
    else
        sprintf(text, "err%lu", GetLastError());
    return text;
}

static HANDLE make(const char *name, DWORD protect, const char *file) {
    HANDLE f = INVALID_HANDLE_VALUE;
    if (file) {
        f = CreateFileA(file, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, CREATE_ALWAYS, 0, NULL);
        SetFilePointer(f, 0x10000, NULL, FILE_BEGIN);
        SetEndOfFile(f);
    }
    HANDLE s = CreateFileMappingA(f, NULL, protect, 0, 0x10000, name);
    if (file)
        CloseHandle(f);
    return s;
}

static char *map(HANDLE s) {
    char *v = MapViewOfFile(s, FILE_MAP_WRITE, 0, 0, 0x10000);
    /* (A SEC_RESERVE section's first page needs committing first; for
     * the others it is committed already.) */
    if (v)
        VirtualAlloc(v, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    return v;
}

/* After the case left `old` (a view of the first section, its first byte
 * 'A') and no handle or a handle as it says: what the name gives. */
static void probe(const char *label, const char *name, char *old, DWORD protect, const char *file) {
    SetLastError(0);
    HANDLE o = OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, name);
    char opened[32];
    strcpy(opened, R(o != NULL));
    if (o)
        CloseHandle(o);
    SetLastError(0);
    HANDLE c = file ? make(name, protect, NULL) : CreateFileMappingA(INVALID_HANDLE_VALUE, NULL, protect, 0, 0x10000, name);
    DWORD create_error = GetLastError();
    int byte = -1, old_byte = -1;
    if (c) {
        char *v = map(c);
        if (v) {
            byte = (unsigned char)v[0];
            v[0] = 'B';
            if (old)
                old_byte = (unsigned char)old[0];
            UnmapViewOfFile(v);
        }
        CloseHandle(c);
    }
    printf("%s open=%s create=%s/err%lu byte=%02x old=%02x\n", label, opened, c ? "ok" : "fail", create_error, byte & 0xff, old_byte & 0xff);
}

static void child(const char *self, const char *name, const char *label) {
    char line[512];
    sprintf(line, "\"%s\" %s %s", self, name, label);
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    fflush(stdout);
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("%s child=%s\n", label, R(FALSE));
        return;
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
}

static void run(const char *self, const char *kind, DWORD protect, const char *file) {
    char name[64], label[64];
    char *v, *w;
    HANDLE s, t;

    /* The handle closed, a view left. */
    sprintf(name, "Local\\otw1504-%s-a", kind);
    s = make(name, protect, file);
    v = map(s);
    v[0] = 'A';
    printf("%s-view-left close=%s\n", kind, R(CloseHandle(s)));
    sprintf(label, "%s-view-left", kind);
    probe(label, name, v, protect, file);
    sprintf(label, "%s-view-left-child", kind);
    child(self, name, label);
    UnmapViewOfFile(v);
    sprintf(label, "%s-view-left-then-unmapped", kind);
    probe(label, name, NULL, protect, file);

    /* No view, the handle closed. */
    sprintf(name, "Local\\otw1504-%s-b", kind);
    s = make(name, protect, file);
    v = map(s);
    v[0] = 'A';
    UnmapViewOfFile(v);
    CloseHandle(s);
    sprintf(label, "%s-all-gone", kind);
    probe(label, name, NULL, protect, file);

    /* Two handles, one closed, the view unmapped. */
    sprintf(name, "Local\\otw1504-%s-c", kind);
    s = make(name, protect, file);
    t = OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, name);
    v = map(s);
    v[0] = 'A';
    UnmapViewOfFile(v);
    CloseHandle(s);
    w = map(t);
    sprintf(label, "%s-second-handle byte=%02x", kind, w ? (unsigned char)w[0] : 0xff);
    if (w)
        UnmapViewOfFile(w);
    probe(label, name, NULL, protect, file);
    CloseHandle(t);

    /* A duplicate of the handle left. */
    sprintf(name, "Local\\otw1504-%s-d", kind);
    s = make(name, protect, file);
    DuplicateHandle(GetCurrentProcess(), s, GetCurrentProcess(), &t, 0, FALSE, DUPLICATE_SAME_ACCESS);
    v = map(s);
    v[0] = 'A';
    CloseHandle(s);
    sprintf(label, "%s-duplicate-left", kind);
    probe(label, name, v, protect, file);
    UnmapViewOfFile(v);
    CloseHandle(t);
}

int main(int argc, char **argv) {
    if (argc > 2) {
        SetLastError(0);
        HANDLE o = OpenFileMappingA(FILE_MAP_ALL_ACCESS, FALSE, argv[1]);
        printf("%s open=%s\n", argv[2], R(o != NULL));
        return 0;
    }
    printf("pointer=%u\n", (unsigned)sizeof(void *));
    run(argv[0], "page", PAGE_READWRITE, NULL);
    run(argv[0], "reserve", PAGE_READWRITE | SEC_RESERVE, NULL);
    run(argv[0], "file", PAGE_READWRITE, "s1504.bin");
    return 0;
}
