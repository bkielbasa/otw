/* ScriptItemize's items of every character between letters, and of
 * variation selectors after control characters (#983, #988). Run by the
 * windows-oracle workflow:
 *
 *     cl /nologo /W3 items979.c usp10.lib
 *     items979.exe > items979.txt
 *
 * Lines:
 *   q979 XXXX plain P:S ... merge P:S ...
 *       "a" U+XXXX "b" with no SCRIPT_CONTROL and state, then with
 *       fMergeNeutralItems (and no state): each item's first character
 *       and eScript; every BMP character but the surrogates
 *   vs979 NAME (HEX) level L: [P script S level L rtl R override O] ...
 *       ScriptItemize with a SCRIPT_CONTROL and a SCRIPT_STATE of
 *       uBidiLevel L: each item's first character, eScript, uBidiLevel,
 *       fRTL and fOverrideDirection
 *   m1002 XXXX XXXX XXXX plain P:S ... merge P:S ... state P:S:L ...
 *       (`items979.exe m1002`, #1002) every three of 16 characters
 *       (letters, digits, punctuation, a space, symbols, Hebrew and
 *       Arabic) with no SCRIPT_CONTROL, with fMergeNeutralItems and no
 *       state, and with fMergeNeutralItems and a SCRIPT_STATE of level 0
 *       (then each item's uBidiLevel too)
 *   e1002 ... (`items979.exe e1002`, #1002) the SCRIPT_PROPERTIES of
 *       scripts 0, 23, 88 and 195, and ScriptItemizeOpenType's items and
 *       tags of "a" X "b" for an emoji, an unassigned code point, an
 *       invisible operator, a deprecated format character and a Latin-1
 *       symbol
 */
#include <windows.h>
#include <usp10.h>
#include <stdio.h>
#include <string.h>

static void plain(WCHAR c) {
    WCHAR text[3] = {L'a', c, L'b'};
    SCRIPT_ITEM list[8];
    SCRIPT_CONTROL control;
    int count = 0;
    printf("q979 %04x plain", c);
    if (FAILED(ScriptItemize(text, 3, 7, NULL, NULL, list, &count)))
        printf(" failed");
    else
        for (int i = 0; i < count; i++)
            printf(" %d:%u", list[i].iCharPos, list[i].a.eScript);
    memset(&control, 0, sizeof control);
    control.fMergeNeutralItems = 1;
    printf(" merge");
    if (FAILED(ScriptItemize(text, 3, 7, &control, NULL, list, &count)))
        printf(" failed");
    else
        for (int i = 0; i < count; i++)
            printf(" %d:%u", list[i].iCharPos, list[i].a.eScript);
    printf("\n");
}

static void leveled(const char *name, const WCHAR *text, int level) {
    SCRIPT_ITEM list[16];
    SCRIPT_CONTROL control;
    SCRIPT_STATE state;
    int n = lstrlenW(text), count = 0;
    memset(&control, 0, sizeof control);
    memset(&state, 0, sizeof state);
    state.uBidiLevel = level;
    printf("vs979 %s (", name);
    for (int i = 0; i < n; i++)
        printf(i ? " %04x" : "%04x", text[i]);
    printf(") level %d:", level);
    HRESULT hr = ScriptItemize(text, n, 15, &control, &state, list, &count);
    if (FAILED(hr)) {
        printf(" failed %08lx\n", (unsigned long)hr);
        return;
    }
    for (int i = 0; i < count; i++)
        printf(" [%d script %u level %u rtl %u override %u]", list[i].iCharPos, list[i].a.eScript, list[i].a.s.uBidiLevel, list[i].a.fRTL, list[i].a.s.fOverrideDirection);
    printf("\n");
}

static const struct {
    const char *name;
    WCHAR code;
} CODES[] = {
    {"tab", 0x0009}, {"lf", 0x000A}, {"cr", 0x000D}, {"soh", 0x0001}, {"us", 0x001F}, {"del", 0x007F},
    {"lrm", 0x200E}, {"rlm", 0x200F}, {"alm", 0x061C}, {"ps", 0x2029}, {"lre", 0x202A}, {"rle", 0x202B},
    {"pdf", 0x202C}, {"lro", 0x202D}, {"rlo", 0x202E},
};

static void items1002(const char *name, const WCHAR *text, int n, int merge, int with_state) {
    SCRIPT_ITEM list[8];
    SCRIPT_CONTROL control;
    SCRIPT_STATE state;
    int count = 0;
    memset(&control, 0, sizeof control);
    memset(&state, 0, sizeof state);
    control.fMergeNeutralItems = merge;
    printf(" %s", name);
    if (FAILED(ScriptItemize(text, n, 7, merge ? &control : NULL, with_state ? &state : NULL, list, &count))) {
        printf(" failed");
        return;
    }
    for (int i = 0; i < count; i++)
        if (with_state)
            printf(" %d:%u:%u", list[i].iCharPos, list[i].a.eScript, list[i].a.s.uBidiLevel);
        else
            printf(" %d:%u", list[i].iCharPos, list[i].a.eScript);
}

