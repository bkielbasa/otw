/* A C run-time stream's buffer (#999) and the move/size loop's outline
 * (#1011), printed for OTW's unit tests.
 *
 *     cl /nologo /W3 probe999.c user32.lib gdi32.lib
 *     probe999.exe crt ucrtbase > probe999-crt-ucrtbase.txt
 *     probe999.exe crt msvcrt > probe999-crt-msvcrt.txt
 *     probe999.exe outline > probe999-outline.txt
 *     probe999.exe std1019 ucrtbase > probe1019-std-ucrtbase.txt
 *     probe999.exe std1019 msvcrt > probe1019-std-msvcrt.txt
 *
 * `crt DLL`: the stream functions are looked up in DLL (ucrtbase or
 * msvcrt) with GetProcAddress, as crtlocale.c does. Lines:
 *   read case=NAME mode=M size=N z=Z => ...
 *       a file of N bytes, lines of eight letters and CR LF, a Ctrl+Z
 *       at Z (-1: none), read with fgetc: after the first character
 *       ftell and the descriptor's position (_lseek(fd, 0, SEEK_CUR)),
 *       the same after 100, 4000, 4096 and 5000 characters, then at the
 *       end the count, feof, ftell, the position; then fseek(0,
 *       SEEK_CUR) and the next three fgetc and the position
 *   fread case=NAME mode=M size=N z=Z ask=K => one fread of K bytes:
 *       what it gave, ftell, the position
 *   write case=NAME mode=M => ... disk=N: the file's size as another
 *       handle sees it at that point (MSVC evaluates printf's arguments
 *       right to left: a disk= printed beside a call's answer is the
 *       size before that call)
 *   exit how=HOW => file=HEX out=HEX: a child process that wrote "abc\n"
 *       to a stream of its own and "out\n" to the DLL's stdout (a file)
 *       and then ended by HOW
 *
 * `std1019 DLL` (#1019): the standard streams' buffers. Lines:
 *   std1019 stream=out|err target=file|pipe|console vbuf=V => ...
 *       a child whose stdout or stderr is a file, a pipe or a console of
 *       its own (the other standard handles NUL), after setvbuf as V says
 *       (default: none; nbf _IONBF; fbf100 _IOFBF 100; lbf100 _IOLBF
 *       100): _isatty, then fputc 'a', fputs "bc\n", fwrite of 5000 'x',
 *       WriteFile "W" on the same handle, fputs "d", fflush, fputs "e",
 *       each followed by how much had reached the target (a file's size,
 *       the bytes waiting in the pipe, the console's characters that are
 *       not spaces); after the child ended, the target's final size, its
 *       last bytes and where the W is
 *   std1019 stream=in target=file|pipe vbuf=default|nbf => fgetc, then
 *       the handle's position (file) or the bytes left in the pipe, the
 *       same after fgets, from 5000 bytes of "line\r\n"
 *   end1019 how=HOW => file=HEX out=HEX: as `exit` lines, the process
 *       ended by FreeLibrary of the DLL and TerminateProcess,
 *       ExitThread of the first thread while a worker goes on (the
 *       worker last), a worker that wrote to both and ended before
 *       TerminateProcess, and the same before ExitProcess
 *
 * `outline`: SPI_SETDRAGFULLWINDOWS FALSE, the move/size loop of a
 * WS_OVERLAPPEDWINDOW window at 100,100, 400 x 300, driven by SendInput
 * from a second thread: at each WM_MOVING and WM_SIZING, at
 * WM_CAPTURECHANGED, WM_EXITSIZEMOVE and after the loop, which pixels of
 * two areas of the screen differ from before the loop began (BitBlt of
 * the screen DC), as runs `y x0-x1 xor=RRGGBB` (the XOR of the two). */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

/* ── crt ─────────────────────────────────────────────────────────────── */

typedef void FILEP;
static HMODULE dll;
static FILEP *(__cdecl *p_fopen)(const char *, const char *);
static int (__cdecl *p_fclose)(FILEP *);
static int (__cdecl *p_fgetc)(FILEP *);
static int (__cdecl *p_fputc)(int, FILEP *);
static int (__cdecl *p_fputs)(const char *, FILEP *);
static size_t (__cdecl *p_fwrite)(const void *, size_t, size_t, FILEP *);
static size_t (__cdecl *p_fread)(void *, size_t, size_t, FILEP *);
static long (__cdecl *p_ftell)(FILEP *);
static int (__cdecl *p_fseek)(FILEP *, long, int);
static int (__cdecl *p_fflush)(FILEP *);
static int (__cdecl *p_feof)(FILEP *);
static int (__cdecl *p_setvbuf)(FILEP *, char *, int, size_t);
static void (__cdecl *p_setbuf)(FILEP *, char *);
static int (__cdecl *p_fileno)(FILEP *);
static long (__cdecl *p_lseek)(int, long, int);
static int (__cdecl *p_flushall)(void);
static int *(__cdecl *p_errno)(void);
static void (__cdecl *p_exit)(int);
static void (__cdecl *p__exit)(int);
static FILEP *(__cdecl *p_acrt_iob)(unsigned);
static char *(__cdecl *p_iob_func)(void);
static void *(__cdecl *p_set_iph)(void *);
static int (__cdecl *p_isatty)(int);
static char *(__cdecl *p_fgets)(char *, int, FILEP *);

static const char *TMP = "PROBE999.TMP";
static char dll_name[64];

static void *get(const char *name) {
    void *f = (void *)GetProcAddress(dll, name);
    return f;
}

static void __cdecl iph(const wchar_t *e, const wchar_t *f, const wchar_t *fn, unsigned line, uintptr_t r) {
    (void)e, (void)f, (void)fn, (void)line, (void)r;
    printf(" invalid-parameter");
}

