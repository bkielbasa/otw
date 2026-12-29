// What PropVariantToString, PropVariantToStringAlloc, PropVariantToGUID and
// PropVariantToUInt32 (PROPSYS.dll) give for each type of value, and what
// PropVariantToString leaves in a buffer too small (#2773).
//
//   propv2773.exe
//
// A value is written "VT:VALUE", VT in hex. OTW's test reads the same text
// to make the same value (crates/otw-win32-com/src/win32/propsys/tests.rs):
//   a number     sixteen hex digits, the eight bytes at the value's offset
//   8, 1e, 1f    the text, %XX for a character; "null": a NULL pointer
//   48           a GUID's text
//   41           a BLOB's bytes in hex
//   1000 + VT    a counted array, its elements between "|"; "none": empty
//   2000 + VT    a SAFEARRAY of the same
//   4000 + VT    a pointer to the number
//
//   cl /EHsc propv2773.cpp ole32.lib oleaut32.lib propsys.lib
#include <windows.h>
#include <objbase.h>
#include <oleauto.h>
#include <propvarutil.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <string>
#include <vector>

static const char *const VALUES[] = {
    // Nothing.
    "0:0000000000000000", "1:0000000000000000",
    // Whole numbers.
    "10:00000000000000fb", "11:00000000000000fb", "2:000000000000fffb", "12:000000000000fffb",
    "3:00000000fffffffb", "3:0000000000003039", "13:00000000fffffffb", "16:00000000fffffffb", "17:00000000fffffffb",
    "14:fffffffffffffffb", "14:0000000000003039", "14:0000000100000000", "15:fffffffffffffffb", "15:00000000ffffffff", "15:0000000100000000",
    // Floating-point ones: 1.5, 2.5, 3.5, -1, -0.4, 0.1, 1/3, 1e20, 1e-5,
    // 123456789.125, 4294967295.4, 4294967296, -0, infinity, not a number.
    "4:000000003fc00000", "4:000000003f8ccccd",
    "5:3ff8000000000000", "5:4004000000000000", "5:400c000000000000", "5:bff0000000000000", "5:bfd999999999999a", "5:3fb999999999999a",
    "5:3fd5555555555555", "5:4415af1d78b58c40", "5:3ee4f8b588e368f1", "5:419d6f3454800000", "5:41efffffffeccccd", "5:41f0000000000000",
    "5:8000000000000000", "5:7ff0000000000000", "5:7ff8000000000000",
    // Truth values, money, dates, errors, a decimal.
    "b:000000000000ffff", "b:0000000000000000", "b:0000000000000001",
    "6:0000000000003039", "6:ffffffffffffffff",
    "7:40e5f90000000000", "7:40e5f91000000000", "7:0000000000000000",
    "40:01dc000000000000", "40:01dc0123456789ab", "40:0000000000000000",
    "a:0000000080070057", "a:0000000000000000",
    "e:0000000000003039",
    // Text.
    "1f:abcdef", "1f:", "1f:null", "1f:caf%e9", "1e:abcdef", "1e:caf%e9", "1e:", "1e:null", "8:abcdef", "8:", "8:null",
    // Text that is a number.
    "1f:123", "1f: 12 ", "1f:+5", "1f:-1", "1f:0x1F", "1f:0X1f", "1f:1.5", "1f:2.5", "1f:1e2", "1f:1,000", "1f:&H10", "1f:12abc",
    "1f:4294967295", "1f:4294967296", "1f:True", "1e:123", "1e:0x1F", "8:123", "8:0x1F",
    // Text that is a GUID, or nearly.
    "1f:{01234567-89ab-cdef-0123-456789abcdef}", "1f:01234567-89ab-cdef-0123-456789abcdef", "1f:{01234567-89AB-CDEF-0123-456789ABCDEF}",
    "1f:{01234567-89ab-cdef-0123-456789abcdef}x", "1f:{01234567-89ab-cdef-0123-456789abcdeg}",
    "1e:{01234567-89ab-cdef-0123-456789abcdef}", "8:{01234567-89ab-cdef-0123-456789abcdef}",
    // A GUID, bytes, a clipboard format and objects that are not there.
    "48:{01234567-89ab-cdef-0123-456789abcdef}", "48:null",
    "41:00112233445566778899aabbccddeeff", "41:001122", "41:none",
    "47:0000000000000000", "d:0000000000000000", "9:0000000000000000", "42:0000000000000000",
    // Counted arrays.
    "101f:abc", "101f:abc|def|ghi", "101f:none", "101f:|x", "101f:a;b|c \"d\"|e f", "101e:abc|def", "1008:abc|def", "101f:123", "101f:123|456",
    "101f:{01234567-89ab-cdef-0123-456789abcdef}",
    "1003:0000000000000005", "1003:0000000000000005|00000000fffffffb", "1013:0000000000000007", "1013:0000000000000007|0000000000000008",
    "1011:00000000000000fb|0000000000000010", "1002:0000000000000005|000000000000fffb", "1015:0000000000000007|0000000100000000",
    "1005:3ff8000000000000|4004000000000000", "100b:000000000000ffff|0000000000000000", "1040:01dc000000000000",
    "1011:00|11|22|33|44|55|66|77|88|99|aa|bb|cc|dd|ee|ff", "1011:00|11|22|33|44|55|66|77|88|99|aa|bb|cc|dd|ee",
    "1048:{01234567-89ab-cdef-0123-456789abcdef}", "1048:{01234567-89ab-cdef-0123-456789abcdef}|{00000000-0000-0000-0000-000000000001}",
    // SAFEARRAYs.
    "2003:0000000000000005", "2003:0000000000000005|0000000000000006", "2008:abc|def", "2008:abc",
    // Pointers to numbers.
    "4013:0000000000000007", "4003:00000000fffffffb",
    // The second round: longer fractions, large and small ones, dates with
    // milliseconds and before 1900 and out of range, text of other forms.
    "5:45246c993044fd54", "5:3e8091f1667f0595", "5:437b69b4ba630f35", "5:430c6bf526340000", "5:4341c37937e08000", "5:4376345785d8a000",
    "5:43abc16d674ec800", "5:3cd203af9ee75616", "5:3c9cd2b297d889bc", "5:fff0000000000000", "5:4345ee2a2eb5a5c4", "5:3fd3333333333334",
    "7:40e5f903f359ff50", "7:bff8000000000000", "7:bff4000000000000", "7:3fefffffff768fa1", "7:4146e36000000000",
    "40:7fffffffffffffff", "40:ffffffffffffffff",
    "1f:00012", "1f:+0x5", "1f:-0", "1f:-5", "1f:+", "1f:0x", "1f:0x1G", "1f:0xFFFFFFFF", "1f:0x123456789", "1f:99999999999999999999",
    "1f:{01234567-89", "1f:{", "1e:{01234567-89ab-cdef-0123-456789abcdef}x",
    "101f:null|x", "101f:null", "1008:null|x", "1008:", "1013:none", "1011:00000000000000fb", "4008:abc", "400b:000000000000ffff", "4005:3ff8000000000000",
    // The third: where the spaces are, octal text, what 15 digits hold.
    "1f: 12", "1f:12 ", "1f:%0912", "1f:09", "1f:+-5", "1f:0", "1f:18446744073709551616", "1f:0777",
    "5:3e7ad7f29abcaf48", "5:3e8421f5f40d8376", "5:42dc12218377de40", "5:3f1a36e2eb1c432d", "5:4023bd3cc9be45de", "5:3ee9e409301b5a02",
    // No type there is.
    "50:0000000000000000", "fff:0000000000000000",
};

