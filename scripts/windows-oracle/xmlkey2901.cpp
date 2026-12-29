// What XmlLite's IXmlReader gives for documents right and wrong (#2901:
// the nodes, their attributes, depths, lines and positions, the errors, the
// reader's properties and what its functions refuse), and what PROPSYS'
// PSPropertyKeyFromString and PSStringFromPropertyKey take and give (#2885).
//
//   cl /nologo /W3 /EHa /MT xmlkey2901.cpp /link xmllite.lib propsys.lib shlwapi.lib ole32.lib
//
// Text is printed with \n, \r, \t, \\ and \uXXXX for what is not ASCII; a
// document is printed as the bytes it was given, in hex, so that a test can
// give a reader the same ones.
#include <windows.h>
#include <objbase.h>
#include <shlwapi.h>
#include <propsys.h>
#include <xmllite.h>
#include <stdio.h>
#include <string>

// (A plain struct: MSVC refuses __try beside an object with a destructor.)
struct Text {
    char p[1024];
    const char *c_str() const { return p; }
};

static Text esc(const WCHAR *s, UINT n) {
    Text out;
    size_t at = 0;
    for (UINT i = 0; i < n && at < sizeof(out.p) - 8; i++) {
        WCHAR c = s[i];
        const char *as = c == L'\n' ? "\\n" : c == L'\r' ? "\\r" : c == L'\t' ? "\\t" : c == L'\\' ? "\\\\" : c == L'|' ? "\\u007c" : 0;
        if (as) at += sprintf_s(out.p + at, sizeof(out.p) - at, "%s", as);
        else if (c >= 32 && c < 127) out.p[at++] = (char)c;
        else at += sprintf_s(out.p + at, sizeof(out.p) - at, "\\u%04x", c);
    }
    out.p[at] = 0;
    return out;
}

static Text esc(const WCHAR *s) { return s ? esc(s, (UINT)wcslen(s)) : esc(L"(null)", 6); }

// ---- the reader ------------------------------------------------------------

typedef HRESULT (__stdcall IXmlReader::*Getter)(LPCWSTR *, UINT *);

static void text(IXmlReader *r, Getter get, const char *name) {
    LPCWSTR s = (LPCWSTR)(ULONG_PTR)1;
    UINT n = 0xAAAAAAAA;
    HRESULT hr = (r->*get)(&s, &n);
    if (hr != S_OK) printf("|%s=%08lx", name, hr);
    else printf("|%s=%s", name, esc(s, n).c_str());
    if (hr == S_OK && (n != wcslen(s))) printf("(len %u)", n);
}

// One node or attribute: type, names, value, depth, empty, line, position,
// attribute count, default, end.
static void node(IXmlReader *r, const char *tag, HRESULT hr) {
    XmlNodeType type = (XmlNodeType)99;
    HRESULT th = r->GetNodeType(&type);
    UINT depth = 0xAAAA, line = 0xAAAA, pos = 0xAAAA, count = 0xAAAA;
    printf("%s|%08lx|%d", tag, hr, th == S_OK ? (int)type : -1);
    text(r, &IXmlReader::GetQualifiedName, "q");
    text(r, &IXmlReader::GetLocalName, "l");
    text(r, &IXmlReader::GetPrefix, "p");
    text(r, &IXmlReader::GetNamespaceUri, "u");
    text(r, &IXmlReader::GetValue, "v");
    HRESULT dh = r->GetDepth(&depth), lh = r->GetLineNumber(&line), ph = r->GetLinePosition(&pos);
    HRESULT ch = r->GetAttributeCount(&count);
    printf("|d=%u|e=%d|at=%u:%u|n=%u|def=%d|eof=%d", depth, r->IsEmptyElement() ? 1 : 0, line, pos, count,
           r->IsDefault() ? 1 : 0, r->IsEOF() ? 1 : 0);
    if (dh != S_OK) printf("|dh=%08lx", dh);
    if (lh != S_OK) printf("|lh=%08lx", lh);
    if (ph != S_OK) printf("|ph=%08lx", ph);
    if (ch != S_OK) printf("|ch=%08lx", ch);
    printf("\n");
}

static void state(IXmlReader *r, const char *when) {
    LONG_PTR v = 0x1234;
    HRESULT hr = r->GetProperty(XmlReaderProperty_ReadState, &v);
    printf("state|%s|%08lx|%ld\n", when, hr, (long)v);
}

