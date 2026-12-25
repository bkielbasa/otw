/* What Windows answers for small functions a conformance run found OTW
 * lacking or answering differently (#2229): SHLWAPI's character and
 * substring searches, the C runtimes' _memicmp, _makepath, _getmbcp and
 * _get_heap_handle (msvcrt.dll and ucrtbase.dll), ntdll's image header
 * helpers and RtlLengthRequiredSid, user32's InternalGetWindowText and
 * GetWindowInfo, gdi32's brush origin, character extra and ICM mode,
 * oleaut32's SystemTimeToVariantTime and VariantTimeToSystemTime, and
 * kernel32's SetThreadIdealProcessor and _hwrite.
 *
 * Each line is `section name case: values`; pointers are printed only as
 * offsets from the string or image they point into ("null" for NULL).
 *
 * cl /nologo /W3 /MT conf2229.c   (x64 and x86)
 */
#define _CRT_SECURE_NO_WARNINGS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <oleauto.h>
#include <stdio.h>
#include <string.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "oleaut32.lib")

static HMODULE shlwapi, ntdll;

static void off(const char *what, const void *base, const void *p, size_t unit)
{
    if (!p)
        printf("%s: null\n", what);
    else
        printf("%s: %d\n", what, (int)(((const char *)p - (const char *)base) / (ptrdiff_t)unit));
}

/* ── SHLWAPI's searches ─────────────────────────────────────────────── */

typedef char *(WINAPI *ChrA)(const char *, WORD);
typedef WCHAR *(WINAPI *ChrW)(const WCHAR *, WCHAR);
typedef char *(WINAPI *RChrA)(const char *, const char *, WORD);
typedef WCHAR *(WINAPI *RChrW)(const WCHAR *, const WCHAR *, WCHAR);
typedef char *(WINAPI *StrA)(const char *, const char *);
typedef WCHAR *(WINAPI *StrW)(const WCHAR *, const WCHAR *);
typedef char *(WINAPI *RStrA)(const char *, const char *, const char *);
typedef WCHAR *(WINAPI *RStrW)(const WCHAR *, const WCHAR *, const WCHAR *);
typedef WCHAR *(WINAPI *ChrNW)(const WCHAR *, WCHAR, UINT);

#define GET(type, name) type p##name = (type)GetProcAddress(shlwapi, #name)