static std::vector<std::string> split(const std::string &text)
{
    std::vector<std::string> out;
    if (text == "none")
        return out;
    size_t from = 0;
    for (;;) {
        size_t end = text.find('|', from);
        out.push_back(text.substr(from, end == std::string::npos ? end : end - from));
        if (end == std::string::npos)
            return out;
        from = end + 1;
    }
}
static std::string plain(const std::string &text)
{
    std::string out;
    for (size_t i = 0; i < text.size(); i++) {
        if (text[i] == '%' && i + 2 < text.size()) {
            out += (char)strtoul(text.substr(i + 1, 2).c_str(), 0, 16);
            i += 2;
        } else {
            out += text[i];
        }
    }
    return out;
}
static std::wstring wide(const std::string &text)
{
    std::wstring out;
    for (char c : plain(text))
        out += (wchar_t)(unsigned char)c;
    return out;
}
static GUID guid(const std::string &text)
{
    GUID g = {};
    IIDFromString(wide(text).c_str(), &g);
    return g;
}
static ULONGLONG number(const std::string &text) { return _strtoui64(text.c_str(), 0, 16); }

static size_t size_of(VARTYPE vt)
{
    switch (vt) {
    case VT_I1: case VT_UI1: return 1;
    case VT_I2: case VT_UI2: case VT_BOOL: return 2;
    case VT_I8: case VT_UI8: case VT_R8: case VT_CY: case VT_DATE: case VT_FILETIME: return 8;
    case VT_CLSID: return 16;
    case VT_LPSTR: case VT_LPWSTR: case VT_BSTR: return sizeof(void *);
    default: return 4;
    }
}
/* One value's bytes at `at`. (Nothing is freed: the program is short.) */
static void element(VARTYPE vt, const std::string &text, void *at)
{
    if (vt == VT_LPWSTR || vt == VT_BSTR || vt == VT_LPSTR || vt == VT_CLSID) {
        void *p = 0;
        if (text != "null") {
            if (vt == VT_BSTR) {
                p = SysAllocString(wide(text).c_str());
            } else if (vt == VT_LPWSTR) {
                std::wstring w = wide(text);
                p = CoTaskMemAlloc((w.size() + 1) * 2);
                memcpy(p, w.c_str(), (w.size() + 1) * 2);
            } else if (vt == VT_LPSTR) {
                std::string s = plain(text);
                p = CoTaskMemAlloc(s.size() + 1);
                memcpy(p, s.c_str(), s.size() + 1);
            } else {
                p = CoTaskMemAlloc(16);
                *(GUID *)p = guid(text);
            }
        }
        *(void **)at = p;
        return;
    }
    ULONGLONG n = number(text);
    memcpy(at, &n, size_of(vt));
}
static void make(const char *spec, PROPVARIANT *v)
{
    memset(v, 0, sizeof *v);
    const char *colon = strchr(spec, ':');
    VARTYPE vt = (VARTYPE)strtoul(spec, 0, 16), base = vt & 0xFFF;
    std::string text = colon + 1;
    v->vt = vt;
    if (vt & VT_VECTOR) {
        std::vector<std::string> parts = split(text);
        size_t size = size_of(base);
        BYTE *data = (BYTE *)CoTaskMemAlloc(parts.size() * size + 1);
        for (size_t i = 0; i < parts.size(); i++) {
            if (base == VT_CLSID)
                ((GUID *)data)[i] = guid(parts[i]);
            else
                element(base, parts[i], data + i * size);
        }
        v->cal.cElems = (ULONG)parts.size();
        v->cal.pElems = (LONG *)data;
    } else if (vt & VT_ARRAY) {
        std::vector<std::string> parts = split(text);
        SAFEARRAY *array = SafeArrayCreateVector(base, 0, (ULONG)parts.size());
        for (size_t i = 0; i < parts.size(); i++)
            element(base, parts[i], (BYTE *)array->pvData + i * size_of(base));
        v->parray = array;
    } else if (vt & VT_BYREF) {
        v->pulVal = (ULONG *)CoTaskMemAlloc(8);
        element(base, text, v->pulVal);
    } else if (vt == VT_BLOB) {
        std::vector<BYTE> bytes;
        for (size_t i = 0; text != "none" && i + 1 < text.size(); i += 2)
            bytes.push_back((BYTE)strtoul(text.substr(i, 2).c_str(), 0, 16));
        v->blob.cbSize = (ULONG)bytes.size();
        v->blob.pBlobData = (BYTE *)CoTaskMemAlloc(bytes.size() + 1);
        if (!bytes.empty())
            memcpy(v->blob.pBlobData, &bytes[0], bytes.size());
    } else if (vt == VT_LPWSTR || vt == VT_LPSTR || vt == VT_BSTR || vt == VT_CLSID) {
        element(vt, text, &v->pwszVal);
    } else {
        v->uhVal.QuadPart = number(text);
    }
}

