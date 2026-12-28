/* The KERNEL32 functions #2260 still lacked: what UpdateResource makes of
 * a PE file (its sections, directories, checksum, certificate table and
 * overlay), FoldString over the BMP, synchronization barriers,
 * QueueUserAPC2, GetWriteWatch, BuildCommDCB's grammar,
 * CompareObjectHandles, the *FromApp memory functions, DefineDosDevice,
 * SetVolumeMountPoint, HeapSummary, GetFileMUIInfo and
 * GetConsoleInputWaitHandle.
 *
 * `kern2260 SECTION` prints one section; every file it changes it built
 * itself. Numbers, codes and names of its own only.
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#pragma comment(lib, "user32.lib")
#pragma comment(lib, "advapi32.lib")

typedef unsigned char u8;
static char temp[MAX_PATH];
static HMODULE k32, kbase, nt;

static FARPROC find(const char *name)
{
    FARPROC p = GetProcAddress(k32, name);
    if (!p) p = GetProcAddress(kbase, name);
    if (!p) p = GetProcAddress(nt, name);
    return p;
}

static DWORD fnv(const u8 *p, DWORD n)
{
    DWORD h = 0x811C9DC5;
    while (n--) h = (h ^ *p++) * 0x01000193;
    return h;
}

static DWORD rd(const u8 *p) { return p[0] | p[1] << 8 | p[2] << 16 | (DWORD)p[3] << 24; }
static WORD rw(const u8 *p) { return (WORD)(p[0] | p[1] << 8); }
static void wd(u8 *p, DWORD v) { p[0] = (u8)v; p[1] = (u8)(v >> 8); p[2] = (u8)(v >> 16); p[3] = (u8)(v >> 24); }
static void ww(u8 *p, WORD v) { p[0] = (u8)v; p[1] = (u8)(v >> 8); }

/* ---- the PE files ---- */

struct base {
    const char *name;
    const char *sections;  /* T .text, D .data, B .bss (nothing in the file), R .rsrc, L .reloc */
    int x64;
    DWORD res;             /* the bytes of .rsrc's one resource (type 10, name 1, 0x409) */
    DWORD overlay;
    DWORD checksum;        /* 0 none, 1 the right one, else this value */
    DWORD cert;            /* a certificate table of this many bytes, last */
    DWORD headers;         /* SizeOfHeaders */
    DWORD align;           /* FileAlignment */
    int debug;             /* a debug directory in .data, its data at: 1 the last section's start, 2 the overlay's, 3 .data's own 0x40 */
    int symbols;           /* PointerToSymbolTable: the end of the sections */
    int inside;            /* the resource directory is in .data, there is no .rsrc */
    int del;               /* bDeleteExistingResources */
    const char *ops;
};

static u8 image[0x40000];

static DWORD up(DWORD v, DWORD a) { return (v + a - 1) / a * a; }

