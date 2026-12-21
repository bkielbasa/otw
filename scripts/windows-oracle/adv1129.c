/* Where ADVPACK's RunSetupCommand (INF, quiet) takes the files of a
 * CopyFiles list from (#1129): [SourceDisksNames]' path (fourth field),
 * [SourceDisksFiles]' subdirectory (second field), the .x86 / .amd64
 * decorated sections next to the plain ones, and a cabinet named in
 * [SourceDisksNames] when a loose copy of the file is there too.
 * Every file's text is where it was put, so the copy tells its source.
 * cl /nologo /W3 adv1129.c ; run without arguments (each case runs in a
 * child process that is killed after 30 s, in case of a disk prompt).
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>

typedef HRESULT(WINAPI *RunSetup)(HWND, LPCSTR, LPCSTR, LPCSTR, LPCSTR, HANDLE *, DWORD, LPVOID);

static char src[MAX_PATH];

static const char *files[] = { "a", "a2", "b", "b2", "c", "c2", "i", "h", "d", "d2", "e", "e2", "f", "g", "j", "k", NULL };

static const char inf_text[] =
    "[Version]\r\nSignature=\"$CHICAGO$\"\r\n"
    "[DestinationDirs]\r\nDefaultDestDir=24,otw1129out\r\n"
    "[SourceDisksNames]\r\n"
    "1=\"Disk1\",,,sub1\r\n"
    "2=\"Disk2\",,,\r\n"
    "3=\"Disk3\",,,plain\r\n"
    "4=\"Disk4\",cab4.cab,0\r\n"
    "5=\"Disk5\",cab5.cab,0,cabdir\r\n"
    "6=\"Disk6\",,,d6\r\n"
    "7=\"Disk7\",,,d7\r\n"
    "8=\"Disk8\",,,d8\r\n"
    "9=\"Disk9\",,,only9\r\n"
    "10=\"Disk10\",,,\\abs10\r\n"
    "[SourceDisksNames.x86]\r\n3=\"Disk3\",,,x86dir\r\n"
    "[SourceDisksNames.amd64]\r\n3=\"Disk3\",,,amd64dir\r\n"
    "[SourceDisksFiles]\r\n"
    "a.txt=1\r\na2.txt=1\r\nb.txt=2,subb\r\nb2.txt=2,subb\r\nc.txt=3\r\nc2.txt=6\r\ni.txt=9\r\nh.txt=1,subh\r\n"
    "d.txt=4\r\nd2.txt=4\r\ne.txt=5\r\ne2.txt=5\r\nf.txt=5,fsub\r\ng.txt=5,gsub\r\nk.txt=10\r\n"
    "[SourceDisksFiles.x86]\r\nc2.txt=7\r\n"
    "[SourceDisksFiles.amd64]\r\nc2.txt=8\r\n";

/* Loose files: relative path, text. */
static const char *loose[][2] = {
    { "a.txt", "root" }, { "sub1\\a.txt", "sub1" },
    { "a2.txt", "root" },
    { "b.txt", "root" }, { "subb\\b.txt", "subb" },
    { "b2.txt", "root" },
    { "c.txt", "root" }, { "plain\\c.txt", "plain" }, { "x86dir\\c.txt", "x86dir" }, { "amd64dir\\c.txt", "amd64dir" },
    { "c2.txt", "root" }, { "d6\\c2.txt", "d6" }, { "d7\\c2.txt", "d7" }, { "d8\\c2.txt", "d8" },
    { "i.txt", "root" }, { "only9\\i.txt", "only9" },
    { "h.txt", "root" }, { "sub1\\h.txt", "sub1" }, { "subh\\h.txt", "subh" }, { "sub1\\subh\\h.txt", "sub1\\subh" },
    { "d.txt", "root" },
    { "cabdir\\e2.txt", "cabdir" }, { "e2.txt", "root" },
    { "cabdir\\fsub\\f.txt", "cabdir\\fsub" }, { "fsub\\f.txt", "fsub" },
    { "j.txt", "root" },
    { "k.txt", "root" }, { "abs10\\k.txt", "abs10" },
    { NULL, NULL }
};

static void put(const char *dir, const char *rel, const char *text)
{
    char path[MAX_PATH], *p;
    FILE *f;
    sprintf(path, "%s\\%s", dir, rel);
    for (p = path + 3; *p; p++)
        if (*p == '\\') {
            *p = 0;
            CreateDirectoryA(path, NULL);
            *p = '\\';
        }
    f = fopen(path, "wb");
    fputs(text, f);
    fclose(f);
}