/* Text as printed: %XXXX for what is not plain ASCII. */
static std::string shown(const wchar_t *s, size_t n)
{
    std::string out;
    for (size_t i = 0; i < n; i++) {
        char piece[8];
        if (s[i] >= 0x20 && s[i] < 0x7F && s[i] != '%')
            sprintf_s(piece, "%c", (char)s[i]);
        else
            sprintf_s(piece, "%%%04x", s[i]);
        out += piece;
    }
    return out;
}
static HRESULT to_string(const PROPVARIANT *v, wchar_t *buffer, UINT count)
{
    __try {
        return PropVariantToString(*v, buffer, count);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return GetExceptionCode();
    }
}
static HRESULT to_alloc(const PROPVARIANT *v, wchar_t **out)
{
    __try {
        return PropVariantToStringAlloc(*v, out);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return GetExceptionCode();
    }
}
static HRESULT to_guid(const PROPVARIANT *v, GUID *out)
{
    __try {
        return PropVariantToGUID(*v, out);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return GetExceptionCode();
    }
}
static HRESULT to_u32(const PROPVARIANT *v, ULONG *out)
{
    __try {
        return PropVariantToUInt32(*v, out);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return GetExceptionCode();
    }
}

static wchar_t g_buffer[512];
static void one(const char *spec)
{
    PROPVARIANT v;
    make(spec, &v);
    memset(g_buffer, 0xCC, sizeof g_buffer);
    HRESULT hr = to_string(&v, g_buffer, 512);
    printf("string %s = %08lx %s\n", spec, hr, g_buffer[0] == 0xCCCC ? "unwritten" : ("'" + shown(g_buffer, wcslen(g_buffer)) + "'").c_str());
    wchar_t *text = (wchar_t *)0x77;
    hr = to_alloc(&v, &text);
    printf("alloc %s = %08lx %s\n", spec, hr, text == (wchar_t *)0x77 ? "unwritten" : !text ? "null" : ("'" + shown(text, wcslen(text)) + "'").c_str());
    GUID g;
    memset(&g, 0xCC, sizeof g);
    hr = to_guid(&v, &g);
    printf("guid %s = %08lx ", spec, hr);
    for (int i = 0; i < 16; i++)
        printf("%02x", ((BYTE *)&g)[i]);
    ULONG n = 0xCCCCCCCC;
    hr = to_u32(&v, &n);
    printf("\nu32 %s = %08lx %08lx\n", spec, hr, n);
}

