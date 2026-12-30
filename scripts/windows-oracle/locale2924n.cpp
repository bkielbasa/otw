/* Which C and C++ run-time functions follow LC_NUMERIC's decimal point
   (#2924), in the UCRT and in MSVCRT.DLL. One line per function, locale
   and input; `loc` is the locale setlocale chose, `obj` the one a
   `_locale_t` was made of. Built with /MT, no arguments. */
#include <clocale>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <iostream>
#include <sstream>
#include <string>
#include <windows.h>

/* A string as ASCII: \uXXXX for the others. */
static std::string show(const char *s)
{
    std::string out;
    for (; *s; s++) {
        char t[8];
        if ((unsigned char)*s >= 32 && (unsigned char)*s < 127)
            out += *s;
        else {
            sprintf(t, "\\x%02X", (unsigned char)*s);
            out += t;
        }
    }
    return out;
}

static std::string show(const wchar_t *w)
{
    std::string out;
    for (; *w; w++) {
        char t[8];
        if (*w >= 32 && *w < 127)
            out += (char)*w;
        else {
            sprintf(t, "\\u%04X", (unsigned)*w);
            out += t;
        }
    }
    return out;
}

/* A number as its bits, so that no formatting of the locale is in it. */
static std::string bits(double v)
{
    char t[32];
    unsigned long long u;
    memcpy(&u, &v, 8);
    sprintf(t, "%016llX", u);
    return t;
}

static std::wstring widen(const char *s)
{
    return std::wstring(s, s + strlen(s));
}

static const char *const inputs[] = {
    "1,5", "1.5", ",5", ".5", "1,", "1.", "1,e2", "1,5e2", " -1,5x", "0x1,8p1",
    "0x1.8p1", "1.234,5", "1,234.5", "1,5,3", "inf", "nan", ",", "-,5e-1",
    "1\xA0" "234,5", "1 234,5",
};
#define INPUTS (sizeof inputs / sizeof inputs[0])

static const double values[] = { 1234567.5, -0.25, 0.0, 1e-7, 3.0 };
#define VALUES (sizeof values / sizeof values[0])

static const char *const formats[] = {
    "%f", "%.2f", "%e", "%g", "%#.0f", "%#g", "%.0f", "%a", "%A", "%10.3f|",
    "%-10.1f|", "%010.2f", "%+.3E", "%G", "%.15g", "%d.%d",
};
#define FORMATS (sizeof formats / sizeof formats[0])

static void formatted(const char *loc)
{
    for (size_t f = 0; f + 1 < FORMATS; f++) {
        printf("F loc=%s fmt=[%s]", loc, formats[f]);
        for (size_t v = 0; v < VALUES; v++) {
            char n[128];
            wchar_t w[128];
            snprintf(n, sizeof n, formats[f], values[v]);
            swprintf(w, 128, widen(formats[f]).c_str(), values[v]);
            printf(" %s=%s", show(n).c_str(), show(w).c_str());
        }
        printf("\n");
    }
    char n[128];
    snprintf(n, sizeof n, "%d.%d %s %.3s", 1, 2, "a.b,c", "1.5");
    printf("F loc=%s others=[%s]\n", loc, show(n).c_str());
    snprintf(n, sizeof n, "%f %f %.3f", HUGE_VAL, -HUGE_VAL, -0.0);
    printf("F loc=%s special=[%s]\n", loc, show(n).c_str());
    sprintf_s(n, sizeof n, "%.2f", 2.5);
    printf("F loc=%s sprintf_s=[%s]", loc, show(n).c_str());
    _sprintf_p(n, sizeof n, "%1$.2f", 2.5);
    printf(" sprintf_p=[%s]", show(n).c_str());
    _snprintf(n, sizeof n, "%.2f", 2.5);
    printf(" _snprintf=[%s]\n", show(n).c_str());
    FILE *file;
    if (!tmpfile_s(&file)) {
        fprintf(file, "%.2f ", 2.5);
        fwprintf(file, L"%.2f ", 2.5);
        _fprintf_p(file, "%1$.2f", 2.5);
        rewind(file);
        n[0] = 0;
        fgets(n, sizeof n, file);
        printf("F loc=%s stream=[%s]\n", loc, show(n).c_str());
        fclose(file);
    }
}

