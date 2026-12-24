/* What Windows answers for empty and NULL path names (#1915): VS Code's
 * Chromium opened "" for its ICU data, and OTW opened the current folder.
 *
 * - cf-*: CreateFileW/A of "" and NULL, opening and creating, and of
 *   "." without and with FILE_FLAG_BACKUP_SEMANTICS.
 * - map-*: CreateFileMappingW of a folder's handle.
 * - attr-*: GetFileAttributesW/A and GetFileAttributesExW of "" and NULL.
 * - find-*: FindFirstFileW/A and FindFirstFileExW of "" and NULL.
 * - full-*: GetFullPathNameW/A of "" and NULL.
 * - long-*: GetLongPathNameW of "".
 * - mod-*: GetModuleHandleExW and LoadLibraryExW of "".
 * - dir-*: CreateDirectoryW, RemoveDirectoryW, DeleteFileW, SetCurrentDirectoryW of "".
 *
 * Every line: `NAME ret=VALUE gle=LAST_ERROR` (a handle as `ok=1` or
 * `ok=0`, `ok=0` meaning INVALID_HANDLE_VALUE or NULL; `crash` where the
 * call faulted).
 *
 * cl /nologo /W3 /MT empty1915.c
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdio.h>

static void handle(const char *name, HANDLE h) {
    DWORD e = GetLastError();
    printf("%s ok=%d gle=%lu\n", name, h != INVALID_HANDLE_VALUE && h != NULL, e);
    if (h != INVALID_HANDLE_VALUE && h != NULL) CloseHandle(h);
}

static void value(const char *name, DWORD v) {
    DWORD e = GetLastError();
    printf("%s ret=%lu gle=%lu\n", name, v, e);
}

#define TRY(name, body) __try { SetLastError(0xdead); body; } __except (EXCEPTION_EXECUTE_HANDLER) { printf("%s crash=%08lx\n", name, GetExceptionCode()); }

int main(void) {
    char dir[MAX_PATH];
    WCHAR wbuf[MAX_PATH];
    char abuf[MAX_PATH];
    WIN32_FIND_DATAW fdw;
    WIN32_FIND_DATAA fda;
    WIN32_FILE_ATTRIBUTE_DATA fad;
    HMODULE module;
    HANDLE folder;
    GetTempPathA(MAX_PATH, dir);
    lstrcatA(dir, "empty1915");
    CreateDirectoryA(dir, NULL);
    SetCurrentDirectoryA(dir);

    TRY("cf-w-empty-open", handle("cf-w-empty-open", CreateFileW(L"", GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL)));
    TRY("cf-w-empty-openalways", handle("cf-w-empty-openalways", CreateFileW(L"", FILE_APPEND_DATA, 7, NULL, OPEN_ALWAYS, 0, NULL)));
    TRY("cf-w-empty-create", handle("cf-w-empty-create", CreateFileW(L"", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL)));
    TRY("cf-w-empty-backup", handle("cf-w-empty-backup", CreateFileW(L"", GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL)));
    TRY("cf-w-null-open", handle("cf-w-null-open", CreateFileW(NULL, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL)));
    TRY("cf-a-empty-open", handle("cf-a-empty-open", CreateFileA("", GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL)));
    TRY("cf-a-empty-create", handle("cf-a-empty-create", CreateFileA("", GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL)));
    TRY("cf-a-null-open", handle("cf-a-null-open", CreateFileA(NULL, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL)));
    TRY("cf-w-dot-open", handle("cf-w-dot-open", CreateFileW(L".", GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL)));
    TRY("cf-w-dot-backup", handle("cf-w-dot-backup", CreateFileW(L".", GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL)));

    SetLastError(0xdead);
    folder = CreateFileW(L".", GENERIC_READ, 7, NULL, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, NULL);
    if (folder != INVALID_HANDLE_VALUE) {
        TRY("map-folder", handle("map-folder", CreateFileMappingW(folder, NULL, PAGE_READONLY, 0, 0, NULL)));
        TRY("map-folder-size", handle("map-folder-size", CreateFileMappingW(folder, NULL, PAGE_READONLY, 0, 4096, NULL)));
        CloseHandle(folder);
    } else {
        value("map-folder-open", 0);
    }

    TRY("attr-w-empty", value("attr-w-empty", GetFileAttributesW(L"")));
    TRY("attr-w-null", value("attr-w-null", GetFileAttributesW(NULL)));
    TRY("attr-a-empty", value("attr-a-empty", GetFileAttributesA("")));
    TRY("attr-a-null", value("attr-a-null", GetFileAttributesA(NULL)));
    TRY("attrex-w-empty", value("attrex-w-empty", GetFileAttributesExW(L"", GetFileExInfoStandard, &fad)));

    TRY("find-w-empty", handle("find-w-empty", FindFirstFileW(L"", &fdw)));
    TRY("find-w-null", handle("find-w-null", FindFirstFileW(NULL, &fdw)));
    TRY("find-a-empty", handle("find-a-empty", FindFirstFileA("", &fda)));
    TRY("findex-w-empty", handle("findex-w-empty", FindFirstFileExW(L"", FindExInfoBasic, &fdw, FindExSearchNameMatch, NULL, 0)));

    TRY("full-w-empty", value("full-w-empty", GetFullPathNameW(L"", MAX_PATH, wbuf, NULL)));
    TRY("full-w-null", value("full-w-null", GetFullPathNameW(NULL, MAX_PATH, wbuf, NULL)));
    TRY("full-a-empty", value("full-a-empty", GetFullPathNameA("", MAX_PATH, abuf, NULL)));
    TRY("long-w-empty", value("long-w-empty", GetLongPathNameW(L"", wbuf, MAX_PATH)));

    module = (HMODULE)1;
    TRY("mod-handleex-empty", value("mod-handleex-empty", GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, L"", &module)));
    printf("mod-handleex-empty-out nonzero=%d\n", module != NULL);
    TRY("mod-load-empty", handle("mod-load-empty", LoadLibraryExW(L"", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32)));
    TRY("mod-load-empty-plain", handle("mod-load-empty-plain", LoadLibraryW(L"")));

    TRY("dir-create-empty", value("dir-create-empty", CreateDirectoryW(L"", NULL)));
    TRY("dir-remove-empty", value("dir-remove-empty", RemoveDirectoryW(L"")));
    TRY("dir-delete-empty", value("dir-delete-empty", DeleteFileW(L"")));
    TRY("dir-setcwd-empty", value("dir-setcwd-empty", SetCurrentDirectoryW(L"")));
    return 0;
}
