// resuse2483: which language's variant of a resource the loaders give
// (#2483): LoadMenu, CreateDialogParam, DialogBoxParam, LoadAccelerators,
// LoadBitmap, LoadIcon, LoadCursor, LoadImage, LoadString, FormatMessage
// with FORMAT_MESSAGE_FROM_HMODULE and each language, and
// GetFileVersionInfo(Ex), of files with several languages of each
// resource and of files with `.mui` satellites, in each state of the
// thread's languages; and what SetThreadLocale keeps (#2482).
//
// Build: cl /nologo /W3 /MT resuse2483.c (x64 and x86). It needs beside
// it what resuse2483-build.ps1 makes from resuse2483.rc (see the notes);
// it loads a fresh copy of a file for every state, as the icons and the
// satellite a module's name was given once are kept.
//
// It prints numbers and the markers of its own resources ("en", "pl",
// "de", "nn"); any other text is printed as "other": no address, no
// contents of any file that is not its own.
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <winver.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>
#include <ctype.h>

#pragma comment(lib, "user32.lib")
#pragma comment(lib, "gdi32.lib")
#pragma comment(lib, "version.lib")

#define UNTOUCHED 57005
#define COUNT(a) (sizeof(a) / sizeof((a)[0]))
#define ARCH (sizeof(void *) == 8 ? L"x64" : L"x86")
#define RES(id) MAKEINTRESOURCEW(id)

static wchar_t here[MAX_PATH];  // the probe's folder
static wchar_t work[MAX_PATH];  // where it copies its files
static LCID first_locale;

// ── Text ─────────────────────────────────────────────────────────────

// A marker of the probe's own (a few lower-case letters), or "other".
static const char *own(const char *text) {
    static char kept[8][12];
    static int at;
    size_t length = strlen(text), i;
    if (length == 0) return "empty";
    if (length > 8) return "other";
    for (i = 0; i < length; i++)
        if (text[i] < 'a' || text[i] > 'z') return "other";
    at = (at + 1) % 8;
    strcpy(kept[at], text);
    return kept[at];
}

static const char *own_w(const wchar_t *text, unsigned length) {
    char narrow[16];
    unsigned i;
    for (i = 0; i < length && i < 15 && text[i]; i++) narrow[i] = text[i] < 0x80 ? (char)text[i] : '?';
    narrow[i] = 0;
    if (i == 15) return "other";
    return own(narrow);
}

// ── The thread's languages ───────────────────────────────────────────

static const char *const STATES[] = {"none", "pl-PL", "de-DE", "fr-FR", "locale-0x415", "locale-0x407+pl-PL"};

static void set_state(int which, int say) {
    ULONG count = 0;
    SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, NULL, &count);
    SetThreadLocale(first_locale);
    switch (which) {
    case 1: SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"pl-PL\0", &count); break;
    case 2: SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"de-DE\0", &count); break;
    case 3: SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"fr-FR\0", &count); break;
    case 4: SetThreadLocale(0x415); break;
    case 5:
        SetThreadLocale(0x407);
        SetThreadPreferredUILanguages(MUI_LANGUAGE_NAME, L"pl-PL\0", &count);
        break;
    }
    if (say)
        printf("state %s: thread UI 0x%X; thread locale 0x%lX; user UI 0x%X; system UI 0x%X; user language 0x%X; system language 0x%X\n", STATES[which], GetThreadUILanguage(), GetThreadLocale(),
               GetUserDefaultUILanguage(), GetSystemDefaultUILanguage(), GetUserDefaultLangID(), GetSystemDefaultLangID());
}

// ── SetThreadLocale (#2482) ──────────────────────────────────────────

static DWORD WINAPI other_thread(void *param) {
    DWORD *out = (DWORD *)param;
    out[0] = GetThreadLocale();
    out[1] = SetThreadLocale(0x407);
    out[2] = GetThreadLocale();
    return 0;
}