static void attributes(IXmlReader *r, const char *what) {
    HRESULT hr = r->MoveToFirstAttribute();
    int left = 40;
    while (hr == S_OK && left--) {
        node(r, what, hr);
        hr = r->MoveToNextAttribute();
    }
    printf("%s|end|%08lx\n", what, hr);
    node(r, "after", hr);
    hr = r->MoveToElement();
    node(r, "element", hr);
}

struct Options {
    int dtd;        // -1: not set
    int depth;      // -1: not set
    int attributes; // walk them
    UINT codepage;  // 0: the stream as it is
    const WCHAR *encoding;
    int hint;
};

static void hex(const unsigned char *p, size_t n) {
    for (size_t i = 0; i < n; i++) printf("%02x", p[i]);
}

static void reader_case(const char *name, const void *bytes, size_t n, Options o) {
    printf("case|%s|dtd=%d|depth=%d|attrs=%d|cp=%u|enc=%s|hint=%d|input=", name, o.dtd, o.depth, o.attributes,
           o.codepage, o.encoding ? esc(o.encoding).c_str() : "", o.hint);
    hex((const unsigned char *)bytes, n);
    printf("\n");
    IXmlReader *r = 0;
    CreateXmlReader(__uuidof(IXmlReader), (void **)&r, 0);
    if (o.dtd >= 0) printf("set|dtd|%08lx\n", r->SetProperty(XmlReaderProperty_DtdProcessing, o.dtd));
    if (o.depth >= 0) printf("set|depth|%08lx\n", r->SetProperty(XmlReaderProperty_MaxElementDepth, o.depth));
    IStream *s = SHCreateMemStream((const BYTE *)bytes, (UINT)n);
    IUnknown *input = s;
    if (o.codepage || o.encoding) {
        IXmlReaderInput *in = 0;
        HRESULT hr = o.encoding
            ? CreateXmlReaderInputWithEncodingName(s, 0, o.encoding, o.hint, 0, &in)
            : CreateXmlReaderInputWithEncodingCodePage(s, 0, o.codepage, o.hint, 0, &in);
        printf("input|%08lx\n", hr);
        if (hr != S_OK) return;
        input = in;
    }
    printf("setinput|%08lx\n", r->SetInput(input));
    state(r, "set");
    for (int i = 0; i < 80; i++) {
        XmlNodeType type = (XmlNodeType)99;
        HRESULT hr = r->Read(&type);
        node(r, "read", hr);
        if (hr == S_OK && (int)type != -1 && o.attributes &&
            (type == XmlNodeType_Element || type == XmlNodeType_XmlDeclaration || type == XmlNodeType_DocumentType))
            attributes(r, "attr");
        if (hr != S_OK) {
            printf("type|%d\n", (int)type);
            state(r, "stopped");
            type = (XmlNodeType)99;
            hr = r->Read(&type);
            node(r, "again", hr);
            break;
        }
    }
    r->Release();
}

#define DOC(name, text) reader_case(name, text, sizeof(text) - 1, plain)
#define OPT(name, text, o) reader_case(name, text, sizeof(text) - 1, o)

