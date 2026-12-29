/* ff2288.c: whether Firefox on Windows opens its File menu each time Alt+F
 * is typed, in one burst or with time between the keys (#2288).
 *
 *   ff2288 FIREFOX.EXE PROFILE_DIR SHOT_DIR URL...
 *
 * Starts `FIREFOX.EXE -no-remote -profile PROFILE_DIR URL...`, waits for
 * its window, clicks the page (so that it has the focus) and types Alt
 * down, F down, F up, Alt up with SendInput: `gap -1` all four in one
 * call, else one call each with `gap` ms between them. `cpu one` holds
 * every firefox.exe on one processor, with a thread of this program that
 * never waits on the same one: a slow computer. After each try, 1.5 s
 * (4 s with `cpu one`) later:
 *
 *   try CPU GAP N menu M top T fg F
 *
 * M: Firefox's visible popup windows (1: the menu is open); T: the pixels
 * of the window's top 130 rows that differ from before the keys (the menu
 * bar shown moves the tabs down); F: whether Firefox's window is the
 * foreground one. Then Esc twice. `sum` lines count the open menus. The
 * window of each failed try, and of the first try, is written to SHOT_DIR
 * (BMP, not kept).
 */
#include <windows.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <stdlib.h>

static HWND top;
static DWORD browser;
static int popups;
static volatile LONG hog_on;

static BOOL CALLBACK find_top(HWND w, LPARAM l) {
    char name[64];
    RECT r;
    (void)l;
    GetClassNameA(w, name, sizeof name);
    GetWindowRect(w, &r);
    if (IsWindowVisible(w) && !GetWindow(w, GW_OWNER) && strcmp(name, "MozillaWindowClass") == 0 && r.right - r.left > 300 && r.bottom - r.top > 200) {
        top = w;
        return FALSE;
    }
    return TRUE;
}

static BOOL CALLBACK count_popup(HWND w, LPARAM l) {
    char name[64];
    DWORD pid = 0;
    RECT r;
    GetWindowThreadProcessId(w, &pid);
    if (pid != browser || w == top || !IsWindowVisible(w)) {
        return TRUE;
    }
    GetClassNameA(w, name, sizeof name);
    GetWindowRect(w, &r);
    if (r.right - r.left > 40 && r.bottom - r.top > 40) {
        popups++;
        if (l) {
            printf("popup class=%s style=%08lx %ldx%ld\n", name, (unsigned long)GetWindowLongA(w, GWL_STYLE), r.right - r.left, r.bottom - r.top);
        }
    }
    return TRUE;
}

static int menus(int say) {
    popups = 0;
    EnumWindows(count_popup, say);
    return popups;
}

/* The screen where Firefox's window is, 32 bits a pixel, top row first. */
static DWORD *shot(int *w, int *h) {
    RECT r;
    BITMAPINFO bi = {0};
    DWORD *bits, *copy;
    HDC screen = GetDC(NULL), mem = CreateCompatibleDC(screen);
    HBITMAP bmp;
    GetWindowRect(top, &r);
    *w = r.right - r.left;
    *h = r.bottom - r.top;
    bi.bmiHeader.biSize = sizeof bi.bmiHeader;
    bi.bmiHeader.biWidth = *w;
    bi.bmiHeader.biHeight = -*h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, (void **)&bits, NULL, 0);
    SelectObject(mem, bmp);
    BitBlt(mem, 0, 0, *w, *h, screen, r.left, r.top, SRCCOPY);
    GdiFlush();
    copy = malloc((size_t)*w * *h * 4);
    memcpy(copy, bits, (size_t)*w * *h * 4);
    DeleteDC(mem);
    DeleteObject(bmp);
    ReleaseDC(NULL, screen);
    return copy;
}

static void save(const char *path, const DWORD *bits, int w, int h) {
    BITMAPFILEHEADER fh = {0};
    BITMAPINFOHEADER ih = {0};
    FILE *f = fopen(path, "wb");
    if (!f) {
        return;
    }
    fh.bfType = 0x4D42;
    fh.bfOffBits = sizeof fh + sizeof ih;
    fh.bfSize = fh.bfOffBits + w * h * 4;
    ih.biSize = sizeof ih;
    ih.biWidth = w;
    ih.biHeight = -h;
    ih.biPlanes = 1;
    ih.biBitCount = 32;
    fwrite(&fh, sizeof fh, 1, f);
    fwrite(&ih, sizeof ih, 1, f);
    fwrite(bits, 4, (size_t)w * h, f);
    fclose(f);
}

static void key(INPUT *in, WORD vk, BOOL up) {
    ZeroMemory(in, sizeof *in);
    in->type = INPUT_KEYBOARD;
    in->ki.wVk = vk;
    in->ki.wScan = (WORD)MapVirtualKeyA(vk, 0);
    in->ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
}

static void type_alt_f(int gap) {
    INPUT in[4];
    int i;
    key(&in[0], VK_MENU, FALSE);
    key(&in[1], 'F', FALSE);
    key(&in[2], 'F', TRUE);
    key(&in[3], VK_MENU, TRUE);
    if (gap < 0) {
        SendInput(4, in, sizeof *in);
        return;
    }
    for (i = 0; i < 4; i++) {
        SendInput(1, &in[i], sizeof *in);
        if (i < 3) {
            Sleep(gap);
        }
    }
}

