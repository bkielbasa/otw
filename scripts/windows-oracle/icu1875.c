/* Windows' own ICU converters (icuuc.dll in System32), the API Qt 6's
 * QStringConverter calls when it is built against the system ICU (#1875):
 * which names open, the converter's name and its MIME and IANA names, its
 * sizes and substitution bytes; conversions both ways with the default
 * callbacks and with a callback of the program's that calls
 * UCNV_TO_U_CALLBACK_SUBSTITUTE and ucnv_cbToUWriteUChars as Qt's do;
 * streaming (a character split over two calls, a truncated one at the
 * end), a target that is too small, the offsets, the argument checks and
 * ucnv_compareNames. Every function is looked up in icuuc.dll by name.
 *
 * Built: cl /nologo /W3 icu1875.c (x86 and x64)
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdint.h>

typedef uint16_t UChar;
typedef int32_t UChar32;
typedef int8_t UBool;
typedef int UErrorCode;
typedef struct UConverter UConverter;
typedef struct {
    uint16_t size;
    UBool flush;
    UConverter *converter;
    const char *source;
    const char *sourceLimit;
    UChar *target;
    const UChar *targetLimit;
    int32_t *offsets;
} ToUArgs;
typedef struct {
    uint16_t size;
    UBool flush;
    UConverter *converter;
    const UChar *source;
    const UChar *sourceLimit;
    char *target;
    const char *targetLimit;
    int32_t *offsets;
} FromUArgs;
typedef void(__cdecl *ToUCallback)(const void *, ToUArgs *, const char *, int32_t, int, UErrorCode *);
typedef void(__cdecl *FromUCallback)(const void *, FromUArgs *, const UChar *, int32_t, UChar32, int, UErrorCode *);

static UConverter *(__cdecl *ucnv_open)(const char *, UErrorCode *);
static void(__cdecl *ucnv_close)(UConverter *);
static void(__cdecl *ucnv_reset)(UConverter *);
static const char *(__cdecl *ucnv_getName)(const UConverter *, UErrorCode *);
static const char *(__cdecl *ucnv_getStandardName)(const char *, const char *, UErrorCode *);
static int8_t(__cdecl *ucnv_getMaxCharSize)(const UConverter *);
static int8_t(__cdecl *ucnv_getMinCharSize)(const UConverter *);
static void(__cdecl *ucnv_getSubstChars)(const UConverter *, char *, int8_t *, UErrorCode *);
static void(__cdecl *ucnv_setSubstChars)(UConverter *, const char *, int8_t, UErrorCode *);
static void(__cdecl *ucnv_toUnicode)(UConverter *, UChar **, const UChar *, const char **, const char *, int32_t *, UBool, UErrorCode *);
static void(__cdecl *ucnv_fromUnicode)(UConverter *, char **, const char *, const UChar **, const UChar *, int32_t *, UBool, UErrorCode *);
static void(__cdecl *ucnv_setToUCallBack)(UConverter *, ToUCallback, const void *, ToUCallback *, const void **, UErrorCode *);
static void(__cdecl *ucnv_setFromUCallBack)(UConverter *, FromUCallback, const void *, FromUCallback *, const void **, UErrorCode *);
static void(__cdecl *ucnv_getToUCallBack)(const UConverter *, ToUCallback *, const void **);
static void(__cdecl *ucnv_getFromUCallBack)(const UConverter *, FromUCallback *, const void **);
static int32_t(__cdecl *ucnv_toUCountPending)(const UConverter *, UErrorCode *);
static int32_t(__cdecl *ucnv_fromUCountPending)(const UConverter *, UErrorCode *);
static void(__cdecl *ucnv_cbToUWriteUChars)(ToUArgs *, const UChar *, int32_t, int32_t, UErrorCode *);
static void(__cdecl *ucnv_cbFromUWriteBytes)(FromUArgs *, const char *, int32_t, int32_t, UErrorCode *);
static void(__cdecl *ucnv_cbFromUWriteUChars)(FromUArgs *, const UChar **, const UChar *, int32_t, UErrorCode *);
static ToUCallback UCNV_TO_U_CALLBACK_SUBSTITUTE, UCNV_TO_U_CALLBACK_STOP, UCNV_TO_U_CALLBACK_SKIP, UCNV_TO_U_CALLBACK_ESCAPE;
static FromUCallback UCNV_FROM_U_CALLBACK_SUBSTITUTE, UCNV_FROM_U_CALLBACK_STOP, UCNV_FROM_U_CALLBACK_SKIP;
static int32_t(__cdecl *ucnv_countAvailable)(void);
static const char *(__cdecl *ucnv_getAvailableName)(int32_t);
static const char *(__cdecl *ucnv_getDefaultName)(void);
static int(__cdecl *ucnv_compareNames)(const char *, const char *);
static uint16_t(__cdecl *ucnv_countAliases)(const char *, UErrorCode *);
static const char *(__cdecl *ucnv_getAlias)(const char *, uint16_t, UErrorCode *);
static const char *(__cdecl *u_errorName)(UErrorCode);

static HMODULE icu;
static void *get(const char *name)
{
    void *p = (void *)GetProcAddress(icu, name);
    if (!p)
        printf("export %s missing\n", name);
    return p;
}
#define GET(f) *(void **)&f = get(#f)

static void hex(const char *label, const void *data, int count, int unit)
{
    int i;
    printf(" %s=", label);
    if (count == 0)
        printf("-");
    for (i = 0; i < count; i++) {
        if (unit == 1)
            printf("%s%02x", i ? " " : "", ((const unsigned char *)data)[i]);
        else if (unit == 2)
            printf("%s%04x", i ? " " : "", ((const UChar *)data)[i]);
        else
            printf("%s%d", i ? " " : "", ((const int32_t *)data)[i]);
    }
}

static const char *str(const char *s)
{
    return s ? s : "(null)";
}

/* One toUnicode call: bytes in, the units out, how far each pointer got. */
static void to_u(UConverter *cnv, const char *label, const unsigned char *in, int inlen, int room, UBool flush, int with_offsets)
{
    UChar out[300];
    int32_t offsets[300];
    UChar *target = out;
    const char *source = (const char *)in;
    UErrorCode err = 0;
    memset(out, 0xcc, sizeof out);
    ucnv_toUnicode(cnv, &target, out + room, &source, (const char *)in + inlen, with_offsets ? offsets : NULL, flush, &err);
    printf("T %s room=%d flush=%d -> err=%d read=%d wrote=%d", label, room, flush, err, (int)(source - (const char *)in), (int)(target - out));
    hex("units", out, (int)(target - out), 2);
    if (with_offsets)
        hex("offsets", offsets, (int)(target - out), 4);
    err = 0;
    printf(" pending=%d\n", ucnv_toUCountPending(cnv, &err));
}

