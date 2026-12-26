/* fserr2333.c: the error a file call fails with when what it was given is
 * the wrong kind of thing or in the wrong state (#2333): RemoveDirectory
 * of a folder that is not empty, of a file, of a read-only, open or
 * current folder; DeleteFile of a folder; MoveFile onto a folder;
 * CreateDirectory, CreateFile and CopyFile over the other kind; the
 * disposition and rename classes by handle; and the NT statuses of
 * NtOpenFile, NtCreateFile, NtDeleteFile and NtSetInformationFile for
 * the same.
 *
 * Every line is one step on a tree made anew:
 *
 *   C:\Fs2333\file.txt  ro.txt (read-only)
 *             empty\  full\inner.txt  nest\sub\  rodir\ (read-only)
 *             rofull\inner.txt (the folder read-only)
 *
 * and names it: "OP ARGS = RESULT", the paths relative to C:\Fs2333 (a
 * test replays a line by reading it). "hold P SHARE;" before a step keeps
 * P open (FILE_READ_ATTRIBUTES, backup semantics, that share mode) while
 * it is made; "cwd P;" makes P the current folder for it.
 *
 * cl /nologo /W3 fserr2333.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define ROOT "C:\\Fs2333"

typedef LONG NTSTATUS;
typedef struct { USHORT Length, MaximumLength; PWSTR Buffer; } USTR;
typedef struct { ULONG Length; HANDLE Root; USTR *Name; ULONG Attributes; PVOID Sd, Qos; } OATTR;
typedef struct { union { NTSTATUS Status; PVOID Pointer; } u; ULONG_PTR Information; } IOSB;

typedef NTSTATUS(NTAPI *OpenFn)(HANDLE *, ACCESS_MASK, OATTR *, IOSB *, ULONG, ULONG);
typedef NTSTATUS(NTAPI *CreateFn)(HANDLE *, ACCESS_MASK, OATTR *, IOSB *, LARGE_INTEGER *, ULONG, ULONG, ULONG, ULONG, PVOID, ULONG);
typedef NTSTATUS(NTAPI *DeleteFn)(OATTR *);
typedef NTSTATUS(NTAPI *SetFn)(HANDLE, IOSB *, PVOID, ULONG, int);
typedef NTSTATUS(NTAPI *CloseFn)(HANDLE);

static FARPROC fn(const char *name) { return GetProcAddress(GetModuleHandleW(L"ntdll.dll"), name); }

/* The full path of a step's name ("@root" is C:\). */
static const char *full(const char *name)
{
    static char paths[4][MAX_PATH];
    static int next;
    char *path = paths[next++ & 3];
    if (!strcmp(name, "@root")) strcpy(path, "C:\\");
    else sprintf(path, ROOT "\\%s", name);
    return path;
}

static OATTR *attr(const char *name)
{
    static OATTR a;
    static USTR u;
    static WCHAR wide[MAX_PATH];
    char native[MAX_PATH];
    sprintf(native, "\\??\\%s", full(name));
    MultiByteToWideChar(CP_ACP, 0, native, -1, wide, MAX_PATH);
    u.Length = (USHORT)(wcslen(wide) * 2);
    u.MaximumLength = u.Length + 2;
    u.Buffer = wide;
    memset(&a, 0, sizeof a);
    a.Length = sizeof a;
    a.Name = &u;
    a.Attributes = 0x40;
    return &a;
}

