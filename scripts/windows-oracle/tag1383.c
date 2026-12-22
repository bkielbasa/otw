/* What handle calls do with a handle whose low two bits (the tag bits)
 * are set, with pseudo and standard values near -1 and -10, and with
 * values never handed out, measured for #1383.
 *
 * One line per call:
 *
 *   KIND+T CALL: ret 0xRESULT err N [more]
 *
 * KIND+T is a handle with T (0 to 3) or'ed into it. GetLastError is set
 * to 0xBEEF (48879) before each call. For an event: setevent (then
 * `state` of the event through its own value, 0 signalled, 0x102 not),
 * resetevent, wfso (0 ms), wfmo (it and itself untagged, wait for any),
 * gethandleinfo (with its flags), sethandleinfo (HANDLE_FLAG_INHERIT
 * on, then the flags through the own value), duplicate (DuplicateHandle
 * of it; `dup` whether the copy waits on the event), closehandle (then
 * `after` what a wait on the own value does), ntclose. For a file:
 * writefile, readfile (from the start, through the own value), getfiletype,
 * getfilesize, flush. For each pseudo or standard value from -1 to -13:
 * wfso, gethandleinfo, getfiletype, getprocessid, getthreadid,
 * duplicate. Last, values never handed out: closehandle of 0x1234,
 * 0x1235, 0xDEADBEEC, and the module and the process heap (gethandleinfo
 * only: they are not closed).
 *
 * cl /nologo /W3 /MT tag1383.c */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>

#define SENTINEL 0xBEEF

typedef LONG (NTAPI *ntclose_fn)(HANDLE);

static HANDLE tag(HANDLE h, int t) { return (HANDLE)((ULONG_PTR)h | (ULONG_PTR)t); }

static void start(void) { SetLastError(SENTINEL); }

static void out(const char *kind, int t, const char *call, DWORD r, const char *more) {
    DWORD e = GetLastError();
    if (t >= 0)
        printf("%s+%d %s: ret 0x%lX err %lu%s\n", kind, t, call, r, e, more);
    else
        printf("%s %s: ret 0x%lX err %lu%s\n", kind, call, r, e, more);
}

static void events(ntclose_fn ntclose) {
    char more[64];
    for (int t = 0; t < 4; t++) {
        HANDLE e = CreateEventW(NULL, TRUE, FALSE, NULL);
        HANDLE h = tag(e, t);
        DWORD r, flags;
        start(); r = SetEvent(h);
        sprintf(more, " state 0x%lX", WaitForSingleObject(e, 0));
        out("event", t, "setevent", r, more);
        start(); r = ResetEvent(h);
        sprintf(more, " state 0x%lX", WaitForSingleObject(e, 0));
        out("event", t, "resetevent", r, more);
        SetEvent(e);
        start(); r = WaitForSingleObject(h, 0); out("event", t, "wfso", r, "");
        {
            HANDLE two[2] = { h, e };
            start(); r = WaitForMultipleObjects(2, two, FALSE, 0); out("event", t, "wfmo", r, "");
        }
        flags = 0xAAAA;
        start(); r = GetHandleInformation(h, &flags);
        sprintf(more, " flags 0x%lX", flags);
        out("event", t, "gethandleinfo", r, more);
        start(); r = SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        flags = 0xAAAA; GetHandleInformation(e, &flags);
        sprintf(more, " flags 0x%lX", flags);
        out("event", t, "sethandleinfo", r, more);
        SetHandleInformation(e, HANDLE_FLAG_INHERIT, 0);
        {
            HANDLE dup = NULL;
            start(); r = DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &dup, 0, FALSE, DUPLICATE_SAME_ACCESS);
            sprintf(more, " dup %s low 0x%lX", r ? (WaitForSingleObject(dup, 0) == 0 ? "waits" : "other") : "none", (DWORD)((ULONG_PTR)dup & 3));
            out("event", t, "duplicate", r, more);
            if (dup) CloseHandle(dup);
        }
        start(); r = CloseHandle(h);
        SetLastError(SENTINEL);
        {
            DWORD w = WaitForSingleObject(e, 0);
            sprintf(more, " after 0x%lX err %lu", w, GetLastError());
        }
        SetLastError(SENTINEL);
        out("event", t, "closehandle", r, more);
        if (r == 0) CloseHandle(e);
        e = CreateEventW(NULL, TRUE, FALSE, NULL);
        start(); r = (DWORD)ntclose(tag(e, t));
        SetLastError(SENTINEL);
        {
            DWORD w = WaitForSingleObject(e, 0);
            sprintf(more, " after 0x%lX", w);
        }
        SetLastError(SENTINEL);
        out("event", t, "ntclose", r, more);
        if (r != 0) CloseHandle(e);
    }
    {
        HANDLE e = CreateEventW(NULL, TRUE, TRUE, NULL);
        CloseHandle(e);
        for (int t = 1; t < 4; t++) {
            start(); out("closed", t, "wfso", WaitForSingleObject(tag(e, t), 0), "");
        }
    }
}