static void locale_part(void) {
    static const LCID ASKS[] = {0x415, 0x407, 0x809, 0xC0A, 0, 0x400, 0x800, 0xC00, 0x1000, 0x1400, 0x7F, 0x15, 0x1234, 0x3FF, 0x10407, 0x20409, 0x10415};
    DWORD seen[3] = {0, 0, 0};
    HANDLE thread;
    unsigned i;
    printf("locale first: thread 0x%lX user 0x%lX system 0x%lX thread-ui 0x%X\n", GetThreadLocale(), GetUserDefaultLCID(), GetSystemDefaultLCID(), GetThreadUILanguage());
    for (i = 0; i < COUNT(ASKS); i++) {
        BOOL result;
        DWORD error;
        SetThreadLocale(first_locale);
        SetLastError(UNTOUCHED);
        result = SetThreadLocale(ASKS[i]);
        error = GetLastError();
        printf("locale set 0x%lX: ret %d err %lu thread 0x%lX thread-ui 0x%X\n", ASKS[i], result, error, GetThreadLocale(), GetThreadUILanguage());
    }
    SetThreadLocale(0x415);
    thread = CreateThread(NULL, 0, other_thread, seen, 0, NULL);
    if (thread) {
        WaitForSingleObject(thread, INFINITE);
        CloseHandle(thread);
    }
    printf("locale other thread: this one set 0x415; a new one starts 0x%lX sets 0x407 ret %lu has 0x%lX; this one after 0x%lX\n", seen[0], seen[1], seen[2], GetThreadLocale());
    SetThreadLocale(first_locale);
}

// ── The loaders: each prints " key=marker" ───────────────────────────

static void p_find(HMODULE h, int id) {
    HRSRC found;
    const char *data;
    char text[4] = {0, 0, 0, 0};
    DWORD error, size;
    SetLastError(UNTOUCHED);
    found = FindResourceW(h, RES(id), RT_RCDATA);
    error = GetLastError();
    if (!found) {
        printf(" find=err%lu", error);
        return;
    }
    size = SizeofResource(h, found);
    data = (const char *)LockResource(LoadResource(h, found));
    if (data && size >= 2) memcpy(text, data, 2);
    printf(" find=%s", own(text));
}

static void p_string(HMODULE h, int id) {
    char buffer[32];
    int length;
    DWORD error;
    buffer[0] = 0;
    SetLastError(UNTOUCHED);
    length = LoadStringA(h, id, buffer, 32);
    error = GetLastError();
    if (length) printf(" string=%s", own(buffer));
    else printf(" string=err%lu", error);
}

static void p_menu(HMODULE h, int id) {
    char text[32];
    HMENU menu;
    DWORD error;
    SetLastError(UNTOUCHED);
    menu = LoadMenuW(h, RES(id));
    error = GetLastError();
    if (!menu) {
        printf(" menu=err%lu", error);
        return;
    }
    text[0] = 0;
    GetMenuStringA(menu, 0, text, 32, MF_BYPOSITION);
    printf(" menu=%s/0x%X", own(text), GetMenuItemID(menu, 0));
    DestroyMenu(menu);
}

static char dialog_seen[64];

static INT_PTR CALLBACK dialog_proc(HWND window, UINT message, WPARAM wparam, LPARAM lparam) {
    (void)wparam;
    if (message == WM_INITDIALOG) {
        char caption[32];
        HWND child = GetWindow(window, GW_CHILD);
        caption[0] = 0;
        GetWindowTextA(window, caption, 32);
        sprintf(dialog_seen, "%s/0x%X", own(caption), child ? GetDlgCtrlID(child) : 0);
        if (lparam) EndDialog(window, 7);
        return TRUE;
    }
    return FALSE;
}

static void p_dialog(HMODULE h, int id, int modal) {
    DWORD error;
    strcpy(dialog_seen, "unseen");
    SetLastError(UNTOUCHED);
    if (modal) {
        INT_PTR result = DialogBoxParamW(h, RES(id), NULL, dialog_proc, 1);
        error = GetLastError();
        if (result == 7) printf(" dialogbox=%s", dialog_seen);
        else printf(" dialogbox=ret%ld/err%lu", (long)result, error);
    } else {
        HWND window = CreateDialogParamW(h, RES(id), NULL, dialog_proc, 0);
        error = GetLastError();
        if (window) {
            printf(" dialog=%s", dialog_seen);
            DestroyWindow(window);
        } else {
            printf(" dialog=err%lu", error);
        }
    }
}

