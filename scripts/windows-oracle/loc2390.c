/* What a _locale_t of ucrtbase.dll points at, as Microsoft's public
 * headers read it, and what follows setlocale and _configthreadlocale
 * (#2390, #2593); msvcrt.dll's beside it. `loc2390 SECTION DLL`: one
 * section of one DLL, loaded with LoadLibrary.
 *
 * ucrtbase.dll's locale data is read only through corecrt.h's
 * __crt_locale_data_public (__acrt_get_locale_data_prefix, as ctype.h's
 * inline functions do). msvcrt.dll's through the fields its own headers
 * (Visual C++ 2005 to 2010's crtdefs.h) name.
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <ctype.h>
#include <locale.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    int refcount;
    unsigned int lc_codepage;
    unsigned int lc_collate_cp;
    unsigned long lc_handle[6];
    struct { unsigned short language, country, codepage; } lc_id[6];
    struct { char *locale; WCHAR *wlocale; int *refcount; int *wrefcount; } lc_category[6];
    int lc_clike;
    int mb_cur_max;
    int *lconv_intl_refcount;
    int *lconv_num_refcount;
    int *lconv_mon_refcount;
    void *lconv;
    int *ctype1_refcount;
    unsigned short *ctype1;
    const unsigned short *pctype;
    const unsigned char *pclmap;
    const unsigned char *pcumap;
    char **lc_time_curr;
} OldData;

static HMODULE module;
static const char *dll;
static int old;

static const unsigned short *(__cdecl *types)(void);
static int (__cdecl *max_bytes)(void);
static unsigned (__cdecl *code_page)(void);
static unsigned (__cdecl *collate_page)(void);
static _locale_t (__cdecl *current)(void);
static _locale_t (__cdecl *create)(int, const char *);
static void (__cdecl *release)(_locale_t);
static char *(__cdecl *set)(int, const char *);
static int (__cdecl *config)(int);
static int *(__cdecl *error_number)(void);

static void *get(const char *name)
{
    return (void *)GetProcAddress(module, name);
}

static void quiet(const wchar_t *e, const wchar_t *f, const wchar_t *file, unsigned line, uintptr_t reserved)
{
    (void)e, (void)f, (void)file, (void)line, (void)reserved;
    printf("%s   (the invalid-parameter handler)\n", dll);
}

/* A name as each DLL's setlocale knows it. */
static const char *known(const char *name)
{
    if (!old)
        return name;
    if (!strcmp(name, "en-US"))
        return "English_United States.1252";
    if (!strcmp(name, "pl-PL"))
        return "Polish_Poland.1250";
    if (!strcmp(name, "ja-JP"))
        return "Japanese_Japan.932";
    if (!strcmp(name, "de-DE"))
        return "German_Germany.1252";
    return name;
}

/* The values for -1 to 255, as runs "from-to:value". */
static void runs(const char *when, const char *what, const int *value)
{
    int from = -1, c;
    printf("%s [%s] %s:", dll, when, what);
    for (c = 0; c <= 256; c++) {
        if (c < 256 && value[c + 1] == value[from + 1])
            continue;
        if (value[from + 1])
            printf(" %d-%d:%x", from, c - 1, value[from + 1]);
        from = c;
    }
    printf("\n");
}

static void table(const char *when, const char *what, const unsigned short *entries)
{
    int value[257], c;
    for (c = -1; c < 256; c++)
        value[c + 1] = entries[c];
    runs(when, what, value);
}

static const unsigned short *types_of(_locale_t l)
{
    return old ? ((OldData *)l->locinfo)->pctype : __acrt_get_locale_data_prefix(l)->_locale_pctype;
}

static int max_of(_locale_t l)
{
    return old ? ((OldData *)l->locinfo)->mb_cur_max : __acrt_get_locale_data_prefix(l)->_locale_mb_cur_max;
}

