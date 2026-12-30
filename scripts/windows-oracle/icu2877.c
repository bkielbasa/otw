/* Windows' own ICU calendar functions (icuin.dll in System32) and the few
 * of icuuc.dll that go with them, which the MariaDB 11.4 server imports
 * (#2877): which of the three DLLs exports what, the machine's zone as an
 * IANA name, setting the default, the zone list by type, region and
 * offset, the summer time's savings, the names of a zone in four styles
 * and several locales, a calendar's 23 fields at several moments, the
 * conversions between bytes and UTF-16, and the argument checks.
 *
 * Built: cl /nologo /W3 icu2877.c (x86 and x64)
 * Run:   icu2877            everything
 *        icu2877 zone TEXT  the machine's zone alone (after tzutil /s)
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdint.h>

typedef uint16_t UChar;
typedef int UErrorCode;
typedef void *UCalendar;
typedef void *UEnumeration;

static UCalendar(__cdecl *ucal_open)(const UChar *, int32_t, const char *, int, UErrorCode *);
static void(__cdecl *ucal_close)(UCalendar);
static int32_t(__cdecl *ucal_get)(const UCalendar, int, UErrorCode *);
static void(__cdecl *ucal_setMillis)(UCalendar, double, UErrorCode *);
static int32_t(__cdecl *ucal_getDefaultTimeZone)(UChar *, int32_t, UErrorCode *);
static void(__cdecl *ucal_setDefaultTimeZone)(const UChar *, UErrorCode *);
static int32_t(__cdecl *ucal_getDSTSavings)(const UChar *, UErrorCode *);
static int32_t(__cdecl *ucal_getTimeZoneDisplayName)(const UCalendar, int, const char *, UChar *, int32_t, UErrorCode *);
static UEnumeration(__cdecl *ucal_openTimeZoneIDEnumeration)(int, const char *, const int32_t *, UErrorCode *);
static const char *(__cdecl *uenum_next)(UEnumeration, int32_t *, UErrorCode *);
static void(__cdecl *uenum_close)(UEnumeration);
static UChar *(__cdecl *u_uastrncpy)(UChar *, const char *, int32_t);
static char *(__cdecl *u_austrncpy)(char *, const UChar *, int32_t);

static const char *NAMES[] = {
    "ucal_open", "ucal_close", "ucal_get", "ucal_setMillis", "ucal_getDefaultTimeZone", "ucal_setDefaultTimeZone",
    "ucal_getDSTSavings", "ucal_getTimeZoneDisplayName", "ucal_openTimeZoneIDEnumeration", "uenum_next", "uenum_close",
    "u_uastrncpy", "u_austrncpy", "ucnv_open", "udat_open"};

static void *need(HMODULE dll, const char *name)
{
    void *p = (void *)GetProcAddress(dll, name);
    if (!p) {
        printf("no %s\n", name);
        exit(2);
    }
    return p;
}

static UChar *wide(const char *text)
{
    static UChar buffers[8][256];
    static int at;
    UChar *out = buffers[at++ % 8];
    int i = 0;
    for (; text[i]; i++)
        out[i] = (unsigned char)text[i];
    out[i] = 0;
    return out;
}

/* UTF-16 as ASCII, others \xxxx */
static void show(const UChar *text, int len)
{
    int i;
    putchar('"');
    for (i = 0; i < len; i++)
        if (text[i] >= 32 && text[i] < 127)
            putchar(text[i]);
        else
            printf("\\%04x", text[i]);
    putchar('"');
}

static void exports(void)
{
    const char *dlls[] = {"icu.dll", "icuuc.dll", "icuin.dll"};
    int d, n;
    for (d = 0; d < 3; d++) {
        HMODULE dll = LoadLibraryA(dlls[d]);
        printf("E %s %s:", dlls[d], dll ? "loaded" : "missing");
        for (n = 0; dll && n < sizeof NAMES / sizeof *NAMES; n++)
            printf(" %s=%d", NAMES[n], GetProcAddress(dll, NAMES[n]) != NULL);
        printf("\n");
    }
}

