/* conread2633.c: what a console does with a read that is under way when its
 * thread or process ends or the read is cancelled (#2633).
 *
 *   cl /nologo /W3 /MT conread2633.c && conread2633
 *
 * Each case is a program of its own with a console of its own (`case HOW
 * KIND`). In it a thread, or another program in the same console, starts a
 * read (KIND: file, a ReadFile in line mode; raw, one with the mode 0;
 * input, a ReadConsoleInputW; getch, a _getch; fgets, an fgets of the
 * standard input). "ab" is typed, and then the read is given up as HOW
 * says:
 *   none        nobody reads (the control)
 *   thread      TerminateThread of the reading thread
 *   exit        the program that reads exits
 *   kill        the program that reads is ended by TerminateProcess
 *   cancel      CancelSynchronousIo of the thread, the program goes on
 *   cancelexit  the same in the other program, which then exits
 *   cancellive  the same in the other program, which goes on
 * "c" Enter is typed, then "d" Enter, each read by a ReadFile in line mode
 * for up to two seconds. `row` is the screen's first row.
 *   order: two threads in ReadFile, one after the other, two lines typed.
 */
#include <windows.h>
#include <conio.h>
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define LINE_MODE (ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT)

typedef BOOL(WINAPI *CANCEL)(HANDLE);
static HANDLE g_in, g_out;
static const char *g_label;

struct job {
    const char *kind;
    BOOL ret;
    DWORD gle, n;
    char got[256];
    int value, err, eof, error;
};

static void type_text(const char *s)
{
    INPUT_RECORD r[32];
    DWORD n = 0, w;
    ZeroMemory(r, sizeof r);
    for (; *s && n < 30; s++) {
        r[n].EventType = KEY_EVENT;
        r[n].Event.KeyEvent.bKeyDown = TRUE;
        r[n].Event.KeyEvent.wRepeatCount = 1;
        r[n].Event.KeyEvent.wVirtualKeyCode = *s == '\r' ? VK_RETURN : (WORD)(VkKeyScanA(*s) & 0xff);
        r[n].Event.KeyEvent.uChar.UnicodeChar = (WCHAR)(unsigned char)*s;
        r[n + 1] = r[n];
        r[n + 1].Event.KeyEvent.bKeyDown = FALSE;
        n += 2;
    }
    WriteConsoleInputW(g_in, r, n, &w);
}

static DWORD WINAPI reads(void *p)
{
    struct job *j = p;
    j->n = 0xdead;
    SetLastError(0xdead);
    if (!strcmp(j->kind, "input")) {
        INPUT_RECORD r;
        j->ret = ReadConsoleInputW(g_in, &r, 1, &j->n);
        if (j->ret && j->n == 1 && r.EventType == KEY_EVENT) {
            j->got[0] = (char)r.Event.KeyEvent.uChar.UnicodeChar;
            j->got[1] = r.Event.KeyEvent.bKeyDown ? 'v' : '^';
        }
    } else if (!strcmp(j->kind, "getch")) {
        errno = 0;
        j->value = _getch();
        j->err = errno;
    } else if (!strcmp(j->kind, "fgets")) {
        errno = 0;
        j->ret = fgets(j->got, sizeof j->got, stdin) != NULL;
        j->err = errno;
        j->eof = feof(stdin) != 0;
        j->error = ferror(stdin) != 0;
    } else {
        j->ret = ReadFile(g_in, j->got, sizeof j->got - 1, &j->n, NULL);
    }
    j->gle = GetLastError();
    return 0;
}

static HANDLE start(struct job *j, const char *kind)
{
    ZeroMemory(j, sizeof *j);
    j->kind = kind;
    return CreateThread(NULL, 0, reads, j, 0, NULL);
}

static void result(const char *what, HANDLE t, struct job *j)
{
    const char *s;
    if (WaitForSingleObject(t, 2000) != WAIT_OBJECT_0) {
        printf("%s %s waits\n", g_label, what);
        return;
    }
    printf("%s %s ret=%d gle=%lu", g_label, what, j->ret ? 1 : 0, j->gle);
    if (!strcmp(j->kind, "getch"))
        printf(" value=%d errno=%d", j->value, j->err);
    else if (!strcmp(j->kind, "fgets"))
        printf(" errno=%d eof=%d error=%d", j->err, j->eof, j->error);
    else
        printf(" n=%lu", j->n);
    printf(" text=\"");
    for (s = j->got; *s; s++)
        printf(*s == '\r' ? "\\r" : *s == '\n' ? "\\n" : "%c", *s);
    printf("\"\n");
}

static void events(const char *what)
{
    DWORD n = 0xdead;
    GetNumberOfConsoleInputEvents(g_in, &n);
    printf("%s %s events=%lu\n", g_label, what, n);
}

static void cancel(HANDLE t)
{
    CANCEL f = (CANCEL)GetProcAddress(GetModuleHandleA("kernel32"), "CancelSynchronousIo");
    BOOL ok;
    SetLastError(0);
    ok = f(t);
    printf("%s cancelled=%d gle=%lu\n", g_label, ok ? 1 : 0, GetLastError());
}

static void set_mode(const char *kind)
{
    SetConsoleMode(g_in, strcmp(kind, "raw") ? LINE_MODE : 0);
}

/* The other program in the console: it reads on a thread, and does as `how`
 * says when `go` is set. */