static void documents() {
    Options plain = { -1, -1, 1, 0, 0, 0 };
    Options parse = plain; parse.dtd = 1;
    Options prohibit = plain; prohibit.dtd = 0;

    DOC("rich", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\"?>\r\n<!-- note -->\r\n<?pi  some data ?>\r\n<svg xmlns=\"urn:s\" xmlns:x=\"urn:x\" width=\"16\" x:height = '1&amp;2&#x41;&#10;\r\n\t3'>\r\n  <g id=\"a\">\r\n    <path d=\"M0 0\"/>\r\n    <x:e></x:e>\r\n  </g>\r\n  <style><![CDATA[.a{fill:#000}\r\n]]></style>\r\n  <text>a &lt;b&gt; &quot;c&apos;<tspan>d</tspan> tail</text>\r\n</svg>\r\n");
    DOC("oneline", "<a b=\"1\" c=\"\"><d/><e>f</e><!--g--><?h?></a>");
    DOC("emptyroot", "<a/>");
    DOC("declonly-space", "<?xml version='1.0'?>   <a>  </a>   ");
    DOC("mixedtext", "<a>x<![CDATA[y]]>z&amp;w<!--c-->v\r\rq\n</a>");
    DOC("spacerefs", "<a> &#32; </a>");
    DOC("crspace", "<a>\r\n\r</a>");
    DOC("xmlspace", "<a xml:space=\"preserve\"> <b xml:lang=\"en\">  </b> </a>");
    DOC("emptycdata", "<a><![CDATA[]]><!----><?p ?></a>");
    DOC("nsrebind", "<p:a xmlns:p=\"urn:1\"><p:b xmlns:p=\"urn:2\" p:c=\"3\"/><p:d/><e xmlns=\"urn:3\" f=\"g\"><h xmlns=\"\"/></e></p:a>");
    DOC("unicode", "<\xc3\xa9 \xc3\xa0=\"\xe2\x82\xac\">\xf0\x9f\x98\x80x</\xc3\xa9>");
    DOC("bom8", "\xef\xbb\xbf<a>b</a>");
    DOC("bom16le", "\xff\xfe<\0a\0>\0b\0<\0/\0a\0>\0");
    DOC("bom16be", "\xfe\xff\0<\0a\0>\0b\0<\0/\0a\0>");
    DOC("nobom16le", "<\0?\0x\0m\0l\0 \0v\0e\0r\0s\0i\0o\0n\0=\0'\0" "1\0.\0" "0\0'\0?\0>\0<\0a\0/\0>\0");
    DOC("nobom16le-nodecl", "<\0a\0>\0b\0<\0/\0a\0>\0");
    Options cp = plain; cp.codepage = 1200;
    OPT("cp1200", "<\0a\0>\0b\0<\0/\0a\0>\0", cp);
    OPT("cp1200-bom", "\xff\xfe<\0a\0/\0>\0", cp);
    OPT("cp1200-bytes", "<a>b</a>", cp);
    OPT("cp1200-declutf8", "<\0?\0x\0m\0l\0 \0v\0e\0r\0s\0i\0o\0n\0=\0'\0" "1\0.\0" "0\0'\0 \0e\0n\0c\0o\0d\0i\0n\0g\0=\0'\0u\0t\0f\0-\0" "8\0'\0?\0>\0<\0a\0/\0>\0", cp);
    Options cp1252 = plain; cp1252.codepage = 1252;
    OPT("cp1252", "<a>\xe9\x80</a>", cp1252);
    Options named = plain; named.encoding = L"utf-16";
    OPT("name-utf16", "<\0a\0/\0>\0", named);
    Options nohint = plain; nohint.encoding = L"nonesuch";
    OPT("name-unknown", "<a/>", nohint);
    nohint.hint = 1;
    OPT("name-unknown-hint", "<a/>", nohint);
    DOC("latin1", "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>\xe9</a>");
    DOC("win1252", "<?xml version=\"1.0\" encoding=\"windows-1252\"?><a>\x80</a>");
    DOC("usascii", "<?xml version=\"1.0\" encoding=\"us-ascii\"?><a>b</a>");
    DOC("usascii-high", "<?xml version=\"1.0\" encoding=\"us-ascii\"?><a>\xe9</a>");
    DOC("declutf16-bytes", "<?xml version=\"1.0\" encoding=\"utf-16\"?><a/>");
    DOC("declunknown", "<?xml version=\"1.0\" encoding=\"nonesuch\"?><a/>");

    DOC("empty", "");
    DOC("space", "  \r\n ");
    DOC("noroot", "<!--c-->");
    DOC("declnoroot", "<?xml version=\"1.0\"?>");
    DOC("tworoots", "<a/><b/>");
    DOC("textafter", "<a/>x");
    DOC("textbefore", "x<a/>");
    DOC("cdatabefore", "<![CDATA[x]]><a/>");
    DOC("unclosed", "<a><b>x");
    DOC("unclosed1", "<a>");
    DOC("unclosed2", "<a");
    DOC("unclosed3", "<a b=\"1\"");
    DOC("unclosed4", "<a b=\"1");
    DOC("unclosed5", "<a><b></b>");
    DOC("unclosedend", "<a></a");
    DOC("mismatch", "<a>\n  <b>x</c>\n</a>");
    DOC("mismatch2", "<a></b>");
    DOC("strayend", "</a>");
    DOC("strayend2", "<a/></a>");
    DOC("dupattr", "<a b=\"1\"\n b=\"2\"/>");
    DOC("dupnsattr", "<a xmlns:p=\"u\" xmlns:q=\"u\" p:b=\"1\" q:b=\"2\"/>");
    DOC("unquoted", "<a b=1/>");
    DOC("noequals", "<a b/>");
    DOC("nospaceattr", "<a b=\"1\"c=\"2\"/>");
    DOC("ltinattr", "<a b=\"<\"/>");
    DOC("gtintext", "<a b=\">\">></a>");
    DOC("undefentity", "<a>\n x &nbsp; y</a>");
    DOC("undefentityattr", "<a b=\"&nbsp;\"/>");
    DOC("amp", "<a>x & y</a>");
    DOC("nosemi", "<a>&amp y</a>");
    DOC("charref0", "<a>&#0;</a>");
    DOC("charrefbig", "<a>&#x110000;</a>");
    DOC("charrefbad", "<a>&#xg;</a>");
    DOC("charrefsurr", "<a>&#xD800;</a>");
    DOC("charrefupper", "<a>&#X41;</a>");
    DOC("cdataend", "<a>x]]>y</a>");
    DOC("dashdash", "<a><!-- x -- y --></a>");
    DOC("dashend", "<a><!-- x ---></a>");
    DOC("opencomment", "<a><!-- x </a>");
    DOC("opencdata", "<a><![CDATA[x </a>");
    DOC("openpi", "<a><?p x </a>");
    DOC("badname", "<1a/>");
    DOC("badname2", "<a 1=\"2\"/>");
    DOC("spacename", "< a/>");
    DOC("control", "<a>\x01</a>");
    DOC("nul", "<a>x\0y</a>");
    DOC("badutf8", "<a>\xc3(</a>");
    DOC("noprefix", "<p:a/>");
    DOC("noattrprefix", "<a p:b=\"1\"/>");
    DOC("twocolons", "<a:b:c/>");
    DOC("emptyprefixns", "<a xmlns:p=\"\"/>");
    DOC("latedecl", " <?xml version=\"1.0\"?><a/>");
    DOC("pixml", "<a><?xml version=\"1.0\"?></a>");
    DOC("badversion", "<?xml version=\"2.0\"?><a/>");
    DOC("noversion", "<?xml encoding=\"utf-8\"?><a/>");
    DOC("badstandalone", "<?xml version=\"1.0\" standalone=\"maybe\"?><a/>");
    DOC("lessthan", "<a>1 < 2</a>");
    DOC("bang", "<a><!x></a>");
    DOC("errorline", "<a>\r\n\r\n\t<b\r\n c='1' c='2'/></a>");

    DOC("dtd-default", "<?xml version=\"1.0\"?>\n<!DOCTYPE a SYSTEM \"a.dtd\">\n<a/>");
    OPT("dtd-prohibit", "<!DOCTYPE a [<!ENTITY e \"v\">]><a>&e;</a>", prohibit);
    OPT("dtd-system", "<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n<svg/>", parse);
    OPT("dtd-internal", "<!DOCTYPE a [\n <!ELEMENT a ANY> <!-- ] -->\n <!ENTITY e \"v]>\">\n]>\n<a>&e;</a>", parse);
    OPT("dtd-plain", "<!DOCTYPE a><a/>", parse);
    OPT("dtd-twice", "<!DOCTYPE a><!DOCTYPE a><a/>", parse);
    OPT("dtd-late", "<a><!DOCTYPE a></a>", parse);
    OPT("dtd-open", "<!DOCTYPE a [", parse);
    OPT("ent-nested", "<!DOCTYPE a [<!ENTITY e \"1\"><!ENTITY f \"&e;2&#x41;&amp;\">]><a b=\"x&f;y\">x&f;&e;y<c/>&e;</a>", parse);
    OPT("ent-space", "<!DOCTYPE a [<!ENTITY s \"  \">]><a>&s;</a>", parse);
    OPT("ent-empty", "<!DOCTYPE a [<!ENTITY s ''>]><a>&s;</a>", parse);
    OPT("ent-namespace", "<!DOCTYPE a [<!ENTITY ns 'urn:x'>]><a xmlns:x=\"&ns;\" x:b=\"1\"/>", parse);
    OPT("ent-markup", "<!DOCTYPE a [<!ENTITY e \"<b>t</b>\">]><a>&e;</a>", parse);
    OPT("ent-markup-attr", "<!DOCTYPE a [<!ENTITY e \"&#60;\">]><a b=\"&e;\"/>", parse);
    OPT("ent-recursive", "<!DOCTYPE a [<!ENTITY e \"x&f;\"><!ENTITY f \"&e;\">]><a>&e;</a>", parse);
    OPT("ent-recursive-attr", "<!DOCTYPE a [<!ENTITY e \"&e;\">]><a b=\"&e;\"/>", parse);
    OPT("ent-twice", "<!DOCTYPE a [<!ENTITY e \"1\"><!ENTITY e \"2\">]><a>&e;</a>", parse);
    OPT("ent-predefined", "<!DOCTYPE a [<!ENTITY amp \"z\">]><a>&amp;</a>", parse);
    OPT("ent-external", "<!DOCTYPE a [<!ENTITY e SYSTEM \"x.ent\">]><a>x&e;y</a>", parse);
    OPT("ent-external-attr", "<!DOCTYPE a [<!ENTITY e SYSTEM \"x.ent\">]><a b=\"&e;\"/>", parse);
    OPT("ent-unparsed", "<!DOCTYPE a [<!NOTATION n SYSTEM 'n'><!ENTITY e SYSTEM \"x\" NDATA n>]><a>&e;</a>", parse);
    OPT("ent-undeclared-external", "<!DOCTYPE a SYSTEM \"x.dtd\"><a b=\"&e;\">&e;</a>", parse);
    OPT("ent-undeclared", "<!DOCTYPE a []><a>x&e;</a>", parse);
    OPT("ent-parameter", "<!DOCTYPE a [<!ENTITY % p \"<!ENTITY e 'v'>\"> %p;]><a>&e;</a>", parse);
    OPT("ent-attlist", "<!DOCTYPE a [<!ATTLIST a d CDATA \"dv\" i ID #IMPLIED n NMTOKEN #IMPLIED>]><a n=\"  x  \"/>", parse);
    OPT("ent-badsubset", "<!DOCTYPE a [<!WHAT x>]><a/>", parse);
    OPT("ent-badentity", "<!DOCTYPE a [<!ENTITY e>]><a/>", parse);
    std::string laughs = "<!DOCTYPE a [<!ENTITY a0 \"0123456789\">";
    for (int i = 1; i <= 6; i++) {
        char b[200];
        sprintf_s(b, "<!ENTITY a%d \"&a%d;&a%d;&a%d;&a%d;&a%d;&a%d;&a%d;&a%d;&a%d;&a%d;\">", i, i - 1, i - 1, i - 1, i - 1, i - 1,
                  i - 1, i - 1, i - 1, i - 1, i - 1);
        laughs += b;
    }
    std::string attr = laughs + "]><a b=\"&a6;\"/>";
    laughs += "]><a>&a6;</a>";
    reader_case("ent-laughs", laughs.data(), laughs.size(), parse);
    reader_case("ent-laughs-attr", attr.data(), attr.size(), parse);
    for (int limit = 1; limit <= 30; limit += (limit < 4 ? 1 : 13)) {
        IXmlReader *r = 0;
        CreateXmlReader(__uuidof(IXmlReader), (void **)&r, 0);
        r->SetProperty(XmlReaderProperty_DtdProcessing, 1);
        r->SetProperty(XmlReaderProperty_MaxEntityExpansion, limit);
        static const char doc[] = "<!DOCTYPE a [<!ENTITY e \"123456\"><!ENTITY f \"&e;&e;\">]><a b=\"&f;\">&f;</a>";
        IStream *s = SHCreateMemStream((const BYTE *)doc, sizeof(doc) - 1);
        r->SetInput(s);
        XmlNodeType type;
        HRESULT hr;
        int nodes = 0;
        while ((hr = r->Read(&type)) == S_OK) nodes++;
        printf("expansion|%d|%08lx|nodes=%d\n", limit, hr, nodes);
        r->Release();
    }

    DOC("attr-multiline", "<a\n b='x\n  <'/>");
    DOC("attr-entity-line", "<a\n b='x\n  &no;'/>");
    DOC("text-entity-line", "<a>\n\n abc &no; d</a>");
    DOC("comment-before-open", "<!-- x");
    DOC("pi-before-open", "<?p x");
    DOC("declopen", "<?xml version='1.0'");
    DOC("decltwice", "<?xml version='1.0'?><?xml version='1.0'?><a/>");
    DOC("endtag-space", "<a></a ></a>");
    DOC("endtag-junk", "<a></a b>");
    DOC("slash-junk", "<a/ >");
    DOC("amp-name", "<a>&1;</a>");
    DOC("amp-end", "<a>x&");
    DOC("lt-end", "<a>x<");
    DOC("bracket-after", "<a>]]</a>");

    Options bad = plain; bad.dtd = 2;
    OPT("dtd-two", "<a/>", bad);

    Options deep = plain; deep.depth = 3; deep.attributes = 0;
    OPT("deep-3", "<a><b><c/></b></a>", deep);
    OPT("deep-4", "<a><b><c><d/></c></b></a>", deep);
    OPT("deep-4t", "<a><b><c>t</c></b></a>", deep);
    Options zero = deep; zero.depth = 0;
    OPT("deep-0", "<a><b><c><d/></c></b></a>", zero);
    for (int levels = 255; levels <= 258; levels++) {
        std::string doc;
        for (int i = 0; i < levels; i++) doc += "<a>";
        for (int i = 0; i < levels; i++) doc += "</a>";
        IXmlReader *r = 0;
        CreateXmlReader(__uuidof(IXmlReader), (void **)&r, 0);
        IStream *s = SHCreateMemStream((const BYTE *)doc.data(), (UINT)doc.size());
        r->SetInput(s);
        XmlNodeType type;
        HRESULT hr;
        int nodes = 0;
        while ((hr = r->Read(&type)) == S_OK) nodes++;
        UINT line = 0, pos = 0;
        r->GetLineNumber(&line);
        r->GetLinePosition(&pos);
        printf("levels|%d|%08lx|nodes=%d|at=%u:%u\n", levels, hr, nodes, line, pos);
        r->Release();
    }
}

