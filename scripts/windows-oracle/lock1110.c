/* Byte-range locks and the paths a file is reached by (#1110): a lock
 * taken through one path of a file, tried through another path of the same
 * file (different case, the 8.3 name, a SUBST drive, the \\?\ prefix, a
 * hard link, a relative name), from a second handle of the same process
 * and from a second process. For each: LockFile of the locked range,
 * ReadFile and WriteFile in it and beside it. Then: a rename of the open,
 * locked file; locks at handle close (with a duplicate of the handle
 * still open) and at process end; a handle duplicated into another
 * process (who owns the lock); and a file of the same name in another
 * folder (no conflict).
 *
 * Each result is `ok` or `err N` (GetLastError).
 *
 * cl /nologo /W3 lock1110.c advapi32.lib
 * lock1110.exe              (the parent: everything)
 * lock1110.exe child PATH   (tries PATH while the parent holds its lock) */
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <stdio.h>
#include <string.h>

#define DIR L"C:\\Lock1110Dir"
#define LONGNAME L"LockTargetFile1110.data"
#define FILE0 DIR L"\\" LONGNAME

static char line[256];

static const char *res(BOOL ok) {
    static char buf[8][32];
    static int at;
    char *b = buf[at++ & 7];
    if (ok)
        strcpy(b, "ok");
    else
        sprintf(b, "err %lu", GetLastError());
    return b;
}

static HANDLE open_rw(const wchar_t *path) {
    return CreateFileW(path, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                       OPEN_EXISTING, 0, NULL);
}

static BOOL read_at(HANDLE h, DWORD at) {
    OVERLAPPED o = {0};
    char b[4];
    DWORD n = 0;
    o.Offset = at;
    return ReadFile(h, b, 4, &n, &o);
}

static BOOL write_at(HANDLE h, DWORD at) {
    OVERLAPPED o = {0};
    DWORD n = 0;
    o.Offset = at;
    return WriteFile(h, "WXYZ", 4, &n, &o);
}

/* LockFile of the locked range (unlocked again if granted), ReadFile and
 * WriteFile in it (byte 4) and beside it (byte 100). */
static void try_path(const char *who, const char *what, const wchar_t *path) {
    HANDLE h = open_rw(path);
    if (h == INVALID_HANDLE_VALUE) {
        printf("%s %s: open %s\n", who, what, res(FALSE));
        return;
    }
    BOOL locked = LockFile(h, 0, 0, 16, 0);
    const char *lock = res(locked);
    if (locked)
        UnlockFile(h, 0, 0, 16, 0);
    const char *rd = res(read_at(h, 4));
    const char *wr = res(write_at(h, 4));
    const char *rfar = res(read_at(h, 100));
    const char *wfar = res(write_at(h, 100));
    printf("%s %s: lock %s, read %s, write %s, read-beside %s, write-beside %s\n", who, what, lock, rd, wr, rfar, wfar);
    CloseHandle(h);
}

static wchar_t self[MAX_PATH];

static DWORD run_child(const wchar_t *args) {
    wchar_t cmd[2048];
    STARTUPINFOW si = {sizeof si};
    PROCESS_INFORMATION pi;
    DWORD code = 99;
    swprintf(cmd, 2048, L"\"%s\" %s", self, args);
    fflush(stdout);
    if (!CreateProcessW(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("CreateProcess %s\n", res(FALSE));
        return code;
    }
    WaitForSingleObject(pi.hProcess, INFINITE);
    GetExitCodeProcess(pi.hProcess, &code);
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return code;
}

static BOOL enable_privilege(const wchar_t *name) {
    HANDLE token;
    TOKEN_PRIVILEGES tp = {1};
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &token))
        return FALSE;
    LookupPrivilegeValueW(NULL, name, &tp.Privileges[0].Luid);
    tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    BOOL ok = AdjustTokenPrivileges(token, FALSE, &tp, 0, NULL, NULL) && GetLastError() == 0;
    CloseHandle(token);
    return ok;
}

struct alt {
    const char *what;
    wchar_t path[MAX_PATH];
};