static void p_accel(HMODULE h, int id) {
    ACCEL entry;
    HACCEL table;
    DWORD error;
    SetLastError(UNTOUCHED);
    table = LoadAcceleratorsW(h, RES(id));
    error = GetLastError();
    if (!table) {
        printf(" accel=err%lu", error);
        return;
    }
    memset(&entry, 0, sizeof entry);
    CopyAcceleratorTableW(table, &entry, 1);
    printf(" accel=0x%X", entry.cmd);
}

static void p_bitmap(HMODULE h, int id, int image) {
    const char *key = image ? "image-bitmap" : "bitmap";
    BITMAP bitmap;
    HBITMAP handle;
    DWORD error;
    SetLastError(UNTOUCHED);
    handle = image ? (HBITMAP)LoadImageW(h, RES(id), IMAGE_BITMAP, 0, 0, 0) : LoadBitmapW(h, RES(id));
    error = GetLastError();
    if (!handle) {
        printf(" %s=err%lu", key, error);
        return;
    }
    memset(&bitmap, 0, sizeof bitmap);
    GetObjectW(handle, sizeof bitmap, &bitmap);
    printf(" %s=%ld", key, bitmap.bmWidth);
    DeleteObject(handle);
}

// The pixel in the middle of `colour` (0x1000000 when it cannot be read).
static DWORD centre(HBITMAP colour) {
    static DWORD pixels[64 * 64];
    BITMAP bitmap;
    BITMAPINFO info;
    HDC dc;
    DWORD pixel = 0x1000000;
    if (!colour || !GetObjectW(colour, sizeof bitmap, &bitmap) || bitmap.bmWidth > 64 || bitmap.bmHeight > 64) return pixel;
    memset(&info, 0, sizeof info);
    info.bmiHeader.biSize = sizeof info.bmiHeader;
    info.bmiHeader.biWidth = bitmap.bmWidth;
    info.bmiHeader.biHeight = bitmap.bmHeight;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    dc = CreateCompatibleDC(NULL);
    if (dc && GetDIBits(dc, colour, 0, bitmap.bmHeight, pixels, &info, DIB_RGB_COLORS)) pixel = pixels[(bitmap.bmHeight / 2) * bitmap.bmWidth + bitmap.bmWidth / 2] & 0xFFFFFF;
    if (dc) DeleteDC(dc);
    return pixel;
}

// `how`: 0 LoadIcon or LoadCursor, 1 LoadImage, 2 LoadImage with
// LR_SHARED.
static void p_pointer(HMODULE h, int id, int how, int cursor) {
    static const char *const KEYS[2][3] = {{"icon", "image-icon", "shared-icon"}, {"cursor", "image-cursor", "shared-cursor"}};
    const char *key = KEYS[cursor][how];
    ICONINFO info;
    HANDLE handle;
    DWORD error;
    SetLastError(UNTOUCHED);
    if (how) handle = LoadImageW(h, RES(id), cursor ? IMAGE_CURSOR : IMAGE_ICON, 0, 0, how == 2 ? LR_SHARED : 0);
    else handle = cursor ? (HANDLE)LoadCursorW(h, RES(id)) : (HANDLE)LoadIconW(h, RES(id));
    error = GetLastError();
    if (!handle) {
        printf(" %s=err%lu", key, error);
        return;
    }
    memset(&info, 0, sizeof info);
    if (!GetIconInfo((HICON)handle, &info)) {
        printf(" %s=noinfo", key);
        return;
    }
    if (cursor) printf(" %s=hot%lu", key, info.xHotspot);
    else printf(" %s=0x%06lX", key, centre(info.hbmColor));
    if (info.hbmMask) DeleteObject(info.hbmMask);
    if (info.hbmColor) DeleteObject(info.hbmColor);
    if (how == 1) DestroyIcon((HICON)handle);
}