static void find(void)
{
    static const char s[] = "Hello, World \xE9t\xC9";
    static const WCHAR w[] = L"Hello, World \x00E9t\x00C9";
    char line[64];
    GET(ChrA, StrChrA); GET(ChrA, StrChrIA); GET(ChrW, StrChrW); GET(ChrW, StrChrIW);
    GET(RChrA, StrRChrA); GET(RChrA, StrRChrIA); GET(RChrW, StrRChrW); GET(RChrW, StrRChrIW);
    GET(StrA, StrStrA); GET(StrA, StrStrIA); GET(StrW, StrStrW); GET(StrW, StrStrIW);
    GET(RStrA, StrRStrIA); GET(RStrW, StrRStrIW); GET(StrA, StrPBrkA); GET(StrW, StrPBrkW);
    GET(ChrNW, StrChrNW); GET(ChrNW, StrChrNIW);
    static const WORD chars[] = {'o', 'O', 'W', 'w', 0, 0xE9, 0xC9, 'z'};
    for (int i = 0; i < 8; i++) {
        WORD c = chars[i];
        sprintf(line, "find StrChrA %#x", c); off(line, s, pStrChrA(s, c), 1);
        sprintf(line, "find StrChrIA %#x", c); off(line, s, pStrChrIA(s, c), 1);
        sprintf(line, "find StrChrW %#x", c); off(line, w, pStrChrW(w, c), 2);
        sprintf(line, "find StrChrIW %#x", c); off(line, w, pStrChrIW(w, c), 2);
        sprintf(line, "find StrRChrA %#x", c); off(line, s, pStrRChrA(s, NULL, c), 1);
        sprintf(line, "find StrRChrIA %#x", c); off(line, s, pStrRChrIA(s, NULL, c), 1);
        sprintf(line, "find StrRChrW %#x", c); off(line, w, pStrRChrW(w, NULL, c), 2);
        sprintf(line, "find StrRChrIW %#x", c); off(line, w, pStrRChrIW(w, NULL, c), 2);
    }
    off("find StrChrA null", s, pStrChrA(NULL, 'o'), 1);
    off("find StrChrIA null", s, pStrChrIA(NULL, 'o'), 1);
    off("find StrRChrA null", s, pStrRChrA(NULL, NULL, 'o'), 1);
    off("find StrRChrIW null", w, pStrRChrIW(NULL, NULL, L'o'), 2);
    /* An end: is the character at it part of the search? */
    off("find StrRChrA end=8 o", s, pStrRChrA(s, s + 8, 'o'), 1);
    off("find StrRChrA end=4 o", s, pStrRChrA(s, s + 4, 'o'), 1);
    off("find StrRChrA end=5 o", s, pStrRChrA(s, s + 5, 'o'), 1);
    off("find StrRChrA end=0 H", s, pStrRChrA(s, s, 'H'), 1);
    off("find StrRChrW end=5 o", w, pStrRChrW(w, w + 5, L'o'), 2);
    off("find StrRChrIA end=5 O", s, pStrRChrIA(s, s + 5, 'O'), 1);
    off("find StrRChrIW end=5 O", w, pStrRChrIW(w, w + 5, L'O'), 2);
    /* (An end past the terminator never returns: run 51830405580 hung
     * there, x86 on Server 2025 and 2022, until the job was cancelled.) */
    static const char *subs[] = {"World", "world", "o", "", "xyz", "\xC9t"};
    static const WCHAR *wsubs[] = {L"World", L"world", L"o", L"", L"xyz", L"\x00C9t"};
    for (int i = 0; i < 6; i++) {
        sprintf(line, "find StrStrA %d", i); off(line, s, pStrStrA(s, subs[i]), 1);
        sprintf(line, "find StrStrIA %d", i); off(line, s, pStrStrIA(s, subs[i]), 1);
        sprintf(line, "find StrStrW %d", i); off(line, w, pStrStrW(w, wsubs[i]), 2);
        sprintf(line, "find StrStrIW %d", i); off(line, w, pStrStrIW(w, wsubs[i]), 2);
        sprintf(line, "find StrRStrIA %d", i); off(line, s, pStrRStrIA(s, NULL, subs[i]), 1);
        sprintf(line, "find StrRStrIW %d", i); off(line, w, pStrRStrIW(w, NULL, wsubs[i]), 2);
        sprintf(line, "find StrRStrIA end=9 %d", i); off(line, s, pStrRStrIA(s, s + 9, subs[i]), 1);
        sprintf(line, "find StrRStrIW end=9 %d", i); off(line, w, pStrRStrIW(w, w + 9, wsubs[i]), 2);
        sprintf(line, "find StrPBrkA %d", i); off(line, s, pStrPBrkA(s, subs[i]), 1);
        sprintf(line, "find StrPBrkW %d", i); off(line, w, pStrPBrkW(w, wsubs[i]), 2);
    }
    off("find StrStrA null1", s, pStrStrA(NULL, "o"), 1);
    off("find StrStrA null2", s, pStrStrA(s, NULL), 1);
    off("find StrRStrIA null2", s, pStrRStrIA(s, NULL, NULL), 1);
    off("find StrRStrIA end=0 H", s, pStrRStrIA(s, s, "H"), 1);
    off("find StrPBrkA null2", s, pStrPBrkA(s, NULL), 1);
    static const UINT counts[] = {0, 4, 5, 13, 17, 30};
    for (int i = 0; i < 6; i++) {
        sprintf(line, "find StrChrNW o %u", counts[i]); off(line, w, pStrChrNW(w, L'o', counts[i]), 2);
        sprintf(line, "find StrChrNIW O %u", counts[i]); off(line, w, pStrChrNIW(w, L'O', counts[i]), 2);
        sprintf(line, "find StrChrNW 0 %u", counts[i]); off(line, w, pStrChrNW(w, 0, counts[i]), 2);
    }
    off("find StrChrNW null", w, pStrChrNW(NULL, L'o', 5), 2);
}

/* ── The C runtimes ─────────────────────────────────────────────────── */