int wmain(int argc, wchar_t **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    if (argc >= 4 && !wcscmp(argv[1], L"child")) {
        /* child PATH WHAT */
        char what[64];
        WideCharToMultiByte(CP_UTF8, 0, argv[3], -1, what, 64, NULL, NULL);
        try_path("other-process", what, argv[2]);
        return 0;
    }
    if (argc >= 2 && !wcscmp(argv[1], L"holder")) {
        /* Takes a lock and ends without unlocking or closing. */
        HANDLE h = open_rw(FILE0);
        printf("holder: lock %s, then ends without closing\n", res(LockFile(h, 0, 0, 16, 0)));
        ExitProcess(0);
    }
    if (argc >= 2 && !wcscmp(argv[1], L"dup")) {
        /* A handle the parent duplicated into this process; its value
         * in dup.txt. */
        wchar_t value[64] = {0};
        DWORD n;
        HANDLE f = CreateFileW(DIR L"\\dup.txt", GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
        ReadFile(f, value, sizeof value - 2, &n, NULL);
        CloseHandle(f);
        HANDLE h = (HANDLE)(ULONG_PTR)wcstoull(value, NULL, 16);
        {
            const char *rd = res(read_at(h, 4)), *wr = res(write_at(h, 4)), *beside = res(read_at(h, 100));
            printf("duplicated-into-child: read %s, write %s, read-beside %s\n", rd, wr, beside);
        }
        printf("duplicated-into-child: lock again %s\n", res(LockFile(h, 0, 0, 16, 0)));
        printf("duplicated-into-child: unlock %s\n", res(UnlockFile(h, 0, 0, 16, 0)));
        printf("duplicated-into-child: lock beside %s\n", res(LockFile(h, 32, 0, 16, 0)));
        if (argc >= 3 && !wcscmp(argv[2], L"exit"))
            ExitProcess(0); /* ends with the handle and its lock beside */
        printf("duplicated-into-child: close %s\n", res(CloseHandle(h)));
        return 0;
    }

    printf("Windows %lu.%lu.%lu\n", (DWORD)(*(ULONG *)0x7FFE026C), (DWORD)(*(ULONG *)0x7FFE0270),
           (DWORD)(*(ULONG *)0x7FFE0260));
    CreateDirectoryW(DIR, NULL);
    CreateDirectoryW(DIR L"\\other", NULL);
    {
        HANDLE h = CreateFileW(FILE0, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        char zero[4096] = {0};
        DWORD n;
        WriteFile(h, zero, sizeof zero, &n, NULL);
        CloseHandle(h);
        h = CreateFileW(DIR L"\\other\\" LONGNAME, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
        WriteFile(h, zero, sizeof zero, &n, NULL);
        CloseHandle(h);
    }

    struct alt alts[8];
    int count = 0;
    wcscpy(alts[count].path, FILE0), alts[count++].what = "same-path";
    wcscpy(alts[count].path, L"c:\\LOCK1110DIR\\locktargetfile1110.DATA"), alts[count++].what = "other-case";
    {
        wchar_t s[MAX_PATH];
        DWORD n = GetShortPathNameW(FILE0, s, MAX_PATH);
        if (n && wcscmp(s, FILE0)) {
            printf("8.3 name: %ls\n", s);
        } else {
            /* No 8.3 name made on this volume: give it one. */
            HANDLE h = CreateFileW(FILE0, GENERIC_ALL, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                                   OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
            BOOL privilege = enable_privilege(L"SeRestorePrivilege");
            printf("8.3 name: none made; privilege %d, SetFileShortName %s\n", privilege, res(SetFileShortNameW(h, L"LOCKTA~1.DAT")));
            CloseHandle(h);
            n = GetShortPathNameW(FILE0, s, MAX_PATH);
            printf("8.3 name now: %ls\n", n ? s : L"(none)");
        }
        if (n && wcscmp(s, FILE0))
            wcscpy(alts[count].path, s), alts[count++].what = "short-name";
    }
    wcscpy(alts[count].path, L"\\\\?\\" FILE0), alts[count++].what = "long-prefix";
    printf("subst Q: %s\n", res(DefineDosDeviceW(0, L"Q:", DIR)));
    wcscpy(alts[count].path, L"Q:\\" LONGNAME), alts[count++].what = "subst-drive";
    printf("hard link: %s\n", res(CreateHardLinkW(DIR L"\\hardlink.data", FILE0, NULL)));
    wcscpy(alts[count].path, DIR L"\\hardlink.data"), alts[count++].what = "hard-link";
    SetCurrentDirectoryW(DIR);
    wcscpy(alts[count].path, LONGNAME), alts[count++].what = "relative";

    for (int pass = 0; pass < 2; pass++) {
        const char *kind = pass ? "shared" : "exclusive";
        printf("\n== a %s lock on bytes 0-15 through %ls\n", kind, FILE0);
        HANDLE holder = open_rw(FILE0);
        OVERLAPPED at0 = {0};
        const char *locked = res(pass ? LockFileEx(holder, 0, 0, 16, 0, &at0) : LockFile(holder, 0, 0, 16, 0));
        const char *own_read = res(read_at(holder, 4));
        const char *own_write = res(write_at(holder, 4));
        printf("holder: lock %s; its own read %s, write %s\n", locked, own_read, own_write);
        for (int i = 0; i < count; i++)
            try_path("same-process", alts[i].what, alts[i].path);
        try_path("same-process", "same-name-other-folder", DIR L"\\other\\" LONGNAME);
        for (int i = 0; i < count; i++) {
            wchar_t args[1024];
            wchar_t what[64];
            MultiByteToWideChar(CP_UTF8, 0, alts[i].what, -1, what, 64);
            /* (The child has no SUBST drive of its own: DefineDosDevice
             * is per logon session, so it sees it too.) */
            swprintf(args, 1024, L"child \"%s\" %s", alts[i].path, what);
            run_child(args);
        }
        CloseHandle(holder);
    }

    printf("\n== rename of the open, locked file\n");
    {
        HANDLE holder = open_rw(FILE0);
        printf("lock %s\n", res(LockFile(holder, 0, 0, 16, 0)));
        printf("MoveFileEx to renamed.data %s\n", res(MoveFileExW(FILE0, DIR L"\\renamed.data", 0)));
        try_path("same-process", "new-name", DIR L"\\renamed.data");
        run_child(L"child \"" DIR L"\\renamed.data\" new-name");
        /* A new file under the old name. */
        HANDLE h = CreateFileW(FILE0, GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, CREATE_NEW, 0, NULL);
        char zero[256] = {0};
        DWORD n;
        WriteFile(h, zero, sizeof zero, &n, NULL);
        CloseHandle(h);
        try_path("same-process", "new-file-under-old-name", FILE0);
        printf("holder unlock after the rename %s\n", res(UnlockFile(holder, 0, 0, 16, 0)));
        CloseHandle(holder);
        DeleteFileW(FILE0);
        printf("rename back %s\n", res(MoveFileExW(DIR L"\\renamed.data", FILE0, 0)));
    }

    printf("\n== close: a duplicate of the locking handle in the same process\n");
    {
        HANDLE holder = open_rw(FILE0), copy;
        printf("lock %s\n", res(LockFile(holder, 0, 0, 16, 0)));
        DuplicateHandle(GetCurrentProcess(), holder, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
        {
            const char *rd = res(read_at(copy, 4)), *wr = res(write_at(copy, 4));
            printf("duplicate: read %s, write %s\n", rd, wr);
            printf("duplicate: lock again %s\n", res(LockFile(copy, 0, 0, 16, 0)));
        }
        printf("close the locking handle %s\n", res(CloseHandle(holder)));
        try_path("same-process", "after-close-with-duplicate-open", FILE0);
        printf("unlock through the duplicate %s\n", res(UnlockFile(copy, 0, 0, 16, 0)));
        try_path("same-process", "after-unlock-through-duplicate", FILE0);
        CloseHandle(copy);
    }
    {
        HANDLE holder = open_rw(FILE0), copy;
        printf("lock %s\n", res(LockFile(holder, 0, 0, 16, 0)));
        DuplicateHandle(GetCurrentProcess(), holder, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
        printf("unlock through the duplicate (locking handle open) %s\n", res(UnlockFile(copy, 0, 0, 16, 0)));
        try_path("same-process", "after-unlock-through-duplicate-first", FILE0);
        CloseHandle(copy);
        CloseHandle(holder);
    }
    {
        HANDLE holder = open_rw(FILE0), copy;
        printf("lock %s\n", res(LockFile(holder, 0, 0, 16, 0)));
        DuplicateHandle(GetCurrentProcess(), holder, GetCurrentProcess(), &copy, 0, FALSE, DUPLICATE_SAME_ACCESS);
        printf("close the duplicate %s\n", res(CloseHandle(copy)));
        try_path("same-process", "after-closing-the-duplicate", FILE0);
        CloseHandle(holder);
        try_path("same-process", "after-closing-both", FILE0);
    }

    printf("\n== process end: a child locks and ends without closing\n");
    run_child(L"holder");
    try_path("same-process", "after-the-holder-ended", FILE0);

    printf("\n== a handle duplicated into another process\n");
    {
        HANDLE holder = open_rw(FILE0), copy;
        wchar_t cmd[2048], args[64];
        STARTUPINFOW si = {sizeof si};
        PROCESS_INFORMATION pi;
        printf("lock %s\n", res(LockFile(holder, 0, 0, 16, 0)));
        for (int mode = 0; mode < 2; mode++) {
            /* The child is made suspended, the handle duplicated into it,
             * its value written to dup.txt, then the child runs. */
            swprintf(cmd, 2048, mode ? L"\"%s\" dup exit" : L"\"%s\" dup", self);
            CreateProcessW(NULL, cmd, NULL, NULL, FALSE, CREATE_SUSPENDED, NULL, NULL, &si, &pi);
            printf("DuplicateHandle into the child %s\n",
                   res(DuplicateHandle(GetCurrentProcess(), holder, pi.hProcess, &copy, 0, FALSE, DUPLICATE_SAME_ACCESS)));
            swprintf(args, 64, L"%llx", (unsigned long long)(ULONG_PTR)copy);
            HANDLE f = CreateFileW(DIR L"\\dup.txt", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
            DWORD n;
            WriteFile(f, args, (DWORD)(wcslen(args) + 1) * 2, &n, NULL);
            CloseHandle(f);
            ResumeThread(pi.hThread);
            WaitForSingleObject(pi.hProcess, INFINITE);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            try_path("same-process", mode ? "after-the-child-ended-holding-the-duplicate" : "after-the-child-closed-the-duplicate", FILE0);
            {
                HANDLE h = open_rw(FILE0);
                BOOL ok = LockFile(h, 32, 0, 16, 0);
                printf("same-process: lock beside (bytes 32-47) %s\n", res(ok));
                CloseHandle(h);
            }
        }
        printf("holder unlock %s\n", res(UnlockFile(holder, 0, 0, 16, 0)));
        CloseHandle(holder);
    }

    DefineDosDeviceW(DDD_REMOVE_DEFINITION, L"Q:", NULL);
    return 0;
}
