/*
 * NormalizeString and IsNormalizedString (#2572). One argument picks the
 * section:
 *
 *   cases            returns, last errors and outputs of chosen calls
 *   map              what every code point becomes in each form, the
 *                    marks' order, and a hash of the answers by plane
 *                    (reads UnicodeData.txt for one mark of each class)
 *   test             the lines of NormalizationTest.txt Windows differs on
 *
 * The last error is 48879 (0xBEEF) before each call. Characters are printed
 * as UTF-16 units in hex.
 */
#include <windows.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define MARK 48879
static const int FORMS[4] = {1, 2, 5, 6}; /* C, D, KC, KD */
static const char *NAMES[4] = {"c", "d", "kc", "kd"};

static void units(const WCHAR *text, int length) {
    int i;
    for (i = 0; i < length; i++) printf("%s%X", i ? "," : "", (unsigned)text[i]);
}

/* ---- cases ---- */

/* "norm FORM LENGTH ROOM SOURCE = RETURN ERROR [OUTPUT]": ROOM -2 is no
 * buffer with room 0. */
static void norm(int form, const WCHAR *source, int count, int length, int room) {
    static WCHAR out[8192];
    int result, i;
    DWORD error;
    for (i = 0; i < 8192; i++) out[i] = 0x2A2A;
    SetLastError(MARK);
    result = NormalizeString((NORM_FORM)form, source, length, room == -2 ? NULL : out, room == -2 ? 0 : room);
    error = GetLastError();
    printf("norm %d %d %d ", form, length, room);
    if (source) units(source, count);
    else printf("null");
    printf(" = %d %lu", result, error);
    if (room > 0 && result > 0 && result <= 64) {
        printf(" ");
        units(out, result);
        printf(" next %X", (unsigned)out[result]);
    } else if (room > 0 && result > 64) {
        unsigned hash = 2166136261u;
        for (i = 0; i < result; i++) hash = (hash ^ out[i]) * 16777619u;
        printf(" hash %08X", hash);
    } else if (room > 0) {
        printf(" left ");
        units(out, room < 8 ? room : 8);
    }
    printf("\n");
}

static void is_norm(int form, const WCHAR *source, int count, int length) {
    BOOL result;
    DWORD error;
    SetLastError(MARK);
    result = IsNormalizedString((NORM_FORM)form, source, length);
    error = GetLastError();
    printf("is %d %d ", form, length);
    if (source) units(source, count);
    else printf("null");
    printf(" = %d %lu\n", result, error);
}

typedef struct {
    int count;
    WCHAR text[12];
} Text;

