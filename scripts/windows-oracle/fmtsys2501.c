// FormatMessage with FORMAT_MESSAGE_FROM_SYSTEM (#2501): which languages
// give the system's text, the errors of the others and what they depend
// on, which numbers the system has a message of, and what happens after a
// module (FORMAT_MESSAGE_FROM_HMODULE) has not the message.
//
// No text of the system is printed: a system message is "sysLENGTH".
//
// Each "seq" line is a process of its own, its calls made in order. A
// call is FORM MODULE SYSTEM : number (hex) : language (hex):
//   FORM    w, a: FormatMessageW, FormatMessageA into a buffer
//           W, A: the same with FORMAT_MESSAGE_ALLOCATE_BUFFER
//   MODULE  - no FORMAT_MESSAGE_FROM_HMODULE; 0-4 one of the probe's files:
//           0 no resources, 1 no message table, 2 a message table named 2,
//           3 message table 1 in US English ("en") and Polish ("pl"),
//           4 in Polish alone; each table has the message 1 alone
//   SYSTEM  s FORMAT_MESSAGE_FROM_SYSTEM, - without
// and "ui=NAME" sets the thread's preferred UI languages, "loc=LCID" its
// locale, "thread" makes the rest of the calls on a new thread.
//
// cl /nologo /W3 /MT fmtsys2501.c
//   fmtsys2501.exe           the lines
//   fmtsys2501.exe langs     the first answer for each language id
//   fmtsys2501.exe scan ALL  the numbers with a message (ALL 1: the high
//                            words 0xNN00-0xNNFF for each kind and as far
//                            into 0x8100-0x8FFF as 7 minutes go; 2:
//                            0x8550-0x8FFF)
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define UNKNOWN "24820003"

static HMODULE g_files[5];

static void file_name(int n, char *path) {
    sprintf(path, "fmtsys2501-%d-%d.dll", (int)sizeof(void *) * 8, n);
}

// A message table with the message 1 alone.
static DWORD table(BYTE *data, const wchar_t *text) {
    DWORD *head = (DWORD *)data;
    WORD *entry = (WORD *)(data + 16);
    WORD length = (WORD)((wcslen(text) + 1) * 2);
    length = (WORD)((length + 3) & ~3);
    memset(data, 0, 64);
    head[0] = 1;
    head[1] = 1;
    head[2] = 1;
    head[3] = 16;
    entry[0] = (WORD)(4 + length);
    entry[1] = 1;
    wcscpy((wchar_t *)(entry + 2), text);
    return 16 + 4 + length;
}

static void add(HANDLE update, int type, int name, WORD lang, const wchar_t *text) {
    BYTE data[64];
    DWORD size = table(data, text);
    if (!UpdateResourceA(update, MAKEINTRESOURCEA(type), MAKEINTRESOURCEA(name), lang, data, size)) printf("UpdateResource %lu\n", GetLastError());
}

static void make_files(void) {
    char own[MAX_PATH], path[MAX_PATH];
    int n;
    GetModuleFileNameA(NULL, own, MAX_PATH);
    for (n = 0; n < 5; n++) {
        HANDLE update;
        file_name(n, path);
        if (!CopyFileA(own, path, FALSE)) printf("CopyFile %lu\n", GetLastError());
        if (n == 0) continue;
        update = BeginUpdateResourceA(path, TRUE);
        if (n == 1) add(update, 10, 1, 0x409, L"en");
        if (n == 2) add(update, 11, 2, 0x409, L"en");
        if (n == 3) add(update, 11, 1, 0x409, L"en");
        if (n >= 3) add(update, 11, 1, 0x415, L"pl");
        if (!EndUpdateResourceA(update, FALSE)) printf("EndUpdateResource %lu\n", GetLastError());
    }
}

static HMODULE file(int n) {
    if (!g_files[n]) {
        char path[MAX_PATH];
        file_name(n, path);
        g_files[n] = LoadLibraryExA(path, NULL, LOAD_LIBRARY_AS_DATAFILE);
        if (!g_files[n]) printf("(LoadLibraryEx %lu)", GetLastError());
    }
    return g_files[n];
}