static void names_of(const char *zone, const char *locale)
{
    UErrorCode e = 0;
    UCalendar cal = ucal_open(zone ? wide(zone) : NULL, -1, locale, 1, &e);
    int style;
    printf("N %s %s open=%d", zone ? zone : "(default)", locale ? locale : "(null)", e);
    for (style = 0; style < 4; style++) {
        UChar out[128];
        int32_t len;
        e = 0;
        len = ucal_getTimeZoneDisplayName(cal, style, locale, out, 128, &e);
        printf(" %d=%d,", style, e);
        show(out, len);
    }
    printf("\n");
    ucal_close(cal);
}

static void fields(const char *zone, const char *locale, int type, double millis)
{
    UErrorCode e = 0;
    UCalendar cal = ucal_open(zone ? wide(zone) : NULL, -1, locale, type, &e);
    int f;
    printf("F %s %s %d %.0f open=%d", zone ? zone : "(default)", locale ? locale : "(null)", type, millis, e);
    e = 0;
    ucal_setMillis(cal, millis, &e);
    printf(" set=%d", e);
    for (f = 0; f < 23; f++) {
        int32_t v = ucal_get(cal, f, &e);
        printf(" %d", v);
        if (e) {
            printf("(%d)", e);
            e = 0;
        }
    }
    printf("\n");
    ucal_close(cal);
}

static void list(const char *label, int type, const char *region, const int32_t *offset, int all)
{
    UErrorCode e = 0;
    UEnumeration en = ucal_openTimeZoneIDEnumeration(type, region, offset, &e);
    int count = 0;
    printf("L %s type=%d region=%s offset=", label, type, region ? region : "(null)");
    if (offset)
        printf("%d", *offset);
    else
        printf("-");
    printf(" open=%d %s", e, en ? "enum" : "NULL");
    if (en) {
        for (;;) {
            int32_t len = -7;
            const char *id = uenum_next(en, &len, &e);
            if (!id) {
                printf(" end=%d,%d", len, e);
                break;
            }
            if (len != (int32_t)strlen(id))
                printf(" LEN%d", len);
            if (all || count < 6)
                printf(" %s", id);
            count++;
        }
        printf(" count=%d", count);
        uenum_close(en);
    }
    printf("\n");
}

static void savings(const char *zone)
{
    UErrorCode e = 0;
    int32_t v = ucal_getDSTSavings(zone ? wide(zone) : NULL, &e);
    printf("S %s %d err=%d\n", zone ? zone : "(null)", v, e);
}

static void default_with(int cap)
{
    UChar out[64];
    UErrorCode e = 0;
    int32_t len;
    int i;
    for (i = 0; i < 64; i++)
        out[i] = 0x7E;
    len = ucal_getDefaultTimeZone(cap < 0 ? NULL : out, cap < 0 ? 0 : cap, &e);
    printf("D cap=%d len=%d err=%d ", cap, len, e);
    show(out, 16);
    printf("\n");
}

static void set_default(const char *zone)
{
    UErrorCode e = 0;
    ucal_setDefaultTimeZone(zone ? wide(zone) : NULL, &e);
    printf("SD %s err=%d ", zone ? zone : "(null)", e);
    default_with(32);
}

static void to_wide(const char *label, const char *source, int n)
{
    UChar out[12];
    UChar *r;
    int i;
    for (i = 0; i < 12; i++)
        out[i] = 0xCCCC;
    r = u_uastrncpy(out, source, n);
    printf("W %s n=%d same=%d", label, n, r == out);
    for (i = 0; i < 12; i++)
        printf(" %04x", out[i]);
    printf("\n");
}

static void to_bytes(const char *label, const UChar *source, int n)
{
    unsigned char out[12];
    char *r;
    int i;
    memset(out, 0xCC, sizeof out);
    r = u_austrncpy((char *)out, source, n);
    printf("B %s n=%d same=%d", label, n, r == (char *)out);
    for (i = 0; i < 12; i++)
        printf(" %02x", out[i]);
    printf("\n");
}