static DWORD checksum_of(const u8 *p, DWORD n, DWORD at)
{
    DWORD sum = 0, i;
    for (i = 0; i < n; i += 2) {
        WORD w = i + 1 < n ? rw(p + i) : p[i];
        if (i == at || i == at + 2) w = 0;
        sum += w;
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    sum = (sum & 0xFFFF) + (sum >> 16);
    return sum + n;
}

/* One resource: type 10, name 1, language 0x409, `size` bytes of 0xA0 + i. */
static DWORD rsrc(u8 *p, DWORD va, DWORD size)
{
    DWORD i;
    memset(p, 0, 0x58);
    ww(p + 14, 1); wd(p + 16, 10); wd(p + 20, 0x80000018);
    ww(p + 0x18 + 14, 1); wd(p + 0x18 + 16, 1); wd(p + 0x18 + 20, 0x80000030);
    ww(p + 0x30 + 14, 1); wd(p + 0x30 + 16, 0x409); wd(p + 0x30 + 20, 0x48);
    wd(p + 0x48, va + 0x58); wd(p + 0x4C, size);
    for (i = 0; i < size; i++) p[0x58 + i] = (u8)(0xA0 + i);
    return 0x58 + size;
}

static DWORD build(const struct base *b)
{
    DWORD headers = b->headers ? b->headers : 0x400, align = b->align ? b->align : 0x200;
    DWORD opt = 0x80 + 24, dirs = opt + (b->x64 ? 112 : 96), table = dirs + 128;
    DWORD raw = headers, va = 0x1000, i, k, n = (DWORD)strlen(b->sections), last = 0, data = 0;
    memset(image, 0, sizeof image);
    image[0] = 'M'; image[1] = 'Z'; wd(image + 0x3C, 0x80);
    wd(image + 0x80, 0x4550);
    ww(image + 0x84, b->x64 ? 0x8664 : 0x14C); ww(image + 0x86, (WORD)n); wd(image + 0x88, 0x5F000000);
    ww(image + 0x94, b->x64 ? 240 : 224); ww(image + 0x96, b->x64 ? 0x22 : 0x102);
    ww(image + opt, b->x64 ? 0x20B : 0x10B); image[opt + 2] = 14;
    wd(image + opt + 16, 0x1000); wd(image + opt + 20, 0x1000);
    if (b->x64) { wd(image + opt + 24, 0x40000000); wd(image + opt + 28, 1); }
    else { wd(image + opt + 24, 0x2000); wd(image + opt + 28, 0x400000); }
    wd(image + opt + 32, 0x1000); wd(image + opt + 36, align);
    ww(image + opt + 40, 6); ww(image + opt + 48, 6);
    wd(image + opt + 60, headers); ww(image + opt + 68, 3);
    wd(image + opt + 72, 0x100000);
    if (b->x64) { wd(image + opt + 80, 0x1000); wd(image + opt + 88, 0x100000); wd(image + opt + 96, 0x1000); wd(image + opt + 108, 16); }
    else { wd(image + opt + 76, 0x1000); wd(image + opt + 80, 0x100000); wd(image + opt + 84, 0x1000); wd(image + opt + 92, 16); }
    for (i = 0; i < n; i++) {
        u8 *s = image + table + 40 * i;
        const char *name = ""; DWORD vs = 0, size = 0, flags = 0;
        switch (b->sections[i]) {
        case 'T': name = ".text"; vs = 0x123; size = 0x123; flags = 0x60000020; break;
        case 'D': name = ".data"; vs = 0x1800; size = 0x300; flags = 0xC0000040; data = raw; break;
        case 'B': name = ".bss"; vs = 0x900; size = 0; flags = 0xC0000080; break;
        case 'L': name = ".reloc"; vs = 0xC; size = 0xC; flags = 0x42000040; break;
        case 'R': name = ".rsrc"; flags = 0x40000040; break;
        }
        if (size) {
            for (k = 0; k < size; k++) image[raw + k] = (u8)(31 * (i + 1) + k);
            last = raw;
        }
        if (b->sections[i] == 'R') {
            vs = size = rsrc(image + raw, va, b->res);
            wd(image + dirs + 16, va); wd(image + dirs + 20, vs);
        }
        if (b->sections[i] == 'L') {
            wd(image + raw, 0x1000); wd(image + raw + 4, 0xC); wd(image + raw + 8, 0);
            wd(image + dirs + 40, va); wd(image + dirs + 44, 0xC);
        }
        if (b->sections[i] == 'D' && b->inside) {
            wd(image + dirs + 16, va + 0x100); wd(image + dirs + 20, rsrc(image + raw + 0x100, va + 0x100, b->res));
        }
        if (b->sections[i] == 'D' && b->debug) {
            memset(image + raw, 0, 28);
            wd(image + dirs + 48, va); wd(image + dirs + 52, 28);
        }
        strcpy((char *)s, name);
        wd(s + 8, vs); wd(s + 12, va); wd(s + 16, up(size, align)); wd(s + 20, size ? raw : 0); wd(s + 36, flags);
        if (flags & 0x20) wd(image + opt + 4, up(size, align));
        if (flags & 0x40) wd(image + opt + 8, rd(image + opt + 8) + up(size, align));
        if (flags & 0x80) wd(image + opt + 12, up(vs, align));
        raw += up(size, align);
        va += up(vs, 0x1000);
    }
    wd(image + opt + 56, va);
    if (b->debug) { wd(image + data + 12, 2); wd(image + data + 16, 0x10); wd(image + data + 20, 0); wd(image + data + 24, b->debug == 1 ? last : b->debug == 2 ? raw : data + 0x40); }
    if (b->symbols) { wd(image + 0x8C, raw); wd(image + 0x90, 1); }
    for (i = 0; i < b->overlay; i++) image[raw + i] = (u8)(0x55 + i);
    raw += b->overlay;
    if (b->cert) {
        raw = up(raw, 8);
        wd(image + dirs + 32, raw); wd(image + dirs + 36, b->cert);
        wd(image + raw, b->cert); ww(image + raw + 4, 0x200); ww(image + raw + 6, 2);
        for (i = 8; i < b->cert; i++) image[raw + i] = (u8)(0xC0 + i);
        raw += b->cert;
    }
    if (b->checksum) wd(image + opt + 64, b->checksum == 1 ? checksum_of(image, raw, opt + 64) : b->checksum);
    return raw;
}

static void store(const char *path, const u8 *p, DWORD n)
{
    DWORD wrote;
    HANDLE f = CreateFileA(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(f, p, n, &wrote, NULL);
    CloseHandle(f);
}

static u8 after[0x80000];
static DWORD load(const char *path)
{
    DWORD got = 0;
    HANDLE f = CreateFileA(path, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    if (f == INVALID_HANDLE_VALUE) return 0;
    ReadFile(f, after, sizeof after, &got, NULL);
    CloseHandle(f);
    return got;
}

static LPCWSTR id(const char *text, WCHAR *room)
{
    int i;
    if (text[0] >= '0' && text[0] <= '9') return MAKEINTRESOURCEW(atoi(text));
    for (i = 0; text[i]; i++) room[i] = (u8)text[i];
    room[i] = 0;
    return room;
}

/* `+TYPE/NAME/LANG:SIZE` sets SIZE bytes of (first letter of NAME + i),
 * `-TYPE/NAME/LANG` deletes, `!...:SIZE` sets with no data. */
static void operate(HANDLE update, const char *ops)
{
    static u8 bytes[0x8000];
    char op[128], *type, *name, *lang, *size;
    WCHAR tw[64], nw[64];
    DWORD i, n;
    BOOL ok;
    while (*ops && *ops != '|') {
        const char *end = strchr(ops, ' ');
        size_t len = end ? (size_t)(end - ops) : strlen(ops);
        memcpy(op, ops, len); op[len] = 0;
        ops += len + (end != NULL);
        printf(" %s", op);
        type = op + 1; name = strchr(type, '/'); *name++ = 0; lang = strchr(name, '/'); *lang++ = 0; size = strchr(lang, ':');
        n = size ? strtoul(size + 1, NULL, 0) : 0;
        for (i = 0; i < n; i++) bytes[i] = (u8)(name[0] + i);
        SetLastError(0xBEEF);
        ok = UpdateResourceW(update, id(type, tw), id(name, nw), (WORD)strtoul(lang, NULL, 16), op[0] == '+' ? bytes : NULL, n);
        printf("=%d/%lu", ok, GetLastError());
    }
}

static void tree(const u8 *root, DWORD at, int depth)
{
    DWORD i, n = rw(root + at + 12) + rw(root + at + 14);
    printf("{%lX %lX %X %X %X", rd(root + at), rd(root + at + 4), rw(root + at + 8), rw(root + at + 12), rw(root + at + 14));
    for (i = 0; i < n; i++) {
        DWORD name = rd(root + at + 16 + 8 * i), to = rd(root + at + 20 + 8 * i);
        printf(" ");
        if (name & 0x80000000) {
            DWORD s = name & 0x7FFFFFFF, k, len = rw(root + s);
            printf("%lX\"", s);
            for (k = 0; k < len; k++) printf("%c", root[s + 2 + 2 * k]);
            printf("\"");
        } else printf("%lX", name);
        printf("@%lX", to & 0x7FFFFFFF);
        if (to & 0x80000000) tree(root, to & 0x7FFFFFFF, depth + 1);
        else printf("(%lX %lX %lX %lX)", rd(root + to), rd(root + to + 4), rd(root + to + 8), rd(root + to + 12));
    }
    printf("}");
}

static void show(const char *name, DWORD before)
{
    char path[MAX_PATH];
    DWORD n, i, opt = 0x80 + 24, dirs, table, count, end = 0, sum;
    lstrcpyA(path, temp); lstrcatA(path, "k2260.dll");
    n = load(path);
    if (!n) { printf("upd %s gone\n", name); return; }
    dirs = opt + (rw(after + opt) == 0x20B ? 112 : 96); table = dirs + 128; count = rw(after + 0x86);
    sum = checksum_of(after, n, opt + 64);
    printf("upd %s size %lX was %lX hash %08lX checksum %lX right %d\n", name, n, before, fnv(after, n), rd(after + opt + 64), sum == rd(after + opt + 64));
    printf("upd %s headers", name);
    for (i = 0; i < 0x400; i += 4) {
        if (rd(after + i) != rd(image + i)) printf(" %lX:%lX>%lX", i, rd(image + i), rd(after + i));
    }
    printf("\n");
    for (i = 0; i < count; i++) {
        u8 *s = after + table + 40 * i;
        DWORD raw = rd(s + 20), size = rd(s + 16);
        printf("upd %s section %.8s va %lX vs %lX raw %lX rs %lX flags %lX hash %08lX\n", name, s, rd(s + 12), rd(s + 8), raw, size, rd(s + 36), raw + size <= n ? fnv(after + raw, size) : 0);
        if (size && raw + size > end) end = raw + size;
    }
    if (n > end) printf("upd %s after the sections %lX hash %08lX\n", name, n - end, fnv(after + end, n - end));
    if (rd(after + dirs + 16)) {
        DWORD va = rd(after + dirs + 16);
        for (i = 0; i < count; i++) {
            u8 *s = after + table + 40 * i;
            if (va >= rd(s + 12) && va < rd(s + 12) + max(rd(s + 8), rd(s + 16))) {
                printf("upd %s tree %lX ", name, rd(after + dirs + 20));
                tree(after + rd(s + 20) + va - rd(s + 12), 0, 0);
                printf("\n");
                break;
            }
        }
    }
}

static const struct base bases[] = {
    {"new32", "TDL", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"new64", "TDL", 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"newlast", "TD", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"newbss", "TDBL", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"newbig", "TDL", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:0x1801"},
    {"newtight", "TDL", 0, 0, 0, 0, 0, 0x200, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"newtight4", "TDBL", 0, 0, 0, 0, 0, 0x400, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"last", "TDR", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"lastraw", "TDR", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x300"},
    {"lastpage", "TDR", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"reloc", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"relocraw", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x300"},
    {"relocpage", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"relocpage64", "TDRL", 1, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"middle", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"middleraw", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x300"},
    {"middlepage", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"middlenoreloc", "TRD", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"middlebss", "TRBL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x300"},
    {"relocfirst", "TLR", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"relocfirstnew", "TLD", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"shrink", "TDRL", 0, 0x2400, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:4"},
    {"shrinklast", "TDR", 0, 0x2400, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:4"},
    {"shrinkmiddle", "TRDL", 0, 0x2400, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:4"},
    {"deleteall", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "-10/1/409"},
    {"deletealllast", "TDR", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "-10/1/409"},
    {"deleteflag", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 1, "+10/5/409:5"},
    {"deleteflagonly", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 1, ""},
    {"nothing", "TDRL", 0, 100, 0, 1, 0, 0, 0, 0, 0, 0, 0, ""},
    {"nothingnew", "TDL", 0, 0, 5, 0, 0, 0, 0, 0, 0, 0, 0, ""},
    {"overlay", "TDRL", 0, 100, 37, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"overlaybig", "TDRL", 0, 100, 37, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"overlaylast", "TDR", 0, 100, 37, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"overlaynew", "TDL", 0, 0, 37, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:7"},
    {"overlayshrink", "TDRL", 0, 0x2400, 37, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:4"},
    {"overlaylong", "TDRL", 0, 100, 0x1235, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"checksum", "TDRL", 0, 100, 0, 1, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"checksumbig", "TDRL", 0, 100, 0, 1, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"checksumwrong", "TDRL", 0, 100, 0, 0x12345, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"checksumoverlay", "TDRL", 0, 100, 37, 1, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"cert", "TDRL", 0, 100, 0, 1, 0x30, 0, 0, 0, 0, 0, 0, "+10/2/409:9"},
    {"certbig", "TDRL", 0, 100, 0, 0, 0x30, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"certoverlay", "TDRL", 0, 100, 37, 0, 0x30, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"debug", "TDRL", 0, 100, 0, 0, 0, 0, 0, 1, 0, 0, 0, "+10/2/409:0x1300"},
    {"symbols", "TDRL", 0, 100, 37, 0, 0, 0, 0, 0, 1, 0, 0, "+10/2/409:0x1300"},
    {"align", "TDRL", 0, 100, 37, 0, 0, 0x1000, 0x1000, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"inside", "TDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 1, 0, "+10/2/409:9"},
    {"insidelast", "TD", 0, 100, 0, 0, 0, 0, 0, 0, 0, 1, 0, "+10/2/409:9"},
    {"order", "TDL", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+16/1/409:6 +ZED/b/0:3 +3/2/409:8 +alpha/Q/409:1 +3/1/415:4 +3/1/409:5 +ZED/a/0:2 +ZED/7/0:2 +10/#12/0:2 +#24/1/0:9 +3/1/0:4 +Alpha/q/409:3 +ALPHAB/long_name/409:3"},
    {"sizes", "TDL", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/0:1 +10/2/0:2 +10/3/0:3 +10/4/0:4 +10/5/0:5 +10/6/0:8 +10/7/0:9 +10/8/0:0"},
    {"replace", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/409:12"},
    {"twice", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:12 +10/2/409:3 +10/3/409:4 -10/3/409"},
    {"absent", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "-10/2/409 -11/1/409 -10/1/415 +10/2/415:3"},
    {"language", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/1/0:3 +10/1/FFFF:3 +10/1/7F:3"},
    {"nodata", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "!10/2/409:5 +10/3/409:0 !10/1/409:0"},
    {"zero", "TDRL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+0/1/409:5 +10/0/409:5"},
    {"seven", "TTTTTTTL", 0, 0, 0, 0, 0, 0x2C0, 0x40, 0, 0, 0, 0, "+10/1/409:7"},
    /* The second round's. `|` ends one update and begins the next. */
    {"debugdata", "TDRL", 0, 100, 0, 0, 0, 0, 0, 3, 0, 0, 0, "+10/2/409:0x1300"},
    {"debugmoved", "TRDL", 0, 100, 0, 0, 0, 0, 0, 3, 0, 0, 0, "+10/2/409:0x300"},
    {"debugoverlay", "TDRL", 0, 100, 37, 0, 0, 0, 0, 2, 0, 0, 0, "+10/2/409:0x1300"},
    {"debugoverlaysame", "TDRL", 0, 100, 37, 0, 0, 0, 0, 2, 0, 0, 0, "+10/2/409:9"},
    {"debugtight", "TDL", 0, 0, 0, 0, 0, 0x200, 0, 3, 0, 0, 0, "+10/1/409:7"},
    {"middlethree", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x300 +10/3/409:0x1300 +10/4/409:0x20"},
    {"middlefits", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0xF10"},
    {"middleover", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0xF40"},
    {"middlefirst", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+9/1/409:0x1300"},
    {"middleagain", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300 | +10/3/409:5"},
    {"middleagainbig", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300 | +10/3/409:0x2000"},
    {"middleundo", "TRDL", 0, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300 | -10/2/409"},
    {"middle64", "TRDL", 1, 100, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+10/2/409:0x1300"},
    {"names", "TDL", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, "+AAA/AAA/0:1 +BBB/AAA/0:1 +BBB/BBB/0:1"},
};

static void upd(void)
{
    char path[MAX_PATH], other[MAX_PATH];
    HANDLE update, second, f;
    HMODULE module;
    DWORD n, i, e;
    BOOL ok;
    WIN32_FIND_DATAA found;
    lstrcpyA(path, temp); lstrcatA(path, "k2260.dll");
    for (i = 0; i < sizeof bases / sizeof bases[0]; i++) {
        const struct base *b = &bases[i];
        n = build(b);
        store(path, image, n);
        printf("upd %s built %s x64 %d res %lX overlay %lX checksum %lX cert %lX headers %lX align %lX debug %d symbols %d inside %d del %d hash %08lX\n", b->name, b->sections, b->x64, b->res, b->overlay, b->checksum, b->cert, b->headers, b->align, b->debug, b->symbols, b->inside, b->del, fnv(image, n));
        SetLastError(0xBEEF);
        update = BeginUpdateResourceA(path, b->del);
        printf("upd %s ops begin=%d/%lu", b->name, update != NULL, GetLastError());
        if (update) {
            const char *more = b->ops;
            for (;;) {
                operate(update, more);
                SetLastError(0xBEEF);
                ok = EndUpdateResourceA(update, FALSE);
                printf(" end=%d/%lu", ok, GetLastError());
                more = strchr(more, '|');
                if (!more) break;
                more += 2;
                update = BeginUpdateResourceA(path, FALSE);
                printf(" |");
            }
        }
        printf("\n");
        show(b->name, n);
        module = LoadLibraryExA(path, NULL, LOAD_LIBRARY_AS_IMAGE_RESOURCE);
        printf("upd %s loads %d\n", b->name, module != NULL);
        if (module) FreeLibrary(module);
        DeleteFileA(path);
    }
    /* The calls' errors. */
    n = build(&bases[10]);
    store(path, image, n);
    SetFileAttributesA(path, FILE_ATTRIBUTE_READONLY);
    SetLastError(0xBEEF); update = BeginUpdateResourceA(path, FALSE); e = GetLastError();
    printf("err readonly begin=%d/%lu", update != NULL, e);
    if (update) {
        SetLastError(0xBEEF); ok = UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(2), 0, "ab", 2); printf(" update=%d/%lu", ok, GetLastError());
        SetLastError(0xBEEF); ok = EndUpdateResourceA(update, FALSE); printf(" end=%d/%lu", ok, GetLastError());
    }
    printf("\n");
    SetFileAttributesA(path, FILE_ATTRIBUTE_NORMAL);
    f = CreateFileA(path, GENERIC_READ, 0, NULL, OPEN_EXISTING, 0, NULL);
    SetLastError(0xBEEF); update = BeginUpdateResourceA(path, FALSE);
    printf("err locked begin=%d/%lu\n", update != NULL, GetLastError());
    if (update) EndUpdateResourceA(update, TRUE);
    CloseHandle(f);
    f = CreateFileA(path, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    SetLastError(0xBEEF); update = BeginUpdateResourceA(path, FALSE);
    printf("err read-open begin=%d/%lu", update != NULL, GetLastError());
    if (update) {
        SetLastError(0xBEEF); ok = UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(2), 0, "ab", 2); printf(" update=%d/%lu", ok, GetLastError());
        SetLastError(0xBEEF); ok = EndUpdateResourceA(update, FALSE); printf(" end=%d/%lu", ok, GetLastError());
    }
    printf("\n");
    CloseHandle(f);
    /* Two updates at once, and a file that is gone at the end. */
    SetLastError(0xBEEF); update = BeginUpdateResourceA(path, FALSE); printf("err two first=%d/%lu", update != NULL, GetLastError());
    SetLastError(0xBEEF); second = BeginUpdateResourceA(path, FALSE); printf(" second=%d/%lu", second != NULL, GetLastError());
    f = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 7, NULL, OPEN_EXISTING, 0, NULL);
    printf(" opens=%d", f != INVALID_HANDLE_VALUE);
    if (f != INVALID_HANDLE_VALUE) CloseHandle(f);
    UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(2), 0, "ab", 2);
    if (second) UpdateResourceA(second, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(3), 0, "abc", 3);
    SetLastError(0xBEEF); ok = EndUpdateResourceA(update, FALSE); printf(" end=%d/%lu", ok, GetLastError());
    if (second) { SetLastError(0xBEEF); ok = EndUpdateResourceA(second, FALSE); printf(" end=%d/%lu", ok, GetLastError()); }
    printf("\n");
    show("two", n);
    store(path, image, n);
    update = BeginUpdateResourceA(path, FALSE);
    UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(2), 0, "ab", 2);
    ok = DeleteFileA(path); printf("err gone deleted=%d", ok);
    SetLastError(0xBEEF); ok = EndUpdateResourceA(update, FALSE); printf(" end=%d/%lu there=%d\n", ok, GetLastError(), GetFileAttributesA(path) != INVALID_FILE_ATTRIBUTES);
    store(path, image, n);
    update = BeginUpdateResourceA(path, FALSE);
    SetLastError(0xBEEF); ok = EndUpdateResourceA(update, FALSE); printf("err ended first=%d/%lu\n", ok, GetLastError());
    /* Is the file written in place or replaced? */
    {
        BY_HANDLE_FILE_INFORMATION one, two;
        f = CreateFileA(path, 0, 7, NULL, OPEN_EXISTING, 0, NULL); GetFileInformationByHandle(f, &one); CloseHandle(f);
        update = BeginUpdateResourceA(path, FALSE);
        UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(2), 0, "ab", 2);
        EndUpdateResourceA(update, FALSE);
        f = CreateFileA(path, 0, 7, NULL, OPEN_EXISTING, 0, NULL); GetFileInformationByHandle(f, &two); CloseHandle(f);
        printf("err same file %d\n", one.nFileIndexLow == two.nFileIndexLow && one.nFileIndexHigh == two.nFileIndexHigh);
    }
    lstrcpyA(other, temp); lstrcatA(other, "RCX*.tmp");
    f = FindFirstFileA(other, &found);
    printf("err leftover %d\n", f != INVALID_HANDLE_VALUE);
    DeleteFileA(path);
    /* What is no image. */
    memset(image, 0, 0x400);
    image[0] = 'M'; image[1] = 'Z';
    {
        static const DWORD sizes[] = {0, 1, 0x3F, 0x40, 0x400};
        for (i = 0; i < 5; i++) {
            store(path, image, sizes[i]);
            SetLastError(0xBEEF); update = BeginUpdateResourceA(path, FALSE);
            printf("err dos %lX begin=%d/%lu\n", sizes[i], update != NULL, GetLastError());
            if (update) EndUpdateResourceA(update, TRUE);
        }
        wd(image + 0x3C, 0x80); ww(image + 0x80, 0x454E);
        store(path, image, 0x400);
        SetLastError(0xBEEF); update = BeginUpdateResourceA(path, FALSE);
        printf("err ne begin=%d/%lu\n", update != NULL, GetLastError());
        if (update) EndUpdateResourceA(update, TRUE);
        wd(image + 0x80, 0x4550);
        store(path, image, 0x400);
        SetLastError(0xBEEF); update = BeginUpdateResourceA(path, FALSE);
        printf("err emptype begin=%d/%lu", update != NULL, GetLastError());
        SetLastError(0xBEEF); ok = UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(2), 0, "ab", 2); printf(" update=%d/%lu", ok, GetLastError());
        SetLastError(0xBEEF); ok = EndUpdateResourceA(update, FALSE); printf(" end=%d/%lu\n", ok, GetLastError());
    }
    DeleteFileA(path);
    SetLastError(0xBEEF); update = BeginUpdateResourceW(NULL, FALSE); printf("err noname begin=%d/%lu\n", update != NULL, GetLastError());
    SetLastError(0xBEEF); update = BeginUpdateResourceA(temp, FALSE); printf("err folder begin=%d/%lu\n", update != NULL, GetLastError());
    /* A program with an icon and a version added still runs. */
    GetModuleFileNameA(NULL, other, MAX_PATH);
    lstrcpyA(path, temp); lstrcatA(path, "k2260.exe");
    CopyFileA(other, path, FALSE);
    update = BeginUpdateResourceA(path, FALSE);
    UpdateResourceA(update, MAKEINTRESOURCEA(10), MAKEINTRESOURCEA(2), 0, image, 0x3000);
    EndUpdateResourceA(update, FALSE);
    {
        STARTUPINFOA si; PROCESS_INFORMATION pi; char line[MAX_PATH + 16];
        memset(&si, 0, sizeof si); si.cb = sizeof si;
        wsprintfA(line, "\"%s\" child", path);
        fflush(stdout);
        if (CreateProcessA(path, line, NULL, NULL, FALSE, 0, NULL, NULL, &si, &pi)) {
            WaitForSingleObject(pi.hProcess, 30000); GetExitCodeProcess(pi.hProcess, &e);
            printf("err program ran, exit %lu\n", e);
        } else printf("err program did not start %lu\n", GetLastError());
    }
    DeleteFileA(path);
}

/* ---- FoldString ---- */

static void fold_table(DWORD flags, const char *name)
{
    DWORD c, from = 0, to = 0, last = 0;
    WCHAR out[32], one[1];
    int n, i, run = 0;
    for (c = 1; c <= 0x10000; c++) {
        BOOL single = FALSE, changed = FALSE;
        if (c < 0x10000 && (c < 0xD800 || c > 0xDFFF)) {
            one[0] = (WCHAR)c;
            n = FoldStringW(flags, one, 1, out, 32);
            changed = n != 1 || out[0] != c;
            single = changed && n == 1;
        }
        /* Runs of one difference as FROM-LAST>TO, of one value as FROM-LAST=TO. */
        if (run && single && c == last + 1 && ((run != 2 && out[0] == to + (c - from)) || (run != 3 && out[0] == to))) {
            run = out[0] == to ? 2 : 3;
            last = c;
            continue;
        }
        if (run) printf(" %lX-%lX%c%lX", from, last, run == 2 ? '=' : '>', to);
        run = 0;
        if (single) { run = 1; from = last = c; to = out[0]; }
        else if (changed) {
            printf(" %lX:", c);
            for (i = 0; i < n; i++) printf("%s%X", i ? "," : "", out[i]);
        }
        if (c % 0x1000 == 0) printf("\nfold %s %lX", name, c);
    }
    printf("\n");
}

/* The characters above the BMP, as fold_table's lines: "fold pairs NAME". */
static void fold_pairs(DWORD flags, const char *name)
{
    DWORD c, from = 0, to = 0, last = 0, shown = 0;
    WCHAR out[32], two[2];
    int n, i, run = 0;
    printf("fold pairs %s", name);
    for (c = 0x10000; c <= 0x110000; c++) {
        BOOL single = FALSE, changed = FALSE;
        if (c < 0x110000) {
            two[0] = (WCHAR)(0xD800 + ((c - 0x10000) >> 10)); two[1] = (WCHAR)(0xDC00 + (c & 0x3FF));
            n = FoldStringW(flags, two, 2, out, 32);
            changed = n != 2 || out[0] != two[0] || out[1] != two[1];
            single = changed && n == 1;
        }
        if (run && single && c == last + 1 && ((run != 2 && out[0] == to + (c - from)) || (run != 3 && out[0] == to))) {
            run = out[0] == to ? 2 : 3;
            last = c;
            continue;
        }
        if (run) printf(" %lX-%lX%c%lX", from, last, run == 2 ? '=' : '>', to);
        run = 0;
        if (single) { run = 1; from = last = c; to = out[0]; }
        else if (changed) {
            printf(" %lX:", c);
            for (i = 0; i < n; i++) printf("%s%X", i ? "," : "", out[i]);
        }
        if (changed && ++shown % 200 == 0) printf("\nfold pairs %s", name);
    }
    printf("\n");
}

static void fold(void)
{
    typedef int (WINAPI *NORM)(int, LPCWSTR, int, LPWSTR, int);
    NORM norm = (NORM)find("NormalizeString");
    DWORD c, differs[2] = {0, 0}, shown = 0;
    WCHAR out[32], want[32], one[2];
    int n, m, i;
    printf("fold digits 0"); fold_table(MAP_FOLDDIGITS, "digits");
    printf("fold zone 0"); fold_table(MAP_FOLDCZONE, "zone");
    printf("fold ligatures 0"); fold_table(MAP_EXPAND_LIGATURES, "ligatures");
    fold_pairs(MAP_FOLDDIGITS, "digits");
    fold_pairs(MAP_FOLDCZONE, "zone");
    fold_pairs(MAP_EXPAND_LIGATURES, "ligatures");
    /* MAP_COMPOSITE against normalization form D. */
    for (c = 1; c < 0x10000; c++) {
        if (c >= 0xD800 && c <= 0xDFFF) continue;
        one[0] = (WCHAR)c; one[1] = 0;
        n = FoldStringW(MAP_COMPOSITE, one, 1, out, 32);
        if (n > 1 || (n == 1 && out[0] != c)) differs[1]++;
        m = norm(2, one, 1, want, 32);
        if (m <= 0) { want[0] = one[0]; m = 1; }
        if (n != m || memcmp(out, want, n * 2)) {
            differs[0]++;
            if (shown++ < 600) {
                printf("fold composite %lX:", c);
                for (i = 0; i < n; i++) printf("%s%X", i ? "," : "", out[i]);
                printf("\n");
            }
        }
    }
    printf("fold composite changes %lu, other than form D %lu\n", differs[1], differs[0]);
    /* The table (Hangul's syllables are arithmetic), and what MAP_PRECOMPOSED makes of each. */
    printf("fold apart");
    for (c = 1; c < 0x10000; c++) {
        if (c >= 0xAC00 && c <= 0xDFFF) continue;
        one[0] = (WCHAR)c;
        n = FoldStringW(MAP_COMPOSITE, one, 1, out, 32);
        if (n > 1 || (n == 1 && out[0] != c)) {
            if (shown++ % 100 == 99) printf("\nfold apart");
            printf(" %lX:", c);
            for (i = 0; i < n; i++) printf("%s%X", i ? "," : "", out[i]);
        }
    }
    printf("\nfold not together");
    for (c = 1; c < 0x10000; c++) {
        if (c >= 0xAC00 && c <= 0xDFFF) continue;
        one[0] = (WCHAR)c;
        n = FoldStringW(MAP_COMPOSITE, one, 1, out, 32);
        if (n < 1 || (n == 1 && out[0] == c)) continue;
        m = FoldStringW(MAP_PRECOMPOSED, out, n, want, 32);
        if (m != 1 || want[0] != c) {
            printf(" %lX:", c);
            for (i = 0; i < m; i++) printf("%s%X", i ? "," : "", want[i]);
        }
    }
    printf("\n");
    /* The marks' order: a mark after which a lower one is put before it. By how many of these marks (one of each combining class Unicode has in the BMP, lowest first) go before it. */
    {
        static const WCHAR marks[] = {0x0334, 0x093C, 0x3099, 0x094D, 0x05B0, 0x05B1, 0x05B2, 0x05B3, 0x05B4, 0x05B5, 0x05B6, 0x05B7, 0x05B8, 0x05B9, 0x05BB, 0x05BC, 0x05BD, 0x05BF, 0x05C1, 0x05C2, 0xFB1E, 0x064B, 0x064C, 0x064D, 0x064E, 0x064F, 0x0650, 0x0651, 0x0652, 0x0670, 0x0711, 0x0C55, 0x0C56, 0x0E38, 0x0E48, 0x0EB8, 0x0EC8, 0x0F71, 0x0F72, 0x0F74, 0x0321, 0x1DCE, 0x031B, 0x1DFA, 0x0316, 0x059A, 0x302E, 0x1D16, 0x05AE, 0x0301, 0x0315, 0x035C, 0x035D, 0x0345};
        const int count = sizeof marks / sizeof marks[0];
        WCHAR three[3];
        int from = 0, level = -1, now;
        printf("fold order");
        for (c = 0x300; c <= 0x10000; c++) {
            now = -1;
            if (c < 0xD800 || (c > 0xDFFF && c < 0xFDD0)|| (c > 0xFDEF && c < 0xFFFE)) {
                one[0] = (WCHAR)c;
                if (FoldStringW(MAP_COMPOSITE, one, 1, out, 32) == 1 && out[0] == c) {
                    BOOL mark;
                    now = 0;
                    three[0] = 'x'; three[1] = (WCHAR)c;
                    for (i = 0; i < count; i++) {
                        three[2] = marks[i];
                        n = FoldStringW(MAP_COMPOSITE, three, 3, out, 32);
                        now += n == 3 && marks[i] != c && out[1] == marks[i] && out[2] == c;
                    }
                    three[1] = 0x0345; three[2] = (WCHAR)c;
                    n = FoldStringW(MAP_COMPOSITE, three, 3, out, 32);
                    mark = now > 0 || (n == 3 && out[1] == c && c != 0x0345);
                    if (!mark) now = -1;
                }
            }
            if (now != level) {
                if (level >= 0) printf(" %X-%lX=%d", from, c - 1, level);
                from = c; level = now;
            }
        }
        printf("\n");
    }
    {
        static const struct { DWORD flags; const WCHAR *text; int count; int room; } cases[] = {
            {0x90, L"\x2460\xFF11", 2, 9}, {0xC0, L"\x00E9\x0661", 2, 9}, {0xA0, L"e\x0301\x0661", 3, 9}, {0x2080, L"\x00C6\x0661", 2, 9},
            {0x2020, L"\x00C6", 1, 9}, {0x2040, L"\x00C6", 1, 9}, {0x20, L"a\x0301\x0323z", 4, 9}, {0x20, L"\x0301" L"e\x0301", 3, 9}, {0x40, L"\x1EA5", 1, 9},
            {0x80, L"a\0b", 3, 9}, {0x80, L"abc", -2, 9}, {0x80, L"abc", 3, -1}, {0x100, L"abc", 3, 9}, {0x40, L"\xAC01", 1, 9}, {0x20, L"\x1100\x1161", 2, 9}, {0xB0, L"\xFF11", 1, 9},
            {0x90, L"\x2474", 1, 9}, {0x30, L"\xFF76\xFF9E", 2, 9}, {0x50, L"\x01C4", 1, 9}, {0x2010, L"\x01C4\xFF21", 2, 9}, {0x50, L"\x1E9B", 1, 9}, {0x20, L"\x1E9B\x0323", 2, 9}, {0x40, L"\xD834\xDD5E", 2, 9}, {0x20, L"\x0958", 1, 9}, {0x40, L"\xD800z", 2, 9}, {0x20, L"\xD800z", 2, 9}, {0x10, L"\xD835\xDC00", 2, 9}, {0x80, L"\xD835\xDFCE", 2, 9},
        };
        for (i = 0; i < 28; i++) {
            memset(out, 0x23, sizeof out); SetLastError(0xBEEF);
            n = FoldStringW(cases[i].flags, cases[i].text, cases[i].count, out, cases[i].room);
            printf("fold case %d %lX: %d error %lu", i, cases[i].flags, n, GetLastError());
            for (m = 0; m < 6; m++) printf(" %X", out[m]);
            printf("\n");
        }
    }
}

/* ---- barriers ---- */

typedef BOOL (WINAPI *INITB)(LPSYNCHRONIZATION_BARRIER, LONG, LONG);
typedef BOOL (WINAPI *ENTERB)(LPSYNCHRONIZATION_BARRIER, DWORD);
typedef BOOL (WINAPI *DELB)(LPSYNCHRONIZATION_BARRIER);
static INITB initb; static ENTERB enterb; static DELB delb;
static SYNCHRONIZATION_BARRIER gate;
static LONG winners, losers, order;
static DWORD WINAPI party(void *flags)
{
    int i;
    for (i = 0; i < 100; i++) {
        if (enterb(&gate, (DWORD)(ULONG_PTR)flags)) InterlockedIncrement(&winners);
        else InterlockedIncrement(&losers);
    }
    return 0;
}
static DWORD WINAPI early(void *unused)
{
    BOOL first;
    (void)unused;
    SetLastError(0xBEEF);
    first = enterb(&gate, 0);
    printf("bar early %d error %lu after %ld\n", first, GetLastError(), order);
    return 0;
}

static void bar(void)
{
    static const LONG counts[] = {1, 0, -1, 2, 0x7FFFFFFF, 0x10000, 0x7FFF};
    static const DWORD flags[] = {0, 1, 2, 4, 7};
    LONG (WINAPI *rtl_init)(void *, ULONG, ULONG) = (void *)find("RtlInitBarrier");
    BOOLEAN (WINAPI *rtl_enter)(void *, ULONG) = (void *)find("RtlBarrier");
    LONG (WINAPI *rtl_delete)(void *) = (void *)find("RtlDeleteBarrier");
    HANDLE threads[4], t;
    DWORD i, k;
    BOOL ok;
    initb = (INITB)find("InitializeSynchronizationBarrier"); enterb = (ENTERB)find("EnterSynchronizationBarrier"); delb = (DELB)find("DeleteSynchronizationBarrier");
    printf("bar size %u rtl %d %d %d\n", (unsigned)sizeof gate, rtl_init != NULL, rtl_enter != NULL, rtl_delete != NULL);
    for (i = 0; i < 7; i++) {
        memset(&gate, 0xCC, sizeof gate); SetLastError(0xBEEF);
        ok = initb(&gate, counts[i], -1);
        printf("bar init %ld: %d error %lu wrote %d\n", counts[i], ok, GetLastError(), ((u8 *)&gate)[0] != 0xCC || ((u8 *)&gate)[4] != 0xCC);
    }
    for (i = 0; i < 4; i++) {
        static const LONG spins[] = {0, 2000, -2, 0x7FFFFFFF};
        SetLastError(0xBEEF);
        ok = initb(&gate, 1, spins[i]);
        printf("bar spin %ld: %d error %lu\n", spins[i], ok, GetLastError());
    }
    initb(&gate, 1, -1);
    for (i = 0; i < 5; i++) {
        SetLastError(0xBEEF);
        ok = enterb(&gate, flags[i]);
        printf("bar enter %lX: %d error %lu\n", flags[i], ok, GetLastError());
    }
    SetLastError(0xBEEF); ok = delb(&gate); printf("bar delete %d error %lu\n", ok, GetLastError());
    for (i = 0; i < 3; i++) {
        winners = losers = 0;
        initb(&gate, 4, -1);
        for (k = 0; k < 4; k++) threads[k] = CreateThread(NULL, 0, party, (void *)(ULONG_PTR)flags[i], 0, NULL);
        WaitForMultipleObjects(4, threads, TRUE, INFINITE);
        for (k = 0; k < 4; k++) CloseHandle(threads[k]);
        printf("bar party %lX: winners %ld losers %ld\n", flags[i], winners, losers);
        delb(&gate);
    }
    initb(&gate, 2, 0); order = 0;
    t = CreateThread(NULL, 0, early, NULL, 0, NULL);
    printf("bar alone waits %lu\n", WaitForSingleObject(t, 300));
    order = 1;
    SetLastError(0xBEEF); ok = enterb(&gate, 0); WaitForSingleObject(t, INFINITE);
    printf("bar last %d error %lu\n", ok, GetLastError());
    delb(&gate);
    if (rtl_init) {
        printf("bar rtl init 1 %08lX", rtl_init(&gate, 1, 0));
        printf(" enter %d", rtl_enter(&gate, 0));
        printf(" delete %08lX\n", rtl_delete(&gate));
        printf("bar rtl init 0 %08lX\n", rtl_init(&gate, 0, 0));
    }
}

/* ---- QueueUserAPC2 ---- */

static volatile LONG ran;
static volatile ULONG_PTR ran_with[4];
static volatile LONG stop;
static void CALLBACK routine(ULONG_PTR data) { LONG at = ran++; if (at < 4) ran_with[at] = data; }
static void CALLBACK with_context(ULONG_PTR data)
{
    ULONG_PTR *d = (ULONG_PTR *)data;
    CONTEXT *c = (CONTEXT *)d[1];
    ran++;
    printf("apc context parameter %lX context %d flags %lX reserved %lX %lX\n", (DWORD)d[0], c != NULL, c ? c->ContextFlags : 0, (DWORD)d[2], (DWORD)d[3]);
}
static DWORD WINAPI spinner(void *unused) { (void)unused; while (!stop && !ran) YieldProcessor(); return ran; }
static DWORD WINAPI sleeper(void *unused) { DWORD r; (void)unused; r = WaitForSingleObject(GetCurrentProcess(), 1000); return r | ran << 16; }

static void apc(void)
{
    typedef BOOL (WINAPI *QUEUE)(PAPCFUNC, HANDLE, ULONG_PTR, DWORD);
    QUEUE queue = (QUEUE)find("QueueUserAPC2");
    static const DWORD flags[] = {0, 1, 2, 3, 0x10000, 0x10001, 0x20000, 0x80000000};
    HANDLE t, event;
    DWORD i, r;
    BOOL ok;
    printf("apc there %d\n", queue != NULL);
    if (!queue) return;
    for (i = 0; i < 8; i++) {
        ran = 0; ran_with[0] = 0; SetLastError(0xBEEF);
        ok = queue(flags[i] & 0x10000 ? with_context : routine, GetCurrentThread(), 7 + i, flags[i]);
        r = GetLastError();
        printf("apc self %lX: %d error %lu ran %ld", flags[i], ok, r, ran);
        r = SleepEx(0, FALSE); printf(" sleep %lX ran %ld", r, ran);
        r = SleepEx(0, TRUE); printf(" alertable %lX ran %ld with %lX\n", r, ran, (DWORD)ran_with[0]);
    }
    /* A special one between ordinary ones. */
    ran = 0;
    queue(routine, GetCurrentThread(), 1, 0); queue(routine, GetCurrentThread(), 2, 1); queue(routine, GetCurrentThread(), 3, 0);
    SleepEx(0, TRUE);
    printf("apc order %lu %lu %lu\n", (DWORD)ran_with[0], (DWORD)ran_with[1], (DWORD)ran_with[2]);
    ran = 0; stop = 0;
    t = CreateThread(NULL, 0, spinner, NULL, 0, NULL); Sleep(50);
    SetLastError(0xBEEF); ok = queue(routine, t, 9, 1); printf("apc running thread %d error %lu", ok, GetLastError());
    r = WaitForSingleObject(t, 2000); stop = 1; WaitForSingleObject(t, INFINITE); printf(" wait %lX ran %ld\n", r, ran);
    SetLastError(0xBEEF); ok = queue(routine, t, 9, 0); printf("apc ended thread %d error %lu\n", ok, GetLastError());
    SetLastError(0xBEEF); ok = queue(routine, t, 9, 1); printf("apc ended thread special %d error %lu\n", ok, GetLastError());
    CloseHandle(t);
    ran = 0;
    t = CreateThread(NULL, 0, sleeper, NULL, 0, NULL); Sleep(100);
    ok = queue(routine, t, 9, 1); Sleep(100); printf("apc waiting thread %d ran %ld", ok, ran);
    WaitForSingleObject(t, INFINITE); GetExitCodeThread(t, &r); printf(" its wait %lX\n", r); CloseHandle(t);
    ran = 0;
    t = CreateThread(NULL, 0, sleeper, NULL, CREATE_SUSPENDED, NULL);
    ok = queue(routine, t, 9, 1); printf("apc suspended thread %d ran %ld", ok, ran); ResumeThread(t);
    WaitForSingleObject(t, INFINITE); GetExitCodeThread(t, &r); printf(" its wait %lX\n", r); CloseHandle(t);
    event = CreateEventA(NULL, FALSE, FALSE, NULL);
    SetLastError(0xBEEF); ok = queue(routine, event, 9, 0); printf("apc event %d error %lu\n", ok, GetLastError());
    SetLastError(0xBEEF); ok = queue(routine, NULL, 9, 0); printf("apc nothread %d error %lu\n", ok, GetLastError());
    SetLastError(0xBEEF); ok = queue(routine, (HANDLE)(ULONG_PTR)0x1234560, 9, 1); printf("apc badhandle %d error %lu\n", ok, GetLastError());
    SetLastError(0xBEEF); ok = queue(NULL, GetCurrentThread(), 9, 0); printf("apc noroutine %d error %lu\n", ok, GetLastError());
}

/* ---- write watch ---- */

static UINT watched(void *at, SIZE_T size, DWORD flags, ULONG_PTR count, const char *name)
{
    static PVOID pages[64];
    ULONG_PTR n = count, i;
    DWORD granularity = 0xBEEF;
    UINT r;
    memset(pages, 0, sizeof pages);
    SetLastError(0xBEEF);
    r = GetWriteWatch(flags, at, size, pages, &n, &granularity);
    printf("watch %s: %X error %lu count %lu granularity %lX pages", name, r, GetLastError(), (DWORD)n, granularity);
    if (r == 0) for (i = 0; i < n && i < 64; i++) printf(" %ld", (LONG)(((u8 *)pages[i] - (u8 *)at) / 0x1000));
    printf("\n");
    return r;
}

static void watch(void)
{
    static const DWORD kinds[] = {0x203000, 0x202000, 0x201000, 0x200000, 0x303000};
    u8 *p, *q;
    DWORD i, old, got;
    ULONG_PTR n;
    UINT r;
    HANDLE f;
    char path[MAX_PATH];
    MEMORY_BASIC_INFORMATION info;
    for (i = 0; i < 5; i++) {
        SetLastError(0xBEEF);
        p = VirtualAlloc(NULL, 0x4000, kinds[i], PAGE_READWRITE);
        printf("watch alloc %lX: %d error %lu\n", kinds[i], p != NULL, GetLastError());
        if (p) VirtualFree(p, 0, MEM_RELEASE);
    }
    p = VirtualAlloc(NULL, 0x10000, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE);
    VirtualQuery(p, &info, sizeof info); printf("watch query type %lX state %lX size %lX\n", info.Type, info.State, (DWORD)info.RegionSize);
    watched(p, 0x10000, 0, 64, "fresh");
    p[0x1005] = 1; p[0x3FFF] = 0; p[0x4000] = p[0x4000];
    watched(p, 0x10000, 0, 64, "written");
    got = p[0x6000];
    watched(p, 0x10000, 0, 2, "two");
    watched(p, 0x10000, 1, 2, "two reset");
    watched(p, 0x10000, 1, 64, "reset");
    watched(p, 0x10000, 0, 64, "after reset");
    p[0x2000] = 1; p[0x9000] = 1;
    SetLastError(0xBEEF); r = ResetWriteWatch(p, 0x5000); printf("watch ResetWriteWatch: %X error %lu\n", r, GetLastError());
    watched(p, 0x10000, 0, 64, "after ResetWriteWatch");
    p[0x1000] = 1;
    watched(p + 0x1234, 0x10, 0, 64, "inside a page");
    watched(p + 0xFFF, 2, 0, 64, "across pages");
    watched(p, 0x11000, 0, 64, "past the end");
    watched(p, 0, 0, 64, "no size");
    watched(p, 0x10000, 2, 64, "flags 2");
    watched(p, 0x10000, 3, 64, "flags 3");
    watched(p, 0x10000, 0, 0, "count 0");
    SetLastError(0xBEEF); r = GetWriteWatch(0, p, 0x1000, NULL, NULL, NULL); printf("watch nulls: %X error %lu\n", r, GetLastError());
    n = 4; SetLastError(0xBEEF); r = GetWriteWatch(0, p, 0x10000, (PVOID *)&info, &n, NULL); printf("watch no granularity: %X error %lu\n", r, GetLastError());
    ResetWriteWatch(p, 0x10000);
    /* The system's writes. */
    lstrcpyA(path, temp); lstrcatA(path, "k2260.txt");
    store(path, (const u8 *)"0123456789", 10);
    f = CreateFileA(path, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    ReadFile(f, p + 0x7000, 10, &got, NULL); CloseHandle(f); DeleteFileA(path);
    GetSystemTimeAsFileTime((FILETIME *)(p + 0x8000));
    WriteProcessMemory(GetCurrentProcess(), p + 0xA000, "ab", 2, NULL);
    watched(p, 0x10000, 1, 64, "system writes");
    /* Protections, decommitting. */
    p[0x1000] = 1;
    VirtualProtect(p + 0x1000, 0x1000, PAGE_READONLY, &old); VirtualProtect(p + 0x1000, 0x1000, PAGE_READWRITE, &old);
    watched(p, 0x10000, 0, 64, "after protect");
    VirtualFree(p + 0x1000, 0x1000, MEM_DECOMMIT);
    watched(p, 0x10000, 0, 64, "decommitted");
    VirtualAlloc(p + 0x1000, 0x1000, MEM_COMMIT, PAGE_READWRITE);
    watched(p, 0x10000, 0, 64, "committed again");
    p[0x2000] = 5; DiscardVirtualMemory(p + 0x2000, 0x1000);
    watched(p, 0x10000, 0, 64, "discarded");
    q = VirtualAlloc(NULL, 0x4000, MEM_RESERVE | MEM_WRITE_WATCH, PAGE_READWRITE);
    watched(q, 0x4000, 0, 64, "reserved");
    VirtualAlloc(q + 0x1000, 0x1000, MEM_COMMIT, PAGE_READWRITE); q[0x1000] = 1;
    watched(q, 0x4000, 0, 64, "one committed");
    SetLastError(0xBEEF); r = ResetWriteWatch(q, 0x5000); printf("watch reset past the end: %X error %lu\n", r, GetLastError());
    q = VirtualAlloc(NULL, 0x4000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
    watched(q, 0x4000, 0, 64, "not watched");
    SetLastError(0xBEEF); r = ResetWriteWatch(q, 0x4000); printf("watch reset not watched: %X error %lu\n", r, GetLastError());
    VirtualFree(q, 0, MEM_RELEASE);
    watched(q, 0x4000, 0, 64, "free");
}

/* ---- BuildCommDCB ---- */

static void comm(void)
{
    static const char *specs[] = {
        "9600,n,8,1", "9600,N,8,1", "110,n,8,1", "11,n,8,1", "15,n,8,1", "30,n,8,1", "60,n,8,1", "12,n,8,1", "24,n,8,1", "48,n,8,1", "96,n,8,1", "19,n,8,1", "192,n,8,1", "57,n,8,1", "115,n,8,1", "38,n,8,1",
        "9600", "9600,e", "9600,o,7", "9600,m,7,2", "9600,s,7,1.5", "9600,,,", "9600,n,8,1,X", "9600,n,8,1,p", "9600, n, 8, 1", "9600,x,8,1", "9600,n,4,1", "9600,n,5,1", "9600,n,9,1", "9600,n,8,3", "0,n,8,1",
        "BAUD=9600", "baud=11", "baud=0", "baud=x", "baud=", "baud=96", "baud=12345678", "parity=s", "parity=x", "parity=none", "data=4", "data=5", "data=16", "stop=2", "stop=3", "stop=1.5",
        "xon=on", "xon=off", "xon=x", "odsr=on", "odsr=off", "octs=on", "octs=off", "dtr=on", "dtr=off", "dtr=hs", "rts=on", "rts=off", "rts=hs", "rts=tg", "idsr=on", "idsr=off", "to=on", "retry=b",
        "baud=9600  parity=n", " baud=9600", "baud=9600 ", "baud=9600,parity=n", "baud=9600;parity=n", "baud=9600 baud=1200", "baud = 9600",
        "COM1 baud=300", "COM1:baud=300", "COM1", "COM1:", "COM12: baud=300", "com3: 9600,n,8,1", "LPT1: baud=300", "COM0:9600,n,8,1", "COM: baud=300", "COMX: baud=300",
    };
    DCB dcb; COMMTIMEOUTS t;
    int i;
    BOOL ok;
    for (i = 0; i < (int)(sizeof specs / sizeof specs[0]); i++) {
        memset(&dcb, 0, sizeof dcb); dcb.DCBlength = sizeof dcb; dcb.BaudRate = 1; dcb.ByteSize = 1; dcb.Parity = 9; dcb.StopBits = 9;
        SetLastError(0xBEEF); ok = BuildCommDCBA(specs[i], &dcb);
        printf("comm [%s]: %d error %lu baud %lu size %u parity %u stop %u flags %08lX", specs[i], ok, GetLastError(), dcb.BaudRate, dcb.ByteSize, dcb.Parity, dcb.StopBits, ((DWORD *)&dcb)[2]);
        memset(&dcb, 0xFF, sizeof dcb); dcb.DCBlength = sizeof dcb;
        BuildCommDCBA(specs[i], &dcb);
        printf(" ones %08lX xon %X xoff %X limits %X %X chars %X %X %X\n", ((DWORD *)&dcb)[2], (u8)dcb.XonChar, (u8)dcb.XoffChar, dcb.XonLim, dcb.XoffLim, (u8)dcb.ErrorChar, (u8)dcb.EofChar, (u8)dcb.EvtChar);
    }
    memset(&dcb, 0, sizeof dcb); SetLastError(0xBEEF); ok = BuildCommDCBA("baud=9600", &dcb); printf("comm length 0: %d error %lu length %lu\n", ok, GetLastError(), dcb.DCBlength);
    memset(&t, 0x11, sizeof t); SetLastError(0xBEEF); ok = BuildCommDCBAndTimeoutsA("to=x", &dcb, &t); printf("comm to=x: %d error %lu %lX %lX\n", ok, GetLastError(), t.ReadIntervalTimeout, t.WriteTotalTimeoutConstant);
    memset(&t, 0x11, sizeof t); SetLastError(0xBEEF); ok = BuildCommDCBAndTimeoutsW(L"9600,n,8,1", &dcb, &t); printf("comm W mode: %d error %lu %lX %lX\n", ok, GetLastError(), t.ReadIntervalTimeout, t.WriteTotalTimeoutConstant);
}

/* ---- CompareObjectHandles ---- */

static void cmp(void)
{
    typedef BOOL (WINAPI *COMPARE)(HANDLE, HANDLE);
    COMPARE compare = (COMPARE)find("CompareObjectHandles");
    LONG (WINAPI *native)(HANDLE, HANDLE) = (void *)find("NtCompareObjects");
    HANDLE a, b, c, d, f, g, h, t;
    char path[MAX_PATH];
    struct { const char *name; HANDLE one, two; } pairs[20];
    int n = 0, i;
    printf("cmp there %d %d in kernel32 %d\n", compare != NULL, native != NULL, GetProcAddress(k32, "CompareObjectHandles") != NULL);
    if (!compare) return;
    a = CreateEventA(NULL, 0, 0, NULL); b = CreateEventA(NULL, 0, 0, NULL);
    DuplicateHandle(GetCurrentProcess(), a, GetCurrentProcess(), &c, SYNCHRONIZE, FALSE, 0);
    d = CreateMutexA(NULL, 0, NULL);
    lstrcpyA(path, temp); lstrcatA(path, "k2260.txt");
    f = CreateFileA(path, GENERIC_READ | GENERIC_WRITE, 7, NULL, CREATE_ALWAYS, 0, NULL); g = CreateFileA(path, GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL);
    DuplicateHandle(GetCurrentProcess(), f, GetCurrentProcess(), &h, 0, FALSE, DUPLICATE_SAME_ACCESS);
    t = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentThreadId());
#define PAIR(n_, x, y) pairs[n].name = n_, pairs[n].one = x, pairs[n++].two = y
    PAIR("same", a, a); PAIR("duplicate", a, c); PAIR("two events", a, b); PAIR("event and mutex", a, d); PAIR("two opens of a file", f, g); PAIR("a file's duplicate", f, h);
    PAIR("process", GetCurrentProcess(), OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, GetCurrentProcessId())); PAIR("thread", GetCurrentThread(), t); PAIR("process and thread", GetCurrentProcess(), GetCurrentThread());
    PAIR("null", NULL, NULL); PAIR("event and null", a, NULL); PAIR("null and event", NULL, a); PAIR("bad", (HANDLE)(ULONG_PTR)0x1234560, a);
    PAIR("pseudo process twice", GetCurrentProcess(), GetCurrentProcess()); PAIR("bad twice", (HANDLE)(ULONG_PTR)0x1234560, (HANDLE)(ULONG_PTR)0x1234560);
    PAIR("named event", CreateEventA(NULL, 0, 0, "kern2260-ev"), OpenEventA(SYNCHRONIZE, FALSE, "kern2260-ev"));
    for (i = 0; i < n; i++) {
        BOOL ok;
        SetLastError(0xBEEF); ok = compare(pairs[i].one, pairs[i].two);
        printf("cmp %s: %d error %lu status %08lX\n", pairs[i].name, ok, GetLastError(), native(pairs[i].one, pairs[i].two));
    }
    CloseHandle(f); CloseHandle(g); CloseHandle(h); DeleteFileA(path);
}

/* ---- *FromApp ---- */

static void app(void)
{
    HANDLE (WINAPI *create)(HANDLE, void *, ULONG, ULONG64, PCWSTR) = (void *)find("CreateFileMappingFromApp");
    HANDLE (WINAPI *open)(ULONG, BOOL, PCWSTR) = (void *)find("OpenFileMappingFromApp");
    void *(WINAPI *map)(HANDLE, ULONG, ULONG64, SIZE_T) = (void *)find("MapViewOfFileFromApp");
    void *(WINAPI *alloc)(void *, SIZE_T, ULONG, ULONG) = (void *)find("VirtualAllocFromApp");
    BOOL (WINAPI *protect)(void *, SIZE_T, ULONG, ULONG *) = (void *)find("VirtualProtectFromApp");
    HANDLE (WINAPI *create2)(HANDLE, void *, ULONG, ULONG, ULONG, ULONG64, PCWSTR, void *, ULONG) = (void *)find("CreateFileMapping2");
    static const DWORD protections[] = {0, 1, 2, 4, 8, 0x10, 0x20, 0x40, 0x80, 0x100, 0x104, 0x204, 0x404, 0x4000004, 0x8000004, 0x10000004, 0x5};
    static const DWORD accesses[] = {0, 1, 2, 4, 6, 0x20, 0x22, 0x24, 0x26, 0xF001F, 0x80000002, 8};
    HANDLE s, x;
    DWORD i;
    ULONG old;
    void *p;
    BOOL ok;
    printf("app there %d %d %d %d %d %d\n", create != NULL, open != NULL, map != NULL, alloc != NULL, protect != NULL, create2 != NULL);
    for (i = 0; i < 17; i++) {
        SetLastError(0xBEEF); s = create(INVALID_HANDLE_VALUE, NULL, protections[i], 0x2000, NULL);
        printf("app create %lX: %d error %lu", protections[i], s != NULL, GetLastError());
        if (s) CloseHandle(s);
        SetLastError(0xBEEF); s = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, protections[i], 0, 0x2000, NULL);
        printf(" plain %d error %lu", s != NULL, GetLastError());
        if (s) CloseHandle(s);
        if (create2) {
            SetLastError(0xBEEF); s = create2(INVALID_HANDLE_VALUE, NULL, SECTION_ALL_ACCESS, protections[i] & 0xFFF, 0x8000000, 0x2000, NULL, NULL, 0);
            printf(" two %d error %lu", s != NULL, GetLastError());
            if (s) CloseHandle(s);
        }
        SetLastError(0xBEEF); p = alloc(NULL, 0x1000, MEM_RESERVE | MEM_COMMIT, protections[i]);
        printf(" alloc %d error %lu", p != NULL, GetLastError());
        if (p) VirtualFree(p, 0, MEM_RELEASE);
        p = VirtualAlloc(NULL, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE); old = 0xBEEF;
        SetLastError(0xBEEF); ok = protect(p, 0x1000, protections[i], &old);
        printf(" protect %d error %lu old %lX\n", ok, GetLastError(), old);
        VirtualFree(p, 0, MEM_RELEASE);
    }
    p = VirtualAlloc(NULL, 0x1000, MEM_RESERVE | MEM_COMMIT, PAGE_EXECUTE_READWRITE); old = 0xBEEF;
    SetLastError(0xBEEF); ok = protect(p, 0x1000, PAGE_READWRITE, &old); printf("app protect from executable %d error %lu old %lX\n", ok, GetLastError(), old);
    s = create(INVALID_HANDLE_VALUE, NULL, PAGE_READWRITE, 0x20000, L"kern2260-map");
    x = CreateFileMappingW(INVALID_HANDLE_VALUE, NULL, PAGE_EXECUTE_READWRITE, 0, 0x20000, NULL);
    for (i = 0; i < 12; i++) {
        SetLastError(0xBEEF); p = map(s, accesses[i], 0x10000, 0x1000);
        printf("app map %lX: %d error %lu", accesses[i], p != NULL, GetLastError());
        if (p) UnmapViewOfFile(p);
        SetLastError(0xBEEF); p = map(x, accesses[i], 0, 0);
        printf(" executable %d error %lu", p != NULL, GetLastError());
        if (p) UnmapViewOfFile(p);
        SetLastError(0xBEEF); { HANDLE o = open(accesses[i], FALSE, L"kern2260-map"); printf(" open %d error %lu\n", o != NULL, GetLastError()); if (o) CloseHandle(o); }
    }
    SetLastError(0xBEEF); p = map(s, 4, 0x1000, 0x1000); printf("app map offset 1000: %d error %lu\n", p != NULL, GetLastError());
    SetLastError(0xBEEF); p = map(s, 4, 0x100000000ull, 0x1000); printf("app map offset 4G: %d error %lu\n", p != NULL, GetLastError());
    SetLastError(0xBEEF); p = map(NULL, 4, 0, 0); printf("app map null: %d error %lu\n", p != NULL, GetLastError());
    SetLastError(0xBEEF); x = create(INVALID_HANDLE_VALUE, NULL, 4, 0, NULL); printf("app create size 0: %d error %lu\n", x != NULL, GetLastError());
    SetLastError(0xBEEF); x = create(NULL, NULL, 4, 0x1000, NULL); printf("app create nofile: %d error %lu\n", x != NULL, GetLastError());
    SetLastError(0xBEEF); x = create(INVALID_HANDLE_VALUE, NULL, 4, 0x1000, L"kern2260-map"); printf("app create again: %d error %lu\n", x != NULL, GetLastError());
    SetLastError(0xBEEF); x = open(4, FALSE, L"kern2260-none"); printf("app open none: %d error %lu\n", x != NULL, GetLastError());
    SetLastError(0xBEEF); x = open(4, FALSE, NULL); printf("app open noname: %d error %lu\n", x != NULL, GetLastError());
    if (create2) {
        ULONG64 parameter[2] = {1, 0};
        SetLastError(0xBEEF); x = create2(INVALID_HANDLE_VALUE, NULL, 0, 4, 0, 0x1000, NULL, NULL, 0); printf("app two noaccess: %d error %lu", x != NULL, GetLastError());
        SetLastError(0xBEEF); p = x ? MapViewOfFile(x, FILE_MAP_WRITE, 0, 0, 0) : NULL; printf(" maps %d error %lu\n", p != NULL, GetLastError());
        SetLastError(0xBEEF); x = create2(INVALID_HANDLE_VALUE, NULL, 4, 4, 0, 0x1000, NULL, NULL, 0); printf("app two readaccess: %d error %lu", x != NULL, GetLastError());
        SetLastError(0xBEEF); p = x ? MapViewOfFile(x, FILE_MAP_WRITE, 0, 0, 0) : NULL; printf(" maps %d error %lu\n", p != NULL, GetLastError());
        SetLastError(0xBEEF); x = create2(INVALID_HANDLE_VALUE, NULL, 0xF001F, 4, 0x4000000, 0x1000, NULL, NULL, 0); printf("app two reserve: %d error %lu\n", x != NULL, GetLastError());
        SetLastError(0xBEEF); x = create2(INVALID_HANDLE_VALUE, NULL, 0xF001F, 4, 4, 0x1000, NULL, NULL, 0); printf("app two attributes 4: %d error %lu\n", x != NULL, GetLastError());
        SetLastError(0xBEEF); x = create2(INVALID_HANDLE_VALUE, NULL, 0xF001F, 4, 0, 0x1000, NULL, parameter, 1); printf("app two parameter 1: %d error %lu\n", x != NULL, GetLastError());
        SetLastError(0xBEEF); x = create2(INVALID_HANDLE_VALUE, NULL, 0xF001F, 4, 0, 0x1000, NULL, parameter, 0); printf("app two parameter count 0: %d error %lu\n", x != NULL, GetLastError());
        SetLastError(0xBEEF); x = create2(INVALID_HANDLE_VALUE, NULL, 0xF001F, 4, 0, 0x1000, NULL, NULL, 1); printf("app two no parameter count 1: %d error %lu\n", x != NULL, GetLastError());
    }
}

/* ---- DOS devices, mount points ---- */

static void target(const char *name)
{
    char text[512];
    DWORD i, n;
    memset(text, 0, sizeof text); SetLastError(0xBEEF);
    n = QueryDosDeviceA(name, text, sizeof text);
    printf(" [%lu/%lu:", n, GetLastError());
    for (i = 0; i + 1 < n; i++) printf("%c", text[i] ? text[i] : '|');
    printf("]");
}

static void define(DWORD flags, const char *name, const char *to)
{
    BOOL ok;
    SetLastError(0xBEEF);
    ok = DefineDosDeviceA(flags, name, to);
    printf("dos define %lX %s %s: %d error %lu", flags, name, to ? to : "-", ok, GetLastError());
    if (name) target(name);
    printf("\n");
}

static void drive(const char *when)
{
    HANDLE f, d;
    WIN32_FIND_DATAA found;
    char volume[64];
    DWORD serial = 0, a = GetFileAttributesA("Q:\\k2260.txt");
    BOOL ok;
    printf("dos drive %s: bit %d type %u", when, (GetLogicalDrives() >> 16) & 1, GetDriveTypeA("Q:\\"));
    printf(" file %lX", a);
    f = CreateFileA("Q:\\k2260.txt", GENERIC_READ, 7, NULL, OPEN_EXISTING, 0, NULL); printf(" opens %d/%lu", f != INVALID_HANDLE_VALUE, f == INVALID_HANDLE_VALUE ? GetLastError() : 0);
    if (f != INVALID_HANDLE_VALUE) CloseHandle(f);
    d = FindFirstFileA("Q:\\k2260.*", &found); printf(" finds %d", d != INVALID_HANDLE_VALUE); if (d != INVALID_HANDLE_VALUE) FindClose(d);
    ok = GetVolumeInformationA("Q:\\", NULL, 0, &serial, NULL, NULL, NULL, 0); printf(" volume %d/%lu", ok, ok ? 0 : GetLastError());
    ok = GetVolumeNameForVolumeMountPointA("Q:\\", volume, sizeof volume); printf(" name %d/%lu", ok, ok ? 0 : GetLastError());
    ok = SetCurrentDirectoryA("Q:\\"); printf(" current %d/%lu\n", ok, ok ? 0 : GetLastError());
    SetCurrentDirectoryA(temp);
}

static void dos(void)
{
    char path[MAX_PATH], folder[MAX_PATH], raw[MAX_PATH], volume[64], text[MAX_PATH];
    static const char *names[] = {"Q:\\", "C:\\", "none", "none\\", "C:", "folder", "folder\\", "file\\"};
    DWORD i;
    BOOL ok;
    HANDLE f;
    lstrcpyA(folder, temp); lstrcatA(folder, "k2260dir"); CreateDirectoryA(folder, NULL);
    lstrcpyA(path, folder); lstrcatA(path, "\\k2260.txt"); store(path, (const u8 *)"x", 1);
    printf("dos drive Q before %d\n", (GetLogicalDrives() >> 16) & 1);
#define SUBST(flags_, to) SetLastError(0xBEEF), ok = DefineDosDeviceA(flags_, "Q:", to), printf("dos subst %X: %d error %lu\n", flags_, ok, GetLastError())
    SUBST(0, folder); drive("defined");
    SetLastError(0xBEEF); i = QueryDosDeviceA("q:", text, sizeof text); printf("dos lower case %d prefix %d\n", i == lstrlenA(folder) + 6, !strncmp(text, "\\??\\", 4));
    SUBST(DDD_REMOVE_DEFINITION, NULL); drive("removed");
    lstrcpyA(raw, folder); lstrcatA(raw, "\\"); SUBST(0, raw); drive("with a backslash");
    SUBST(DDD_REMOVE_DEFINITION, NULL);
    SUBST(0, "C:\\k2260-none"); drive("of nothing");
    SUBST(DDD_REMOVE_DEFINITION, NULL);
    lstrcpyA(raw, "\\??\\"); lstrcatA(raw, folder); SUBST(DDD_RAW_TARGET_PATH, raw); drive("raw");
    SUBST(DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE | DDD_RAW_TARGET_PATH, "\\??\\C:\\other"); drive("removed another");
    SUBST(DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE | DDD_RAW_TARGET_PATH, raw); drive("removed exactly");
    define(0, "K2260", "C:\\one"); define(0, "K2260", "C:\\two"); define(0, "k2260", "C:\\one");
    define(DDD_REMOVE_DEFINITION, "K2260", "C:\\on"); define(DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE, "K2260", "C:\\on");
    define(DDD_REMOVE_DEFINITION | DDD_EXACT_MATCH_ON_REMOVE, "K2260", "C:\\two"); define(DDD_REMOVE_DEFINITION, "K2260", NULL); define(DDD_REMOVE_DEFINITION, "K2260", NULL); define(DDD_REMOVE_DEFINITION, "K2260", NULL);
    define(DDD_RAW_TARGET_PATH, "K2260", "\\Device\\Null"); f = CreateFileA("\\\\.\\K2260", GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL); printf("dos device opens %d type %lu\n", f != INVALID_HANDLE_VALUE, f != INVALID_HANDLE_VALUE ? GetFileType(f) : 0); if (f != INVALID_HANDLE_VALUE) CloseHandle(f);
    define(DDD_REMOVE_DEFINITION, "K2260", NULL);
    define(DDD_NO_BROADCAST_SYSTEM, "K2260", "relative"); define(DDD_REMOVE_DEFINITION, "K2260", NULL);
    define(DDD_EXACT_MATCH_ON_REMOVE, "K2260", "C:\\one"); define(DDD_REMOVE_DEFINITION, "K2260", NULL);
    define(0, "K2260", NULL); define(DDD_REMOVE_DEFINITION, "K2260", NULL); define(0, "K2260", ""); define(DDD_REMOVE_DEFINITION, "K2260", NULL);
    define(0, "K2260\\", "C:\\one"); define(DDD_REMOVE_DEFINITION, "K2260\\", NULL); define(0, "", "C:\\one"); define(DDD_REMOVE_DEFINITION, "", NULL); define(0, "K2:\\", "C:\\one"); define(DDD_REMOVE_DEFINITION, "K2:\\", NULL);
    define(0x10, "K2260", "C:\\one"); define(DDD_REMOVE_DEFINITION, "K2260", NULL); define(0x20, "K2260", "C:\\one"); define(DDD_REMOVE_DEFINITION, "K2260", NULL);
    /* Mount points: refusals only (nothing is mounted). */
    GetVolumeNameForVolumeMountPointA("C:\\", volume, sizeof volume);
    for (i = 0; i < 8; i++) {
        const char *name = names[i];
        if (!strcmp(name, "none") || !strcmp(name, "none\\")) { lstrcpyA(raw, temp); lstrcatA(raw, name); }
        else if (!strncmp(name, "folder", 6)) { lstrcpyA(raw, folder); lstrcatA(raw, name + 6); }
        else if (!strncmp(name, "file", 4)) { lstrcpyA(raw, path); lstrcatA(raw, name + 4); }
        else lstrcpyA(raw, name);
        if (strcmp(name, "Q:\\")) { SetLastError(0xBEEF); ok = SetVolumeMountPointA(raw, volume); printf("mount %s: %d error %lu", name, ok, GetLastError()); }
        else printf("mount %s:", name);
        SetLastError(0xBEEF); ok = SetVolumeMountPointA(raw, "\\\\?\\Volume{00000000-0000-0000-0000-000000000001}\\"); printf(" no volume %d error %lu", ok, GetLastError());
        SetLastError(0xBEEF); ok = SetVolumeMountPointA(raw, "D:\\"); printf(" drive %d error %lu", ok, GetLastError());
        volume[lstrlenA(volume) - 1] = 0; SetLastError(0xBEEF); ok = strcmp(name, "Q:\\") ? SetVolumeMountPointA(raw, volume) : 0; printf(" unended %d error %lu\n", ok, GetLastError()); lstrcatA(volume, "\\");
    }
    SetLastError(0xBEEF); ok = SetVolumeMountPointA(NULL, volume); printf("mount null: %d error %lu\n", ok, GetLastError());
    SetLastError(0xBEEF); ok = SetVolumeMountPointA("Q:\\", NULL); printf("mount to null: %d error %lu\n", ok, GetLastError());
    DeleteFileA(path); RemoveDirectoryA(folder);
}

/* ---- HeapSummary, GetFileMUIInfo, GetConsoleInputWaitHandle ---- */

static void misc(void)
{
    typedef struct { DWORD cb; SIZE_T allocated, committed, reserved, most; } SUMMARY;
    BOOL (WINAPI *summary)(HANDLE, DWORD, SUMMARY *) = (void *)find("HeapSummary");
    BOOL (WINAPI *mui)(DWORD, PCWSTR, FILEMUIINFO *, DWORD *) = (void *)find("GetFileMUIInfo");
    HANDLE (WINAPI *wait)(void) = (void *)find("GetConsoleInputWaitHandle");
    static const WCHAR *files[] = {L"kernel32.dll", L"notepad.exe", L"en-US\\kernel32.dll.mui", L"ntdll.dll", L"drivers\\etc\\hosts", L"shell32.dll"};
    SUMMARY s;
    HANDLE heap;
    static u8 room[0x4000];
    FILEMUIINFO *info = (FILEMUIINFO *)room;
    WCHAR path[MAX_PATH];
    DWORD i, k, size;
    BOOL ok;
    printf("heap size %u there %d\n", (unsigned)sizeof s, summary != NULL);
    heap = HeapCreate(0, 0x10000, 0x100000);
    for (i = 0; i < 3; i++) {
        if (i == 1) { HeapAlloc(heap, 0, 0x100); HeapAlloc(heap, 0, 0x1000); }
        if (i == 2) heap = GetProcessHeap();
        memset(&s, 0xCC, sizeof s); s.cb = sizeof s; SetLastError(0xBEEF);
        ok = summary(heap, 0, &s);
        printf("heap %lu: %d error %lu", i, ok, GetLastError());
        if (i < 2) printf(" allocated %lX committed %lX reserved %lX most %lX\n", (DWORD)s.allocated, (DWORD)s.committed, (DWORD)s.reserved, (DWORD)s.most);
        else printf(" ordered %d most %lX\n", s.allocated && s.allocated <= s.committed && s.committed <= s.reserved, (DWORD)s.most);
    }
    for (i = 0; i < 4; i++) {
        static const DWORD sizes[] = {0, sizeof s - 1, sizeof s + 8, 4};
        s.cb = sizes[i]; SetLastError(0xBEEF); ok = summary(heap, 0, &s); printf("heap cb %d: %d error %lu\n", (int)sizes[i] - (int)sizeof s, ok, GetLastError());
    }
    s.cb = sizeof s; SetLastError(0xBEEF); ok = summary(heap, 1, &s); printf("heap flags 1: %d error %lu\n", ok, GetLastError());
    s.cb = sizeof s; SetLastError(0xBEEF); ok = summary(heap, 0x80000000, &s); printf("heap flags 80000000: %d error %lu\n", ok, GetLastError());
    SetLastError(0xBEEF); __try { ok = summary(NULL, 0, &s); printf("heap null: %d error %lu\n", ok, GetLastError()); } __except (1) { printf("heap null: fault %08lX\n", GetExceptionCode()); }
    SetLastError(0xBEEF); __try { ok = summary(heap, 0, NULL); printf("heap nosummary: %d error %lu\n", ok, GetLastError()); } __except (1) { printf("heap nosummary: fault %08lX\n", GetExceptionCode()); }
    /* The "MUI" resource: its numbers (sizes and offsets), and where in it the checksums and the languages are. */
    for (i = 0; i < 6; i++) {
        HMODULE module;
        HRSRC found;
        const u8 *data;
        if (i == 4) continue;
        GetSystemDirectoryW(path, MAX_PATH); lstrcatW(path, L"\\"); lstrcatW(path, files[i]);
        module = LoadLibraryExW(path, NULL, LOAD_LIBRARY_AS_DATAFILE);
        found = FindResourceExW(module, L"MUI", MAKEINTRESOURCEW(1), 0x409);
        if (!found) { printf("mui resource %lu none\n", i); continue; }
        data = LockResource(LoadResource(module, found)); size = SizeofResource(module, found);
        memset(room, 0, sizeof room); info->dwSize = sizeof room; info->dwVersion = MUI_FILEINFO_VERSION; k = sizeof room;
        mui(7, path, info, &k);
        printf("mui resource %lu size %lX numbers", i, size);
        for (k = 0; k + 4 <= size && k < 0x84; k += 4) if (k < 0x1C || k >= 0x3C) printf(" %lX:%lX", k, rd(data + k));
        for (k = 0; k + 16 <= size; k++) {
            if (!memcmp(data + k, info->pChecksum, 16)) printf(" checksum at %lX", k);
            if (!memcmp(data + k, info->pServiceChecksum, 16)) printf(" service checksum at %lX", k);
        }
        printf(" language [%ls] at %lX", info->dwLanguageNameOffset ? (WCHAR *)(room + info->dwLanguageNameOffset) : L"", info->dwLanguageNameOffset);
        printf(" answer numbers");
        for (k = 0; k < 0x50; k += 4) if (k < 0xC || k >= 0x2C) printf(" %lX:%lX", k, rd(room + k));
        printf("\n");
        FreeLibrary(module);
    }
    printf("mui struct %u\n", (unsigned)sizeof *info);
    for (i = 0; i < 6; i++) {
        for (k = 0; k < 4; k++) {
            static const DWORD flags[] = {1, 2, 4, 7};
            GetSystemDirectoryW(path, MAX_PATH); lstrcatW(path, L"\\"); lstrcatW(path, files[i]);
            memset(room, 0, sizeof room); info->dwSize = sizeof *info; info->dwVersion = MUI_FILEINFO_VERSION; size = sizeof room;
            info->dwSize = sizeof room;
            SetLastError(0xBEEF); ok = mui(flags[k], path, info, &size);
            printf("mui %lu flags %lX: %d error %lu size %lX type %lX", i, flags[k], ok, GetLastError(), size, info->dwFileType);
            printf(" checksums %d %d offsets %lX %lX %lX %lX %lX %lX\n", info->pChecksum[0] != 0, info->pServiceChecksum[0] != 0, info->dwLanguageNameOffset, info->dwTypeIDMainSize, info->dwTypeIDMainOffset, info->dwTypeNameMainOffset, info->dwTypeIDMUISize, info->dwTypeIDMUIOffset);
        }
    }
    GetModuleFileNameW(NULL, path, MAX_PATH);
    for (i = 0; i < 6; i++) {
        static const DWORD flags[] = {1, 2, 4, 7, 0, 8};
        memset(room, 0, sizeof room); info->dwSize = sizeof room; info->dwVersion = MUI_FILEINFO_VERSION; size = sizeof room;
        SetLastError(0xBEEF); ok = mui(flags[i], path, info, &size);
        printf("mui own flags %lX: %d error %lu size %lX type %lX\n", flags[i], ok, GetLastError(), size, info->dwFileType);
    }
    size = 0; SetLastError(0xBEEF); ok = mui(1, path, NULL, &size); printf("mui own size: %d error %lu size %lX\n", ok, GetLastError(), size);
    size = 0; SetLastError(0xBEEF); ok = mui(1, path, info, &size); printf("mui own small: %d error %lu size %lX\n", ok, GetLastError(), size);
    size = sizeof room; info->dwVersion = 1; SetLastError(0xBEEF); ok = mui(1, path, info, &size); printf("mui own version 1: %d error %lu\n", ok, GetLastError());
    size = sizeof room; info->dwVersion = MUI_FILEINFO_VERSION; info->dwSize = 4; SetLastError(0xBEEF); ok = mui(1, path, info, &size); printf("mui own struct 4: %d error %lu\n", ok, GetLastError());
    SetLastError(0xBEEF); ok = mui(1, path, info, NULL); printf("mui own nosize: %d error %lu\n", ok, GetLastError());
    printf("con there %d\n", wait != NULL);
    if (wait) {
        HANDLE one, two;
        INPUT_RECORD key; DWORD wrote;
        FreeConsole();
        SetLastError(0xBEEF); one = wait(); printf("con none %d error %lu\n", one != NULL && one != INVALID_HANDLE_VALUE, GetLastError());
        AllocConsole();
        SetLastError(0xBEEF); one = wait(); two = wait(); printf("con %d error %lu same %d type %lu", one != NULL && one != INVALID_HANDLE_VALUE, GetLastError(), one == two, GetFileType(one));
        heap = CreateFileA("CONIN$", GENERIC_READ | GENERIC_WRITE, 3, NULL, OPEN_EXISTING, 0, NULL);
        FlushConsoleInputBuffer(heap); printf(" empty %lX", WaitForSingleObject(one, 0));
        memset(&key, 0, sizeof key); key.EventType = KEY_EVENT; key.Event.KeyEvent.bKeyDown = 1; key.Event.KeyEvent.wRepeatCount = 1; key.Event.KeyEvent.uChar.UnicodeChar = 'a';
        WriteConsoleInputW(heap, &key, 1, &wrote); printf(" written %lX", WaitForSingleObject(one, 0));
        printf(" again %lX", WaitForSingleObject(one, 0));
        FlushConsoleInputBuffer(heap); printf(" flushed %lX\n", WaitForSingleObject(one, 0));
    }
}

int main(int argc, char **argv)
{
    static const struct { const char *name; void (*run)(void); } parts[] = {
        {"upd", upd}, {"fold", fold}, {"bar", bar}, {"apc", apc}, {"watch", watch}, {"comm", comm}, {"cmp", cmp}, {"app", app}, {"dos", dos}, {"misc", misc},
    };
    int i;
    k32 = GetModuleHandleA("kernel32"); kbase = GetModuleHandleA("kernelbase"); nt = GetModuleHandleA("ntdll");
    GetTempPathA(MAX_PATH, temp);
    if (argc > 1 && !strcmp(argv[1], "child")) return 42;
    setvbuf(stdout, NULL, _IONBF, 0);
    for (i = 0; i < 10; i++) {
        if (argc > 1 && !strcmp(argv[1], parts[i].name)) {
            __try { parts[i].run(); } __except (1) { printf("\n%s fault %08lX\n", parts[i].name, GetExceptionCode()); }
        }
    }
    return 0;
}