static void guard_hr(const char *name, HRESULT (*call)(void *), void *arg) {
    __try {
        HRESULT hr = call(arg);
        printf("call|%s|%08lx\n", name, hr);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("call|%s|av\n", name);
    }
}

#define TRY(name, expr) do { \
    __try { HRESULT h_ = (expr); printf("call|%s|%08lx\n", name, h_); } \
    __except (EXCEPTION_EXECUTE_HANDLER) { printf("call|%s|av\n", name); } } while (0)

static void functions() {
    IXmlReader *r = 0;
    void *p = (void *)1;
    HRESULT hr;
    TRY("create", CreateXmlReader(__uuidof(IXmlReader), (void **)&r, 0));
    TRY("create-unknown", CreateXmlReader(__uuidof(IUnknown), &p, 0));
    printf("out|%d\n", p == 0 ? 0 : p == (void *)1 ? 1 : 2);
    p = (void *)1;
    TRY("create-stream", CreateXmlReader(__uuidof(IStream), &p, 0));
    printf("out|%d\n", p == 0 ? 0 : p == (void *)1 ? 1 : 2);
    TRY("create-null", CreateXmlReader(__uuidof(IXmlReader), 0, 0));
    TRY("qi-unknown", r->QueryInterface(__uuidof(IUnknown), &p));
    TRY("qi-stream", r->QueryInterface(__uuidof(IStream), &p));
    printf("out|%d\n", p == 0 ? 0 : p == (void *)1 ? 1 : 2);
    node(r, "fresh", S_OK);
    state(r, "fresh");
    XmlNodeType type = (XmlNodeType)99;
    TRY("read-noinput", r->Read(&type));
    printf("type|%d\n", (int)type);
    state(r, "noinput");
    TRY("first-noinput", r->MoveToFirstAttribute());
    TRY("next-noinput", r->MoveToNextAttribute());
    TRY("element-noinput", r->MoveToElement());
    for (int i = 0; i < 8; i++) {
        LONG_PTR v = 0x1234;
        hr = r->GetProperty(i, &v);
        printf("property|%d|%08lx|%ld\n", i, hr, (long)v);
    }
    static const LONG_PTR values[] = { 0, 1, 2, 100, -1 };
    for (int i = 0; i < 8; i++)
        for (int k = 0; k < 5; k++) {
            // (The reader holds 0, MultiLanguage, and 3, XmlResolver, as interfaces.)
            if ((i == 0 || i == 3) && values[k]) continue;
            hr = r->SetProperty(i, values[k]);
            LONG_PTR v = 0x1234;
            HRESULT g = r->GetProperty(i, &v);
            printf("setproperty|%d|%ld|%08lx|%08lx|%ld\n", i, (long)values[k], hr, g, (long)v);
        }
    TRY("property-null", r->GetProperty(XmlReaderProperty_DtdProcessing, 0));
    TRY("setinput-null", r->SetInput(0));
    state(r, "nullinput");
    IUnknown *other = 0;
    CreateStreamOnHGlobal(0, TRUE, (IStream **)&other);
    TRY("setinput-empty", r->SetInput(other));
    TRY("setinput-reader", r->SetInput(r));
    r->Release();

    CreateXmlReader(__uuidof(IXmlReader), (void **)&r, 0);
    static const char doc[] = "<a xmlns:p=\"u\" b=\"12\" p:c=\"345\"><d>hello world</d></a>";
    IStream *s = SHCreateMemStream((const BYTE *)doc, sizeof(doc) - 1);
    r->SetInput(s);
    TRY("read-null", r->Read(0));
    node(r, "after-null", S_OK);
    TRY("first-on-element", r->MoveToFirstAttribute());
    node(r, "on", S_OK);
    TRY("by-b", r->MoveToAttributeByName(L"b", 0));
    node(r, "on", S_OK);
    TRY("by-b-empty", r->MoveToAttributeByName(L"b", L""));
    TRY("by-c-nons", r->MoveToAttributeByName(L"c", 0));
    node(r, "on", S_OK);
    TRY("by-c", r->MoveToAttributeByName(L"c", L"u"));
    node(r, "on", S_OK);
    TRY("by-missing", r->MoveToAttributeByName(L"zz", 0));
    node(r, "on", S_OK);
    TRY("by-null", r->MoveToAttributeByName(0, 0));
    TRY("element", r->MoveToElement());
    TRY("element-again", r->MoveToElement());
    TRY("next-from-element", r->MoveToNextAttribute());
    node(r, "on", S_OK);
    r->MoveToElement();
    LPCWSTR text_;
    TRY("name-nolength", r->GetLocalName(&text_, 0));
    TRY("value-nolength", r->GetValue(&text_, 0));
    TRY("name-null", r->GetLocalName(0, 0));
    TRY("line-null", r->GetLineNumber(0));
    TRY("pos-null", r->GetLinePosition(0));
    TRY("depth-null", r->GetDepth(0));
    TRY("count-null", r->GetAttributeCount(0));
    TRY("nodetype-null", r->GetNodeType(0));
    text_ = 0;
    UINT n = 0;
    hr = r->GetBaseUri(&text_, &n);
    printf("base|%08lx|%s|%u\n", hr, hr == S_OK ? esc(text_, n).c_str() : "", n);
    r->Read(&type); // <d>
    r->Read(&type); // the text
    WCHAR chunk[32];
    UINT got = 77;
    static const UINT sizes[] = { 4, 0, 1, 20, 4, 4 };
    for (int i = 0; i < 6; i++) {
        got = 77;
        hr = r->ReadValueChunk(chunk, sizes[i], &got);
        printf("chunk|%u|%08lx|%u|%s\n", sizes[i], hr, got, hr == S_OK ? esc(chunk, got).c_str() : "");
    }
    text(r, &IXmlReader::GetValue, "value-after-chunks");
    printf("\n");
    // The same reader given another input, in the middle and at the end.
    for (int i = 0; i < 2; i++) {
        static const char two[] = "<z/>";
        IStream *again = SHCreateMemStream((const BYTE *)two, sizeof(two) - 1);
        printf("reuse|%08lx\n", r->SetInput(again));
        state(r, "reuse");
        node(r, "reused", S_OK);
        while ((hr = r->Read(&type)) == S_OK) node(r, "reused", hr);
        node(r, "reused", hr);
    }
    r->Release();
}

