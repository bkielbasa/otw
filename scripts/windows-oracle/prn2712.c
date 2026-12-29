/* What Windows answers for what LibreOffice 26.8.3 asks of the default
 * printer as it opens a spreadsheet (#2712).
 *
 * - printers: the local ones and the default.
 * - get-*: GetPrinterW/A of a printer's handle: each level, no buffer, one
 *   byte too few, enough; no handle, no size out. The structure's words
 *   (pointers told by where they lead) for levels 1, 2, 4 and 5.
 * - cap-*: DeviceCapabilitiesW/A: each capability with no output buffer,
 *   the lists' contents, a printer that is not there, no name, no port or
 *   another, and a DEVMODE turned to landscape.
 *
 * Each result is followed by GetLastError (set to 48879 before the call).
 *
 * cl /nologo /W3 /MT prn2712.c winspool.lib
 */
#define _CRT_SECURE_NO_WARNINGS
#define _WIN32_WINNT 0x0A00
#include <windows.h>
#include <winspool.h>
#include <stdio.h>
#include <string.h>

static union { BYTE b[262144]; ULONGLONG align; } room;
static BYTE out[262144];
static WCHAR printer[256], port[256];
static char printera[256], porta[256];

static void showw(const WCHAR *s, int max) {
    putchar('"');
    for (; max-- > 0 && *s; s++) {
        if (*s < 32 || *s > 126) printf("\\u%04x", *s); else putchar((char)*s);
    }
    putchar('"');
}

static void showa(const char *s, int max) {
    putchar('"');
    for (; max-- > 0 && *s; s++) {
        if (*s < 32 || *s > 126) printf("\\x%02x", (unsigned char)*s); else putchar(*s);
    }
    putchar('"');
}

static void field(const char *key, const void *p, int wide) {
    printf(" %s=", key);
    if (!p) { printf("NULL"); return; }
    if ((const BYTE *)p < room.b || (const BYTE *)p >= room.b + sizeof room.b) { printf("outside"); return; }
    if (wide) showw((const WCHAR *)p, 255); else showa((const char *)p, 255);
}

static void devmode(const void *p, int wide) {
    if (!p) { printf(" devmode=NULL"); return; }
    if (wide) {
        const DEVMODEW *d = (const DEVMODEW *)p;
        printf(" devmode={size=%u extra=%s orientation=%d paper=%d copies=%d quality=%d color=%d}", d->dmSize, d->dmDriverExtra ? "some" : "0",
               d->dmOrientation, d->dmPaperSize, d->dmCopies, d->dmPrintQuality, d->dmColor);
    } else {
        const DEVMODEA *d = (const DEVMODEA *)p;
        printf(" devmode={size=%u extra=%s orientation=%d paper=%d copies=%d quality=%d color=%d}", d->dmSize, d->dmDriverExtra ? "some" : "0",
               d->dmOrientation, d->dmPaperSize, d->dmCopies, d->dmPrintQuality, d->dmColor);
    }
}