static void one_call(const char *call) {
    static wchar_t wide[8192];
    static char narrow[8192];
    char form = call[0];
    int is_wide = form == 'w' || form == 'W', allocate = form == 'W' || form == 'A';
    DWORD flags = FORMAT_MESSAGE_IGNORE_INSERTS, length, error;
    unsigned long id, lang;
    void *kept = (void *)(ULONG_PTR)0x1234, *text = kept;
    HMODULE module = NULL;
    sscanf(call + 4, "%lx:%lx", &id, &lang);
    if (call[1] != '-') {
        flags |= FORMAT_MESSAGE_FROM_HMODULE;
        module = file(call[1] - '0');
    }
    if (call[2] == 's') flags |= FORMAT_MESSAGE_FROM_SYSTEM;
    if (allocate) flags |= FORMAT_MESSAGE_ALLOCATE_BUFFER;
    wide[0] = L'?';
    narrow[0] = '?';
    SetLastError(0xBEEF);
    if (is_wide) length = FormatMessageW(flags, module, id, lang, allocate ? (wchar_t *)&text : wide, allocate ? 0 : 8192, NULL);
    else length = FormatMessageA(flags, module, id, lang, allocate ? (char *)&text : narrow, allocate ? 0 : 8192, NULL);
    error = GetLastError();
    printf(" %s=", call);
    if (!length) {
        printf("err%lu", error);
        if (allocate) printf("%s", text == kept ? "/kept" : text ? "/other" : "/null");
        else if (is_wide ? wide[0] != L'?' : narrow[0] != '?') printf("/written");
        return;
    }
    if (is_wide) {
        const wchar_t *got = allocate ? (wchar_t *)text : wide;
        if (length == 2 && (!wcscmp(got, L"en") || !wcscmp(got, L"pl"))) printf("%ls", got);
        else printf("sys%lu", length);
    } else {
        const char *got = allocate ? (char *)text : narrow;
        if (length == 2 && (!strcmp(got, "en") || !strcmp(got, "pl"))) printf("%s", got);
        else printf("sys%lu", length);
    }
    if (error != 0xBEEF) printf("/e%lu", error);
}

static void run(char *at);

static DWORD WINAPI rest(void *at) {
    run((char *)at);
    return 0;
}

static void run(char *at) {
    while (at && *at) {
        char *next = strchr(at, ' ');
        if (next) *next++ = 0;
        if (!strncmp(at, "ui=", 3)) {
            wchar_t list[64] = {0};
            ULONG count = 0;
            MultiByteToWideChar(CP_ACP, 0, at + 3, -1, list, 60);
            printf(" %s=%d", at, SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, list, &count));
        } else if (!strncmp(at, "loc=", 4)) {
            printf(" %s=%d", at, SetThreadLocale(strtoul(at + 4, NULL, 16)));
        } else if (!strcmp(at, "thread")) {
            HANDLE thread;
            printf(" thread=1");
            thread = CreateThread(NULL, 0, rest, next, 0, NULL);
            WaitForSingleObject(thread, INFINITE);
            return;
        } else {
            one_call(at);
        }
        at = next;
    }
}

