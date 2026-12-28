/* What SHLWAPI's and SHELL32's functions of #2264 and #2477 answer: the URL
 * functions ParseURL, UrlApplyScheme, UrlCompare, UrlFixupW, UrlGetLocation,
 * UrlHash, HashData, UrlIsNoHistory and UrlIsOpaque; SHCreateStreamOnFile's
 * family; PathMakePretty, PathSearchAndQualify, PathUndecorate,
 * StrFromTimeInterval, SHQueryValueEx; SHPathPrepareForWrite,
 * SHGetFolderPathAndSubDir, SHGetKnownFolderIDList, SHBindToObject,
 * ReadCabinetState; and SHBrowseForFolder with a callback.
 *
 *   cl /nologo /W3 shl2264.c shlwapi.lib shell32.lib user32.lib ole32.lib advapi32.lib uuid.lib
 *
 * One line a case: `NAME INPUT | RESULT`; ` A:RESULT` follows where the A
 * function answers otherwise. In a text \uXXXX is one unit (or byte).
 *
 * What it makes, and removes again: the folder C:\r64 and the key
 * HKEY_CURRENT_USER\Software\r64.
 */
#define _CRT_SECURE_NO_WARNINGS
#define UNICODE
#define COBJMACROS
#include <windows.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <objbase.h>
#include <stdio.h>
#include <string.h>

#define COUNT(table) (int)(sizeof table / sizeof *table)
/* (shlwapi.h has functions of these names.) */
#undef IStream_Read
#undef IStream_Write
#define IStream_Read(s, to, n, got) (s)->lpVtbl->Read(s, to, n, got)
#define IStream_Write(s, from, n, got) (s)->lpVtbl->Write(s, from, n, got)
/* A call that may fault. */
#define GUARD(what, call) __try { call; } __except (EXCEPTION_EXECUTE_HANDLER) { printf("%s | faults\n", what); }
#define WORK L"C:\\r64"

static char w_text[20000], a_text[20000];

static char *put(char *to, unsigned unit)
{
    if (unit < 0x20 || unit > 0x7E || unit == '"' || unit == '|')
        return to + sprintf(to, "\\u%04X", unit);
    *to++ = (char)unit;
    *to = 0;
    return to;
}

static char *quote_w(char *to, const WCHAR *text)
{
    if (!text) return to + sprintf(to, "NULL");
    *to++ = '"';
    while (*text) to = put(to, *text++);
    strcpy(to, "\"");
    return to + 1;
}

static char *quote_a(char *to, const char *text)
{
    if (!text) return to + sprintf(to, "NULL");
    *to++ = '"';
    while (*text) to = put(to, (unsigned char)*text++);
    strcpy(to, "\"");
    return to + 1;
}

/* `text` in the code page (NULL stays NULL). */
static const char *ansi(const WCHAR *text)
{
    static char pool[8][4000];
    static int next;
    char *to = pool[next++ & 7];
    if (!text) return NULL;
    WideCharToMultiByte(CP_ACP, 0, text, -1, to, 4000, NULL, NULL);
    return to;
}

static void show(const char *name, const WCHAR *input, const char *more)
{
    char text[8000];
    quote_w(text, input);
    printf("%s %s%s | %s", name, text, more, w_text);
    if (strcmp(w_text, a_text)) printf(" A:%s", a_text);
    printf("\n");
}

/* ---- URLs ---- */

static const WCHAR *urls[] = {
    L"http://a/b", L"HTTP://A/B/", L"http:", L"http:a", L"https://a.b/c?d#e", L"http://a/b#e?d", L"http://a#", L"http://a/#x/y#z",
    L"ftp://a/b", L"gopher://a", L"mailto:a@b?c#d", L"MAILTO:", L"news:a.b", L"nntp://a/b", L"telnet:a", L"wais://a", L"file:///C:/a b.txt#x",
    L"file:///C:/a.htm#x", L"file://server/a#x", L"file:C:\\a", L"mk:@MSITStore:a.chm::/b.htm#c", L"https:", L"shell:a#b", L"snews:a", L"local:a", L"javascript:a('#b')", L"vbscript:x",
    L"about:blank", L"about:a#b", L"res://a.dll/b#c", L"ms-shellrooted:a", L"ms-shellidlist:a", L"ms-help://a", L"knownfolder:a", L"data:a,b#c", L"foo:bar#x", L"foo://a/b#x", L"foo+a-b.c:x",
    L"foo_a:x", L"f:x", L"C:\\a", L"C:/a#b", L"\\\\server\\a", L"/a#b", L"a", L"a:b", L"ab:", L"ab:c", L":a", L"", L"#", L"#a", L"?a#b", L" http://a", L"\thttp://a#b", L"http ://a", L"1a:b", L"12:b", L"a1:80",
    L"localhost:80", L"www.a.com", L"www.a.com/b#c", L"\x00E9t:x", L"http://\x00E9/\x0141#\x00E9", L"url:http://a#b", L"URL:foo", L"ab%20:c", L"hcp://a", L"res:a", L"microsoft-edge:a", L"knownfolder:{x}#y", L"search-ms:a", L"javascript:", L"outlook:a", L"history:a", L"x-a:b",
    L"file:///a/b", L"file:////s/a", L"file:/a", L"file:/C:/a", L"file://C:/a", L"file://C:\\a", L"file:\\\\s\\a", L"file:///", L"file://", L"file:", L"file:\\\\\\C:\\a", L"file://localhost/a", L"file:///C|/a", L"search:a", L"*:a", L"ms-shell:a", L"mk:a#b",
    L"file:///C:/a.htm?q#x", L"file:///C:/a.txt?q#x", L"file:///C:/a.txt?b.htm#x", L"file:///C:/a.htm#x?q", L"http://a?b#c#d",
};

static void parse_url(void)
{
    int i;
    for (i = 0; i < COUNT(urls); i++) {
        PARSEDURLW w = { sizeof w };
        PARSEDURLA a = { sizeof a };
        const char *url = ansi(urls[i]);
        HRESULT hr = ParseURLW(urls[i], &w);
        if (hr == S_OK) sprintf(w_text, "0 %d,%u %d,%u %u", (int)(w.pszProtocol - urls[i]), w.cchProtocol, (int)(w.pszSuffix - urls[i]), w.cchSuffix, w.nScheme);
        else sprintf(w_text, "%08lX %p,%u %p,%u %u", hr, (void *)w.pszProtocol, w.cchProtocol, (void *)w.pszSuffix, w.cchSuffix, w.nScheme);
        hr = ParseURLA(url, &a);
        if (hr == S_OK) sprintf(a_text, "0 %d,%u %d,%u %u", (int)(a.pszProtocol - url), a.cchProtocol, (int)(a.pszSuffix - url), a.cchSuffix, a.nScheme);
        else sprintf(a_text, "%08lX %p,%u %p,%u %u", hr, (void *)a.pszProtocol, a.cchProtocol, (void *)a.pszSuffix, a.cchSuffix, a.nScheme);
        show("parse", urls[i], "");
    }
    for (i = 0; i < 4; i++) {
        PARSEDURLW w = { i == 0 ? 0 : i == 1 ? sizeof w - 4 : i == 2 ? sizeof w + 4 : sizeof w };
        PARSEDURLA a = { w.cbSize };
        w_text[0] = a_text[0] = 0;
        GUARD("parse", sprintf(w_text, "%08lX", ParseURLW(i == 3 ? NULL : L"http://a", &w)));
        GUARD("parse A", sprintf(a_text, "%08lX", ParseURLA(i == 3 ? NULL : "http://a", &a)));
        show(i == 0 ? "parse-size0" : i == 1 ? "parse-size-4" : i == 2 ? "parse-size+4" : "parse-null", L"", "");
    }
    w_text[0] = a_text[0] = 0;
    GUARD("parse", sprintf(w_text, "%08lX", ParseURLW(L"http://a", NULL)));
    GUARD("parse A", sprintf(a_text, "%08lX", ParseURLA("http://a", NULL)));
    show("parse-nowhere", L"", "");
}

static void about_url(void)
{
    int i;
    GUARD("location NULL", printf("location NULL | %p\n", (void *)UrlGetLocationW(NULL)));
    GUARD("location NULL A", printf("location NULL A | %p\n", (void *)UrlGetLocationA(NULL)));
    GUARD("opaque NULL", printf("opaque NULL | %d\n", UrlIsOpaqueW(NULL)));
    GUARD("opaque NULL A", printf("opaque NULL A | %d\n", UrlIsOpaqueA(NULL)));
    GUARD("nohistory NULL", printf("nohistory NULL | %d\n", UrlIsNoHistoryW(NULL)));
    GUARD("nohistory NULL A", printf("nohistory NULL A | %d\n", UrlIsNoHistoryA(NULL)));
    for (i = 0; i < COUNT(urls); i++) {
        const WCHAR *url = urls[i];
        const char *narrow = ansi(url);
        LPCWSTR at = UrlGetLocationW(url);
        LPCSTR at_a = UrlGetLocationA(narrow);
        sprintf(w_text, "%d opaque %d nohistory %d", at ? (int)(at - url) : -1, UrlIsOpaqueW(url), UrlIsNoHistoryW(url));
        sprintf(a_text, "%d opaque %d nohistory %d", at_a ? (int)(at_a - narrow) : -1, UrlIsOpaqueA(narrow), UrlIsNoHistoryA(narrow));
        show("location", url, "");
    }
}