static void cases(void) {
    static const Text texts[] = {
        {1, {'a'}},
        {4, {'c', 'a', 'f', 0xE9}},
        {5, {'c', 'a', 'f', 'e', 0x301}},
        {3, {'q', 0x307, 0x323}},
        {3, {0x1E0B, 0x323, 'z'}},
        {3, {0x1100, 0x1161, 0x11A8}},
        {2, {0xAC00, 0x11A8}},
        {2, {0xAC00, 0x11A7}},
        {2, {0x3131, 0x314F}},
        {3, {0x1100, 0x300, 0x1161}},
        {2, {0x9C7, 0x9BE}},
        {3, {0x9C7, 0x300, 0x9BE}},
        {3, {'A', 0x327, 0x30A}},
        {3, {'A', 0x30A, 0x327}},
        {4, {'e', 0x301, 0x301, 0x302}},
        {2, {0x212B, 0xFB01}},
        {2, {0xFDFA, 0xBC}},
        {3, {0x344, 0x958, 0xF73}},
        {2, {0xD835, 0xDC00}},
        {4, {0xD804, 0xDD31, 0xD804, 0xDD27}},
        {3, {'a', 0, 'b'}},
        {3, {0xE9, 0, 0x301}},
    };
    /* Half pairs and what is no character, at several places. */
    static const Text bad[] = {
        {1, {0xD800}},
        {1, {0xDC00}},
        {2, {'a', 0xD800}},
        {3, {'a', 0xDC00, 'b'}},
        {4, {'a', 'b', 0xD800, 'c'}},
        {4, {'a', 0xDC00, 0xD800, 'c'}},
        {4, {0xD800, 0xD800, 0xDC00, 'c'}},
        {5, {'a', 'b', 'c', 'd', 0xFFFF}},
        {3, {'a', 0xFFFE, 'b'}},
        {3, {'a', 0xFDD0, 'b'}},
        {3, {'a', 0xFDEF, 'b'}},
        {4, {'a', 0xD83F, 0xDFFE, 'b'}},
        {4, {'a', 0xDBFF, 0xDFFF, 'b'}},
        {3, {'a', 0x378, 'b'}},
        {3, {'a', 0xE000, 'b'}},
        {4, {'a', 0xDB80, 0xDC00, 'b'}},
        {4, {0xE9, 0xE9, 0xE9, 0xD800}},
        {4, {0xFDFA, 0xFDFA, 'x', 0xDC00}},
        {5, {'e', 0x301, 0x323, 0x301, 0xD800}},
        {6, {0xD835, 0xDC00, 0xD835, 0xDC00, 0xFFFF, 'a'}},
        {3, {0x301, 0x300, 0xD800}},
        {5, {0xC9, 0xC9, 0, 0xD800, 'a'}},
    };
    static const int odd[] = {0, 3, 4, 7, 8, -1, 0x101, 0x10001};
    static const int repeats[] = {1, 2, 3, 4, 5, 8, 10, 16, 31, 32, 33, 64, 100, 255, 256, 1000};
    static const WCHAR fill[] = {'a', 0xE9, 0xFDFA, 0x344, 0xAC01, 0x301, 0x958, 0x2460};
    static WCHAR big[4096];
    static WCHAR word[] = {'c', 'a', 'f', 0xE9, 0};
    WCHAR out[64];
    int i, f, room, n, k;

    for (i = 0; i < (int)(sizeof texts / sizeof *texts); i++) {
        for (f = 0; f < 4; f++) {
            norm(FORMS[f], texts[i].text, texts[i].count, texts[i].count, 64);
            is_norm(FORMS[f], texts[i].text, texts[i].count, texts[i].count);
            norm(FORMS[f], texts[i].text, texts[i].count, texts[i].count, -2);
        }
    }
    for (i = 0; i < (int)(sizeof bad / sizeof *bad); i++) {
        for (f = 0; f < 4; f++) {
            norm(FORMS[f], bad[i].text, bad[i].count, bad[i].count, 64);
            is_norm(FORMS[f], bad[i].text, bad[i].count, bad[i].count);
            norm(FORMS[f], bad[i].text, bad[i].count, bad[i].count, -2);
        }
        norm(1, bad[i].text, bad[i].count, bad[i].count, 1);
        norm(2, bad[i].text, bad[i].count, bad[i].count, 2);
    }
    /* Terminated text, every room. */
    for (f = 0; f < 4; f++) {
        norm(FORMS[f], word, 5, -1, -2);
        for (room = 1; room <= 7; room++) norm(FORMS[f], word, 5, -1, room);
        for (room = 1; room <= 6; room++) norm(FORMS[f], word, 4, 4, room);
        norm(FORMS[f], word, 5, 5, 64);
        is_norm(FORMS[f], word, 5, -1);
        is_norm(FORMS[f], word, 5, 5);
    }
    /* Odd arguments. */
    for (f = 0; f < 4; f += 1) {
        int form = FORMS[f];
        norm(form, word, 0, 0, 0);
        norm(form, word, 0, 0, 8);
        norm(form, word, 0, 0, -2);
        norm(form, word, 4, -2, 8);
        norm(form, word, 4, -100, -2);
        norm(form, NULL, 0, 0, 8);
        norm(form, NULL, 0, 4, 8);
        norm(form, NULL, 0, -1, 8);
        norm(form, word, 4, 4, -1);
        norm(form, word, 4, 4, 0);
        is_norm(form, word, 0, 0);
        is_norm(form, word, 4, -2);
        is_norm(form, NULL, 0, 0);
        is_norm(form, NULL, 0, 4);
        is_norm(form, NULL, 0, -1);
        is_norm(form, L"", 1, -1);
        norm(form, L"", 1, -1, 8);
        norm(form, L"", 1, -1, -2);
    }
    for (i = 0; i < (int)(sizeof odd / sizeof *odd); i++) {
        norm(odd[i], word, 4, 4, 64);
        norm(odd[i], word, 4, 4, -2);
        norm(odd[i], word, 0, 0, 8);
        norm(odd[i], NULL, 0, 4, 8);
        is_norm(odd[i], word, 4, 4);
    }
    {
        /* No buffer with room, and the source as the buffer. */
        int result;
        DWORD error;
        SetLastError(MARK);
        result = NormalizeString((NORM_FORM)1, word, 4, NULL, 8);
        error = GetLastError();
        printf("nullbuffer = %d %lu\n", result, error);
        memcpy(out, word, sizeof word);
        SetLastError(MARK);
        result = NormalizeString((NORM_FORM)2, out, 4, out, 64);
        error = GetLastError();
        printf("same = %d %lu ", result, error);
        units(out, 6);
        printf("\n");
        memcpy(out, word, sizeof word);
        SetLastError(MARK);
        result = NormalizeString((NORM_FORM)2, out, 4, out + 2, 32);
        error = GetLastError();
        printf("overlap = %d %lu ", result, error);
        units(out, 8);
        printf("\n");
    }
    /* The estimate and the answer to too little room, by length. */
    for (k = 0; k < (int)(sizeof fill / sizeof *fill); k++) {
        for (i = 0; i < 4096; i++) big[i] = fill[k];
        for (n = 0; n < (int)(sizeof repeats / sizeof *repeats); n++) {
            for (f = 0; f < 4; f++) {
                printf("size %d %X %d", FORMS[f], fill[k], repeats[n]);
                {
                    static WCHAR room_out[20000];
                    int estimate, one, result, fit;
                    DWORD error;
                    SetLastError(MARK);
                    estimate = NormalizeString((NORM_FORM)FORMS[f], big, repeats[n], NULL, 0);
                    error = GetLastError();
                    printf(" = %d %lu", estimate, error);
                    SetLastError(MARK);
                    one = NormalizeString((NORM_FORM)FORMS[f], big, repeats[n], room_out, 1);
                    error = GetLastError();
                    printf(" one %d %lu", one, error);
                    result = NormalizeString((NORM_FORM)FORMS[f], big, repeats[n], room_out, 20000);
                    printf(" full %d", result);
                    if (result > 1) {
                        SetLastError(MARK);
                        fit = NormalizeString((NORM_FORM)FORMS[f], big, repeats[n], room_out, result - 1);
                        error = GetLastError();
                        printf(" short %d %lu", fit, error);
                        SetLastError(MARK);
                        fit = NormalizeString((NORM_FORM)FORMS[f], big, repeats[n], room_out, result);
                        error = GetLastError();
                        printf(" exact %d %lu", fit, error);
                    }
                    printf("\n");
                }
            }
        }
    }
    /* The estimate of terminated text. */
    for (n = 0; n < 40; n++) {
        for (i = 0; i < n; i++) big[i] = 'a';
        big[n] = 0;
        for (f = 0; f < 4; f++) {
            printf("termsize %d %d = %d\n", FORMS[f], n, NormalizeString((NORM_FORM)FORMS[f], big, -1, NULL, 0));
        }
    }
    /* Long runs of marks. */
    for (n = 28; n <= 1000; n = n < 34 ? n + 1 : n * 3) {
        big[0] = 'a';
        for (i = 1; i <= n; i++) big[i] = i <= n / 2 ? 0x301 : 0x323;
        for (f = 0; f < 4; f++) {
            printf("marks %d\n", n);
            norm(FORMS[f], big, 1, n + 1, 2000);
        }
    }
}

