/* What MSVCRT.DLL does with the functions given to _onexit and atexit
 * (#2656): the order they run in, one given while they run, exit, _exit and
 * _cexit inside one, _exit, _c_exit and _cexit, a NULL one, and when the
 * streams are written. Each case runs in a process of its own, a copy of
 * this one; its line is what it did and the exit code.
 *
 * cl /nologo /W3 /MT atexit2656.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

typedef void (__cdecl *Function)(void);
typedef Function (__cdecl *OnExit)(Function);
typedef int (__cdecl *AtExit)(Function);
typedef void (__cdecl *Exit)(int);
typedef void (__cdecl *Plain)(void);

static OnExit onexit_, ucrt_register;
static AtExit atexit_;
static Exit exit_, under_exit;
static Plain cexit_, c_exit_;
static void *(__cdecl *fopen_)(const char *, const char *);
static int (__cdecl *fputs_)(const char *, void *);
static void *file;

static void say(const char *format, ...)
{
    char text[200];
    DWORD done;
    va_list list;
    int length;
    va_start(list, format);
    length = _vsnprintf(text, sizeof text - 4, format, list);
    va_end(list);
    strcpy(text + length, " | ");
    WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), text, length + 3, &done, NULL);
}

/* What is in the file, as another reader finds it. */
static void read_file(const char *when)
{
    char text[64] = "";
    DWORD done = 0;
    HANDLE handle = CreateFileA("atexit2656.txt", GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, NULL, OPEN_EXISTING, 0, NULL);
    if (handle != INVALID_HANDLE_VALUE) {
        ReadFile(handle, text, sizeof text - 1, &done, NULL);
        CloseHandle(handle);
    }
    text[done] = 0;
    say("%s the file has '%s'", when, text);
}

static void __cdecl a(void) { say("a"); }
static void __cdecl b(void) { say("b"); }
static void __cdecl c(void) { say("c"); }
static void __cdecl gives(void)
{
    say("gives");
    onexit_(a);
    onexit_(b);
    say("given");
}
static void __cdecl exits(void) { say("exits"); exit_(9); say("still there"); }
static void __cdecl leaves(void) { say("leaves"); under_exit(9); say("still there"); }
static void __cdecl cexits(void) { say("cexits"); cexit_(); say("cexit returned"); }
static void __cdecl writes(void) { say("writes"); fputs_("late", file); }

static void open_file(void)
{
    file = fopen_("atexit2656.txt", "w");
    fputs_("early ", file);
}