static void load(const char *name) {
    snprintf(dll_name, sizeof dll_name, "%s", name);
    char path[MAX_PATH];
    snprintf(path, sizeof path, "%s.dll", name);
    dll = LoadLibraryA(path);
    if (!dll) {
        printf("no %s\n", path);
        exit(2);
    }
    p_fopen = get("fopen");
    p_fclose = get("fclose");
    p_fgetc = get("fgetc");
    p_fputc = get("fputc");
    p_fputs = get("fputs");
    p_fwrite = get("fwrite");
    p_fread = get("fread");
    p_ftell = get("ftell");
    p_fseek = get("fseek");
    p_fflush = get("fflush");
    p_feof = get("feof");
    p_setvbuf = get("setvbuf");
    p_setbuf = get("setbuf");
    p_fileno = get("_fileno");
    p_lseek = get("_lseek");
    p_flushall = get("_flushall");
    p_errno = get("_errno");
    p_exit = get("exit");
    p__exit = get("_exit");
    p_acrt_iob = get("__acrt_iob_func");
    p_iob_func = get("__iob_func");
    p_set_iph = get("_set_invalid_parameter_handler");
    p_isatty = get("_isatty");
    p_fgets = get("fgets");
    if (p_set_iph)
        p_set_iph((void *)iph);
}

static int serr(void) {
    int e = *p_errno();
    *p_errno() = 0;
    return e;
}

/* The file's size as another handle sees it. */
static long long disk(void) {
    HANDLE h = CreateFileA(TMP, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, 0, OPEN_EXISTING, 0, 0);
    if (h == INVALID_HANDLE_VALUE)
        return -1;
    LARGE_INTEGER size;
    size.QuadPart = -2;
    GetFileSizeEx(h, &size);
    CloseHandle(h);
    return size.QuadPart;
}