static int other(const char *how, const char *kind, HANDLE ready, HANDLE go)
{
    static struct job j;
    HANDLE t = start(&j, kind);
    Sleep(300);
    SetEvent(ready);
    WaitForSingleObject(go, 20000);
    if (!strncmp(how, "cancel", 6)) {
        cancel(t);
        result("reader", t, &j);
        fflush(stdout);
        SetEvent(ready);
        if (!strcmp(how, "cancellive"))
            Sleep(15000);
    }
    ExitProcess(0);
    return 0;
}

static HANDLE run(const char *args, DWORD flags)
{
    char self[MAX_PATH], cmd[MAX_PATH + 128];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    GetModuleFileNameA(NULL, self, sizeof self);
    sprintf(cmd, "\"%s\" %s", self, args);
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    si.hStdOutput = si.hStdError = GetStdHandle(STD_OUTPUT_HANDLE);
    if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, flags, NULL, NULL, &si, &pi)) {
        printf("spawn gle=%lu\n", GetLastError());
        exit(1);
    }
    CloseHandle(pi.hThread);
    return pi.hProcess;
}

static void order(void)
{
    static struct job a, b;
    HANDLE t, u;
    t = start(&a, "file");
    Sleep(200);
    u = start(&b, "file");
    Sleep(200);
    type_text("a\r");
    Sleep(200);
    type_text("b\r");
    result("first", t, &a);
    result("second", u, &b);
}

static int one(const char *how, const char *kind)
{
    static struct job j, c, d;
    static char label[64];
    char args[128], row[32];
    SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
    HANDLE t = NULL, p = NULL, ready, go;
    COORD at = { 0, 0 };
    DWORD n = 0;
    sprintf(label, "%s-%s", how, kind);
    g_label = label;
    set_mode(kind);
    if (!strcmp(how, "order")) {
        order();
        return 0;
    }
    ready = CreateEventA(&sa, FALSE, FALSE, NULL);
    go = CreateEventA(&sa, FALSE, FALSE, NULL);
    if (!strcmp(how, "thread") || !strcmp(how, "cancel")) {
        t = start(&j, kind);
        Sleep(300);
    } else if (strcmp(how, "none")) {
        fflush(stdout);
        sprintf(args, "other %s %s %lu %lu", how, kind, (DWORD)(DWORD_PTR)ready, (DWORD)(DWORD_PTR)go);
        p = run(args, 0);
        WaitForSingleObject(ready, 10000);
    }
    /* (A read of a record or a character would be over with it.) */
    if (!strcmp(kind, "file") || !strcmp(kind, "fgets")) {
        type_text("ab");
        Sleep(300);
    }
    if (!strcmp(how, "thread")) {
        TerminateThread(t, 7);
        WaitForSingleObject(t, 5000);
    } else if (!strcmp(how, "cancel")) {
        cancel(t);
        result("reader", t, &j);
    } else if (!strcmp(how, "kill")) {
        TerminateProcess(p, 7);
        WaitForSingleObject(p, 5000);
    } else if (p) {
        SetEvent(go);
        if (!strncmp(how, "cancel", 6))
            WaitForSingleObject(ready, 10000);
        if (strcmp(how, "cancellive"))
            WaitForSingleObject(p, 5000);
    }
    Sleep(300);
    events("given-up");
    SetConsoleMode(g_in, LINE_MODE);
    type_text("c\r");
    Sleep(200);
    t = start(&c, "file");
    result("next", t, &c);
    type_text("d\r");
    if (WaitForSingleObject(t, 500) == WAIT_OBJECT_0 && c.n && strchr(c.got, 'd') == NULL)
        t = start(&d, "file"), result("after", t, &d);
    else
        result("next-again", t, &c);
    events("end");
    ReadConsoleOutputCharacterA(g_out, row, 16, at, &n);
    row[n < 16 ? n : 16] = 0;
    printf("%s row=\"%s\"\n", g_label, row);
    if (p && !strcmp(how, "cancellive"))
        TerminateProcess(p, 0);
    return 0;
}

int main(int argc, char **argv)
{
    static const char *const hows[] = { "none", "thread", "exit", "kill", "cancel", "cancelexit", "cancellive" };
    static const char *const kinds[] = { "file", "raw", "input", "getch", "fgets" };
    char args[64];
    int i, k;
    HANDLE p;
    if (argc > 3) {
        g_in = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        g_out = CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
        /* (The C library's own standard input is the console's.) */
        SetStdHandle(STD_INPUT_HANDLE, g_in);
        freopen("CONIN$", "r", stdin);
    }
    if (argc > 5) {
        char *label = malloc(64);
        sprintf(label, "%s-%s", argv[2], argv[3]);
        g_label = label;
        i = other(argv[2], argv[3], (HANDLE)(DWORD_PTR)strtoul(argv[4], NULL, 10), (HANDLE)(DWORD_PTR)strtoul(argv[5], NULL, 10));
        return i;
    }
    if (argc > 3) {
        i = one(argv[2], argv[3]);
        fflush(stdout);
        ExitProcess(i);
    }
    SetHandleInformation(GetStdHandle(STD_OUTPUT_HANDLE), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    for (i = 0; i < 8; i++)
        for (k = 0; k < 5; k++) {
            const char *how = i < 7 ? hows[i] : "order";
            if ((i == 0 || i == 7) && k)
                continue;
            sprintf(args, "case %s %s", how, kinds[k]);
            p = run(args, CREATE_NEW_CONSOLE);
            if (WaitForSingleObject(p, 40000) != WAIT_OBJECT_0) {
                printf("%s-%s hung\n", how, kinds[k]);
                TerminateProcess(p, 9);
            }
            CloseHandle(p);
        }
    return 0;
}
