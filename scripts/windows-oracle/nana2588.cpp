/* What NanaZip 7 imports and OTW lacked (#2588): SetProcessAffinityMask,
 * FindNextStreamW, Cabinet.dll's compression functions, a shell object's
 * item ID list, CoAllowSetForegroundWindow, the WinRT error functions and
 * SetWindowThemeAttribute.
 *
 * nana2588 SECTION        one section
 * nana2588 packed DIR     decompress each file of DIR that OTW packed
 *                         (NAME.ALGORITHM.packed beside NAME.plain)
 */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <compressapi.h>
#include <objbase.h>
#include <roapi.h>
#include <roerrorapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <uxtheme.h>
#include <winstring.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef unsigned char u8;

static void line(const char *format, ...)
{
    va_list list;
    va_start(list, format);
    vprintf(format, list);
    va_end(list);
    printf("\n");
    fflush(stdout);
}

/* ── SetProcessAffinityMask ──────────────────────────────────────── */

static HANDLE started, go_on;
static volatile DWORD seen[64];
static DWORD WINAPI spinner(void *)
{
    SetEvent(started);
    DWORD end = GetTickCount() + 400;
    while (GetTickCount() < end) {
        DWORD n = GetCurrentProcessorNumber();
        if (n < 64)
            InterlockedIncrement((volatile LONG *)&seen[n]);
    }
    return 0;
}
static void ran_on(const char *what)
{
    ZeroMemory((void *)seen, sizeof seen);
    HANDLE threads[8];
    for (int i = 0; i < 8; i++)
        threads[i] = CreateThread(0, 0, spinner, 0, 0, 0);
    WaitForMultipleObjects(8, threads, TRUE, INFINITE);
    DWORD_PTR ran = 0;
    for (int i = 0; i < 64; i++)
        if (seen[i])
            ran |= (DWORD_PTR)1 << i;
    line("%s: threads ran on %llx", what, (ULONGLONG)ran);
}
static void masks(const char *what, HANDLE process)
{
    DWORD_PTR own = 0x77, system = 0x77;
    SetLastError(0xbad);
    BOOL ok = GetProcessAffinityMask(process, &own, &system);
    line("%s: get=%d own=%llx system=%llx", what, ok, (ULONGLONG)own, (ULONGLONG)system);
}
static void set_mask(const char *what, HANDLE process, DWORD_PTR mask)
{
    SetLastError(0xbad);
    BOOL ok = SetProcessAffinityMask(process, mask);
    line("%s: set(%llx)=%d error=%u", what, (ULONGLONG)mask, ok, ok ? 0 : GetLastError());
}
static void set_thread(const char *what, DWORD_PTR mask)
{
    SetLastError(0xbad);
    DWORD_PTR before = SetThreadAffinityMask(GetCurrentThread(), mask);
    line("%s: thread(%llx)=%llx error=%u", what, (ULONGLONG)mask, (ULONGLONG)before, before ? 0 : GetLastError());
}
static void affinity()
{
    HANDLE me = GetCurrentProcess();
    started = CreateEventA(0, 0, 0, 0);
    masks("at first", me);
    set_mask("none", me, 0);
    set_mask("beyond", me, (DWORD_PTR)1 << (sizeof(void *) * 8 - 1));
    set_mask("beyond and one", me, ((DWORD_PTR)1 << (sizeof(void *) * 8 - 1)) | 1);
    masks("after those", me);
    set_mask("bad handle", (HANDLE)0x1234, 1);
    set_mask("null handle", 0, 1);
    set_mask("a thread", GetCurrentThread(), 1);
    HANDLE weak = OpenProcess(PROCESS_QUERY_INFORMATION, FALSE, GetCurrentProcessId());
    set_mask("no right", weak, 1);
    masks("no right", weak);
    HANDLE limited = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId());
    masks("limited right", limited);
    HANDLE strong = OpenProcess(PROCESS_SET_INFORMATION, FALSE, GetCurrentProcessId());
    masks("set right alone", strong);
    set_mask("set right alone", strong, 2);
    masks("after it", me);
    line("on processor %u", GetCurrentProcessorNumber());
    ran_on("mask 2");
    set_thread("not of the process's", 1);
    set_thread("in and out", 3);
    set_thread("none", 0);
    set_thread("own", 2);
    set_mask("another", me, 1);
    set_thread("then", 1);
    line("on processor %u", GetCurrentProcessorNumber());
    ran_on("mask 1");
    /* What a process started now has. */
    char self[MAX_PATH], command[MAX_PATH + 20];
    GetModuleFileNameA(0, self, MAX_PATH);
    wsprintfA(command, "\"%s\" child", self);
    STARTUPINFOA si = {sizeof si};
    PROCESS_INFORMATION pi;
    if (CreateProcessA(0, command, 0, 0, FALSE, 0, 0, 0, &si, &pi)) {
        WaitForSingleObject(pi.hProcess, INFINITE);
        set_mask("ended", pi.hProcess, 1);
        masks("ended", pi.hProcess);
    }
    set_mask("wider", me, 3);
    masks("wider", me);
    set_thread("then", 3);
    ran_on("mask 3");
    /* A thread bound to one, the process then to another. */
    set_thread("bound", 1);
    set_mask("without it", me, 2);
    set_thread("then", 2);
    set_mask("both", me, 3);
    set_thread("then", 3);
}
static void child() { masks("child", GetCurrentProcess()); }