static void machine(const char *label)
{
    UErrorCode e = 0;
    UChar out[64];
    int32_t len = ucal_getDefaultTimeZone(out, 64, &e);
    UCalendar cal;
    double when[] = {1736942400000.0, 1752580800000.0};
    int i;
    printf("Z %s geo=%d: ", label, (int)GetUserGeoID(16));
    show(out, len);
    printf(" err=%d savings=%d", e, ucal_getDSTSavings(out, &e));
    cal = ucal_open(NULL, -1, "en_US", 1, &e);
    for (i = 0; i < 2; i++) {
        ucal_setMillis(cal, when[i], &e);
        printf(" %d+%d", ucal_get(cal, 15, &e), ucal_get(cal, 16, &e));
    }
    printf(" err=%d\n", e);
    ucal_close(cal);
}

int main(int argc, char **argv)
{
    static const char *zones[] = {
        "Europe/Warsaw", "Europe/Berlin", "Europe/London", "Europe/Dublin", "Europe/Moscow", "America/New_York",
        "America/Chicago", "America/Denver", "America/Phoenix", "America/Los_Angeles", "America/Anchorage",
        "America/Adak", "Pacific/Honolulu", "America/Halifax", "America/St_Johns", "America/Sao_Paulo", "Asia/Tokyo",
        "Asia/Kolkata", "Asia/Kathmandu", "Asia/Shanghai", "Australia/Sydney", "Australia/Lord_Howe",
        "Pacific/Chatham", "Africa/Casablanca", "Africa/Abidjan", "Atlantic/Reykjavik", "UTC", "Etc/UTC", "GMT",
        "Etc/GMT+12", "Etc/GMT-14", "EST5EDT", "CET", "GMT+02:30", "GMT-5", "Nowhere/Zone", "europe/warsaw"};
    static const char *locales[] = {"en_US", "en", "en_GB", "pl_PL", "de_DE", "C", ""};
    double moments[] = {0.0, -1.0, 1736942400000.0, 1752580800000.0, 1735689599999.0, 1767225600123.0,
                        1743296399999.0, 1743296400000.0, 1761440399999.0, 1761440400000.0, -12219292800001.0,
                        -12219292800000.0, -62135769600001.0, 253402300800000.0, 1709208000000.5};
    int32_t offsets[] = {0, 3600000, -18000000, 19800000, 12345};
    HMODULE in = LoadLibraryA("icuin.dll"), uc = LoadLibraryA("icuuc.dll");
    int i, j;
    if (!in || !uc) {
        printf("missing\n");
        return 1;
    }
#define IN(name) *(void **)&name = need(in, #name)
#define UC(name) *(void **)&name = need(uc, #name)
    IN(ucal_open);
    IN(ucal_close);
    IN(ucal_get);
    IN(ucal_setMillis);
    IN(ucal_getDefaultTimeZone);
    IN(ucal_setDefaultTimeZone);
    IN(ucal_getDSTSavings);
    IN(ucal_getTimeZoneDisplayName);
    IN(ucal_openTimeZoneIDEnumeration);
    UC(uenum_next);
    UC(uenum_close);
    UC(u_uastrncpy);
    UC(u_austrncpy);
    if (argc > 2) {
        machine(argv[2]);
        return 0;
    }
    exports();
    machine("as-is");
    for (i = -1; i <= 24; i++)
        default_with(i);
    set_default("America/New_York");
    set_default("Europe/Warsaw");
    default_with(12);
    default_with(13);
    default_with(14);
    set_default("Nowhere/Zone");
    set_default("europe/warsaw");
    set_default("GMT+2");
    set_default("Asia/Calcutta");
    set_default("");
    set_default("Europe/Warsaw");
    for (i = 0; i < sizeof zones / sizeof *zones; i++) {
        savings(zones[i]);
        names_of(zones[i], "en_US");
        fields(zones[i], "en_US", 1, 1736942400000.0);
        fields(zones[i], "en_US", 1, 1752580800000.0);
    }
    for (i = 0; i < sizeof locales / sizeof *locales; i++) {
        names_of("Europe/Warsaw", locales[i]);
        names_of("America/New_York", locales[i]);
        names_of("Europe/London", locales[i]);
        fields("Europe/Warsaw", locales[i], 1, 1735689599999.0);
    }
    names_of(NULL, NULL);
    for (i = 0; i < sizeof moments / sizeof *moments; i++) {
        fields("Europe/Warsaw", "en_US", 1, moments[i]);
        fields("America/New_York", "en_US", 1, moments[i]);
        fields("Europe/Warsaw", "de_DE", 1, moments[i]);
        fields("UTC", "en_US", 0, moments[i]);
        fields(NULL, NULL, 1, moments[i]);
    }
    /* years' ends: the week fields */
    for (i = 0; i < 12; i++)
        for (j = -3; j < 4; j++) {
            double when = 1420070400000.0 + 86400000.0 * (365.0 * i + (i + 1) / 4 + j);
            fields("UTC", "en_US", 1, when);
            fields("UTC", "de_DE", 1, when);
        }
    for (j = 0; j < 3; j++) {
        list("whole", j, NULL, NULL, 1);
        for (i = 0; i < 5; i++)
            list("offset", j, NULL, &offsets[i], 1);
        list("region", j, "PL", NULL, 1);
        list("region", j, "US", &offsets[2], 1);
        list("region", j, "001", NULL, 1);
        list("region", j, "pl", NULL, 1);
        list("region", j, "XQ", NULL, 1);
    }
    list("bad-type", 3, NULL, NULL, 0);
    {
        /* every zone's names in English: which have a short one */
        UErrorCode e = 0;
        UEnumeration en = ucal_openTimeZoneIDEnumeration(1, NULL, NULL, &e);
        const char *id;
        while ((id = uenum_next(en, NULL, &e)) != NULL)
            names_of(id, "en_US");
        uenum_close(en);
    }
    {
        static const UChar text[] = {'A', 0x20AC, 0xE9, 0x141, 0xD83D, 0xDE00, 'z', 0};
        static const UChar plain[] = {'E', 'u', 'r', 'o', 'p', 'e', 0};
        int counts[] = {0, 1, 3, 5, 6, 7, 8, 12, -1};
        for (i = 0; i < 9; i++) {
            to_wide("Europe", "Europe", counts[i]);
            to_wide("high", "A\x80\xE9\x81\xFFz", counts[i]);
            to_bytes("Europe", plain, counts[i]);
            to_bytes("high", text, counts[i]);
        }
    }
    {
        /* the argument checks */
        UChar out[64];
        UErrorCode e;
        UCalendar cal;
        int32_t v;
        e = 5;
        cal = ucal_open(NULL, -1, "en_US", 1, &e);
        printf("A open failed-before %s err=%d\n", cal ? "cal" : "NULL", e);
        e = 0;
        cal = ucal_open(wide("Europe/WarsawXX"), 13, "en_US", 1, &e);
        printf("A open len=13 %s err=%d\n", cal ? "cal" : "NULL", e);
        e = 0;
        v = ucal_getTimeZoneDisplayName(cal, 1, "en_US", out, 3, &e);
        printf("A name cap=3 %d err=%d\n", v, e);
        e = 0;
        v = ucal_getTimeZoneDisplayName(cal, 1, "en_US", NULL, 0, &e);
        printf("A name cap=0 %d err=%d\n", v, e);
        e = 0;
        v = ucal_getTimeZoneDisplayName(cal, 1, "en_US", out, 5, &e);
        printf("A name cap=5 %d err=%d\n", v, e);
        e = 5;
        v = ucal_getTimeZoneDisplayName(cal, 1, "en_US", out, 64, &e);
        printf("A name failed-before %d err=%d\n", v, e);
        e = 5;
        v = ucal_get(cal, 1, &e);
        printf("A get failed-before %d err=%d\n", v, e);
        e = 0;
        v = ucal_getDSTSavings(wide(""), &e);
        printf("A savings empty %d err=%d\n", v, e);
        e = 5;
        v = ucal_getDefaultTimeZone(out, 64, &e);
        printf("A default failed-before %d err=%d\n", v, e);
        e = 5;
        printf("A enum failed-before %s", ucal_openTimeZoneIDEnumeration(0, NULL, NULL, &e) ? "enum" : "NULL");
        printf(" err=%d\n", e);
        e = 0;
        ucal_setMillis(cal, 1e300, &e);
        printf("A millis 1e300 err=%d year=%d", e, ucal_get(cal, 1, &e));
        printf(" err=%d\n", e);
        ucal_close(cal);
        ucal_close(NULL);
        uenum_close(NULL);
        printf("A closed NULL\n");
    }
    return 0;
}
