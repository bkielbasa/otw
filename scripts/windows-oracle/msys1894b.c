/* msys1894b.c: what a GUI program started by another with and without
 * CREATE_NEW_CONSOLE gets as its console and standard handles (#1894:
 * git-bash.exe, a GUI program, starts mintty.exe, a GUI program, with
 * CREATE_NEW_CONSOLE; the MSYS2 runtime in mintty then looks at its
 * standard handles).
 *
 *   msys1894b gui     (built /SUBSYSTEM:WINDOWS) starts itself as a child
 *                     with each set of flags and STARTUPINFO, waits, and
 *                     appends the child's report to the file named by
 *                     the environment variable REPORT
 *   msys1894b console (built /SUBSYSTEM:CONSOLE) the same from a console
 *                     program, its child the GUI build (environment
 *                     variable CHILD)
 *   msys1894b child   prints: GetConsoleWindow, each GetStdHandle (NULL,
 *                     the value itself, another), GetFileType of it, and
 *                     whether stdout and stderr are the same handle
 *
 * cl /nologo /W3 /MT msys1894b.c /Femsys1894b-gui.exe /link /SUBSYSTEM:WINDOWS user32.lib
 * cl /nologo /W3 /MT msys1894b.c /Femsys1894b-con.exe /link /SUBSYSTEM:CONSOLE user32.lib
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static FILE *report(void)
{
    char path[MAX_PATH];
    if (!GetEnvironmentVariableA("REPORT", path, sizeof path))
        return NULL;
    return fopen(path, "a");
}

static const char *kind(HANDLE h, DWORD std)
{
    if (h == NULL)
        return "NULL";
    if (h == INVALID_HANDLE_VALUE)
        return "INVALID_HANDLE_VALUE";
    if (h == (HANDLE)(LONG_PTR)(LONG)std)
        return "the value";
    return "a handle";
}

static void child(const char *label)
{
    FILE *out = report();
    if (!out)
        return;
    DWORD stds[3] = { STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE };
    HANDLE h[3];
    fprintf(out, "%s: console window %s", label, GetConsoleWindow() ? "yes" : "no");
    for (int i = 0; i < 3; i++) {
        h[i] = GetStdHandle(stds[i]);
        fprintf(out, "; std%d %s type %lu", i, kind(h[i], stds[i]), h[i] ? GetFileType(h[i]) : 0UL);
    }
    fprintf(out, "; out==err %s\n", h[1] == h[2] ? "yes" : "no");
    fclose(out);
}

static void start(const char *self, const char *label, DWORD flags, BOOL inherit, BOOL use_std)
{
    char line[600];
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    if (use_std) {
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdInput = si.hStdOutput = si.hStdError = NULL;
    }
    _snprintf(line, sizeof line, "\"%s\" child \"%s\"", self, label);
    if (!CreateProcessA(NULL, line, NULL, NULL, inherit, flags, NULL, NULL, &si, &pi)) {
        FILE *out = report();
        if (out) {
            fprintf(out, "%s: CreateProcess error %lu\n", label, GetLastError());
            fclose(out);
        }
        return;
    }
    WaitForSingleObject(pi.hProcess, 20000);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
}

static void parent(const char *who)
{
    char self[MAX_PATH], label[200];
    /* The child: CHILD (the GUI build, for the console parent), else
     * this program. */
    if (!GetEnvironmentVariableA("CHILD", self, sizeof self))
        GetModuleFileNameA(NULL, self, sizeof self);
    struct { const char *name; DWORD flags; BOOL inherit, use_std; } cases[] = {
        { "no flags", 0, FALSE, FALSE },
        { "CREATE_NEW_CONSOLE", CREATE_NEW_CONSOLE, FALSE, FALSE },
        { "CREATE_NEW_CONSOLE, inherit", CREATE_NEW_CONSOLE, TRUE, FALSE },
        { "CREATE_NO_WINDOW", CREATE_NO_WINDOW, FALSE, FALSE },
        { "DETACHED_PROCESS", DETACHED_PROCESS, FALSE, FALSE },
        { "CREATE_NEW_CONSOLE, STARTF_USESTDHANDLES NULL", CREATE_NEW_CONSOLE, TRUE, TRUE },
    };
    for (int i = 0; i < (int)(sizeof cases / sizeof cases[0]); i++) {
        _snprintf(label, sizeof label, "%s parent (console window %s), child %s", who, GetConsoleWindow() ? "yes" : "no", cases[i].name);
        start(self, label, cases[i].flags, cases[i].inherit, cases[i].use_std);
    }
}

int main(int argc, char **argv)
{
    if (argc > 2 && strcmp(argv[1], "child") == 0)
        child(argv[2]);
    else if (argc > 1 && strcmp(argv[1], "gui") == 0)
        parent("GUI");
    else if (argc > 1 && strcmp(argv[1], "console") == 0)
        parent("console");
    return 0;
}

int WINAPI WinMain(HINSTANCE a, HINSTANCE b, LPSTR c, int d)
{
    (void)a; (void)b; (void)c; (void)d;
    return main(__argc, __argv);
}