static unsigned page_of(_locale_t l)
{
    return old ? ((OldData *)l->locinfo)->lc_codepage : __acrt_get_locale_data_prefix(l)->_locale_lc_codepage;
}

static void object(const char *when, const char *what, _locale_t l)
{
    if (!l) {
        printf("%s [%s] %s: NULL\n", dll, when, what);
        return;
    }
    printf("%s [%s] %s: locinfo %s mbcinfo %s mb_cur_max %d codepage %u pctype %s\n", dll, when, what, l->locinfo ? "set" : "NULL",
           l->mbcinfo ? "set" : "NULL", max_of(l), page_of(l), types_of(l) == types() ? "__pctype_func's" : "another");
}

static const char *const NAMES[] = { "C", "en-US", "pl-PL", "ja-JP", ".UTF8", "pl-PL.UTF-8", ".1250", ".1251", ".1252", ".1253", ".437",
                                     ".850", ".852", ".866", ".932", ".936", ".949", ".950" };
#define COUNT(a) ((int)(sizeof(a) / sizeof(*(a))))

/* _create_locale's objects while setlocale's locale is "C". */
static void objects(void)
{
    _locale_t a, b, l;
    int k, category;
    if (!old)
        printf("%s [header] pointers %u, locinfo at %u, mbcinfo at %u; public data %u, _locale_pctype at %u, _locale_mb_cur_max at %u, "
               "_locale_lc_codepage at %u\n",
               dll, (unsigned)sizeof(__crt_locale_pointers), (unsigned)offsetof(__crt_locale_pointers, locinfo),
               (unsigned)offsetof(__crt_locale_pointers, mbcinfo), (unsigned)sizeof(__crt_locale_data_public),
               (unsigned)offsetof(__crt_locale_data_public, _locale_pctype), (unsigned)offsetof(__crt_locale_data_public, _locale_mb_cur_max),
               (unsigned)offsetof(__crt_locale_data_public, _locale_lc_codepage));
    a = current();
    object("start", "_get_current_locale", a);
    table("start", "_get_current_locale's pctype", types_of(a));
    b = current();
    printf("%s [start] _get_current_locale again: %s object, %s locinfo, %s mbcinfo\n", dll, a == b ? "the same" : "another",
           a->locinfo == b->locinfo ? "the same" : "another", a->mbcinfo == b->mbcinfo ? "the same" : "another");
    release(b);
    object("start", "the first after _free_locale of the second", a);
    for (k = 0; k < COUNT(NAMES); k++) {
        l = create(0, known(NAMES[k]));
        object(NAMES[k], "_create_locale", l);
        if (!l)
            continue;
        table(NAMES[k], "_create_locale's pctype", types_of(l));
        b = create(0, known(NAMES[k]));
        printf("%s [%s] _create_locale again: %s locinfo, %s pctype\n", dll, NAMES[k], l->locinfo == b->locinfo ? "the same" : "another",
               types_of(l) == types_of(b) ? "the same" : "another");
        release(b);
        object(NAMES[k], "the first after _free_locale of the second", l);
        release(l);
    }
    for (category = 1; category <= 5; category++) {
        char what[64];
        l = create(category, known("pl-PL"));
        sprintf(what, "_create_locale category %d", category);
        object("pl-PL", what, l);
        release(l);
    }
}

static const char *const CLASSES[] = { "isalpha", "isupper", "islower", "isdigit", "isxdigit", "isspace", "ispunct", "isalnum",
                                       "isprint", "isgraph", "iscntrl", "isblank", "isleadbyte" };

