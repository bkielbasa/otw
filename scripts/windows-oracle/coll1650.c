/* CompareStringEx's per-locale tailorings (#1650): the order Windows gives
 * a fixed word list in each of 19 locales, under 8 flag sets; whether
 * CompareStringW with the locale's LCID agrees; and LCMapStringEx's case
 * mappings of the dotted and dotless i.
 *
 * Built: cl /nologo /W3 coll1650.c
 * Prints:
 *   `word N U+XXXX ...`        the words, by index;
 *   `order LOCALE FLAGS: I I=I ...` the words sorted (stable insertion
 *                              sort) with CompareStringEx, `=` joining
 *                              words it calls equal;
 *   `bad LOCALE FLAGS N`       pairs whose CompareStringEx answer
 *                              disagrees with that order (0: a total
 *                              preorder);
 *   `lcid LOCALE LCID FLAGS N` pairs where CompareStringW(LCID) answers
 *                              otherwise than CompareStringEx(LOCALE);
 *   `map LOCALE FLAGS -> U+..` LCMapStringEx of "iI\u0131\u0130", and
 *                              whether LCMapStringW(LCID) gives the same;
 *   `extra LCID-OR-NAME vs LOCALE N failed=M` pairs (flags 0) where
 *                              another LCID or name answers otherwise than
 *                              LOCALE, and calls that failed.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static const WCHAR *words[] = {
    /* Latin, case, contractions' parts */
    L"a", L"A", L"aa", L"Aa", L"AA", L"aaa", L"ab", L"az", L"b", L"c", L"ca", L"cz",
    L"ch", L"Ch", L"CH", L"cH", L"cha", L"chz", L"cs", L"Cs", L"CS", L"csa", L"ccs", L"cscs",
    L"d", L"da", L"dz", L"dzs", L"dza", L"e", L"ez", L"g", L"gy", L"gz", L"h", L"ha", L"hz",
    L"i", L"I", L"ia", L"Ia", L"iz", L"j", L"l", L"la", L"ll", L"Ll", L"LL", L"lla", L"ly",
    L"lz", L"m", L"n", L"na", L"ny", L"nz", L"o", L"oa", L"oz", L"p", L"r", L"ra", L"rz",
    L"s", L"sa", L"sz", L"sza", L"ssz", L"t", L"ta", L"ty", L"tz", L"u", L"ua", L"uz", L"v",
    L"va", L"vz", L"w", L"wa", L"wz", L"x", L"xa", L"y", L"ya", L"yz", L"z", L"za", L"zz",
    L"zs", L"zsa",
    /* Polish */
    L"\u0105", L"\u0105a", L"\u0104", L"\u0107", L"\u0107a", L"\u0119", L"\u0119a", L"\u0142",
    L"\u0142a", L"\u0141", L"\u0144", L"\u0144a", L"\u00F3", L"\u00F3a", L"\u015B", L"\u015Ba",
    L"\u017A", L"\u017Aa", L"\u017C", L"\u017Ca", L"\u017B",
    /* German */
    L"\u00E4", L"\u00E4a", L"\u00C4", L"ae", L"aez", L"af", L"\u00F6", L"\u00F6a", L"oe",
    L"oez", L"of", L"\u00FC", L"\u00FCa", L"ue", L"uez", L"uf", L"\u00DF", L"ss", L"ssa", L"st",
    /* Nordic */
    L"\u00E5", L"\u00E5a", L"\u00C5", L"\u00E6", L"\u00E6a", L"\u00C6", L"\u00F8", L"\u00F8a",
    L"\u00D8", L"a\u030A", L"a\u030Aa",
    /* Spanish */
    L"\u00F1", L"\u00F1a", L"\u00D1", L"n\u0303a",
    /* Czech, Slovak */
    L"\u010D", L"\u010Da", L"\u010F", L"\u010Fa", L"\u011B", L"\u0148", L"\u0159", L"\u0159a",
    L"\u0161", L"\u0161a", L"\u0165", L"\u017E", L"\u017Ea", L"\u00F4", L"\u00F4a", L"\u013E",
    L"\u013Ea", L"\u00E1", L"\u00E1a", L"\u00E9", L"\u00ED", L"\u00FA", L"\u016F", L"\u00FD",
    /* Hungarian */
    L"\u0151", L"\u0151a", L"\u0171", L"\u0171a",
    /* Turkish */
    L"\u00E7", L"\u00E7a", L"\u011F", L"\u011Fa", L"\u0131", L"\u0131a", L"\u0130", L"\u0130a",
    L"\u015F", L"\u015Fa",
    /* Lithuanian, Estonian */
    L"\u0117", L"\u0117a", L"\u012F", L"\u012Fa", L"\u0173", L"\u016B", L"\u016Ba", L"\u00F5",
    L"\u00F5a",
    /* French */
    L"cote", L"c\u00F4te", L"cot\u00E9", L"c\u00F4t\u00E9",
    /* digits and punctuation */
    L"a2", L"a10", L"a01", L"co-op", L"coop", L"co op", L"Coop",
    /* round 2: the contractions' case and doubling, hyphens inside
       them, decomposed letters, capitals */
    L"aA", L"Ae", L"AE", L"lL", L"cS", L"cSa", L"Gy", L"GY", L"gY", L"gya", L"ggy", L"lly",
    L"nny", L"tty", L"zzs", L"ddz", L"ddzs", L"dzz", L"dzsa", L"dzsz", L"dzzs", L"Dz", L"Dzs",
    L"DZS", L"Zs", L"ZS", L"Sz", L"SZ", L"Ny", L"Ty", L"Ly", L"c-h", L"l-l", L"a-a", L"c-s",
    L"z\u030C", L"z\u030Ca", L"o\u0308", L"o\u0308a", L"a\u0308", L"Y", L"\u00DD", L"\u00FDa",
    L"V", L"W", L"\u00D6", L"\u00DC", L"\u0150", L"\u00C7", L"\u015E", L"\u011E", L"\u010C",
    L"\u0160", L"\u017D", L"\u0158", L"\u0118", L"\u0106", L"\u0143", L"\u00D3", L"\u015A",
    L"\u0179", L"\u00D5", L"\u0116", L"\u00C1", L"\u00C9",
};
#define NWORDS (sizeof(words) / sizeof(words[0]))