static void from_u(UConverter *cnv, const char *label, const UChar *in, int inlen, int room, UBool flush, int with_offsets)
{
    char out[300];
    int32_t offsets[300];
    char *target = out;
    const UChar *source = in;
    UErrorCode err = 0;
    memset(out, 0xcc, sizeof out);
    ucnv_fromUnicode(cnv, &target, out + room, &source, in + inlen, with_offsets ? offsets : NULL, flush, &err);
    printf("F %s room=%d flush=%d -> err=%d read=%d wrote=%d", label, room, flush, err, (int)(source - in), (int)(target - out));
    hex("bytes", out, (int)(target - out), 1);
    if (with_offsets)
        hex("offsets", offsets, (int)(target - out), 4);
    err = 0;
    printf(" pending=%d\n", ucnv_fromUCountPending(cnv, &err));
}

static const char *names[] = {
    "UTF-8", "utf8", "UTF8", "utf-8", "UTF-16", "UTF-16LE", "UTF-16BE", "UTF16_PlatformEndian", "UTF-32", "UTF-32LE", "UTF-32BE",
    "ISO-8859-1", "latin1", "l1", "iso_8859-1", "ISO8859_1", "8859_1", "US-ASCII", "ascii", "ANSI_X3.4-1968", "windows-1252", "cp1252",
    "ibm-5348", "windows-1250", "cp1250", "windows-1251", "cp1251", "windows-1253", "Shift_JIS", "SJIS", "windows-31j", "cp932", "MS932",
    "windows-932", "GBK", "cp936", "windows-936", "GB2312", "GB18030", "Big5", "cp950", "windows-950", "EUC-KR", "cp949", "windows-949",
    "KS_C_5601-1987", "IBM437", "cp437", "437", "IBM850", "cp850", "IBM852", "IBM866", "cp866", "KOI8-R", "ISO-8859-2", "ISO-8859-5",
    "ISO-8859-15", "EUC-JP", "ISO-2022-JP", "windows-1254", "windows-1257", "x-mac-roman", "macintosh", "nonsense-codec", "", NULL,
};