static void structure(DWORD level, int wide) {
    printf("  level %lu%s:", level, wide ? "W" : "A");
    if (level == 1) {
        PRINTER_INFO_1W *i = (PRINTER_INFO_1W *)room.b;
        printf(" flags=%lx", i->Flags);
        field("description", i->pDescription, wide); field("name", i->pName, wide); field("comment", i->pComment, wide);
    } else if (level == 2) {
        PRINTER_INFO_2W *i = (PRINTER_INFO_2W *)room.b;
        field("server", i->pServerName, wide); field("printer", i->pPrinterName, wide); field("share", i->pShareName, wide);
        field("port", i->pPortName, wide); field("driver", i->pDriverName, wide); field("comment", i->pComment, wide);
        field("location", i->pLocation, wide); field("sepfile", i->pSepFile, wide); field("processor", i->pPrintProcessor, wide);
        field("datatype", i->pDatatype, wide); field("parameters", i->pParameters, wide);
        printf(" security=%s", i->pSecurityDescriptor ? "some" : "NULL");
        devmode(i->pDevMode, wide);
        printf(" attributes=%lx priority=%lu default=%lu start=%lu until=%lu status=%lx jobs=%lu ppm=%lu", i->Attributes, i->Priority,
               i->DefaultPriority, i->StartTime, i->UntilTime, i->Status, i->cJobs, i->AveragePPM);
    } else if (level == 4) {
        PRINTER_INFO_4W *i = (PRINTER_INFO_4W *)room.b;
        field("printer", i->pPrinterName, wide); field("server", i->pServerName, wide); printf(" attributes=%lx", i->Attributes);
    } else if (level == 5) {
        PRINTER_INFO_5W *i = (PRINTER_INFO_5W *)room.b;
        field("printer", i->pPrinterName, wide); field("port", i->pPortName, wide);
        printf(" attributes=%lx notselected=%lu retry=%lu", i->Attributes, i->DeviceNotSelectedTimeout, i->TransmissionRetryTimeout);
    } else if (level == 6) {
        printf(" status=%lx", *(DWORD *)room.b);
    }
    printf("\n");
}

static BOOL get(HANDLE h, DWORD level, void *buffer, DWORD size, DWORD *needed, int wide) {
    SetLastError(48879);
    return wide ? GetPrinterW(h, level, (BYTE *)buffer, size, needed) : GetPrinterA(h, level, (BYTE *)buffer, size, needed);
}

static void queries(int wide) {
    char c = wide ? 'W' : 'A';
    HANDLE h = NULL;
    DWORD level, needed, error;
    BOOL ok = wide ? OpenPrinterW(printer, &h, NULL) : OpenPrinterA(printera, &h, NULL);
    printf("open%c -> %d handle=%s\n", c, ok, h ? "some" : "NULL");
    for (level = 0; level <= 10; level++) {
        needed = 0xCCCCCCCC;
        ok = get(h, level, NULL, 0, &needed, wide); error = GetLastError();
        printf("get-size%c level=%lu -> %d %lu needed=%s\n", c, level, ok, error, needed == 0xCCCCCCCC ? "untouched" : needed ? "some" : "0");
        if (error == 122 && needed && needed < sizeof room.b) {
            DWORD enough = needed;
            memset(room.b, 0xCC, sizeof room.b);
            needed = 0xCCCCCCCC;
            ok = get(h, level, room.b, enough - 1, &needed, wide); error = GetLastError();
            printf("get-less%c level=%lu -> %d %lu needed=%s first=%02x\n", c, level, ok, error, needed == enough ? "same" : "other", room.b[0]);
            needed = 0xCCCCCCCC;
            memset(room.b, 0xCC, sizeof room.b);
            ok = get(h, level, room.b, enough, &needed, wide); error = GetLastError();
            printf("get-fits%c level=%lu -> %d %lu needed=%s\n", c, level, ok, error, needed == enough ? "same" : needed < enough ? "less" : "more");
            if (ok) structure(level, wide);
            needed = 0xCCCCCCCC;
            ok = get(h, level, room.b, sizeof room.b, &needed, wide); error = GetLastError();
            printf("get-large%c level=%lu -> %d %lu needed=%s\n", c, level, ok, error, needed == enough ? "same" : needed < enough ? "less" : "more");
            needed = 0xCCCCCCCC;
            ok = get(h, level, NULL, enough, &needed, wide); error = GetLastError();
            printf("get-null%c level=%lu -> %d %lu needed=%s\n", c, level, ok, error, needed == 0xCCCCCCCC ? "untouched" : needed == enough ? "same" : needed ? "other" : "0");
        }
        fflush(stdout);
    }
    needed = 0xCCCCCCCC;
    ok = get(NULL, 2, NULL, 0, &needed, wide); error = GetLastError();
    printf("get-nohandle%c -> %d %lu needed=%lx\n", c, ok, error, needed);
    needed = 0xCCCCCCCC;
    ok = get((HANDLE)0x1234, 2, NULL, 0, &needed, wide); error = GetLastError();
    printf("get-badhandle%c -> %d %lu needed=%lx\n", c, ok, error, needed);
    ClosePrinter(h);
    needed = 0xCCCCCCCC;
    ok = get(h, 2, NULL, 0, &needed, wide); error = GetLastError();
    printf("get-closed%c -> %d %lu needed=%lx\n", c, ok, error, needed);
    /* The print server's handle. */
    h = NULL;
    ok = wide ? OpenPrinterW(NULL, &h, NULL) : OpenPrinterA(NULL, &h, NULL);
    needed = 0xCCCCCCCC;
    if (ok) {
        ok = get(h, 2, NULL, 0, &needed, wide); error = GetLastError();
        printf("get-server%c -> %d %lu needed=%s\n", c, ok, error, needed == 0xCCCCCCCC ? "untouched" : needed ? "some" : "0");
        ClosePrinter(h);
    }
    fflush(stdout);
}