static const struct { const WCHAR *name; LCID lcid; } locales[] = {
    { L"", 0x7F }, { L"en-US", 0x409 }, { L"pl-PL", 0x415 }, { L"de-DE", 0x407 },
    { L"de-DE_phoneb", 0x10407 }, { L"sv-SE", 0x41D }, { L"fi-FI", 0x40B }, { L"da-DK", 0x406 },
    { L"nb-NO", 0x414 }, { L"es-ES", 0xC0A }, { L"es-ES_tradnl", 0x40A }, { L"cs-CZ", 0x405 },
    { L"sk-SK", 0x41B }, { L"hu-HU", 0x40E }, { L"hu-HU_technl", 0x1040E }, { L"tr-TR", 0x41F },
    { L"lt-LT", 0x427 }, { L"et-EE", 0x425 }, { L"fr-FR", 0x40C },
};
#define NLOCALES (sizeof(locales) / sizeof(locales[0]))

static const DWORD flagsets[] = {
    0, NORM_IGNORECASE, LINGUISTIC_IGNORECASE, SORT_STRINGSORT, NORM_IGNORENONSPACE,
    SORT_DIGITSASNUMBERS, NORM_LINGUISTIC_CASING, NORM_IGNORECASE | NORM_LINGUISTIC_CASING,
};
#define NFLAGS (sizeof(flagsets) / sizeof(flagsets[0]))

static int cmp_ex(const WCHAR *loc, DWORD flags, int a, int b)
{
    return CompareStringEx(loc, flags, words[a], -1, words[b], -1, NULL, NULL, 0);
}

static void print_locale(const WCHAR *loc)
{
    printf("%ls", loc[0] ? loc : L"(invariant)");
}