static void parsed(const char *loc)
{
    for (size_t i = 0; i < INPUTS; i++) {
        const char *s = inputs[i];
        std::wstring w = widen(s);
        for (auto &c : w)
            c &= 0xFF;
        char *e = NULL;
        wchar_t *we = NULL;
        double a = strtod(s, &e);
        double b = wcstod(w.c_str(), &we);
        printf("P loc=%s in=[%s] strtod=%s/%d wcstod=%s/%d", loc, show(s).c_str(), bits(a).c_str(),
               (int)(e - s), bits(b).c_str(), (int)(we - w.c_str()));
        printf(" atof=%s wtof=%s", bits(atof(s)).c_str(), bits(_wtof(w.c_str())).c_str());
        float f = strtof(s, &e);
        printf(" strtof=%s/%d", bits(f).c_str(), (int)(e - s));
        f = wcstof(w.c_str(), &we);
        printf(" wcstof=%s/%d", bits(f).c_str(), (int)(we - w.c_str()));
        double l = (double)strtold(s, &e);
        printf(" strtold=%s/%d", bits(l).c_str(), (int)(e - s));
        l = (double)wcstold(w.c_str(), &we);
        printf(" wcstold=%s/%d", bits(l).c_str(), (int)(we - w.c_str()));
        _CRT_DOUBLE d = { -1 };
        _CRT_FLOAT g = { -1 };
        _LDOUBLE x;
        int rd = _atodbl(&d, (char *)s);
        int rf = _atoflt(&g, (char *)s);
        memset(&x, 0, sizeof x);
        int rx = _atoldbl(&x, (char *)s);
        printf(" atodbl=%s/%d atoflt=%s/%d atoldbl=", bits(d.x).c_str(), rd, bits(g.f).c_str(), rf);
        for (int k = 9; k >= 0; k--)
            printf("%02X", x.ld[k]);
        printf("/%d", rx);
        double sd = -1, sg = -1, swd = -1;
        float sf = -1;
        int n1 = -1, n2 = -1;
        int r1 = sscanf(s, "%lf%n", &sd, &n1);
        int r2 = sscanf(s, "%f", &sf);
        int r3 = sscanf(s, "%lg", &sg);
        int r4 = swscanf(w.c_str(), L"%lf%n", &swd, &n2);
        printf(" sscanf=%d,%s,%d sf=%d,%s sg=%d,%s swscanf=%d,%s,%d\n", r1, bits(sd).c_str(), n1, r2,
               bits(sf).c_str(), r3, bits(sg).c_str(), r4, bits(swd).c_str(), n2);
    }
}

static void digits(const char *loc)
{
    static const double v[] = { 1234.5, 100.0, 0.000012345, 1e10, -0.5 };
    for (double value : v) {
        char g[128], gs[128], es[64], fs[64];
        int d1, s1, d2, s2, d3, s3, d4, s4;
        _gcvt(value, 8, g);
        _gcvt_s(gs, sizeof gs, value, 3);
        std::string ec = _ecvt(value, 6, &d1, &s1);
        std::string fc = _fcvt(value, 3, &d2, &s2);
        _ecvt_s(es, sizeof es, value, 6, &d3, &s3);
        _fcvt_s(fs, sizeof fs, value, 3, &d4, &s4);
        printf("G loc=%s v=%s gcvt=%s gcvt_s=%s ecvt=%s,%d fcvt=%s,%d ecvt_s=%s,%d fcvt_s=%s,%d\n", loc,
               bits(value).c_str(), show(g).c_str(), show(gs).c_str(), ec.c_str(), d1, fc.c_str(), d2,
               es, d3, fs, d4);
    }
}