static int sign(int value) { return value < 0 ? -1 : value > 0; }

static void compare(void)
{
    static const WCHAR *pairs[][2] = {
        { L"http://a/b", L"http://a/b" }, { L"http://a/b", L"http://a/B" }, { L"http://a/b", L"HTTP://A/b" }, { L"http://a/b/", L"http://a/b" }, { L"http://a/b", L"http://a/b/" },
        { L"http://a", L"http://a/" }, { L"http://a/b//", L"http://a/b" }, { L"http://a/b/?q", L"http://a/b?q" }, { L"http://a/b?q/", L"http://a/b?q" }, { L"http://a/%62", L"http://a/b" }, { L"http://a/b%20c", L"http://a/b c" },
        { L"http://a/./b", L"http://a/b" }, { L"http://a/c/../b", L"http://a/b" }, { L"http://a:80/b", L"http://a/b" }, { L"http://a\\b", L"http://a/b" }, { L"file:///C:/a", L"C:\\a" }, { L"file:///C:/a%20b", L"C:\\a b" }, { L"C:\\a\\", L"C:\\a" },
        { L"file://C:/A", L"file:///c:/a" }, { L"a", L"b" }, { L"b", L"a" }, { L"a", L"A" }, { L"a/", L"a" }, { L"a\\", L"a" }, { L"", L"" }, { L"", L"/" }, { L"a", L"" }, { L"foo:a/", L"foo:a" }, { L"foo://a/b/", L"foo://a/b" }, { L" http://a/b ", L"http://a/b" },
        { L"http://a/b//", L"http://a/b/" }, { L"a%20", L"a " }, { L"a%2F", L"a" }, { L"a%00b", L"a" }, { L"a%00b", L"a%00c" }, { L"a%2", L"a%2" }, { L"a%C3%A9", L"a\x00C3\x00A9" }, { L"a b", L"a+b" }, { L"\x00E9", L"e" }, { L"a?b%2Fc", L"a?b/c" },
        { L"mailto:a/", L"mailto:a" }, { L"http://a/b#", L"http://a/b" }, { L"http://a/b#c", L"http://a/b" }, { L"http://a/\x00E9", L"http://a/%E9" }, { L"http://a/-b", L"http://a/ab" }, { L"http://a/_", L"http://a/B" }, { L"http://a/ab", L"http://a/a-c" }, { L"about:blank", L"about:BLANK" }, { NULL, L"a" }, { L"a", NULL }, { NULL, NULL },
    };
    int i, slash;
    for (i = 0; i < COUNT(pairs); i++) {
        char other[200], *to = other;
        *to++ = ' ';
        quote_w(to, pairs[i][1]);
        if (!pairs[i][0] || !pairs[i][1]) {
            __try { sprintf(w_text, "%d", UrlCompareW(pairs[i][0], pairs[i][1], FALSE)); } __except (EXCEPTION_EXECUTE_HANDLER) { strcpy(w_text, "faults"); }
            __try { sprintf(a_text, "%d", UrlCompareA(ansi(pairs[i][0]), ansi(pairs[i][1]), FALSE)); } __except (EXCEPTION_EXECUTE_HANDLER) { strcpy(a_text, "faults"); }
        } else {
            char *w = w_text, *a = a_text;
            for (slash = 0; slash < 2; slash++) {
                w += sprintf(w, "%d ", sign(UrlCompareW(pairs[i][0], pairs[i][1], slash)));
                a += sprintf(a, "%d ", sign(UrlCompareA(ansi(pairs[i][0]), ansi(pairs[i][1]), slash)));
            }
        }
        show("compare", pairs[i][0], other);
    }
}

static void apply_one(const WCHAR *url, DWORD flags, DWORD room, int missing)
{
    static WCHAR out[4000];
    static char out_a[4000];
    char more[60];
    DWORD n = room, m = room;
    HRESULT hr;
    char *to;
    wcscpy(out, L"kept");
    strcpy(out_a, "kept");
    hr = UrlApplySchemeW(missing == 1 ? NULL : url, missing == 2 ? NULL : out, missing == 3 ? NULL : &n, flags);
    to = quote_w(w_text + sprintf(w_text, "%lX ", hr), out);
    sprintf(to, " %lu", n);
    hr = UrlApplySchemeA(missing == 1 ? NULL : ansi(url), missing == 2 ? NULL : out_a, missing == 3 ? NULL : &m, flags);
    to = quote_a(a_text + sprintf(a_text, "%lX ", hr), out_a);
    sprintf(to, " %lu", m);
    sprintf(more, " %lX%s%.0d%s%.0d", flags, room == 3000 ? "" : " room ", room == 3000 ? 0 : (int)room, missing ? " without " : "", missing);
    if (room == 0) strcat(more, "0");
    show("apply", url, more);
}

static void values(HKEY root, const WCHAR *path)
{
    HKEY key;
    DWORD i;
    if (RegOpenKeyExW(root, path, 0, KEY_READ, &key)) return;
    for (i = 0; ; i++) {
        WCHAR name[200], data[400] = { 0 };
        DWORD size = sizeof data - 2, length = 200, type;
        if (RegEnumValueW(key, i, name, &length, NULL, &type, (BYTE *)data, &size)) break;
        quote_w(w_text, data);
        strcpy(a_text, w_text);
        show("prefix", name, "");
    }
    RegCloseKey(key);
}