// ---- property keys ---------------------------------------------------------

static const char *guid_hex(const GUID &g) {
    static char out[64];
    const unsigned char *p = (const unsigned char *)&g;
    for (int i = 0; i < 16; i++) sprintf_s(out + 2 * i, 3, "%02x", p[i]);
    return out;
}

static void from(const WCHAR *s) {
    PROPERTYKEY key;
    memset(&key, 0xAA, sizeof(key));
    __try {
        HRESULT hr = PSPropertyKeyFromString(s, &key);
        printf("from|%s|%08lx|%s|%08lx\n", s ? esc(s).c_str() : "(null)", hr, guid_hex(key.fmtid), key.pid);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("from|%s|av\n", s ? esc(s).c_str() : "(null)");
    }
}

#define G L"{F29F85E0-4FF9-1068-AB91-08002B27B3D9}"

static void keys() {
    static const WCHAR *all[] = {
        G L" 2", L"{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 6", G L",6", G L"6", G L"  6", G L"   ,  6", G L"\t6",
        G L"\n6", G L";6", G L":6", G L"x6", G L"}6", L" " G L" 2", G, G L" ", G L",", G L", ", G L" x", G L" 2x", G L" 2 ",
        G L" 2,3", G L" 2.5", G L" -1", G L",-1", G L", -1", G L" -2", G L" +2", G L" 4294967295", G L" 4294967296",
        G L" 4294967298", G L" 99999999999", G L" 0x10", G L" 010", G L",,6", G L" ,,6", G L" , ,6", G L"  , 6", G L",  6",
        G L" 6,", G L"--6", G L" - 6", G L" 1 2", G L" 0", G L" \x0662", L"{f29f85e0-4ff9-1068-ab91-08002b27b3d9} 2",
        L"F29F85E0-4FF9-1068-AB91-08002B27B3D9 2", L"(F29F85E0-4FF9-1068-AB91-08002B27B3D9) 2",
        L"{F29F85E0-4FF9-1068-AB91-08002B27B3D9 2", L"{F29F85E0-4FF9-1068-AB91-08002B27B3D} 2",
        L"{F29F85E0-4FF9-1068-AB91-08002B27B3DG} 2", L"{F29F85E04FF91068AB9108002B27B3D9} 2",
        L"{F29F85E0-4FF9-1068-AB91-08002B27B3D9]6", L"[F29F85E0-4FF9-1068-AB91-08002B27B3D9} 2",
        L"{F29F85E0+4FF9-1068-AB91-08002B27B3D9} 2", L"", L" ", L"{", L"2", L"System.Title",
    };
    for (int i = 0; i < ARRAYSIZE(all); i++) from(all[i]);
    from(0);
    TRY("from-nokey", PSPropertyKeyFromString(G L" 2", 0));
    TRY("from-nothing", PSPropertyKeyFromString(0, 0));

    static const DWORD pids[] = { 0, 2, 100, 0x7FFFFFFF, 0x80000000u, 4294967295u };
    for (int i = 0; i < ARRAYSIZE(pids); i++) {
        PROPERTYKEY key;
        CLSIDFromString(G, &key.fmtid);
        key.pid = pids[i];
        static const UINT sizes[] = { 0, 1, 2, 10, 37, 38, 39, 40, 41, 42, 43, 44, 49, 50, 51, 60 };
        for (int k = 0; k < ARRAYSIZE(sizes); k++) {
            WCHAR out[64];
            for (int j = 0; j < 64; j++) out[j] = 0x5555;
            __try {
                HRESULT hr = PSStringFromPropertyKey(key, out, sizes[k]);
                int used = 64;
                while (used > 0 && out[used - 1] == 0x5555) used--;
                printf("to|%08lx|%u|%08lx|%d|%s\n", pids[i], sizes[k], hr, used, esc(out, used).c_str());
            } __except (EXCEPTION_EXECUTE_HANDLER) {
                printf("to|%08lx|%u|av\n", pids[i], sizes[k]);
            }
        }
    }
    PROPERTYKEY key = { { 0 }, 2 };
    WCHAR out[64];
    TRY("to-nobuffer-0", PSStringFromPropertyKey(key, 0, 0));
    TRY("to-nobuffer-60", PSStringFromPropertyKey(key, 0, 60));
    TRY("to-nokey", PSStringFromPropertyKey(*(PROPERTYKEY *)0, out, 60));
}

int main() {
    setvbuf(stdout, 0, _IONBF, 0);
    CoInitialize(0);
    printf("# documents\n");
    documents();
    printf("# functions\n");
    functions();
    printf("# keys\n");
    keys();
    printf("# entries\n");
    HMODULE m = GetModuleHandleW(L"xmllite.dll");
    static const char *entries[] = { "DllGetClassObject", "DllCanUnloadNow", "DllRegisterServer", "DllUnregisterServer" };
    for (int i = 0; i < 4; i++) printf("entry|%s|%d\n", entries[i], GetProcAddress(m, entries[i]) ? 1 : 0);
    return 0;
}