/* ── FindNextStreamW ─────────────────────────────────────────────── */

static void put(const wchar_t *path, const char *text)
{
    DWORD done;
    HANDLE h = CreateFileW(path, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
    WriteFile(h, text, (DWORD)strlen(text), &done, 0);
    CloseHandle(h);
}
static void next(const char *what, HANDLE h, WIN32_FIND_STREAM_DATA *d)
{
    ZeroMemory(d, sizeof *d);
    SetLastError(0xbad);
    BOOL ok = FindNextStreamW(h, d);
    DWORD error = GetLastError();
    line("%s: next=%d error=%u name=%ls size=%lld", what, ok, ok ? 0 : error, d->cStreamName, d->StreamSize.QuadPart);
}
static void streams()
{
    wchar_t dir[MAX_PATH], path[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    lstrcatW(dir, L"nana2588");
    CreateDirectoryW(dir, 0);
    WIN32_FIND_STREAM_DATA d;
    line("data is %d bytes", (int)sizeof d);
    lstrcpyW(path, dir);
    lstrcatW(path, L"\\plain.txt");
    put(path, "12345");
    HANDLE h = FindFirstStreamW(path, FindStreamInfoStandard, &d, 0);
    line("plain: %d %ls %lld", h != INVALID_HANDLE_VALUE, d.cStreamName, d.StreamSize.QuadPart);
    next("plain", h, &d);
    next("plain again", h, &d);
    line("close %d", FindClose(h));
    wchar_t stream[MAX_PATH];
    lstrcpyW(stream, path);
    lstrcatW(stream, L":second");
    put(stream, "123");
    h = FindFirstStreamW(path, FindStreamInfoStandard, &d, 0);
    line("two: %d %ls %lld", h != INVALID_HANDLE_VALUE, d.cStreamName, d.StreamSize.QuadPart);
    next("two", h, &d);
    next("two, end", h, &d);
    FindClose(h);
    SetLastError(0xbad);
    h = FindFirstStreamW(dir, FindStreamInfoStandard, &d, 0);
    line("folder: %d error=%u", h != INVALID_HANDLE_VALUE, GetLastError());
    WIN32_FIND_DATAW fd;
    lstrcatW(dir, L"\\*");
    HANDLE files = FindFirstFileW(dir, &fd);
    next("a file search", files, &d);
    line("the file search goes on: %d", FindNextFileW(files, &fd));
    FindClose(files);
    DeleteFileW(path);
}
/* FindNextStreamW with what is no search: INVALID_HANDLE_VALUE faults, so
   each in a run of its own. */
static void stream(int which)
{
    WIN32_FIND_STREAM_DATA d;
    HANDLE handles[] = {INVALID_HANDLE_VALUE, 0, (HANDLE)0x1234, CreateEventA(0, 0, 0, 0)};
    next("no search", handles[which & 3], &d);
}

/* ── The compression functions ───────────────────────────────────── */

static void hex(const char *what, const u8 *bytes, size_t n)
{
    printf("%s (%u):", what, (unsigned)n);
    for (size_t i = 0; i < n; i++)
        printf("%s%02x", i % 32 ? "" : " ", bytes[i]);
    line("");
}
static const char *const NAMES[] = {"0", "1", "mszip", "xpress", "huff", "lzms", "6"};
static DWORD error_of(BOOL ok) { return ok ? 0 : GetLastError(); }

/* The inputs: by number, the same in the tests that replay this. */
static size_t input(int n, u8 *out)
{
    static const char text[] = "The quick brown fox jumps over the lazy dog. The quick brown dog jumps over the lazy fox. ";
    size_t i, size = 0;
    switch (n) {
    case 0: return 0;
    case 1: out[0] = 'a'; return 1;
    case 2: memcpy(out, "abcabcabcabcabcabcabcabc", 24); return 24;
    case 3: memcpy(out, text, sizeof text - 1); return sizeof text - 1;
    case 4: memset(out, 0, 1000); return 1000;
    case 5: size = 300; break;                    /* noise */
    case 6: memset(out, 'x', 70000); return 70000; /* past 64 KiB */
    case 7: size = 5000; break;
    case 8: size = 200000; break;
    }
    DWORD seed = 2588;
    for (i = 0; i < size; i++) {
        seed = seed * 1103515245 + 12345;
        out[i] = n == 5 ? (u8)(seed >> 16) : (u8)text[(i + (seed >> 28)) % (sizeof text - 1)];
    }
    return size;
}
static u8 plain[1 << 20], packed[1 << 21], back[1 << 20];

static size_t pack(DWORD algorithm, size_t block, const u8 *in, size_t n, DWORD *error)
{
    COMPRESSOR_HANDLE c = 0;
    SIZE_T size = 0;
    if (!CreateCompressor(algorithm, 0, &c)) {
        *error = GetLastError();
        return 0;
    }
    if (block) {
        DWORD b = (DWORD)block;
        BOOL ok = SetCompressorInformation(c, COMPRESS_INFORMATION_CLASS_BLOCK_SIZE, &b, sizeof b);
        line("  block size %u: %u", b, error_of(ok));
    }
    *error = error_of(Compress(c, in, n, packed, sizeof packed, &size));
    CloseCompressor(c);
    return size;
}
static void compress1()
{
    for (DWORD a = 2; a <= 5; a++)
        for (int raw = 0; raw < 2; raw++)
            for (int n = 0; n < 9; n++) {
                DWORD algorithm = a | (raw ? COMPRESS_RAW : 0), error;
                size_t size = input(n, plain), got = pack(algorithm, 0, plain, size, &error);
                char what[60];
                wsprintfA(what, "%s%s input %d of %u: error=%u", NAMES[a], raw ? " raw" : "", n, (unsigned)size, error);
                /* (Whole when short, else its start.) */
                hex(what, packed, got <= 700 ? got : 64);
                if (got > 700)
                    line("  ... of %u", (unsigned)got);
            }
}
/* The sizes' fields and the header's check byte. */
static void headers()
{
    for (DWORD a = 2; a <= 5; a++)
        for (int k = 0; k < 24; k++) {
            size_t size = k < 12 ? (size_t)k * 7 + 1 : (size_t)1 << (k - 4);
            DWORD error;
            memset(plain, k, size);
            size_t got = pack(a, 0, plain, size, &error);
            char what[60];
            wsprintfA(what, "header %s of %u in %u", NAMES[a], (unsigned)size, (unsigned)got);
            hex(what, packed, got < 28 ? got : 28);
        }
    static const DWORD blocks[] = {0, 1, 100, 4096, 65536, 1 << 17, 1 << 20, 1 << 26, 1 << 27};
    for (DWORD a = 2; a <= 5; a++)
        for (int i = 0; i < 9; i++) {
            DWORD error;
            size_t size = input(8, plain);
            size_t got = pack(a, blocks[i], plain, size, &error);
            char what[60];
            wsprintfA(what, "blocks %s %u error=%u in %u", NAMES[a], blocks[i], error, (unsigned)got);
            hex(what, packed, got < 28 ? got : 28);
        }
}
static void unpack(const char *what, DWORD algorithm, const u8 *in, size_t n, size_t room, bool null)
{
    DECOMPRESSOR_HANDLE d = 0;
    SIZE_T size = 0x77;
    if (!CreateDecompressor(algorithm, 0, &d)) {
        line("%s: create error=%u", what, GetLastError());
        return;
    }
    memset(back, 0xEE, 64);
    SetLastError(0xbad);
    BOOL ok = Decompress(d, in, n, null ? 0 : back, room, &size);
    line("%s: %d error=%u size=%d same=%d", what, ok, error_of(ok), (int)size, ok && !memcmp(back, plain, size));
    CloseDecompressor(d);
}
static void compress2()
{
    static u8 own[1 << 20];
    COMPRESSOR_HANDLE c;
    DECOMPRESSOR_HANDLE d;
    DWORD error;
    for (DWORD a = 0; a < 8; a++)
        for (int raw = 0; raw < 2; raw++) {
            c = (COMPRESSOR_HANDLE)0x77;
            SetLastError(0xbad);
            BOOL ok = CreateCompressor(a | (raw ? COMPRESS_RAW : 0), 0, &c);
            line("compressor %u raw=%d: %d error=%u handle=%d", a, raw, ok, error_of(ok), ok ? 1 : (int)(INT_PTR)c);
            if (ok) CloseCompressor(c);
            d = (DECOMPRESSOR_HANDLE)0x77;
            SetLastError(0xbad);
            ok = CreateDecompressor(a | (raw ? COMPRESS_RAW : 0), 0, &d);
            line("decompressor %u raw=%d: %d error=%u handle=%d", a, raw, ok, error_of(ok), ok ? 1 : (int)(INT_PTR)d);
            if (ok) CloseDecompressor(d);
        }
    line("other flags: %u %u", error_of(CreateDecompressor(0x40000003, 0, &d)), error_of(CreateDecompressor(0x80000003, 0, &d)));
    line("nowhere: %u", error_of(CreateDecompressor(3, 0, 0)));
    line("close null: %u %u", error_of(CloseDecompressor(0)), error_of(CloseCompressor(0)));
    for (DWORD a = 2; a <= 5; a++) {
        char what[60];
        size_t size = input(3, plain), got = pack(a, 0, plain, size, &error);
        memcpy(own, packed, got);
#define TRY(text, algorithm, in, n, room, null) wsprintfA(what, "%s %s", NAMES[a], text), unpack(what, algorithm, in, n, room, null)
        TRY("whole", a, own, got, size, false);
        TRY("more room", a, own, got, size + 100, false);
        TRY("asked", a, own, got, 0, true);
        TRY("too little room", a, own, got, size - 1, false);
        TRY("cut", a, own, got - 1, size, false);
        TRY("header alone", a, own, 24, size, false);
        TRY("part of the header", a, own, 10, size, false);
        TRY("nothing", a, own, 0, size, false);
        TRY("a byte more", a, own, got + 1, size, false);
        TRY("by another algorithm", a == 5 ? 2 : a + 1, own, got, size, false);
        TRY("raw", a | COMPRESS_RAW, own, got, size, false);
        for (int at = 0; at < 24; at++) {
            own[at] ^= 1;
            wsprintfA(what, "%s header byte %d changed", NAMES[a], at);
            unpack(what, a, own, got, size, false);
            own[at] ^= 1;
        }
        own[24] ^= 1;
        TRY("block size changed", a, own, got, size, false);
        own[24] ^= 1;
        own[got - 1] ^= 0x55;
        TRY("last byte changed", a, own, got, size, false);
        /* Raw, by sizes. */
        got = pack(a | COMPRESS_RAW, 0, plain, size, &error);
        memcpy(own, packed, got);
        TRY("raw whole", a | COMPRESS_RAW, own, got, size, false);
        TRY("raw more room", a | COMPRESS_RAW, own, got, size + 100, false);
        TRY("raw less room", a | COMPRESS_RAW, own, got, size - 1, false);
        TRY("raw asked", a | COMPRESS_RAW, own, got, 0, true);
        TRY("raw cut", a | COMPRESS_RAW, own, got - 1, size, false);
        /* What is not there. */
        CreateCompressor(a, 0, &c);
        SIZE_T need = 0x77;
        BOOL ok = Compress(c, plain, size, 0, 0, &need);
        line("%s compress asked: %d error=%u size=%d", NAMES[a], ok, error_of(ok), (int)need);
        need = 0x77;
        ok = Compress(c, plain, size, packed, 30, &need);
        line("%s compress too little: %d error=%u size=%d", NAMES[a], ok, error_of(ok), (int)need);
        for (int k = 0; k < 6; k++) {
            DWORD value = 0x77;
            ok = QueryCompressorInformation(c, (COMPRESS_INFORMATION_CLASS)k, &value, sizeof value);
            line("%s compressor information %d: %d error=%u %u", NAMES[a], k, ok, error_of(ok), value);
            value = k == 3 ? 1 : 65536;
            ok = SetCompressorInformation(c, (COMPRESS_INFORMATION_CLASS)k, &value, sizeof value);
            line("%s compressor information %d set: %d error=%u", NAMES[a], k, ok, error_of(ok));
        }
        line("%s reset: %u", NAMES[a], error_of(ResetCompressor(c)));
        CloseCompressor(c);
        CreateDecompressor(a, 0, &d);
        for (int k = 0; k < 6; k++) {
            DWORD value = 0x77;
            ok = QueryDecompressorInformation(d, (COMPRESS_INFORMATION_CLASS)k, &value, sizeof value);
            line("%s decompressor information %d: %d error=%u %u", NAMES[a], k, ok, error_of(ok), value);
            value = 65536;
            ok = SetDecompressorInformation(d, (COMPRESS_INFORMATION_CLASS)k, &value, sizeof value);
            line("%s decompressor information %d set: %d error=%u", NAMES[a], k, ok, error_of(ok));
        }
        line("%s reset: %u", NAMES[a], error_of(ResetDecompressor(d)));
        CloseDecompressor(d);
    }
}
static size_t load(const char *path, u8 *out, size_t room)
{
    DWORD done = 0;
    HANDLE h = CreateFileA(path, GENERIC_READ, 0, 0, OPEN_EXISTING, 0, 0);
    if (h == INVALID_HANDLE_VALUE)
        return (size_t)-1;
    ReadFile(h, out, (DWORD)room, &done, 0);
    CloseHandle(h);
    return done;
}
/* What OTW's Compress packed: Windows must unpack it. */
static void from_otw(const char *dir)
{
    char pattern[MAX_PATH], path[MAX_PATH];
    WIN32_FIND_DATAA fd;
    wsprintfA(pattern, "%s\\*.packed", dir);
    HANDLE h = FindFirstFileA(pattern, &fd);
    if (h == INVALID_HANDLE_VALUE) {
        line("nothing in %s", dir);
        return;
    }
    do {
        /* INPUT.ALGORITHM.packed */
        int n = atoi(fd.cFileName);
        DWORD algorithm = (DWORD)strtoul(strchr(fd.cFileName, '.') + 1, 0, 10);
        wsprintfA(path, "%s\\%s", dir, fd.cFileName);
        size_t got = load(path, packed, sizeof packed), size = input(n, plain);
        unpack(fd.cFileName, algorithm, packed, got, size, false);
    } while (FindNextFileA(h, &fd));
}

/* What Windows packs, for OTW to unpack. */
static void to_otw(const char *dir)
{
    for (DWORD a = 2; a <= 4; a++)
        for (int raw = 0; raw < 2; raw++)
            for (int n = 1; n < 9; n++) {
                DWORD algorithm = a | (raw ? COMPRESS_RAW : 0), error, done;
                size_t got = pack(algorithm, 0, plain, input(n, plain), &error);
                if (error)
                    continue;
                char path[MAX_PATH];
                wsprintfA(path, "%s\\%d.%u.packed", dir, n, algorithm);
                HANDLE h = CreateFileA(path, GENERIC_WRITE, 0, 0, CREATE_ALWAYS, 0, 0);
                WriteFile(h, packed, (DWORD)got, &done, 0);
                CloseHandle(h);
            }
}
/* COMPRESS_INFORMATION_CLASS_LEVEL, the one XPRESS has. */
static void levels()
{
    for (DWORD a = 3; a <= 4; a++) {
        COMPRESSOR_HANDLE c;
        CreateCompressor(a, 0, &c);
        for (DWORD k = 0; k < 5; k++) {
            DWORD value = k == 4 ? 0xffffffff : k, now = 0x77;
            SIZE_T size = 0, n = input(8, plain);
            BOOL ok = SetCompressorInformation(c, COMPRESS_INFORMATION_CLASS_LEVEL, &value, 4);
            DWORD error = error_of(ok);
            QueryCompressorInformation(c, COMPRESS_INFORMATION_CLASS_LEVEL, &now, 4);
            ok = Compress(c, plain, n, packed, sizeof packed, &size);
            line("%s level %d: error=%u now=%u packs=%d", NAMES[a], (int)value, error, now, ok);
        }
        u8 bytes[16];
        for (DWORD size = 0; size <= 8; size++) {
            memset(bytes, 0, sizeof bytes);
            DWORD set = error_of(SetCompressorInformation(c, COMPRESS_INFORMATION_CLASS_LEVEL, bytes, size));
            memset(bytes, 0xEE, sizeof bytes);
            DWORD got = error_of(QueryCompressorInformation(c, COMPRESS_INFORMATION_CLASS_LEVEL, bytes, size));
            line("%s level in %u bytes: set=%u query=%u %02x %02x %02x", NAMES[a], size, set, got, bytes[0], bytes[3], bytes[4]);
        }
        ResetCompressor(c);
        CloseCompressor(c);
        /* Raw data with less room than it has bytes, and with a byte more
           after it. */
        DWORD error;
        SIZE_T n = input(7, plain), got = pack(a | COMPRESS_RAW, 0, plain, n, &error);
        packed[got] = 0;
        for (int less = 0; less < 5; less++)
            for (int more = 0; more < 2; more++) {
                static u8 back[8192];
                SIZE_T size = 0x77;
                DECOMPRESSOR_HANDLE d;
                CreateDecompressor(a | COMPRESS_RAW, 0, &d);
                BOOL ok = Decompress(d, packed, got + more, back, n - less, &size);
                error = error_of(ok);
                line("%s raw, room %d less, %d more bytes: error=%u same=%d", NAMES[a], less, more, error, ok && !memcmp(back, plain, n - less));
                CloseDecompressor(d);
            }
    }
}

/* ── An object that says what it is asked for ────────────────────── */

static void guid_text(REFIID iid, char *out)
{
    wsprintfA(out, "%08lx-%04x-%04x-%02x%02x%02x%02x%02x%02x%02x%02x", iid.Data1, iid.Data2, iid.Data3, iid.Data4[0], iid.Data4[1],
              iid.Data4[2], iid.Data4[3], iid.Data4[4], iid.Data4[5], iid.Data4[6], iid.Data4[7]);
}
struct Asked : IUnknown {
    LONG count = 1;
    bool agile = false, quiet = false;
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override
    {
        char text[60];
        guid_text(iid, text);
        if (!quiet)
            line("  asked for %s", text);
        if (iid == IID_IUnknown || (agile && iid == __uuidof(IAgileObject))) {
            *out = this;
            AddRef();
            return S_OK;
        }
        *out = 0;
        return E_NOINTERFACE;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return InterlockedIncrement(&count); }
    ULONG STDMETHODCALLTYPE Release() override { return InterlockedDecrement(&count); }
};

/* ── SHGetIDListFromObject ───────────────────────────────────────── */

static void list_of(const char *what, IUnknown *object)
{
    PIDLIST_ABSOLUTE pidl = (PIDLIST_ABSOLUTE)0x77;
    HRESULT hr = SHGetIDListFromObject(object, &pidl);
    char path[MAX_PATH] = "-";
    bool made = SUCCEEDED(hr) && pidl;
    if (made)
        SHGetPathFromIDListA(pidl, path);
    line("%s: %08lx list=%d bytes=%d path=%s", what, hr, made ? 1 : (int)(INT_PTR)pidl, made ? (int)ILGetSize(pidl) : 0, path);
    if (made)
        ILFree(pidl);
}
static void shell()
{
    CoInitialize(0);
    Asked asked;
    IShellItem *item = 0;
    SHCreateItemFromParsingName(L"C:\\Windows\\System32", 0, IID_PPV_ARGS(&item));
    list_of("an item", item);
    IShellFolder *desktop = 0, *folder = 0;
    SHGetDesktopFolder(&desktop);
    list_of("the desktop", desktop);
    PIDLIST_ABSOLUTE pidl = ILCreateFromPathW(L"C:\\Windows");
    desktop->BindToObject(pidl, 0, IID_PPV_ARGS(&folder));
    list_of("a folder", folder);
    IDataObject *data = 0;
    HRESULT hr = item->BindToHandler(0, BHID_DataObject, IID_PPV_ARGS(&data));
    line("data object %08lx", hr);
    if (data)
        list_of("a data object", data);
    IShellItemArray *array = 0;
    SHCreateShellItemArrayFromShellItem(item, IID_PPV_ARGS(&array));
    list_of("an array", array);
    IPersistFile *link = 0;
    CoCreateInstance(CLSID_ShellLink, 0, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&link));
    list_of("a shortcut", link);
    list_of("another object", &asked);
    line("its references %ld", asked.count);
    list_of("none", 0);
}

/* ── CoAllowSetForegroundWindow ──────────────────────────────────── */

static void foreground()
{
    Asked asked;
    line("before CoInitialize: %08lx", CoAllowSetForegroundWindow(&asked, 0));
    CoInitialize(0);
    line("none: %08lx", CoAllowSetForegroundWindow(0, 0));
    line("own object: %08lx", CoAllowSetForegroundWindow(&asked, 0));
    line("reserved: %08lx", CoAllowSetForegroundWindow(&asked, &asked));
    line("references %ld", asked.count);
    IUnknown *link = 0;
    CoCreateInstance(CLSID_ShellLink, 0, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&link));
    line("a shortcut: %08lx", CoAllowSetForegroundWindow(link, 0));
}