// The line of `calls`, made by a process of its own.
static void seq(const char *calls) {
    char own[MAX_PATH], line[2048];
    STARTUPINFOA start = {sizeof start};
    PROCESS_INFORMATION info;
    printf("seq:");
    fflush(stdout);
    GetModuleFileNameA(NULL, own, MAX_PATH);
    sprintf(line, "\"%s\" calls %s", own, calls);
    start.dwFlags = STARTF_USESTDHANDLES;
    start.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    start.hStdOutput = GetStdHandle(STD_OUTPUT_HANDLE);
    start.hStdError = GetStdHandle(STD_ERROR_HANDLE);
    if (!CreateProcessA(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &start, &info)) {
        printf(" CreateProcess %lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(info.hProcess, 60000);
    CloseHandle(info.hProcess);
    CloseHandle(info.hThread);
    printf("\n");
    fflush(stdout);
}

static BOOL CALLBACK installed(LPWSTR name, LONG_PTR param) {
    (void)param;
    printf(" %ls", name);
    return TRUE;
}

// ── The numbers ──────────────────────────────────────────────────────

static WORD g_high[0x5000];
static BYTE *g_seen[0x5000];
static LONG g_count, g_next, g_done, g_odd;
static ULONGLONG g_deadline;

static DWORD WINAPI scanner(void *param) {
    wchar_t *text = malloc(16384 * sizeof(wchar_t));
    (void)param;
    for (;;) {
        LONG at = InterlockedIncrement(&g_next) - 1;
        BYTE *seen;
        DWORD low, any = 0;
        if (at >= g_count || GetTickCount64() > g_deadline) return 0;
        seen = calloc(8192, 1);
        for (low = 0; low < 0x10000; low++) {
            DWORD got = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, (DWORD)g_high[at] << 16 | low, 0, text, 16384, NULL);
            if (!got && GetLastError() == ERROR_MR_MID_NOT_FOUND) continue;
            if (!got) InterlockedIncrement(&g_odd);
            seen[low / 8] |= 1 << low % 8;
            any = 1;
        }
        if (any) g_seen[at] = seen;
        else free(seen);
        InterlockedIncrement(&g_done);
    }
}

static void scan(int all) {
    HANDLE threads[8];
    SYSTEM_INFO info;
    DWORD at, n;
    LONG i;
    ULONGLONG start = GetTickCount64();
    static const WORD bases[] = {0x0000, 0x8000, 0xC000, 0x4000, 0xD000, 0x1000, 0x2000, 0xA000, 0xE000};
    for (at = 0; at < sizeof bases / sizeof *bases; at++) {
        for (n = 0; n < (all ? 0x100u : at < 2 ? 0x10u : 0u); n++) g_high[g_count++] = (WORD)(bases[at] + n);
    }
    if (all == 1) for (n = 0x8100; n < 0x9000; n++) g_high[g_count++] = (WORD)n;
    if (all == 2) {
        g_count = 0;
        for (n = 0x8550; n < 0x9000; n++) g_high[g_count++] = (WORD)n;
    }
    g_deadline = start + (all ? 420000 : 60000);
    GetSystemInfo(&info);
    n = min(info.dwNumberOfProcessors, 8);
    for (at = 0; at < n; at++) threads[at] = CreateThread(NULL, 0, scanner, NULL, 0, NULL);
    WaitForMultipleObjects(n, threads, TRUE, INFINITE);
    printf("scan: %ld of %ld high words, last 0x%04X, %ld other errors, %llu ms\n", g_done, g_count, g_high[max(g_done, 1) - 1], g_odd, GetTickCount64() - start);
    for (i = 0; i < g_count; i++) {
        DWORD low = 0;
        if (!g_seen[i]) continue;
        printf("codes 0x%04X:", g_high[i]);
        while (low < 0x10000) {
            DWORD first = low;
            if (!(g_seen[i][low / 8] >> low % 8 & 1)) {
                low++;
                continue;
            }
            while (low < 0x10000 && g_seen[i][low / 8] >> low % 8 & 1) low++;
            if (low - 1 == first) printf(" %lX", first);
            else printf(" %lX-%lX", first, low - 1);
        }
        printf("\n");
    }
}

// The first answer a process of its own gets for each language from
// `first` in steps of `step`: 0 for a text, else the error.
static void languages(const char *what, DWORD first, DWORD step, DWORD count) {
    static DWORD answers[0x400];
    char own[MAX_PATH], line[MAX_PATH + 64];
    DWORD n, at, error;
    GetModuleFileNameA(NULL, own, MAX_PATH);
    for (n = 0; n < count; n++) {
        STARTUPINFOA start = {sizeof start};
        PROCESS_INFORMATION info;
        answers[n] = 0xFFFF;
        sprintf(line, "\"%s\" lang %lX", own, first + n * step);
        if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &start, &info)) continue;
        WaitForSingleObject(info.hProcess, 60000);
        GetExitCodeProcess(info.hProcess, &answers[n]);
        CloseHandle(info.hProcess);
        CloseHandle(info.hThread);
    }
    for (n = 0; n < count; n++) {
        error = answers[n];
        for (at = 0; at < n && answers[at] != error; at++) {}
        if (at < n) continue;
        printf("langs %s err%lu:", what, error);
        for (at = n; at < count; at++) {
            DWORD from = at;
            if (answers[at] != error) continue;
            while (at + 1 < count && answers[at + 1] == error) at++;
            if (from == at) printf(" %lX", first + from * step);
            else printf(" %lX-%lX", first + from * step, first + at * step);
        }
        printf("\n");
    }
    fflush(stdout);
}