static void functions(const char *when, _locale_t l)
{
    static const int MASKS[] = { 0x40, 0x100, 0x103, 0x157, 0xffff };
    int (__cdecl *isctype_of)(int, int) = (int (__cdecl *)(int, int))get("_isctype");
    int value[257], c, k;
    char what[64];
    for (k = 0; k < COUNT(CLASSES); k++) {
        int (__cdecl *is)(int) = (int (__cdecl *)(int))get(CLASSES[k]);
        int (__cdecl *is_l)(int, _locale_t);
        if (is) {
            for (c = -1; c < 256; c++)
                value[c + 1] = is(c);
            runs(when, CLASSES[k], value);
        }
        sprintf(what, "_%s_l", CLASSES[k]);
        is_l = (int (__cdecl *)(int, _locale_t))get(what);
        if (is_l && l) {
            for (c = -1; c < 256; c++)
                value[c + 1] = is_l(c, l);
            runs(when, what, value);
        }
    }
    for (k = 0; isctype_of && k < COUNT(MASKS); k++) {
        for (c = -1; c < 256; c++)
            value[c + 1] = isctype_of(c, MASKS[k]);
        sprintf(what, "_isctype %x", MASKS[k]);
        runs(when, what, value);
    }
    for (k = 0; k < 2; k++) {
        const char *name = k ? "toupper" : "tolower";
        int (__cdecl *to)(int) = (int (__cdecl *)(int))get(name);
        int from = 256;
        printf("%s [%s] %s changes:", dll, when, name);
        for (c = -1; c < 256; c++)
            if (to(c) != c)
                printf(" %x>%x", c, to(c));
        printf("\n");
        (void)from;
    }
}

/* What follows setlocale. */
static void follow(void)
{
    int k;
    for (k = 0; k < COUNT(NAMES); k++) {
        const char *given = set(0, known(NAMES[k]));
        _locale_t l;
        if (!given) {
            printf("%s [%s] setlocale: NULL\n", dll, NAMES[k]);
            continue;
        }
        printf("%s [%s] setlocale: \"%s\" ___mb_cur_max_func %d ___lc_codepage_func %u ___lc_collate_cp_func %d\n", dll, NAMES[k], given,
               max_bytes(), code_page(), collate_page ? (int)collate_page() : -1);
        table(NAMES[k], "__pctype_func", types());
        l = current();
        object(NAMES[k], "_get_current_locale", l);
        functions(NAMES[k], l);
        release(l);
    }
    set(0, "C");
    set(2, known("pl-PL"));
    printf("%s [LC_CTYPE pl-PL] ___mb_cur_max_func %d ___lc_codepage_func %u ___lc_collate_cp_func %d\n", dll, max_bytes(), code_page(),
           collate_page ? (int)collate_page() : -1);
    set(0, "C");
    set(1, known("pl-PL"));
    printf("%s [LC_COLLATE pl-PL] ___mb_cur_max_func %d ___lc_codepage_func %u ___lc_collate_cp_func %d\n", dll, max_bytes(), code_page(),
           collate_page ? (int)collate_page() : -1);
}

/* Whether the 257 entries at `held` are still `copy`'s. */
static const char *still(const unsigned short *held, const unsigned short *copy)
{
    __try {
        return memcmp(held - 1, copy, 257 * 2) ? "changed" : "as it was";
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return "not readable";
    }
}

