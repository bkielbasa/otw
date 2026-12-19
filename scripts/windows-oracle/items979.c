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

int main(void) {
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