int main(void)
{
    static int order[NWORDS];
    static int answer[NWORDS][NWORDS];
    size_t i, j, l, f;
    for (i = 0; i < NWORDS; i++) {
        const WCHAR *p;
        printf("word %u", (unsigned)i);
        for (p = words[i]; *p; p++) printf(" U+%04X", *p);
        printf("\n");
    }
    for (l = 0; l < NLOCALES; l++) {
        const WCHAR *loc = locales[l].name;
        for (f = 0; f < NFLAGS; f++) {
            DWORD flags = flagsets[f];
            int n = 0, bad = 0, mismatch = 0;
            for (i = 0; i < NWORDS; i++)
                for (j = 0; j < NWORDS; j++)
                    answer[i][j] = cmp_ex(loc, flags, (int)i, (int)j);
            for (i = 0; i < NWORDS; i++) {
                int at = n;
                while (at > 0 && answer[order[at - 1]][i] == CSTR_GREATER_THAN) {
                    order[at] = order[at - 1];
                    at--;
                }
                order[at] = (int)i;
                n++;
            }
            print_locale(loc);
            printf(" 0x%X: order", flags);
            for (i = 0; i < NWORDS; i++)
                printf("%c%d", i > 0 && answer[order[i - 1]][order[i]] == CSTR_EQUAL ? '=' : ' ', order[i]);
            printf("\n");
            /* every pair against the order: equal within a run of '=' */
            {
                static int group[NWORDS];
                int g = 0;
                for (i = 0; i < NWORDS; i++) {
                    if (i > 0 && answer[order[i - 1]][order[i]] != CSTR_EQUAL) g++;
                    group[order[i]] = g;
                }
                for (i = 0; i < NWORDS; i++)
                    for (j = 0; j < NWORDS; j++) {
                        int want = group[i] < group[j] ? CSTR_LESS_THAN : group[i] > group[j] ? CSTR_GREATER_THAN : CSTR_EQUAL;
                        if (answer[i][j] != want) {
                            if (bad < 5) {
                                printf("badpair ");
                                print_locale(loc);
                                printf(" 0x%X %u %u -> %d\n", flags, (unsigned)i, (unsigned)j, answer[i][j]);
                            }
                            bad++;
                        }
                        if (CompareStringW(locales[l].lcid, flags, words[i], -1, words[j], -1) != answer[i][j]) mismatch++;
                    }
            }
            printf("bad ");
            print_locale(loc);
            printf(" 0x%X %d\n", flags, bad);
            printf("lcid ");
            print_locale(loc);
            printf(" 0x%X 0x%X %d\n", locales[l].lcid, flags, mismatch);
        }
        {
            static const DWORD maps[] = { LCMAP_UPPERCASE, LCMAP_LOWERCASE, LCMAP_UPPERCASE | LCMAP_LINGUISTIC_CASING, LCMAP_LOWERCASE | LCMAP_LINGUISTIC_CASING };
            static const WCHAR text[] = L"iI\u0131\u0130";
            for (f = 0; f < sizeof(maps) / sizeof(maps[0]); f++) {
                WCHAR out[16];
                int got = LCMapStringEx(loc, maps[f], text, 4, out, 16, NULL, NULL, 0), k;
                WCHAR out2[16];
                int got2 = LCMapStringW(locales[l].lcid, maps[f], text, 4, out2, 16);
                printf("map ");
                print_locale(loc);
                printf(" 0x%X ->", maps[f]);
                for (k = 0; k < got; k++) printf(" U+%04X", out[k]);
                printf(" lcid=%s\n", got == got2 && !memcmp(out, out2, got * sizeof(WCHAR)) ? "same" : "differs");
            }
        }
        fflush(stdout);
    }
    /* LCIDs and names that are not in the list, against one that is:
       pairs (all words, flags 0) answered otherwise */
    {
        static const struct { LCID lcid; const WCHAR *name; const WCHAR *ref; } extra[] = {
            { 0, NULL, L"en-US" }, { 0x400, NULL, L"en-US" }, { 0x800, NULL, L"en-US" },
            { 0x81D, NULL, L"sv-SE" }, { 0x80A, NULL, L"es-ES" }, { 0x2C0A, NULL, L"es-ES" },
            { 0xC07, NULL, L"de-DE" }, { 0x807, NULL, L"de-DE" }, { 0x10C07, NULL, L"de-DE_phoneb" },
            { 0xC0C, NULL, L"fr-FR" }, { 0x80C, NULL, L"fr-FR" }, { 0x814, NULL, L"nb-NO" },
            { 0x42C, NULL, L"tr-TR" }, { 0x809, NULL, L"en-US" }, { 0x413, NULL, L"en-US" },
            { 0, L"sv", L"sv-SE" }, { 0, L"pl", L"pl-PL" }, { 0, L"es", L"es-ES" },
            { 0, L"fr-CA", L"fr-FR" }, { 0, L"nn-NO", L"nb-NO" }, { 0, L"de-AT_phoneb", L"de-DE_phoneb" },
            { 0, L"sv-FI", L"sv-SE" }, { 0, L"az-Latn-AZ", L"tr-TR" }, { 0, L"lv-LV", L"en-US" },
        };
        for (l = 0; l < sizeof(extra) / sizeof(extra[0]); l++) {
            int mismatch = 0, failed = 0;
            for (i = 0; i < NWORDS; i++)
                for (j = 0; j < NWORDS; j++) {
                    int want = cmp_ex(extra[l].ref, 0, (int)i, (int)j), got;
                    if (extra[l].name)
                        got = CompareStringEx(extra[l].name, 0, words[i], -1, words[j], -1, NULL, NULL, 0);
                    else
                        got = CompareStringW(extra[l].lcid, 0, words[i], -1, words[j], -1);
                    if (got == 0) failed++;
                    else if (got != want) mismatch++;
                }
            if (extra[l].name) printf("extra %ls", extra[l].name);
            else printf("extra 0x%X", extra[l].lcid);
            printf(" vs %ls %d failed=%d\n", extra[l].ref, mismatch, failed);
        }
    }
    return 0;
}