static void m1002(void) {
    static const WCHAR set[] = {L'a', L'b', L'1', L'.', L',', L' ', L'(', L'-', L'+', L'$', 0x00A9, 0x2019, 0x05D0, 0x0628, 0x0661, 0x0301};
    int k = sizeof set / sizeof *set;
    for (int x = 0; x < k; x++)
        for (int y = 0; y < k; y++)
            for (int z = 0; z < k; z++) {
                WCHAR text[3] = {set[x], set[y], set[z]};
                printf("m1002 %04x %04x %04x", text[0], text[1], text[2]);
                items1002("plain", text, 3, 0, 0);
                items1002("merge", text, 3, 1, 0);
                items1002("state", text, 3, 1, 1);
                printf("\n");
            }
}

static void e1002(void) {
    const SCRIPT_PROPERTIES **props = 0;
    int count = 0;
    HRESULT hr = ScriptGetProperties(&props, &count);
    static const int scripts[] = {0, 5, 23, 88, 93, 195};
    printf("e1002 ScriptGetProperties hr=%08lx count %d\n", (unsigned long)hr, count);
    for (int k = 0; k < (int)(sizeof scripts / sizeof *scripts) && SUCCEEDED(hr); k++) {
        DWORD words[2];
        if (scripts[k] >= count)
            continue;
        memcpy(words, props[scripts[k]], sizeof words);
        printf("e1002 props %d: %08lx %08lx\n", scripts[k], (unsigned long)words[0], (unsigned long)words[1]);
    }
    static const WCHAR codes[] = {0x2139, 0x231A, 0x2600, 0x2B1B, 0x2065, 0x0378, 0x2061, 0x206A, 0x1CE1, 0x00A9, 0x02C2, 0x202F, 0x2019};
    for (int k = 0; k < (int)(sizeof codes / sizeof *codes); k++)
        for (int level = -1; level < 2; level++) {
            WCHAR text[4] = {L'a', codes[k], L'b', 0};
            SCRIPT_ITEM list[8];
            OPENTYPE_TAG tags[8];
            SCRIPT_CONTROL control;
            SCRIPT_STATE state;
            memset(&control, 0, sizeof control);
            memset(&state, 0, sizeof state);
            state.uBidiLevel = level < 0 ? 0 : level;
            hr = ScriptItemizeOpenType(text, 3, 7, level < 0 ? NULL : &control, level < 0 ? NULL : &state, list, tags, &count);
            printf("e1002 %04x level %d hr=%08lx", codes[k], level, (unsigned long)hr);
            for (int i = 0; i < count && SUCCEEDED(hr); i++)
                printf(" [%d script %u level %u rtl %u tag %.4s]", list[i].iCharPos, list[i].a.eScript, list[i].a.s.uBidiLevel, list[i].a.fRTL, tags[i] ? (char *)&tags[i] : "----");
            printf("\n");
        }
}

int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "e1002")) {
        e1002();
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "m1002")) {
        m1002();
        return 0;
    }
    for (int c = 0; c < 0x10000; c++)
        if (c < 0xD800 || c > 0xDFFF)
            plain((WCHAR)c);
    for (int k = 0; k < (int)(sizeof CODES / sizeof CODES[0]); k++) {
        WCHAR code = CODES[k].code;
        char name[64];
        for (int level = 0; level < 2; level++) {
            WCHAR t1[] = {code, 0xFE00, 0};
            WCHAR t2[] = {code, 0xFE00, L'a', 0};
            WCHAR t3[] = {L'a', code, 0xFE00, L'b', 0};
            WCHAR t4[] = {0x05D0, code, 0xFE00, 0x05D1, 0};
            WCHAR t5[] = {code, 0xFE00, 0xFE01, L'a', 0};
            WCHAR t6[] = {code, 0x0301, L'a', 0};
            WCHAR t7[] = {code, 0xFE00, 0x202C, 0};
            sprintf(name, "%s vs1", CODES[k].name);
            leveled(name, t1, level);
            sprintf(name, "%s vs1 a", CODES[k].name);
            leveled(name, t2, level);
            sprintf(name, "a %s vs1 b", CODES[k].name);
            leveled(name, t3, level);
            sprintf(name, "alef %s vs1 bet", CODES[k].name);
            leveled(name, t4, level);
            sprintf(name, "%s vs1 vs2 a", CODES[k].name);
            leveled(name, t5, level);
            sprintf(name, "%s acute a", CODES[k].name);
            leveled(name, t6, level);
            sprintf(name, "%s vs1 pdf", CODES[k].name);
            leveled(name, t7, level);
        }
    }
    return 0;
}