// FormatMessage of message `id` of `h` in `lang` (`system`: with
// FORMAT_MESSAGE_FROM_SYSTEM too).
static void p_message(HMODULE h, DWORD id, DWORD lang, int system) {
    wchar_t buffer[512];
    DWORD length, error;
    buffer[0] = 0;
    SetLastError(UNTOUCHED);
    length = FormatMessageW(FORMAT_MESSAGE_FROM_HMODULE | FORMAT_MESSAGE_IGNORE_INSERTS | (system ? FORMAT_MESSAGE_FROM_SYSTEM : 0), h, id, lang, buffer, 512, NULL);
    error = GetLastError();
    while (length && (buffer[length - 1] == L'\r' || buffer[length - 1] == L'\n')) buffer[--length] = 0;
    printf(" %s%lu/0x%lX=", system ? "sys" : "", id, lang);
    if (length) printf("%s", own_w(buffer, length));
    else printf("err%lu", error);
}

static void every(HMODULE h, int id) {
    p_find(h, id);
    p_string(h, id);
    p_menu(h, id);
    p_dialog(h, id, 0);
    p_dialog(h, id, 1);
    p_accel(h, id);
    p_bitmap(h, id, 0);
    p_bitmap(h, id, 1);
    p_pointer(h, id, 0, 0);
    p_pointer(h, id, 1, 0);
    p_pointer(h, id, 0, 1);
    p_pointer(h, id, 1, 1);
}

// ── The version calls ────────────────────────────────────────────────

#define PLAIN 0xFFFFFFFF

static void p_version(const char *who, const wchar_t *file, DWORD flags) {
    static const wchar_t *const BLOCKS[] = {L"040904B0", L"041504B0", L"040704B0", L"000004B0"};
    DWORD handle = 0, size, error;
    BOOL got;
    BYTE *buffer;
    VS_FIXEDFILEINFO *fixed = NULL;
    WORD *pairs = NULL;
    UINT length = 0;
    unsigned i;
    if (flags == PLAIN) printf("ver %s plain:", who);
    else printf("ver %s flags 0x%lX:", who, flags);
    SetLastError(UNTOUCHED);
    size = flags == PLAIN ? GetFileVersionInfoSizeW(file, &handle) : GetFileVersionInfoSizeExW(flags, file, &handle);
    error = GetLastError();
    if (!size) {
        printf(" size=0 err%lu\n", error);
        return;
    }
    buffer = (BYTE *)calloc(1, size + 64);
    SetLastError(UNTOUCHED);
    got = flags == PLAIN ? GetFileVersionInfoW(file, 0, size, buffer) : GetFileVersionInfoExW(flags, file, 0, size, buffer);
    error = GetLastError();
    if (!got) {
        printf(" get=0 err%lu\n", error);
        free(buffer);
        return;
    }
    if (VerQueryValueW(buffer, L"\\", (void **)&fixed, &length) && fixed && length >= sizeof *fixed) printf(" file=%u", HIWORD(fixed->dwFileVersionMS));
    else printf(" file=none");
    if (VerQueryValueW(buffer, L"\\VarFileInfo\\Translation", (void **)&pairs, &length) && pairs) {
        printf(" translation=");
        for (i = 0; i + 1 < length / 2; i += 2) printf("%s0x%X/%u", i ? "," : "", pairs[i], pairs[i + 1]);
    } else {
        printf(" translation=none");
    }
    for (i = 0; i < COUNT(BLOCKS); i++) {
        wchar_t query[80];
        wchar_t *text = NULL;
        swprintf(query, 80, L"\\StringFileInfo\\%s\\FileDescription", BLOCKS[i]);
        if (VerQueryValueW(buffer, query, (void **)&text, &length) && text) printf(" %ls=%s", BLOCKS[i], own_w(text, length));
        else printf(" %ls=none", BLOCKS[i]);
    }
    printf("\n");
    free(buffer);
}

// ── The files ────────────────────────────────────────────────────────

// "alone" is sata with no satellite beside it, "plonly" sata with its
// pl-PL satellite alone.
static const wchar_t *const FILES[] = {L"seta", L"setb", L"setc", L"sata", L"satb", L"satc", L"alone", L"plonly"};
static const wchar_t *const SATELLITES[] = {L"en-US", L"pl-PL"};