/* What a program holds over a setlocale. */
static void held(void)
{
    static unsigned short c_copy[257], us_copy[257], pl_copy[257];
    const unsigned short *c_types, *us_types, *pl_types;
    _locale_t c, us, pl, made;
    c_types = types();
    memcpy(c_copy, c_types - 1, sizeof c_copy);
    c = current();
    set(0, known("en-US"));
    us_types = types();
    memcpy(us_copy, us_types - 1, sizeof us_copy);
    printf("%s C's table after setlocale(en-US): %s, %s pointer\n", dll, still(c_types, c_copy), c_types == us_types ? "the same" : "another");
    object("en-US", "the object of C", c);
    us = current();
    object("en-US", "the object of en-US", us);
    printf("%s setlocale(en-US) again: %s table\n", dll, (set(0, known("en-US")), types()) == us_types ? "the same" : "another");
    set(0, known("pl-PL"));
    pl_types = types();
    memcpy(pl_copy, pl_types - 1, sizeof pl_copy);
    printf("%s en-US's table, an object holding it, after setlocale(pl-PL): %s\n", dll, still(us_types, us_copy));
    object("pl-PL", "the object of en-US", us);
    release(us);
    pl = current();
    set(4, "C");
    printf("%s setlocale(LC_NUMERIC, C): %s table\n", dll, types() == pl_types ? "the same" : "another");
    object("pl-PL, numeric C", "the object of pl-PL", pl);
    made = create(0, known("ja-JP"));
    set(0, "C");
    printf("%s setlocale(C) again: %s table\n", dll, types() == c_types ? "the first" : "another");
    printf("%s pl-PL's table, an object holding it, after setlocale(C): %s\n", dll, still(pl_types, pl_copy));
    object("C", "the object of pl-PL", pl);
    object("C", "the object of ja-JP", made);
    release(c);
    object("C", "another object of C after _free_locale", current());
    release(made);
    release(pl);
    release(NULL);
    printf("%s _free_locale(NULL): came back\n", dll);
}

/* Threads that do one thing at a time. */
typedef struct {
    HANDLE go, done;
    void (*work)(const char *, const char *);
    const char *when, *name;
} Worker;

static DWORD WINAPI worker(void *p)
{
    Worker *w = p;
    for (;;) {
        WaitForSingleObject(w->go, INFINITE);
        w->work(w->when, w->name);
        SetEvent(w->done);
    }
}

static Worker *start(void)
{
    Worker *w = calloc(1, sizeof *w);
    w->go = CreateEventA(NULL, FALSE, FALSE, NULL);
    w->done = CreateEventA(NULL, FALSE, FALSE, NULL);
    CreateThread(NULL, 0, worker, w, 0, NULL);
    return w;
}

static void on(Worker *w, void (*work)(const char *, const char *), const char *when, const char *name)
{
    if (!w) {
        work(when, name);
        return;
    }
    w->work = work;
    w->when = when;
    w->name = name;
    SetEvent(w->go);
    WaitForSingleObject(w->done, INFINITE);
}

static void report(const char *when, const char *name)
{
    int (__cdecl *alpha)(int) = (int (__cdecl *)(int))get("isalpha");
    int mode = config(0);
    const char *now = set(0, NULL);
    _locale_t l = current();
    printf("%s [%s] %s: mode %d setlocale \"%s\" mb_cur_max %d codepage %u 'A' %x 0xC0 %x isalpha(0xC0) %x; object mb_cur_max %d codepage %u pctype %s\n",
           dll, when, name, mode, now, max_bytes(), code_page(), types()['A'], types()[0xC0], alpha(0xC0), max_of(l), page_of(l),
           types_of(l) == types() ? "__pctype_func's" : "another");
    release(l);
}

static void choose(const char *when, const char *name)
{
    const char *given = set(0, known(name));
    printf("%s [%s] setlocale(%s): %s\n", dll, when, name, given ? given : "NULL");
}

static void configure(const char *when, const char *name)
{
    int mode = atoi(name), before, number;
    *error_number() = 0;
    before = config(mode);
    number = *error_number();
    printf("%s [%s] _configthreadlocale(%d): %d errno %d\n", dll, when, mode, before, number);
}