typedef int(__cdecl *Memicmp)(const void *, const void *, size_t);
typedef void(__cdecl *Makepath)(char *, const char *, const char *, const char *, const char *);
typedef void(__cdecl *WMakepath)(WCHAR *, const WCHAR *, const WCHAR *, const WCHAR *, const WCHAR *);
typedef int(__cdecl *Getmbcp)(void);
typedef intptr_t(__cdecl *HeapHandle)(void);

static void crt(const char *dll)
{
    HMODULE crt = LoadLibraryA(dll);
    Memicmp memicmp_ = (Memicmp)GetProcAddress(crt, "_memicmp");
    Makepath makepath_ = (Makepath)GetProcAddress(crt, "_makepath");
    WMakepath wmakepath_ = (WMakepath)GetProcAddress(crt, "_wmakepath");
    Getmbcp getmbcp_ = (Getmbcp)GetProcAddress(crt, "_getmbcp");
    HeapHandle heap_ = (HeapHandle)GetProcAddress(crt, "_get_heap_handle");
    static const char *pairs[][2] = {{"ABCdef", "abcDEF"}, {"abc", "abd"}, {"abd", "abc"}, {"a[", "A{"},
                                     {"A_", "aa"}, {"\xC9", "\xE9"}, {"ab\0x", "AB\0y"}, {"Zz", "zZ"}};
    for (int i = 0; i < 8; i++) {
        size_t n = i == 6 ? 4 : strlen(pairs[i][0]);
        printf("crt %s _memicmp %d: %d\n", dll, i, memicmp_(pairs[i][0], pairs[i][1], n));
    }
    printf("crt %s _memicmp count0: %d\n", dll, memicmp_("a", "b", 0));
    static const char *parts[][4] = {
        {"c", "\\tmp", "file", "txt"}, {"c:", "tmp\\", "file", ".txt"}, {NULL, NULL, "f", NULL},
        {"", "dir", "", "ext"}, {"cd", "/a/b/", "n", "e"}, {"c", "dir/", "n.x", "e"}, {NULL, "\\", NULL, ".."},
        {"z", NULL, NULL, NULL}, {NULL, "dir", "name", ""},
    };
    for (int i = 0; i < 9; i++) {
        char out[MAX_PATH];
        WCHAR wout[MAX_PATH], wp[4][16];
        const WCHAR *wargs[4];
        memset(out, '#', sizeof out);
        makepath_(out, parts[i][0], parts[i][1], parts[i][2], parts[i][3]);
        printf("crt %s _makepath %d: \"%s\"\n", dll, i, out);
        for (int k = 0; k < 4; k++) {
            wargs[k] = NULL;
            if (parts[i][k]) {
                MultiByteToWideChar(CP_ACP, 0, parts[i][k], -1, wp[k], 16);
                wargs[k] = wp[k];
            }
        }
        wmakepath_(wout, wargs[0], wargs[1], wargs[2], wargs[3]);
        printf("crt %s _wmakepath %d: \"%ls\"\n", dll, i, wout);
    }
    printf("crt %s _getmbcp: %d\n", dll, getmbcp_());
    printf("crt %s _get_heap_handle: %s\n", dll,
           !heap_ ? "missing" : heap_() == (intptr_t)GetProcessHeap() ? "process heap" : heap_() ? "other" : "null");
}

/* ── ntdll ─────────────────────────────────────────────────────────── */

typedef PIMAGE_NT_HEADERS(NTAPI *ImageNtHeader)(void *);
typedef void *(NTAPI *DirectoryEntry)(void *, BOOLEAN, USHORT, ULONG *);
typedef ULONG(NTAPI *LengthRequiredSid)(ULONG);