/* ── The WinRT error functions ───────────────────────────────────── */

static HSTRING text(const wchar_t *s)
{
    HSTRING h = 0;
    WindowsCreateString(s, (UINT32)wcslen(s), &h);
    return h;
}
static void restricted(const char *what)
{
    IRestrictedErrorInfo *info = 0;
    HRESULT hr = GetRestrictedErrorInfo(&info);
    if (hr != S_OK) {
        line("%s: restricted %08lx", what, hr);
        return;
    }
    BSTR description = 0, own = 0, sid = 0;
    HRESULT error = 0;
    hr = info->GetErrorDetails(&description, &error, &own, &sid);
    line("%s: details %08lx error=%08lx restricted=%ls sid=%d", what, hr, error, own ? own : L"-", sid != 0);
    ILanguageExceptionErrorInfo *language = 0;
    hr = info->QueryInterface(IID_PPV_ARGS(&language));
    IUnknown *exception = 0;
    if (SUCCEEDED(hr))
        hr = language->GetLanguageException(&exception);
    line("%s: language exception %08lx %d", what, hr, exception != 0);
    if (exception)
        exception->Release();
    info->Release();
}
static void winrt()
{
    Asked asked;
    asked.agile = true;
    line("before: transform %d originate %d", RoTransformError(E_FAIL, E_ACCESSDENIED, 0), RoOriginateLanguageException(E_FAIL, 0, 0));
    line("RoInitialize %08lx", RoInitialize(RO_INIT_MULTITHREADED));
    UINT32 flags = 0x77;
    HRESULT hr = RoGetErrorReportingFlags(&flags);
    line("flags %08lx %x", hr, flags);
    restricted("nothing");
    line("language E_FAIL with no object: %d", RoOriginateLanguageException(E_FAIL, text(L"first"), 0));
    restricted("after it");
    restricted("again");
    line("language E_FAIL: %d", RoOriginateLanguageException(E_FAIL, text(L"second"), &asked));
    line("references %ld", asked.count);
    restricted("after it");
    line("references %ld", asked.count);
    line("language S_OK: %d", RoOriginateLanguageException(S_OK, text(L"third"), &asked));
    restricted("after it");
    line("language no text: %d", RoOriginateLanguageException(E_ACCESSDENIED, 0, &asked));
    restricted("after it");
    line("transform: %d", RoTransformError(E_FAIL, E_ACCESSDENIED, text(L"fourth")));
    restricted("after it");
    line("transform to the same: %d", RoTransformError(E_FAIL, E_FAIL, text(L"fifth")));
    restricted("after it");
    line("transform to S_OK: %d", RoTransformError(E_FAIL, S_OK, text(L"sixth")));
    restricted("after it");
    line("transform from S_OK: %d", RoTransformError(S_OK, E_FAIL, text(L"seventh")));
    restricted("after it");
    line("originate then transform: %d", RoOriginateError(E_FAIL, text(L"eighth")));
    line("transform: %d", RoTransformError(E_FAIL, E_ACCESSDENIED, text(L"ninth")));
    restricted("after it");
}
static void agile()
{
    Asked own, plain_one;
    own.agile = true;
    IAgileReference *r = (IAgileReference *)0x77;
    line("before CoInitialize: %08lx", RoGetAgileReference(AGILEREFERENCE_DEFAULT, IID_IUnknown, &own, &r));
    CoInitialize(0);
    for (int option = 0; option < 3; option++) {
        r = (IAgileReference *)0x77;
        HRESULT hr = RoGetAgileReference((AgileReferenceOptions)option, IID_IUnknown, &own, &r);
        line("agile, option %d: %08lx %d references=%ld", option, hr, SUCCEEDED(hr) ? 1 : (int)(INT_PTR)r, own.count);
        if (FAILED(hr))
            continue;
        void *back_one = 0;
        hr = r->Resolve(IID_IUnknown, &back_one);
        line("resolved: %08lx same=%d", hr, back_one == &own);
        void *none = (void *)0x77;
        hr = r->Resolve(IID_IPersist, &none);
        line("resolved as another: %08lx %d", hr, (int)(INT_PTR)none);
        line("released: %lu references=%ld", r->Release(), own.count);
    }
    for (int option = 0; option < 2; option++) {
        r = (IAgileReference *)0x77;
        HRESULT hr = RoGetAgileReference((AgileReferenceOptions)option, IID_IUnknown, &plain_one, &r);
        line("not agile, option %d: %08lx %d references=%ld", option, hr, SUCCEEDED(hr) ? 1 : (int)(INT_PTR)r, plain_one.count);
        if (SUCCEEDED(hr)) {
            void *back_one = 0;
            hr = r->Resolve(IID_IUnknown, &back_one);
            line("resolved: %08lx same=%d", hr, back_one == &plain_one);
            r->Release();
            line("references=%ld", plain_one.count);
        }
    }
    r = (IAgileReference *)0x77;
    HRESULT hr = RoGetAgileReference(AGILEREFERENCE_DEFAULT, IID_IPersist, &own, &r);
    line("an interface it has not: %08lx %d", hr, SUCCEEDED(hr) ? 1 : (int)(INT_PTR)r);
}
static LONG CALLBACK first(EXCEPTION_POINTERS *p)
{
    line("exception %08lx flags=%lx parameters=%lu", p->ExceptionRecord->ExceptionCode, p->ExceptionRecord->ExceptionFlags, p->ExceptionRecord->NumberParameters);
    return EXCEPTION_CONTINUE_SEARCH;
}
static LONG CALLBACK last(EXCEPTION_POINTERS *p)
{
    line("top-level filter %08lx", p->ExceptionRecord->ExceptionCode);
    return EXCEPTION_CONTINUE_SEARCH;
}
static void failfast()
{
    AddVectoredExceptionHandler(1, first);
    SetUnhandledExceptionFilter(last);
    RoInitialize(RO_INIT_MULTITHREADED);
    RoOriginateError(E_ACCESSDENIED, text(L"why"));
    RoFailFastWithErrorContext(E_ACCESSDENIED);
    line("it returned");
}