static void threads(void)
{
    Worker *one = start(), *two, *three, *four, *five;
    on(NULL, report, "start", "main");
    on(one, report, "start", "one");
    on(NULL, configure, "main", "1");
    on(NULL, configure, "main", "1");
    on(NULL, choose, "main", "pl-PL");
    two = start();
    on(NULL, report, "main chose for itself", "main");
    on(one, report, "main chose for itself", "one");
    on(two, report, "main chose for itself", "two (started after)");
    on(one, choose, "one", ".932");
    on(NULL, report, "one chose for all", "main");
    on(one, report, "one chose for all", "one");
    on(two, report, "one chose for all", "two");
    on(two, configure, "two", "1");
    on(two, report, "two has its own now", "two");
    on(two, choose, "two", ".1251");
    on(NULL, report, "two chose for itself", "main");
    on(one, report, "two chose for itself", "one");
    on(two, report, "two chose for itself", "two");
    on(NULL, configure, "main", "2");
    on(NULL, report, "main shares again", "main");
    on(one, report, "main shares again", "one");
    on(NULL, choose, "main", "en-US");
    on(NULL, report, "main chose for all", "main");
    on(one, report, "main chose for all", "one");
    on(two, report, "main chose for all", "two");
    three = start();
    on(three, report, "main chose for all", "three (started after)");
    on(NULL, configure, "main", "3");
    on(NULL, configure, "main", "-2");
    on(NULL, configure, "main", "-1");
    on(NULL, report, "after -1", "main");
    on(one, report, "after -1", "one");
    four = start();
    on(four, report, "after -1", "four (started after)");
    on(four, choose, "four", "pl-PL");
    on(four, report, "four chose", "four");
    on(NULL, report, "four chose", "main");
    on(NULL, choose, "main after -1", ".1253");
    on(one, report, "main chose after -1", "one");
    five = start();
    on(five, report, "main chose after -1", "five (started after)");
    on(one, configure, "one after -1", "1");
    on(one, report, "one has its own after -1", "one");
    on(one, configure, "one after -1", "2");
    on(one, report, "one shares after -1", "one");
}

/* MSVCRT.DLL's day and month names, and the current locale's data after
 * setlocale of a named one. */
static void hex(const wchar_t *text)
{
    for (; *text; text++)
        if (*text >= 0x20 && *text < 0x7F)
            printf("%c", (char)*text);
        else
            printf("<%x>", *text);
}

static void bytes(const char *text)
{
    for (; *text; text++)
        if (*text >= 0x20 && *text < 0x7F)
            printf("%c", *text);
        else
            printf("<%x>", (unsigned char)*text);
}