// A copy of the file `name` and of its satellites in a folder `tag` of
// its own: the copy's path, NULL if the file was not built.
static const wchar_t *fresh(const wchar_t *name, const wchar_t *tag) {
    static wchar_t to[MAX_PATH];
    wchar_t from[MAX_PATH], folder[MAX_PATH], sub[MAX_PATH];
    int alone = !wcscmp(name, L"alone"), plonly = !wcscmp(name, L"plonly");
    const wchar_t *source = alone || plonly ? L"sata" : name;
    unsigned i;
    swprintf(folder, MAX_PATH, L"%s\\%s", work, tag);
    CreateDirectoryW(folder, NULL);
    swprintf(from, MAX_PATH, L"%s\\%s2483-%s.dll", here, source, ARCH);
    swprintf(to, MAX_PATH, L"%s\\%s2483-%s.dll", folder, name, ARCH);
    if (!CopyFileW(from, to, FALSE)) return NULL;
    for (i = alone ? COUNT(SATELLITES) : plonly ? 1 : 0; i < COUNT(SATELLITES); i++) {
        swprintf(sub, MAX_PATH, L"%s\\%s", folder, SATELLITES[i]);
        CreateDirectoryW(sub, NULL);
        swprintf(from, MAX_PATH, L"%s\\%s\\%s2483-%s.dll.mui", here, SATELLITES[i], source, ARCH);
        swprintf(sub, MAX_PATH, L"%s\\%s\\%s2483-%s.dll.mui", folder, SATELLITES[i], name, ARCH);
        CopyFileW(from, sub, FALSE);  // (None for a file without satellites.)
    }
    return to;
}

static BOOL CALLBACK type_seen(HMODULE module, LPWSTR type, LONG_PTR param) {
    (void)module;
    (void)param;
    if (IS_INTRESOURCE(type)) {
        printf(" #%u", (unsigned)(ULONG_PTR)type);
    } else {
        // (A type's name: its letters and digits, eight at most.)
        unsigned i;
        printf(" \"");
        for (i = 0; i < 8 && type[i]; i++) printf("%c", type[i] < 0x80 && isalnum(type[i]) ? (char)type[i] : '?');
        printf("\"");
    }
    return TRUE;
}

// The types a file itself has (loaded as a data file, the main file's
// alone).
static void types_of(const char *what, const wchar_t *file) {
    HMODULE h = LoadLibraryExW(file, NULL, LOAD_LIBRARY_AS_DATAFILE);
    printf("types %s:", what);
    if (!h) {
        printf(" not built\n");
        return;
    }
    EnumResourceTypesExW(h, type_seen, 0, RESOURCE_ENUM_LN, 0);
    printf("\n");
    FreeLibrary(h);
}

static void files_part(void) {
    unsigned i, j;
    for (i = 0; i < 6; i++) {
        wchar_t file[MAX_PATH];
        char what[64];
        swprintf(file, MAX_PATH, L"%s\\%s2483-%s.dll", here, FILES[i], ARCH);
        sprintf(what, "%ls", FILES[i]);
        types_of(what, file);
        for (j = 0; j < COUNT(SATELLITES) && i >= 3; j++) {
            swprintf(file, MAX_PATH, L"%s\\%s\\%s2483-%s.dll.mui", here, SATELLITES[j], FILES[i], ARCH);
            sprintf(what, "%ls %ls satellite", FILES[i], SATELLITES[j]);
            types_of(what, file);
        }
    }
}

static const DWORD MESSAGE_LANGS[] = {0, 0x409, 0x415, 0x407, 0x40C, 0x809, 0x009, 0x015, 0x400, 0x800, 0xC00, 0x7F};

