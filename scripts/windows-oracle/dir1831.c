/* Folder change notifications (#1831): what ReadDirectoryChangesW reports
 * for each change a program makes in a folder (create, write, attributes,
 * rename, replace, delete, folders, a subtree, a move between folders),
 * with each filter; a buffer too small, changes made between two calls,
 * CancelIo, CloseHandle and the folder deleted while a call is under way;
 * a synchronous call, a completion port and a completion routine; and
 * FindFirstChangeNotification's handle across FindNextChangeNotification.
 *
 * Each line: a case, then "n=" bytes and each record as
 * [NextEntryOffset:Action:name], or the call's "ret= gle=", or what a
 * wait returned. An OVERLAPPED's Internal as "internal=0x...".
 *
 * cl /nologo /W3 /MT dir1831.c
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static char root[MAX_PATH];
static __declspec(align(8)) BYTE nbuf[65536];
static OVERLAPPED ov;
static HANDLE dir;

static void path(char *out, const char *name)
{
    sprintf(out, "%s\\%s", root, name);
}

static void dump(const char *label, const BYTE *b, DWORD n)
{
    DWORD off = 0, i;
    printf("%s n=%lu", label, n);
    while (n && off < n) {
        const FILE_NOTIFY_INFORMATION *f = (const void *)(b + off);
        printf(" [%lu:%lu:", f->NextEntryOffset, f->Action);
        for (i = 0; i < f->FileNameLength / 2; i++)
            putchar(f->FileName[i] < 127 ? (char)f->FileName[i] : '?');
        printf("]");
        if (!f->NextEntryOffset)
            break;
        off += f->NextEntryOffset;
    }
    printf("\n");
}

static HANDLE open_dir(const char *name, DWORD flags)
{
    char p[MAX_PATH];
    if (name)
        path(p, name);
    else
        strcpy(p, root);
    return CreateFileA(p, FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING,
                       FILE_FLAG_BACKUP_SEMANTICS | flags, NULL);
}

static BOOL g_armed;

/* A handle's notify keeps its first call's filter and subtree: a case
 * that needs its own starts on a handle of its own. */
static void fresh(void)
{
    CloseHandle(dir);
    dir = open_dir(NULL, FILE_FLAG_OVERLAPPED);
}

static void arm(const char *label, DWORD filter, BOOL subtree, DWORD len)
{
    BOOL ret;
    memset(nbuf, 0xcc, sizeof nbuf);
    ResetEvent(ov.hEvent);
    ov.Internal = 0x1111;
    SetLastError(0xdead);
    ret = ReadDirectoryChangesW(dir, nbuf, len, subtree, filter, NULL, &ov, NULL);
    g_armed = ret;
    if (!ret)
        printf("%s-arm ret=0 gle=%lu\n", label, GetLastError());
}

static DWORD WINAPI watchdog(void *unused)
{
    (void)unused;
    Sleep(120000);
    printf("watchdog\n");
    ExitProcess(9);
    return 0;
}

static void take(const char *label)
{
    DWORD n = 0xdead, w;
    BOOL ret;
    if (!g_armed)
        return;
    w = WaitForSingleObject(ov.hEvent, 1000);
    if (w != WAIT_OBJECT_0) {
        printf("%s none internal=0x%lx\n", label, (DWORD)ov.Internal);
        CancelIo(dir);
        GetOverlappedResult(dir, &ov, &n, TRUE);
        return;
    }
    SetLastError(0xdead);
    ret = GetOverlappedResult(dir, &ov, &n, FALSE);
    if (!ret) {
        printf("%s ret=0 gle=%lu n=%lu internal=0x%lx\n", label, GetLastError(), n, (DWORD)ov.Internal);
        return;
    }
    dump(label, nbuf, n);
}