static void apply(void)
{
    static const WCHAR *texts[] = {
        L"http://a", L"www.a.com", L"WWW.a.com", L"www", L"www.", L"ftp.a.com", L"ftp", L"ftp.", L"gopher.a", L"home.a", L"mosaic.a", L"a.com", L"a", L"a b", L"", L" ", L" www.a", L"/a", L"//a/b", L"\\a", L"\\\\a\\b", L"C:\\a", L"C:", L"C:a", L"c|/a", L"D:\\a b#c", L"1:\\a", L"a:b", L"a:80", L"localhost:80", L"ab:c", L"mailto:a", L"a@b", L"file:///C:/a", L"C:\\\x00E9 %", L"wwwa", L"www2.a.com", L"a.htm", L"..\\a", L"./a", L"?a", L"#a", L"foo://a", L"1.2.3.4", L"ftpa", L"nntp.a", L"news.a", L"telnet.a", L"https.a", L"www/a", L"[::1]",
    };
    static const DWORD flags[] = { 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15 };
    int i, j;
    values(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\URL\\DefaultPrefix");
    values(HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\URL\\Prefixes");
    for (i = 0; i < COUNT(texts); i++)
        for (j = 0; j < COUNT(flags); j++) apply_one(texts[i], flags[j], 3000, 0);
    for (i = 0; i < 20; i += i < 14 ? 13 : 1) apply_one(L"www.a.com", 2, i, 0);
    for (i = 1; i < 4; i++) apply_one(L"www.a.com", 2, 3000, i);
    apply_one(L"http://a", 2, 3, 0);
    apply_one(L"C:\\a", 4, 3, 0);
    apply_one(L"", 1, 1, 0);
}

static void fixup(void)
{
    typedef HRESULT (WINAPI *FIXUP)(PCWSTR, PWSTR, UINT);
    static const WCHAR *texts[] = {
        L"http:/a", L"http:a", L"http://a", L"http:\\\\a", L"http;//a", L"http//a", L"ttp://a", L"htp://a", L"htpp://a", L"http:///a", L"hhttp://a", L"https:/a", L"hpttp://a", L"htttp://a", L"ftp:/a", L"fttp://a", L"ftp//a", L"file:/C:/a", L"file:C:\\a", L"file//C:/a", L"fiel:///C:/a",
        L"mailto:a", L"mialto:a@b", L"www.a.com", L"a", L"", L"C:\\a", L"C:/a", L"\\\\a\\b", L"HTTP:/a", L"Htp://A", L" http:/a", L"http:/a b", L"foo:/a", L"foo://a", L"gopher:/a", L"news:/a", L"http:/", L"http:", L"http", L"http/", L"javascript:/a", L"about:/a", L"res:/a", L"htps://a", L"httpss://a", L"http:////a", L"://a", L"//a",
        L"h://a", L"ht://a", L"p://a", L"tp://a", L"xttp://a", L"httpx://a", L"mailt:a", L"abouty:a", L"tfp://a",
        /* Schemes of their own, which are no misspelt ones to a reader. */
        L"sftp://a", L"ftps://a", L"tftp://a", L"ws://a", L"wss://a", L"ssh://a", L"irc://a", L"ircs://a", L"git://a", L"svn://a", L"smb://a", L"nfs://a", L"dav://a", L"data:a", L"blob:a", L"urn:a", L"tel:a", L"sms:a", L"sip:a", L"sips:a", L"geo:a", L"steam://a", L"skype:a", L"slack://a", L"zoommtg://a", L"magnet:?a", L"ldap://a", L"ldaps://a", L"imap://a", L"pop://a", L"rtsp://a", L"rtmp://a", L"mms://a", L"udp://a", L"tcp://a", L"spotify:a", L"chrome://a", L"edge://a", L"view-source:a", L"feed:a", L"jar:a", L"moz-extension://a", L"microsoft-edge:a", L"ms-settings:a", L"search-ms:a", L"outlook:a", L"onenote:a", L"callto:a", L"ed2k://a", L"nntps://a", L"xmpp:a", L"webcal://a", L"vnc://a", L"rdp://a", L"file2://a", L"mk2:a", L"cid:a", L"mid:a", L"hcp://a", L"its:a",
        /* Misspelt ones. */
        L"htt://a", L"httt://a", L"http1://a", L"thtp://a", L"htttps://a", L"httos://a", L"hhttps://a", L"https1://a", L"httsp://a", L"hpts://a", L"httpps://a", L"httpa://a", L"http.://a", L"ihttp://a", L"shttp://a", L"http-://a", L"http_://a", L"hppt://a", L"hhtp://a", L"nttp://a", L"yttp://a", L"httl://a", L"hrrp://a", L"abcd://a", L"hxxp://a", L"hxxps://a", L"hxtp://a",
        L"ft://a", L"fp://a", L"fpt://a", L"ftpp://a", L"ftp1://a", L"gtp://a", L"ftb://a", L"xxftp://a", L"fil:///a", L"fle:///a", L"filee:///a", L"files:///a", L"ffile:///a", L"flie:///a", L"fiile:///a", L"ile:///a",
        L"mailtoo:a", L"maito:a", L"malto:a", L"mail:a", L"amilto:a", L"mailot:a", L"mmailto:a", L"nes:a", L"newss:a", L"new:a", L"nntpp://a", L"ntp://a", L"telne://a", L"tlenet://a", L"goper://a", L"wai://a", L"abot:a", L"bout:a", L"javascrpt:a", L"javscript:a", L"jscript:a", L"vbscrpt:a", L"re://a", L"shel:a", L"loca:a", L"snew:a", L"ress://a", L"mkk:a",
        L"http;a", L"http;/a", L"http;:a", L"http::a", L"http:;a", L"http:\\a", L"http:\\/a", L"http:/\\a", L"http:\\\\\\a", L"http//:a", L"http/a:b", L"http a:b", L"http:// a", L"http:?a", L"file:/a", L"file:a", L"file:\\\\a\\b", L"fiel:a", L"fiel:\\\\a\\b", L"ftp;a", L"mailto;a", L"C;a", L"foo;a", L"htttp:/a", L"htttp:a", L"mialto:/a", L"HTTPS;//A",
    };
    FIXUP f = (FIXUP)GetProcAddress(GetModuleHandleW(L"shlwapi.dll"), "UrlFixupW");
    int i;
    if (!f) { printf("fixup | missing\n"); return; }
    for (i = 0; i < COUNT(texts); i++) {
        WCHAR out[400] = L"kept";
        HRESULT hr = f(texts[i], out, 400);
        quote_w(w_text + sprintf(w_text, "%lX ", hr), out);
        strcpy(a_text, w_text);
        show("fixup", texts[i], "");
    }
    for (i = 0; i < 12; i++) {
        WCHAR out[400] = L"kept";
        HRESULT hr = f(L"http:/a", out, i);
        quote_w(w_text + sprintf(w_text, "%lX ", hr), out);
        strcpy(a_text, w_text);
        sprintf(w_text + strlen(w_text), " room %d", i);
        strcpy(a_text, w_text);
        show("fixup", L"http:/a", "");
    }
    __try { printf("fixup-null | %lX", f(NULL, NULL, 0)); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("fixup-null | faults"); }
    printf("\n");
}

static void hex(char *to, const BYTE *bytes, int n)
{
    *to = 0;
    while (n--) to += sprintf(to, "%02X", *bytes++);
}

static void hashes(void)
{
    static const WCHAR *texts[] = { L"", L"a", L"ab", L"http://a/b", L"HTTP://A/B", L"http://a/\x00E9", L"\x0141" };
    BYTE data[256], out[300];
    int i, j;
    printf("hash-table |");
    for (i = 0; i < 256; i++) {
        data[0] = (BYTE)i;
        HashData(data, 1, out, 1);
        printf(" %02X", out[0]);
    }
    printf("\n");
    for (i = 0; i < 256; i++) data[i] = (BYTE)(i * 7 + 3);
    for (i = 0; i <= 5; i++) {
        static const int sizes[] = { 1, 2, 3, 16, 260 };
        for (j = 0; j < 5; j++) {
            HRESULT hr;
            memset(out, 0xEE, sizeof out);
            hr = HashData(data, i == 5 ? 200 : i, out, sizes[j]);
            hex(w_text, out, sizes[j]);
            printf("hash %d to %d | %lX %s\n", i == 5 ? 200 : i, sizes[j], hr, w_text);
        }
    }
    GUARD("hash-null", printf("hash-null | %lX %lX\n", HashData(NULL, 1, out, 1), HashData(data, 1, NULL, 1)));
    printf("hash-none | %lX\n", HashData(data, 1, out, 0));
    for (i = 0; i < COUNT(texts); i++) {
        BYTE w[8], a[8];
        HRESULT hw = UrlHashW(texts[i], w, 8), ha = UrlHashA(ansi(texts[i]), a, 8);
        hex(w_text + sprintf(w_text, "%lX ", hw), w, 8);
        hex(a_text + sprintf(a_text, "%lX ", ha), a, 8);
        show("urlhash", texts[i], "");
    }
    GUARD("urlhash-null", printf("urlhash-null | %lX %lX\n", UrlHashW(NULL, out, 1), UrlHashW(L"a", NULL, 1)));
    GUARD("urlhash-null A", printf("urlhash-null A | %lX %lX\n", UrlHashA(NULL, out, 1), UrlHashA("a", NULL, 1)));
}

/* ---- streams on files ---- */

#define FILE_1 WORK L"\\f.bin"

static void make_file(const WCHAR *path, const char *bytes)
{
    DWORD wrote;
    HANDLE f = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    WriteFile(f, bytes, (DWORD)strlen(bytes), &wrote, NULL);
    CloseHandle(f);
}

/* Its size now, -1 when it is not there. */
static int size_of(const WCHAR *path)
{
    WIN32_FILE_ATTRIBUTE_DATA d;
    return GetFileAttributesExW(path, GetFileExInfoStandard, &d) ? (int)d.nFileSizeLow : -1;
}

static DWORD try_open(DWORD access, DWORD share)
{
    HANDLE f = CreateFileW(FILE_1, access, share, NULL, OPEN_EXISTING, 0, NULL);
    DWORD error = f == INVALID_HANDLE_VALUE ? GetLastError() : 0;
    if (!error) CloseHandle(f);
    return error;
}

static void a_stream(DWORD mode, int exists, int how, DWORD attributes, BOOL create)
{
    IStream *s = (IStream *)(INT_PTR)0x55;
    HRESULT hr;
    char *to = w_text;
    DeleteFileW(FILE_1);
    if (exists) make_file(FILE_1, "0123456789");
    if (how == 0) hr = SHCreateStreamOnFileW(FILE_1, mode, &s);
    else if (how == 1) hr = SHCreateStreamOnFileA("C:\\r64\\f.bin", mode, &s);
    else hr = SHCreateStreamOnFileEx(FILE_1, mode, attributes, create, NULL, &s);
    to += sprintf(to, "%lX", hr);
    if (hr == S_OK) {
        STATSTG st;
        BYTE bytes[8];
        ULONG n = 99;
        HRESULT h;
        to += sprintf(to, " size %d", size_of(FILE_1));
        memset(&st, 0xEE, sizeof st);
        h = IStream_Stat(s, &st, STATFLAG_DEFAULT);
        to += sprintf(to, " stat %lX type %lu size %d mode %lX locks %lX bits %lX", h, st.type, (int)st.cbSize.QuadPart, st.grfMode, st.grfLocksSupported, st.grfStateBits);
        h = IStream_Read(s, bytes, 3, &n);
        to += sprintf(to, " read %lX %lu", h, n);
        n = 99;
        h = IStream_Write(s, "xy", 2, &n);
        to += sprintf(to, " write %lX %lu size %d", h, n, size_of(FILE_1));
        to += sprintf(to, " others %lu %lu %lu %lu", try_open(GENERIC_READ, 7), try_open(GENERIC_WRITE, 7), try_open(GENERIC_READ, 1), try_open(GENERIC_READ | GENERIC_WRITE, 0));
        to += sprintf(to, " release %lu", IStream_Release(s));
    } else to += sprintf(to, " out %p", (void *)s);
    to += sprintf(to, " then %d", size_of(FILE_1));
    if (how == 2) to += sprintf(to, " attributes %lX", GetFileAttributesW(FILE_1));
    SetFileAttributesW(FILE_1, FILE_ATTRIBUTE_NORMAL);
    printf("stream%s mode %lX%s", how == 0 ? "W" : how == 1 ? "A" : "Ex", mode, exists ? " there" : " missing");
    if (how == 2) printf(" attributes %lX create %d", attributes, create);
    printf(" | %s\n", w_text);
}

static void at(const char *what, HRESULT hr, IStream *s)
{
    LARGE_INTEGER zero = { 0 };
    ULARGE_INTEGER pos = { 0 };
    IStream_Seek(s, zero, STREAM_SEEK_CUR, &pos);
    printf("on %s | %lX at %d size %d\n", what, hr, (int)pos.QuadPart, size_of(FILE_1));
}

static void on_stream(void)
{
    static const struct { const char *name; IID iid; } iids[] = {
        { "IUnknown", { 0, 0, 0, { 0xC0, 0, 0, 0, 0, 0, 0, 0x46 } } },
        { "ISequentialStream", { 0x0c733a30, 0x2a1c, 0x11ce, { 0xad, 0xe5, 0, 0xaa, 0, 0x44, 0x77, 0x3d } } },
        { "IStream", { 0xC, 0, 0, { 0xC0, 0, 0, 0, 0, 0, 0, 0x46 } } },
        { "IMarshal", { 3, 0, 0, { 0xC0, 0, 0, 0, 0, 0, 0, 0x46 } } },
        { "IPersistStream", { 0x109, 0, 0, { 0xC0, 0, 0, 0, 0, 0, 0, 0x46 } } },
        { "IObjectWithSite", { 0xFC4801A3, 0x2BA9, 0x11CF, { 0xA2, 0x29, 0, 0xAA, 0, 0x3D, 0x73, 0x52 } } },
    };
    IStream *s, *other;
    LARGE_INTEGER move;
    ULARGE_INTEGER pos, n, m;
    BYTE bytes[40];
    ULONG got;
    STATSTG st;
    HRESULT hr;
    int i;
    make_file(FILE_1, "0123456789");
    hr = SHCreateStreamOnFileW(FILE_1, STGM_READWRITE, &s);
    printf("on open | %lX\n", hr);
    if (hr) return;
    for (i = 0; i < COUNT(iids); i++) {
        void *out = (void *)(INT_PTR)0x55;
        hr = IStream_QueryInterface(s, &iids[i].iid, &out);
        printf("on query %s | %lX %s\n", iids[i].name, hr, out == s ? "itself" : out ? "another" : "NULL");
        if (hr == S_OK) IUnknown_Release((IUnknown *)out);
    }
    got = IStream_AddRef(s);
    printf("on addref | %lu %lu\n", got, IStream_Release(s));
#define SEEK(text, by, from) move.QuadPart = by; pos.QuadPart = 0x55; hr = IStream_Seek(s, move, from, &pos); printf("on seek %s gives %d | ", text, (int)pos.QuadPart); at("seek", hr, s)
    SEEK("4 set", 4, 0);
    SEEK("-1 cur", -1, 1);
    SEEK("-9 cur", -9, 1);
    SEEK("-1 set", -1, 0);
    SEEK("0 end", 0, 2);
    SEEK("5 end", 5, 2);
    got = 99; hr = IStream_Read(s, bytes, 3, &got); printf("on read past the end %lu | ", got); at("read", hr, s);
    got = 99; hr = IStream_Write(s, "z", 1, &got); printf("on write past the end %lu | ", got); at("write", hr, s);
    SEEK("0 of 3", 0, 3);
    SEEK("14 set", 14, 0);
    got = 99; hr = IStream_Read(s, bytes, 8, &got); printf("on read over the end %lu | ", got); at("read", hr, s);
    SEEK("0 set", 0, 0);
    got = 99; hr = IStream_Read(s, bytes, 0, &got); printf("on read none %lu | ", got); at("read", hr, s);
    hr = IStream_Read(s, bytes, 2, NULL); at("read without a count", hr, s);
    got = 99; hr = IStream_Write(s, "AB", 0, &got); printf("on write none %lu | ", got); at("write", hr, s);
    hr = IStream_Write(s, "AB", 2, NULL); at("write without a count", hr, s);
    n.QuadPart = 6; hr = IStream_SetSize(s, n); at("setsize 6", hr, s);
    n.QuadPart = 2; hr = IStream_SetSize(s, n); at("setsize 2", hr, s);
    n.QuadPart = 12; hr = IStream_SetSize(s, n); at("setsize 12", hr, s);
    hr = IStream_Commit(s, 0); at("commit", hr, s);
    hr = IStream_Revert(s); at("revert", hr, s);
    n.QuadPart = 0; m.QuadPart = 4;
    hr = IStream_LockRegion(s, n, m, LOCK_EXCLUSIVE); at("lock", hr, s);
    hr = IStream_UnlockRegion(s, n, m, LOCK_EXCLUSIVE); at("unlock", hr, s);
    other = (IStream *)(INT_PTR)0x55;
    hr = IStream_Clone(s, &other); printf("on clone %s | ", other ? other == (IStream *)(INT_PTR)0x55 ? "untouched" : "made" : "NULL"); at("clone", hr, s);
    memset(&st, 0xEE, sizeof st);
    hr = IStream_Stat(s, &st, STATFLAG_DEFAULT);
    quote_w(w_text, hr ? NULL : st.pwcsName);
    memset(bytes, 0, 16);
    printf("on stat | %lX name %s times %d %d %d clsid %d\n", hr, w_text, st.mtime.dwHighDateTime != 0, st.ctime.dwHighDateTime != 0, st.atime.dwHighDateTime != 0, !memcmp(&st.clsid, bytes, 16));
    hr = IStream_Stat(s, &st, STATFLAG_NONAME);
    printf("on stat noname | %lX %s\n", hr, st.pwcsName ? "a name" : "NULL");
    GUARD("on stat nowhere", printf("on stat nowhere | %lX\n", IStream_Stat(s, NULL, STATFLAG_NONAME)));
    /* CopyTo a stream in memory. */
    SEEK("8 set", 8, 0);
    other = SHCreateMemStream(NULL, 0);
    n.QuadPart = 99; m.QuadPart = 99; pos.QuadPart = 3;
    hr = IStream_CopyTo(s, other, pos, &n, &m); printf("on copyto 3 read %d wrote %d | ", (int)n.QuadPart, (int)m.QuadPart); at("copyto", hr, s);
    pos.QuadPart = 100;
    hr = IStream_CopyTo(s, other, pos, &n, &m); printf("on copyto 100 read %d wrote %d | ", (int)n.QuadPart, (int)m.QuadPart); at("copyto", hr, s);
    GUARD("on copyto nowhere", hr = IStream_CopyTo(s, NULL, pos, &n, &m); at("copyto nowhere", hr, s));
    IStream_Release(other);
    SEEK("0 set", 0, 0);
    got = 0; IStream_Read(s, bytes, 12, &got);
    hex(w_text, bytes, got);
    printf("on bytes | %s\n", w_text);
    printf("on release | %lu\n", IStream_Release(s));
}

/* When what is written reaches the file: a stream just made, in direct mode
 * and in STGM_TRANSACTED (SHCreateStreamOnFileEx). */
static void buffered(DWORD mode)
{
    static char many[10000];
    IStream *s;
    LARGE_INTEGER zero = { 0 };
    ULARGE_INTEGER n;
    STATSTG st;
    char bytes[8] = "";
    ULONG got;
    HRESULT hr;
    int i;
    for (i = 0; i < 5; i++) {
        DeleteFileW(FILE_1);
        if (SHCreateStreamOnFileEx(FILE_1, mode, 0, TRUE, NULL, &s)) return;
        IStream_Write(s, "abcd", 4, NULL);
        printf("buffered %lX %d | size %d", mode, i, size_of(FILE_1));
        IStream_Stat(s, &st, STATFLAG_NONAME);
        printf(" stat %d after %d", (int)st.cbSize.QuadPart, size_of(FILE_1));
        if (i == 0) {
            IStream_Seek(s, zero, STREAM_SEEK_SET, NULL);
            printf(" seek %d", size_of(FILE_1));
            hr = IStream_Read(s, bytes, 4, &got);
            printf(" read %lX %lu size %d", hr, got, size_of(FILE_1));
        } else if (i == 1) {
            hr = IStream_Commit(s, 0);
            printf(" commit %lX %d", hr, size_of(FILE_1));
            IStream_Write(s, "ef", 2, NULL);
        } else if (i == 2) {
            hr = IStream_Write(s, many, sizeof many, &got);
            printf(" many %lX %lu %d", hr, got, size_of(FILE_1));
        } else if (i == 3) {
            hr = IStream_Revert(s);
            printf(" revert %lX %d", hr, size_of(FILE_1));
        } else {
            n.QuadPart = 9;
            hr = IStream_SetSize(s, n);
            printf(" setsize %lX %d", hr, size_of(FILE_1));
        }
        IStream_Release(s);
        printf(" released %d\n", size_of(FILE_1));
    }
}

static void streams(void)
{
    static const DWORD modes[] = {
        STGM_READ, STGM_WRITE, STGM_READWRITE, 3, STGM_CREATE, STGM_CREATE | STGM_WRITE, STGM_CREATE | STGM_READWRITE, STGM_CONVERT | STGM_READWRITE, STGM_CONVERT, STGM_SHARE_DENY_NONE, STGM_SHARE_DENY_READ, STGM_SHARE_DENY_WRITE, STGM_SHARE_EXCLUSIVE, 0x50,
        STGM_READWRITE | STGM_SHARE_EXCLUSIVE, STGM_READWRITE | STGM_SHARE_DENY_WRITE, STGM_READWRITE | STGM_SHARE_DENY_NONE, STGM_WRITE | STGM_SHARE_DENY_WRITE, STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE, STGM_TRANSACTED, STGM_TRANSACTED | STGM_READWRITE, STGM_DELETEONRELEASE | STGM_READWRITE, STGM_DELETEONRELEASE | STGM_CREATE | STGM_READWRITE,
        STGM_SIMPLE, STGM_DIRECT_SWMR, STGM_PRIORITY, STGM_NOSCRATCH, STGM_NOSNAPSHOT, 0x80, 0x100, 0x80000000, STGM_WRITE | 0x100,
    };
    static const DWORD ex_modes[] = { STGM_READ, STGM_WRITE, STGM_READWRITE, STGM_CREATE | STGM_READWRITE, STGM_CREATE | STGM_READ, STGM_READWRITE | STGM_SHARE_EXCLUSIVE, STGM_READWRITE | STGM_SHARE_DENY_WRITE, STGM_DELETEONRELEASE | STGM_READWRITE, STGM_TRANSACTED | STGM_READWRITE, STGM_CONVERT | STGM_READWRITE, 0x80000 | STGM_READWRITE };
    IStream *s;
    int i, j, k;
    for (i = 0; i < COUNT(modes); i++)
        for (j = 0; j < 2; j++) a_stream(modes[i], j, 0, 0, 0);
    for (i = 0; i < 7; i++)
        for (j = 0; j < 2; j++) a_stream(modes[i], j, 1, 0, 0);
    for (i = 0; i < COUNT(ex_modes); i++)
        for (j = 0; j < 2; j++)
            for (k = 0; k < 2; k++) a_stream(ex_modes[i], j, 2, 0, k);
    a_stream(STGM_READWRITE, 0, 2, FILE_ATTRIBUTE_HIDDEN, 1);
    a_stream(STGM_READWRITE, 1, 2, FILE_ATTRIBUTE_HIDDEN, 1);
    a_stream(STGM_READWRITE | STGM_CREATE, 1, 2, FILE_ATTRIBUTE_HIDDEN, 1);
    a_stream(STGM_READWRITE | STGM_CREATE, 0, 2, FILE_ATTRIBUTE_NORMAL | FILE_FLAG_DELETE_ON_CLOSE, 1);
#define REFUSED(text, call) s = (IStream *)(INT_PTR)0x55; __try { HRESULT hr = call; printf("refused %s | %lX %s\n", text, hr, s == (IStream *)(INT_PTR)0x55 ? "untouched" : s ? "made" : "NULL"); if (hr == S_OK) IStream_Release(s); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("refused %s | faults\n", text); }
    REFUSED("folder", SHCreateStreamOnFileW(WORK, 0, &s));
    REFUSED("folder write", SHCreateStreamOnFileW(WORK, 1, &s));
    REFUSED("missing folder", SHCreateStreamOnFileW(WORK L"\\no\\f", STGM_CREATE | STGM_WRITE, &s));
    REFUSED("empty", SHCreateStreamOnFileW(L"", 0, &s));
    REFUSED("null", SHCreateStreamOnFileW(NULL, 0, &s));
    REFUSED("null A", SHCreateStreamOnFileA(NULL, 0, &s));
    REFUSED("null Ex", SHCreateStreamOnFileEx(NULL, 0, 0, 0, NULL, &s));
    REFUSED("nowhere", SHCreateStreamOnFileW(FILE_1, 0, NULL));
    REFUSED("template", SHCreateStreamOnFileEx(FILE_1, STGM_CREATE | STGM_WRITE, 0, 1, (IStream *)(INT_PTR)0x66, &s));
    GUARD("on_stream", on_stream());
    GUARD("buffered", buffered(STGM_READWRITE));
    GUARD("buffered", buffered(STGM_READWRITE | STGM_TRANSACTED));
    /* Relative to the current folder; the name Stat gives. */
    SetCurrentDirectoryW(WORK);
    if (SHCreateStreamOnFileW(L"f.bin", 0, &s) == S_OK) {
        STATSTG st = { 0 };
        IStream_Stat(s, &st, 0);
        quote_w(w_text, st.pwcsName);
        printf("on relative | %s\n", w_text);
        IStream_Release(s);
    }
    DeleteFileW(FILE_1);
}

/* ---- paths, times, values ---- */

static void in_place(const char *name, BOOL (WINAPI *w)(PWSTR), BOOL (WINAPI *a)(PSTR), void (WINAPI *vw)(PWSTR), void (WINAPI *va)(PSTR), const WCHAR **texts, int count)
{
    int i;
    for (i = 0; i < count; i++) {
        WCHAR text[400];
        char narrow[400];
        int hw = 0, ha = 0;
        wcscpy(text, texts[i]);
        strcpy(narrow, ansi(texts[i]));
        if (w) { hw = w(text); ha = a(narrow); } else { vw(text); va(narrow); }
        quote_w(w_text + sprintf(w_text, "%d ", hw), text);
        quote_a(a_text + sprintf(a_text, "%d ", ha), narrow);
        show(name, texts[i], "");
    }
}

static void paths(void)
{
    static const WCHAR *pretty[] = { L"C:\\FOO\\BAR.TXT", L"C:\\FOO\\BAr.TXT", L"FOO", L"F", L"", L"foo", L"FOO BAR", L"FOO.BAR", L"\\\\SERVER\\SHARE\\FILE", L"C:\\", L"C:\\\x00C9T\x00C9", L"123", L"A1B", L"..\\FOO", L"FOO-BAR_\\BAZ", L"\\FOO", L"/FOO/BAR", L"\x0141" L"A" };
    static const WCHAR *undecorate[] = { L"C:\\a[1].txt", L"a[1].txt", L"a[12].txt", L"a[1]", L"a[].txt", L"a[x].txt", L"a[1x].txt", L"a[1][2].txt", L"a[1].b.txt", L"[1].txt", L"C:\\[1].txt", L"a [1].txt", L"a[1] .txt", L"C:\\a[1]\\b.txt", L"C:\\a[1]\\b[2].txt", L"a(1).txt", L"", L"a]1[.txt", L"a[1]].txt", L"a[[1].txt", L"a[123456789].txt", L"C:\\a[1]\\", L"a[-1].txt", L"a.txt[1]", L"/[1].txt" };
    static const WCHAR *qualify[] = { L"notepad.exe", L"notepad", L"foo.txt", L"C:\\a\\..\\b", L"C:\\Windows\\", L"C:\\Windows\\.\\System32", L"", L"\\a", L"C:a", L"C:", L"kernel32.dll", L"..\\a", L"C:/a/b", L"\\\\s\\t\\..\\u", L"r64.txt", L"%windir%\\a", L" notepad.exe", L"\"C:\\a b\"", L"system32\\notepad.exe", L"explorer.exe", L"C:\\a.", L"C:\\a " };
    int i;
    in_place("pretty", PathMakePrettyW, PathMakePrettyA, NULL, NULL, pretty, COUNT(pretty));
    in_place("undecorate", NULL, NULL, PathUndecorateW, PathUndecorateA, undecorate, COUNT(undecorate));
    GUARD("pretty-null", printf("pretty-null | %d %d\n", PathMakePrettyW(NULL), PathMakePrettyA(NULL)));
    make_file(WORK L"\\r64.txt", "x");
    SetCurrentDirectoryW(WORK);
    for (i = 0; i < COUNT(qualify); i++) {
        WCHAR out[400] = L"kept";
        char out_a[400] = "kept";
        BOOL ok = PathSearchAndQualifyW(qualify[i], out, 400);
        quote_w(w_text + sprintf(w_text, "%d ", ok), out);
        ok = PathSearchAndQualifyA(ansi(qualify[i]), out_a, 400);
        quote_a(a_text + sprintf(a_text, "%d ", ok), out_a);
        show("qualify", qualify[i], "");
    }
    for (i = 0; i < 8; i++) {
        WCHAR out[400] = L"kept";
        char out_a[400] = "kept";
        BOOL ok = PathSearchAndQualifyW(L"C:\\a\\b", out, i);
        quote_w(w_text + sprintf(w_text, "%d ", ok), out);
        ok = PathSearchAndQualifyA("C:\\a\\b", out_a, i);
        quote_a(a_text + sprintf(a_text, "%d ", ok), out_a);
        sprintf(w_text + strlen(w_text), " room %d", i);
        sprintf(a_text + strlen(a_text), " room %d", i);
        show("qualify", L"C:\\a\\b", "");
    }
    DeleteFileW(WORK L"\\r64.txt");
}

static void times(void)
{
    static const DWORD spans[] = { 0, 1, 499, 500, 501, 999, 1000, 1001, 1500, 9999, 10000, 34000, 59499, 59500, 60000, 61000, 74000, 100000, 119999, 599000, 600000, 3599000, 3599999, 3600000, 3661000, 3960000, 7265000, 35999000, 36000000, 86400000, 100000000, 0xFFFFFFFF };
    int i, digits;
    for (i = 0; i < COUNT(spans); i++)
        for (digits = 0; digits <= 8; digits++) {
            WCHAR out[100] = L"kept";
            char out_a[100] = "kept", name[40];
            int n;
            if (digits == 8) digits = 20;
            n = StrFromTimeIntervalW(out, 100, spans[i], digits);
            quote_w(w_text + sprintf(w_text, "%d ", n), out);
            n = StrFromTimeIntervalA(out_a, 100, spans[i], digits);
            quote_a(a_text + sprintf(a_text, "%d ", n), out_a);
            sprintf(name, "%lu digits %d", spans[i], digits);
            show("time", L"", name);
        }
    for (i = 0; i < 16; i++) {
        WCHAR out[100] = L"kept";
        char out_a[100] = "kept", name[40];
        int n = StrFromTimeIntervalW(out, i, 74000, 7);
        quote_w(w_text + sprintf(w_text, "%d ", n), out);
        n = StrFromTimeIntervalA(out_a, i, 74000, 7);
        quote_a(a_text + sprintf(a_text, "%d ", n), out_a);
        sprintf(name, "74000 room %d", i);
        show("time", L"", name);
    }
    GUARD("time-null", printf("time-null | %d\n", StrFromTimeIntervalW(NULL, 0, 74000, 7)));
    GUARD("time-null A", printf("time-null A | %d\n", StrFromTimeIntervalA(NULL, 0, 74000, 7)));
}

static void query(HKEY key, const WCHAR *name, DWORD room, int no_data)
{
    BYTE out[600];
    char more[40], *to;
    DWORD type = 0x77, size = room, i;
    LONG error;
    memset(out, 0xEE, sizeof out);
    error = SHQueryValueExW(key, name, NULL, &type, no_data ? NULL : out, &size);
    to = w_text + sprintf(w_text, "%ld type %lX size %lu bytes ", error, type, size);
    for (i = 0; i < 40 && i < room + 2; i++) to += sprintf(to, "%02X", out[i]);
    type = 0x77, size = room;
    memset(out, 0xEE, sizeof out);
    error = SHQueryValueExA(key, ansi(name), NULL, &type, no_data ? NULL : out, &size);
    to = a_text + sprintf(a_text, "%ld type %lX size %lu bytes ", error, type, size);
    for (i = 0; i < 40 && i < room + 2; i++) to += sprintf(to, "%02X", out[i]);
    sprintf(more, " room %lu%s", room, no_data ? " no data" : "");
    show("query", name, more);
}

static void registry(void)
{
    static const WCHAR *names[] = { L"text", L"expand", L"unended", L"odd", L"number", L"bytes", L"multi", L"empty", L"nothing", L"missing", L"r64path", L"expandlong" };
    static const DWORD rooms[] = { 0, 1, 4, 6, 8, 10, 12, 16, 18, 20, 24, 500 };
    HKEY key;
    DWORD four = 4;
    int i, j;
    SetEnvironmentVariableW(L"r64v", L"12345");
    SetEnvironmentVariableW(L"r64longvariable", L"1");
    if (RegCreateKeyExW(HKEY_CURRENT_USER, L"Software\\r64", 0, NULL, 0, KEY_ALL_ACCESS, NULL, &key, NULL)) return;
    RegSetValueExW(key, L"text", 0, REG_SZ, (const BYTE *)L"abc", 8);
    RegSetValueExW(key, L"expand", 0, REG_EXPAND_SZ, (const BYTE *)L"%r64v%\\a", 18);
    RegSetValueExW(key, L"expandlong", 0, REG_EXPAND_SZ, (const BYTE *)L"%r64longvariable%", 36);
    RegSetValueExW(key, L"unended", 0, REG_SZ, (const BYTE *)L"abc", 6);
    RegSetValueExW(key, L"odd", 0, REG_SZ, (const BYTE *)L"abc", 5);
    RegSetValueExW(key, L"number", 0, REG_DWORD, (const BYTE *)&four, 4);
    RegSetValueExW(key, L"bytes", 0, REG_BINARY, (const BYTE *)"abc", 3);
    RegSetValueExW(key, L"multi", 0, REG_MULTI_SZ, (const BYTE *)L"a\0b\0", 10);
    RegSetValueExW(key, L"empty", 0, REG_SZ, (const BYTE *)L"", 2);
    RegSetValueExW(key, L"nothing", 0, REG_SZ, NULL, 0);
    for (i = 0; i < COUNT(names); i++) {
        for (j = 0; j < COUNT(rooms); j++) query(key, names[i], rooms[j], 0);
        query(key, names[i], 0, 1);
    }
    {
        BYTE out[40];
        DWORD type = 0x77;
        GUARD("query-no-size", printf("query-no-size | %ld", SHQueryValueExW(key, L"text", NULL, &type, NULL, NULL)));
        printf(" type %lX\n", type);
        GUARD("query-data-no-size", printf("query-data-no-size | %ld\n", SHQueryValueExW(key, L"text", NULL, NULL, out, NULL)));
    }
    RegCloseKey(key);
    RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\r64");
}

/* ---- SHELL32 ---- */

/* A box that comes up during a call is counted and closed. */
static volatile LONG boxes, watching;
static DWORD watched;

static BOOL CALLBACK close_box(HWND w, LPARAM p)
{
    WCHAR name[40];
    (void)p;
    GetClassNameW(w, name, 40);
    if (!wcscmp(name, L"#32770") && IsWindowVisible(w)) {
        InterlockedIncrement(&boxes);
        PostMessageW(w, WM_COMMAND, IDNO, 0);
        PostMessageW(w, WM_COMMAND, IDCANCEL, 0);
    }
    return TRUE;
}

static DWORD WINAPI watch(void *p)
{
    (void)p;
    for (;;) {
        Sleep(400);
        if (watching) EnumThreadWindows(watched, close_box, 0);
    }
}

static void prepare(void)
{
    static const WCHAR *names[] = { WORK, WORK L"\\", WORK L"\\new", WORK L"\\new\\", WORK L"\\new\\deep", WORK L"\\new\\deep\\f.txt", WORK L"\\f.txt", WORK L"\\there.txt", WORK L"\\there.txt\\sub", L"new", L"C:\\", L"C:", L"Q:\\a", L"\\\\no-such-server-r64\\a\\b", L"", L"C:\\Windows\\System32", WORK L"\\a*b", WORK L"\\file.x\\y.z" };
    static const DWORD flags[] = { 0, 1, 4, 5, 8, 9, 0xC, 0xD, 0x10, 0x11, 2, 6, 3 };
    int i, j, a;
    make_file(WORK L"\\there.txt", "x");
    SetCurrentDirectoryW(WORK);
    watched = GetCurrentThreadId();
    for (i = 0; i < COUNT(names); i++)
        for (j = 0; j < COUNT(flags); j++) {
            char more[40];
            for (a = 0; a < 2; a++) {
                HRESULT hr;
                char *to = a ? a_text : w_text;
                if (a && i == 13) { strcpy(a_text, w_text); continue; }
                RemoveDirectoryW(WORK L"\\new\\deep\\f.txt");
                RemoveDirectoryW(WORK L"\\new\\deep");
                RemoveDirectoryW(WORK L"\\new");
                RemoveDirectoryW(WORK L"\\f.txt");
                RemoveDirectoryW(WORK L"\\file.x\\y.z");
                RemoveDirectoryW(WORK L"\\file.x");
                boxes = 0;
                watching = 1;
                hr = a ? SHPathPrepareForWriteA(NULL, NULL, ansi(names[i]), flags[j]) : SHPathPrepareForWriteW(NULL, NULL, names[i], flags[j]);
                watching = 0;
                sprintf(to, "%lX%s made%s%s%s%s", hr, boxes ? " box" : "", PathIsDirectoryW(WORK L"\\new") ? " new" : "", PathIsDirectoryW(WORK L"\\new\\deep") ? " deep" : "", PathIsDirectoryW(WORK L"\\new\\deep\\f.txt") || PathIsDirectoryW(WORK L"\\f.txt") || PathIsDirectoryW(WORK L"\\file.x\\y.z") ? " file" : "", PathIsDirectoryW(WORK L"\\file.x") ? " file.x" : "");
            }
            sprintf(more, " %lX", flags[j]);
            show("prepare", names[i], more);
        }
    GUARD("prepare-null", printf("prepare-null | %lX\n", SHPathPrepareForWriteW(NULL, NULL, NULL, 0)));
    RemoveDirectoryW(WORK L"\\new");
    DeleteFileW(WORK L"\\there.txt");
}

static void sub_dir(int csidl, const WCHAR *sub, DWORD flags)
{
    WCHAR out[MAX_PATH] = L"kept", base[MAX_PATH] = L"", whole[MAX_PATH];
    char out_a[MAX_PATH] = "kept", more[60];
    size_t n;
    HRESULT hr;
    BOOL there;
    SHGetFolderPathW(NULL, csidl & 0xFF, NULL, 0, base);
    n = wcslen(base);
    swprintf(whole, MAX_PATH, L"%s\\%s", base, sub ? sub : L"");
    hr = SHGetFolderPathAndSubDirW(NULL, csidl, NULL, flags, sub, out);
    there = PathIsDirectoryW(whole) != 0;
    quote_w(w_text + sprintf(w_text, "%lX %s", hr, n && !_wcsnicmp(out, base, n) ? "BASE" : ""), n && !_wcsnicmp(out, base, n) ? out + n : out);
    sprintf(w_text + strlen(w_text), " there %d", there);
    if (sub && !wcsncmp(sub, L"r64", 3)) { RemoveDirectoryW(whole); }
    hr = SHGetFolderPathAndSubDirA(NULL, csidl, NULL, flags, ansi(sub), out_a);
    there = PathIsDirectoryW(whole) != 0;
    quote_a(a_text + sprintf(a_text, "%lX %s", hr, n && !_strnicmp(out_a, ansi(base), n) ? "BASE" : ""), n && !_strnicmp(out_a, ansi(base), n) ? out_a + n : out_a);
    sprintf(a_text + strlen(a_text), " there %d", there);
    if (sub && !wcsncmp(sub, L"r64", 3)) {
        RemoveDirectoryW(whole);
        PathRemoveFileSpecW(whole);
        if (wcsstr(whole, L"r64")) RemoveDirectoryW(whole);
    }
    sprintf(more, " csidl %X flags %lX", csidl, flags);
    show("subdir", sub, more);
}

static const char *text_of_list(PIDLIST_ABSOLUTE list)
{
    static char text[1000];
    WCHAR path[MAX_PATH] = L"";
    if (!list) return "NULL";
    if (!SHGetPathFromIDListW(list, path)) return "no path";
    quote_w(text, path);
    return text;
}

static void shell(void)
{
    static const struct { const char *name; GUID id; } folders[] = {
        { "Windows", { 0xF38BF404, 0x1D43, 0x42F2, { 0x93, 0x05, 0x67, 0xDE, 0x0B, 0x28, 0xFC, 0x23 } } },
        { "System", { 0x1AC14E77, 0x02E7, 0x4E5D, { 0xB7, 0x44, 0x2E, 0xB1, 0xAE, 0x51, 0x98, 0xB7 } } },
        { "Computer", { 0x0AC0837C, 0xBBF8, 0x452A, { 0x85, 0x0D, 0x79, 0xD0, 0x8E, 0x66, 0x7C, 0xA7 } } },
        { "RecycleBin", { 0xB7534046, 0x3ECB, 0x4C18, { 0xBE, 0x4E, 0x64, 0xCD, 0x4C, 0xB7, 0xD6, 0xAC } } },
        { "Public", { 0xDFDF76A2, 0xC82A, 0x4D63, { 0x90, 0x6A, 0x56, 0x44, 0xAC, 0x45, 0x73, 0x85 } } },
        { "unknown", { 0x12345678, 0, 0, { 0, 0, 0, 0, 0, 0, 0, 1 } } },
    };
    static const DWORD flags[] = { 0, 0x8000, 0x4000, 0x2000, 0x400 };
    HRESULT hr;
    int i, j;
    for (i = 0; i < COUNT(folders); i++)
        for (j = 0; j < COUNT(flags); j++) {
            PIDLIST_ABSOLUTE list = (PIDLIST_ABSOLUTE)(INT_PTR)0x55;
            hr = SHGetKnownFolderIDList(&folders[i].id, flags[j], NULL, &list);
            printf("known %s %lX | %lX %s\n", folders[i].name, flags[j], hr, list == (PIDLIST_ABSOLUTE)(INT_PTR)0x55 ? "untouched" : text_of_list(list));
            if (hr == S_OK) ILFree(list);
        }
    /* CSIDL_LOCAL_APPDATA 0x1C, CSIDL_WINDOWS 0x24; CSIDL_FLAG_CREATE 0x8000,
     * CSIDL_FLAG_DONT_VERIFY 0x4000. */
    for (i = 0; i < 3; i++) {
        int more = i == 0 ? 0 : i == 1 ? 0x8000 : 0x4000;
        sub_dir(0x24 | more, L"System32", 0);
        sub_dir(0x24 | more, L"r64no", 0);
        sub_dir(0x1C | more, L"r64a", 0);
        sub_dir(0x1C | more, L"r64a\\b", 0);
        sub_dir(0x1C | more, L"\\r64a", 0);
        sub_dir(0x1C | more, L"r64a\\", 0);
        sub_dir(0x1C | more, L"", 0);
        sub_dir(0x1C | more, NULL, 0);
        sub_dir(0x1C | more, L"r64?", 0);
    }
    sub_dir(0x1C, L"r64a", 1);
    sub_dir(0x1C, L"r64a", 2);
    sub_dir(0x7E, L"r64a", 0);
    sub_dir(0x11, L"r64a", 0);
    sub_dir(0x0A, L"r64a", 0);
    GUARD("subdir-nowhere", printf("subdir-nowhere | %lX\n", SHGetFolderPathAndSubDirW(NULL, 0x24, NULL, 0, L"System32", NULL)));
    /* SHBindToObject from the desktop and from a folder. */
    {
        static const struct { const char *name; const IID *iid; } wanted[] = { { "IShellFolder", &IID_IShellFolder }, { "IShellFolder2", &IID_IShellFolder2 }, { "IStream", &IID_IStream } };
        PIDLIST_ABSOLUTE list = ILCreateFromPathW(WORK), file, empty = (PIDLIST_ABSOLUTE)CoTaskMemAlloc(2);
        IShellFolder *desktop, *parent = NULL;
        void *out;
        empty->mkid.cb = 0;
        make_file(WORK L"\\there.txt", "x");
        file = ILCreateFromPathW(WORK L"\\there.txt");
        SHGetDesktopFolder(&desktop);
        for (i = 0; i < 3; i++) {
#define BIND(text, folder, pidl) out = (void *)(INT_PTR)0x55; hr = SHBindToObject(folder, pidl, NULL, wanted[i].iid, &out); printf("bind %s %s | %lX %s\n", text, wanted[i].name, hr, out == (void *)(INT_PTR)0x55 ? "untouched" : out ? out == (void *)desktop ? "the desktop" : "made" : "NULL"); if (hr == S_OK) IUnknown_Release((IUnknown *)out)
            BIND("folder", NULL, list);
            BIND("folder from the desktop", desktop, list);
            BIND("empty", NULL, empty);
            BIND("empty from the desktop", desktop, empty);
            BIND("file", NULL, file);
            if (SHBindToObject(NULL, list, NULL, &IID_IShellFolder, (void **)&parent) == S_OK) {
                BIND("file from its folder", parent, ILFindLastID(file));
                BIND("empty from a folder", parent, empty);
                IShellFolder_Release(parent);
            }
        }
        __try { out = (void *)(INT_PTR)0x55; hr = SHBindToObject(NULL, NULL, NULL, &IID_IShellFolder, &out); printf("bind null | %lX %s\n", hr, out ? "not NULL" : "NULL"); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("bind null | faults\n"); }
        DeleteFileW(WORK L"\\there.txt");
    }
    for (i = 0; i < 20; i += i < 8 ? 8 : 2) {
        BYTE state[24];
        BOOL ok;
        DWORD size = 24, type = 0, error;
        memset(state, 0xEE, sizeof state);
        ok = ReadCabinetState((CABINETSTATE *)state, i);
        hex(w_text, state, 24);
        printf("cabinet %d | %d %s\n", i, ok, w_text);
        if (i) continue;
        error = SHGetValueW(HKEY_CURRENT_USER, L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\CabinetState", L"Settings", &type, state, &size);
        printf("cabinet registry | %lu type %lu size %lu\n", error, type, size);
    }
    __try { printf("cabinet null | %d\n", ReadCabinetState(NULL, 12)); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("cabinet null | faults\n"); }
}

/* ---- SHBrowseForFolder ---- */

static int browse_step, browse_wide, browse_end;
static HWND browse_dialog;
static const WCHAR *browse_select;

static BOOL CALLBACK child(HWND w, LPARAM p)
{
    WCHAR name[80], text[200];
    RECT r;
    char shown[800];
    GetClassNameW(w, name, 80);
    GetWindowTextW(w, text, 200);
    GetWindowRect(w, &r);
    MapWindowPoints(NULL, (HWND)p, (POINT *)&r, 2);
    quote_w(shown, text);
    printf("  child %d %ls style %lX %ld,%ld %ldx%ld visible %d enabled %d %s\n", GetDlgCtrlID(w), name, GetWindowLongW(w, GWL_STYLE), r.left, r.top, r.right - r.left, r.bottom - r.top, IsWindowVisible(w), IsWindowEnabled(w), shown);
    return TRUE;
}

static int CALLBACK browse_callback(HWND w, UINT message, LPARAM l, LPARAM data)
{
    if (message == BFFM_INITIALIZED) {
        RECT r;
        GetClientRect(w, &r);
        printf("  initialized lparam %s data %d client %ldx%ld style %lX\n", l ? "set" : "0", (int)data, r.right, r.bottom, GetWindowLongW(w, GWL_STYLE));
        browse_dialog = w;
        EnumChildWindows(w, child, (LPARAM)w);
        if (browse_select) {
            LRESULT got = SendMessageW(w, BFFM_SETSELECTIONW, TRUE, (LPARAM)browse_select);
            printf("  setselection gives %d\n", (int)got);
        }
        SendMessageW(w, BFFM_SETSTATUSTEXTW, 0, (LPARAM)L"status r64");
    } else if (message == BFFM_SELCHANGED) {
        printf("  selchanged %s ok %d\n", text_of_list((PIDLIST_ABSOLUTE)l), IsWindowEnabled(GetDlgItem(w, 1)));
    } else if (message == BFFM_VALIDATEFAILEDW || message == BFFM_VALIDATEFAILEDA) {
        if (message == BFFM_VALIDATEFAILEDW) quote_w(w_text, (const WCHAR *)l); else quote_a(w_text, (const char *)l);
        printf("  validatefailed %u %s\n", message, w_text);
        return browse_step++ == 0;
    } else printf("  callback %u %s\n", message, l ? "set" : "0");
    return 0;
}

/* The one that ends the dialog, from its own thread's timer window. */
static DWORD WINAPI ends(void *p)
{
    int i;
    (void)p;
    for (i = 0; i < 100 && !browse_dialog; i++) Sleep(100);
    if (!browse_dialog) return 0;
    Sleep(2500);
    printf("  after\n");
    EnumChildWindows(browse_dialog, child, (LPARAM)browse_dialog);
    if (browse_end == 3) {
        HWND edit = GetDlgItem(browse_dialog, 0x3744);
        SendMessageW(edit, WM_SETTEXT, 0, (LPARAM)L"no such name");
        SendMessageW(browse_dialog, WM_COMMAND, 1, (LPARAM)GetDlgItem(browse_dialog, 1));
        Sleep(500);
    }
    if (browse_end == 4) {
        SendMessageW(browse_dialog, BFFM_ENABLEOK, 0, 0);
        printf("  ok enabled %d\n", IsWindowEnabled(GetDlgItem(browse_dialog, 1)));
        SendMessageW(browse_dialog, BFFM_SETOKTEXT, 0, (LPARAM)L"r64 ok");
        GetWindowTextW(GetDlgItem(browse_dialog, 1), (WCHAR *)w_text, 100);
        printf("  ok text %ls\n", (WCHAR *)w_text);
    }
    PostMessageW(browse_dialog, WM_COMMAND, browse_end == 2 || browse_end >= 3 ? IDCANCEL : IDOK, 0);
    for (i = 0; i < 50 && browse_dialog && IsWindow(browse_dialog); i++) Sleep(100);
    if (browse_dialog && IsWindow(browse_dialog)) { printf("  still there\n"); PostMessageW(browse_dialog, WM_CLOSE, 0, 0); }
    return 0;
}

static void browse(int wide, UINT flags, const WCHAR *root, const WCHAR *select, int end)
{
    WCHAR display[MAX_PATH] = L"kept";
    char display_a[MAX_PATH] = "kept";
    PIDLIST_ABSOLUTE start = root ? ILCreateFromPathW(root) : NULL, got;
    HANDLE thread;
    int image = -1;
    quote_w(w_text, select);
    printf("browse %s flags %X root %s select %s end %d\n", wide ? "W" : "A", flags, root ? "work" : "none", w_text, end);
    browse_dialog = NULL;
    browse_select = select;
    browse_end = end;
    browse_step = 0;
    thread = CreateThread(NULL, 0, ends, NULL, 0, NULL);
    if (wide) {
        BROWSEINFOW info = { NULL, start, display, L"a title", flags, browse_callback, 64, -1 };
        got = SHBrowseForFolderW(&info);
        image = info.iImage;
        quote_w(w_text, display);
    } else {
        BROWSEINFOA info = { NULL, start, display_a, "a title", flags, browse_callback, 64, -1 };
        got = SHBrowseForFolderA(&info);
        image = info.iImage;
        quote_a(w_text, display_a);
    }
    WaitForSingleObject(thread, 20000);
    CloseHandle(thread);
    printf("  gives %s", text_of_list(got));
    printf(" display %s image %s\n", w_text, image == -1 ? "untouched" : image ? "set" : "0");
    if (got) ILFree(got);
    if (start) ILFree(start);
    fflush(stdout);
}

static void browses(void)
{
    CreateDirectoryW(WORK L"\\sub", NULL);
    CreateDirectoryW(WORK L"\\sub\\deep", NULL);
    make_file(WORK L"\\file.txt", "x");
    browse(1, 0, NULL, WORK L"\\sub", 1);
    browse(0, 1, NULL, WORK L"\\sub", 1);
    browse(1, 1, WORK, NULL, 1);
    browse(1, 0x41, WORK, WORK L"\\sub\\deep", 1);
    browse(1, 0x5, WORK, WORK L"\\sub", 2);
    browse(1, 0x31, WORK, NULL, 3);
    browse(0, 0x31, WORK, NULL, 3);
    browse(1, 0x4000, WORK, WORK L"\\file.txt", 1);
    browse(1, 0x1, WORK, WORK L"\\missing", 4);
    browse(1, 0x241, WORK, NULL, 4);
    browse(1, 0x51, WORK, NULL, 2);
    DeleteFileW(WORK L"\\file.txt");
    RemoveDirectoryW(WORK L"\\sub\\deep");
    RemoveDirectoryW(WORK L"\\sub");
}

int main(int argc, char **argv)
{
    const char *part = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    CoInitialize(NULL);
    CreateDirectoryW(WORK, NULL);
    CreateThread(NULL, 0, watch, NULL, 0, NULL);
    if (!strcmp(part, "url")) {
        GUARD("parse_url", parse_url());
        GUARD("about_url", about_url());
        GUARD("compare", compare());
        GUARD("apply", apply());
        GUARD("fixup", fixup());
        GUARD("hashes", hashes());
    }
    if (!strcmp(part, "stream")) GUARD("streams", streams());
    if (!strcmp(part, "path")) {
        GUARD("paths", paths());
        GUARD("times", times());
        GUARD("registry", registry());
    }
    if (!strcmp(part, "shell")) {
        GUARD("prepare", prepare());
        GUARD("shell", shell());
    }
    if (!strcmp(part, "browse")) GUARD("browses", browses());
    fflush(stdout);
    SetCurrentDirectoryW(L"C:\\");
    RemoveDirectoryW(WORK);
    return 0;
}
