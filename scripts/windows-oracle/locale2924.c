/* What the UCRT's setlocale and _wsetlocale take as a locale name (#2924):
   what they give back, and what localeconv, _getmbcp, printf and strtod
   then use in that locale. One line per name and per function; the
   numbers are the measurement, hex bytes for the separators.
   `locale2924-x64.exe` / `locale2924-x86.exe`, no arguments. */
#include <limits.h>
#include <locale.h>
#include <mbctype.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static const char *names[] = {
    "English_United Kingdom.1252", "en_GB", "en-GB", "English", "eng",
    ".1252", ".UTF-8", "en-US.UTF-8", "", "C",
    "English_United States.1252", "en_US", "en-US", "English_United States",
    "English_United Kingdom", "English_United Kingdom.UTF-8",
    "English_United Kingdom.utf8", "English_United Kingdom.65001",
    "English_United Kingdom.437", "English_United Kingdom.850",
    "English_United Kingdom.1250", "English_United Kingdom.abc",
    "en_GB.1252", "en_GB.UTF-8", "en_GB.", "en", "en_US.1252", "en_US.UTF-8",
    "Polish_Poland.1250", "pl-PL", "pl_PL", "Polish", "pl",
    "German_Germany.1252", "de-DE", "de_DE", "fr_FR", "French_France.1252",
    "fr-FR.1252", "Japanese_Japan.932", "ja_JP", "ja-JP.932", "Greek_Greece.1253",
    ".ACP", ".OCP", ".UTF8", "C.UTF-8", "POSIX",
    "English_Nowhere.1252", "xx_YY", "xx-YY.1252", "Klingon", "en_GB.9999",
    " en_GB", "english_united kingdom.1252", "English_United_Kingdom.1252",
    "en-gb", "English_United Kingdom.1252 ",
    "ru-RU", "cs-CZ", "uk-UA", "ru_RU", "cs_CZ", "uk_UA", "Russian", "Czech",
    "Ukrainian", "Russian_Russia.1251", "Czech_Czechia.1250",
    "Czech_Czech Republic.1250", "Ukrainian_Ukraine.1251", "de", "fr", "ru",
    "cs", "uk", "ja", "el", "pl-PL.UTF-8", "Polish_Poland.852",
    "Polish_Poland.UTF-8", "ru-RU.UTF-8", "en.UTF-8", "en.1252", "pl.UTF-8",
    "en_GB.65001", "Russian_Russia.65001",
};
#define N (sizeof names / sizeof names[0])

/* The bytes of s in hex, "-" for an empty string. */
static void hexbytes(const char *s, char *out, size_t n)
{
    out[0] = 0;
    for (; *s; s++) {
        char t[4];
        if (strlen(out) + 3 >= n)
            break;
        sprintf(t, "%02X", (unsigned char)*s);
        strcat(out, t);
    }
    if (!out[0])
        strcpy(out, "-");
}

/* The grouping string as its numbers, ";" between them, "-" for none. */
static void grouping(const char *g, char *out, size_t n)
{
    out[0] = 0;
    for (; *g; g++) {
        char t[8];
        if (strlen(out) + 5 >= n)
            break;
        sprintf(t, "%s%d", out[0] ? ";" : "", (int)(signed char)*g);
        strcat(out, t);
    }
    if (!out[0])
        strcpy(out, "-");
}

/* What localeconv, _getmbcp, printf and strtod read in the locale now. */
static void readings(void)
{
    struct lconv *lc = localeconv();
    char dp[16], ts[16], grp[64], f[64], comma[64], dot[64];
    char c1[] = "1234,5", c2[] = "1234.5";
    char *e1 = NULL, *e2 = NULL;
    double a = strtod(c1, &e1), b = strtod(c2, &e2);

    hexbytes(lc->decimal_point, dp, sizeof dp);
    hexbytes(lc->thousands_sep, ts, sizeof ts);
    grouping(lc->grouping, grp, sizeof grp);
    snprintf(f, sizeof f, "%.2f", 1234567.891);
    snprintf(comma, sizeof comma, "%.17g/%d", a, (int)(e1 - c1));
    snprintf(dot, sizeof dot, "%.17g/%d", b, (int)(e2 - c2));
    printf(" mbcp=%u dp=%s ts=%s grp=%s wdp=%04X wts=%04X fmt=%s comma=%s dot=%s\n",
           _getmbcp(), dp, ts, grp, (unsigned)lc->_W_decimal_point[0],
           (unsigned)lc->_W_thousands_sep[0], f, comma, dot);
}

static void widen(const char *s, wchar_t *d)
{
    while ((*d++ = (unsigned char)*s++))
        ;
}

/* A wide string as ASCII: its characters, \uXXXX for the others. */
static void wshow(const wchar_t *w, char *out, size_t n)
{
    size_t k = 0;
    if (!w) {
        strcpy(out, "NULL");
        return;
    }
    for (; *w && k + 8 < n; w++) {
        if (*w >= 32 && *w < 127)
            out[k++] = (char)*w;
        else
            k += sprintf(out + k, "\\u%04X", (unsigned)*w);
    }
    out[k] = 0;
}

int main(void)
{
    size_t i;
    printf("# locale2924 %s\n", sizeof(void *) == 8 ? "x64" : "x86");
    for (i = 0; i < N; i++) {
        char ret[128], after[128];
        const char *r;
        setlocale(LC_ALL, "C");
        r = setlocale(LC_ALL, names[i]);
        snprintf(ret, sizeof ret, "%s", r ? r : "NULL");
        snprintf(after, sizeof after, "%s", setlocale(LC_ALL, NULL));
        printf("A [%s] ret=[%s] after=[%s]", names[i], ret, after);
        readings();
    }
    for (i = 0; i < N; i++) {
        wchar_t w[128];
        char ret[256], after[256];
        const wchar_t *r;
        _wsetlocale(LC_ALL, L"C");
        widen(names[i], w);
        r = _wsetlocale(LC_ALL, w);
        wshow(r, ret, sizeof ret);
        wshow(_wsetlocale(LC_ALL, NULL), after, sizeof after);
        printf("W [%s] ret=[%s] after=[%s]", names[i], ret, after);
        readings();
    }
    return 0;
}