static void make_file(const char *name)
{
    HANDLE h = CreateFileA(full(name), GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    DWORD n;
    WriteFile(h, "data", 4, &n, NULL);
    CloseHandle(h);
}

/* Everything below `path` goes, read-only or not. */
static void wipe(const char *path)
{
    char pattern[MAX_PATH], child[MAX_PATH];
    WIN32_FIND_DATAA find;
    HANDLE search;
    sprintf(pattern, "%s\\*", path);
    search = FindFirstFileA(pattern, &find);
    if (search != INVALID_HANDLE_VALUE) {
        do {
            if (!strcmp(find.cFileName, ".") || !strcmp(find.cFileName, "..")) continue;
            sprintf(child, "%s\\%s", path, find.cFileName);
            SetFileAttributesA(child, FILE_ATTRIBUTE_NORMAL);
            if (find.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) wipe(child);
            else DeleteFileA(child);
        } while (FindNextFileA(search, &find));
        FindClose(search);
    }
    SetFileAttributesA(path, FILE_ATTRIBUTE_NORMAL);
    RemoveDirectoryA(path);
}

static void tree(void)
{
    SetCurrentDirectoryA("C:\\");
    wipe(ROOT);
    CreateDirectoryA(ROOT, NULL);
    make_file("file.txt");
    make_file("ro.txt");
    SetFileAttributesA(full("ro.txt"), FILE_ATTRIBUTE_READONLY);
    CreateDirectoryA(full("empty"), NULL);
    CreateDirectoryA(full("full"), NULL);
    make_file("full\\inner.txt");
    CreateDirectoryA(full("nest"), NULL);
    CreateDirectoryA(full("nest\\sub"), NULL);
    CreateDirectoryA(full("rodir"), NULL);
    SetFileAttributesA(full("rodir"), FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_DIRECTORY);
    CreateDirectoryA(full("rofull"), NULL);
    make_file("rofull\\inner.txt");
    SetFileAttributesA(full("rofull"), FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_DIRECTORY);
}

static const char *res(BOOL ok)
{
    static char text[32];
    if (ok) return "ok";
    sprintf(text, "err %lu", GetLastError());
    return text;
}

static const char *status(NTSTATUS s)
{
    static char text[32];
    sprintf(text, "0x%08lx", (unsigned long)s);
    return text;
}

/* One step: `line` is "OP ARGS", its words in w[]. */
static void step(const char *line)
{
    char copy[256], *w[8] = {0}, *word;
    const char *answer = "?";
    char text[64];
    HANDLE held = INVALID_HANDLE_VALUE;
    int n = 0, at = 0;
    strcpy(copy, line);
    for (word = strtok(copy, " "); word && n < 8; word = strtok(NULL, " ")) w[n++] = word;
    tree();
    /* The prefixes (their last word ends with ';'). */
    for (;;) {
        if (!strcmp(w[at], "hold")) {
            char share[16];
            strcpy(share, w[at + 2]);
            share[strlen(share) - 1] = 0;
            held = CreateFileA(full(w[at + 1]), FILE_READ_ATTRIBUTES, strtoul(share, NULL, 16), NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
            if (held == INVALID_HANDLE_VALUE) printf("(hold failed %lu) ", GetLastError());
            at += 3;
        } else if (!strcmp(w[at], "cwd")) {
            char path[MAX_PATH];
            strcpy(path, w[at + 1]);
            path[strlen(path) - 1] = 0;
            if (!SetCurrentDirectoryA(full(path))) printf("(cwd failed %lu) ", GetLastError());
            at += 2;
        } else {
            break;
        }
    }
    {
        char **a = w + at;
        SetLastError(0xdead);
        if (!strcmp(a[0], "rmdir")) {
            answer = res(RemoveDirectoryA(full(a[1])));
        } else if (!strcmp(a[0], "del")) {
            answer = res(DeleteFileA(full(a[1])));
        } else if (!strcmp(a[0], "move")) {
            answer = res(MoveFileA(full(a[1]), full(a[2])));
        } else if (!strcmp(a[0], "movex")) {
            answer = res(MoveFileExA(full(a[1]), full(a[2]), strtoul(a[3], NULL, 16)));
        } else if (!strcmp(a[0], "mkdir")) {
            answer = res(CreateDirectoryA(full(a[1]), NULL));
        } else if (!strcmp(a[0], "copy")) {
            answer = res(CopyFileA(full(a[1]), full(a[2]), atoi(a[3])));
        } else if (!strcmp(a[0], "attr")) {
            DWORD got = GetFileAttributesA(full(a[1]));
            if (got == INVALID_FILE_ATTRIBUTES) answer = res(FALSE);
            else { sprintf(text, "0x%lx", got & 0x17); answer = text; }
        } else if (!strcmp(a[0], "open")) {
            /* open P ACCESS DISPOSITION FLAGS, sharing everything. */
            HANDLE h = CreateFileA(full(a[1]), strtoul(a[2], NULL, 16), 7, NULL, atoi(a[3]), strtoul(a[4], NULL, 16), NULL);
            answer = res(h != INVALID_HANDLE_VALUE);
            if (h != INVALID_HANDLE_VALUE) CloseHandle(h);
        } else if (!strcmp(a[0], "dispose") || !strcmp(a[0], "rename")) {
            /* By handle: FileDispositionInfo TRUE; FileRenameInfo to a[2],
             * replacing if a[3]. */
            HANDLE h = CreateFileA(full(a[1]), DELETE, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
            if (h == INVALID_HANDLE_VALUE) {
                sprintf(text, "open err %lu", GetLastError());
                answer = text;
            } else {
                SetLastError(0xdead);
                if (!strcmp(a[0], "dispose")) {
                    FILE_DISPOSITION_INFO info = {TRUE};
                    answer = res(SetFileInformationByHandle(h, FileDispositionInfo, &info, sizeof info));
                } else {
                    BYTE buffer[sizeof(FILE_RENAME_INFO) + 2 * MAX_PATH] = {0};
                    FILE_RENAME_INFO *info = (FILE_RENAME_INFO *)buffer;
                    info->ReplaceIfExists = (BOOLEAN)atoi(a[3]);
                    info->FileNameLength = 2 * MultiByteToWideChar(CP_ACP, 0, full(a[2]), -1, info->FileName, MAX_PATH) - 2;
                    answer = res(SetFileInformationByHandle(h, FileRenameInfo, info, sizeof buffer));
                }
                {
                    char first[32];
                    strcpy(first, answer);
                    CloseHandle(h);
                    sprintf(text, "%s, %s", first, GetFileAttributesA(full(a[1])) == INVALID_FILE_ATTRIBUTES ? "gone" : "there");
                    answer = text;
                }
            }
        } else if (!strcmp(a[0], "ntopen")) {
            /* ntopen P ACCESS OPTIONS, sharing everything. */
            HANDLE h = NULL;
            IOSB io;
            NTSTATUS s = ((OpenFn)fn("NtOpenFile"))(&h, strtoul(a[2], NULL, 16), attr(a[1]), &io, 7, strtoul(a[3], NULL, 16));
            answer = status(s);
            if (s >= 0) ((CloseFn)fn("NtClose"))(h);
        } else if (!strcmp(a[0], "ntcreate")) {
            /* ntcreate P ACCESS DISPOSITION OPTIONS. */
            HANDLE h = NULL;
            IOSB io;
            NTSTATUS s = ((CreateFn)fn("NtCreateFile"))(&h, strtoul(a[2], NULL, 16), attr(a[1]), &io, NULL, 0x80, 7, atoi(a[3]), strtoul(a[4], NULL, 16), NULL, 0);
            answer = status(s);
            if (s >= 0) {
                char first[32];
                strcpy(first, answer);
                ((CloseFn)fn("NtClose"))(h);
                sprintf(text, "%s, %s", first, GetFileAttributesA(full(a[1])) == INVALID_FILE_ATTRIBUTES ? "gone" : "there");
                answer = text;
            }
        } else if (!strcmp(a[0], "ntdel")) {
            answer = status(((DeleteFn)fn("NtDeleteFile"))(attr(a[1])));
        } else if (!strcmp(a[0], "ntdispose") || !strcmp(a[0], "ntrename")) {
            /* By a handle with DELETE: FileDispositionInformation (13);
             * FileRenameInformation (10) to a[2], replacing if a[3]. */
            HANDLE h = NULL;
            IOSB io;
            NTSTATUS s = ((OpenFn)fn("NtOpenFile"))(&h, DELETE | SYNCHRONIZE, attr(a[1]), &io, 7, 0x20);
            if (s < 0) {
                sprintf(text, "open 0x%08lx", (unsigned long)s);
                answer = text;
            } else {
                if (!strcmp(a[0], "ntdispose")) {
                    BOOLEAN gone = TRUE;
                    s = ((SetFn)fn("NtSetInformationFile"))(h, &io, &gone, 1, 13);
                } else {
                    struct { BOOLEAN Replace; HANDLE Root; ULONG Length; WCHAR Name[MAX_PATH]; } info;
                    char native[MAX_PATH];
                    memset(&info, 0, sizeof info);
                    info.Replace = (BOOLEAN)atoi(a[3]);
                    sprintf(native, "\\??\\%s", full(a[2]));
                    info.Length = 2 * MultiByteToWideChar(CP_ACP, 0, native, -1, info.Name, MAX_PATH) - 2;
                    s = ((SetFn)fn("NtSetInformationFile"))(h, &io, &info, sizeof info, 10);
                }
                ((CloseFn)fn("NtClose"))(h);
                sprintf(text, "0x%08lx, %s", (unsigned long)s, GetFileAttributesA(full(a[1])) == INVALID_FILE_ATTRIBUTES ? "gone" : "there");
                answer = text;
            }
        }
    }
    printf("%s = %s\n", line, answer);
    if (held != INVALID_HANDLE_VALUE) CloseHandle(held);
}

static const char *const STEPS[] = {
    /* RemoveDirectory. */
    "rmdir empty",
    "rmdir full",
    "rmdir nest",
    "rmdir file.txt",
    "rmdir ro.txt",
    "rmdir missing",
    "rmdir missing\\below",
    "rmdir file.txt\\below",
    "rmdir rodir",
    "rmdir rofull",
    "rmdir empty\\",
    "rmdir file.txt\\",
    "rmdir @root",
    "cwd empty; rmdir empty",
    "cwd full; rmdir full",
    "cwd nest\\sub; rmdir nest",
    "hold empty 7; rmdir empty",
    "hold empty 3; rmdir empty",
    "hold empty 0; rmdir empty",
    "hold full 7; rmdir full",
    "hold full 3; rmdir full",
    /* DeleteFile. */
    "del file.txt",
    "del ro.txt",
    "del empty",
    "del full",
    "del rodir",
    "del missing",
    "del missing\\below",
    "del file.txt\\below",
    "del file.txt\\",
    "del @root",
    "hold file.txt 7; del file.txt",
    "hold file.txt 3; del file.txt",
    /* MoveFile and MoveFileEx (1 MOVEFILE_REPLACE_EXISTING). */
    "move file.txt empty",
    "movex file.txt empty 1",
    "move file.txt full",
    "movex file.txt full 1",
    "move empty file.txt",
    "movex empty file.txt 1",
    "movex empty ro.txt 1",
    "move empty nest",
    "movex empty nest 1",
    "movex empty full 1",
    "movex full empty 1",
    "move full moved",
    "move full full\\below",
    "move missing moved",
    "move missing\\below moved",
    "move file.txt missing\\below",
    "move file.txt ro.txt\\below",
    "move empty missing\\below",
    "movex file.txt ro.txt 1",
    "move rodir moved",
    "move rofull moved",
    "cwd empty; move empty moved",
    "hold full 7; move full moved",
    "hold full 3; move full moved",
    /* CreateDirectory. */
    "mkdir file.txt",
    "mkdir empty",
    "mkdir missing\\below",
    "mkdir file.txt\\below",
    "mkdir rodir\\below",
    "mkdir @root",
    /* CreateFile (access, disposition, flags). */
    "open empty 80000000 3 0",
    "open empty 80000000 3 2000000",
    "open empty 40000000 3 0",
    "open empty 0 3 0",
    "open empty 80 3 0",
    "open empty 40000000 1 0",
    "open empty 40000000 2 0",
    "open empty 40000000 4 0",
    "open empty 40000000 5 0",
    "open empty 40000000 2 2000000",
    "open file.txt\\below 80000000 3 0",
    "open file.txt\\below 40000000 2 0",
    "open missing\\below 40000000 2 0",
    "open missing 80000000 3 0",
    "open file.txt 40000000 1 0",
    "open ro.txt 40000000 3 0",
    "open ro.txt 40000000 2 0",
    "open ro.txt 10000 3 0",
    "open file.txt\\ 80000000 3 0",
    "open full 10000 3 6000000",
    "open rodir 10000 3 6000000",
    /* CopyFile (fail if exists). */
    "copy empty copied 0",
    "copy file.txt empty 0",
    "copy file.txt empty 1",
    "copy file.txt ro.txt 0",
    "copy file.txt ro.txt 1",
    "copy missing copied 0",
    "copy file.txt missing\\below 0",
    "copy file.txt file.txt 0",
    /* GetFileAttributes. */
    "attr file.txt\\below",
    "attr missing\\below",
    "attr missing",
    "attr file.txt\\",
    "attr empty\\",
    /* By handle. */
    "dispose file.txt",
    "dispose ro.txt",
    "dispose empty",
    "dispose full",
    "dispose nest",
    "dispose rodir",
    "dispose rofull",
    "rename file.txt empty 0",
    "rename file.txt empty 1",
    "rename file.txt ro.txt 1",
    "rename empty file.txt 1",
    "rename empty nest 1",
    "rename full moved 0",
    /* NtOpenFile (access, options: 1 FILE_DIRECTORY_FILE, 0x40
     * FILE_NON_DIRECTORY_FILE, 0x20 FILE_SYNCHRONOUS_IO_NONALERT, 0x1000
     * FILE_DELETE_ON_CLOSE). */
    "ntopen empty 100001 21",
    "ntopen empty 100080 60",
    "ntopen file.txt 100001 21",
    "ntopen file.txt 100080 60",
    "ntopen missing 100080 20",
    "ntopen missing\\below 100080 20",
    "ntopen file.txt\\below 100080 20",
    "ntopen file.txt\\ 100080 20",
    "ntopen empty\\ 100080 20",
    "ntopen full 110000 1021",
    "ntopen ro.txt 110000 1060",
    "ntopen rodir 110000 1021",
    /* NtCreateFile (access, disposition: 1 FILE_OPEN, 2 FILE_CREATE, 3
     * FILE_OPEN_IF, 5 FILE_OVERWRITE_IF, 0 FILE_SUPERSEDE; options). */
    "ntcreate empty 100080 2 21",
    "ntcreate file.txt 100080 2 60",
    "ntcreate file.txt 100080 2 21",
    "ntcreate empty 100080 2 60",
    "ntcreate empty 120116 5 60",
    "ntcreate empty 120116 0 60",
    "ntcreate file.txt 100001 3 21",
    "ntcreate missing\\below 100080 2 21",
    "ntcreate file.txt\\below 100080 2 21",
    "ntcreate fresh 100001 2 21",
    "ntcreate fresh 120116 2 60",
    "ntcreate full 110000 1 1021",
    "ntcreate empty 110000 1 1021",
    "ntcreate ro.txt 110000 1 1060",
    "ntcreate ro.txt 120116 5 60",
    /* NtDeleteFile. */
    "ntdel file.txt",
    "ntdel ro.txt",
    "ntdel empty",
    "ntdel full",
    "ntdel rodir",
    "ntdel missing",
    "ntdel missing\\below",
    "ntdel file.txt\\below",
    /* NtSetInformationFile by a handle with DELETE. */
    "ntdispose file.txt",
    "ntdispose ro.txt",
    "ntdispose empty",
    "ntdispose full",
    "ntdispose nest",
    "ntdispose rodir",
    "ntdispose rofull",
    "ntrename file.txt empty 0",
    "ntrename file.txt empty 1",
    "ntrename file.txt ro.txt 1",
    "ntrename empty file.txt 1",
    "ntrename empty nest 1",
    "ntrename full moved 0",
    "ntrename file.txt missing\\below 0",
    "hold file.txt 7; ntdispose file.txt",
    "hold file.txt 3; ntdispose file.txt",
    "cwd empty; ntdispose empty",
};

int main(void)
{
    int i;
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("arch %d\n", (int)(sizeof(void *) * 8));
    for (i = 0; i < (int)(sizeof STEPS / sizeof STEPS[0]); i++) step(STEPS[i]);
    tree();
    wipe(ROOT);
    printf("done\n");
    return 0;
}