static int caps(const void *device, const void *at, WORD what, void *to, const void *mode, int wide) {
    SetLastError(48879);
    return wide ? DeviceCapabilitiesW((LPCWSTR)device, (LPCWSTR)at, what, (LPWSTR)to, (const DEVMODEW *)mode)
                : DeviceCapabilitiesA((LPCSTR)device, (LPCSTR)at, what, (LPSTR)to, (const DEVMODEA *)mode);
}

static void capabilities(int wide) {
    char c = wide ? 'W' : 'A';
    const void *device = wide ? (void *)printer : (void *)printera, *at = wide ? (void *)port : (void *)porta;
    const void *none = wide ? (void *)L"No such printer" : (void *)"No such printer";
    const void *elsewhere = wide ? (void *)L"LPT9:" : (void *)"LPT9:";
    static const struct { WORD what; int bytes; } lists[] = {{DC_PAPERS, 2}, {DC_PAPERSIZE, 8}, {DC_BINS, 2}, {DC_ENUMRESOLUTIONS, 8}};
    static const struct { WORD what; int chars; } names[] = {{DC_PAPERNAMES, 64}, {DC_BINNAMES, 24}, {DC_MEDIAREADY, 64}, {DC_FILEDEPENDENCIES, 64}, {DC_PERSONALITY, 32}};
    int i, j, n;
    DWORD error;
    WORD what;
    for (what = 0; what <= 40; what++) {
        n = caps(device, at, what, NULL, NULL, wide); error = GetLastError();
        if (what == DC_EXTRA || what == DC_DRIVER) printf("cap%c %u -> %s %lu\n", c, what, n > 0 ? "some" : n ? "-1" : "0", error);
        else printf("cap%c %u -> %d %lu\n", c, what, n, error);
    }
    for (i = 0; i < 4; i++) {
        memset(out, 0xCC, sizeof out);
        n = caps(device, at, lists[i].what, out, NULL, wide);
        printf("cap-list%c %u -> %d:", c, lists[i].what, n);
        for (j = 0; j < n && j < 40; j++) {
            if (lists[i].bytes == 2) printf(" %u", ((WORD *)out)[j]);
            else printf(" %ldx%ld", ((LONG *)out)[2 * j], ((LONG *)out)[2 * j + 1]);
        }
        if (n >= 0) printf(" next=%02x", out[n * lists[i].bytes]);
        printf("\n");
    }
    for (i = 0; i < 5; i++) {
        memset(out, 0xCC, sizeof out);
        n = caps(device, at, names[i].what, out, NULL, wide);
        printf("cap-names%c %u -> %d:", c, names[i].what, n);
        for (j = 0; j < n && j < 40; j++) {
            putchar(' ');
            if (wide) showw((WCHAR *)out + j * names[i].chars, names[i].chars); else showa((char *)out + j * names[i].chars, names[i].chars);
        }
        if (n >= 0) printf(" next=%02x", out[n * names[i].chars * (wide ? 2 : 1)]);
        printf("\n");
    }
    fflush(stdout);
    n = caps(none, at, DC_PAPERS, NULL, NULL, wide); error = GetLastError();
    printf("cap-noprinter%c -> %d %lu\n", c, n, error);
    n = caps(device, NULL, DC_PAPERS, NULL, NULL, wide); error = GetLastError();
    printf("cap-noport%c -> %d %lu\n", c, n, error);
    n = caps(device, elsewhere, DC_PAPERS, NULL, NULL, wide); error = GetLastError();
    printf("cap-otherport%c -> %d %lu\n", c, n, error);
    __try {
        n = caps(NULL, at, DC_PAPERS, NULL, NULL, wide); error = GetLastError();
        printf("cap-noname%c -> %d %lu\n", c, n, error);
    } __except (1) { printf("cap-noname%c -> exception %lx\n", c, GetExceptionCode()); }
    fflush(stdout);
    if (wide) {
        static union { DEVMODEW d; BYTE b[65536]; } mode;
        LONG size = DocumentPropertiesW(NULL, NULL, printer, NULL, NULL, 0);
        HANDLE h = NULL;
        OpenPrinterW(printer, &h, NULL);
        if (h && size > 0 && size < (LONG)sizeof mode && DocumentPropertiesW(NULL, h, printer, &mode.d, NULL, DM_OUT_BUFFER) == IDOK) {
            static const WORD asked[] = {DC_COPIES, DC_ORIENTATION, DC_MINEXTENT, DC_MAXEXTENT, DC_PAPERS, DC_FIELDS, DC_SIZE, DC_VERSION, DC_DUPLEX, DC_COLORDEVICE};
            mode.d.dmOrientation = 2;
            mode.d.dmFields |= DM_ORIENTATION;
            for (i = 0; i < 10; i++) {
                n = caps(device, at, asked[i], NULL, &mode.d, 1); error = GetLastError();
                printf("cap-landscape %u -> %d %lu\n", asked[i], n, error);
            }
            memset(out, 0xCC, sizeof out);
            n = caps(device, at, DC_PAPERSIZE, out, &mode.d, 1);
            printf("cap-landscape-size -> %d: %ldx%ld\n", n, ((LONG *)out)[0], ((LONG *)out)[1]);
        }
        if (h) ClosePrinter(h);
    }
    fflush(stdout);
}