// The numbers OTW has a text of, and their lengths here.
static void lengths(void) {
    static const DWORD codes[] = {0, 1, 2, 3, 4, 5, 6, 8, 14, 15, 18, 32, 50, 53, 59, 64, 67, 80, 85, 86, 87, 112, 122, 123, 126, 127, 183, 193, 206, 740, 1052, 1053, 1056, 1058, 1060, 1061, 1062, 1063, 1067, 1072, 1073, 1077, 1078, 1155, 1168, 1200, 1219, 1223, 1314, 1326, 2250, 2401};
    wchar_t text[2048];
    int i;
    printf("lengths:");
    for (i = 0; i < sizeof codes / sizeof *codes; i++) printf(" %lu=%lu", codes[i], FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, codes[i], 0, text, 2048, NULL));
    printf("\n");
}

int main(int argc, char **argv) {
    static const char *const langs[] = {"0", "400", "800", "C00", "1000", "1400", "7F", "409", "9", "809", "C09", "1009", "415", "15", "40C", "C", "407", "411", "1234", "3FF", "FFFF", "10000", "10409", "10415", "4150000"};
    static const char *const some[] = {"0", "409", "9", "809", "415", "40C", "1234", "400"};
    char line[1024];
    int i, m;
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    if (argc > 2 && !strcmp(argv[1], "calls")) {
        char *calls = strstr(GetCommandLineA(), " calls ");
        run(calls + 7);
        fflush(stdout);
        return 0;
    }
    if (argc > 2 && !strcmp(argv[1], "scan")) {
        scan(atoi(argv[2]));
        return 0;
    }
    if (argc > 2 && !strcmp(argv[1], "lang")) {
        wchar_t text[2048];
        SetLastError(0);
        return FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, 2, strtoul(argv[2], NULL, 16), text, 2048, NULL) ? 0 : (int)GetLastError();
    }
    if (argc > 1 && !strcmp(argv[1], "langs")) {
        languages("primary", 0x400, 1, 0x400);
        languages("neutral", 0, 1, 0x400);
        languages("sub-of-0", 0, 0x400, 0x40);
        languages("sub-of-7", 7, 0x400, 0x40);
        languages("sub-of-9", 9, 0x400, 0x40);
        languages("sub-of-15", 0x15, 0x400, 0x40);
        return 0;
    }
    printf("system: user UI 0x%X, system UI 0x%X, installed", GetUserDefaultUILanguage(), GetSystemDefaultUILanguage());
    EnumUILanguagesW(installed, MUI_LANGUAGE_NAME, 0);
    printf("\n");
    lengths();
    make_files();
    // Each language: the first call of a process, the second, the other
    // function, a number the system has not, then no language.
    for (i = 0; i < sizeof langs / sizeof *langs; i++) {
        const char *l = langs[i];
        sprintf(line, "w-s:2:%s w-s:2:%s a-s:2:%s w-s:5:%s w-s:" UNKNOWN ":%s w-s:2:0", l, l, l, l, l);
        seq(line);
        sprintf(line, "a-s:" UNKNOWN ":%s a-s:" UNKNOWN ":%s a-s:2:%s w-s:2:%s", l, l, l, l);
        seq(line);
    }
    // What the first and the later error go by.
    seq("w-s:2:415 w-s:2:40C w-s:2:415 w-s:2:40C w-s:2:407");
    seq("w-s:2:415 w-s:2:15 w-s:2:415");
    seq("w-s:2:15 w-s:2:415 w-s:2:15");
    seq("w-s:2:C0C w-s:2:C w-s:2:40C");
    seq("w-s:2:809 w-s:2:9 w-s:2:409");
    seq("w-s:2:9 w-s:2:809 w-s:2:C09");
    seq("w-s:2:415 thread w-s:2:415 w-s:2:40C");
    seq("w-s:2:415 a-s:2:409 a-s:2:0 a-s:2:415");
    // An ID of no language: how long its first error lasts.
    seq("w-s:2:1234 w-s:2:1234 w-s:2:3FF w-s:2:3FF w-s:2:3FF w-s:2:1234");
    seq("w-s:2:1234 w-s:2:3FF w-s:2:1234 w-s:2:3FF w-s:2:1234 w-s:2:3FF");
    seq("w-s:2:1234 w-s:2:234 w-s:2:234 w-s:2:1234 w-s:2:234");
    seq("w-s:2:3FF w-s:2:FFFF w-s:2:3FF w-s:2:FFFF w-s:2:3FF");
    seq("w-s:2:1234 w-s:2:415 w-s:2:1234 w-s:2:1234 w-s:2:415");
    seq("w-s:2:415 w-s:2:1234 w-s:2:1234 w-s:2:1234");
    seq("w-s:2:0 w-s:2:1234 w-s:2:0 w-s:2:1234 w-s:2:1234");
    seq("w-s:2:1234 thread w-s:2:1234 w-s:2:1234");
    seq("w-s:80072482:1234 w-s:80072482:1234 w-s:80072482:1234");
    // The thread's languages and its locale.
    seq("ui=pl-PL w-s:2:0 w-s:2:400 w-s:2:800 w-s:2:409 w-s:2:415 w-s:2:415");
    seq("ui=pl-PL w-s:2:415 w-s:2:0 w-s:2:415");
    seq("ui=en-GB w-s:2:0 w-s:2:809 w-s:2:9");
    seq("ui=pl-PL a-s:" UNKNOWN ":0 a-s:2:0");
    seq("loc=415 w-s:2:0 w-s:2:400 w-s:2:409 w-s:2:415 w-s:" UNKNOWN ":0");
    // A buffer FormatMessage makes, and none of the FROM flags.
    seq("W-s:2:0 W-s:2:415 W-s:2:415 W-s:" UNKNOWN ":0");
    seq("A-s:2:0 A-s:2:415 A-s:2:415 A-s:" UNKNOWN ":0");
    seq("w--:2:0 a--:2:0 w--:2:415 W--:2:0 A--:2:0 w--:" UNKNOWN ":0");
    // Numbers: a Win32 error as an HRESULT and its neighbours.
    seq("w-s:80070002:0 w-s:80070005:409 w-s:80072482:0 w-s:8007FFFF:0 w-s:70002:0 w-s:C0070002:0 w-s:40070002:0 w-s:A0070002:0 w-s:80060002:0 w-s:10002:0 w-s:FFFFFFFF:0 w-s:80004005:0 w-s:C0000005:0 w-s:D0000005:0");
    seq("w-s:80070002:415 w-s:80070002:415 w-s:80072482:415 w-s:80072482:415");
    seq("a-s:80070002:0 a-s:80072482:0 a-s:80070002:415 a-s:80070002:415");
    // A module's table first.
    for (m = 0; m < 5; m++) {
        for (i = 0; i < sizeof some / sizeof *some; i++) {
            const char *l = some[i];
            sprintf(line, "w%d-:1:%s w%ds:1:%s w%ds:2:%s w%ds:2:%s w%ds:" UNKNOWN ":%s w%d-:2:%s w%ds:1:%s", m, l, m, l, m, l, m, l, m, l, m, l, m, l);
            seq(line);
            sprintf(line, "a%ds:2:%s a%ds:2:%s A%ds:" UNKNOWN ":%s A%d-:2:%s A%ds:1:%s a-s:2:%s", m, l, m, l, m, l, m, l, m, l, l);
            seq(line);
        }
    }
    return 0;
}