/* ── SetWindowThemeAttribute ─────────────────────────────────────── */

static void attribute(const char *what, HWND hwnd, int kind, const void *data, DWORD size)
{
    SetLastError(0xbad);
    HRESULT hr = SetWindowThemeAttribute(hwnd, (WINDOWTHEMEATTRIBUTETYPE)kind, (void *)data, size);
    line("%s: %08lx", what, hr);
}
static void theme()
{
    HWND top = CreateWindowExA(0, "STATIC", "nana", WS_OVERLAPPEDWINDOW, 10, 10, 300, 200, 0, 0, 0, 0);
    HWND inside = CreateWindowExA(0, "STATIC", "in", WS_CHILD, 0, 0, 30, 20, top, 0, 0, 0);
    DWORD options[4] = {3, 3, 0, 0};
    line("themed %d", IsAppThemed());
    attribute("options", top, 1, options, 8);
    attribute("a child", inside, 1, options, 8);
    attribute("size 0", top, 1, options, 0);
    attribute("size 4", top, 1, options, 4);
    attribute("size 7", top, 1, options, 7);
    attribute("size 12", top, 1, options, 12);
    attribute("kind 0", top, 0, options, 8);
    attribute("kind 2", top, 2, options, 8);
    attribute("no window", 0, 1, options, 8);
    attribute("a window gone", (HWND)0x1234, 1, options, 8);
    attribute("the desktop", GetDesktopWindow(), 1, options, 8);
    options[0] = options[1] = 0x10;
    attribute("an unknown bit", top, 1, options, 8);
    options[0] = 0x10, options[1] = 3;
    attribute("an unknown bit outside the mask", top, 1, options, 8);
    options[0] = 3, options[1] = 0;
    attribute("no mask", top, 1, options, 8);
}