int main(void) {
    DWORD needed = 0, count = 0, size = 256, i;
    BOOL ok;
    printf("printers: PRINTER_INFO_2W=%u\n", (unsigned)sizeof(PRINTER_INFO_2W));
    ok = EnumPrintersW(PRINTER_ENUM_LOCAL, NULL, 2, room.b, sizeof room.b, &needed, &count);
    printf("enum -> %d count=%lu\n", ok, count);
    for (i = 0; ok && i < count; i++) {
        PRINTER_INFO_2W *p = (PRINTER_INFO_2W *)room.b + i;
        printf("printer "); showw(p->pPrinterName, 255); printf(" port "); showw(p->pPortName, 255);
        printf(" driver "); showw(p->pDriverName, 255); printf("\n");
        if (i == 0 || wcsstr(p->pPrinterName, L"Print to PDF")) {
            wcscpy(printer, p->pPrinterName);
            wcscpy(port, p->pPortName);
        }
    }
    {
        WCHAR name[256];
        ok = GetDefaultPrinterW(name, &size);
        printf("default -> %d ", ok);
        if (ok) showw(name, 255);
        printf("\n");
    }
    if (!printer[0]) { printf("no printer\n"); return 0; }
    WideCharToMultiByte(CP_ACP, 0, printer, -1, printera, sizeof printera, NULL, NULL);
    WideCharToMultiByte(CP_ACP, 0, port, -1, porta, sizeof porta, NULL, NULL);
    queries(1);
    queries(0);
    capabilities(1);
    capabilities(0);
    printf("done\n");
    return 0;
}