static void put_file(const unsigned char *bytes, int n) {
    HANDLE h = CreateFileA(TMP, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
    DWORD done;
    WriteFile(h, bytes, n, &done, 0);
    CloseHandle(h);
}

static unsigned char content[20000];
static int make(int size, int z) {
    for (int i = 0; i < size; i++) {
        int k = i % 10;
        content[i] = k == 8 ? '\r' : k == 9 ? '\n' : (unsigned char)('a' + (i / 10 + k) % 26);
    }
    if (z >= 0 && z < size)
        content[z] = 0x1A;
    put_file(content, size);
    return size;
}

static void tell(const char *key, FILEP *f) {
    printf(" %s=%ld/%ld", key, p_ftell(f), p_lseek(p_fileno(f), 0, SEEK_CUR));
}

static void read_case(const char *name, const char *mode, int size, int z, int vbuf) {
    make(size, z);
    printf("read case=%s mode=%s size=%d z=%d =>", name, mode, size, z);
    FILEP *f = p_fopen(TMP, mode);
    if (!f) {
        printf(" fopen=NULL\n");
        return;
    }
    if (vbuf >= 0)
        printf(" setvbuf=%d", p_setvbuf(f, 0, vbuf ? _IOFBF : _IONBF, vbuf));
    int n = 0, c;
    while ((c = p_fgetc(f)) != EOF) {
        n++;
        if (n == 1 || n == 100 || n == 4000 || n == 4096 || n == 5000) {
            char key[16];
            snprintf(key, sizeof key, "at%d", n);
            tell(key, f);
        }
    }
    printf(" count=%d feof=%d", n, p_feof(f) != 0);
    tell("end", f);
    printf(" fseek=%d", p_fseek(f, 0, SEEK_CUR));
    tell("then", f);
    printf(" next=");
    for (int i = 0; i < 3; i++)
        printf("%s%d", i ? "," : "", p_fgetc(f));
    tell("after", f);
    p_fclose(f);
    printf("\n");
}

static void fread_case(const char *name, const char *mode, int size, int z, int ask) {
    static unsigned char buf[20000];
    make(size, z);
    printf("fread case=%s mode=%s size=%d z=%d ask=%d =>", name, mode, size, z, ask);
    FILEP *f = p_fopen(TMP, mode);
    printf(" got=%d", (int)p_fread(buf, 1, ask, f));
    tell("tell", f);
    printf(" got2=%d", (int)p_fread(buf, 1, ask, f));
    tell("tell2", f);
    p_fclose(f);
    printf("\n");
}

static void fill(FILEP *f, int from, int to) {
    for (int i = from; i < to; i++)
        p_fputc(i % 10 == 9 ? '\n' : 'x', f);
}

static void write_cases(void) {
    static const char *MODES[] = {"w", "wb"};
    static char vb[1000];
    for (int m = 0; m < 2; m++) {
        const char *mode = MODES[m];
        FILEP *f;
        printf("write case=fputs mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        printf(" ret=%d disk=%lld", p_fputs("abc\n", f), disk());
        printf(" ftell=%ld disk=%lld", p_ftell(f), disk());
        printf(" fflush=%d disk=%lld", p_fflush(f), disk());
        printf(" fclose=%d disk=%lld\n", p_fclose(f), disk());

        printf("write case=fill mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        static const int marks[] = {1, 512, 4095, 4096, 4097, 8191, 8192, 8193, 12289};
        int at = 0;
        for (int i = 0; i < 9; i++) {
            fill(f, at, marks[i]);
            at = marks[i];
            printf(" %d:disk=%lld", at, disk());
        }
        p_fclose(f);
        printf(" closed:disk=%lld\n", disk());

        printf("write case=fwrite-big mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        memset(vb, 'y', sizeof vb);
        p_fputc('a', f);
        static char big[9000];
        memset(big, 'z', sizeof big);
        printf(" ret=%d disk=%lld", (int)p_fwrite(big, 1, 9000, f), disk());
        printf(" ftell=%ld", p_ftell(f));
        p_fclose(f);
        printf(" closed:disk=%lld\n", disk());

        printf("write case=nobuf mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        printf(" setvbuf=%d", p_setvbuf(f, 0, _IONBF, 0));
        printf(" ret=%d disk=%lld", p_fputs("abc\n", f), disk());
        p_fclose(f);
        printf("\n");

        printf("write case=fbf100 mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        printf(" setvbuf=%d", p_setvbuf(f, 0, _IOFBF, 100));
        fill(f, 0, 99);
        printf(" 99:disk=%lld", disk());
        fill(f, 99, 100);
        printf(" 100:disk=%lld", disk());
        fill(f, 100, 101);
        printf(" 101:disk=%lld", disk());
        fill(f, 101, 250);
        printf(" 250:disk=%lld", disk());
        p_fclose(f);
        printf("\n");

        printf("write case=own100 mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        printf(" setvbuf=%d", p_setvbuf(f, vb, _IOFBF, 100));
        fill(f, 0, 100);
        printf(" 100:disk=%lld", disk());
        fill(f, 100, 101);
        printf(" 101:disk=%lld", disk());
        p_fclose(f);
        printf("\n");

        printf("write case=lbf mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        printf(" setvbuf=%d", p_setvbuf(f, 0, _IOLBF, 100));
        printf(" ret=%d disk=%lld", p_fputs("abc\n", f), disk());
        p_fclose(f);
        printf("\n");

        static const int sizes[] = {0, 1, 2, 3, 511, 512, 513, 4096, 70000};
        for (int i = 0; i < 9; i++) {
            printf("write case=fbf-size%d mode=%s =>", sizes[i], mode);
            f = p_fopen(TMP, mode);
            *p_errno() = 0;
            printf(" setvbuf=%d", p_setvbuf(f, 0, _IOFBF, sizes[i]));
            printf(" errno=%d", serr());
            fill(f, 0, 600);
            printf(" 600:disk=%lld", disk());
            fill(f, 600, 5000);
            printf(" 5000:disk=%lld", disk());
            p_fclose(f);
            printf("\n");
        }

        printf("write case=bad-mode mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        *p_errno() = 0;
        printf(" setvbuf=%d", p_setvbuf(f, 0, 5, 100));
        printf(" errno=%d", serr());
        p_fclose(f);
        printf("\n");

        printf("write case=late mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        p_fputs("abc", f);
        printf(" disk=%lld", disk());
        printf(" setvbuf=%d", p_setvbuf(f, 0, _IONBF, 0));
        printf(" errno=%d disk=%lld", serr(), disk());
        printf(" ret=%d disk=%lld", p_fputs("de", f), disk());
        p_fclose(f);
        printf(" closed:disk=%lld\n", disk());

        printf("write case=setbuf-null mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        p_setbuf(f, 0);
        printf(" ret=%d disk=%lld", p_fputs("abc\n", f), disk());
        p_fclose(f);
        printf("\n");

        printf("write case=setbuf mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        p_setbuf(f, vb);
        fill(f, 0, 511);
        printf(" 511:disk=%lld", disk());
        fill(f, 511, 512);
        printf(" 512:disk=%lld", disk());
        fill(f, 512, 513);
        printf(" 513:disk=%lld", disk());
        p_fclose(f);
        printf("\n");

        printf("write case=fseek mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        p_fputs("abc\n", f);
        printf(" fseek=%d disk=%lld", p_fseek(f, 0, SEEK_CUR), disk());
        p_fputs("de", f);
        printf(" fseek0=%d disk=%lld", p_fseek(f, 0, SEEK_SET), disk());
        p_fclose(f);
        printf("\n");

        printf("write case=flushall mode=%s =>", mode);
        f = p_fopen(TMP, mode);
        p_fputs("abc\n", f);
        printf(" flushall=%d disk=%lld", p_flushall(), disk());
        p_fputs("de", f);
        printf(" fflush-null=%d disk=%lld", p_fflush(0), disk());
        p_fclose(f);
        printf("\n");

        printf("write case=w+read mode=%s+ =>", mode);
        char plus[4];
        snprintf(plus, sizeof plus, "%s+", mode);
        f = p_fopen(TMP, plus);
        p_fputs("abc\n", f);
        printf(" disk=%lld fseek0=%d disk=%lld", disk(), p_fseek(f, 0, SEEK_SET), disk());
        printf(" fgetc=%d", p_fgetc(f));
        tell("tell", f);
        p_fclose(f);
        printf("\n");
    }
}

static void exit_cases(const char *self) {
    static const char *HOWS[] = {"exit", "_exit", "ExitProcess", "TerminateProcess", "FreeLibrary", "ExitThread", "return"};
    for (int i = 0; i < 7; i++) {
        DeleteFileA(TMP);
        DeleteFileA("PROBE999.OUT");
        SECURITY_ATTRIBUTES sa = {sizeof sa, 0, TRUE};
        HANDLE out = CreateFileA("PROBE999.OUT", GENERIC_WRITE, FILE_SHARE_READ, &sa, CREATE_ALWAYS, 0, 0);
        STARTUPINFOA si;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdOutput = out;
        si.hStdError = out;
        si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
        PROCESS_INFORMATION pi;
        char cmd[512];
        snprintf(cmd, sizeof cmd, "\"%s\" child %s %s", self, dll_name, HOWS[i]);
        if (!CreateProcessA(0, cmd, 0, 0, TRUE, CREATE_NO_WINDOW, 0, 0, &si, &pi)) {
            printf("exit how=%s => CreateProcess %lu\n", HOWS[i], GetLastError());
            CloseHandle(out);
            continue;
        }
        CloseHandle(out);
        WaitForSingleObject(pi.hProcess, 30000);
        DWORD code = 0;
        GetExitCodeProcess(pi.hProcess, &code);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        printf("exit how=%s => code=%lu", HOWS[i], code);
        static const char *FILES[] = {"PROBE999.TMP", "PROBE999.OUT"};
        for (int k = 0; k < 2; k++) {
            unsigned char bytes[64];
            DWORD n = 0;
            HANDLE h = CreateFileA(FILES[k], GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0, OPEN_EXISTING, 0, 0);
            if (h != INVALID_HANDLE_VALUE) {
                ReadFile(h, bytes, sizeof bytes, &n, 0);
                CloseHandle(h);
            }
            printf(" %s=", k ? "out" : "file");
            if (h == INVALID_HANDLE_VALUE)
                printf("none");
            else if (!n)
                printf("-");
            for (DWORD j = 0; j < n; j++)
                printf("%02x", bytes[j]);
        }
        printf("\n");
    }
}

static DWORD WINAPI end_thread(void *arg) {
    (void)arg;
    return 0;
}

static int child(const char *how) {
    FILEP *f = p_fopen(TMP, "w");
    p_fputs("abc\n", f);
    FILEP *out = p_acrt_iob ? p_acrt_iob(1) : (FILEP *)(p_iob_func() + 1 * (2 * sizeof(void *) + 4 * sizeof(int) + 2 * sizeof(void *)));
    p_fputs("out\n", out);
    if (!strcmp(how, "exit"))
        p_exit(3);
    if (!strcmp(how, "_exit"))
        p__exit(3);
    if (!strcmp(how, "ExitProcess"))
        ExitProcess(3);
    if (!strcmp(how, "TerminateProcess"))
        TerminateProcess(GetCurrentProcess(), 3);
    if (!strcmp(how, "FreeLibrary")) {
        FreeLibrary(dll);
        ExitProcess(3);
    }
    if (!strcmp(how, "ExitThread")) {
        CloseHandle(CreateThread(0, 0, end_thread, 0, 0, 0));
        ExitThread(3);
    }
    return 3;
}

/* ── std1019: the standard streams' buffers (#1019) ─────────────────── */

/* The child's log: lines written with WriteFile to PROBE1019.LOG, which
 * the parent prints after it. */
static HANDLE log1019 = INVALID_HANDLE_VALUE;
static void say(const char *fmt, ...) {
    char line[512];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    DWORD done;
    if (n > 0)
        WriteFile(log1019, line, (DWORD)n, &done, 0);
}

static FILEP *std_stream(unsigned i) {
    return p_acrt_iob ? p_acrt_iob(i) : (FILEP *)(p_iob_func() + i * (2 * sizeof(void *) + 4 * sizeof(int) + 2 * sizeof(void *)));
}

/* What reached the target so far: a file's size (another handle), the
 * bytes waiting in a pipe (its read end, inherited), the characters
 * that are not spaces in the console's screen buffer. */
static const char *target1019;
static HANDLE pipe_read1019;
static long long arrived(void) {
    if (!strcmp(target1019, "file")) {
        HANDLE h = CreateFileA("PROBE1019.OUT", 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, 0, OPEN_EXISTING, 0, 0);
        LARGE_INTEGER size;
        size.QuadPart = -2;
        GetFileSizeEx(h, &size);
        CloseHandle(h);
        return size.QuadPart;
    }
    if (!strcmp(target1019, "pipe")) {
        DWORD avail = 0;
        if (!PeekNamedPipe(pipe_read1019, 0, 0, 0, &avail, 0))
            return -1000 - (long long)GetLastError();
        return avail;
    }
    HANDLE con = CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, 0, OPEN_EXISTING, 0, 0);
    CONSOLE_SCREEN_BUFFER_INFO info;
    long long count = 0;
    if (GetConsoleScreenBufferInfo(con, &info)) {
        static char cells[1 << 20];
        DWORD n = (DWORD)info.dwSize.X * info.dwSize.Y, got = 0;
        if (n > sizeof cells)
            n = sizeof cells;
        COORD at = {0, 0};
        ReadConsoleOutputCharacterA(con, cells, n, at, &got);
        for (DWORD i = 0; i < got; i++)
            count += cells[i] != ' ';
    } else {
        count = -1000 - (long long)GetLastError();
    }
    CloseHandle(con);
    return count;
}

/* `probe999.exe stdchild DLL STREAM TARGET VBUF [PIPEREAD]`: STREAM out,
 * err or in; the steps and what had arrived after each. */
static int std_child(const char *which, const char *target, const char *vbuf, const char *piperead) {
    log1019 = CreateFileA("PROBE1019.LOG", GENERIC_WRITE, FILE_SHARE_READ, 0, CREATE_ALWAYS, 0, 0);
    target1019 = target;
    if (piperead)
        pipe_read1019 = (HANDLE)(uintptr_t)_strtoui64(piperead, 0, 16);
    unsigned index = !strcmp(which, "in") ? 0 : !strcmp(which, "out") ? 1 : 2;
    FILEP *s = std_stream(index);
    say(" isatty=%d", p_isatty(index));
    if (!strcmp(vbuf, "nbf"))
        say(" setvbuf=%d", p_setvbuf(s, 0, 0x0004, 0));
    else if (!strcmp(vbuf, "fbf100"))
        say(" setvbuf=%d", p_setvbuf(s, 0, 0x0000, 100));
    else if (!strcmp(vbuf, "lbf100"))
        say(" setvbuf=%d", p_setvbuf(s, 0, 0x0040, 100));
    if (index == 0) {
        HANDLE in = GetStdHandle(STD_INPUT_HANDLE);
        say(" fgetc=%d", p_fgetc(s));
        if (!strcmp(target, "file"))
            say(" pos=%lu", SetFilePointer(in, 0, 0, FILE_CURRENT));
        else {
            DWORD avail = 0;
            PeekNamedPipe(in, 0, 0, 0, &avail, 0);
            say(" left=%lu", avail);
        }
        char line[64] = {0};
        p_fgets(line, sizeof line, s);
        say(" fgets=%u", (unsigned)strlen(line));
        if (!strcmp(target, "file"))
            say(" pos=%lu", SetFilePointer(in, 0, 0, FILE_CURRENT));
        else {
            DWORD avail = 0;
            PeekNamedPipe(in, 0, 0, 0, &avail, 0);
            say(" left=%lu", avail);
        }
        return 3;
    }
    HANDLE h = GetStdHandle(index == 1 ? STD_OUTPUT_HANDLE : STD_ERROR_HANDLE);
    DWORD done;
    say(" start=%lld", arrived());
    p_fputc('a', s);
    say(" fputc=%lld", arrived());
    p_fputs("bc\n", s);
    say(" fputs=%lld", arrived());
    static char xs[5000];
    memset(xs, 'x', sizeof xs);
    p_fwrite(xs, 1, sizeof xs, s);
    say(" fwrite5000=%lld", arrived());
    WriteFile(h, "W", 1, &done, 0);
    say(" WriteFile=%lld", arrived());
    p_fputs("d", s);
    say(" d=%lld", arrived());
    p_fflush(s);
    say(" fflush=%lld", arrived());
    p_fputs("e", s);
    say(" e=%lld", arrived());
    return 3;
}

/* `probe999.exe endchild DLL HOW`: a stream on a file and stdout (a
 * file) written, then the process ends as HOW says. */
static FILEP *end_file;
static DWORD WINAPI end_sleeper(void *arg) {
    (void)arg;
    Sleep(500);
    return 0;
}
static DWORD WINAPI end_writer(void *arg) {
    (void)arg;
    p_fputs("thr\n", end_file);
    p_fputs("thr\n", std_stream(1));
    return 0;
}
static int end_child(const char *how) {
    end_file = p_fopen(TMP, "w");
    p_fputs("abc\n", end_file);
    p_fputs("out\n", std_stream(1));
    if (!strcmp(how, "FreeLibrary-Terminate")) {
        char name[64];
        snprintf(name, sizeof name, "%s.dll", dll_name);
        FreeLibrary(dll);
        log1019 = CreateFileA("PROBE1019.LOG", GENERIC_WRITE, FILE_SHARE_READ, 0, CREATE_ALWAYS, 0, 0);
        say(" loaded=%d", GetModuleHandleA(name) != 0);
        CloseHandle(log1019);
        TerminateProcess(GetCurrentProcess(), 3);
    }
    if (!strcmp(how, "ExitThread-worker-last")) {
        CloseHandle(CreateThread(0, 0, end_sleeper, 0, 0, 0));
        ExitThread(3);
    }
    if (!strcmp(how, "ExitThread-not-last")) {
        HANDLE t = CreateThread(0, 0, end_writer, 0, 0, 0);
        WaitForSingleObject(t, INFINITE);
        TerminateProcess(GetCurrentProcess(), 3);
    }
    if (!strcmp(how, "worker-ExitProcess")) {
        HANDLE t = CreateThread(0, 0, end_writer, 0, 0, 0);
        WaitForSingleObject(t, INFINITE);
        ExitProcess(3);
    }
    return 3;
}

static void print_hex_tail(const char *name, const unsigned char *b, DWORD n) {
    printf(" %s=%lu", name, n);
    DWORD from = n > 24 ? n - 24 : 0;
    printf(" tail=");
    for (DWORD j = from; j < n; j++)
        printf("%02x", b[j]);
    for (DWORD j = 0; j < n; j++)
        if (b[j] == 'W') {
            printf(" W@%lu", j);
            break;
        }
}

static void print_log(void) {
    HANDLE h = CreateFileA("PROBE1019.LOG", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0, OPEN_EXISTING, 0, 0);
    char text[4096];
    DWORD n = 0;
    if (h != INVALID_HANDLE_VALUE) {
        ReadFile(h, text, sizeof text - 1, &n, 0);
        CloseHandle(h);
    }
    text[n] = 0;
    printf("%s", text);
}

static unsigned char got1019[1 << 16];

static void std_cases(const char *self) {
    static const char *WHICH[] = {"out", "err"};
    static const char *TARGETS[] = {"file", "pipe", "console"};
    static const char *VBUFS[] = {"default", "nbf", "fbf100", "lbf100"};
    SECURITY_ATTRIBUTES sa = {sizeof sa, 0, TRUE};
    HANDLE nul = CreateFileA("NUL", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, OPEN_EXISTING, 0, 0);
    for (int w = 0; w < 2; w++)
        for (int t = 0; t < 3; t++)
            for (int v = 0; v < 4; v++) {
                DeleteFileA("PROBE1019.OUT");
                DeleteFileA("PROBE1019.LOG");
                HANDLE target = 0, rd = 0;
                if (t == 0)
                    target = CreateFileA("PROBE1019.OUT", GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, &sa, CREATE_ALWAYS, 0, 0);
                else if (t == 1)
                    CreatePipe(&rd, &target, &sa, 1 << 16);
                STARTUPINFOA si;
                memset(&si, 0, sizeof si);
                si.cb = sizeof si;
                DWORD flags = CREATE_NO_WINDOW;
                if (t < 2) {
                    si.dwFlags = STARTF_USESTDHANDLES;
                    si.hStdInput = nul;
                    si.hStdOutput = w == 0 ? target : nul;
                    si.hStdError = w == 1 ? target : nul;
                } else {
                    flags = CREATE_NEW_CONSOLE;
                    si.dwFlags = STARTF_USESHOWWINDOW;
                    si.wShowWindow = SW_HIDE;
                }
                char cmd[512];
                snprintf(cmd, sizeof cmd, "\"%s\" stdchild %s %s %s %s %llx", self, dll_name, WHICH[w], TARGETS[t], VBUFS[v], (unsigned long long)(uintptr_t)rd);
                PROCESS_INFORMATION pi;
                printf("std1019 stream=%s target=%s vbuf=%s =>", WHICH[w], TARGETS[t], VBUFS[v]);
                if (!CreateProcessA(0, cmd, 0, 0, TRUE, flags, 0, 0, &si, &pi)) {
                    printf(" CreateProcess %lu\n", GetLastError());
                    if (target)
                        CloseHandle(target);
                    if (rd)
                        CloseHandle(rd);
                    continue;
                }
                WaitForSingleObject(pi.hProcess, 30000);
                DWORD code = 0;
                GetExitCodeProcess(pi.hProcess, &code);
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
                print_log();
                printf(" code=%lu", code);
                DWORD n = 0;
                if (t == 0) {
                    CloseHandle(target);
                    HANDLE h = CreateFileA("PROBE1019.OUT", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0, OPEN_EXISTING, 0, 0);
                    ReadFile(h, got1019, sizeof got1019, &n, 0);
                    CloseHandle(h);
                    print_hex_tail("final", got1019, n);
                } else if (t == 1) {
                    CloseHandle(target);
                    DWORD part;
                    while (n < sizeof got1019 && ReadFile(rd, got1019 + n, sizeof got1019 - n, &part, 0) && part)
                        n += part;
                    CloseHandle(rd);
                    print_hex_tail("final", got1019, n);
                }
                printf("\n");
                fflush(stdout);
            }
    /* stdin from a file and from a pipe of 5000 bytes ("line\r\n"...). */
    static char lines[5000];
    for (int i = 0; i < 5000; i++)
        lines[i] = "line\r\n"[i % 6];
    for (int t = 0; t < 2; t++)
        for (int v = 0; v < 2; v++) {
            HANDLE in = 0, wr = 0;
            DWORD done;
            if (t == 0) {
                HANDLE h = CreateFileA("PROBE1019.IN", GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
                WriteFile(h, lines, sizeof lines, &done, 0);
                CloseHandle(h);
                in = CreateFileA("PROBE1019.IN", GENERIC_READ, FILE_SHARE_READ, &sa, OPEN_EXISTING, 0, 0);
            } else {
                CreatePipe(&in, &wr, &sa, 1 << 16);
                SetHandleInformation(wr, HANDLE_FLAG_INHERIT, 0);
                WriteFile(wr, lines, sizeof lines, &done, 0);
            }
            STARTUPINFOA si;
            memset(&si, 0, sizeof si);
            si.cb = sizeof si;
            si.dwFlags = STARTF_USESTDHANDLES;
            si.hStdInput = in;
            si.hStdOutput = nul;
            si.hStdError = nul;
            char cmd[512];
            snprintf(cmd, sizeof cmd, "\"%s\" stdchild %s in %s %s", self, dll_name, t ? "pipe" : "file", v ? "nbf" : "default");
            PROCESS_INFORMATION pi;
            printf("std1019 stream=in target=%s vbuf=%s =>", t ? "pipe" : "file", v ? "nbf" : "default");
            if (CreateProcessA(0, cmd, 0, 0, TRUE, CREATE_NO_WINDOW, 0, 0, &si, &pi)) {
                WaitForSingleObject(pi.hProcess, 30000);
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
                print_log();
            } else {
                printf(" CreateProcess %lu", GetLastError());
            }
            printf("\n");
            CloseHandle(in);
            if (wr)
                CloseHandle(wr);
        }
    DeleteFileA("PROBE1019.IN");
    /* How the process ends: the file stream's and stdout's buffers. */
    static const char *HOWS[] = {"FreeLibrary-Terminate", "ExitThread-worker-last", "ExitThread-not-last", "worker-ExitProcess"};
    for (int i = 0; i < 4; i++) {
        DeleteFileA(TMP);
        DeleteFileA("PROBE1019.OUT");
        DeleteFileA("PROBE1019.LOG");
        HANDLE out = CreateFileA("PROBE1019.OUT", GENERIC_WRITE, FILE_SHARE_READ, &sa, CREATE_ALWAYS, 0, 0);
        STARTUPINFOA si;
        memset(&si, 0, sizeof si);
        si.cb = sizeof si;
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdOutput = out;
        si.hStdError = nul;
        si.hStdInput = nul;
        char cmd[512];
        snprintf(cmd, sizeof cmd, "\"%s\" endchild %s %s", self, dll_name, HOWS[i]);
        PROCESS_INFORMATION pi;
        printf("end1019 how=%s =>", HOWS[i]);
        if (!CreateProcessA(0, cmd, 0, 0, TRUE, CREATE_NO_WINDOW, 0, 0, &si, &pi)) {
            printf(" CreateProcess %lu\n", GetLastError());
            CloseHandle(out);
            continue;
        }
        CloseHandle(out);
        WaitForSingleObject(pi.hProcess, 30000);
        DWORD code = 0;
        GetExitCodeProcess(pi.hProcess, &code);
        CloseHandle(pi.hProcess);
        CloseHandle(pi.hThread);
        print_log();
        printf(" code=%lu", code);
        static const char *FILES[] = {"PROBE999.TMP", "PROBE1019.OUT"};
        for (int k = 0; k < 2; k++) {
            unsigned char bytes[64];
            DWORD n = 0;
            HANDLE h = CreateFileA(FILES[k], GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, 0, OPEN_EXISTING, 0, 0);
            if (h != INVALID_HANDLE_VALUE) {
                ReadFile(h, bytes, sizeof bytes, &n, 0);
                CloseHandle(h);
            }
            printf(" %s=", k ? "out" : "file");
            if (h == INVALID_HANDLE_VALUE)
                printf("none");
            else if (!n)
                printf("-");
            for (DWORD j = 0; j < n; j++)
                printf("%02x", bytes[j]);
        }
        printf("\n");
        fflush(stdout);
    }
    DeleteFileA(TMP);
    DeleteFileA("PROBE1019.OUT");
    DeleteFileA("PROBE1019.LOG");
    CloseHandle(nul);
}

/* ── outline ─────────────────────────────────────────────────────────── */

static HWND top;
static int log_on;

enum { MOVE, DOWN, UP, KEY };
typedef struct {
    int kind, x, y;
} event;
static event script[64];
static int script_len;
static DWORD script_delay;

static void add(int kind, int x, int y) {
    script[script_len].kind = kind;
    script[script_len].x = x;
    script[script_len].y = y;
    script_len++;
}

static void absolute(INPUT *in, int x, int y) {
    int w = GetSystemMetrics(SM_CXSCREEN), h = GetSystemMetrics(SM_CYSCREEN);
    in->mi.dx = (x * 65536 + w - 1) / w;
    in->mi.dy = (y * 65536 + h - 1) / h;
    in->mi.dwFlags |= MOUSEEVENTF_ABSOLUTE;
}

static DWORD WINAPI typist(void *unused) {
    (void)unused;
    Sleep(script_delay);
    for (int i = 0; i < script_len; i++) {
        INPUT in;
        memset(&in, 0, sizeof in);
        event e = script[i];
        if (e.kind == KEY) {
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = (WORD)e.x;
            SendInput(1, &in, sizeof in);
            Sleep(30);
            in.ki.dwFlags = KEYEVENTF_KEYUP;
        } else {
            in.type = INPUT_MOUSE;
            in.mi.dwFlags = e.kind == MOVE ? MOUSEEVENTF_MOVE : e.kind == DOWN ? MOUSEEVENTF_LEFTDOWN | MOUSEEVENTF_MOVE : MOUSEEVENTF_LEFTUP | MOUSEEVENTF_MOVE;
            absolute(&in, e.x, e.y);
        }
        SendInput(1, &in, sizeof in);
        Sleep(150);
    }
    script_len = 0;
    return 0;
}

static void spin(DWORD ms) {
    DWORD start = GetTickCount();
    MSG m;
    for (;;) {
        while (PeekMessageW(&m, 0, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if (GetTickCount() - start >= ms)
            break;
        Sleep(10);
    }
}

typedef struct {
    int x, y, w, h;
    DWORD *before;
} AREA;
static AREA areas[2] = {{40, 20, 230, 260, 0}, {430, 320, 160, 160, 0}};

static DWORD *grab(const AREA *a) {
    HDC screen = GetDC(0);
    HDC mem = CreateCompatibleDC(screen);
    BITMAPINFO bi;
    memset(&bi, 0, sizeof bi);
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = a->w;
    bi.bmiHeader.biHeight = -a->h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    void *bits = 0;
    HBITMAP bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &bits, 0, 0);
    HGDIOBJ old = SelectObject(mem, bmp);
    BitBlt(mem, 0, 0, a->w, a->h, screen, a->x, a->y, SRCCOPY | CAPTUREBLT);
    GdiFlush();
    DWORD *copy = malloc(a->w * a->h * 4);
    memcpy(copy, bits, a->w * a->h * 4);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    ReleaseDC(0, screen);
    return copy;
}

static void baseline(void) {
    for (int i = 0; i < 2; i++) {
        free(areas[i].before);
        areas[i].before = grab(&areas[i]);
    }
}

static void diff(const char *when) {
    printf("    %s:", when);
    int any = 0;
    for (int i = 0; i < 2; i++) {
        AREA *a = &areas[i];
        DWORD *now = grab(a);
        for (int y = 0; y < a->h; y++) {
            int x = 0;
            while (x < a->w) {
                DWORD v = (now[y * a->w + x] ^ a->before[y * a->w + x]) & 0xFFFFFF;
                if (!v) {
                    x++;
                    continue;
                }
                int x0 = x;
                while (x < a->w && ((now[y * a->w + x] ^ a->before[y * a->w + x]) & 0xFFFFFF) == v)
                    x++;
                printf(" %d %d-%d xor=%06lx", a->y + y, a->x + x0, a->x + x - 1, v);
                any = 1;
            }
        }
        free(now);
    }
    if (!any)
        printf(" none");
    printf("\n");
}

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (log_on && hwnd == top) {
        RECT *r = (RECT *)lp;
        char what[96];
        switch (msg) {
        case WM_ENTERSIZEMOVE:
            diff("WM_ENTERSIZEMOVE");
            break;
        case WM_MOVING:
        case WM_SIZING:
            snprintf(what, sizeof what, "%s %ld %ld %ld %ld", msg == WM_MOVING ? "WM_MOVING" : "WM_SIZING", r->left, r->top, r->right, r->bottom);
            diff(what);
            break;
        case WM_CAPTURECHANGED:
            diff("WM_CAPTURECHANGED");
            break;
        case WM_WINDOWPOSCHANGING:
            diff("WM_WINDOWPOSCHANGING");
            break;
        case WM_EXITSIZEMOVE:
            diff("WM_EXITSIZEMOVE");
            break;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void make_window(void) {
    top = CreateWindowExW(0, L"Probe999", L"top", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 400, 300, 0, 0, GetModuleHandleW(0), 0);
    SetForegroundWindow(top);
    spin(500);
}

static void run_typed(DWORD delay) {
    script_delay = delay;
    HANDLE t = CreateThread(0, 0, typist, 0, 0, 0);
    while (WaitForSingleObject(t, 10) == WAIT_TIMEOUT)
        spin(10);
    CloseHandle(t);
    spin(300);
}

static void drag(const char *what, int x0, int y0, const int *to, int n) {
    printf("  %s:\n", what);
    add(MOVE, x0, y0);
    add(DOWN, x0, y0);
    for (int i = 0; i < n; i++)
        add(MOVE, to[2 * i], to[2 * i + 1]);
    add(UP, to[2 * (n - 1)], to[2 * (n - 1) + 1]);
    make_window();
    baseline();
    log_on = 1;
    run_typed(50);
    diff("after");
    log_on = 0;
    DestroyWindow(top);
    spin(300);
}

static void keyed(const char *what, WPARAM command, const WORD *keys, int n) {
    printf("  %s:\n", what);
    for (int i = 0; i < n; i++)
        add(KEY, keys[i], 0);
    make_window();
    baseline();
    log_on = 1;
    script_delay = 400;
    HANDLE t = CreateThread(0, 0, typist, 0, 0, 0);
    SendMessageW(top, WM_SYSCOMMAND, command, 0);
    while (WaitForSingleObject(t, 10) == WAIT_TIMEOUT)
        spin(10);
    CloseHandle(t);
    spin(300);
    diff("after");
    log_on = 0;
    DestroyWindow(top);
    spin(300);
}

static void outline(void) {
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(0);
    wc.lpszClassName = L"Probe999";
    wc.hbrBackground = (HBRUSH)GetStockObject(WHITE_BRUSH);
    wc.hCursor = LoadCursor(0, IDC_ARROW);
    RegisterClassW(&wc);
    BOOL was = 0, now = 0;
    SystemParametersInfoW(SPI_GETDRAGFULLWINDOWS, 0, &was, 0);
    SystemParametersInfoW(SPI_SETDRAGFULLWINDOWS, FALSE, 0, 0);
    SystemParametersInfoW(SPI_GETDRAGFULLWINDOWS, 0, &now, 0);
    printf("outline: screen %d x %d, SPI_GETDRAGFULLWINDOWS %d, SM_CXFRAME %d SM_CYFRAME %d SM_CXBORDER %d SM_CXPADDEDBORDER %d SM_CXDLGFRAME %d\n", GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN), now,
           GetSystemMetrics(SM_CXFRAME), GetSystemMetrics(SM_CYFRAME), GetSystemMetrics(SM_CXBORDER), GetSystemMetrics(SM_CXPADDEDBORDER), GetSystemMetrics(SM_CXDLGFRAME));
    printf("  a WS_OVERLAPPEDWINDOW window at 100,100, 400 x 300; areas %d,%d %d x %d and %d,%d %d x %d\n", areas[0].x, areas[0].y, areas[0].w, areas[0].h, areas[1].x, areas[1].y, areas[1].w, areas[1].h);
    static const int caption[] = {310, 120, 320, 130, 330, 60};
    drag("a press on the caption at 300,110, moved to 310,120, 320,130, 330,60, let go", 300, 110, caption, 3);
    static const int left[] = {150, 250, 230, 250};
    drag("a press on the left edge at 102,250, moved to 150,250, 230,250, let go", 102, 250, left, 2);
    static const int corner[] = {530, 430, 560, 455};
    drag("a press on the bottom right corner at 497,397, moved to 530,430, 560,455, let go", 497, 397, corner, 2);
    static const WORD move_keys[] = {VK_RIGHT, VK_RIGHT, VK_UP, VK_RETURN};
    keyed("WM_SYSCOMMAND SC_MOVE sent, typed Right Right Up Enter", SC_MOVE, move_keys, 4);
    static const WORD size_keys[] = {VK_RIGHT, VK_RIGHT, VK_DOWN, VK_DOWN, VK_ESCAPE};
    keyed("WM_SYSCOMMAND SC_SIZE sent, typed Right Right Down Down Escape", SC_SIZE, size_keys, 5);
    SystemParametersInfoW(SPI_SETDRAGFULLWINDOWS, was, 0, 0);
}

/* ── main ────────────────────────────────────────────────────────────── */

static DWORD WINAPI watchdog(void *arg) {
    (void)arg;
    Sleep(300000);
    printf("watchdog: no end after 300 s\n");
    fflush(stdout);
    ExitProcess(9);
}

int main(int argc, char **argv) {
    if (argc > 3 && !strcmp(argv[1], "child")) {
        load(argv[2]);
        return child(argv[3]);
    }
    if (argc > 5 && !strcmp(argv[1], "stdchild")) {
        load(argv[2]);
        return std_child(argv[3], argv[4], argv[5], argc > 6 ? argv[6] : 0);
    }
    if (argc > 3 && !strcmp(argv[1], "endchild")) {
        load(argv[2]);
        return end_child(argv[3]);
    }
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    CloseHandle(CreateThread(0, 0, watchdog, 0, 0, 0));
    if (argc > 2 && !strcmp(argv[1], "crt")) {
        load(argv[2]);
        printf("probe999 crt %s\n", argv[2]);
        read_case("small", "r", 17, 14, -1);
        static const char *MODES[] = {"r", "rb", "r+"};
        for (int m = 0; m < 3; m++) {
            read_case("plain", MODES[m], 10000, -1, -1);
            read_case("z100", MODES[m], 10000, 100, -1);
            read_case("z4095", MODES[m], 10000, 4095, -1);
            read_case("z4096", MODES[m], 10000, 4096, -1);
            read_case("z5000", MODES[m], 10000, 5000, -1);
            read_case("z9000", MODES[m], 10000, 9000, -1);
            read_case("z100-vbuf100", MODES[m], 10000, 100, 100);
            read_case("z100-nobuf", MODES[m], 10000, 100, 0);
            fread_case("plain", MODES[m], 10000, -1, 5000);
            fread_case("z100", MODES[m], 10000, 100, 5000);
            fread_case("z5000", MODES[m], 10000, 5000, 3000);
        }
        write_cases();
        exit_cases(argv[0]);
        DeleteFileA(TMP);
        DeleteFileA("PROBE999.OUT");
    } else if (argc > 2 && !strcmp(argv[1], "std1019")) {
        load(argv[2]);
        printf("probe999 std1019 %s\n", argv[2]);
        std_cases(argv[0]);
    } else if (argc > 1 && !strcmp(argv[1], "outline")) {
        outline();
    }
    printf("done\n");
    fflush(stdout);
    return 0;
}