/* ── How the C runtime ends a program ────────────────────────────── */

typedef void(__cdecl *Handler)(int);
static void __cdecl on_abort(int s) { line("SIGABRT's handler %d", s); }
static void aborting(int how)
{
    HMODULE crt = LoadLibraryA("ucrtbase.dll");
    void(__cdecl * end)() = (void(__cdecl *)())GetProcAddress(crt, "abort");
    void(__cdecl * terminate_it)() = (void(__cdecl *)())GetProcAddress(crt, "terminate");
    unsigned(__cdecl * behave)(unsigned, unsigned) = (unsigned(__cdecl *)(unsigned, unsigned))GetProcAddress(crt, "_set_abort_behavior");
    Handler(__cdecl * catch_it)(int, Handler) = (Handler(__cdecl *)(int, Handler))GetProcAddress(crt, "signal");
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    if (how & 1)
        catch_it(22, on_abort);
    if (how & 2)
        line("behaviour before %x", behave(0, 2));
    if (how & 4)
        terminate_it();
    end();
}

int main(int argc, char **argv)
{
    const char *s = argc > 1 ? argv[1] : "";
    setvbuf(stdout, 0, _IONBF, 0);
    if (!strcmp(s, "affinity")) affinity();
    else if (!strcmp(s, "child")) child();
    else if (!strcmp(s, "streams")) streams();
    else if (!strncmp(s, "stream", 6)) stream(s[6] - '0');
    else if (!strcmp(s, "compress1")) compress1();
    else if (!strcmp(s, "headers")) headers();
    else if (!strcmp(s, "compress2")) compress2();
    else if (!strcmp(s, "levels")) levels();
    else if (!strcmp(s, "packed") && argc > 2) from_otw(argv[2]);
    else if (!strcmp(s, "pack") && argc > 2) to_otw(argv[2]);
    else if (!strcmp(s, "shell")) shell();
    else if (!strcmp(s, "foreground")) foreground();
    else if (!strcmp(s, "winrt")) winrt();
    else if (!strcmp(s, "agile")) agile();
    else if (!strcmp(s, "failfast")) failfast();
    else if (!strcmp(s, "theme")) theme();
    else if (!strncmp(s, "abort", 5)) aborting(s[5] - '0');
    else line("no section %s", s);
    return 0;
}