int main()
{
    CoInitializeEx(0, COINIT_APARTMENTTHREADED);
    for (const char *spec : VALUES)
        one(spec);
    // The buffer's units after the call: "#" is one left as it was, "@" the
    // terminating zero, others the character.
    static const char *const SMALL[] = {
        "1f:abcdef", "1f:", "1f:null", "1e:abcdef", "8:abcdef", "3:0000000000003039", "0:0000000000000000", "101f:abc|def",
        "48:{01234567-89ab-cdef-0123-456789abcdef}", "41:001122", "101f:none", "b:000000000000ffff",
    };
    for (const char *spec : SMALL) {
        PROPVARIANT v;
        make(spec, &v);
        for (UINT count : {0u, 1u, 2u, 3u, 5u, 6u, 7u, 8u, 9u, 39u}) {
            memset(g_buffer, 0xCC, sizeof g_buffer);
            HRESULT hr = to_string(&v, g_buffer, count);
            printf("small %s %u = %08lx ", spec, count, hr);
            for (int i = 0; i < 40; i++)
                printf("%s", g_buffer[i] == 0xCCCC ? "#" : !g_buffer[i] ? "@" : shown(g_buffer + i, 1).c_str());
            printf("\n");
        }
        printf("no-buffer %s 0 = %08lx\n", spec, to_string(&v, 0, 0));
        printf("no-buffer %s 8 = %08lx\n", spec, to_string(&v, 0, 8));
    }
    // What the thread's locale changes.
    SetThreadLocale(MAKELCID(MAKELANGID(LANG_GERMAN, SUBLANG_GERMAN), SORT_DEFAULT));
    printf("# de-DE\n");
    for (const char *spec : {"5:3ff8000000000000", "7:40e5f91000000000", "40:01dc0123456789ab", "b:000000000000ffff", "6:0000000000003039", "1f:1,5", "1f:1.5"})
        one(spec);
    fflush(stdout);
    TerminateProcess(GetCurrentProcess(), 0);
    return 0;
}