static void rtl(void)
{
    ImageNtHeader header = (ImageNtHeader)GetProcAddress(ntdll, "RtlImageNtHeader");
    DirectoryEntry entry = (DirectoryEntry)GetProcAddress(ntdll, "RtlImageDirectoryEntryToData");
    LengthRequiredSid length = (LengthRequiredSid)GetProcAddress(ntdll, "RtlLengthRequiredSid");
    BYTE *base = (BYTE *)GetModuleHandleA(NULL);
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)base;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + dos->e_lfanew);
    off("rtl RtlImageNtHeader exe", base, header(base), 1);
    printf("rtl e_lfanew: %ld\n", dos->e_lfanew);
    off("rtl RtlImageNtHeader null", base, header(NULL), 1);
    {
        static BYTE junk[512];
        off("rtl RtlImageNtHeader zeros", junk, header(junk), 1);
        memcpy(junk, base, sizeof junk);
        ((IMAGE_DOS_HEADER *)junk)->e_lfanew = 0x40;
        memset(junk + 0x40, 0, 4);
        off("rtl RtlImageNtHeader no-pe-signature", junk, header(junk), 1);
        memcpy(junk, base, sizeof junk);
        junk[0] = 'X';
        off("rtl RtlImageNtHeader no-mz", junk, header(junk), 1);
    }
    /* Mapped as an image: the RVA; as a file: the section's raw data. */
    static const USHORT dirs[] = {IMAGE_DIRECTORY_ENTRY_IMPORT, IMAGE_DIRECTORY_ENTRY_EXPORT,
                                  IMAGE_DIRECTORY_ENTRY_RESOURCE, IMAGE_DIRECTORY_ENTRY_BASERELOC, 15, 16, 200};
    for (int i = 0; i < 7; i++) {
        USHORT d = dirs[i];
        ULONG size = 0xDEAD;
        void *p = entry(base, TRUE, d, &size);
        DWORD rva = d < IMAGE_NUMBEROF_DIRECTORY_ENTRIES ? nt->OptionalHeader.DataDirectory[d].VirtualAddress : 0;
        DWORD want = d < IMAGE_NUMBEROF_DIRECTORY_ENTRIES ? nt->OptionalHeader.DataDirectory[d].Size : 0;
        printf("rtl RtlImageDirectoryEntryToData image %u: %s size=%s\n", d,
               !p ? "null" : (BYTE *)p - base == (ptrdiff_t)rva ? "rva" : "other",
               size == 0xDEAD ? "untouched" : size == want ? "dir" : size == 0 ? "0" : "other");
        size = 0xDEAD;
        p = entry(base, FALSE, d, &size);
        const char *as = "null";
        if (p) {
            IMAGE_SECTION_HEADER *sec = IMAGE_FIRST_SECTION(nt);
            as = "other";
            if ((BYTE *)p - base == (ptrdiff_t)rva)
                as = "rva";
            for (int k = 0; k < nt->FileHeader.NumberOfSections; k++)
                if (rva >= sec[k].VirtualAddress && rva < sec[k].VirtualAddress + sec[k].Misc.VirtualSize &&
                    (BYTE *)p - base == (ptrdiff_t)(rva - sec[k].VirtualAddress + sec[k].PointerToRawData))
                    as = "raw";
        }
        printf("rtl RtlImageDirectoryEntryToData file %u: %s size=%s\n", d, as,
               size == 0xDEAD ? "untouched" : size == want ? "dir" : size == 0 ? "0" : "other");
    }
    {
        ULONG size = 0xDEAD;
        void *p = entry(NULL, TRUE, IMAGE_DIRECTORY_ENTRY_IMPORT, &size);
        printf("rtl RtlImageDirectoryEntryToData null: %s size=%s\n", p ? "other" : "null",
               size == 0xDEAD ? "untouched" : size == 0 ? "0" : "other");
        /* A loaded DLL's handle with its low bit set (LoadLibraryEx as data). */
        HMODULE k32 = GetModuleHandleA("kernel32.dll");
        size = 0xDEAD;
        p = entry((BYTE *)k32 + 1, TRUE, IMAGE_DIRECTORY_ENTRY_EXPORT, &size);
        IMAGE_NT_HEADERS *knt = (IMAGE_NT_HEADERS *)((BYTE *)k32 + ((IMAGE_DOS_HEADER *)k32)->e_lfanew);
        DWORD krva = knt->OptionalHeader.DataDirectory[0].VirtualAddress;
        printf("rtl RtlImageDirectoryEntryToData lowbit: %s\n",
               !p ? "null" : (BYTE *)p - (BYTE *)k32 == (ptrdiff_t)krva ? "rva" : "other");
    }
    static const ULONG subs[] = {0, 1, 2, 5, 15, 16, 255, 256};
    for (int i = 0; i < 8; i++)
        printf("rtl RtlLengthRequiredSid %lu: %lu\n", subs[i], length(subs[i]));
}