static void cab(const char *name, const char *subdir, const char **names)
{
    char stage[MAX_PATH], ddf[MAX_PATH], cmd[2 * MAX_PATH], rel[64];
    FILE *f;
    int i;
    sprintf(stage, "%s\\..\\stage_%s", src, name);
    sprintf(ddf, "%s\\..\\%s.ddf", src, name);
    f = fopen(ddf, "wb");
    fprintf(f, ".Set CabinetNameTemplate=%s\r\n.Set DiskDirectoryTemplate=%s%s%s\r\n.Set Cabinet=on\r\n.Set Compress=on\r\n"
               ".Set RptFileName=nul\r\n.Set InfFileName=nul\r\n", name, src, *subdir ? "\\" : "", subdir);
    for (i = 0; names[i]; i++) {
        sprintf(rel, "%s", names[i]);
        put(stage, rel, name);
        fprintf(f, "\"%s\\%s\"\r\n", stage, names[i]);
    }
    fclose(f);
    sprintf(cmd, "makecab /F \"%s\" > nul", ddf);
    system(cmd);
}

static int child(const char *file, DWORD flags)
{
    char inf[MAX_PATH], section[64];
    HANDLE exe = NULL;
    RunSetup run = (RunSetup)GetProcAddress(LoadLibraryA("advpack.dll"), "RunSetupCommandA");
    HRESULT hr;
    sprintf(inf, "%s\\adv1129.inf", src);
    sprintf(section, "Inst_%s", file);
    hr = run(NULL, inf, section, src, "adv1129", &exe, flags, NULL);
    printf("hr=0x%lx", hr);
    return 0;
}

int main(int argc, char **argv)
{
    static const DWORD flag_list[] = { 0x20d, 0x5 };
    static const char *cab4[] = { "d.txt", "d2.txt", NULL };
    static const char *cab5[] = { "e.txt", "e2.txt", "f.txt", "g.txt", NULL };
    char exe[MAX_PATH], cmd[2 * MAX_PATH], out[MAX_PATH], buf[128];
    int i, f, k;
    FILE *inf;
    GetTempPathA(MAX_PATH, src);
    lstrcatA(src, "otw1129\\src");
    if (argc == 3)
        return child(argv[1], strtoul(argv[2], NULL, 16));
    printf("pointer size %d\n", (int)sizeof(void *));
    sprintf(cmd, "rmdir /s /q \"%s\\..\" 2> nul", src);
    system(cmd);
    for (k = 0; loose[k][0]; k++)
        put(src, loose[k][0], loose[k][1]);
    put("C:", "abs10\\k.txt", "C:\\abs10");
    cab("cab4.cab", "", cab4);
    cab("cab5.cab", "cabdir", cab5);
    sprintf(out, "%s\\adv1129.inf", src);
    inf = fopen(out, "wb");
    fputs(inf_text, inf);
    for (i = 0; files[i]; i++)
        fprintf(inf, "[Inst_%s]\r\nCopyFiles=Files_%s\r\n[Files_%s]\r\n%s.txt\r\n", files[i], files[i], files[i], files[i]);
    fclose(inf);
    GetModuleFileNameA(NULL, exe, MAX_PATH);
    for (f = 0; f < 2; f++)
        for (i = 0; files[i]; i++) {
            STARTUPINFOA si = { sizeof si };
            PROCESS_INFORMATION pi;
            HANDLE rd, wr;
            SECURITY_ATTRIBUTES sa = { sizeof sa, NULL, TRUE };
            DWORD got = 0, wait;
            FILE *copy;
            system("rmdir /s /q C:\\otw1129out 2> nul");
            CreatePipe(&rd, &wr, &sa, 0);
            SetHandleInformation(rd, HANDLE_FLAG_INHERIT, 0);
            si.dwFlags = STARTF_USESTDHANDLES;
            si.hStdOutput = wr;
            si.hStdError = wr;
            sprintf(cmd, "\"%s\" %s %lx", exe, files[i], flag_list[f]);
            printf("flags %#lx %s.txt: ", flag_list[f], files[i]);
            if (!CreateProcessA(NULL, cmd, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
                printf("no child %lu\n", GetLastError());
                continue;
            }
            CloseHandle(wr);
            wait = WaitForSingleObject(pi.hProcess, 30000);
            if (wait != WAIT_OBJECT_0) {
                TerminateProcess(pi.hProcess, 1);
                printf("timeout ");
            }
            memset(buf, 0, sizeof buf);
            ReadFile(rd, buf, sizeof buf - 1, &got, NULL);
            CloseHandle(rd);
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            sprintf(out, "C:\\otw1129out\\%s.txt", files[i]);
            printf("%s copied=", buf);
            copy = fopen(out, "rb");
            if (copy) {
                memset(buf, 0, sizeof buf);
                fread(buf, 1, sizeof buf - 1, copy);
                fclose(copy);
                printf("[%s]\n", buf);
            } else
                printf("missing\n");
        }
    return 0;
}