static int ctx_tag = 7;
static void __cdecl my_to_u(const void *context, ToUArgs *args, const char *units, int32_t length, int reason, UErrorCode *err)
{
    printf("  toU callback context=%s size=%d flush=%d reason=%d err=%d length=%d", context == &ctx_tag ? "mine" : context ? "other" : "NULL",
           args ? args->size : -1, args ? args->flush : -1, reason, *err, length);
    hex("units", units, length, 1);
    if (args)
        printf(" source-left=%d target-left=%d offsets=%s", (int)(args->sourceLimit - args->source), (int)(args->targetLimit - args->target),
               args->offsets ? "set" : "NULL");
    printf("\n");
    if (reason <= 2) {
        if (length == 2) {
            UChar two[3] = {'<', '>', '!'};
            *err = 0;
            ucnv_cbToUWriteUChars(args, two, 3, 0, err);
            printf("  cbToUWriteUChars -> err=%d\n", *err);
            return;
        }
        UCNV_TO_U_CALLBACK_SUBSTITUTE(NULL, args, units, length, reason, err);
        printf("  substitute -> err=%d\n", *err);
    }
}

static void __cdecl my_from_u(const void *context, FromUArgs *args, const UChar *units, int32_t length, UChar32 cp, int reason, UErrorCode *err)
{
    printf("  fromU callback context=%s size=%d flush=%d reason=%d err=%d length=%d cp=%x", context == &ctx_tag ? "mine" : context ? "other" : "NULL",
           args ? args->size : -1, args ? args->flush : -1, reason, *err, length, cp);
    hex("units", units, length, 2);
    printf("\n");
    if (reason <= 2) {
        if (cp == 0x4e2d) {
            UChar three[3] = {'[', '?', ']'};
            const UChar *s = three;
            *err = 0;
            ucnv_cbFromUWriteUChars(args, &s, three + 3, 0, err);
            printf("  cbFromUWriteUChars -> err=%d read=%d\n", *err, (int)(s - three));
            return;
        }
        UCNV_FROM_U_CALLBACK_SUBSTITUTE(NULL, args, units, length, cp, reason, err);
        printf("  substitute -> err=%d\n", *err);
    }
}