static int run(const char *name)
{
    HMODULE msvcrt = LoadLibraryA("msvcrt.dll");
    onexit_ = (OnExit)GetProcAddress(msvcrt, "_onexit");
    atexit_ = (AtExit)GetProcAddress(msvcrt, "atexit");
    exit_ = (Exit)GetProcAddress(msvcrt, "exit");
    under_exit = (Exit)GetProcAddress(msvcrt, "_exit");
    cexit_ = (Plain)GetProcAddress(msvcrt, "_cexit");
    c_exit_ = (Plain)GetProcAddress(msvcrt, "_c_exit");
    fopen_ = (void *(__cdecl *)(const char *, const char *))GetProcAddress(msvcrt, "fopen");
    fputs_ = (int (__cdecl *)(const char *, void *))GetProcAddress(msvcrt, "fputs");

    if (!strcmp(name, "order")) {
        say("_onexit gives it back %d", onexit_(a) == a);
        say("atexit %d", atexit_(b));
        onexit_(c);
        onexit_(a);
        exit_(7);
    } else if (!strcmp(name, "during")) {
        onexit_(c);
        onexit_(gives);
        exit_(7);
    } else if (!strcmp(name, "exit-inside")) {
        onexit_(a);
        onexit_(exits);
        onexit_(c);
        exit_(7);
    } else if (!strcmp(name, "_exit-inside")) {
        onexit_(a);
        onexit_(leaves);
        onexit_(c);
        exit_(7);
    } else if (!strcmp(name, "cexit-inside")) {
        onexit_(a);
        onexit_(cexits);
        onexit_(c);
        exit_(7);
    } else if (!strcmp(name, "_exit")) {
        onexit_(a);
        under_exit(7);
    } else if (!strcmp(name, "_c_exit")) {
        onexit_(a);
        c_exit_();
        say("returned");
        ExitProcess(5);
    } else if (!strcmp(name, "_cexit")) {
        onexit_(a);
        onexit_(b);
        cexit_();
        say("returned");
        cexit_();
        say("returned");
        onexit_(c);
        exit_(7);
    } else if (!strcmp(name, "_cexit-again")) {
        cexit_();
        say("_onexit after it %d", onexit_(a) == a);
        cexit_();
        say("returned");
        ExitProcess(5);
    } else if (!strcmp(name, "null")) {
        say("_onexit %d", onexit_(NULL) != NULL);
        say("atexit %d", atexit_(NULL));
        onexit_(a);
        onexit_(NULL);
        onexit_(b);
        exit_(7);
    } else if (!strcmp(name, "return")) {
        onexit_(a);
        ExitProcess(5);
    } else if (!strcmp(name, "both")) {
        ucrt_register = (OnExit)GetProcAddress(LoadLibraryA("ucrtbase.dll"), "_crt_atexit");
        ucrt_register(b);
        onexit_(a);
        exit_(7);
    } else if (!strcmp(name, "stream-exit")) {
        open_file();
        onexit_(writes);
        exit_(7);
    } else if (!strcmp(name, "stream-_exit")) {
        open_file();
        under_exit(7);
    } else if (!strcmp(name, "stream-_cexit")) {
        open_file();
        read_file("before");
        onexit_(writes);
        cexit_();
        read_file("after");
        ExitProcess(5);
    } else if (!strcmp(name, "_cexit-then-return")) {
        cexit_();
        onexit_(a);
        ExitProcess(5);
    } else if (!strcmp(name, "return-inside")) {
        onexit_(a);
        onexit_(exits);
        onexit_(gives);
        ExitProcess(5);
    } else if (!strcmp(name, "stream-return")) {
        open_file();
        onexit_(writes);
        ExitProcess(5);
    }
    say("no such case");
    return 98;
}

int main(int argc, char **argv)
{
    static const char *const cases[] = { "order", "during", "exit-inside", "_exit-inside", "cexit-inside", "_exit", "_c_exit",
                                         "_cexit", "_cexit-again", "null", "return", "both", "stream-exit", "stream-_exit",
                                         "stream-_cexit", "_cexit-then-return", "return-inside", "stream-return" };
    int i;
    if (argc > 1) return run(argv[1]);
    setvbuf(stdout, NULL, _IONBF, 0);
    SetErrorMode(SEM_NOGPFAULTERRORBOX | SEM_FAILCRITICALERRORS);
    for (i = 0; i < sizeof cases / sizeof cases[0]; i++) {
        STARTUPINFOA startup = { sizeof startup };
        PROCESS_INFORMATION process;
        char line[MAX_PATH + 64];
        DWORD code = 0;
        char self[MAX_PATH];
        DeleteFileA("atexit2656.txt");
        GetModuleFileNameA(NULL, self, sizeof self);
        sprintf(line, "\"%s\" %s", self, cases[i]);
        startup.dwFlags = STARTF_USESTDHANDLES;
        startup.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
        SetHandleInformation(startup.hStdOutput, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        printf("%s: ", cases[i]);
        if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &startup, &process)) return 1;
        if (WaitForSingleObject(process.hProcess, 10000) != WAIT_OBJECT_0) TerminateProcess(process.hProcess, 0x4d);
        WaitForSingleObject(process.hProcess, 10000);
        GetExitCodeProcess(process.hProcess, &code);
        printf("exit code %lx", code);
        if (GetFileAttributesA("atexit2656.txt") != INVALID_FILE_ATTRIBUTES) {
            char text[64] = "";
            FILE *kept = fopen("atexit2656.txt", "rb");
            if (kept) {
                text[fread(text, 1, sizeof text - 1, kept)] = 0;
                fclose(kept);
            }
            printf(" | then '%s'", text);
        }
        printf("\n");
    }
    DeleteFileA("atexit2656.txt");
    return 0;
}