/* ---- map ---- */

static int put(unsigned code, WCHAR *out) {
    if (code < 0x10000) {
        out[0] = (WCHAR)code;
        return 1;
    }
    out[0] = (WCHAR)(0xD800 + ((code - 0x10000) >> 10));
    out[1] = (WCHAR)(0xDC00 + (code & 0x3FF));
    return 2;
}

static unsigned reps[260];
static int rep_count;

static void read_classes(void) {
    static unsigned first_of[256];
    char line[1024];
    int i;
    FILE *f = fopen("UnicodeData.txt", "r");
    if (!f) exit(3);
    while (fgets(line, sizeof line, f)) {
        unsigned code = strtoul(line, NULL, 16);
        char *field = line;
        int value;
        for (i = 0; i < 3 && field; i++) field = strchr(field, ';') ? strchr(field, ';') + 1 : NULL;
        if (!field) continue;
        value = atoi(field);
        /* The first mark of its class that stays itself (none decomposes). */
        if (value > 0 && value < 256 && !first_of[value] && code != 0x340 && code != 0x341 && code != 0x343 && code != 0x344) first_of[value] = code;
    }
    fclose(f);
    for (i = 1; i < 256; i++)
        if (first_of[i]) reps[rep_count++] = first_of[i];
}

/* Whether form D puts `second` before `first`. */
static int swaps(unsigned first, unsigned second) {
    WCHAR in[4], out[64];
    int a = put(first, in), b = put(second, in + a);
    int result = NormalizeString((NORM_FORM)2, in, a + b, out, 64);
    return result == a + b && !memcmp(out, in + a, b * 2) && !memcmp(out + b, in, a * 2);
}