static void names(void)
{
    static const char *const LOCALES[] = { "C", "en-US", "pl-PL", "de-DE", "ja-JP" };
    char **(__cdecl *gettnames)(void) = (char **(__cdecl *)(void))get("_Gettnames");
    int k, i;
    for (k = 0; k < COUNT(LOCALES); k++) {
        char **t;
        _locale_t l;
        OldData *d;
        set(0, known(LOCALES[k]));
        t = gettnames();
        for (i = 0; i < 43; i++) {
            printf("msvcrt.dll [%s] name %d: \"", LOCALES[k], i);
            bytes(t[i]);
            printf("\" at %d\n", (int)(t[i] - (char *)t));
        }
        {
            unsigned *numbers = (unsigned *)&t[43];
            wchar_t **wide = (wchar_t **)(((uintptr_t)&numbers[3] + sizeof(void *) - 1) & ~(uintptr_t)(sizeof(void *) - 1));
            printf("msvcrt.dll [%s] numbers: %x %x %x\n", LOCALES[k], numbers[0], numbers[1], numbers[2]);
            for (i = 0; i < 43; i++) {
                printf("msvcrt.dll [%s] wide %d: ", LOCALES[k], i);
                __try {
                    if (wide[i]) {
                        printf("\"");
                        hex(wide[i]);
                        printf("\"");
                    } else
                        printf("NULL");
                } __except (EXCEPTION_EXECUTE_HANDLER) {
                    printf("not readable");
                }
                printf("\n");
            }
        }
        l = current();
        d = (OldData *)l->locinfo;
        printf("msvcrt.dll [%s] current: refcount %d codepage %u collate %u clike %d mb_cur_max %d\n", LOCALES[k], d->refcount, d->lc_codepage,
               d->lc_collate_cp, d->lc_clike, d->mb_cur_max);
        for (i = 0; i < 6; i++)
            printf("msvcrt.dll [%s] current category %d: handle %lx id %x %x %u name \"%s\" wide %s refcount %s\n", LOCALES[k], i, d->lc_handle[i],
                   d->lc_id[i].language, d->lc_id[i].country, d->lc_id[i].codepage, d->lc_category[i].locale ? d->lc_category[i].locale : "NULL",
                   d->lc_category[i].wlocale ? "set" : "NULL", d->lc_category[i].refcount ? "set" : "NULL");
        printf("msvcrt.dll [%s] current counts: intl %s num %s mon %s ctype1 %s; ctype1 %s\n", LOCALES[k], d->lconv_intl_refcount ? "set" : "NULL",
               d->lconv_num_refcount ? "set" : "NULL", d->lconv_mon_refcount ? "set" : "NULL", d->ctype1_refcount ? "set" : "NULL",
               d->ctype1 ? "set" : "NULL");
        printf("msvcrt.dll [%s] current time names:", LOCALES[k]);
        for (i = 0; i < 43; i++) {
            printf(" \"");
            bytes(d->lc_time_curr[i]);
            printf("\"");
        }
        printf("\n");
        {
            int value[257], c;
            value[0] = 0;
            for (c = 0; c < 256; c++)
                value[c + 1] = d->pclmap[c] == c ? 0 : d->pclmap[c];
            runs(LOCALES[k], "current lower map", value);
            for (c = 0; c < 256; c++)
                value[c + 1] = d->pcumap[c] == c ? 0 : d->pcumap[c];
            runs(LOCALES[k], "current upper map", value);
        }
        {
            _locale_t again = current();
            printf("msvcrt.dll [%s] current again: %s locinfo, refcount %d\n", LOCALES[k], again->locinfo == l->locinfo ? "the same" : "another",
                   ((OldData *)again->locinfo)->refcount);
            release(again);
            printf("msvcrt.dll [%s] after _free_locale: refcount %d\n", LOCALES[k], d->refcount);
        }
        release(l);
    }
}

int main(int argc, char **argv)
{
    void *(__cdecl *handler)(void *);
    if (argc != 3 || !(module = LoadLibraryA(argv[2]))) {
        printf("usage: loc2390 objects|follow|held|threads|names DLL\n");
        return 1;
    }
    dll = argv[2];
    old = !strcmp(dll, "msvcrt.dll");
    setvbuf(stdout, NULL, _IONBF, 0);
    types = (const unsigned short *(__cdecl *)(void))get("__pctype_func");
    max_bytes = (int (__cdecl *)(void))get("___mb_cur_max_func");
    code_page = (unsigned (__cdecl *)(void))get("___lc_codepage_func");
    collate_page = (unsigned (__cdecl *)(void))get("___lc_collate_cp_func");
    current = (_locale_t (__cdecl *)(void))get("_get_current_locale");
    create = (_locale_t (__cdecl *)(int, const char *))get("_create_locale");
    release = (void (__cdecl *)(_locale_t))get("_free_locale");
    set = (char *(__cdecl *)(int, const char *))get("setlocale");
    config = (int (__cdecl *)(int))get("_configthreadlocale");
    error_number = (int *(__cdecl *)(void))get("_errno");
    handler = (void *(__cdecl *)(void *))get("_set_invalid_parameter_handler");
    if (!types || !max_bytes || !code_page || !current || !create || !release || !set || !error_number) {
        printf("%s: a function is missing\n", dll);
        return 2;
    }
    if (handler)
        handler((void *)quiet);
    if (!strcmp(argv[1], "objects"))
        objects();
    else if (!strcmp(argv[1], "follow"))
        follow();
    else if (!strcmp(argv[1], "held"))
        held();
    else if (!strcmp(argv[1], "threads") && config)
        threads();
    else if (!strcmp(argv[1], "names") && old)
        names();
    else
        printf("%s %s: nothing to ask\n", dll, argv[1]);
    return 0;
}