static void one(const wchar_t *name, int way, int state) {
    wchar_t tag[16];
    char who[80];
    const wchar_t *file;
    HMODULE h;
    unsigned i;
    swprintf(tag, 16, L"%c%d", way ? L'd' : L'm', state);
    file = fresh(name, tag);
    sprintf(who, "%ls %s %s", name, way ? "datafile" : "module", STATES[state]);
    if (!file) {
        printf("use %s: not built\n", who);
        return;
    }
    set_state(state, 0);
    SetLastError(UNTOUCHED);
    h = LoadLibraryExW(file, NULL, way ? LOAD_LIBRARY_AS_DATAFILE : 0);
    if (!h) {
        printf("use %s: not loaded err%lu\n", who, GetLastError());
        return;
    }
    printf("use %s:", who);
    every(h, 1);
    printf("\n");
    printf("msg %s:", who);
    for (i = 0; i < COUNT(MESSAGE_LANGS); i++) p_message(h, 1, MESSAGE_LANGS[i], 0);
    // (The message the US English table alone has.)
    p_message(h, 2, 0, 0);
    p_message(h, 2, 0x409, 0);
    p_message(h, 2, 0x415, 0);
    printf("\n");
    printf("sys %s:", who);
    p_message(h, 1, 0, 1);
    p_message(h, 1, 0x415, 1);
    p_message(h, 1, 0x40C, 1);
    p_message(h, 2, 0, 1);
    p_message(h, 2, 0x415, 1);
    p_message(h, 3, 0, 1);
    p_message(h, 3, 0x415, 1);
    p_message(h, 0x24832483, 0, 1);
    printf("\n");
    if (state == 0 || state == 1 || state == 3) {
        printf("missing %s:", who);
        every(h, 99);
        p_message(h, 99, 0, 0);
        p_message(h, 99, 0x415, 0);
        printf("\n");
    }
    if (way == 0) {
        p_version(who, file, PLAIN);
        p_version(who, file, 0);
        p_version(who, file, 1);
        p_version(who, file, 2);
        p_version(who, file, 3);
    }
    // (The file stays loaded: a table of accelerators is kept by where
    // its resource is, and the next file's would be at this one's place.)
}

// The icons and cursors a module's name was given once.
static void shared_part(void) {
    const wchar_t *file = fresh(L"seta", L"shared");
    wchar_t kept[MAX_PATH];
    HMODULE h;
    int round;
    if (!file) return;
    wcscpy(kept, file);
    for (round = 0; round < 2; round++) {
        h = LoadLibraryW(kept);
        if (!h) return;
        set_state(round ? 2 : 1, 0);
        printf("shared seta %s %s:", round ? "loaded again" : "loaded", STATES[round ? 2 : 1]);
        p_pointer(h, 1, 0, 0);
        p_pointer(h, 1, 1, 0);
        p_pointer(h, 1, 2, 0);
        p_pointer(h, 1, 0, 1);
        p_pointer(h, 1, 1, 1);
        p_pointer(h, 1, 2, 1);
        p_menu(h, 1);
        printf("\n");
        set_state(round ? 1 : 2, 0);
        printf("shared seta then %s:", STATES[round ? 1 : 2]);
        p_pointer(h, 1, 0, 0);
        p_pointer(h, 1, 1, 0);
        p_pointer(h, 1, 2, 0);
        p_pointer(h, 1, 0, 1);
        p_pointer(h, 1, 1, 1);
        p_pointer(h, 1, 2, 1);
        p_menu(h, 1);
        printf("\n");
        FreeLibrary(h);
    }
}

int main(void) {
    wchar_t *slash;
    int way, state;
    unsigned i;
    setvbuf(stdout, NULL, _IONBF, 0);
    GetModuleFileNameW(NULL, here, MAX_PATH);
    slash = wcsrchr(here, L'\\');
    if (slash) *slash = 0;
    swprintf(work, MAX_PATH, L"%s\\work2483-%s", here, ARCH);
    CreateDirectoryW(work, NULL);
    first_locale = GetThreadLocale();
    printf("resuse2483 %ls: pointers of %u bytes\n", ARCH, (unsigned)sizeof(void *));
    locale_part();
    files_part();
    for (state = 0; state < (int)COUNT(STATES); state++) set_state(state, 1);
    for (way = 0; way < 2; way++)
        for (state = 0; state < (int)COUNT(STATES); state++)
            for (i = 0; i < COUNT(FILES); i++) one(FILES[i], way, state);
    shared_part();
    set_state(0, 0);
    printf("done\n");
    return 0;
}