static void with_object(const char *loc, const char *obj, _locale_t l)
{
    if (!l) {
        printf("L loc=%s obj=%s NULL\n", loc, obj);
        return;
    }
    char n[64];
    wchar_t w[64];
    _sprintf_l(n, "%.2f", l, 2.5);
    _swprintf_s_l(w, 64, L"%.2f", l, 2.5);
    printf("L loc=%s obj=%s sprintf_l=%s swprintf_s_l=%s", loc, obj, show(n).c_str(), show(w).c_str());
    _snprintf_s_l(n, sizeof n, _TRUNCATE, "%g", l, 2.5);
    printf(" snprintf_s_l=%s", show(n).c_str());
    static const char *const in[] = { "1,5", "1.5" };
    for (const char *s : in) {
        std::wstring ws = widen(s);
        char *e;
        wchar_t *we;
        double a = _strtod_l(s, &e, l);
        double b = _wcstod_l(ws.c_str(), &we, l);
        printf(" [%s] strtod_l=%s/%d wcstod_l=%s/%d", s, bits(a).c_str(), (int)(e - s), bits(b).c_str(),
               (int)(we - ws.c_str()));
        float f = _strtof_l(s, &e, l);
        printf(" strtof_l=%s/%d", bits(f).c_str(), (int)(e - s));
        f = _wcstof_l(ws.c_str(), &we, l);
        printf(" wcstof_l=%s", bits(f).c_str());
        double x = (double)_strtold_l(s, &e, l);
        printf(" strtold_l=%s/%d", bits(x).c_str(), (int)(e - s));
        x = (double)_wcstold_l(ws.c_str(), &we, l);
        printf(" wcstold_l=%s atof_l=%s wtof_l=%s", bits(x).c_str(), bits(_atof_l(s, l)).c_str(),
               bits(_wtof_l(ws.c_str(), l)).c_str());
        _CRT_DOUBLE d = { -1 };
        _CRT_FLOAT g = { -1 };
        _atodbl_l(&d, (char *)s, l);
        _atoflt_l(&g, (char *)s, l);
        double sd = -1, wd = -1;
        _sscanf_l(s, "%lf", l, &sd);
        _swscanf_l(ws.c_str(), L"%lf", l, &wd);
        printf(" atodbl_l=%s atoflt_l=%s sscanf_l=%s swscanf_l=%s", bits(d.x).c_str(), bits(g.f).c_str(),
               bits(sd).c_str(), bits(wd).c_str());
    }
    printf("\n");
}

static void cplusplus(const char *loc)
{
    std::ostringstream o;
    o << 1.5 << ' ' << 1234567 << ' ' << 0.25f;
    std::wostringstream wo;
    wo << 1.5;
    printf("X loc=%s to_string=%s to_wstring=%s ostream=[%s] wostream=%s", loc, std::to_string(1.5).c_str(),
           show(std::to_wstring(1.5).c_str()).c_str(), o.str().c_str(), show(wo.str().c_str()).c_str());
    static const char *const in[] = { "1,5", "1.5" };
    for (const char *s : in) {
        std::istringstream i(s);
        double d = -1;
        i >> d;
        size_t used = 0;
        double e = std::stod(s, &used);
        printf(" [%s] istream=%s,%d stod=%s/%d", s, bits(d).c_str(), (int)!!i, bits(e).c_str(), (int)used);
    }
    printf("\n");
}

static void conversions(const char *loc)
{
    struct lconv *c = localeconv();
    printf("C loc=%s dp=%s ts=%s wdp=%s wts=%s\n", loc, show(c->decimal_point).c_str(),
           show(c->thousands_sep).c_str(), show(c->_W_decimal_point).c_str(),
           show(c->_W_thousands_sep).c_str());
}

static void ucrt(void)
{
    static const char *const locales[] = { "C", "de-DE", "pl-PL", "pl-PL.UTF-8", "Polish_Poland.852", "en-US" };
    static const struct { const char *name; int category; } objects[] = {
        { "C", LC_ALL }, { "de-DE", LC_ALL }, { "de-DE", LC_NUMERIC }, { "de-DE", LC_CTYPE },
    };
    for (const char *loc : locales) {
        setlocale(LC_ALL, "C");
        if (!setlocale(LC_ALL, loc)) {
            printf("C loc=%s REFUSED\n", loc);
            continue;
        }
        conversions(loc);
        if (strcmp(loc, "en-US") && strcmp(loc, "Polish_Poland.852")) {
            formatted(loc);
            parsed(loc);
            digits(loc);
            cplusplus(loc);
        }
        for (auto &o : objects) {
            char name[64];
            _locale_t l = _create_locale(o.category, o.name);
            sprintf(name, "%s/%d", o.name, o.category);
            with_object(loc, name, l);
            if (l)
                _free_locale(l);
        }
        _locale_t now = _get_current_locale();
        with_object(loc, "current", now);
        setlocale(LC_ALL, "C");
        with_object(loc, "was-current-now-C", now);
        _free_locale(now);
    }

    /* One category at a time. */
    setlocale(LC_ALL, "C");
    setlocale(LC_NUMERIC, "de-DE");
    conversions("numeric-only-de");
    formatted("numeric-only-de");
    setlocale(LC_ALL, "de-DE");
    setlocale(LC_NUMERIC, "C");
    conversions("de-but-numeric-C");
    char n[64];
    snprintf(n, sizeof n, "%.2f %s", 2.5, bits(atof("1,5")).c_str());
    printf("F loc=de-but-numeric-C %s\n", n);

    /* A thread's own locale. */
    setlocale(LC_ALL, "C");
    int before = _configthreadlocale(_ENABLE_PER_THREAD_LOCALE);
    setlocale(LC_NUMERIC, "de-DE");
    HANDLE t = CreateThread(NULL, 0, [](void *) -> DWORD {
        char m[64];
        snprintf(m, sizeof m, "%.2f", 2.5);
        printf("T other=%s setlocale=%s\n", m, setlocale(LC_NUMERIC, NULL));
        return 0;
    }, NULL, 0, NULL);
    if (t) {
        WaitForSingleObject(t, 10000);
        CloseHandle(t);
    }
    snprintf(n, sizeof n, "%.2f", 2.5);
    printf("T own=%s before=%d\n", n, before);
    _configthreadlocale(_DISABLE_PER_THREAD_LOCALE);
    snprintf(n, sizeof n, "%.2f", 2.5);
    printf("T back=%s\n", n);
}

