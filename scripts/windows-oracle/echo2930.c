/* echo2930: how cmd.exe suppresses and formats command echoing with `@`
 * across an interactive console prompt, redirected stdin, `cmd /c`, batch
 * files with `echo on`, and pipe-side child cmd command lines (#2930).
 *
 * Built x64: cl /nologo /W3 /MT echo2930.c
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static const char *CASES[] = {
    "echo plain",
    "@echo quiet",
    "   @echo lead-space",
    "@   echo after-at-space",
    "@@echo double-at",
    ";@echo semi-at",
    ",@echo comma-at",
    "=@echo eq-at",
    "@;echo at-semi",
    "echo2930.exe -e \"select 1\"",
    "@echo2930.exe -e \"select 1\"",
    "for /l %i in (1,1,3) do echo %i",
    "for /l %i in (1,1,3) do @echo %i",
    "for /l %i in (1,1,3) do echo2930.exe -e \"select %i\"",
    "for /l %i in (1,1,3) do @echo2930.exe -e \"select %i\"",
    "@for /l %i in (1,1,3) do echo %i",
    "@for /l %i in (1,1,3) do @echo %i",
    "for /l %i in (1,1,2) do   @echo %i",
    "for /l %i in (1,1,2) do @   echo %i",
    "for /l %i in (1,1,2) do @@echo %i",
    "for /l %i in (1,1,2) do ;@echo %i",
    "for /l %i in (1,1,2) do@echo %i",
    "for /l %i in (1,1,2) do @rem %i",
    "for /l %i in (1,1,2) do @(echo a%i & echo b%i)",
    "for /l %i in (1,1,2) do (@echo a%i & echo b%i)",
    "for /l %i in (1,1,2) do (echo a%i & @echo b%i)",
    "for /l %i in (1,1,2) do (@echo a%i & @echo b%i)",
    "for /l %i in (1,1,2) do @(@echo a%i & @echo b%i)",
    "for /l %i in (1,1,2) do @echo a%i & echo b%i",
    "for /l %i in (1,1,2) do echo a%i & @echo b%i",
    "for /l %i in (1,1,2) do @echo a%i && echo b%i",
    "for /l %i in (1,1,2) do @echo a%i || echo b%i",
    "for /l %i in (1,1,2) do @echo a%i | findstr .",
    "for /l %i in (1,1,2) do echo a%i | @findstr .",
    "(for /l %i in (1,1,2) do @echo a%i) | findstr .",
    "(for /l %i in (1,1,2) do echo a%i) | findstr .",
    "for /l %i in (1,1,2) do @>nul echo a%i",
    "for /l %i in (1,1,2) do >nul @echo a%i",
    "for /l %i in (1,1,2) do @>nul (echo a%i)",
    "for /l %i in (1,1,2) do >nul @(echo a%i)",
    "for /l %i in (1,1,2) do (echo a%i) >nul",
    "for /l %i in (1,1,2) do @(echo a%i) >nul",
    "@echo a & echo b",
    "echo a & @echo b",
    "@(echo a & echo b)",
    "(@echo a & echo b)",
    "(echo a & @echo b)",
    "if 1==1 echo hi",
    "if 1==1 @echo hi",
    "@if 1==1 echo hi",
    "@if 1==1 @echo hi",
    "if 1==1 @(echo a & echo b)",
    "if 1==1 (@echo a & echo b)",
    "if 1==2 (echo a) else @echo b",
    "if 1==2 (@echo a) else @(echo b)",
    "if 1==2 (echo a) else (@echo b)",
    "if 1==1 for /l %i in (1,1,2) do echo %i",
    "if 1==1 for /l %i in (1,1,2) do @echo %i",
    "if 1==1 @for /l %i in (1,1,2) do echo %i",
    "if 1==1 @for /l %i in (1,1,2) do @echo %i",
    "for /l %i in (1,1,2) do if %i==1 echo %i",
    "for /l %i in (1,1,2) do if %i==1 @echo %i",
    "for /l %i in (1,1,2) do @if %i==1 echo %i",
    "for /l %i in (1,1,2) do @if %i==1 @echo %i",
    "for %i in (a b) do @for %j in (1 2) do echo %i%j",
    "for %i in (a b) do @for %j in (1 2) do @echo %i%j",
    "for %i in (a b) do for %j in (1 2) do @echo %i%j",
    "for /l %i in (1,1,2) do @(if %i==1 echo one)",
    "for /l %i in (1,1,2) do (@if %i==1 echo one)",
    "call @echo called-at",
    "@call echo at-called",
    "for /l %i in (1,1,2) do @call echo c%i",
    "for /l %i in (1,1,2) do call @echo c%i",
    "(\necho m1\n@echo m2\n)",
    "@(\necho qm1\necho qm2\n)",
    "for /l %i in (1,1,2) do @(\necho fm1 %i\necho fm2 %i\n)",
    "for /l %i in (1,1,2) do (\n@echo fm3 %i\necho fm4 %i\n)",
    "for /l %i in (1,1,2) do (\necho fm5 %i\n@echo fm6 %i\n)",
};

#define N_CASES ((int)(sizeof(CASES) / sizeof(CASES[0])))

static void write_norm(FILE *out, const char *buf, size_t len, int skip_banner)
{
    size_t i = 0;
    if (skip_banner) {
        int nl = 0;
        while (i < len && nl < 2) {
            if (buf[i++] == '\n') nl++;
        }
    }
    for (; i < len; i++) {
        if (buf[i] == '\r' && i + 1 < len && buf[i + 1] == '\n') continue;
        fputc(buf[i], out);
    }
}

static char *run_captured(const char *cmdline, const char *stdin_data, size_t stdin_len, size_t *out_len)
{
    SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
    HANDLE in_r = NULL, in_w = NULL, out_r = NULL, out_w = NULL;
    STARTUPINFOA si;
    PROCESS_INFORMATION pi;
    char comspec[MAX_PATH], mutable_cmd[4096];
    char *buf = NULL;
    size_t cap = 0, len = 0;
    DWORD n;

    *out_len = 0;
    GetEnvironmentVariableA("ComSpec", comspec, sizeof comspec);
    CreatePipe(&out_r, &out_w, &sa, 0);
    SetHandleInformation(out_r, HANDLE_FLAG_INHERIT, 0);
    if (stdin_data) {
        CreatePipe(&in_r, &in_w, &sa, 0);
        SetHandleInformation(in_w, HANDLE_FLAG_INHERIT, 0);
        WriteFile(in_w, stdin_data, (DWORD)stdin_len, &n, NULL);
        CloseHandle(in_w);
    } else {
        in_r = CreateFileA("NUL", GENERIC_READ, 3, &sa, OPEN_EXISTING, 0, NULL);
    }
    ZeroMemory(&si, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdInput = in_r;
    si.hStdOutput = out_w;
    si.hStdError = out_w;
    strncpy(mutable_cmd, cmdline, sizeof mutable_cmd - 1);
    mutable_cmd[sizeof mutable_cmd - 1] = 0;
    if (!CreateProcessA(comspec, mutable_cmd, NULL, NULL, TRUE, 0, NULL, "C:\\work2930", &si, &pi)) {
        CloseHandle(in_r);
        CloseHandle(out_r);
        CloseHandle(out_w);
        return _strdup("");
    }
    CloseHandle(in_r);
    CloseHandle(out_w);
    for (;;) {
        char tmp[1024];
        if (!ReadFile(out_r, tmp, sizeof tmp, &n, NULL) || n == 0) break;
        if (len + n + 1 > cap) {
            cap = (cap ? cap * 2 : 4096);
            while (cap < len + n + 1) cap *= 2;
            buf = realloc(buf, cap);
        }
        memcpy(buf + len, tmp, n);
        len += n;
    }
    if (!buf) buf = _strdup("");
    else buf[len] = 0;
    WaitForSingleObject(pi.hProcess, 10000);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    CloseHandle(out_r);
    *out_len = len;
    return buf;
}

static void to_crlf(const char *src, int double_pct, char *dst, size_t cap)
{
    size_t j = 0;
    for (size_t i = 0; src[i] && j + 4 < cap; i++) {
        if (src[i] == '\n') {
            dst[j++] = '\r';
            dst[j++] = '\n';
        } else if (src[i] == '%' && double_pct) {
            dst[j++] = '%';
            dst[j++] = '%';
        } else {
            dst[j++] = src[i];
        }
    }
    dst[j] = 0;
}

static void label_line(FILE *out, int idx, const char *s)
{
    fprintf(out, "-- [%d] ", idx);
    for (; *s; s++) {
        if (*s == '\n') fputs("\\n", out);
        else fputc(*s, out);
    }
    fputc('\n', out);
}

static void type_console(HANDLE conin, const char *s)
{
    INPUT_RECORD r[64];
    DWORD n = 0, w;
    ZeroMemory(r, sizeof r);
    for (; *s; s++) {
        char ch = (*s == '\n') ? '\r' : *s;
        if (n >= 60) {
            WriteConsoleInputW(conin, r, n, &w);
            n = 0;
            ZeroMemory(r, sizeof r);
        }
        r[n].EventType = KEY_EVENT;
        r[n].Event.KeyEvent.bKeyDown = TRUE;
        r[n].Event.KeyEvent.wRepeatCount = 1;
        r[n].Event.KeyEvent.wVirtualKeyCode = ch == '\r' ? VK_RETURN : (WORD)(VkKeyScanA(ch) & 0xff);
        r[n].Event.KeyEvent.uChar.UnicodeChar = (WCHAR)(unsigned char)ch;
        r[n + 1] = r[n];
        r[n + 1].Event.KeyEvent.bKeyDown = FALSE;
        n += 2;
    }
    if (n > 0) WriteConsoleInputW(conin, r, n, &w);
}

static int run_console_child(const char *out_path)
{
    FILE *out = fopen(out_path, "wb");
    HANDLE conin, conout;
    COORD size = { 160, 600 }, zero = { 0, 0 };
    SMALL_RECT win = { 0, 0, 159, 49 };
    char comspec[MAX_PATH];

    if (!out) return 2;
    GetEnvironmentVariableA("ComSpec", comspec, sizeof comspec);
    FreeConsole();
    if (!AllocConsole()) {
        fprintf(out, "AllocConsole failed %lu\n", GetLastError());
        fclose(out);
        return 3;
    }
    conin = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    conout = CreateFileA("CONOUT$", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
    SetConsoleScreenBufferSize(conout, size);
    SetConsoleWindowInfo(conout, TRUE, &win);

    fprintf(out, "== console\n");
    for (int k = 0; k < N_CASES; k++) {
        DWORD written = 0;
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        CONSOLE_SCREEN_BUFFER_INFO csbi;
        char cmdline[] = "cmd.exe /d";

        label_line(out, k, CASES[k]);
        FillConsoleOutputCharacterA(conout, ' ', (DWORD)(size.X * size.Y), zero, &written);
        SetConsoleCursorPosition(conout, zero);
        FlushConsoleInputBuffer(conin);
        type_console(conin, CASES[k]);
        type_console(conin, "\rexit\r");

        ZeroMemory(&si, sizeof si);
        si.cb = sizeof si;
        if (CreateProcessA(comspec, cmdline, NULL, NULL, FALSE, 0, NULL, "C:\\work2930", &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 10000);
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        if (GetConsoleScreenBufferInfo(conout, &csbi)) {
            int max_y = csbi.dwCursorPosition.Y;
            if (csbi.dwCursorPosition.X == 0 && max_y > 0) max_y--;
            for (int y = 2; y <= max_y; y++) {
                char row[256];
                COORD at = { 0, (SHORT)y };
                DWORD got = 0;
                ReadConsoleOutputCharacterA(conout, row, size.X, at, &got);
                int end = (int)got;
                while (end > 0 && row[end - 1] == ' ') end--;
                row[end] = 0;
                fprintf(out, "%s\n", row);
            }
        }
    }
    CloseHandle(conin);
    CloseHandle(conout);
    fclose(out);
    return 0;
}

int main(int argc, char **argv)
{
    char self[MAX_PATH], old_path[8192], new_path[8500];

    if (argc == 3 && !strcmp(argv[1], "-e")) {
        printf("sql=[%s]\n", argv[2]);
        return 0;
    }
    if (argc == 3 && !strcmp(argv[1], "console")) {
        return run_console_child(argv[2]);
    }

    CreateDirectoryA("C:\\work2930", NULL);
    GetModuleFileNameA(NULL, self, sizeof self);
    CopyFileA(self, "C:\\work2930\\echo2930.exe", FALSE);
    SetCurrentDirectoryA("C:\\work2930");
    SetEnvironmentVariableA("PROMPT", "$P$G");
    old_path[0] = 0;
    GetEnvironmentVariableA("PATH", old_path, sizeof old_path);
    snprintf(new_path, sizeof new_path, "C:\\work2930;%s", old_path);
    SetEnvironmentVariableA("PATH", new_path);

    printf("== batch-echo-on\n");
    for (int k = 0; k < N_CASES; k++) {
        char body[2048];
        FILE *f;
        size_t len = 0;
        char *out;

        label_line(stdout, k, CASES[k]);
        to_crlf(CASES[k], 1, body, sizeof body);
        f = fopen("C:\\work2930\\t2930.bat", "wb");
        fprintf(f, "@echo off\r\necho on\r\n%s\r\n@echo off\r\n", body);
        fclose(f);
        out = run_captured("cmd.exe /d /c C:\\work2930\\t2930.bat", NULL, 0, &len);
        write_norm(stdout, out, len, 0);
        free(out);
    }

    printf("== cmd-c\n");
    for (int k = 0; k < N_CASES; k++) {
        char cmdline[2048];
        size_t len = 0;
        char *out;
        if (strchr(CASES[k], '\n')) continue;
        label_line(stdout, k, CASES[k]);
        snprintf(cmdline, sizeof cmdline, "cmd.exe /d /c %s", CASES[k]);
        out = run_captured(cmdline, NULL, 0, &len);
        write_norm(stdout, out, len, 0);
        free(out);
    }

    printf("== pipe-stdin\n");
    for (int k = 0; k < N_CASES; k++) {
        char in_buf[2048];
        size_t len = 0;
        char *out;
        label_line(stdout, k, CASES[k]);
        to_crlf(CASES[k], 0, in_buf, sizeof in_buf - 4);
        strcat(in_buf, "\r\n");
        out = run_captured("cmd.exe /d", in_buf, strlen(in_buf), &len);
        write_norm(stdout, out, len, 1);
        if (len > 0 && out[len - 1] != '\n') fputc('\n', stdout);
        free(out);
    }

    {
        FILE *f = fopen("C:\\work2930\\p2930.bat", "wb");
        size_t len = 0;
        char *out;
        fprintf(f,
            "@echo off\r\n"
            "(@if 1==1 echo %%cmdcmdline%%) | findstr .\r\n"
            "(if 1==1 @echo %%cmdcmdline%%) | findstr .\r\n"
            "(@for %%%%i in (a) do echo %%cmdcmdline%%) | findstr .\r\n"
            "(for %%%%i in (a) do @(echo %%cmdcmdline%%)) | findstr .\r\n"
            "(for %%%%i in (a) do (@echo %%cmdcmdline%%)) | findstr .\r\n"
            "(for %%%%i in (a) do @if 1==1 echo %%cmdcmdline%%) | findstr .\r\n"
            "@(echo %%cmdcmdline%%) | findstr .\r\n");
        fclose(f);
        printf("== pipe-child\n");
        out = run_captured("cmd.exe /d /c C:\\work2930\\p2930.bat", NULL, 0, &len);
        write_norm(stdout, out, len, 0);
        free(out);
    }

    {
        STARTUPINFOA si;
        PROCESS_INFORMATION pi;
        char cmdline[] = "C:\\work2930\\echo2930.exe console C:\\work2930\\con2930.txt";
        FILE *cf;
        ZeroMemory(&si, sizeof si);
        si.cb = sizeof si;
        if (CreateProcessA("C:\\work2930\\echo2930.exe", cmdline, NULL, NULL, FALSE, CREATE_NEW_CONSOLE, NULL, "C:\\work2930", &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 60000);
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        cf = fopen("C:\\work2930\\con2930.txt", "rb");
        if (cf) {
            char buf[1024];
            size_t n;
            while ((n = fread(buf, 1, sizeof buf, cf)) > 0)
                fwrite(buf, 1, n, stdout);
            fclose(cf);
        }
    }
    fflush(stdout);
    return 0;
}