static void files(void) {
    char path[MAX_PATH], tmp[MAX_PATH], more[64];
    GetTempPathA(sizeof tmp, tmp);
    GetTempFileNameA(tmp, "tag", 0, path);
    for (int t = 0; t < 4; t++) {
        HANDLE f = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        HANDLE h = tag(f, t);
        DWORD n = 0, r;
        char buf[8] = { 0 };
        start(); r = WriteFile(h, "abcd", 4, &n, NULL);
        sprintf(more, " n %lu", n);
        out("file", t, "writefile", r, more);
        SetFilePointer(f, 0, NULL, FILE_BEGIN);
        n = 0;
        start(); r = ReadFile(h, buf, 4, &n, NULL);
        sprintf(more, " n %lu text %.4s", n, buf);
        out("file", t, "readfile", r, more);
        start(); out("file", t, "getfiletype", GetFileType(h), "");
        start(); out("file", t, "getfilesize", GetFileSize(h, NULL), "");
        start(); out("file", t, "flush", FlushFileBuffers(h), "");
        CloseHandle(f);
    }
    DeleteFileA(path);
}

static void pseudo(void) {
    char kind[16], more[64];
    for (int v = -1; v >= -13; v--) {
        HANDLE h = (HANDLE)(LONG_PTR)v;
        DWORD flags = 0xAAAA, r;
        sprintf(kind, "v%d", v);
        start(); out(kind, -1, "wfso", WaitForSingleObject(h, 0), "");
        start(); r = GetHandleInformation(h, &flags);
        sprintf(more, " flags 0x%lX", flags);
        out(kind, -1, "gethandleinfo", r, more);
        start(); out(kind, -1, "getfiletype", GetFileType(h), "");
        start(); out(kind, -1, "getprocessid", GetProcessId(h), "");
        start(); out(kind, -1, "getthreadid", GetThreadId(h) ? 1 : 0, "");
        {
            HANDLE dup = NULL;
            start(); r = DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &dup, 0, FALSE, DUPLICATE_SAME_ACCESS);
            out(kind, -1, "duplicate", r, "");
            if (dup) CloseHandle(dup);
        }
    }
}

static void never(void) {
    DWORD flags;
    start(); out("v1234", -1, "closehandle", CloseHandle((HANDLE)0x1234), "");
    start(); out("v1235", -1, "closehandle", CloseHandle((HANDLE)0x1235), "");
    start(); out("vdeadbeec", -1, "closehandle", CloseHandle((HANDLE)(ULONG_PTR)0xDEADBEEC), "");
    flags = 0;
    start(); out("hmodule", -1, "gethandleinfo", GetHandleInformation((HANDLE)GetModuleHandleW(NULL), &flags), "");
    start(); out("heap", -1, "gethandleinfo", GetHandleInformation(GetProcessHeap(), &flags), "");
}

int main(void) {
    ntclose_fn ntclose = (ntclose_fn)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtClose");
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("pointer %u\n", (unsigned)sizeof(void *));
    events(ntclose);
    files();
    pseudo();
    never();
    return 0;
}