/* ── user32 ────────────────────────────────────────────────────────── */

typedef int(WINAPI *InternalText)(HWND, WCHAR *, int);

static LRESULT CALLBACK proc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp)
{
    /* WM_GETTEXT answered with something else: InternalGetWindowText does
     * not send it. */
    if (msg == WM_GETTEXT && wp > 6) {
        lstrcpyW((WCHAR *)lp, L"by msg");
        return 6;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

static void user(void)
{
    InternalText internal = (InternalText)GetProcAddress(GetModuleHandleA("user32.dll"), "InternalGetWindowText");
    WNDCLASSW wc = {0};
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"conf2229";
    ATOM atom = RegisterClassW(&wc);
    HWND hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, L"conf2229", L"Probe title", WS_OVERLAPPEDWINDOW, 100, 100, 300, 200,
                                NULL, NULL, wc.hInstance, NULL);
    HWND child = CreateWindowExW(WS_EX_CLIENTEDGE, L"conf2229", L"", WS_CHILD | WS_BORDER, 5, 6, 50, 40, hwnd, NULL,
                                 wc.hInstance, NULL);
    static const int sizes[] = {0, 1, 5, 11, 12, 100};
    for (int i = 0; i < 6; i++) {
        WCHAR buf[128];
        for (int k = 0; k < 128; k++)
            buf[k] = L'#';
        SetLastError(0xBEEF);
        int n = internal(hwnd, buf, sizes[i]);
        DWORD error = GetLastError();
        printf("user InternalGetWindowText %d: ret=%d error=%lu out=\"", sizes[i], n, error);
        for (int k = 0; k < 13; k++)
            putchar(buf[k] ? (char)buf[k] : '0');
        printf("\"\n");
    }
    {
        WCHAR buf[32];
        int n = GetWindowTextW(hwnd, buf, 32);
        printf("user GetWindowTextW: ret=%d out=\"%ls\"\n", n, buf);
        SetLastError(0xBEEF);
        n = internal(NULL, buf, 32);
        printf("user InternalGetWindowText null: ret=%d error=%lu\n", n, GetLastError());
        SetLastError(0xBEEF);
        n = internal(child, buf, 32);
        printf("user InternalGetWindowText empty: ret=%d error=%lu first=%d\n", n, GetLastError(), buf[0]);
    }
    HWND hwnds[2] = {hwnd, child};
    for (int i = 0; i < 2; i++) {
        WINDOWINFO wi;
        RECT wr, cr;
        POINT origin = {0, 0};
        memset(&wi, 0xAB, sizeof wi);
        wi.cbSize = sizeof wi;
        BOOL ok = GetWindowInfo(hwnds[i], &wi);
        GetWindowRect(hwnds[i], &wr);
        GetClientRect(hwnds[i], &cr);
        ClientToScreen(hwnds[i], &origin);
        OffsetRect(&cr, origin.x, origin.y);
        printf("user GetWindowInfo %d: ok=%d cbSize=%lu window=%d client=%d style=%d exstyle=%d status=%#lx borders=%u,%u "
               "atom=%d version=%#x\n",
               i, ok, wi.cbSize, EqualRect(&wi.rcWindow, &wr), EqualRect(&wi.rcClient, &cr),
               wi.dwStyle == (DWORD)GetWindowLongW(hwnds[i], GWL_STYLE),
               wi.dwExStyle == (DWORD)GetWindowLongW(hwnds[i], GWL_EXSTYLE), wi.dwWindowStatus, wi.cxWindowBorders,
               wi.cyWindowBorders, wi.atomWindowType == atom, wi.wCreatorVersion);
    }
    {
        WINDOWINFO wi;
        memset(&wi, 0, sizeof wi);
        SetLastError(0xBEEF);
        BOOL ok = GetWindowInfo(hwnd, &wi);
        printf("user GetWindowInfo cbSize0: ok=%d error=%lu cbSize=%lu\n", ok, GetLastError(), wi.cbSize);
        SetLastError(0xBEEF);
        wi.cbSize = sizeof wi;
        ok = GetWindowInfo(NULL, &wi);
        printf("user GetWindowInfo null: ok=%d error=%lu\n", ok, GetLastError());
    }
    DestroyWindow(hwnd);
}

/* ── gdi32 ─────────────────────────────────────────────────────────── */

static void gdi(void)
{
    HDC dc = CreateCompatibleDC(NULL);
    POINT p = {77, 77}, old = {77, 77};
    BOOL ok = GetBrushOrgEx(dc, &p);
    printf("gdi GetBrushOrgEx new: ok=%d %ld,%ld\n", ok, p.x, p.y);
    SetBrushOrgEx(dc, 3, -4, &old);
    ok = GetBrushOrgEx(dc, &p);
    printf("gdi GetBrushOrgEx set: ok=%d %ld,%ld old=%ld,%ld\n", ok, p.x, p.y, old.x, old.y);
    SetLastError(0xBEEF);
    ok = GetBrushOrgEx(NULL, &p);
    printf("gdi GetBrushOrgEx null: ok=%d error=%lu\n", ok, GetLastError());
    printf("gdi GetTextCharacterExtra new: %d\n", GetTextCharacterExtra(dc));
    printf("gdi SetTextCharacterExtra 5: %d\n", SetTextCharacterExtra(dc, 5));
    printf("gdi GetTextCharacterExtra set: %d\n", GetTextCharacterExtra(dc));
    printf("gdi SetTextCharacterExtra -3: %d\n", SetTextCharacterExtra(dc, -3));
    printf("gdi GetTextCharacterExtra neg: %d\n", GetTextCharacterExtra(dc));
    SetLastError(0xBEEF);
    printf("gdi GetTextCharacterExtra null: %#x error=%lu\n", (unsigned)GetTextCharacterExtra(NULL), GetLastError());
    printf("gdi SetICMMode query: %d\n", SetICMMode(dc, ICM_QUERY));
    printf("gdi SetICMMode on: %d\n", SetICMMode(dc, ICM_ON));
    printf("gdi SetICMMode query2: %d\n", SetICMMode(dc, ICM_QUERY));
    printf("gdi SetICMMode off: %d\n", SetICMMode(dc, ICM_OFF));
    printf("gdi SetICMMode query3: %d\n", SetICMMode(dc, ICM_QUERY));
    printf("gdi SetICMMode bad: %d\n", SetICMMode(dc, 99));
    DeleteDC(dc);
}

/* ── oleaut32 ──────────────────────────────────────────────────────── */

static void variant(void)
{
    static const WORD times[][7] = {
        {2000, 1, 1, 0, 0, 0, 0},  {2000, 1, 1, 12, 0, 0, 0}, {2000, 1, 1, 12, 0, 0, 500}, {1899, 12, 30, 0, 0, 0, 0},
        {1899, 12, 29, 6, 0, 0, 0}, {100, 1, 1, 0, 0, 0, 0},   {99, 1, 1, 0, 0, 0, 0},      {9999, 12, 31, 23, 59, 59, 0},
        {2000, 13, 1, 0, 0, 0, 0}, {2000, 2, 30, 0, 0, 0, 0},  {2000, 1, 1, 24, 0, 0, 0},   {2000, 1, 1, 0, 60, 0, 0},
        {2000, 0, 1, 0, 0, 0, 0},  {2000, 1, 0, 0, 0, 0, 0},   {1, 1, 1, 0, 0, 0, 0},       {30, 1, 1, 0, 0, 0, 0},
        {31, 1, 1, 0, 0, 0, 0},    {49, 1, 1, 0, 0, 0, 0},     {50, 1, 1, 0, 0, 0, 0},      {0, 1, 1, 0, 0, 0, 0},
        {2000, 1, 1, 0, 0, 60, 0}, {2000, 1, 40, 0, 0, 0, 0},
    };
    for (int i = 0; i < 22; i++) {
        SYSTEMTIME st = {0};
        double v = -12345.0;
        st.wYear = times[i][0], st.wMonth = times[i][1], st.wDay = times[i][2];
        st.wHour = times[i][3], st.wMinute = times[i][4], st.wSecond = times[i][5], st.wMilliseconds = times[i][6];
        st.wDayOfWeek = 6;
        INT ok = SystemTimeToVariantTime(&st, &v);
        printf("variant SystemTimeToVariantTime %d: ok=%d v=%.17g\n", i, ok, v);
    }
    static const double values[] = {0.0,      36526.5,  -1.25,     -0.5,      2958465.999988426,
                                    2958466.0, -657434.0, -657435.0, 1.0 / 86400 / 2, 36526.99999999};
    for (int i = 0; i < 10; i++) {
        SYSTEMTIME st;
        memset(&st, 0xAB, sizeof st);
        INT ok = VariantTimeToSystemTime(values[i], &st);
        printf("variant VariantTimeToSystemTime %d: ok=%d %u-%u-%u %u:%u:%u.%u dow=%u\n", i, ok, st.wYear, st.wMonth,
               st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds, st.wDayOfWeek);
    }
}

/* ── kernel32 ──────────────────────────────────────────────────────── */

typedef long(WINAPI *Hwrite)(HFILE, LPCCH, long);

static void kernel(void)
{
    SetLastError(0xBEEF);
    printf("kernel SetThreadIdealProcessor 0: %ld\n", (long)SetThreadIdealProcessor(GetCurrentThread(), 0));
    printf("kernel SetThreadIdealProcessor again: %ld error=%lu\n", (long)SetThreadIdealProcessor(GetCurrentThread(), 0),
           GetLastError());
    printf("kernel SetThreadIdealProcessor query: %ld\n",
           (long)SetThreadIdealProcessor(GetCurrentThread(), MAXIMUM_PROCESSORS));
    SetLastError(0xBEEF);
    printf("kernel SetThreadIdealProcessor over: %ld error=%lu\n",
           (long)SetThreadIdealProcessor(GetCurrentThread(), MAXIMUM_PROCESSORS + 1), GetLastError());
    SetLastError(0xBEEF);
    printf("kernel SetThreadIdealProcessor null: %ld error=%lu\n", (long)SetThreadIdealProcessor(NULL, 0),
           GetLastError());
    Hwrite hwrite = (Hwrite)GetProcAddress(GetModuleHandleA("kernel32.dll"), "_hwrite");
    char path[MAX_PATH];
    GetTempPathA(MAX_PATH, path);
    lstrcatA(path, "conf2229.tmp");
    HFILE f = _lcreat(path, 0);
    printf("kernel _hwrite 5: %ld\n", hwrite(f, "hello", 5));
    printf("kernel _hwrite 0: %ld\n", hwrite(f, "", 0));
    _lclose(f);
    WIN32_FILE_ATTRIBUTE_DATA data;
    GetFileAttributesExA(path, GetFileExInfoStandard, &data);
    printf("kernel _hwrite size: %lu\n", data.nFileSizeLow);
    f = _lopen(path, OF_READWRITE);
    _llseek(f, 2, FILE_BEGIN);
    printf("kernel _hwrite truncate 0: %ld\n", hwrite(f, "", 0));
    _lclose(f);
    GetFileAttributesExA(path, GetFileExInfoStandard, &data);
    printf("kernel _hwrite size after 0 at 2: %lu\n", data.nFileSizeLow);
    SetLastError(0xBEEF);
    printf("kernel _hwrite bad: %ld error=%lu\n", hwrite((HFILE)0x1234, "x", 1), GetLastError());
    DeleteFileA(path);
}

int main(int argc, char **argv)
{
    const char *section = argc > 1 ? argv[1] : "";
    shlwapi = LoadLibraryA("shlwapi.dll");
    ntdll = GetModuleHandleA("ntdll.dll");
    setvbuf(stdout, NULL, _IONBF, 0);
    if (!strcmp(section, "find"))
        find();
    else if (!strcmp(section, "crt")) {
        crt("msvcrt.dll");
        crt("ucrtbase.dll");
    } else if (!strcmp(section, "rtl"))
        rtl();
    else if (!strcmp(section, "user"))
        user();
    else if (!strcmp(section, "gdi"))
        gdi();
    else if (!strcmp(section, "variant"))
        variant();
    else if (!strcmp(section, "kernel"))
        kernel();
    else {
        printf("usage: conf2229 find|crt|rtl|user|gdi|variant|kernel\n");
        return 2;
    }
    return 0;
}
