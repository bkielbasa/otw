/* date2711.c: GetDateFormat and GetTimeFormat (#2711): the A, W and Ex
 * functions, their flags, pictures, refusals and buffers.
 *
 * One line per call:
 *
 *   D|T  LOCALE FLAGS TIME PICTURE => RETURN ERROR TEXT
 *
 * D GetDateFormatW, T GetTimeFormatW; TIME is y-m-d/dow h:m:s.ms; PICTURE
 * `-` for none; a character outside 0x20 to 0x7E is \uXXXX. The sections
 * after it (buffer, narrow, ex, now) say what they print.
 */
#include <windows.h>
#include <stdio.h>
#include <string.h>

static void put(const wchar_t *s) {
    for (; *s; s++) {
        if (*s < 0x20 || *s > 0x7E || *s == '\\') printf("\\u%04x", *s);
        else putchar((char)*s);
    }
}

static void call(int date, LCID lcid, DWORD flags, const SYSTEMTIME *t, const wchar_t *picture) {
    wchar_t out[256];
    int n;
    for (int i = 0; i < 256; i++) out[i] = 0x7E;
    out[255] = 0;
    SetLastError(0);
    n = date ? GetDateFormatW(lcid, flags, t, picture, out, 255) : GetTimeFormatW(lcid, flags, t, picture, out, 255);
    printf("%c %lx %lx %u-%u-%u/%u %u:%u:%u.%u ", date ? 'D' : 'T', (unsigned long)lcid, (unsigned long)flags, t->wYear, t->wMonth, t->wDay, t->wDayOfWeek, t->wHour, t->wMinute, t->wSecond, t->wMilliseconds);
    if (picture) {
        putchar('[');
        put(picture);
        putchar(']');
    } else {
        putchar('-');
    }
    printf(" => %d %lu [", n, n ? 0 : GetLastError());
    if (n) put(out);
    printf("]\n");
}

static SYSTEMTIME at(int y, int m, int dow, int d, int h, int min, int s, int ms) {
    SYSTEMTIME t;
    t.wYear = (WORD)y;
    t.wMonth = (WORD)m;
    t.wDayOfWeek = (WORD)dow;
    t.wDay = (WORD)d;
    t.wHour = (WORD)h;
    t.wMinute = (WORD)min;
    t.wSecond = (WORD)s;
    t.wMilliseconds = (WORD)ms;
    return t;
}

static const wchar_t *DATES[] = {
    L"", L"d", L"dd", L"ddd", L"dddd", L"ddddd", L"dddddddd", L"M", L"MM", L"MMM", L"MMMM", L"MMMMM", L"MMMMMMM",
    L"y", L"yy", L"yyy", L"yyyy", L"yyyyy", L"yyyyyyy", L"g", L"gg", L"ggg", L"gggg", L"yyyy-MM-dd gg", L"d MMMM", L"MMMM d", L"MMMM yyyy", L"dd MMMM yyyy", L"d'x'MMMM", L"dddd MMMM",
    L"D", L"Y", L"m", L"h", L"s", L"H:m:s tt", L"yyyyMMddHHmmss", L"G", L"abc", L"Today is d", L"d/M/yy", L"d.M.yy", L"d - M", L" d ", L"  ",
    L"'quoted'", L"'d' d", L"''", L"''''", L"d''M", L"d'''M", L"d''''M", L"'it''s' d", L"'open d", L"d 'open", L"d '", L"'", L"'''", L"d' of 'MMMM", L"d\"M\"", L"\\d", L"d\\M", L"%d", L"d,M;y", L"\x0142 d \x65e5",
    L"dM", L"dMy", L"ddMMyy", L"MdM", L"dddMMMyyy", L"d\tM", L"d\nM", L"dd'/'MM'/'yyyy", L"dddd', 'MMMM d', 'yyyy", L"f", L"K", L"z", L"t",
};