/* The mark's place: 0 none, else 1 + the index of the first class above
 * its own (rep_count + 1 for the highest). */
static int level(unsigned code) {
    int low = 0, high = rep_count - 1;
    if (!swaps(reps[rep_count - 1], code)) return swaps(code, reps[0]) ? rep_count + 1 : 0;
    while (low < high) {
        int middle = (low + high) / 2;
        if (swaps(reps[middle], code)) high = middle;
        else low = middle + 1;
    }
    return low + 1;
}

static void map(void) {
    unsigned code, start;
    int f, previous, i;
    WCHAR in[4], out[64], again[64];
    read_classes();
    printf("reps");
    for (i = 0; i < rep_count; i++) printf(" %X", reps[i]);
    printf("\n");
    for (f = 0; f < 4; f++) {
        unsigned hash = 2166136261u;
        unsigned bad_first = 0, bad_last = 0;
        int bad_result = 1, hangul = 0;
        DWORD bad_error = 0;
        for (code = 0; code < 0x110000; code++) {
            int length, result;
            DWORD error = 0;
            if (code < 0xD800 || code > 0xDFFF) {
                length = put(code, in);
                SetLastError(MARK);
                result = NormalizeString((NORM_FORM)FORMS[f], in, length, out, 64);
                if (result <= 0) error = GetLastError();
                if (result <= 0) {
                    hash = (hash ^ 0xFFFFu) * 16777619u;
                    if (bad_result <= 0 && bad_last == code - 1 && result == bad_result && error == bad_error) {
                        bad_last = code;
                    } else {
                        if (bad_result <= 0) printf("bad %s %X-%X = %d %lu\n", NAMES[f], bad_first, bad_last, bad_result, bad_error);
                        bad_first = bad_last = code;
                        bad_result = result;
                        bad_error = error;
                    }
                } else {
                    hash = (hash ^ (unsigned)result) * 16777619u;
                    for (i = 0; i < result; i++) hash = (hash ^ out[i]) * 16777619u;
                    if (result != length || memcmp(out, in, length * 2)) {
                        if (code >= 0xAC00 && code < 0xD7A4) {
                            hangul++;
                        } else {
                            printf("map %s %X:", NAMES[f], code);
                            units(out, result);
                            printf("\n");
                        }
                        /* Forms D and KD composed again. */
                        if (f == 1 || f == 3) {
                            int together = NormalizeString((NORM_FORM)(f == 1 ? 1 : 5), out, result, again, 64);
                            if (f == 1 && (together != length || memcmp(again, in, length * 2)) && !(code >= 0xAC00 && code < 0xD7A4)) {
                                printf("apart %X:", code);
                                units(again, together > 0 ? together : 0);
                                printf("\n");
                            }
                        }
                    }
                }
            }
            if ((code & 0xFFFF) == 0xFFFF) {
                printf("hash %s %u %08X\n", NAMES[f], code >> 16, hash);
                hash = 2166136261u;
            }
        }
        if (bad_result <= 0) printf("bad %s %X-%X = %d %lu\n", NAMES[f], bad_first, bad_last, bad_result, bad_error);
        printf("hangul %s %d\n", NAMES[f], hangul);
    }
    previous = 0;
    start = 0;
    for (code = 0; code <= 0x110000; code++) {
        int own = 0;
        if (code < 0x110000 && (code < 0xD800 || code > 0xDFFF)) {
            int length = put(code, in);
            /* Only what stays itself in form D has a place of its own. */
            int result = NormalizeString((NORM_FORM)2, in, length, out, 64);
            if (result == length && !memcmp(out, in, length * 2)) own = level(code);
        }
        if (own != previous) {
            if (previous) printf("order %X-%X=%d\n", start, code - 1, previous);
            previous = own;
            start = code;
        }
    }
}

/* ---- test ---- */

static int column(const char *text, WCHAR *out) {
    int length = 0;
    while (*text && *text != ';') {
        char *end;
        unsigned code = strtoul(text, &end, 16);
        if (end == text) break;
        length += put(code, out + length);
        text = end;
        while (*text == ' ') text++;
    }
    return length;
}

