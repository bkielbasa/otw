// SHFileOperation with wildcards in the file name, and with a destination
// that is not there (#3004): the answer, fAnyOperationsAborted and what is
// on the disk afterwards.
//
//   cl /nologo /W3 /MT shfilewild3004.c shell32.lib user32.lib
#include <windows.h>
#include <shellapi.h>
#include <stdio.h>

static char root[MAX_PATH];

static void put(const char *name, const char *text)
{
    char path[MAX_PATH];
    DWORD n;
    HANDLE h;
    sprintf(path, "%s\\%s", root, name);
    h = CreateFileA(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(h, text, (DWORD)strlen(text), &n, NULL);
    CloseHandle(h);
}

static void folder(const char *name)
{
    char path[MAX_PATH];
    sprintf(path, "%s\\%s", root, name);
    CreateDirectoryA(path, NULL);
}

// Names in order; a file as NAME=its text, a folder as NAME\.
static void list(const char *under)
{
    char path[MAX_PATH], names[64][64];
    WIN32_FIND_DATAA f;
    HANDLE h;
    int n = 0, i, j;
    sprintf(path, "%s\\%s*", root, under);
    h = FindFirstFileA(path, &f);
    if (h == INVALID_HANDLE_VALUE) return;
    do {
        if (strcmp(f.cFileName, ".") && strcmp(f.cFileName, "..") && n < 64)
            sprintf(names[n++], "%c%s", f.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY ? 'd' : 'f', f.cFileName);
    } while (FindNextFileA(h, &f));
    FindClose(h);
    for (i = 0; i < n; i++)
        for (j = i + 1; j < n; j++)
            if (strcmp(names[i] + 1, names[j] + 1) > 0) {
                char t[64];
                strcpy(t, names[i]); strcpy(names[i], names[j]); strcpy(names[j], t);
            }
    for (i = 0; i < n; i++) {
        if (names[i][0] == 'd') {
            printf(" %s%s\\", under, names[i] + 1);
            sprintf(path, "%s%s\\", under, names[i] + 1);
            list(path);
        } else {
            char text[32] = "";
            DWORD got = 0;
            sprintf(path, "%s\\%s%s", root, under, names[i] + 1);
            h = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
            ReadFile(h, text, 31, &got, NULL);
            CloseHandle(h);
            text[got] = 0;
            printf(" %s%s=%s", under, names[i] + 1, text);
        }
    }
}

// `from` and `to`: names under the root, `|` between several.
static size_t paths(char *out, const char *names)
{
    size_t at = 0;
    char copy[256], *name;
    strcpy(copy, names);
    for (name = strtok(copy, "|"); name; name = strtok(NULL, "|"))
        at += sprintf(out + at, "%s\\%s", root, name) + 1;
    out[at] = 0;
    return at;
}

static void run(const char *what, UINT function, const char *from, const char *to, FILEOP_FLAGS more)
{
    static int number;
    char temp[MAX_PATH], f[2048], t[2048];
    SHFILEOPSTRUCTA op = { 0 };
    int answer;
    GetTempPathA(MAX_PATH, temp);
    sprintf(root, "%sw3004_%d", temp, number++);
    CreateDirectoryA(root, NULL);
    folder("src"); folder("src\\empty"); folder("src\\sub"); folder("dst");
    put("src\\a.txt", "A"); put("src\\b.dat", "B"); put("src\\noext", "N"); put("src\\sub\\c.txt", "C");
    put("dst\\a.txt", "old");
    paths(f, from);
    paths(t, to);
    op.wFunc = function;
    op.pFrom = f;
    op.pTo = *to ? t : NULL;
    op.fFlags = FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NOCONFIRMMKDIR | more;
    op.fAnyOperationsAborted = 7;
    answer = SHFileOperationA(&op);
    printf("%s %s > %s flags %x: %#x aborted %d;", what, from, *to ? to : "-", more, answer, op.fAnyOperationsAborted);
    list("");
    printf("\n");
}

int main(void)
{
    setvbuf(stdout, NULL, _IONBF, 0);
    run("copy", FO_COPY, "src\\*", "dst", 0);
    run("copy", FO_COPY, "src\\*", "new", 0);
    run("copy", FO_COPY, "src\\*.*", "new", 0);
    run("copy", FO_COPY, "src\\*", "new\\deep", 0);
    run("copy", FO_COPY, "src\\*", "dst", FOF_FILESONLY);
    run("copy", FO_COPY, "src\\*.txt", "dst", 0);
    run("copy", FO_COPY, "src\\*.txt", "new", 0);
    run("copy", FO_COPY, "src\\*.none", "dst", 0);
    run("copy", FO_COPY, "src\\*.none", "new", 0);
    run("copy", FO_COPY, "none\\*", "dst", 0);
    run("copy", FO_COPY, "src\\empty\\*", "dst", 0);
    run("copy", FO_COPY, "src\\?.txt", "dst", 0);
    run("copy", FO_COPY, "src\\*.", "dst", 0);
    run("copy", FO_COPY, "s*\\a.txt", "new", 0);
    run("copy", FO_COPY, "src\\b.dat", "new", 0);
    run("copy", FO_COPY, "src\\a.txt|src\\b.dat", "new", 0);
    run("copy", FO_COPY, "src\\*.dat|src\\*.txt", "dst", 0);
    run("copy", FO_COPY, "src", "new", 0);
    run("move", FO_MOVE, "src\\*", "dst", 0);
    run("move", FO_MOVE, "src\\*", "new", 0);
    run("move", FO_MOVE, "src\\*.txt", "new", 0);
    run("move", FO_MOVE, "src\\*.none", "dst", 0);
    run("move", FO_MOVE, "src\\*", "dst", FOF_FILESONLY);
    run("delete", FO_DELETE, "src\\*", "", 0);
    run("delete", FO_DELETE, "src\\*.*", "", 0);
    run("delete", FO_DELETE, "src\\*.txt", "", 0);
    run("delete", FO_DELETE, "src\\*.none", "", 0);
    run("delete", FO_DELETE, "none\\*", "", 0);
    run("delete", FO_DELETE, "src\\*", "", FOF_FILESONLY);
    run("rename", FO_RENAME, "src\\*.txt", "src\\z.txt", 0);
    run("rename", FO_RENAME, "src\\*", "dst", 0);
    return 0;
}