int main(void)
{
    UErrorCode err;
    UConverter *cnv;
    int i, j;
    static const UChar text[] = {'A', 0xe9, 0x20ac, 0x105, 0x4e2d, 0xa0, 0xfffd, 0xd83d, 0xde00, 0xd800, 'B'};
    static const unsigned char tail[] = {0x80, 0x81, 0x8d, 0x8f, 0x90, 0x9d, 0xa0, 0xa4, 0xaa, 0xd2, 0xff};

    setvbuf(stdout, NULL, _IONBF, 0);
    icu = LoadLibraryW(L"icuuc.dll");
    printf("icuuc.dll %s pointer=%u\n", icu ? "loaded" : "missing", (unsigned)sizeof(void *));
    if (!icu)
        return 1;
    GET(ucnv_open); GET(ucnv_close); GET(ucnv_reset); GET(ucnv_getName); GET(ucnv_getStandardName); GET(ucnv_getMaxCharSize);
    GET(ucnv_getMinCharSize); GET(ucnv_getSubstChars); GET(ucnv_setSubstChars); GET(ucnv_toUnicode); GET(ucnv_fromUnicode);
    GET(ucnv_setToUCallBack); GET(ucnv_setFromUCallBack); GET(ucnv_getToUCallBack); GET(ucnv_getFromUCallBack); GET(ucnv_toUCountPending);
    GET(ucnv_fromUCountPending); GET(ucnv_cbToUWriteUChars); GET(ucnv_cbFromUWriteBytes); GET(ucnv_cbFromUWriteUChars);
    GET(UCNV_TO_U_CALLBACK_SUBSTITUTE); GET(UCNV_TO_U_CALLBACK_STOP); GET(UCNV_TO_U_CALLBACK_SKIP); GET(UCNV_TO_U_CALLBACK_ESCAPE);
    GET(UCNV_FROM_U_CALLBACK_SUBSTITUTE); GET(UCNV_FROM_U_CALLBACK_STOP); GET(UCNV_FROM_U_CALLBACK_SKIP);
    GET(ucnv_countAvailable); GET(ucnv_getAvailableName); GET(ucnv_getDefaultName); GET(ucnv_compareNames); GET(ucnv_countAliases);
    GET(ucnv_getAlias); GET(u_errorName);
    {
        HMODULE all = LoadLibraryW(L"icu.dll"), in = LoadLibraryW(L"icuin.dll"), eng = LoadLibraryW(L"dbgeng.dll");
        printf("icu.dll %s icuin.dll %s dbgeng.dll %s\n", all ? "loaded" : "missing", in ? "loaded" : "missing", eng ? "loaded" : "missing");
        if (eng) {
            typedef HRESULT(__stdcall * DebugCreateFn)(REFIID, void **);
            static const GUID unknown = {0x00000000, 0x0000, 0x0000, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
            static const GUID client = {0x27fe5639, 0x8407, 0x4f47, {0x83, 0x64, 0xee, 0x11, 0x8f, 0xb0, 0x8a, 0xc8}};
            static const GUID bogus = {0x12345678, 0x1234, 0x1234, {1, 2, 3, 4, 5, 6, 7, 8}};
            DebugCreateFn create = (DebugCreateFn)GetProcAddress(eng, "DebugCreate");
            void *object = (void *)0x5555;
            if (create) {
                printf("DebugCreate(IUnknown) -> %08lx object=%s\n", create(&unknown, &object), object == (void *)0x5555 ? "untouched" : object ? "set" : "NULL");
                object = (void *)0x5555;
                printf("DebugCreate(IDebugClient) -> %08lx object=%s\n", create(&client, &object), object == (void *)0x5555 ? "untouched" : object ? "set" : "NULL");
                object = (void *)0x5555;
                printf("DebugCreate(bogus) -> %08lx object=%s\n", create(&bogus, &object), object == (void *)0x5555 ? "untouched" : object ? "set" : "NULL");
            }
        }
    }
    for (i = 0; i <= 16; i++)
        printf("u_errorName(%d)=%s\n", i, u_errorName(i));
    printf("u_errorName(-122)=%s u_errorName(-128)=%s\n", u_errorName(-122), u_errorName(-128));
    printf("default=%s count=%d\n", str(ucnv_getDefaultName()), ucnv_countAvailable());
    for (i = 0; i < ucnv_countAvailable(); i++)
        printf("available %d %s\n", i, ucnv_getAvailableName(i));
    printf("available %d %s\n", ucnv_countAvailable(), str(ucnv_getAvailableName(ucnv_countAvailable())));

    /* The names: what opens, as what. */
    for (i = 0; i < (int)(sizeof names / sizeof names[0]); i++) {
        char subst[8];
        int8_t len = 8;
        const char *name, *mime, *iana;
        UErrorCode e1 = 0, e2 = 0, e3 = 0;
        err = 0;
        cnv = ucnv_open(names[i], &err);
        printf("O \"%s\" -> err=%d %s", str(names[i]), err, cnv ? "open" : "NULL");
        if (!cnv) {
            printf("\n");
            continue;
        }
        name = ucnv_getName(cnv, &e1);
        mime = ucnv_getStandardName(name, "MIME", &e2);
        iana = ucnv_getStandardName(name, "IANA", &e3);
        printf(" name=%s(%d) mime=%s(%d) iana=%s(%d) max=%d min=%d", str(name), e1, str(mime), e2, str(iana), e3, ucnv_getMaxCharSize(cnv),
               ucnv_getMinCharSize(cnv));
        err = 0;
        ucnv_getSubstChars(cnv, subst, &len, &err);
        printf(" subst(%d)", err);
        hex("", subst, err ? 0 : len, 1);
        err = 0;
        printf(" aliases=%d", ucnv_countAliases(name, &err));
        for (j = 0; j < 4; j++) {
            err = 0;
            printf(" %s", str(ucnv_getAlias(name, (uint16_t)j, &err)));
        }
        err = 0;
        mime = ucnv_getStandardName(names[i], "MIME", &err);
        printf(" mime-of-alias=%s(%d)\n", str(mime), err);
        ucnv_close(cnv);
    }

    /* Conversions with the default callbacks, per converter. */
    for (i = 0; i < (int)(sizeof names / sizeof names[0]) - 3; i++) {
        unsigned char bytes[256];
        char label[64];
        err = 0;
        cnv = ucnv_open(names[i], &err);
        if (!cnv)
            continue;
        printf("C %s\n", names[i]);
        sprintf(label, "%s:text", names[i]);
        from_u(cnv, label, text, 11, 300, 1, 0);
        ucnv_reset(cnv);
        for (j = 0; j < 128; j++)
            bytes[j] = (unsigned char)(0x80 + j);
        sprintf(label, "%s:upper", names[i]);
        to_u(cnv, label, bytes, 128, 300, 1, 0);
        ucnv_reset(cnv);
        sprintf(label, "%s:tail", names[i]);
        to_u(cnv, label, tail, sizeof tail, 300, 1, 1);
        ucnv_close(cnv);
    }

    /* Streaming and short targets. */
    {
        static const unsigned char e_acute[] = {'A', 0xc3, 0xa9, 'B'};
        static const unsigned char smile[] = {0xf0, 0x9f, 0x98, 0x80, 'Z'};
        static const unsigned char sjis[] = {'a', 0x82, 0xa0, 'b'};
        static const unsigned char bad8[] = {'a', 0xc3, 'b', 0xff, 'c', 0xe4, 0xb8, 'd', 0xc0, 0x80, 0xed, 0xa0, 0x80, 'e'};
        static const UChar wide[] = {'x', 0xe9, 0x4e2d, 0xd83d, 0xde00, 'y'};
        static const UChar split[] = {'p', 0xd83d};
        static const UChar rest[] = {0xde00, 'q'};

        err = 0;
        cnv = ucnv_open("UTF-8", &err);
        to_u(cnv, "utf8 A+lead", e_acute, 2, 300, 0, 1);
        to_u(cnv, "utf8 trail+B", e_acute + 2, 2, 300, 1, 1);
        to_u(cnv, "utf8 A+lead flush", e_acute, 2, 300, 1, 1);
        to_u(cnv, "utf8 then", e_acute + 3, 1, 300, 1, 1);
        to_u(cnv, "utf8 smile room1", smile, 5, 1, 1, 1);
        to_u(cnv, "utf8 smile next", smile + 4, 1, 300, 1, 1);
        to_u(cnv, "utf8 AeB room2", e_acute, 4, 2, 1, 1);
        to_u(cnv, "utf8 AeB room2 next", e_acute + 3, 1, 300, 1, 1);
        to_u(cnv, "utf8 bad", bad8, sizeof bad8, 300, 1, 1);
        ucnv_reset(cnv);
        to_u(cnv, "utf8 smile 3 bytes", smile, 3, 300, 0, 1);
        ucnv_reset(cnv);
        to_u(cnv, "utf8 after reset", smile + 3, 2, 300, 1, 1);
        from_u(cnv, "utf8 wide", wide, 6, 300, 1, 1);
        from_u(cnv, "utf8 wide room2", wide, 6, 2, 1, 1);
        from_u(cnv, "utf8 wide room2 next", wide + 2, 4, 300, 1, 1);
        from_u(cnv, "utf8 split", split, 2, 300, 0, 1);
        from_u(cnv, "utf8 rest", rest, 2, 300, 1, 1);
        from_u(cnv, "utf8 split flush", split, 2, 300, 1, 1);
        from_u(cnv, "utf8 room0", wide, 6, 0, 1, 0);
        {
            /* The argument checks. */
            UChar out[8];
            UChar *t = out;
            const char *s = (const char *)e_acute;
            err = 15;
            ucnv_toUnicode(cnv, &t, out + 8, &s, s + 4, NULL, 1, &err);
            printf("A failure on entry -> err=%d read=%d wrote=%d\n", err, (int)(s - (const char *)e_acute), (int)(t - out));
            err = 0;
            ucnv_toUnicode(NULL, &t, out + 8, &s, s + 4, NULL, 1, &err);
            printf("A NULL converter -> err=%d\n", err);
            err = 0;
            ucnv_toUnicode(cnv, &t, out, &s, s + 4, NULL, 1, &err);
            printf("A target==limit -> err=%d read=%d\n", err, (int)(s - (const char *)e_acute));
            err = 0;
            t = out + 4;
            ucnv_toUnicode(cnv, &t, out, &s, s + 4, NULL, 1, &err);
            printf("A target>limit -> err=%d\n", err);
            err = 0;
            t = out;
            ucnv_toUnicode(cnv, &t, out + 8, &s, s - 1, NULL, 1, &err);
            printf("A source>limit -> err=%d\n", err);
            err = 0;
            ucnv_toUnicode(cnv, NULL, out + 8, &s, s + 4, NULL, 1, &err);
            printf("A NULL target -> err=%d\n", err);
            err = 0;
            t = out;
            ucnv_toUnicode(cnv, &t, out + 8, &s, s, NULL, 1, &err);
            printf("A empty -> err=%d wrote=%d\n", err, (int)(t - out));
            /* (ucnv_getName(NULL) faults on Windows: run 51529633297.) */
            err = 0;
            printf("A getStandardName(UTF-8, NULL) -> %s err=%d\n", str(ucnv_getStandardName("UTF-8", NULL, &err)), err);
            err = 0;
            printf("A getStandardName(bogus, MIME) -> %s err=%d\n", str(ucnv_getStandardName("bogus", "MIME", &err)), err);
            err = 0;
            printf("A getStandardName(UTF-8, bogus) -> %s err=%d\n", str(ucnv_getStandardName("UTF-8", "bogus", &err)), err);
            err = 0;
            ucnv_close(NULL);
            printf("A close(NULL) ok\n");
        }
        ucnv_close(cnv);

        err = 0;
        cnv = ucnv_open("Shift_JIS", &err);
        to_u(cnv, "sjis a+lead", sjis, 2, 300, 0, 1);
        to_u(cnv, "sjis trail+b", sjis + 2, 2, 300, 1, 1);
        to_u(cnv, "sjis a+lead flush", sjis, 2, 300, 1, 1);
        from_u(cnv, "sjis wide", wide, 6, 300, 1, 1);
        ucnv_close(cnv);

        /* The program's callbacks (Qt's way). */
        for (i = 0; i < 3; i++) {
            const char *which = i == 0 ? "UTF-8" : i == 1 ? "windows-1252" : "Shift_JIS";
            ToUCallback oldTo = NULL;
            FromUCallback oldFrom = NULL;
            const void *oldContext = (void *)1, *got = (void *)1;
            ToUCallback gotTo = NULL;
            FromUCallback gotFrom = NULL;
            err = 0;
            cnv = ucnv_open(which, &err);
            ucnv_getToUCallBack(cnv, &gotTo, &got);
            printf("K %s default toU=%s context=%s", which, gotTo == UCNV_TO_U_CALLBACK_SUBSTITUTE ? "SUBSTITUTE" : gotTo ? "other" : "NULL", got ? "set" : "NULL");
            ucnv_getFromUCallBack(cnv, &gotFrom, &got);
            printf(" fromU=%s context=%s\n", gotFrom == UCNV_FROM_U_CALLBACK_SUBSTITUTE ? "SUBSTITUTE" : gotFrom ? "other" : "NULL", got ? "set" : "NULL");
            err = 0;
            ucnv_setToUCallBack(cnv, my_to_u, &ctx_tag, &oldTo, &oldContext, &err);
            printf("K setToUCallBack err=%d old=%s oldcontext=%s\n", err, oldTo == UCNV_TO_U_CALLBACK_SUBSTITUTE ? "SUBSTITUTE" : "other", oldContext ? "set" : "NULL");
            err = 0;
            ucnv_setFromUCallBack(cnv, my_from_u, &ctx_tag, &oldFrom, &oldContext, &err);
            printf("K setFromUCallBack err=%d old=%s\n", err, oldFrom == UCNV_FROM_U_CALLBACK_SUBSTITUTE ? "SUBSTITUTE" : "other");
            err = 0;
            ucnv_setToUCallBack(cnv, my_to_u, &ctx_tag, NULL, NULL, &err);
            printf("K setToUCallBack(NULL olds) err=%d\n", err);
            to_u(cnv, "cb bad", bad8, sizeof bad8, 300, 1, 1);
            to_u(cnv, "cb bad room3", bad8, sizeof bad8, 3, 1, 1);
            to_u(cnv, "cb tail", tail, sizeof tail, 300, 1, 1);
            to_u(cnv, "cb lead only", sjis, 2, 300, 1, 1);
            from_u(cnv, "cb text", text, 11, 300, 1, 1);
            from_u(cnv, "cb text room3", text, 11, 3, 1, 1);
            printf("K reset\n");
            ucnv_reset(cnv);
            printf("K close\n");
            ucnv_close(cnv);
        }

        /* Substitution bytes and the stop and skip callbacks. */
        err = 0;
        cnv = ucnv_open("windows-1252", &err);
        err = 0;
        ucnv_setSubstChars(cnv, "?", 1, &err);
        printf("S set ? err=%d\n", err);
        from_u(cnv, "subst ?", text, 11, 300, 1, 0);
        err = 0;
        ucnv_setSubstChars(cnv, "ab", 2, &err);
        printf("S set ab err=%d\n", err);
        from_u(cnv, "subst ab", text, 11, 300, 1, 0);
        err = 0;
        ucnv_setFromUCallBack(cnv, UCNV_FROM_U_CALLBACK_STOP, NULL, NULL, NULL, &err);
        from_u(cnv, "stop", text, 11, 300, 1, 1);
        ucnv_reset(cnv);
        err = 0;
        ucnv_setFromUCallBack(cnv, UCNV_FROM_U_CALLBACK_SKIP, NULL, NULL, NULL, &err);
        from_u(cnv, "skip", text, 11, 300, 1, 1);
        err = 0;
        ucnv_setToUCallBack(cnv, UCNV_TO_U_CALLBACK_STOP, NULL, NULL, NULL, &err);
        to_u(cnv, "stop", tail, sizeof tail, 300, 1, 1);
        ucnv_reset(cnv);
        err = 0;
        ucnv_setToUCallBack(cnv, UCNV_TO_U_CALLBACK_SKIP, NULL, NULL, NULL, &err);
        to_u(cnv, "skip", tail, sizeof tail, 300, 1, 1);
        ucnv_close(cnv);
        err = 0;
        cnv = ucnv_open("UTF-8", &err);
        err = 0;
        ucnv_setToUCallBack(cnv, UCNV_TO_U_CALLBACK_STOP, NULL, NULL, NULL, &err);
        to_u(cnv, "utf8 stop", bad8, sizeof bad8, 300, 1, 1);
        ucnv_reset(cnv);
        to_u(cnv, "utf8 stop truncated", e_acute, 2, 300, 1, 1);
        ucnv_close(cnv);
    }

    /* Name matching. */
    {
        static const char *pairs[][2] = {
            {"UTF-8", "utf8"}, {"UTF-8", "u*T@f08"}, {"UTF-8", "Utf 8"}, {"utf-8", "utf-9"}, {"ibm-0437", "ibm437"}, {"ibm-437", "ibm-4370"},
            {"a10", "a1"}, {"abc", "abd"}, {"abd", "abc"}, {"ab", "abc"}, {"", "x"}, {"iso-8859-1", "ISO_8859_1"}, {"x0", "x"}, {"0", ""},
        };
        for (i = 0; i < (int)(sizeof pairs / sizeof pairs[0]); i++) {
            int r = ucnv_compareNames(pairs[i][0], pairs[i][1]);
            printf("N \"%s\" \"%s\" -> %s\n", pairs[i][0], pairs[i][1], r < 0 ? "<0" : r > 0 ? ">0" : "0");
        }
    }
    printf("done\n");
    return 0;
}