static void test(void) {
    static char line[4096];
    static const int wanted[4][5] = {{1, 1, 1, 3, 3}, {2, 2, 2, 4, 4}, {3, 3, 3, 3, 3}, {4, 4, 4, 4, 4}};
    int number = 0, checked = 0, differ = 0;
    FILE *f = fopen("NormalizationTest.txt", "r");
    if (!f) exit(3);
    while (fgets(line, sizeof line, f)) {
        WCHAR columns[5][80], out[200];
        int lengths[5], i, k;
        const char *at = line;
        number++;
        if (*line == '#' || *line == '@') continue;
        for (i = 0; i < 5; i++) {
            lengths[i] = column(at, columns[i]);
            at = strchr(at, ';');
            if (!at) return;
            at++;
        }
        checked++;
        for (k = 0; k < 4; k++) {
            for (i = 0; i < 5; i++) {
                int want = wanted[k][i];
                int result = NormalizeString((NORM_FORM)FORMS[k], columns[i], lengths[i], out, 200);
                if (result != lengths[want] || memcmp(out, columns[want], result * 2)) {
                    printf("differs %d %s %d = %d ", number, NAMES[k], i + 1, result);
                    units(columns[i], lengths[i]);
                    printf(" -> ");
                    units(out, result > 0 ? result : 0);
                    printf("\n");
                    differ++;
                }
            }
        }
    }
    printf("checked %d differ %d\n", checked, differ);
}

/* ---- more (second run) ---- */

/* What FoldString's compositions make of the characters above the BMP, and
 * the answers to too little room where composition shortens the text. */
static void more(void) {
    static const Text texts[] = {
        {2, {0x1100, 0x1161}},
        {3, {0x1100, 0x1161, 0x11A8}},
        {2, {'e', 0x301}},
        {3, {'a', 'e', 0x301}},
        {3, {'A', 0x327, 0x30A}},
        {2, {0x1E0B, 0x323}},
        {3, {'x', 0x1E0B, 0x323}},
        {4, {'a', 'b', 0xD800, 0xFFFF}},
        {3, {'a', 0xD800, 0xD800}},
        {4, {0x9C7, 0x9BE, 0x9C7, 0x9BE}},
    };
    static WCHAR big[64];
    unsigned code;
    int i, f, room;
    for (i = 0; i < (int)(sizeof texts / sizeof *texts); i++)
        for (f = 0; f < 4; f++)
            for (room = 1; room <= 4; room++) norm(FORMS[f], texts[i].text, texts[i].count, texts[i].count, room);
    /* The buffer inside the source's memory, at distances from it. */
    for (i = -8; i <= 8; i += 2) {
        int result;
        DWORD error;
        for (f = 0; f < 64; f++) big[f] = 'a';
        SetLastError(MARK);
        result = NormalizeString((NORM_FORM)1, big + 16, 4, big + 16 + i, 16);
        error = GetLastError();
        printf("apartby %d = %d %lu\n", i, result, error);
    }
    for (code = 0x10000; code < 0x110000; code++) {
        WCHAR in[4], out[64], again[64];
        int length = put(code, in), result, together;
        result = FoldStringW(MAP_COMPOSITE, in, length, out, 64);
        if (result > 0 && (result != length || memcmp(out, in, length * 2))) {
            together = FoldStringW(MAP_PRECOMPOSED, out, result, again, 64);
            printf("foldapart %X:", code);
            units(out, result);
            printf(" %d\n", together == length && !memcmp(again, in, length * 2));
        }
    }
    /* Each supplementary mark's order in FoldString: before U+0334 (1)? */
    for (code = 0x10000; code < 0x20000; code++) {
        WCHAR in[4], out[64];
        int a = put(code, in), b = put(0x334, in + a);
        int result = FoldStringW(MAP_COMPOSITE, in, a + b, out, 64);
        if (result == a + b && out[0] == 0x334) printf("foldmark %X\n", code);
    }
}

int main(int argc, char **argv) {
    const char *section = argc > 1 ? argv[1] : "cases";
    setvbuf(stdout, NULL, _IOFBF, 1 << 16);
    if (!strcmp(section, "cases")) cases();
    else if (!strcmp(section, "map")) map();
    else if (!strcmp(section, "more")) more();
    else test();
    return 0;
}