/* ---- MSVCRT.DLL ---- */

typedef char *(__cdecl *Setlocale)(int, const char *);
typedef struct lconv *(__cdecl *Localeconv)(void);
typedef int(__cdecl *Sprintf)(char *, const char *, ...);
typedef int(__cdecl *Swprintf)(wchar_t *, const wchar_t *, ...);
typedef int(__cdecl *Sscanf)(const char *, const char *, ...);
typedef int(__cdecl *Swscanf)(const wchar_t *, const wchar_t *, ...);
typedef double(__cdecl *Strtod)(const char *, char **);
typedef double(__cdecl *Wcstod)(const wchar_t *, wchar_t **);
typedef double(__cdecl *Atof)(const char *);
typedef double(__cdecl *Wtof)(const wchar_t *);
typedef char *(__cdecl *Gcvt)(double, int, char *);
typedef int(__cdecl *Atodbl)(double *, char *);
typedef void *(__cdecl *Create)(int, const char *);
typedef int(__cdecl *SprintfL)(char *, const char *, void *, ...);
typedef double(__cdecl *StrtodL)(const char *, char **, void *);
typedef double(__cdecl *AtofL)(const char *, void *);

static HMODULE old;
#define GET(type, name) type p##name = (type)(void *)GetProcAddress(old, #name)

static void msvcrt(void)
{
    old = LoadLibraryA("msvcrt.dll");
    if (!old) {
        printf("M no msvcrt\n");
        return;
    }
    GET(Setlocale, setlocale);
    GET(Localeconv, localeconv);
    GET(Sprintf, sprintf);
    GET(Swprintf, swprintf);
    GET(Sscanf, sscanf);
    GET(Swscanf, swscanf);
    GET(Strtod, strtod);
    GET(Wcstod, wcstod);
    GET(Atof, atof);
    GET(Wtof, _wtof);
    GET(Gcvt, _gcvt);
    GET(Atodbl, _atodbl);
    GET(Create, _create_locale);
    GET(SprintfL, _sprintf_l);
    GET(StrtodL, _strtod_l);
    GET(AtofL, _atof_l);
    static const char *const locales[] = { "C", "German", "Polish_Poland.1250", "English_United States.1252" };
    for (const char *loc : locales) {
        psetlocale(LC_ALL, "C");
        if (!psetlocale(LC_ALL, loc)) {
            printf("M loc=%s REFUSED\n", loc);
            continue;
        }
        struct lconv *c = plocaleconv();
        printf("M loc=%s dp=%s ts=%s\n", loc, show(c->decimal_point).c_str(), show(c->thousands_sep).c_str());
        for (size_t f = 0; f + 1 < FORMATS; f++) {
            printf("MF loc=%s fmt=[%s]", loc, formats[f]);
            for (size_t v = 0; v < VALUES; v++) {
                char n[128];
                wchar_t w[128];
                psprintf(n, formats[f], values[v]);
                pswprintf(w, widen(formats[f]).c_str(), values[v]);
                printf(" %s=%s", show(n).c_str(), show(w).c_str());
            }
            printf("\n");
        }
        for (size_t i = 0; i < INPUTS; i++) {
            const char *s = inputs[i];
            std::wstring w = widen(s);
            for (auto &ch : w)
                ch &= 0xFF;
            char *e = NULL;
            wchar_t *we = NULL;
            double a = pstrtod(s, &e);
            double b = pwcstod(w.c_str(), &we);
            double sd = -1, wd = -1, d = -1;
            int r1 = psscanf(s, "%lf", &sd);
            int r2 = pswscanf(w.c_str(), L"%lf", &wd);
            int r3 = p_atodbl ? p_atodbl(&d, (char *)s) : -2;
            printf("MP loc=%s in=[%s] strtod=%s/%d wcstod=%s/%d atof=%s wtof=%s sscanf=%d,%s swscanf=%d,%s atodbl=%d,%s\n",
                   loc, show(s).c_str(), bits(a).c_str(), (int)(e - s), bits(b).c_str(), (int)(we - w.c_str()),
                   bits(patof(s)).c_str(), bits(p_wtof(w.c_str())).c_str(), r1, bits(sd).c_str(), r2,
                   bits(wd).c_str(), r3, bits(d).c_str());
        }
        static const double v[] = { 1234.5, 100.0, 0.000012345, 1e10, -0.5 };
        for (double value : v) {
            char g[128];
            p_gcvt(value, 8, g);
            printf("MG loc=%s v=%s gcvt=%s\n", loc, bits(value).c_str(), show(g).c_str());
        }
        static const char *const objects[] = { "C", "German" };
        for (const char *o : objects) {
            if (!p_create_locale || !p_sprintf_l || !p_strtod_l || !p_atof_l) {
                printf("ML missing\n");
                break;
            }
            void *l = p_create_locale(LC_ALL, o);
            char n[64], *e;
            p_sprintf_l(n, "%.2f", l, 2.5);
            double a = p_strtod_l("1,5", &e, l);
            double b = p_strtod_l("1.5", NULL, l);
            printf("ML loc=%s obj=%s sprintf_l=%s strtod_l=%s,%s atof_l=%s,%s\n", loc, o, show(n).c_str(),
                   bits(a).c_str(), bits(b).c_str(), bits(p_atof_l("1,5", l)).c_str(),
                   bits(p_atof_l("1.5", l)).c_str());
        }
    }
    psetlocale(LC_ALL, "C");
}