static const wchar_t *TIMES[] = {
    L"", L"h", L"hh", L"hhh", L"hhhhh", L"H", L"HH", L"HHH", L"HHHHH", L"m", L"mm", L"mmm", L"mmmmm", L"s", L"ss", L"sss", L"sssss", L"t", L"tt", L"ttt", L"ttttt",
    L"h:m:s t", L"hh:mm:ss tt", L"HH:mm:ss", L"HH:mm", L"h:mm tt", L"HH:mm:ss.fff", L"hh'hh'", L"'at' H 'h'", L"''", L"''''", L"h''m", L"h'''m", L"'open H", L"H '", L"M", L"d", L"y", L"D", L"T", L"S", L"HH:MM", L"Hm", L"HHmmss", L"hhmmsstt",
    L"H \\m", L"%H", L"H.m,s;t", L" H ", L"H\tm", L"\x0142H", L"tth", L"tt h:mm", L"h tt", L"h:mm:ss tt", L"h:mm:sstt", L"h:mm:ss  tt", L"h:mm:ss 'x' tt", L"tt 'x' h:mm:ss", L"tt:h:mm:ss", L"mm:ss", L"ss", L"H-m-s", L"HH'h'mm'm'ss's'", L"h 'o''clock'", L"K", L"g", L"f", L"z",
};

static const DWORD TIME_FLAGS[] = {0, TIME_NOMINUTESORSECONDS, TIME_NOSECONDS, TIME_NOTIMEMARKER, TIME_FORCE24HOURFORMAT, TIME_NOTIMEMARKER | TIME_FORCE24HOURFORMAT, TIME_NOSECONDS | TIME_FORCE24HOURFORMAT, TIME_NOSECONDS | TIME_NOTIMEMARKER, TIME_NOSECONDS | TIME_NOTIMEMARKER | TIME_FORCE24HOURFORMAT, TIME_NOMINUTESORSECONDS | TIME_NOTIMEMARKER, TIME_NOMINUTESORSECONDS | TIME_FORCE24HOURFORMAT, TIME_NOMINUTESORSECONDS | TIME_NOSECONDS, 15};

static void section(const char *name) { printf("== %s\n", name); }

static void info(LCID lcid) {
    static const LCTYPE TYPES[] = {0x1D, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x78, 0x79, 0x1003, 0x1005, 0x1006, 0x1009, 0x100A, 0x100B, 0x100C, 0x100D, 0x2A, 0x30, 0x31, 0x37, 0x38, 0x43, 0x44, 0x4F, 0x60, 0x66};
    for (int i = 0; i < (int)(sizeof TYPES / sizeof *TYPES); i++) {
        wchar_t text[128] = L"";
        int n = GetLocaleInfoW(lcid, TYPES[i], text, 128);
        printf("I %lx %lx %d [", (unsigned long)lcid, (unsigned long)TYPES[i], n);
        put(text);
        printf("]\n");
    }
}

