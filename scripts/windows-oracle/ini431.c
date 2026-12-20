/* WritePrivateProfileSection with lines that have no '=' (IE5's setup
 * keeps its bind list so, #431): what the file holds afterwards and what
 * GetPrivateProfileSection and GetPrivateProfileString give back.
 * cl /nologo /W3 ini431.c
 */
#include <windows.h>
#include <stdio.h>

static void dump(const char *path)
{
    char buf[4096];
    DWORD n = 0, i;
    HANDLE f = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (f == INVALID_HANDLE_VALUE) {
        printf("file: none\n");
        return;
    }
    ReadFile(f, buf, sizeof buf, &n, NULL);
    CloseHandle(f);
    printf("file (%lu bytes):", n);
    for (i = 0; i < n; i++) {
        if (buf[i] == '\r') printf("\\r");
        else if (buf[i] == '\n') printf("\\n");
        else putchar(buf[i]);
    }
    printf("\n");
}

static void show_list(const char *what, const char *buf, DWORD n)
{
    DWORD i;
    printf("%s (%lu):", what, n);
    for (i = 0; i < n; i++) putchar(buf[i] ? buf[i] : '|');
    printf("\n");
}

int main(void)
{
    char path[MAX_PATH], buf[2048];
    DWORD n;
    GetTempPathA(MAX_PATH, path);
    lstrcatA(path, "ini431.inf");
    DeleteFileA(path);
    printf("write: %d\n", WritePrivateProfileSectionA("Files", "C:\\A\\ONE.DLL\0C:\\A\\TWO.DLL\0key=value\0 spaced = x \0bare only\0", path));
    dump(path);
    n = GetPrivateProfileSectionA("Files", buf, sizeof buf, path);
    show_list("section", buf, n);
    n = GetPrivateProfileStringA("Files", NULL, "", buf, sizeof buf, path);
    show_list("keys", buf, n);
    n = GetPrivateProfileStringA("Files", "C:\\A\\ONE.DLL", "dflt", buf, sizeof buf, path);
    printf("value of ONE: %lu [%s]\n", n, buf);
    /* Read back and written again with one more line, as the setup does. */
    n = GetPrivateProfileSectionA("Files", buf, sizeof buf, path);
    lstrcpyA(buf + n, "C:\\A\\THREE.DLL");
    buf[n + lstrlenA("C:\\A\\THREE.DLL") + 1] = 0;
    printf("rewrite: %d\n", WritePrivateProfileSectionA("Files", buf, path));
    dump(path);
    n = GetPrivateProfileSectionA("Files", buf, sizeof buf, path);
    show_list("section", buf, n);
    /* WritePrivateProfileString with an empty value. */
    WritePrivateProfileStringA("Other", "C:\\A\\FOUR.DLL", "", path);
    dump(path);
    DeleteFileA(path);
    return 0;
}