static void esc(void) {
    INPUT in[2];
    key(&in[0], VK_ESCAPE, FALSE);
    key(&in[1], VK_ESCAPE, TRUE);
    SendInput(2, in, sizeof *in);
}

static void click(void) {
    RECT r;
    INPUT in[3];
    ZeroMemory(in, sizeof in);
    GetWindowRect(top, &r);
    in[0].type = in[1].type = in[2].type = INPUT_MOUSE;
    in[0].mi.dx = (r.left + r.right) / 2 * 65535 / GetSystemMetrics(SM_CXSCREEN);
    in[0].mi.dy = (r.top + r.bottom * 3) / 4 * 65535 / GetSystemMetrics(SM_CYSCREEN);
    in[0].mi.dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    in[1].mi.dwFlags = MOUSEEVENTF_LEFTDOWN;
    in[2].mi.dwFlags = MOUSEEVENTF_LEFTUP;
    SendInput(3, in, sizeof *in);
}

static DWORD WINAPI hog(LPVOID p) {
    (void)p;
    SetThreadAffinityMask(GetCurrentThread(), 1);
    for (;;) {
        if (!hog_on) {
            Sleep(20);
        }
    }
}

/* Every firefox.exe on the processors of `mask`. */
static void hold(DWORD_PTR mask) {
    PROCESSENTRY32 e = {sizeof e};
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    BOOL more = Process32First(snap, &e);
    for (; more; more = Process32Next(snap, &e)) {
        if (_stricmp(e.szExeFile, "firefox.exe") == 0) {
            HANDLE p = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION, FALSE, e.th32ProcessID);
            if (p) {
                SetProcessAffinityMask(p, mask);
                CloseHandle(p);
            }
        }
    }
    CloseHandle(snap);
}

static void round_of(const char *cpu, int gap, int tries, const char *dir) {
    int n, open = 0, wait = strcmp(cpu, "one") == 0 ? 4000 : 1500;
    static int first = 1;
    for (n = 1; n <= tries; n++) {
        int w, h, w2, h2, x, y, diff = 0, m, fg = GetForegroundWindow() == top, before = menus(0);
        DWORD *a = shot(&w, &h), *b;
        type_alt_f(gap);
        Sleep(wait);
        m = menus(first) - before;
        b = shot(&w2, &h2);
        for (y = 0; w == w2 && h == h2 && y < 130 && y < h; y++) {
            for (x = 0; x < w; x++) {
                diff += (a[y * w + x] ^ b[y * w + x]) << 8 != 0;
            }
        }
        printf("try %s %d %d menu %d top %d fg %d\n", cpu, gap, n, m, diff, fg);
        if (m != 1 || first) {
            char path[MAX_PATH];
            sprintf(path, "%s\\%s_%d_%d.bmp", dir, cpu, gap, n);
            save(path, b, w2, h2);
        }
        first = 0;
        open += m == 1;
        free(a);
        free(b);
        esc();
        Sleep(wait / 3);
        esc();
        Sleep(wait / 2);
        fflush(stdout);
    }
    printf("sum %s %d: %d of %d\n", cpu, gap, open, tries);
}

int main(int argc, char **argv) {
    static const int gaps[] = {-1, 0, 5, 20, 50, 95, 200, 1000};
    char line[4096];
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    SYSTEM_INFO sys;
    int i;
    if (argc < 5) {
        return 2;
    }
    SetProcessDPIAware();
    SetEnvironmentVariableA("MOZ_CRASHREPORTER_DISABLE", "1");
    sprintf(line, "\"%s\" -no-remote -profile \"%s\"", argv[1], argv[2]);
    for (i = 4; i < argc; i++) {
        strcat(line, " ");
        strcat(line, argv[i]);
    }
    if (!CreateProcessA(NULL, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
        printf("CreateProcess: %lu\n", GetLastError());
        return 1;
    }
    for (i = 0; i < 120 && !top; i++) {
        Sleep(500);
        EnumWindows(find_top, 0);
    }
    if (!top) {
        printf("no window\n");
        return 1;
    }
    GetWindowThreadProcessId(top, &browser);
    Sleep(30000);
    SetForegroundWindow(top);
    click();
    Sleep(2000);
    GetSystemInfo(&sys);
    printf("processors %lu, foreground %d\n", sys.dwNumberOfProcessors, GetForegroundWindow() == top);
    for (i = 0; i < (int)(sizeof gaps / sizeof *gaps); i++) {
        round_of("all", gaps[i], i == 0 ? 30 : 10, argv[3]);
    }
    CreateThread(NULL, 0, hog, NULL, 0, NULL);
    hold(1);
    hog_on = 1;
    for (i = 0; i < (int)(sizeof gaps / sizeof *gaps); i++) {
        round_of("one", gaps[i], i == 0 ? 30 : 8, argv[3]);
    }
    hog_on = 0;
    PostMessageA(top, WM_CLOSE, 0, 0);
    Sleep(3000);
    return 0;
}