int main(void) {
    SYSTEMTIME a = at(2026, 12, 2, 29, 14, 5, 9, 7);
    SYSTEMTIME b = at(2005, 3, 4, 3, 0, 0, 0, 0);
    static const LCID OTHERS[] = {0x7F, 0x409, 0x809, 0x415, 0x407, 0x40C, 0x419, 0x405, 0x411, 0x804, 0x412, 0x401, 0x40D, 0x41E};
    setvbuf(stdout, 0, _IOFBF, 65536);
    SetConsoleOutputCP(65001);

    section("dates");
    {
        static const DWORD FLAGS[] = {0, DATE_SHORTDATE, DATE_LONGDATE, DATE_YEARMONTH, 0x40 /* MONTHDAY */, DATE_USE_ALT_CALENDAR, DATE_SHORTDATE | DATE_USE_ALT_CALENDAR, DATE_LTRREADING, DATE_RTLREADING, 0x80 /* AUTOLAYOUT */, DATE_LTRREADING | DATE_RTLREADING, DATE_LTRREADING | 0x80, DATE_LONGDATE | DATE_LTRREADING, DATE_LONGDATE | DATE_RTLREADING,
                                      DATE_SHORTDATE | DATE_LONGDATE, DATE_SHORTDATE | DATE_YEARMONTH, DATE_LONGDATE | DATE_YEARMONTH, DATE_LONGDATE | 0x40, 0x100, 0x1000, LOCALE_NOUSEROVERRIDE, LOCALE_NOUSEROVERRIDE | DATE_LONGDATE, LOCALE_USE_CP_ACP, LOCALE_USE_CP_ACP | DATE_SHORTDATE, 0x20000000, 0x10000000};
        for (int i = 0; i < (int)(sizeof FLAGS / sizeof *FLAGS); i++) call(1, 0x409, FLAGS[i], &a, 0);
        for (int i = 0; i < (int)(sizeof FLAGS / sizeof *FLAGS); i++) call(1, 0x409, FLAGS[i], &a, L"d MMM");
        call(1, 0x409, 0, &b, 0);
        call(1, 0x409, DATE_LONGDATE, &b, 0);
    }
    section("date pictures");
    for (int i = 0; i < (int)(sizeof DATES / sizeof *DATES); i++) {
        call(1, 0x409, 0, &a, DATES[i]);
        call(1, 0x409, 0, &b, DATES[i]);
    }
    section("times");
    for (int i = 0; i < (int)(sizeof TIME_FLAGS / sizeof *TIME_FLAGS); i++) {
        call(0, 0x409, TIME_FLAGS[i], &a, 0);
        call(0, 0x409, TIME_FLAGS[i], &b, 0);
        call(0, 0x409, TIME_FLAGS[i], &a, L"tt h:mm:ss");
        call(0, 0x409, TIME_FLAGS[i], &a, L"H-m-s t");
        call(0, 0x409, TIME_FLAGS[i], &a, L"hh:mm:ss tt");
        call(0, 0x409, TIME_FLAGS[i], &a, L"h 'x' mm 'y' ss 'z' tt 'w'");
        call(0, 0x409, TIME_FLAGS[i], &a, L"[tt] (ss) {mm} h");
        call(0, 0x409, TIME_FLAGS[i], &a, L"ss:mm:hh");
        call(0, 0x409, TIME_FLAGS[i], &a, L"'a'tt'b'");
        call(0, 0x409, TIME_FLAGS[i], &a, L"mm");
        call(0, 0x409, TIME_FLAGS[i], &a, L"hmmsstt");
        call(0, 0x409, TIME_FLAGS[i], &a, L"h:mm:ss.tt");
        call(0, 0x409, TIME_FLAGS[i], &a, L"h : mm : ss tt");
    }
    {
        static const DWORD FLAGS[] = {0x10, 0x20, 0x100, LOCALE_NOUSEROVERRIDE, LOCALE_USE_CP_ACP, 0x20000000, 0x10000000};
        for (int i = 0; i < 7; i++) {
            call(0, 0x409, FLAGS[i], &a, 0);
            call(0, 0x409, FLAGS[i], &a, L"H");
        }
    }
    section("time pictures");
    for (int i = 0; i < (int)(sizeof TIMES / sizeof *TIMES); i++) {
        call(0, 0x409, 0, &a, TIMES[i]);
        call(0, 0x409, 0, &b, TIMES[i]);
    }
    for (int h = 0; h < 25; h++) {
        SYSTEMTIME t = at(2026, 12, 2, 29, h, 59, 59, 999);
        call(0, 0x409, 0, &t, L"h hh H HH t tt");
    }
    section("times that are none");
    {
        static const int BAD[][8] = {
            {1601, 1, 1, 1, 0, 0, 0, 0}, {1600, 12, 0, 31, 0, 0, 0, 0}, {1600, 1, 0, 1, 0, 0, 0, 0}, {1, 1, 1, 1, 0, 0, 0, 0}, {0, 1, 1, 1, 0, 0, 0, 0}, {9999, 12, 5, 31, 0, 0, 0, 0}, {10000, 1, 6, 1, 0, 0, 0, 0}, {30827, 12, 5, 31, 0, 0, 0, 0}, {30828, 1, 6, 1, 0, 0, 0, 0},
            {2026, 0, 0, 1, 0, 0, 0, 0}, {2026, 13, 0, 1, 0, 0, 0, 0}, {2026, 2, 0, 29, 0, 0, 0, 0}, {2024, 2, 4, 29, 0, 0, 0, 0}, {2026, 4, 0, 31, 0, 0, 0, 0}, {2026, 12, 0, 0, 0, 0, 0, 0}, {2026, 12, 0, 32, 0, 0, 0, 0},
            {2026, 12, 5, 29, 0, 0, 0, 0}, {2026, 12, 7, 29, 0, 0, 0, 0}, {2026, 12, 99, 29, 0, 0, 0, 0}, {2026, 12, 2, 29, 24, 0, 0, 0}, {2026, 12, 2, 29, 23, 60, 0, 0}, {2026, 12, 2, 29, 23, 0, 60, 0}, {2026, 12, 2, 29, 23, 0, 0, 1000}, {0, 0, 0, 0, 0, 0, 0, 0}, {0, 0, 0, 0, 23, 59, 59, 999},
        };
        for (int i = 0; i < (int)(sizeof BAD / sizeof *BAD); i++) {
            const int *v = BAD[i];
            SYSTEMTIME t = at(v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]);
            call(1, 0x409, 0, &t, 0);
            call(1, 0x409, 0, &t, L"dddd d MMMM yyyy");
            call(0, 0x409, 0, &t, 0);
        }
    }
    section("locales");
    {
        static const LCID LCIDS[] = {0, 0x400, 0x800, 0xC00, 0x1000, 0x1400, 0x7F, 9, 0x12345, 0xFFFF};
        for (int i = 0; i < 10; i++) {
            call(1, LCIDS[i], 0, &a, 0);
            call(0, LCIDS[i], 0, &a, 0);
        }
        for (int i = 0; i < (int)(sizeof OTHERS / sizeof *OTHERS); i++) {
            LCID l = OTHERS[i];
            call(1, l, 0, &a, 0);
            call(1, l, DATE_LONGDATE, &a, 0);
            call(1, l, DATE_YEARMONTH, &a, 0);
            call(1, l, 0x40, &a, 0);
            call(1, l, 0, &a, L"d MMMM yyyy");
            call(1, l, 0, &a, L"MMMM yyyy");
            call(1, l, 0, &a, L"MMMM");
            call(1, l, 0, &a, L"MMMM d");
            call(1, l, 0, &a, L"d 'x' MMMM");
            call(1, l, 0, &a, L"ddd dddd MMM gg yy");
            call(0, l, 0, &a, 0);
            call(0, l, TIME_NOSECONDS, &a, 0);
            call(0, l, TIME_NOTIMEMARKER, &a, 0);
            call(0, l, TIME_FORCE24HOURFORMAT, &a, 0);
            call(0, l, 0, &a, L"h:mm t tt");
        }
        info(0x409);
        info(0x7F);
    }
    section("buffer: function size: return error, the first 12 units after (0x7e: not written)");
    for (int date = 0; date < 2; date++) {
        static const int SIZES[] = {0, 1, 5, 9, 10, 11, 12, 100, -1};
        for (int i = 0; i < 9; i++) {
            for (int wide = 0; wide < 2; wide++) {
                wchar_t w[32];
                char n[32];
                int r;
                for (int k = 0; k < 32; k++) w[k] = n[k] = 0x7E;
                SetLastError(0);
                if (wide) r = date ? GetDateFormatW(0x409, 0, &a, 0, w, SIZES[i]) : GetTimeFormatW(0x409, 0, &a, 0, w, SIZES[i]);
                else r = date ? GetDateFormatA(0x409, 0, &a, 0, n, SIZES[i]) : GetTimeFormatA(0x409, 0, &a, 0, n, SIZES[i]);
                printf("%s%c %d: %d %lu", date ? "date" : "time", wide ? 'W' : 'A', SIZES[i], r, r ? 0 : GetLastError());
                for (int k = 0; k < 12; k++) printf(" %x", wide ? w[k] : (unsigned char)n[k]);
                printf("\n");
            }
        }
        for (int size = 0; size < 11; size += 10) {
            int r;
            SetLastError(0);
            r = date ? GetDateFormatW(0x409, 0, &a, 0, 0, size) : GetTimeFormatW(0x409, 0, &a, 0, 0, size);
            printf("%sW no buffer %d: %d %lu\n", date ? "date" : "time", size, r, r ? 0 : GetLastError());
            SetLastError(0);
            r = date ? GetDateFormatA(0x409, 0, &a, 0, 0, size) : GetTimeFormatA(0x409, 0, &a, 0, 0, size);
            printf("%sA no buffer %d: %d %lu\n", date ? "date" : "time", size, r, r ? 0 : GetLastError());
        }
    }
    section("narrow: the A functions' text, bytes");
    {
        static const struct { LCID lcid; DWORD flags; const char *picture; } CALLS[] = {
            {0x409, 0, 0}, {0x409, DATE_LONGDATE, 0}, {0x409, 0, "'\xe9' d"}, {0x415, 0, "d MMMM '\xb3'"}, {0x415, 0, "dddd"}, {0x415, LOCALE_USE_CP_ACP, "dddd"}, {0x411, 0, "dddd"}, {0x411, LOCALE_USE_CP_ACP, "dddd"}, {0x409, 0, ""},
        };
        for (int i = 0; i < 9; i++) {
            char out[128];
            int r;
            memset(out, 0, sizeof out);
            SetLastError(0);
            r = GetDateFormatA(CALLS[i].lcid, CALLS[i].flags, &a, CALLS[i].picture, out, 128);
            printf("%lx %lx %d: %d %lu", (unsigned long)CALLS[i].lcid, (unsigned long)CALLS[i].flags, i, r, r ? 0 : GetLastError());
            for (int k = 0; k + 1 < r; k++) printf(" %02x", (unsigned char)out[k]);
            printf("\n");
        }
    }
    section("ex: name flags calendar: return error text, date then time");
    {
        static const wchar_t *NAMES[] = {0, L"", L"en-US", L"en-us", L"pl-PL", L"en", L"xx-YY", L"english", L"!x-sys-default-locale", L"de-DE_phoneb"};
        for (int i = 0; i < 10; i++) {
            wchar_t out[128] = L"";
            int r;
            SetLastError(0);
            r = GetDateFormatEx(NAMES[i], 0, &a, 0, out, 128, 0);
            printf("%ls: %d %lu [", NAMES[i] ? NAMES[i] : L"null", r, r ? 0 : GetLastError());
            put(out);
            out[0] = 0;
            SetLastError(0);
            r = GetTimeFormatEx(NAMES[i], 0, &a, 0, out, 128);
            printf("] %d %lu [", r, r ? 0 : GetLastError());
            put(out);
            printf("]\n");
        }
        {
            wchar_t out[128] = L"";
            int r;
            SetLastError(0);
            r = GetDateFormatEx(L"en-US", 0, &a, 0, out, 128, L"gregorian");
            printf("calendar given: %d %lu\n", r, r ? 0 : GetLastError());
            SetLastError(0);
            r = GetDateFormatEx(L"en-US", 0, &a, 0, out, 128, L"");
            printf("calendar empty: %d %lu\n", r, r ? 0 : GetLastError());
            SetLastError(0);
            r = GetDateFormatEx(L"en-US", LOCALE_USE_CP_ACP, &a, 0, out, 128, 0);
            printf("cp acp: %d %lu\n", r, r ? 0 : GetLastError());
        }
    }
    section("now: no time given: the local date and time, and the last error left");
    {
        wchar_t given[128], none[128];
        SYSTEMTIME t;
        int same = 0;
        for (int i = 0; i < 3 && !same; i++) {
            GetLocalTime(&t);
            GetTimeFormatW(0x409, 0, 0, L"HH:mm:ss", none, 128);
            GetTimeFormatW(0x409, 0, &t, L"HH:mm:ss", given, 128);
            same = !wcscmp(none, given);
        }
        printf("time the same %d\n", same);
        GetDateFormatW(0x409, 0, 0, L"yyyyMMdd", none, 128);
        GetDateFormatW(0x409, 0, &t, L"yyyyMMdd", given, 128);
        printf("date the same %d\n", !wcscmp(none, given));
        SetLastError(0x1234);
        GetDateFormatW(0x409, 0, &a, 0, none, 128);
        printf("last error after success %lx\n", GetLastError());
    }
    fflush(stdout);
    return 0;
}