/* The second run's questions: the narrow separator when LC_CTYPE and
   LC_NUMERIC differ, a lone point, and MSVCRT's short names. */
static void more(void)
{
    static const struct { const char *ctype, *numeric; } pairs[] = {
        { "C", "pl-PL" }, { "C", "pl-PL.UTF-8" }, { "C", "Polish_Poland.852" },
        { ".UTF8", "pl-PL" }, { "Polish_Poland.1250", "Polish_Poland.852" },
    };
    for (auto &p : pairs) {
        setlocale(LC_ALL, "C");
        setlocale(LC_CTYPE, p.ctype);
        setlocale(LC_NUMERIC, p.numeric);
        char name[96];
        sprintf(name, "%s+%s", p.ctype, p.numeric);
        conversions(name);
    }
    static const char *const locales[] = { "C", "de-DE" };
    static const char *const in[] = { ".", ",", "-", "+,", "-.", "e", ".e", ",e" };
    for (const char *loc : locales) {
        setlocale(LC_ALL, loc);
        for (const char *s : in) {
            double d = -1, two = -1;
            int n = -1;
            int r = sscanf(s, "%lf%n", &d, &n);
            char pair[16];
            sprintf(pair, "7 %s", s);
            int r2 = sscanf(pair, "%lf %lf", &two, &d);
            printf("S loc=%s in=[%s] sscanf=%d,%d after-7=%d\n", loc, s, r, n, r2);
        }
    }
    setlocale(LC_ALL, "C");
    GET(Setlocale, setlocale);
    GET(Localeconv, localeconv);
    static const char *const names[] = {
        "pl", "en", "de", "fr", "uk", "ru", "ru-RU", "uk-UA", "Russian", "Czech",
        "Ukrainian", "Russian_Russia.1251", "Czech_Czechia.1250",
        "Ukrainian_Ukraine.1251", "English_United Kingdom.65001",
        "Polish_Poland.852",
    };
    for (const char *name : names) {
        psetlocale(LC_ALL, "C");
        const char *r = psetlocale(LC_ALL, name);
        struct lconv *c = plocaleconv();
        printf("N [%s] ret=[%s] dp=%s ts=%s\n", name, r ? r : "NULL", show(c->decimal_point).c_str(),
               show(c->thousands_sep).c_str());
    }
    psetlocale(LC_ALL, "C");
}

int main(void)
{
    printf("# locale2924n %s\n", sizeof(void *) == 8 ? "x64" : "x86");
    ucrt();
    msvcrt();
    more();
    return 0;
}