static void make(const char *name, const char *data)
{
    char p[MAX_PATH];
    DWORD n;
    HANDLE f;
    path(p, name);
    f = CreateFileA(p, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    if (data)
        WriteFile(f, data, (DWORD)strlen(data), &n, NULL);
    CloseHandle(f);
}

static void append(const char *name, const char *data)
{
    char p[MAX_PATH];
    DWORD n;
    HANDLE f;
    path(p, name);
    f = CreateFileA(p, FILE_APPEND_DATA, 0, NULL, OPEN_EXISTING, 0, NULL);
    WriteFile(f, data, (DWORD)strlen(data), &n, NULL);
    CloseHandle(f);
}

static void rm(const char *name)
{
    char p[MAX_PATH];
    path(p, name);
    DeleteFileA(p);
}

static void mv(const char *from, const char *to, DWORD flags)
{
    char a[MAX_PATH], b[MAX_PATH];
    path(a, from);
    path(b, to);
    if (!MoveFileExA(a, b, flags))
        printf("move-failed gle=%lu\n", GetLastError());
}

static void md(const char *name)
{
    char p[MAX_PATH];
    path(p, name);
    CreateDirectoryA(p, NULL);
}

static void attr(const char *name, DWORD a)
{
    char p[MAX_PATH];
    path(p, name);
    SetFileAttributesA(p, a);
}

#define ALL 0x17F

static DWORD WINAPI later_make(void *name)
{
    Sleep(300);
    make((const char *)name, NULL);
    return 0;
}

static int routine_calls;
static DWORD routine_err, routine_bytes;

static VOID CALLBACK routine(DWORD err, DWORD bytes, OVERLAPPED *o)
{
    (void)o;
    routine_calls++;
    routine_err = err;
    routine_bytes = bytes;
}

static void wait_label(const char *label, HANDLE h, DWORD ms)
{
    DWORD w = WaitForSingleObject(h, ms);
    printf("%s wait=%lu\n", label, w);
}

int main(void)
{
    char p[MAX_PATH];
    DWORD n, key, i;
    OVERLAPPED *got;
    HANDLE port, h, t;
    BOOL ret;
    setvbuf(stdout, NULL, _IONBF, 0);
    CloseHandle(CreateThread(NULL, 0, watchdog, NULL, 0, NULL));
    printf("ptr=%u\n", (unsigned)sizeof(void *));
    GetTempPathA(MAX_PATH, p);
    sprintf(root, "%sd1831-%lu", p, GetCurrentProcessId());
    CreateDirectoryA(root, NULL);
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    dir = open_dir(NULL, FILE_FLAG_OVERLAPPED);

    arm("c-create", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    make("a.txt", NULL);
    take("c-create");
    fresh();
    arm("c-create-all", ALL, FALSE, 4096);
    make("MixedCase.TXT", "hello");
    take("c-create-all");
    fresh();
    arm("c-write", FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE, FALSE, 4096);
    append("a.txt", "12345");
    take("c-write");
    fresh();
    arm("c-write-size", FILE_NOTIFY_CHANGE_SIZE, FALSE, 4096);
    append("a.txt", "6");
    take("c-write-size");
    fresh();
    arm("c-write-filename", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    append("a.txt", "7");
    take("c-write-filename");
    fresh();
    arm("c-attr", FILE_NOTIFY_CHANGE_ATTRIBUTES, FALSE, 4096);
    attr("a.txt", FILE_ATTRIBUTE_HIDDEN);
    take("c-attr");
    fresh();
    arm("c-attr-all", ALL, FALSE, 4096);
    attr("a.txt", FILE_ATTRIBUTE_NORMAL);
    take("c-attr-all");
    fresh();
    arm("c-rename", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    mv("a.txt", "c.txt", 0);
    take("c-rename");
    fresh();
    arm("c-rename-replace", ALL, FALSE, 4096);
    mv("c.txt", "MixedCase.TXT", MOVEFILE_REPLACE_EXISTING);
    take("c-rename-replace");
    fresh();
    arm("c-delete", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    rm("MixedCase.TXT");
    take("c-delete");
    fresh();
    arm("c-mkdir-filename", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    md("sub");
    take("c-mkdir-filename");
    fresh();
    arm("c-mkdir", FILE_NOTIFY_CHANGE_DIR_NAME, FALSE, 4096);
    md("sub2");
    take("c-mkdir");
    fresh();
    arm("c-sub-notree", ALL, FALSE, 4096);
    make("sub\\x.txt", "x");
    take("c-sub-notree");
    fresh();
    arm("c-sub-tree", ALL, TRUE, 4096);
    make("sub\\y.txt", NULL);
    take("c-sub-tree");
    fresh();
    arm("c-move-out", ALL, TRUE, 4096);
    mv("sub\\y.txt", "z.txt", 0);
    take("c-move-out");
    fresh();
    arm("c-rmdir", FILE_NOTIFY_CHANGE_DIR_NAME, TRUE, 4096);
    rm("sub\\x.txt");
    RemoveDirectoryA((path(p, "sub"), p));
    take("c-rmdir");

    /* Changes between two calls: kept for the next one. */
    fresh();
    arm("c-between", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    make("f1", NULL);
    take("c-between-1");
    make("f2", NULL);
    make("f3", NULL);
    Sleep(200);
    arm("c-between", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    printf("c-between-2-at-once internal=0x%lx\n", (DWORD)ov.Internal);
    take("c-between-2");
    /* A buffer too small for the one record; then for many. */
    arm("c-small", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 8);
    make("f4", NULL);
    take("c-small");
    arm("c-small2", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 64);
    make("long-name-number-one", NULL);
    make("long-name-number-two", NULL);
    take("c-small2");
    arm("c-small3", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 64);
    for (i = 0; i < 10; i++) {
        sprintf(p, "many-%lu", i);
        make(p, NULL);
    }
    take("c-small3");
    arm("c-small3-next", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 64);
    rm("f1");
    take("c-small3-next");
    /* Filter 0. */
    SetLastError(0xdead);
    ret = ReadDirectoryChangesW(dir, nbuf, 4096, FALSE, 0, NULL, &ov, NULL);
    printf("c-filter0 ret=%d gle=%lu\n", ret, ret ? 0 : GetLastError());
    if (ret) {
        CancelIo(dir);
        GetOverlappedResult(dir, &ov, &n, TRUE);
    }
    /* CancelIo, then CloseHandle, under way. */
    fresh();
    arm("c-cancel", ALL, FALSE, 4096);
    printf("c-cancel-pending internal=0x%lx\n", (DWORD)ov.Internal);
    CancelIo(dir);
    take("c-cancel");
    arm("c-close", ALL, FALSE, 4096);
    CloseHandle(dir);
    printf("c-close wait=%lu internal=0x%lx high=%lu\n", WaitForSingleObject(ov.hEvent, 1000), (DWORD)ov.Internal, (DWORD)ov.InternalHigh);
    /* The folder watched deleted. */
    dir = open_dir("sub2", FILE_FLAG_OVERLAPPED);
    arm("c-gone", ALL, FALSE, 4096);
    SetLastError(0xdead);
    ret = RemoveDirectoryA((path(p, "sub2"), p));
    printf("c-gone-rmdir ret=%d gle=%lu\n", ret, ret ? 0 : GetLastError());
    take("c-gone");
    arm("c-gone-again", ALL, FALSE, 4096);
    take("c-gone-again");
    CloseHandle(dir);
    /* A file's handle. */
    make("file", NULL);
    h = CreateFileA((path(p, "file"), p), GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    SetLastError(0xdead);
    ret = ReadDirectoryChangesW(h, nbuf, 4096, FALSE, ALL, &n, NULL, NULL);
    printf("c-on-file ret=%d gle=%lu\n", ret, ret ? 0 : GetLastError());
    CloseHandle(h);
    /* Synchronous: the call waits for the change. */
    h = open_dir(NULL, 0);
    t = CreateThread(NULL, 0, later_make, "sync1", 0, NULL);
    n = 0xdead;
    SetLastError(0xdead);
    ret = ReadDirectoryChangesW(h, nbuf, 4096, FALSE, FILE_NOTIFY_CHANGE_FILE_NAME, &n, NULL, NULL);
    printf("c-sync ret=%d gle=%lu ", ret, ret ? 0 : GetLastError());
    dump("", nbuf, n);
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    make("sync2", NULL);
    n = 0xdead;
    ret = ReadDirectoryChangesW(h, nbuf, 4096, FALSE, FILE_NOTIFY_CHANGE_FILE_NAME, &n, NULL, NULL);
    printf("c-sync-queued ret=%d ", ret);
    dump("", nbuf, n);
    CloseHandle(h);
    /* A completion port. */
    dir = open_dir(NULL, FILE_FLAG_OVERLAPPED);
    port = CreateIoCompletionPort(dir, NULL, 0x55, 0);
    arm("c-port", FILE_NOTIFY_CHANGE_FILE_NAME, FALSE, 4096);
    make("port1", NULL);
    n = 0xdead;
    key = 0;
    got = NULL;
    ret = GetQueuedCompletionStatus(port, &n, (ULONG_PTR *)&key, &got, 1000);
    printf("c-port ret=%d n=%lu key=0x%lx ours=%d event=%lu ", ret, n, key, got == &ov, WaitForSingleObject(ov.hEvent, 0));
    dump("", nbuf, n);
    CloseHandle(dir);
    CloseHandle(port);
    /* A completion routine. */
    dir = open_dir(NULL, FILE_FLAG_OVERLAPPED);
    ResetEvent(ov.hEvent);
    ret = ReadDirectoryChangesW(dir, nbuf, 4096, FALSE, FILE_NOTIFY_CHANGE_FILE_NAME, NULL, &ov, routine);
    make("apc1", NULL);
    Sleep(300);
    printf("c-apc ret=%d before=%d", ret, routine_calls);
    n = SleepEx(1000, TRUE);
    printf(" sleep=%lu calls=%d err=%lu bytes=%lu event=%lu ", n, routine_calls, routine_err, routine_bytes, WaitForSingleObject(ov.hEvent, 0));
    dump("", nbuf, routine_bytes);
    CloseHandle(dir);
    /* FindFirstChangeNotification. */
    SetLastError(0xdead);
    h = FindFirstChangeNotificationA(root, FALSE, 0);
    printf("w-filter0 invalid=%d gle=%lu\n", h == INVALID_HANDLE_VALUE, GetLastError());
    SetLastError(0xdead);
    h = FindFirstChangeNotificationA((path(p, "nothere"), p), FALSE, FILE_NOTIFY_CHANGE_FILE_NAME);
    printf("w-missing invalid=%d gle=%lu\n", h == INVALID_HANDLE_VALUE, GetLastError());
    SetLastError(0xdead);
    h = FindFirstChangeNotificationA((path(p, "file"), p), FALSE, FILE_NOTIFY_CHANGE_FILE_NAME);
    printf("w-file invalid=%d gle=%lu\n", h == INVALID_HANDLE_VALUE, GetLastError());
    h = FindFirstChangeNotificationA(root, FALSE, FILE_NOTIFY_CHANGE_FILE_NAME);
    wait_label("w-start", h, 0);
    make("w1", NULL);
    wait_label("w-after-1", h, 1000);
    wait_label("w-still", h, 0);
    make("w2", NULL);
    Sleep(200);
    printf("w-next ret=%d\n", FindNextChangeNotification(h));
    wait_label("w-after-next", h, 0);
    printf("w-next2 ret=%d\n", FindNextChangeNotification(h));
    wait_label("w-after-next2", h, 0);
    append("w1", "data");
    wait_label("w-write-not-filtered", h, 300);
    md("wsub");
    make("wsub\\deep", NULL);
    wait_label("w-subtree-not", h, 300);
    printf("w-close ret=%d\n", FindCloseChangeNotification(h));
    SetLastError(0xdead);
    printf("w-next-closed ret=%d gle=%lu\n", FindNextChangeNotification(h), GetLastError());
    h = FindFirstChangeNotificationA(root, TRUE, FILE_NOTIFY_CHANGE_LAST_WRITE);
    append("wsub\\deep", "x");
    wait_label("w-subtree-write", h, 1000);
    CloseHandle(h);
    printf("end\n");
    return 0;
}
