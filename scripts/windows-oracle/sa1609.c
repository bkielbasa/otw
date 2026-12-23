/* What oleaut32 does with SAFEARRAYs, error objects and VARIANT
 * conversions (#1609):
 *
 *   ord   the ordinals of oleaut32's exports these use (its export table);
 *   ct    VariantChangeTypeEx of each input to each type, in locales 0x409
 *         and 0x407, with flags 0 and the boolean ones;
 *   fn    the Var*From* functions called directly (their LCID and flags);
 *   sa    SafeArray*: descriptors, the hidden fields before them,
 *         features per type, bounds, elements, locks, Redim, Copy,
 *         records;
 *   ei    CreateErrorInfo's object, SetErrorInfo and GetErrorInfo per
 *         thread;
 *   vc    VariantCopy, VariantCopyInd, VariantClear and VariantChangeType
 *         of references and bad types;
 *   ar1633  DECIMAL and CURRENCY arithmetic, VarR8Round, VarR8Pow,
 *         VarR4CmpR8, VarBstrCat and VarBstrCmp (#1633);
 *   dp1634  Var*FromDisp and VariantChangeTypeEx of a counted IDispatch
 *         (#1634);
 *   rc1635  IRecordInfo from GetRecordInfoFromTypeInfo and
 *         GetRecordInfoFromGuids over a library CreateTypeLib2 made, and
 *         records in VARIANTs and SAFEARRAYs (#1635);
 *   ms1636  LHashValOfNameSys(A), SetOaNoCache, SafeArrayAddRef and
 *         its Release functions, SysAddRefString and SysReleaseString,
 *         OleCreatePropertyFrame(Indirect), CreateTypeLib(2) (#1636).
 *   bs1683  (`sa1609 bs1683`) SysFreeString, VariantClear, SysReAllocString
 *         and SafeArrayDestroy of a BSTR SysAddRefString added a
 *         reference to: whether the string stays (#1683).
 *
 * Values print typed: I4:5, R8:x<bits>, S:"text" (\uXXXX escapes),
 * DEC:sign:scale:hi32:lo64, CY:int64, DATE:x<bits>, BOOL:-1.
 *
 *   cl /nologo /W3 /MT sa1609.c oleaut32.lib ole32.lib uuid.lib
 *   sa1609.exe > sa1609.txt
 */
#define COBJMACROS
#define _CRT_SECURE_NO_WARNINGS
#include <windows.h>
#include <oleauto.h>
#include <stdio.h>
#include <string.h>
#include <math.h>

/* ---- printing ---------------------------------------------------- */

static void put_wide(const WCHAR *s, UINT n) {
    UINT i;
    putchar('"');
    for (i = 0; i < n; i++) {
        WCHAR c = s[i];
        if (c >= 0x20 && c < 0x7f && c != '"' && c != '\\') putchar((char)c);
        else printf("\\u%04X", c);
    }
    putchar('"');
}

static void put_bstr(BSTR b) {
    if (!b) { printf("S:NULL"); return; }
    printf("S:");
    put_wide(b, SysStringLen(b));
}

static void put_value(VARIANT *v) {
    VARTYPE vt = V_VT(v);
    switch (vt) {
    case VT_EMPTY: printf("EMPTY"); break;
    case VT_NULL: printf("NULL"); break;
    case VT_I1: printf("I1:%d", V_I1(v)); break;
    case VT_UI1: printf("UI1:%u", V_UI1(v)); break;
    case VT_I2: printf("I2:%d", V_I2(v)); break;
    case VT_UI2: printf("UI2:%u", V_UI2(v)); break;
    case VT_I4: printf("I4:%ld", V_I4(v)); break;
    case VT_UI4: printf("UI4:%lu", V_UI4(v)); break;
    case VT_INT: printf("INT:%d", V_INT(v)); break;
    case VT_UINT: printf("UINT:%u", V_UINT(v)); break;
    case VT_I8: printf("I8:%lld", V_I8(v)); break;
    case VT_UI8: printf("UI8:%llu", V_UI8(v)); break;
    case VT_R4: { float f = V_R4(v); unsigned int b; memcpy(&b, &f, 4); printf("R4:x%08x", b); break; }
    case VT_R8: { double d = V_R8(v); unsigned long long b; memcpy(&b, &d, 8); printf("R8:x%016llx", b); break; }
    case VT_DATE: { double d = V_DATE(v); unsigned long long b; memcpy(&b, &d, 8); printf("DATE:x%016llx", b); break; }
    case VT_CY: printf("CY:%lld", V_CY(v).int64); break;
    case VT_BOOL: printf("BOOL:%d", V_BOOL(v)); break;
    case VT_ERROR: printf("ERROR:x%08lx", V_ERROR(v)); break;
    case VT_BSTR: put_bstr(V_BSTR(v)); break;
    case VT_DECIMAL: {
        DECIMAL *d = &V_DECIMAL(v);
        printf("DEC:%u:%u:%lu:%llu", d->sign, d->scale, d->Hi32, d->Lo64);
        break;
    }
    default: printf("VT:%u", vt); break;
    }
}

/* ---- inputs ------------------------------------------------------ */

static VARIANT inputs[200];
static int n_inputs;

static VARIANT *add(VARTYPE vt) {
    VARIANT *v = &inputs[n_inputs++];
    VariantInit(v);
    V_VT(v) = vt;
    return v;
}
static void in_i(VARTYPE vt, long long x) {
    VARIANT *v = add(vt);
    switch (vt) {
    case VT_I1: V_I1(v) = (CHAR)x; break;
    case VT_UI1: V_UI1(v) = (BYTE)x; break;
    case VT_I2: V_I2(v) = (SHORT)x; break;
    case VT_UI2: V_UI2(v) = (USHORT)x; break;
    case VT_I4: V_I4(v) = (LONG)x; break;
    case VT_UI4: V_UI4(v) = (ULONG)x; break;
    case VT_INT: V_INT(v) = (INT)x; break;
    case VT_UINT: V_UINT(v) = (UINT)x; break;
    case VT_I8: V_I8(v) = x; break;
    case VT_UI8: V_UI8(v) = (ULONGLONG)x; break;
    case VT_CY: V_CY(v).int64 = x; break;
    case VT_BOOL: V_BOOL(v) = (VARIANT_BOOL)x; break;
    case VT_ERROR: V_ERROR(v) = (SCODE)x; break;
    }
}
static void in_r8(double d) { V_R8(add(VT_R8)) = d; }
static void in_r4(float f) { V_R4(add(VT_R4)) = f; }
static void in_date(double d) { V_DATE(add(VT_DATE)) = d; }
static void in_s(const WCHAR *s) { V_BSTR(add(VT_BSTR)) = SysAllocString(s); }
static void in_dec(BYTE sign, BYTE scale, ULONG hi, ULONGLONG lo) {
    VARIANT *v = &inputs[n_inputs++];
    DECIMAL *d = &V_DECIMAL(v);
    memset(v, 0, sizeof *v);
    d->sign = sign; d->scale = scale; d->Hi32 = hi; d->Lo64 = lo;
    V_VT(v) = VT_DECIMAL;
}

static void make_inputs(void) {
    add(VT_EMPTY);
    add(VT_NULL);
    in_i(VT_I2, -1); in_i(VT_I2, 32767); in_i(VT_I2, -32768);
    in_i(VT_I4, 0); in_i(VT_I4, 1); in_i(VT_I4, 255); in_i(VT_I4, 256); in_i(VT_I4, 65536);
    in_i(VT_I4, -2147483647 - 1); in_i(VT_I4, 2147483647);
    in_i(VT_UI1, 255); in_i(VT_I1, -128); in_i(VT_UI2, 65535); in_i(VT_UI4, 4294967295LL);
    in_i(VT_I8, 9223372036854775807LL); in_i(VT_I8, -9223372036854775807LL - 1); in_i(VT_I8, 4294967296LL);
    in_i(VT_UI8, -1); in_i(VT_INT, 7); in_i(VT_UINT, 7);
    in_r4(2.5f); in_r4(1.1f); in_r4(16777217.0f); in_r4(3.4e38f);
    in_r8(0.5); in_r8(1.5); in_r8(2.5); in_r8(-0.5); in_r8(-1.5); in_r8(-2.5);
    in_r8(0.49999999999999994); in_r8(2147483647.5); in_r8(2147483648.0); in_r8(-2147483648.5);
    in_r8(1e20); in_r8(1.0 / 3); in_r8(123456789.123456789); in_r8(1e-5); in_r8(3.14159265358979);
    in_r8(0.1); in_r8(-0.0); in_r8(1e300); in_r8(32767.5); in_r8(255.5); in_r8(0.00005); in_r8(0.00015);
    in_r8(12345.678901234567); in_r8(1e15); in_r8(1e16); in_r8(-1e-300);
    in_i(VT_CY, 25000); in_i(VT_CY, 15000); in_i(VT_CY, -25000); in_i(VT_CY, 12345678);
    in_i(VT_CY, 9223372036854775807LL); in_i(VT_CY, 5); in_i(VT_CY, 0);
    in_date(0); in_date(45000.5); in_date(45000.25); in_date(-1.25); in_date(-0.5); in_date(1.0 / 3);
    in_date(2958465.99999); in_date(2958466.0); in_date(-657435.0); in_date(-657436.0); in_date(36526.0 + 1.0 / 86400);
    in_date(46014.627835648); /* 2025-12-23 15:04:05 */
    in_i(VT_BOOL, -1); in_i(VT_BOOL, 0); in_i(VT_BOOL, 1);
    in_dec(0, 1, 0, 15); in_dec(0, 1, 0, 25); in_dec(0x80, 1, 0, 25); in_dec(0, 4, 0, 1);
    in_dec(0, 0, 0xFFFFFFFF, 0xFFFFFFFFFFFFFFFFULL); in_dec(0, 28, 0xFFFFFFFF, 0xFFFFFFFFFFFFFFFFULL);
    in_dec(0, 5, 0, 5); in_dec(0, 3, 0, 123456789); in_dec(0x80, 0, 0, 0); in_dec(0, 2, 0, 1234567);
    in_dec(0, 0, 0, 2147483648ULL);
    in_i(VT_ERROR, 0x80020004);
    in_s(L"12"); in_s(L" 12 "); in_s(L"-12"); in_s(L"+12"); in_s(L"1,234"); in_s(L"1.234");
    in_s(L"1,5"); in_s(L"1.5"); in_s(L"2.5"); in_s(L"3.5"); in_s(L"-2.5"); in_s(L"1e3"); in_s(L"1E+3");
    in_s(L"&HFF"); in_s(L"&O17"); in_s(L"&h7FFFFFFF"); in_s(L"&HFFFF"); in_s(L"abc"); in_s(L""); in_s(L"12abc");
    in_s(L"$1.50"); in_s(L"(5)"); in_s(L"1 234"); in_s(L"32768"); in_s(L"4294967296"); in_s(L"0.00001");
    in_s(L"79228162514264337593543950335"); in_s(L"1.23456789012345678901234567890");
    in_s(L"True"); in_s(L"False"); in_s(L"true"); in_s(L"#TRUE#"); in_s(L"-1"); in_s(L"0"); in_s(L"Wahr"); in_s(L"Falsch");
    in_s(L"12/23/2026"); in_s(L"12/23/2026 3:04:05 PM"); in_s(L"23.12.2026"); in_s(L"23.12.2026 15:04:05");
    in_s(L"2026-12-23"); in_s(L"15:04"); in_s(L"3:04 PM"); in_s(L"Dec 23, 2026"); in_s(L"1/2/2003");
    in_s(L"13/1/2003"); in_s(L"45000"); in_s(L"1.5e-3"); in_s(L"1,5,0"); in_s(L"1.234,5"); in_s(L"1,234.5");
    in_s(L"\x20AC" L"1"); in_s(L"1.5\x20AC"); in_s(L"12.");
}

static const VARTYPE targets[] = {
    VT_EMPTY, VT_NULL, VT_I2, VT_I4, VT_R4, VT_R8, VT_CY, VT_DATE, VT_BSTR, VT_BOOL, VT_DECIMAL,
    VT_I1, VT_UI1, VT_UI2, VT_UI4, VT_I8, VT_UI8, VT_INT, VT_UINT,
};

static void ct(LCID lcid, USHORT flags, VARIANT *in, VARTYPE to) {
    VARIANT src, dst;
    HRESULT hr;
    VariantInit(&src);
    VariantInit(&dst);
    VariantCopy(&src, in);
    hr = VariantChangeTypeEx(&dst, &src, lcid, flags, to);
    printf("ct %04lx %02x ", lcid, flags);
    put_value(in);
    printf(" %u -> %08lx ", to, hr);
    if (SUCCEEDED(hr)) put_value(&dst); else printf("-");
    printf("\n");
    VariantClear(&dst);
    VariantClear(&src);
}

static void conversions(void) {
    int i, t;
    static const VARTYPE odd[] = {VT_DISPATCH, VT_ERROR, VT_VARIANT, VT_UNKNOWN, VT_RECORD, 0x7F, VT_I4 | VT_BYREF, VT_I4 | VT_ARRAY, 15, VT_LPWSTR};
    for (i = 0; i < n_inputs; i++)
        for (t = 0; t < sizeof targets / sizeof *targets; t++) ct(0x409, 0, &inputs[i], targets[t]);
    for (i = 0; i < n_inputs; i++)
        for (t = 0; t < sizeof targets / sizeof *targets; t++)
            if (V_VT(&inputs[i]) == VT_BSTR || targets[t] == VT_BSTR) ct(0x407, 0, &inputs[i], targets[t]);
    /* the flags, for booleans and strings */
    for (i = 0; i < n_inputs; i++) {
        VARTYPE vt = V_VT(&inputs[i]);
        if (vt != VT_BOOL && vt != VT_BSTR && vt != VT_DATE) continue;
        {
            static const USHORT flags[] = {VARIANT_ALPHABOOL, VARIANT_LOCALBOOL, VARIANT_ALPHABOOL | VARIANT_LOCALBOOL, VARIANT_NOUSEROVERRIDE, VARIANT_NOVALUEPROP};
            static const LCID lcids[] = {0x409, 0x407};
            int f, l;
            for (l = 0; l < 2; l++)
                for (f = 0; f < 5; f++) {
                    if (vt == VT_BSTR) { ct(lcids[l], flags[f], &inputs[i], VT_BOOL); ct(lcids[l], flags[f], &inputs[i], VT_DATE); }
                    else ct(lcids[l], flags[f], &inputs[i], VT_BSTR);
                }
        }
    }
    /* odd targets, a few inputs */
    for (i = 0; i < n_inputs; i++) {
        VARTYPE vt = V_VT(&inputs[i]);
        if (i > 6 && vt != VT_BSTR && vt != VT_R8 && vt != VT_DECIMAL) continue;
        if (vt == VT_BSTR && i % 8) continue;
        for (t = 0; t < sizeof odd / sizeof *odd; t++) ct(0x409, 0, &inputs[i], odd[t]);
    }
}

/* ---- direct functions --------------------------------------------- */

static void fn_head(const char *name, LCID lcid, ULONG flags) { printf("fn %s %04lx %02lx ", name, lcid, flags); }
static void fn_tail(HRESULT hr, VARIANT *out) {
    printf(" -> %08lx ", hr);
    if (SUCCEEDED(hr)) put_value(out); else printf("-");
    printf("\n");
    VariantClear(out);
}
static VARIANT tmp_in;
static VARIANT *r8v(double d) { VariantInit(&tmp_in); V_VT(&tmp_in) = VT_R8; V_R8(&tmp_in) = d; return &tmp_in; }

static void direct(void) {
    VARIANT out, in;
    HRESULT hr;
    static const double r8s[] = {0.5, 1.5, 2.5, -2.5, 2147483647.5, 1e20, 1.0 / 3, 0.00005, 0.00015, 255.5, -0.5};
    static const LCID lcids[] = {0x409, 0x407};
    int i, l;
    static const WCHAR *strs[] = {L"12", L"1,5", L"1.5", L"&HFF", L"abc", L"12/23/2026", L"23.12.2026 15:04:05", L"3:04 PM", L"True", L"Wahr", L"1e3", L"2.5"};
    for (i = 0; i < sizeof r8s / sizeof *r8s; i++) {
        VariantInit(&out); V_VT(&out) = VT_I4; fn_head("VarI4FromR8", 0, 0); put_value(r8v(r8s[i])); hr = VarI4FromR8(r8s[i], &V_I4(&out)); fn_tail(hr, &out);
        VariantInit(&out); V_VT(&out) = VT_I2; fn_head("VarI2FromR8", 0, 0); put_value(r8v(r8s[i])); hr = VarI2FromR8(r8s[i], &V_I2(&out)); fn_tail(hr, &out);
        VariantInit(&out); V_VT(&out) = VT_UI1; fn_head("VarUI1FromR8", 0, 0); put_value(r8v(r8s[i])); hr = VarUI1FromR8(r8s[i], &V_UI1(&out)); fn_tail(hr, &out);
        VariantInit(&out); V_VT(&out) = VT_CY; fn_head("VarCyFromR8", 0, 0); put_value(r8v(r8s[i])); hr = VarCyFromR8(r8s[i], &V_CY(&out)); fn_tail(hr, &out);
        VariantInit(&out); fn_head("VarDecFromR8", 0, 0); put_value(r8v(r8s[i])); hr = VarDecFromR8(r8s[i], &V_DECIMAL(&out)); V_VT(&out) = VT_DECIMAL; fn_tail(hr, &out);
        for (l = 0; l < 2; l++) {
            VariantInit(&out); V_VT(&out) = VT_BSTR; V_BSTR(&out) = NULL;
            fn_head("VarBstrFromR8", lcids[l], 0); put_value(r8v(r8s[i])); hr = VarBstrFromR8(r8s[i], lcids[l], 0, &V_BSTR(&out)); fn_tail(hr, &out);
        }
    }
    for (i = 0; i < sizeof strs / sizeof *strs; i++) {
        for (l = 0; l < 2; l++) {
            ULONG flags;
            VariantInit(&in); V_VT(&in) = VT_BSTR; V_BSTR(&in) = SysAllocString(strs[i]);
            VariantInit(&out); V_VT(&out) = VT_I4; fn_head("VarI4FromStr", lcids[l], 0); put_value(&in); hr = VarI4FromStr(strs[i], lcids[l], 0, &V_I4(&out)); fn_tail(hr, &out);
            VariantInit(&out); V_VT(&out) = VT_R8; fn_head("VarR8FromStr", lcids[l], 0); put_value(&in); hr = VarR8FromStr(strs[i], lcids[l], 0, &V_R8(&out)); fn_tail(hr, &out);
            for (flags = 0; flags <= 2; flags++) {
                VariantInit(&out); V_VT(&out) = VT_DATE; fn_head("VarDateFromStr", lcids[l], flags); put_value(&in); hr = VarDateFromStr(strs[i], lcids[l], flags, &V_DATE(&out)); fn_tail(hr, &out);
            }
            for (flags = 0; flags <= 0x10; flags += 0x10) {
                VariantInit(&out); V_VT(&out) = VT_BOOL; fn_head("VarBoolFromStr", lcids[l], flags); put_value(&in); hr = VarBoolFromStr(strs[i], lcids[l], flags, &V_BOOL(&out)); fn_tail(hr, &out);
            }
            VariantInit(&out); fn_head("VarDecFromStr", lcids[l], 0); put_value(&in); hr = VarDecFromStr(strs[i], lcids[l], 0, &V_DECIMAL(&out)); V_VT(&out) = VT_DECIMAL; fn_tail(hr, &out);
            VariantClear(&in);
        }
    }
    for (l = 0; l < 2; l++) {
        static const ULONG bflags[] = {0, VAR_LOCALBOOL, VARIANT_ALPHABOOL, VAR_LOCALBOOL | VARIANT_ALPHABOOL};
        static const double dates[] = {0, 45000.5, 46014.627835648, -1.25, 1.0 / 3, 2958465.99999};
        int f;
        for (f = 0; f < 4; f++) {
            short b;
            for (b = -1; b <= 0; b++) {
                VariantInit(&in); V_VT(&in) = VT_BOOL; V_BOOL(&in) = b;
                VariantInit(&out); V_VT(&out) = VT_BSTR; V_BSTR(&out) = NULL;
                fn_head("VarBstrFromBool", lcids[l], bflags[f]); put_value(&in); hr = VarBstrFromBool(b, lcids[l], bflags[f], &V_BSTR(&out)); fn_tail(hr, &out);
            }
        }
        for (i = 0; i < sizeof dates / sizeof *dates; i++) {
            ULONG flags;
            for (flags = 0; flags <= 2; flags++) {
                VariantInit(&in); V_VT(&in) = VT_DATE; V_DATE(&in) = dates[i];
                VariantInit(&out); V_VT(&out) = VT_BSTR; V_BSTR(&out) = NULL;
                fn_head("VarBstrFromDate", lcids[l], flags); put_value(&in); hr = VarBstrFromDate(dates[i], lcids[l], flags, &V_BSTR(&out)); fn_tail(hr, &out);
            }
        }
    }
    /* decimals to currency and back */
    {
        static const struct { BYTE sign, scale; ULONG hi; ULONGLONG lo; } decs[] = {
            {0, 5, 0, 5}, {0, 5, 0, 15}, {0, 5, 0, 25}, {0x80, 5, 0, 25}, {0, 0, 0, 922337203685477ULL}, {0, 0, 0, 922337203685478ULL},
            {0, 28, 0xFFFFFFFF, 0xFFFFFFFFFFFFFFFFULL}, {0, 1, 0, 15}, {0, 6, 0, 123456789},
        };
        for (i = 0; i < sizeof decs / sizeof *decs; i++) {
            DECIMAL d;
            memset(&d, 0, sizeof d);
            d.sign = decs[i].sign; d.scale = decs[i].scale; d.Hi32 = decs[i].hi; d.Lo64 = decs[i].lo;
            VariantInit(&in); V_DECIMAL(&in) = d; V_VT(&in) = VT_DECIMAL;
            VariantInit(&out); V_VT(&out) = VT_CY; fn_head("VarCyFromDec", 0, 0); put_value(&in); hr = VarCyFromDec(&d, &V_CY(&out)); fn_tail(hr, &out);
            VariantInit(&out); V_VT(&out) = VT_I4; fn_head("VarI4FromDec", 0, 0); put_value(&in); hr = VarI4FromDec(&d, &V_I4(&out)); fn_tail(hr, &out);
            VariantInit(&out); V_VT(&out) = VT_R8; fn_head("VarR8FromDec", 0, 0); put_value(&in); hr = VarR8FromDec(&d, &V_R8(&out)); fn_tail(hr, &out);
        }
        {
            static const LONGLONG cys[] = {25000, 5, -15000, 9223372036854775807LL};
            for (i = 0; i < 4; i++) {
                CY cy; cy.int64 = cys[i];
                VariantInit(&in); V_VT(&in) = VT_CY; V_CY(&in) = cy;
                VariantInit(&out); fn_head("VarDecFromCy", 0, 0); put_value(&in); hr = VarDecFromCy(cy, &V_DECIMAL(&out)); V_VT(&out) = VT_DECIMAL; fn_tail(hr, &out);
                VariantInit(&out); V_VT(&out) = VT_BSTR; V_BSTR(&out) = NULL;
                fn_head("VarBstrFromCy", 0x407, 0); put_value(&in); hr = VarBstrFromCy(cy, 0x407, 0, &V_BSTR(&out)); fn_tail(hr, &out);
            }
        }
    }
}

/* ---- a counted IUnknown and an IRecordInfo -------------------------- */

static char rec_log[512];
static void log_call(const char *what) { if (strlen(rec_log) < 480) { strcat(rec_log, what); strcat(rec_log, ","); } }

static LONG unk_refs = 1;
static HRESULT STDMETHODCALLTYPE unk_qi(IUnknown *This, REFIID iid, void **out) { *out = This; InterlockedIncrement(&unk_refs); return S_OK; }
static ULONG STDMETHODCALLTYPE unk_addref(IUnknown *This) { log_call("AddRef"); return InterlockedIncrement(&unk_refs); }
static ULONG STDMETHODCALLTYPE unk_release(IUnknown *This) { log_call("Release"); return InterlockedDecrement(&unk_refs); }
static void *unk_vtbl[] = {(void *)unk_qi, (void *)unk_addref, (void *)unk_release};
static struct { void **vtbl; } unk_obj = {unk_vtbl};
#define FAKE_UNK ((IUnknown *)&unk_obj)

static LONG rec_refs = 1;
static HRESULT STDMETHODCALLTYPE rec_qi(void *This, REFIID iid, void **out) { *out = NULL; return E_NOINTERFACE; }
static ULONG STDMETHODCALLTYPE rec_addref(void *This) { log_call("RAddRef"); return InterlockedIncrement(&rec_refs); }
static ULONG STDMETHODCALLTYPE rec_release(void *This) { log_call("RRelease"); return InterlockedDecrement(&rec_refs); }
static HRESULT STDMETHODCALLTYPE rec_init(void *This, PVOID p) { log_call("RecordInit"); memset(p, 0x11, 12); return S_OK; }
static HRESULT STDMETHODCALLTYPE rec_clear(void *This, PVOID p) { log_call("RecordClear"); return S_OK; }
static HRESULT STDMETHODCALLTYPE rec_copy(void *This, PVOID from, PVOID to) { log_call("RecordCopy"); memcpy(to, from, 12); return S_OK; }
static HRESULT STDMETHODCALLTYPE rec_guid(void *This, GUID *g) { log_call("GetGuid"); memset(g, 0, sizeof *g); return S_OK; }
static HRESULT STDMETHODCALLTYPE rec_name(void *This, BSTR *b) { log_call("GetName"); *b = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE rec_size(void *This, ULONG *n) { log_call("GetSize"); *n = 12; return S_OK; }
static HRESULT STDMETHODCALLTYPE rec_other(void *This) { log_call("Other"); return E_NOTIMPL; }
static void *rec_vtbl[] = {
    (void *)rec_qi, (void *)rec_addref, (void *)rec_release, (void *)rec_init, (void *)rec_clear, (void *)rec_copy,
    (void *)rec_guid, (void *)rec_name, (void *)rec_size, (void *)rec_other, (void *)rec_other, (void *)rec_other,
    (void *)rec_other, (void *)rec_other, (void *)rec_other, (void *)rec_other, (void *)rec_other, (void *)rec_other, (void *)rec_other,
};
static struct { void **vtbl; } rec_obj = {rec_vtbl};
#define FAKE_REC ((IRecordInfo *)&rec_obj)

static void show_log(void) { printf(" log=%s", rec_log[0] ? rec_log : "-"); rec_log[0] = 0; }

/* ---- safe arrays -------------------------------------------------- */

static void put_guid(const GUID *g) {
    printf("%08lx-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x", g->Data1, g->Data2, g->Data3, g->Data4[0], g->Data4[1],
           g->Data4[2], g->Data4[3], g->Data4[4], g->Data4[5], g->Data4[6], g->Data4[7]);
}

static void desc(const char *what, HRESULT hr, SAFEARRAY *sa) {
    unsigned i;
    VARTYPE vt = 0;
    HRESULT vhr;
    printf("sa %s -> %08lx", what, hr);
    if (!sa) { printf(" null\n"); return; }
    printf(" dims=%u feat=%04x cb=%lu locks=%lu data=%d bounds=", sa->cDims, sa->fFeatures, sa->cbElements, sa->cLocks, sa->pvData != NULL);
    for (i = 0; i < sa->cDims; i++) printf("%s%lu:%ld", i ? "," : "", sa->rgsabound[i].cElements, sa->rgsabound[i].lLbound);
    vhr = SafeArrayGetVartype(sa, &vt);
    printf(" getvt=%08lx:%u hidden=", vhr, vhr == S_OK ? vt : 0);
    {
        unsigned char *p = (unsigned char *)sa - 16;
        void *ptr;
        memcpy(&ptr, (unsigned char *)sa - sizeof(void *), sizeof ptr);
        if ((sa->fFeatures & FADF_RECORD) && ptr == (void *)FAKE_REC) {
            for (i = 0; i < 16 - sizeof(void *); i++) printf("%02x", p[i]);
            printf("<RI>");
        } else {
            for (i = 0; i < 16; i++) printf("%02x", p[i]);
        }
    }
    printf("\n");
}

#define GUARDED(h, expr) __try { (h) = (expr); } __except (EXCEPTION_EXECUTE_HANDLER) { (h) = (HRESULT)0xC0000005; }
static SAFEARRAYBOUND one_bound[1] = {{1, 0}};

static void sa_types(void) {
    static const VARTYPE vts[] = {VT_EMPTY, VT_NULL, VT_I2, VT_I4, VT_R4, VT_R8, VT_CY, VT_DATE, VT_BSTR, VT_DISPATCH, VT_ERROR,
                                  VT_BOOL, VT_VARIANT, VT_UNKNOWN, VT_DECIMAL, 15, VT_I1, VT_UI1, VT_UI2, VT_UI4, VT_I8, VT_UI8,
                                  VT_INT, VT_UINT, VT_VOID, VT_HRESULT, VT_PTR, VT_LPSTR, VT_LPWSTR, VT_RECORD, VT_INT_PTR,
                                  VT_UINT_PTR, VT_FILETIME, VT_CLSID, VT_BSTR | VT_BYREF, VT_I4 | VT_ARRAY, 0x7F, 0xFFF};
    int i;
    char what[64];
    for (i = 0; i < sizeof vts / sizeof *vts; i++) {
        SAFEARRAY *sa = SafeArrayCreateVector(vts[i], 0, 2);
        HRESULT hr;
        sprintf(what, "vector vt=%u", vts[i]);
        desc(what, 0, sa);
        if (sa) SafeArrayDestroy(sa);
        sa = NULL;
        hr = SafeArrayAllocDescriptorEx(vts[i], 1, &sa);
        sprintf(what, "allocex vt=%u", vts[i]);
        desc(what, hr, hr == S_OK ? sa : NULL);
        if (hr == S_OK) SafeArrayDestroyDescriptor(sa);
    }
    for (i = 0; i <= 2; i++) {
        SAFEARRAY *sa = NULL;
        HRESULT hr = SafeArrayAllocDescriptor(i, &sa);
        sprintf(what, "alloc dims=%d", i);
        desc(what, hr, hr == S_OK ? sa : NULL);
        if (hr == S_OK) {
            sa->cbElements = 4;
            hr = SafeArrayAllocData(sa);
            desc("allocdata unset bounds", hr, sa);
            SafeArrayDestroy(sa);
        }
    }
    {
        SAFEARRAY *sa = NULL;
        HRESULT hr = SafeArrayAllocDescriptorEx(VT_I4, 0, &sa);
        printf("sa allocex dims=0 -> %08lx\n", hr);
        hr = SafeArrayAllocDescriptor(65536, &sa);
        printf("sa alloc dims=65536 -> %08lx\n", hr);
        hr = SafeArrayAllocDescriptor(1, NULL);
        printf("sa alloc null out -> %08lx\n", hr);
    }
}

static void sa_bounds(void) {
    SAFEARRAYBOUND b[2] = {{2, 1}, {3, 5}};
    SAFEARRAY *sa = SafeArrayCreate(VT_I4, 2, b);
    LONG idx[2], l, u;
    LONG i;
    void *p;
    HRESULT hr;
    desc("create i4 [2 from 1][3 from 5]", 0, sa);
    printf("sa dim=%u elemsize=%u\n", SafeArrayGetDim(sa), SafeArrayGetElemsize(sa));
    for (i = 0; i <= 3; i++) {
        l = u = 12345;
        hr = SafeArrayGetLBound(sa, i, &l);
        printf("sa lbound %ld -> %08lx %ld", i, hr, l);
        hr = SafeArrayGetUBound(sa, i, &u);
        printf(" ubound -> %08lx %ld\n", hr, u);
    }
    {
        static const LONG ix[][2] = {{1, 5}, {2, 5}, {1, 6}, {2, 7}, {3, 5}, {0, 5}, {1, 8}, {1, 4}};
        int k;
        for (k = 0; k < 8; k++) {
            idx[0] = ix[k][0]; idx[1] = ix[k][1];
            p = NULL;
            hr = SafeArrayPtrOfIndex(sa, idx, &p);
            printf("sa ptrofindex %ld,%ld -> %08lx off=%ld\n", idx[0], idx[1], hr, hr == S_OK ? (LONG)((char *)p - (char *)sa->pvData) : -1);
            l = 100 + k;
            hr = SafeArrayPutElement(sa, idx, &l);
            printf("sa put %ld,%ld -> %08lx\n", idx[0], idx[1], hr);
        }
        for (k = 0; k < 6; k++) printf("%s%ld", k ? "," : "sa data ", ((LONG *)sa->pvData)[k]);
        printf("\n");
    }
    idx[0] = 2; idx[1] = 7;
    l = 0;
    hr = SafeArrayGetElement(sa, idx, &l);
    printf("sa get 2,7 -> %08lx %ld\n", hr, l);
    GUARDED(hr, SafeArrayGetElement(sa, NULL, &l));
    printf("sa get null index -> %08lx\n", hr);
    /* Redim changes the descriptor's first bound: the last dimension */
    {
        SAFEARRAYBOUND nb = {4, 0};
        hr = SafeArrayRedim(sa, &nb);
        desc("redim [4 from 0]", hr, sa);
        for (i = 0; i < 8; i++) printf("%s%ld", i ? "," : "sa data ", ((LONG *)sa->pvData)[i]);
        printf("\n");
    }
    SafeArrayDestroy(sa);
    printf("sa getdim null=%u elemsize null=%u\n", SafeArrayGetDim(NULL), SafeArrayGetElemsize(NULL));
    hr = SafeArrayGetLBound(NULL, 1, &l);
    printf("sa lbound null -> %08lx\n", hr);
    printf("sa destroy null -> %08lx\n", SafeArrayDestroy(NULL));
    printf("sa destroydata null -> %08lx\n", SafeArrayDestroyData(NULL));
    printf("sa destroydesc null -> %08lx\n", SafeArrayDestroyDescriptor(NULL));
    printf("sa lock null -> %08lx\n", SafeArrayLock(NULL));
    printf("sa unlock null -> %08lx\n", SafeArrayUnlock(NULL));
    p = (void *)1;
    printf("sa accessdata null -> %08lx\n", SafeArrayAccessData(NULL, &p));
    {
        SAFEARRAY *out = (SAFEARRAY *)1;
        hr = SafeArrayCopy(NULL, &out);
        printf("sa copy null -> %08lx out=%d\n", hr, out != NULL);
    }
}

static void sa_locks(void) {
    SAFEARRAY *sa = SafeArrayCreateVector(VT_I4, 0, 3);
    SAFEARRAYBOUND nb = {5, 0};
    void *data = NULL;
    HRESULT hr;
    int i;
    for (i = 0; i < 3; i++) ((LONG *)sa->pvData)[i] = i + 1;
#define LOCKS(label, call) do { HRESULT h_ = (call); printf("sa " label " -> %08lx locks=%lu\n", h_, sa->cLocks); } while (0)
    LOCKS("lock", SafeArrayLock(sa));
    LOCKS("lock", SafeArrayLock(sa));
    LOCKS("destroy locked", SafeArrayDestroy(sa));
    LOCKS("destroydata locked", SafeArrayDestroyData(sa));
    LOCKS("destroydesc locked", SafeArrayDestroyDescriptor(sa));
    LOCKS("redim locked", SafeArrayRedim(sa, &nb));
    printf("sa locked data=%d bounds=%lu\n", sa->pvData != NULL, sa->rgsabound[0].cElements);
    LOCKS("unlock", SafeArrayUnlock(sa));
    LOCKS("unlock", SafeArrayUnlock(sa));
    LOCKS("unlock", SafeArrayUnlock(sa));
    hr = SafeArrayAccessData(sa, &data);
    printf("sa accessdata -> %08lx same=%d locks=%lu\n", hr, data == sa->pvData, sa->cLocks);
    LOCKS("unaccessdata", SafeArrayUnaccessData(sa));
    LOCKS("unaccessdata", SafeArrayUnaccessData(sa));
    hr = SafeArrayRedim(sa, &nb);
    desc("redim vector 3 to 5", hr, sa);
    for (i = 0; i < 5; i++) printf("%s%ld", i ? "," : "sa data ", ((LONG *)sa->pvData)[i]);
    printf("\n");
    nb.cElements = 2; nb.lLbound = 7;
    hr = SafeArrayRedim(sa, &nb);
    desc("redim to [2 from 7]", hr, sa);
    nb.cElements = 0; nb.lLbound = 0;
    hr = SafeArrayRedim(sa, &nb);
    desc("redim to 0", hr, sa);
    printf("sa destroy -> %08lx\n", SafeArrayDestroy(sa));
    /* a static array's data is the caller's */
    {
        LONG *mine = (LONG *)CoTaskMemAlloc(16);
        SAFEARRAY *st = NULL;
        mine[0] = 9; mine[1] = 8; mine[2] = 7; mine[3] = 6;
        SafeArrayAllocDescriptor(1, &st);
        st->fFeatures |= FADF_STATIC;
        st->cbElements = 4;
        st->rgsabound[0].cElements = 4;
        st->pvData = mine;
        nb.cElements = 2;
        printf("sa redim static -> %08lx\n", SafeArrayRedim(st, &nb));
        hr = SafeArrayDestroyData(st);
        printf("sa destroydata static -> %08lx data=%d mine=%ld\n", hr, st->pvData != NULL, mine[0]);
        printf("sa destroy static -> %08lx\n", SafeArrayDestroy(st));
    }
    {
        SAFEARRAY *fx = SafeArrayCreateVector(VT_I4, 0, 2);
        fx->fFeatures |= FADF_FIXEDSIZE;
        nb.cElements = 3;
        printf("sa redim fixedsize -> %08lx\n", SafeArrayRedim(fx, &nb));
        fx->fFeatures &= ~FADF_FIXEDSIZE;
        SafeArrayDestroy(fx);
    }
}

static void sa_elements(void) {
    SAFEARRAY *sa = SafeArrayCreateVector(VT_BSTR, 0, 2), *copy = NULL;
    LONG i = 0;
    BSTR in = SysAllocString(L"ab"), got = NULL;
    HRESULT hr = SafeArrayPutElement(sa, &i, in);
    BSTR stored = ((BSTR *)sa->pvData)[0];
    printf("sa bstr put -> %08lx copied=%d len=%u\n", hr, stored != in, SysStringLen(stored));
    hr = SafeArrayGetElement(sa, &i, &got);
    printf("sa bstr get -> %08lx copied=%d ", hr, got != stored);
    put_bstr(got);
    printf("\n");
    SysFreeString(got);
    i = 1;
    hr = SafeArrayPutElement(sa, &i, NULL);
    printf("sa bstr put null -> %08lx stored=%d\n", hr, ((BSTR *)sa->pvData)[1] != NULL);
    got = (BSTR)1;
    hr = SafeArrayGetElement(sa, &i, &got);
    printf("sa bstr get null -> %08lx got=%d\n", hr, got != NULL);
    i = 2;
    printf("sa bstr put past end -> %08lx\n", SafeArrayPutElement(sa, &i, in));
    i = -1;
    printf("sa bstr put before -> %08lx\n", SafeArrayPutElement(sa, &i, in));
    hr = SafeArrayCopy(sa, &copy);
    desc("copy bstr vector", hr, copy);
    printf("sa copy bstr deep=%d\n", ((BSTR *)copy->pvData)[0] != ((BSTR *)sa->pvData)[0]);
    {
        SAFEARRAY *same = SafeArrayCreateVector(VT_BSTR, 0, 2), *other = SafeArrayCreateVector(VT_BSTR, 0, 3);
        hr = SafeArrayCopyData(sa, same);
        printf("sa copydata -> %08lx deep=%d ", hr, ((BSTR *)same->pvData)[0] != ((BSTR *)sa->pvData)[0]);
        put_bstr(((BSTR *)same->pvData)[0]);
        printf("\n");
        printf("sa copydata other shape -> %08lx\n", SafeArrayCopyData(sa, other));
        SafeArrayDestroy(same);
        SafeArrayDestroy(other);
    }
    SafeArrayDestroy(copy);
    SafeArrayDestroy(sa);
    SysFreeString(in);

    /* interfaces are counted */
    sa = SafeArrayCreateVector(VT_UNKNOWN, 0, 2);
    i = 0;
    unk_refs = 1;
    hr = SafeArrayPutElement(sa, &i, FAKE_UNK);
    printf("sa unk put -> %08lx refs=%ld", hr, unk_refs);
    show_log();
    printf("\n");
    {
        IUnknown *u = NULL;
        hr = SafeArrayGetElement(sa, &i, &u);
        printf("sa unk get -> %08lx same=%d refs=%ld", hr, u == FAKE_UNK, unk_refs);
        show_log();
        printf("\n");
        if (u) IUnknown_Release(u);
        rec_log[0] = 0;
    }
    hr = SafeArrayCopy(sa, &copy);
    printf("sa unk copy -> %08lx refs=%ld", hr, unk_refs);
    show_log();
    printf("\n");
    printf("sa unk destroy -> %08lx", SafeArrayDestroy(copy));
    printf(" refs=%ld", unk_refs);
    show_log();
    printf("\n");
    hr = SafeArrayDestroyData(sa);
    printf("sa unk destroydata -> %08lx refs=%ld data=%d", hr, unk_refs, sa->pvData != NULL);
    show_log();
    printf("\n");
    SafeArrayDestroy(sa);

    /* variants */
    sa = SafeArrayCreateVector(VT_VARIANT, 0, 2);
    {
        VARIANT v, w;
        VariantInit(&v);
        V_VT(&v) = VT_BSTR;
        V_BSTR(&v) = SysAllocString(L"xy");
        i = 1;
        hr = SafeArrayPutElement(sa, &i, &v);
        printf("sa variant put -> %08lx deep=%d\n", hr, V_BSTR(&((VARIANT *)sa->pvData)[1]) != V_BSTR(&v));
        VariantInit(&w);
        hr = SafeArrayGetElement(sa, &i, &w);
        printf("sa variant get -> %08lx ", hr);
        put_value(&w);
        printf("\n");
        VariantClear(&w);
        VariantClear(&v);
        V_VT(&v) = 0x7F;
        printf("sa variant put bad -> %08lx\n", SafeArrayPutElement(sa, &i, &v));
    }
    SafeArrayDestroy(sa);

    /* SetIID/GetIID */
    {
        GUID g;
        static const GUID mine = {0x16090001, 0x1609, 0x1609, {1, 2, 3, 4, 5, 6, 7, 8}};
        sa = SafeArrayCreateVector(VT_DISPATCH, 0, 1);
        memset(&g, 0xAA, sizeof g);
        hr = SafeArrayGetIID(sa, &g);
        printf("sa getiid dispatch -> %08lx ", hr);
        put_guid(&g);
        printf("\n");
        printf("sa setiid -> %08lx\n", SafeArraySetIID(sa, &mine));
        hr = SafeArrayGetIID(sa, &g);
        printf("sa getiid -> %08lx ", hr);
        put_guid(&g);
        printf("\n");
        desc("dispatch with iid", 0, sa);
        SafeArrayDestroy(sa);
        sa = SafeArrayCreateVector(VT_I4, 0, 1);
        printf("sa getiid i4 -> %08lx\n", SafeArrayGetIID(sa, &g));
        printf("sa setiid i4 -> %08lx\n", SafeArraySetIID(sa, &mine));
        printf("sa getrecordinfo i4 -> %08lx\n", SafeArrayGetRecordInfo(sa, (IRecordInfo **)&g));
        printf("sa setrecordinfo i4 -> %08lx\n", SafeArraySetRecordInfo(sa, FAKE_REC));
        SafeArrayDestroy(sa);
        sa = SafeArrayCreateVector(VT_UNKNOWN, 0, 1);
        hr = SafeArrayGetIID(sa, &g);
        printf("sa getiid unknown -> %08lx ", hr);
        put_guid(&g);
        printf("\n");
        SafeArrayDestroy(sa);
        sa = SafeArrayCreateEx(VT_DISPATCH, 1, one_bound, (void *)&mine);
        hr = SafeArrayGetIID(sa, &g);
        printf("sa createex dispatch iid -> %08lx ", hr);
        put_guid(&g);
        printf("\n");
        SafeArrayDestroy(sa);
        sa = SafeArrayCreateVectorEx(VT_UNKNOWN, 0, 1, (void *)&mine);
        hr = SafeArrayGetIID(sa, &g);
        printf("sa createvectorex unknown iid -> %08lx ", hr);
        put_guid(&g);
        printf("\n");
        SafeArrayDestroy(sa);
    }
}

static void sa_records(void) {
    SAFEARRAY *sa, *copy = NULL;
    IRecordInfo *ri = NULL;
    HRESULT hr;
    LONG i;
    rec_log[0] = 0;
    sa = SafeArrayCreateVectorEx(VT_RECORD, 0, 2, FAKE_REC);
    desc("createvectorex record", 0, sa);
    printf("sa record refs=%ld", rec_refs);
    show_log();
    printf("\n");
    printf("sa record first bytes %02x\n", sa ? ((unsigned char *)sa->pvData)[0] : 0);
    hr = SafeArrayGetRecordInfo(sa, &ri);
    printf("sa getrecordinfo -> %08lx same=%d refs=%ld", hr, ri == FAKE_REC, rec_refs);
    show_log();
    printf("\n");
    if (ri) IRecordInfo_Release(ri);
    rec_log[0] = 0;
    {
        unsigned char buf[12], got[12];
        memset(buf, 0x22, 12);
        i = 1;
        hr = SafeArrayPutElement(sa, &i, buf);
        printf("sa record put -> %08lx byte=%02x", hr, ((unsigned char *)sa->pvData)[12]);
        show_log();
        printf("\n");
        memset(got, 0, 12);
        hr = SafeArrayGetElement(sa, &i, got);
        printf("sa record get -> %08lx byte=%02x", hr, got[0]);
        show_log();
        printf("\n");
    }
    hr = SafeArrayCopy(sa, &copy);
    desc("copy record", hr, copy);
    printf("sa record copy refs=%ld", rec_refs);
    show_log();
    printf("\n");
    printf("sa record destroy copy -> %08lx", SafeArrayDestroy(copy));
    printf(" refs=%ld", rec_refs);
    show_log();
    printf("\n");
    {
        SAFEARRAYBOUND nb = {3, 0};
        hr = SafeArrayRedim(sa, &nb);
        printf("sa record redim 3 -> %08lx", hr);
        show_log();
        printf("\n");
        nb.cElements = 1;
        hr = SafeArrayRedim(sa, &nb);
        printf("sa record redim 1 -> %08lx", hr);
        show_log();
        printf("\n");
    }
    printf("sa record destroy -> %08lx", SafeArrayDestroy(sa));
    printf(" refs=%ld", rec_refs);
    show_log();
    printf("\n");
    sa = NULL;
    hr = SafeArrayAllocDescriptorEx(VT_RECORD, 1, &sa);
    desc("allocex record", hr, sa);
    hr = SafeArraySetRecordInfo(sa, FAKE_REC);
    printf("sa setrecordinfo -> %08lx refs=%ld", hr, rec_refs);
    show_log();
    printf("\n");
    desc("allocex record with info", hr, sa);
    hr = SafeArraySetRecordInfo(sa, NULL);
    printf("sa setrecordinfo null -> %08lx refs=%ld", hr, rec_refs);
    show_log();
    printf("\n");
    printf("sa destroydesc -> %08lx", SafeArrayDestroyDescriptor(sa));
    show_log();
    printf("\n");
    printf("sa createvector record -> %d\n", SafeArrayCreateVector(VT_RECORD, 0, 1) != NULL);
    printf("sa createvectorex record null -> %d\n", SafeArrayCreateVectorEx(VT_RECORD, 0, 1, NULL) != NULL);
    {
        IRecordInfo *got = (IRecordInfo *)1;
        static const GUID lib = {0x16090002, 0x1609, 0x1609, {1, 2, 3, 4, 5, 6, 7, 8}};
        GUARDED(hr, GetRecordInfoFromTypeInfo(NULL, &got));
        printf("sa getrecordinfofromtypeinfo null -> %08lx\n", hr);
        printf("sa getrecordinfofromguids unregistered -> %08lx\n", GetRecordInfoFromGuids(&lib, 1, 0, 0x409, &lib, &got));
    }
}

/* ---- error objects ------------------------------------------------ */

static DWORD WINAPI other_thread(LPVOID unused) {
    IErrorInfo *got = (IErrorInfo *)1;
    HRESULT hr = GetErrorInfo(0, &got);
    printf("ei other thread get -> %08lx got=%d\n", hr, got != NULL);
    return 0;
}

static void error_info(void) {
    ICreateErrorInfo *cei = NULL;
    IErrorInfo *ei = NULL, *got = NULL;
    IUnknown *unk = NULL;
    void *other = NULL;
    BSTR b;
    DWORD ctx;
    GUID g;
    HRESULT hr = CreateErrorInfo(&cei);
    static const GUID mine = {0x16090003, 0x1609, 0x1609, {1, 2, 3, 4, 5, 6, 7, 8}};
    static const GUID iid_support = {0xDF0B3D60, 0x548F, 0x101B, {0x8E, 0x65, 0x08, 0x00, 0x2B, 0x2B, 0xD1, 0x19}};
    printf("ei create -> %08lx obj=%d\n", hr, cei != NULL);
    hr = ICreateErrorInfo_QueryInterface(cei, &IID_IErrorInfo, (void **)&ei);
    printf("ei qi errorinfo -> %08lx other=%d\n", hr, (void *)ei != (void *)cei);
    hr = ICreateErrorInfo_QueryInterface(cei, &IID_IUnknown, (void **)&unk);
    printf("ei qi unknown -> %08lx same_as_create=%d\n", hr, (void *)unk == (void *)cei);
    hr = ICreateErrorInfo_QueryInterface(cei, &iid_support, &other);
    printf("ei qi supporterrorinfo -> %08lx\n", hr);
    hr = IErrorInfo_QueryInterface(ei, &IID_ICreateErrorInfo, &other);
    printf("ei qi back -> %08lx same=%d\n", hr, other == (void *)cei);
    if (other) ICreateErrorInfo_Release((ICreateErrorInfo *)other);
    {
        ULONG up = IErrorInfo_AddRef(ei), down = IErrorInfo_Release(ei);
        printf("ei addref=%lu release=%lu\n", up, down);
    }
    IUnknown_Release(unk);
    b = (BSTR)1;
    hr = IErrorInfo_GetDescription(ei, &b);
    printf("ei description unset -> %08lx ", hr);
    if (b == (BSTR)1) printf("untouched"); else put_bstr(b);
    printf("\n");
    b = (BSTR)1;
    hr = IErrorInfo_GetSource(ei, &b);
    printf("ei source unset -> %08lx %s\n", hr, b == NULL ? "null" : "set");
    ctx = 7;
    hr = IErrorInfo_GetHelpContext(ei, &ctx);
    printf("ei helpcontext unset -> %08lx %lu\n", hr, ctx);
    memset(&g, 0xAA, sizeof g);
    hr = IErrorInfo_GetGUID(ei, &g);
    printf("ei guid unset -> %08lx ", hr);
    put_guid(&g);
    printf("\n");
    printf("ei setdescription null -> %08lx\n", ICreateErrorInfo_SetDescription(cei, NULL));
    b = (BSTR)1;
    hr = IErrorInfo_GetDescription(ei, &b);
    printf("ei description null -> %08lx %s\n", hr, b == NULL ? "null" : "set");
    printf("ei set -> %08lx %08lx %08lx %08lx %08lx\n", ICreateErrorInfo_SetGUID(cei, &mine), ICreateErrorInfo_SetSource(cei, L"src"),
           ICreateErrorInfo_SetDescription(cei, L"desc"), ICreateErrorInfo_SetHelpFile(cei, L"h.hlp"), ICreateErrorInfo_SetHelpContext(cei, 42));
    hr = IErrorInfo_GetDescription(ei, &b);
    printf("ei description -> %08lx ", hr);
    put_bstr(b);
    SysFreeString(b);
    hr = IErrorInfo_GetSource(ei, &b);
    printf(" source -> %08lx ", hr);
    put_bstr(b);
    SysFreeString(b);
    hr = IErrorInfo_GetHelpFile(ei, &b);
    printf(" helpfile -> %08lx ", hr);
    put_bstr(b);
    SysFreeString(b);
    hr = IErrorInfo_GetHelpContext(ei, &ctx);
    printf(" helpcontext -> %08lx %lu guid -> ", hr, ctx);
    IErrorInfo_GetGUID(ei, &g);
    put_guid(&g);
    printf("\n");
    printf("ei setdescription empty -> %08lx\n", ICreateErrorInfo_SetDescription(cei, L""));
    hr = IErrorInfo_GetDescription(ei, &b);
    printf("ei description empty -> %08lx ", hr);
    put_bstr(b);
    printf("\n");
    SysFreeString(b);
    GUARDED(hr, IErrorInfo_GetDescription(ei, NULL));
    printf("ei getdescription null -> %08lx\n", hr);

    IErrorInfo_AddRef(ei);
    printf("ei refs before set=%lu\n", IErrorInfo_Release(ei));
    hr = SetErrorInfo(0, ei);
    IErrorInfo_AddRef(ei);
    printf("ei seterrorinfo -> %08lx refs=%lu\n", hr, IErrorInfo_Release(ei));
    {
        HANDLE t = CreateThread(NULL, 0, other_thread, NULL, 0, NULL);
        WaitForSingleObject(t, INFINITE);
        CloseHandle(t);
    }
    hr = GetErrorInfo(0, &got);
    printf("ei geterrorinfo -> %08lx same=%d", hr, got == ei);
    IErrorInfo_AddRef(ei);
    printf(" refs=%lu\n", IErrorInfo_Release(ei));
    if (got) IErrorInfo_Release(got);
    got = (IErrorInfo *)1;
    hr = GetErrorInfo(0, &got);
    printf("ei geterrorinfo again -> %08lx got=%d\n", hr, got != NULL);
    printf("ei geterrorinfo reserved -> %08lx\n", GetErrorInfo(1, &got));
    GUARDED(hr, GetErrorInfo(0, NULL));
    printf("ei geterrorinfo null -> %08lx\n", hr);
    printf("ei seterrorinfo reserved -> %08lx\n", SetErrorInfo(1, ei));
    SetErrorInfo(0, ei);
    printf("ei seterrorinfo null -> %08lx\n", SetErrorInfo(0, NULL));
    got = (IErrorInfo *)1;
    hr = GetErrorInfo(0, &got);
    printf("ei after clear -> %08lx got=%d\n", hr, got != NULL);
    {
        /* any object will do */
        unk_refs = 1;
        hr = SetErrorInfo(0, (IErrorInfo *)FAKE_UNK);
        printf("ei set foreign -> %08lx refs=%ld\n", hr, unk_refs);
        hr = GetErrorInfo(0, &got);
        printf("ei get foreign -> %08lx same=%d refs=%ld\n", hr, (void *)got == (void *)FAKE_UNK, unk_refs);
        rec_log[0] = 0;
    }
    printf("ei release=%lu", IErrorInfo_Release(ei));
    printf(" last=%lu\n", ICreateErrorInfo_Release(cei));
    GUARDED(hr, CreateErrorInfo(NULL));
    printf("ei create null -> %08lx\n", hr);
}

/* ---- copies and clears -------------------------------------------- */

static void copies(void) {
    VARIANT a, b, c;
    LONG l = 41;
    BSTR s = SysAllocString(L"ref");
    HRESULT hr;
    VariantInit(&a); VariantInit(&b); VariantInit(&c);
    V_VT(&a) = VT_BSTR; V_BSTR(&a) = SysAllocString(L"ab");
    hr = VariantCopy(&b, &a);
    printf("vc copy bstr -> %08lx deep=%d ", hr, V_BSTR(&b) != V_BSTR(&a));
    put_value(&b);
    printf("\n");
    V_VT(&c) = VT_I4; V_I4(&c) = 3;
    hr = VariantCopy(&b, &c);
    printf("vc copy over bstr -> %08lx ", hr);
    put_value(&b);
    printf("\n");
    V_VT(&c) = 0x7F;
    hr = VariantCopy(&b, &c);
    printf("vc copy bad -> %08lx vt=%u\n", hr, V_VT(&b));
    V_VT(&c) = VT_BSTR | VT_BYREF; V_BSTRREF(&c) = &s;
    hr = VariantCopy(&b, &c);
    printf("vc copy byref -> %08lx vt=%04x same=%d\n", hr, V_VT(&b), V_BSTRREF(&b) == &s);
    hr = VariantCopyInd(&b, &c);
    printf("vc copyind bstr -> %08lx ", hr);
    put_value(&b);
    printf(" deep=%d\n", V_BSTR(&b) != s);
    VariantClear(&b);
    V_VT(&c) = VT_I4 | VT_BYREF; V_I4REF(&c) = &l;
    hr = VariantCopyInd(&b, &c);
    printf("vc copyind i4 -> %08lx ", hr);
    put_value(&b);
    printf("\n");
    {
        VARIANT inner, deeper;
        VariantInit(&inner); VariantInit(&deeper);
        V_VT(&inner) = VT_R8; V_R8(&inner) = 1.5;
        V_VT(&c) = VT_VARIANT | VT_BYREF; V_VARIANTREF(&c) = &inner;
        hr = VariantCopyInd(&b, &c);
        printf("vc copyind variant -> %08lx ", hr);
        put_value(&b);
        printf("\n");
        V_VT(&deeper) = VT_I4 | VT_BYREF; V_I4REF(&deeper) = &l;
        V_VARIANTREF(&c) = &deeper;
        hr = VariantCopyInd(&b, &c);
        printf("vc copyind variant of byref -> %08lx vt=%04x\n", hr, V_VT(&b));
        V_VT(&inner) = VT_VARIANT | VT_BYREF; V_VARIANTREF(&inner) = &deeper;
        V_VARIANTREF(&c) = &inner;
        hr = VariantCopyInd(&b, &c);
        printf("vc copyind variant of variant -> %08lx vt=%04x\n", hr, V_VT(&b));
        VariantInit(&b);
        hr = VariantCopyInd(&b, &a);
        printf("vc copyind plain -> %08lx ", hr);
        put_value(&b);
        printf("\n");
        VariantClear(&b);
        V_VT(&c) = 0x7F | VT_BYREF;
        printf("vc copyind bad -> %08lx\n", VariantCopyInd(&b, &c));
        hr = VariantCopyInd(&a, &a);
        printf("vc copyind self -> %08lx ", hr);
        put_value(&a);
        printf("\n");
    }
    V_VT(&c) = 0x7F;
    hr = VariantClear(&c);
    printf("vc clear bad -> %08lx vt=%u\n", hr, V_VT(&c));
    V_VT(&c) = VT_I4 | VT_BYREF; V_I4REF(&c) = &l;
    hr = VariantClear(&c);
    printf("vc clear byref -> %08lx vt=%u l=%ld\n", hr, V_VT(&c), l);
    V_VT(&c) = VT_I4 | VT_ARRAY; V_ARRAY(&c) = SafeArrayCreateVector(VT_I4, 0, 1);
    hr = VariantClear(&c);
    printf("vc clear array -> %08lx vt=%u\n", hr, V_VT(&c));
    V_VT(&c) = VT_I4 | VT_ARRAY; V_ARRAY(&c) = SafeArrayCreateVector(VT_I4, 0, 1);
    SafeArrayLock(V_ARRAY(&c));
    hr = VariantClear(&c);
    printf("vc clear locked array -> %08lx vt=%u\n", hr, V_VT(&c));
    unk_refs = 1;
    V_VT(&c) = VT_UNKNOWN; V_UNKNOWN(&c) = FAKE_UNK;
    hr = VariantClear(&c);
    printf("vc clear unknown -> %08lx refs=%ld\n", hr, unk_refs);
    unk_refs = 1;
    V_VT(&c) = VT_UNKNOWN; V_UNKNOWN(&c) = FAKE_UNK;
    hr = VariantCopy(&b, &c);
    printf("vc copy unknown -> %08lx refs=%ld\n", hr, unk_refs);
    VariantClear(&b);
    {
        SAFEARRAY *sa = SafeArrayCreateVector(VT_I4, 0, 2);
        ((LONG *)sa->pvData)[1] = 5;
        V_VT(&c) = VT_I4 | VT_ARRAY; V_ARRAY(&c) = sa;
        hr = VariantCopy(&b, &c);
        printf("vc copy array -> %08lx deep=%d v=%ld\n", hr, V_ARRAY(&b) != sa, ((LONG *)V_ARRAY(&b)->pvData)[1]);
        VariantClear(&b);
        SafeArrayDestroy(sa);
    }
    rec_log[0] = 0;
    /* in place and by reference */
    V_VT(&a) = VT_BSTR; V_BSTR(&a) = SysAllocString(L"77");
    hr = VariantChangeType(&a, &a, 0, VT_I4);
    printf("vc change in place -> %08lx ", hr);
    put_value(&a);
    printf("\n");
    V_VT(&c) = VT_I4 | VT_BYREF; V_I4REF(&c) = &l;
    hr = VariantChangeType(&b, &c, 0, VT_BSTR);
    printf("vc change byref -> %08lx ", hr);
    if (SUCCEEDED(hr)) put_value(&b); else printf("-");
    printf("\n");
    VariantClear(&b);
    V_VT(&c) = VT_I4; V_I4(&c) = 5;
    hr = VariantChangeType(&b, &c, 0, VT_I4 | VT_BYREF);
    printf("vc change to byref -> %08lx\n", hr);
    V_VT(&c) = VT_UNKNOWN; V_UNKNOWN(&c) = FAKE_UNK;
    hr = VariantChangeType(&b, &c, 0, VT_I4);
    printf("vc change unknown to i4 -> %08lx\n", hr);
    V_VT(&c) = VT_I4; V_I4(&c) = 5;
    hr = VariantChangeType(&b, &c, 0, VT_UNKNOWN);
    printf("vc change i4 to unknown -> %08lx\n", hr);
    printf("vc change null args -> %08lx\n", VariantChangeType(NULL, &c, 0, VT_I4));
    rec_log[0] = 0;
    SysFreeString(s);
}

/* ---- round 3: number forms, currency to integers, a NULL element ---- */

static void more(void) {
    static const double r8s[] = {1e-4, 1e-5, 1.5e-5, 1e-6, 1e-7, 1.5e-9, 1e-10, 123456789012345.0, 999999999999999.9,
                                 0.000123456789, 99999999999999.99, 1234567890123456.0, 5e-324, 1.7976931348623157e308};
    static const float r4s[] = {1e-4f, 1e-5f, 1e7f, 1234567.0f, 9999999.0f, 1e-7f, 0.1f, 123.456f};
    static const LONGLONG cys[] = {-5000, -15000, -25000, -35000, -14999, -15001, 5000, 15000, 35000, -9223372036854775807LL - 1};
    static const VARTYPE ints[] = {VT_I8, VT_I4, VT_I2, VT_UI8, VT_INT};
    int i, t;
    VARIANT v;
    for (i = 0; i < sizeof r8s / sizeof *r8s; i++) {
        VariantInit(&v); V_VT(&v) = VT_R8; V_R8(&v) = r8s[i];
        ct(0x409, 0, &v, VT_BSTR); ct(0x409, 0, &v, VT_DECIMAL); ct(0x409, 0, &v, VT_R4);
    }
    for (i = 0; i < sizeof r4s / sizeof *r4s; i++) {
        VariantInit(&v); V_VT(&v) = VT_R4; V_R4(&v) = r4s[i];
        ct(0x409, 0, &v, VT_BSTR); ct(0x409, 0, &v, VT_DECIMAL); ct(0x409, 0, &v, VT_R8); ct(0x409, 0, &v, VT_CY);
    }
    for (i = 0; i < sizeof cys / sizeof *cys; i++) {
        VariantInit(&v); V_VT(&v) = VT_CY; V_CY(&v).int64 = cys[i];
        for (t = 0; t < sizeof ints / sizeof *ints; t++) ct(0x409, 0, &v, ints[t]);
    }
    {
        SAFEARRAY *sa = SafeArrayCreateVector(VT_BSTR, 0, 1);
        LONG at = 0;
        BSTR got = (BSTR)1;
        HRESULT hr = SafeArrayGetElement(sa, &at, &got);
        printf("sa bstr get null element -> %08lx ", hr);
        if (got == (BSTR)1) printf("untouched"); else put_bstr(got);
        printf("\n");
        SafeArrayDestroy(sa);
    }
}

/* ---- round 4: where small numbers' text turns to the exponent form -- */

static void more4(void) {
    static const double r8s[] = {1e-11, 1.5e-11, 1e-12, 1e-13, 1e-14, 1e-15, 1e-16, 1e-18, 1e-20, 1e-25, 1e-30, 1e-100,
                                 9.99999999999e-11, 1.23456789e-12};
    static const float r4s[] = {1e-8f, 1e-9f, 1e-10f, 1e-11f, 1e-12f, 1.5e-11f, 1e-20f};
    static const struct { BYTE scale; ULONGLONG lo; } decs[] = {{4, 25000}, {5, 10}, {3, 0}, {28, 1}, {2, 100}};
    static const double dates[] = {45000.0, 1.0, 2.0, -1.0, 36526.0};
    static const LONGLONG cys[] = {15000, 123456789, 9223372036854775807LL, -5};
    int i;
    VARIANT v;
    for (i = 0; i < sizeof r8s / sizeof *r8s; i++) {
        VariantInit(&v); V_VT(&v) = VT_R8; V_R8(&v) = r8s[i];
        ct(0x409, 0, &v, VT_BSTR); ct(0x407, 0, &v, VT_BSTR);
    }
    for (i = 0; i < sizeof r4s / sizeof *r4s; i++) {
        VariantInit(&v); V_VT(&v) = VT_R4; V_R4(&v) = r4s[i];
        ct(0x409, 0, &v, VT_BSTR);
    }
    for (i = 0; i < sizeof decs / sizeof *decs; i++) {
        memset(&v, 0, sizeof v);
        V_DECIMAL(&v).scale = decs[i].scale; V_DECIMAL(&v).Lo64 = decs[i].lo;
        V_VT(&v) = VT_DECIMAL;
        ct(0x409, 0, &v, VT_BSTR); ct(0x407, 0, &v, VT_BSTR);
    }
    for (i = 0; i < sizeof dates / sizeof *dates; i++) {
        VariantInit(&v); V_VT(&v) = VT_DATE; V_DATE(&v) = dates[i];
        ct(0x409, 0, &v, VT_BSTR); ct(0x407, 0, &v, VT_BSTR);
    }
    for (i = 0; i < sizeof cys / sizeof *cys; i++) {
        VariantInit(&v); V_VT(&v) = VT_CY; V_CY(&v).int64 = cys[i];
        ct(0x409, 0, &v, VT_R4); ct(0x409, 0, &v, VT_BSTR);
    }
    {
        static const WCHAR *strs[] = {L"&HFFFF", L"&HFFFFFFFF", L"&H80000000", L"&H8000", L"&HFFFFFFFFFF"};
        static const VARTYPE to[] = {VT_I2, VT_UI2, VT_I4, VT_UI4, VT_I8, VT_R8};
        int t;
        for (i = 0; i < sizeof strs / sizeof *strs; i++) {
            VariantInit(&v); V_VT(&v) = VT_BSTR; V_BSTR(&v) = SysAllocString(strs[i]);
            for (t = 0; t < sizeof to / sizeof *to; t++) ct(0x409, 0, &v, to[t]);
            VariantClear(&v);
        }
    }
}

/* ---- ordinals ----------------------------------------------------- */

static void ordinals(void) {
    HMODULE m = GetModuleHandleA("oleaut32.dll");
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)m;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)((char *)m + dos->e_lfanew);
    IMAGE_DATA_DIRECTORY *dir = &nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_EXPORT];
    IMAGE_EXPORT_DIRECTORY *exp = (IMAGE_EXPORT_DIRECTORY *)((char *)m + dir->VirtualAddress);
    DWORD *names = (DWORD *)((char *)m + exp->AddressOfNames);
    WORD *ords = (WORD *)((char *)m + exp->AddressOfNameOrdinals);
    DWORD i;
    static const char *prefixes[] = {"Var", "SafeArray", "Sys", "CreateErrorInfo", "GetErrorInfo", "SetErrorInfo",
                                     "GetRecordInfoFrom", "LHashValOfName", "SetOaNoCache", "OleCreatePropertyFrame", "CreateTypeLib", "BstrFromVector", "VectorFromBstr"};
    for (i = 0; i < exp->NumberOfNames; i++) {
        const char *name = (const char *)m + names[i];
        int k;
        for (k = 0; k < sizeof prefixes / sizeof *prefixes; k++)
            if (!strncmp(name, prefixes[k], strlen(prefixes[k]))) {
                printf("ord %s %lu\n", name, exp->Base + ords[i]);
                break;
            }
    }
}

static void arith(void);
static void fromdisp(void);
static void records(void);
static void misc1636(void);
static void bstrs1683(void);

int main(int argc, char **argv) {
    const char *only = argc > 1 ? argv[1] : "";
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("ptr %u\n", (unsigned)sizeof(void *));
    CoInitializeEx(NULL, COINIT_APARTMENTTHREADED);
    if (!*only || !strcmp(only, "ord")) ordinals();
    make_inputs();
    if (!*only || !strcmp(only, "ct")) conversions();
    if (!*only || !strcmp(only, "fn")) direct();
    if (!*only || !strcmp(only, "sa")) { sa_types(); sa_bounds(); sa_locks(); sa_elements(); sa_records(); }
    if (!*only || !strcmp(only, "ei")) error_info();
    if (!*only || !strcmp(only, "vc")) copies();
    if (!strcmp(only, "r3")) more();
    if (!strcmp(only, "r4")) more4();
    if (!strcmp(only, "ar1633")) arith();
    if (!strcmp(only, "dp1634")) fromdisp();
    if (!strcmp(only, "rc1635")) records();
    if (!strcmp(only, "ms1636")) misc1636();
    if (!strcmp(only, "bs1683")) bstrs1683();
    fflush(stdout);
    return 0;
}

/* ---- round ar1633: DECIMAL and CURRENCY arithmetic, VarR8Round, VarR8Pow,
 * VarR4CmpR8, VarBstrCat and VarBstrCmp (#1633). Each line:
 *   ar NAME ARG... -> HRESULT RESULT
 * the arguments typed as put_value prints them (DEC: by pointer, CY: by
 * value, I4:/I8:/UI4: integers, R8:/R4: floats, S: a BSTR), OUT:NULL for a
 * NULL result pointer; RESULT "-" for a failure and the Cmp functions
 * (their HRESULT is the VARCMP_* answer), "crash" when the call faulted.
 * A BSTR result is followed by its byte length (B:n). ------------------ */

static void put_dec(const DECIMAL *d) { printf("DEC:%u:%u:%lu:%llu", d->sign, d->scale, d->Hi32, d->Lo64); }
static void put_cy(CY c) { printf("CY:%lld", c.int64); }
static void put_r8(double d) { unsigned long long b; memcpy(&b, &d, 8); printf("R8:x%016llx", b); }
static void put_r4(float f) { unsigned int b; memcpy(&b, &f, 4); printf("R4:x%08x", b); }
static void ar_end(HRESULT hr, int show) { printf(" -> %08lx ", hr); if (!show || FAILED(hr)) printf("-"); }

static DECIMAL dec_str(const WCHAR *s) {
    DECIMAL d;
    memset(&d, 0, sizeof d);
    VarDecFromStr((OLECHAR *)s, 0x409, 0, &d);
    return d;
}
static DECIMAL dec_raw(BYTE sign, BYTE scale, ULONG hi, ULONGLONG lo) {
    DECIMAL d;
    memset(&d, 0, sizeof d);
    d.sign = sign; d.scale = scale; d.Hi32 = hi; d.Lo64 = lo;
    return d;
}

typedef HRESULT(STDAPICALLTYPE *dec2_fn)(LPDECIMAL, LPDECIMAL, LPDECIMAL);
typedef HRESULT(STDAPICALLTYPE *dec1_fn)(LPDECIMAL, LPDECIMAL);
typedef HRESULT(STDAPICALLTYPE *cy2_fn)(CY, CY, LPCY);
typedef HRESULT(STDAPICALLTYPE *cy1_fn)(CY, LPCY);

static void dec2(const char *name, dec2_fn f, DECIMAL a, DECIMAL b) {
    DECIMAL r;
    HRESULT hr = 0;
    memset(&r, 0, sizeof r);
    printf("ar %s ", name); put_dec(&a); printf(" "); put_dec(&b);
    __try { hr = f(&a, &b, &r); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); return; }
    ar_end(hr, 1); if (SUCCEEDED(hr)) put_dec(&r); printf("\n");
}
static void dec1(const char *name, dec1_fn f, DECIMAL a) {
    DECIMAL r;
    HRESULT hr = 0;
    memset(&r, 0, sizeof r);
    printf("ar %s ", name); put_dec(&a);
    __try { hr = f(&a, &r); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); return; }
    ar_end(hr, 1); if (SUCCEEDED(hr)) put_dec(&r); printf("\n");
}
static void cy2(const char *name, cy2_fn f, CY a, CY b) {
    CY r;
    HRESULT hr = 0;
    r.int64 = 0;
    printf("ar %s ", name); put_cy(a); printf(" "); put_cy(b);
    __try { hr = f(a, b, &r); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); return; }
    ar_end(hr, 1); if (SUCCEEDED(hr)) put_cy(r); printf("\n");
}
static void cy1(const char *name, cy1_fn f, CY a) {
    CY r;
    HRESULT hr = 0;
    r.int64 = 0;
    printf("ar %s ", name); put_cy(a);
    __try { hr = f(a, &r); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); return; }
    ar_end(hr, 1); if (SUCCEEDED(hr)) put_cy(r); printf("\n");
}

static void arith_dec(void) {
    DECIMAL set[14], un[32], r;
    int n = 0, m, i, j, k;
    HRESULT hr;
    static const WCHAR *strs[] = {L"0", L"1.10", L"2.2", L"-3", L"0.5", L"2.5", L"0.3333333333333333333333333333",
                                  L"79228162514264337593543950335", L"-79228162514264337593543950335", L"0.0000000000000000000000000001", L"12345.6789", L"1"};
    static const WCHAR *more_un[] = {L"3.5", L"2.45", L"2.55", L"-2.55", L"-1.5", L"1.005", L"-0.5", L"1.5", L"-2.5"};
    static const struct { const WCHAR *a, *b; } pairs[] = {
        {L"1", L"3"}, {L"2", L"3"}, {L"1", L"7"}, {L"10", L"4"}, {L"1", L"0.0000001"}, {L"5.0000", L"2.00"}, {L"1.000", L"1"},
        {L"6.00", L"2"}, {L"100", L"0.01"}, {L"1.10", L"1.10"}, {L"-1", L"3"}, {L"7", L"-2"}, {L"0.000", L"5"}, {L"4.0", L"0.0"},
        {L"7922816251426433759354395033.5", L"10"}, {L"7922816251426433759354395033.5", L"0.1"}, {L"1000000000000000", L"1000000000000000"},
        {L"0.0000000000001", L"0.0000000000001"}, {L"0.00000000000001", L"0.00000000000001"}, {L"1.0000000000000000000000000001", L"1.5"},
        {L"39614081257132168796771975168", L"2"}, {L"39614081257132168796771975168", L"1.5"}, {L"2", L"0.5"}, {L"12.50", L"0.4"},
        {L"9.9999999999999999999999999999", L"0.0000000000000000000000000001"}, {L"9.9999999999999999999999999999", L"1"},
    };
    static const int places[] = {0, 1, 2, 4, 28, -1, 29};
    static const double r8s[] = {0.0, 1.1, -3.0, 2.2, 1e300, -0.0, 0.5, 79228162514264337593543950335.0};
    for (i = 0; i < sizeof strs / sizeof *strs; i++) set[n++] = dec_str(strs[i]);
    set[7] = dec_raw(0, 0, 0xFFFFFFFF, 0xFFFFFFFFFFFFFFFFULL);
    set[8] = dec_raw(0x80, 0, 0xFFFFFFFF, 0xFFFFFFFFFFFFFFFFULL);
    set[n++] = dec_raw(0, 28, 0xFFFFFFFF, 0xFFFFFFFFFFFFFFFFULL);
    set[n++] = dec_raw(0x80, 0, 0, 0);
    for (i = 0; i < n; i++)
        for (j = 0; j < n; j++) {
            dec2("VarDecAdd", VarDecAdd, set[i], set[j]);
            dec2("VarDecSub", VarDecSub, set[i], set[j]);
            dec2("VarDecMul", VarDecMul, set[i], set[j]);
            dec2("VarDecDiv", VarDecDiv, set[i], set[j]);
            printf("ar VarDecCmp "); put_dec(&set[i]); printf(" "); put_dec(&set[j]);
            hr = VarDecCmp(&set[i], &set[j]); ar_end(hr, 0); printf("\n");
        }
    for (k = 0; k < sizeof pairs / sizeof *pairs; k++) {
        DECIMAL a = dec_str(pairs[k].a), b = dec_str(pairs[k].b);
        dec2("VarDecAdd", VarDecAdd, a, b);
        dec2("VarDecSub", VarDecSub, a, b);
        dec2("VarDecMul", VarDecMul, a, b);
        dec2("VarDecDiv", VarDecDiv, a, b);
        printf("ar VarDecCmp "); put_dec(&a); printf(" "); put_dec(&b);
        hr = VarDecCmp(&a, &b); ar_end(hr, 0); printf("\n");
    }
    /* bad fields: a scale above 28, a sign other than 0 and 0x80 */
    {
        DECIMAL bad[] = {dec_raw(0, 29, 0, 5), dec_raw(1, 0, 0, 5), dec_raw(0x7F, 2, 0, 5), dec_raw(0, 255, 0, 1)};
        DECIMAL one = dec_str(L"1");
        for (i = 0; i < 4; i++) {
            dec2("VarDecAdd", VarDecAdd, bad[i], one);
            dec2("VarDecAdd", VarDecAdd, one, bad[i]);
            dec2("VarDecMul", VarDecMul, bad[i], one);
            dec2("VarDecDiv", VarDecDiv, one, bad[i]);
            printf("ar VarDecCmp "); put_dec(&bad[i]); printf(" "); put_dec(&one);
            hr = VarDecCmp(&bad[i], &one); ar_end(hr, 0); printf("\n");
        }
        m = 0;
        for (i = 0; i < n; i++) un[m++] = set[i];
        for (i = 0; i < sizeof more_un / sizeof *more_un; i++) un[m++] = dec_str(more_un[i]);
        un[m++] = bad[0];
        un[m++] = bad[1];
    }
    for (i = 0; i < m; i++) {
        dec1("VarDecAbs", VarDecAbs, un[i]);
        dec1("VarDecFix", VarDecFix, un[i]);
        dec1("VarDecInt", VarDecInt, un[i]);
        dec1("VarDecNeg", VarDecNeg, un[i]);
        for (k = 0; k < sizeof places / sizeof *places; k++) {
            memset(&r, 0, sizeof r);
            printf("ar VarDecRound "); put_dec(&un[i]); printf(" I4:%d", places[k]);
            __try { hr = VarDecRound(&un[i], places[k], &r); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); continue; }
            ar_end(hr, 1); if (SUCCEEDED(hr)) put_dec(&r); printf("\n");
        }
        for (k = 0; k < sizeof r8s / sizeof *r8s; k++) {
            printf("ar VarDecCmpR8 "); put_dec(&un[i]); printf(" "); put_r8(r8s[k]);
            __try { hr = VarDecCmpR8(&un[i], r8s[k]); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); continue; }
            ar_end(hr, 0); printf("\n");
        }
    }
}

static void arith_cy(void) {
    static const LONGLONG cys[] = {0, 1, 5000, 15000, 25000, -25000, 35000, -15000, 12345, -12345, 10000, 123456789,
                                   9223372036854775807LL, -9223372036854775807LL - 1, -5, 3037000499LL * 10000};
    static const LONG i4s[] = {0, 1, -1, 3, 1000000, 2147483647, -2147483647 - 1};
    static const LONGLONG i8s[] = {0, 2, -3, 1000000000000LL, 9223372036854775807LL, -9223372036854775807LL - 1};
    static const int places[] = {0, 1, 2, 3, 4, 5, -1};
    static const double r8s[] = {0.0, 1.5, -2.5, 0.00005, 1e300, 922337203685477.5807, 0.0001, 1.2345};
    int n = sizeof cys / sizeof *cys, i, j, k;
    CY a, b, r;
    HRESULT hr;
    for (i = 0; i < n; i++)
        for (j = 0; j < n; j++) {
            a.int64 = cys[i]; b.int64 = cys[j];
            cy2("VarCyAdd", VarCyAdd, a, b);
            cy2("VarCySub", VarCySub, a, b);
            cy2("VarCyMul", VarCyMul, a, b);
            printf("ar VarCyCmp "); put_cy(a); printf(" "); put_cy(b);
            hr = VarCyCmp(a, b); ar_end(hr, 0); printf("\n");
        }
    for (i = 0; i < n; i++) {
        a.int64 = cys[i];
        cy1("VarCyAbs", VarCyAbs, a);
        cy1("VarCyFix", VarCyFix, a);
        cy1("VarCyInt", VarCyInt, a);
        cy1("VarCyNeg", VarCyNeg, a);
        for (k = 0; k < sizeof i4s / sizeof *i4s; k++) {
            r.int64 = 0;
            printf("ar VarCyMulI4 "); put_cy(a); printf(" I4:%ld", i4s[k]);
            hr = VarCyMulI4(a, i4s[k], &r); ar_end(hr, 1); if (SUCCEEDED(hr)) put_cy(r); printf("\n");
        }
        for (k = 0; k < sizeof i8s / sizeof *i8s; k++) {
            r.int64 = 0;
            printf("ar VarCyMulI8 "); put_cy(a); printf(" I8:%lld", i8s[k]);
            hr = VarCyMulI8(a, i8s[k], &r); ar_end(hr, 1); if (SUCCEEDED(hr)) put_cy(r); printf("\n");
        }
        for (k = 0; k < sizeof places / sizeof *places; k++) {
            r.int64 = 0;
            printf("ar VarCyRound "); put_cy(a); printf(" I4:%d", places[k]);
            hr = VarCyRound(a, places[k], &r); ar_end(hr, 1); if (SUCCEEDED(hr)) put_cy(r); printf("\n");
        }
        for (k = 0; k < sizeof r8s / sizeof *r8s; k++) {
            printf("ar VarCyCmpR8 "); put_cy(a); printf(" "); put_r8(r8s[k]);
            hr = VarCyCmpR8(a, r8s[k]); ar_end(hr, 0); printf("\n");
        }
    }
    /* rounding of the products' fifth decimal: 0.0001 * 0.5 and the like */
    {
        static const LONGLONG odd[][2] = {{1, 5000}, {3, 5000}, {1, 15000}, {-1, 5000}, {-3, 5000}, {12345, 12345}, {5, 1000}, {15, 1000}, {25, 1000}};
        for (k = 0; k < sizeof odd / sizeof *odd; k++) {
            a.int64 = odd[k][0]; b.int64 = odd[k][1];
            cy2("VarCyMul", VarCyMul, a, b);
        }
    }
}

static void arith_r8(void) {
    static const double vals[] = {2.5, 3.5, -2.5, 2.45, 2.55, 1.005, 0.125, 1e300, 123.456, -0.5, 0.5, 1.5, 0.0, -0.0, 1e-300, 1234567.891, 0.285, 0.3};
    static const int places[] = {0, 1, 2, 3, -1, 15, 16, 22, 23};
    static const double pows[][2] = {{2, 10}, {2, 0.5}, {-8, 1.0 / 3}, {0, 0}, {0, -1}, {-1, 0.5}, {10, 309}, {1e308, 2}, {2, -1}, {-2, 3}, {1, 1e300}, {4, 0.5}};
    static const float r4s[] = {1.1f, 0.5f, 0.0f, -2.5f, 16777217.0f, 3.4e38f};
    static const double r8s[] = {1.1, 0.5, 0.0, -2.5, 16777216.0, 3.4e38, 1.100000023841858};
    double r;
    HRESULT hr;
    int i, k;
    for (i = 0; i < sizeof vals / sizeof *vals; i++)
        for (k = 0; k < sizeof places / sizeof *places; k++) {
            r = 0;
            printf("ar VarR8Round "); put_r8(vals[i]); printf(" I4:%d", places[k]);
            hr = VarR8Round(vals[i], places[k], &r); ar_end(hr, 1); if (SUCCEEDED(hr)) put_r8(r); printf("\n");
        }
    for (k = 0; k < sizeof pows / sizeof *pows; k++) {
        r = 0;
        printf("ar VarR8Pow "); put_r8(pows[k][0]); printf(" "); put_r8(pows[k][1]);
        hr = VarR8Pow(pows[k][0], pows[k][1], &r); ar_end(hr, 1); if (SUCCEEDED(hr)) put_r8(r); printf("\n");
    }
    for (i = 0; i < sizeof r4s / sizeof *r4s; i++)
        for (k = 0; k < sizeof r8s / sizeof *r8s; k++) {
            printf("ar VarR4CmpR8 "); put_r4(r4s[i]); printf(" "); put_r8(r8s[k]);
            hr = VarR4CmpR8(r4s[i], r8s[k]); ar_end(hr, 0); printf("\n");
        }
}

static BSTR bstr_n(const WCHAR *s, UINT n) { return s ? SysAllocStringLen(s, n) : NULL; }

static void arith_bstr(void) {
    static const struct { const WCHAR *s; UINT n; } strs[] = {
        {NULL, 0}, {L"", 0}, {L"a", 1}, {L"A", 1}, {L"b", 1}, {L"ab", 2}, {L"a\0b", 3}, {L"a\0c", 3}, {L"\x00e4", 1}, {L"ae", 2}, {L"a-b", 3}, {L"10", 2}, {L"9", 1},
    };
    static const ULONG flags[] = {NORM_IGNORECASE, NORM_IGNORENONSPACE, NORM_IGNORESYMBOLS, NORM_IGNOREWIDTH, NORM_IGNOREKANATYPE, SORT_STRINGSORT, 0x10000000, 0x80000000};
    static const LCID lcids[] = {0, 0x407, 0x41D, 0x400, 0x12345};
    int n = sizeof strs / sizeof *strs, i, j, k;
    HRESULT hr;
    BSTR a, b, r;
    for (i = 0; i < n; i++)
        for (j = 0; j < n; j++) {
            a = bstr_n(strs[i].s, strs[i].n); b = bstr_n(strs[j].s, strs[j].n);
            if (i < 8 && j < 8) {
                r = (BSTR)1;
                printf("ar VarBstrCat "); put_bstr(a); printf(" "); put_bstr(b);
                hr = VarBstrCat(a, b, &r); ar_end(hr, 1);
                if (SUCCEEDED(hr)) { put_bstr(r); printf(" B:%u", SysStringByteLen(r)); SysFreeString(r); }
                printf("\n");
            }
            printf("ar VarBstrCmp "); put_bstr(a); printf(" "); put_bstr(b); printf(" UI4:%u UI4:0", 0x409);
            hr = VarBstrCmp(a, b, 0x409, 0); ar_end(hr, 0); printf("\n");
            SysFreeString(a); SysFreeString(b);
        }
    for (i = 1; i < n; i++)
        for (j = 1; j < n; j++) {
            if (j != 1 && j != 2 && j != 3 && j != 9 && i != 2) continue;
            a = bstr_n(strs[i].s, strs[i].n); b = bstr_n(strs[j].s, strs[j].n);
            for (k = 0; k < sizeof flags / sizeof *flags; k++) {
                printf("ar VarBstrCmp "); put_bstr(a); printf(" "); put_bstr(b); printf(" UI4:%u UI4:%lu", 0x409, flags[k]);
                hr = VarBstrCmp(a, b, 0x409, flags[k]); ar_end(hr, 0); printf("\n");
            }
            for (k = 0; k < sizeof lcids / sizeof *lcids; k++) {
                printf("ar VarBstrCmp "); put_bstr(a); printf(" "); put_bstr(b); printf(" UI4:%lu UI4:0", lcids[k]);
                hr = VarBstrCmp(a, b, lcids[k], 0); ar_end(hr, 0); printf("\n");
            }
            SysFreeString(a); SysFreeString(b);
        }
    /* a NULL result pointer */
    a = SysAllocString(L"a");
    printf("ar VarBstrCat "); put_bstr(a); printf(" "); put_bstr(a); printf(" OUT:NULL");
    __try { hr = VarBstrCat(a, a, NULL); ar_end(hr, 0); printf("\n"); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); }
    SysFreeString(a);
    /* odd byte lengths: what the result's byte length is */
    {
        BSTR odd = SysAllocStringByteLen("abc", 3), two = SysAllocString(L"d");
        r = NULL;
        hr = VarBstrCat(odd, two, &r);
        printf("ar odd VarBstrCat B:3 B:2 -> %08lx B:%u\n", hr, r ? SysStringByteLen(r) : 0);
        SysFreeString(r); r = NULL;
        hr = VarBstrCat(two, odd, &r);
        printf("ar odd VarBstrCat B:2 B:3 -> %08lx B:%u\n", hr, r ? SysStringByteLen(r) : 0);
        SysFreeString(r);
        SysFreeString(odd); SysFreeString(two);
    }
}

static void arith(void) {
    arith_dec();
    arith_cy();
    arith_r8();
    arith_bstr();
}

/* ---- round dp1634: Var*FromDisp and VariantChangeType(Ex) of an object,
 * with a counted IDispatch that logs every call (#1634). Each line:
 *   dp WHAT CASE LCID ... -> HRESULT RESULT refs=N log=CALL,CALL,...
 * CASE the object's answer to Invoke (dp_cases), refs its count after. -- */

typedef struct DispObj { void **vtbl; int id; LONG refs; HRESULT hr; VARIANT value; int nodisp; int fill_ei; } DispObj;
static char dp_log[2048];
static void dp_add(const char *s) { if (strlen(dp_log) + strlen(s) < 2000) { strcat(dp_log, s); strcat(dp_log, ","); } }

static HRESULT STDMETHODCALLTYPE dp_qi(IDispatch *This, REFIID iid, void **out) {
    DispObj *o = (DispObj *)This;
    char b[64];
    sprintf(b, "QI%d:%08lx", o->id, iid->Data1);
    dp_add(b);
    if (IsEqualIID(iid, &IID_IUnknown) || (!o->nodisp && IsEqualIID(iid, &IID_IDispatch))) {
        *out = This;
        InterlockedIncrement(&o->refs);
        return S_OK;
    }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE dp_addref(IDispatch *This) { DispObj *o = (DispObj *)This; char b[32]; sprintf(b, "AddRef%d", o->id); dp_add(b); return InterlockedIncrement(&o->refs); }
static ULONG STDMETHODCALLTYPE dp_release(IDispatch *This) { DispObj *o = (DispObj *)This; char b[32]; sprintf(b, "Release%d", o->id); dp_add(b); return InterlockedDecrement(&o->refs); }
static HRESULT STDMETHODCALLTYPE dp_count(IDispatch *This, UINT *n) { dp_add("GetTypeInfoCount"); if (n) *n = 0; return S_OK; }
static HRESULT STDMETHODCALLTYPE dp_typeinfo(IDispatch *This, UINT i, LCID l, ITypeInfo **t) { dp_add("GetTypeInfo"); if (t) *t = NULL; return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE dp_ids(IDispatch *This, REFIID r, LPOLESTR *n, UINT c, LCID l, DISPID *d) { dp_add("GetIDsOfNames"); return E_NOTIMPL; }
static HRESULT STDMETHODCALLTYPE dp_invoke(IDispatch *This, DISPID id, REFIID riid, LCID lcid, WORD flags, DISPPARAMS *p, VARIANT *res, EXCEPINFO *ei, UINT *argerr) {
    DispObj *o = (DispObj *)This;
    char b[400];
    sprintf(b, "Invoke%d:id=%ld riid=%s lcid=%04lx flags=%u params=%s", o->id, id, riid == NULL ? "null" : IsEqualIID(riid, &IID_NULL) ? "IID_NULL" : "other", lcid, flags, p ? "set" : "null");
    if (p) sprintf(b + strlen(b), " args=%u named=%u rgvarg=%s rgdispid=%s", p->cArgs, p->cNamedArgs, p->rgvarg ? "set" : "null", p->rgdispidNamedArgs ? "set" : "null");
    sprintf(b + strlen(b), " res=%s", res ? "set" : "null");
    if (res) sprintf(b + strlen(b), ":%u", V_VT(res));
    sprintf(b + strlen(b), " ei=%s argerr=%s", ei ? "set" : "null", argerr ? "set" : "null");
    dp_add(b);
    if (ei && o->fill_ei) {
        memset(ei, 0, sizeof *ei);
        ei->wCode = o->fill_ei == 2 ? 1001 : 0;
        ei->scode = o->fill_ei == 2 ? 0 : 0x80041234;
        ei->bstrDescription = SysAllocString(L"boom");
    }
    if (argerr) *argerr = 0;
    if (FAILED(o->hr)) return o->hr;
    if (res) {
        VariantCopy(res, &o->value);
        if (V_VT(res) == VT_DISPATCH && V_DISPATCH(res)) { /* VariantCopy counted it (logged) */ }
    }
    return o->hr;
}
static void *dp_vtbl[] = {(void *)dp_qi, (void *)dp_addref, (void *)dp_release, (void *)dp_count, (void *)dp_typeinfo, (void *)dp_ids, (void *)dp_invoke};
static DispObj dp_obj = {dp_vtbl, 1};
static DispObj dp_obj2 = {dp_vtbl, 2};

/* The answers: 1 I4 7, 2 BSTR "12", 3 R8 1.5, 4 EMPTY, 5 NULL, 6 DISP_E_MEMBERNOTFOUND, 7 E_FAIL,
 * 8 DISP_E_EXCEPTION (scode 0x80041234), 9 another object (whose value is I4 9), 10 I4 100000,
 * 11 S_FALSE with I4 3, 12 BOOL -1, 13 ERROR 0x80020004, 14 I4 7 without IDispatch from QueryInterface,
 * 15 DISP_E_EXCEPTION (wCode 1001), 16 BSTR "abc", 17 DATE 45000.5, 18 DISP_E_EXCEPTION without filling. */
static void dp_case(int c) {
    DispObj *o = &dp_obj;
    VariantClear(&o->value);
    o->refs = 1; o->hr = S_OK; o->nodisp = 0; o->fill_ei = 0;
    dp_obj2.refs = 1; dp_obj2.hr = S_OK; VariantInit(&dp_obj2.value); V_VT(&dp_obj2.value) = VT_I4; V_I4(&dp_obj2.value) = 9;
    VariantInit(&o->value);
    switch (c) {
    case 1: case 14: V_VT(&o->value) = VT_I4; V_I4(&o->value) = 7; o->nodisp = c == 14; break;
    case 2: V_VT(&o->value) = VT_BSTR; V_BSTR(&o->value) = SysAllocString(L"12"); break;
    case 3: V_VT(&o->value) = VT_R8; V_R8(&o->value) = 1.5; break;
    case 4: break;
    case 5: V_VT(&o->value) = VT_NULL; break;
    case 6: o->hr = DISP_E_MEMBERNOTFOUND; break;
    case 7: o->hr = E_FAIL; break;
    case 8: o->hr = DISP_E_EXCEPTION; o->fill_ei = 1; break;
    case 9: V_VT(&o->value) = VT_DISPATCH; V_DISPATCH(&o->value) = (IDispatch *)&dp_obj2; break;
    case 10: V_VT(&o->value) = VT_I4; V_I4(&o->value) = 100000; break;
    case 11: o->hr = S_FALSE; V_VT(&o->value) = VT_I4; V_I4(&o->value) = 3; break;
    case 12: V_VT(&o->value) = VT_BOOL; V_BOOL(&o->value) = VARIANT_TRUE; break;
    case 13: V_VT(&o->value) = VT_ERROR; V_ERROR(&o->value) = 0x80020004; break;
    case 15: o->hr = DISP_E_EXCEPTION; o->fill_ei = 2; break;
    case 16: V_VT(&o->value) = VT_BSTR; V_BSTR(&o->value) = SysAllocString(L"abc"); break;
    case 17: V_VT(&o->value) = VT_DATE; V_DATE(&o->value) = 45000.5; break;
    case 18: o->hr = DISP_E_EXCEPTION; break;
    }
    dp_log[0] = 0;
}
static void dp_tail(void) {
    printf(" refs=%ld", dp_obj.refs);
    if (dp_obj2.refs != 1) printf(" refs2=%ld", dp_obj2.refs);
    printf(" log=%s\n", dp_log[0] ? dp_log : "-");
}

typedef HRESULT(STDAPICALLTYPE *disp_fn)(IDispatch *, LCID, void *);
static void dp_fn(const char *name, disp_fn f, VARTYPE vt, int c, LCID lcid) {
    VARIANT out;
    HRESULT hr = 0;
    dp_case(c);
    memset(&out, 0, sizeof out);
    printf("dp %s c%d %04lx", name, c, lcid);
    __try {
        hr = f((IDispatch *)&dp_obj, lcid, vt == VT_DECIMAL ? (void *)&V_DECIMAL(&out) : (void *)&V_I8(&out));
    } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); return; }
    printf(" -> %08lx ", hr);
    if (SUCCEEDED(hr)) { V_VT(&out) = vt; put_value(&out); VariantClear(&out); } else printf("-");
    dp_tail();
}
static void dp_bstr(int c, LCID lcid, ULONG flags) {
    BSTR out = (BSTR)0;
    HRESULT hr;
    dp_case(c);
    printf("dp VarBstrFromDisp c%d %04lx %02lx", c, lcid, flags);
    hr = VarBstrFromDisp((IDispatch *)&dp_obj, lcid, flags, &out);
    printf(" -> %08lx ", hr);
    if (SUCCEEDED(hr)) { put_bstr(out); SysFreeString(out); } else printf("-");
    dp_tail();
}
/* VariantChangeTypeEx of a VARIANT holding the object as `svt` (VT_DISPATCH, VT_UNKNOWN or
 * VT_DISPATCH | VT_BYREF), into another VARIANT or in place (`inplace`). */
static void dp_ct(int c, LCID lcid, USHORT flags, VARTYPE svt, VARTYPE to, int inplace) {
    VARIANT src, dst;
    IDispatch *p = (IDispatch *)&dp_obj;
    HRESULT hr;
    dp_case(c);
    VariantInit(&src); VariantInit(&dst);
    V_VT(&src) = svt;
    if (svt & VT_BYREF) V_BYREF(&src) = &p; else V_DISPATCH(&src) = p;
    printf("dp ct%s c%d %04lx %02x %u %u", inplace ? "-inplace" : "", c, lcid, flags, svt, to);
    __try {
        hr = VariantChangeTypeEx(inplace ? &src : &dst, &src, lcid, flags, to);
    } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); return; }
    printf(" -> %08lx ", hr);
    if (SUCCEEDED(hr)) put_value(inplace ? &src : &dst); else printf("-");
    printf(" srcvt=%u", V_VT(&src));
    if (!inplace) VariantClear(&dst);
    dp_tail();
}

static void fromdisp(void) {
    int c;
    static const struct { const char *name; disp_fn f; VARTYPE vt; } fns[] = {
        {"VarI2FromDisp", (disp_fn)VarI2FromDisp, VT_I2}, {"VarI4FromDisp", (disp_fn)VarI4FromDisp, VT_I4},
        {"VarR4FromDisp", (disp_fn)VarR4FromDisp, VT_R4}, {"VarR8FromDisp", (disp_fn)VarR8FromDisp, VT_R8},
        {"VarDateFromDisp", (disp_fn)VarDateFromDisp, VT_DATE}, {"VarCyFromDisp", (disp_fn)VarCyFromDisp, VT_CY},
        {"VarBoolFromDisp", (disp_fn)VarBoolFromDisp, VT_BOOL}, {"VarUI1FromDisp", (disp_fn)VarUI1FromDisp, VT_UI1},
        {"VarDecFromDisp", (disp_fn)VarDecFromDisp, VT_DECIMAL}, {"VarI1FromDisp", (disp_fn)VarI1FromDisp, VT_I1},
        {"VarUI2FromDisp", (disp_fn)VarUI2FromDisp, VT_UI2}, {"VarUI4FromDisp", (disp_fn)VarUI4FromDisp, VT_UI4},
        {"VarI8FromDisp", (disp_fn)VarI8FromDisp, VT_I8}, {"VarUI8FromDisp", (disp_fn)VarUI8FromDisp, VT_UI8},
    };
    static const VARTYPE tos[] = {VT_I4, VT_BSTR, VT_R8, VT_I2, VT_DECIMAL, VT_BOOL, VT_EMPTY, VT_NULL, VT_DISPATCH, VT_UNKNOWN, VT_VARIANT, VT_ERROR};
    int i, t;
    for (i = 0; i < sizeof fns / sizeof *fns; i++)
        for (c = 1; c <= 18; c++) dp_fn(fns[i].name, fns[i].f, fns[i].vt, c, 0x407);
    dp_fn("VarI4FromDisp", (disp_fn)VarI4FromDisp, VT_I4, 2, 0x409);
    dp_fn("VarR8FromDisp", (disp_fn)VarR8FromDisp, VT_R8, 2, 0);
    for (c = 1; c <= 18; c++) { dp_bstr(c, 0x407, 0); dp_bstr(c, 0x409, 0); }
    dp_bstr(12, 0x409, VARIANT_ALPHABOOL); dp_bstr(12, 0x409, VARIANT_LOCALBOOL); dp_bstr(17, 0x409, VAR_DATEVALUEONLY);
    for (c = 1; c <= 18; c++)
        for (t = 0; t < sizeof tos / sizeof *tos; t++) dp_ct(c, 0x407, 0, VT_DISPATCH, tos[t], 0);
    for (c = 1; c <= 3; c++) {
        dp_ct(c, 0x409, VARIANT_NOVALUEPROP, VT_DISPATCH, VT_I4, 0);
        dp_ct(c, 0x409, VARIANT_NOVALUEPROP, VT_DISPATCH, VT_BSTR, 0);
        dp_ct(c, 0x409, VARIANT_ALPHABOOL, VT_DISPATCH, VT_BSTR, 0);
        dp_ct(c, 0x409, 0, VT_DISPATCH, VT_I4, 1);
        dp_ct(c, 0x409, 0, VT_DISPATCH, VT_BSTR, 1);
        dp_ct(c, 0x409, 0, VT_DISPATCH | VT_BYREF, VT_I4, 0);
        dp_ct(c, 0x409, 0, VT_DISPATCH | VT_BYREF, VT_DISPATCH, 0);
    }
    for (c = 1; c <= 18; c++) dp_ct(c, 0x409, 0, VT_UNKNOWN, VT_I4, 0);
    dp_ct(14, 0x409, 0, VT_UNKNOWN, VT_BSTR, 0);
    dp_ct(14, 0x409, 0, VT_UNKNOWN, VT_DISPATCH, 0);
    dp_ct(1, 0x409, 0, VT_UNKNOWN, VT_DISPATCH, 0);
    dp_ct(12, 0x409, VARIANT_ALPHABOOL, VT_DISPATCH, VT_BSTR, 0);
    dp_ct(12, 0x409, VARIANT_LOCALBOOL, VT_DISPATCH, VT_BSTR, 0);
    dp_ct(1, 0x409, 0, VT_DISPATCH, VT_I4 | VT_BYREF, 0);
    dp_ct(1, 0x409, 0, VT_DISPATCH, VT_I4 | VT_ARRAY, 0);
    /* a NULL object */
    {
        VARIANT src, dst;
        LONG l = 0;
        HRESULT hr;
        dp_case(1);
        printf("dp VarI4FromDisp null 0409");
        __try { hr = VarI4FromDisp(NULL, 0x409, &l); printf(" -> %08lx", hr); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash"); }
        printf("\n");
        VariantInit(&src); VariantInit(&dst);
        V_VT(&src) = VT_DISPATCH; V_DISPATCH(&src) = NULL;
        printf("dp ct null 0409 00 9 3");
        __try { hr = VariantChangeTypeEx(&dst, &src, 0x409, 0, VT_I4); printf(" -> %08lx ", hr); if (SUCCEEDED(hr)) put_value(&dst); else printf("-"); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash"); }
        printf("\n");
        V_VT(&src) = VT_UNKNOWN;
        printf("dp ct null 0409 00 13 3");
        __try { hr = VariantChangeTypeEx(&dst, &src, 0x409, 0, VT_I4); printf(" -> %08lx ", hr); if (SUCCEEDED(hr)) put_value(&dst); else printf("-"); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash"); }
        printf("\n");
        dp_case(1);
        printf("dp VarI4FromDisp outnull c1 0409");
        __try { hr = VarI4FromDisp((IDispatch *)&dp_obj, 0x409, NULL); printf(" -> %08lx", hr); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash"); }
        dp_tail();
    }
}

/* ---- round rc1635: IRecordInfo over a record's type information (#1635).
 * A library made with CreateTypeLib2 (saved, loaded back with LoadTypeLibEx)
 * holds the record Rec (the fields of rc_fields), Inner {LONG a; BSTR s},
 * an enum, an interface, an alias of Rec, a record without a GUID and
 * PtrRec {LONG *p; LONG x}. Each line starts "rc". A record is shown field
 * by field: plain values as numbers, pointers as 0, cc (0xCC.. as RecordInit
 * found them), same (the pointer of the record compared with), new (another
 * one) and a BSTR's text after them; obj is the counted IUnknown. ------- */

#pragma comment(lib, "user32.lib")
#include <olectl.h>
#include <stdlib.h>
static const GUID rc_stdole = {0x00020430, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};

typedef struct { const WCHAR *name; VARTYPE vt; int ud; VARTYPE inner; } RcField;
static const RcField rc_fields[] = {
    {L"l", VT_I4}, {L"b", VT_BSTR}, {L"v", VT_VARIANT}, {L"u", VT_UNKNOWN}, {L"i2", VT_I2}, {L"d", VT_R8},
    {L"in", VT_USERDEFINED, 1}, {L"sa", VT_SAFEARRAY, 0, VT_I4}, {L"c", VT_UI1}, {L"disp", VT_DISPATCH},
    {L"dec", VT_DECIMAL}, {L"cy", VT_CY}, {L"bo", VT_BOOL}, {L"e", VT_USERDEFINED, 2}, {L"i8", VT_I8},
};
#define RC_N (sizeof rc_fields / sizeof *rc_fields)
static ULONG rc_off[RC_N], rc_size, rc_in_off[2], rc_in_size, rc_ptr_off[2], rc_ptr_size;
static const GUID rc_libid = {0x16350000, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 0}};
static const GUID rc_g_rec = {0x16350001, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 1}};
static const GUID rc_g_inner = {0x16350002, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 2}};
static const GUID rc_g_enum = {0x16350003, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 3}};
static const GUID rc_g_iface = {0x16350004, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 4}};
static const GUID rc_g_alias = {0x16350005, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 5}};
static const GUID rc_g_ptr = {0x16350006, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 6}};
static const GUID rc_g_none = {0x16350007, 0x1635, 0x1635, {0x16, 0x35, 0, 0, 0, 0, 0, 7}};
static WCHAR rc_path[MAX_PATH];
static ITypeLib *rc_lib;
static ITypeInfo *rc_t_rec, *rc_t_inner, *rc_t_enum, *rc_t_iface, *rc_t_alias, *rc_t_noguid, *rc_t_ptr, *rc_t_created;
static IRecordInfo *rc_ri, *rc_ri_inner, *rc_ri_ptr;
#define RC_CC ((void *)(ULONG_PTR)0xCCCCCCCCCCCCCCCCull)

static ULONG refs_of(IUnknown *p) { ULONG n; if (!p) return 0; n = IUnknown_AddRef(p); IUnknown_Release(p); return n - 1; }

static ICreateTypeInfo *rc_new(ICreateTypeLib2 *lib, const WCHAR *name, TYPEKIND kind, const GUID *g) {
    ICreateTypeInfo *ct = NULL;
    HRESULT hr = ICreateTypeLib2_CreateTypeInfo(lib, (LPOLESTR)name, kind, &ct);
    HRESULT hg = (hr == S_OK && g) ? ICreateTypeInfo_SetGuid(ct, g) : S_OK;
    printf("rc create %ls kind=%d -> %08lx %08lx\n", name, kind, hr, hg);
    return ct;
}

static void rc_var(ICreateTypeInfo *ct, UINT i, const WCHAR *name, VARTYPE vt, HREFTYPE href, VARTYPE inner) {
    VARDESC vd;
    TYPEDESC in;
    HRESULT h1, h2;
    memset(&vd, 0, sizeof vd);
    memset(&in, 0, sizeof in);
    vd.memid = 0x40000000 + i;
    vd.varkind = VAR_PERINSTANCE;
    vd.elemdescVar.tdesc.vt = vt;
    if (vt == VT_USERDEFINED) vd.elemdescVar.tdesc.hreftype = href;
    if (vt == VT_SAFEARRAY || vt == VT_PTR) { in.vt = inner; vd.elemdescVar.tdesc.lptdesc = &in; }
    h1 = ICreateTypeInfo_AddVarDesc(ct, i, &vd);
    h2 = ICreateTypeInfo_SetVarName(ct, i, (LPOLESTR)name);
    if (h1 || h2) printf("rc var %ls -> %08lx %08lx\n", name, h1, h2);
}

static ITypeInfo *rc_ti(ICreateTypeInfo *ct) {
    ITypeInfo *t = NULL;
    if (ct) ICreateTypeInfo_QueryInterface(ct, &IID_ITypeInfo, (void **)&t);
    return t;
}

/* A type's layout as the loaded library has it: offsets into `off`. */
static void rc_layout(const char *name, ITypeInfo *t, ULONG *off, ULONG n, ULONG *size) {
    TYPEATTR *ta = NULL;
    HRESULT hr;
    UINT i;
    printf("rc layout %s", name);
    if (!t) { printf(" none\n"); return; }
    hr = ITypeInfo_GetTypeAttr(t, &ta);
    if (hr) { printf(" -> %08lx\n", hr); return; }
    printf(" kind=%d size=%lu align=%u vars=%u flags=%04x offs=", ta->typekind, ta->cbSizeInstance, ta->cbAlignment, ta->cVars, ta->wTypeFlags);
    if (size) *size = ta->cbSizeInstance;
    for (i = 0; i < ta->cVars; i++) {
        VARDESC *vd = NULL;
        if (ITypeInfo_GetVarDesc(t, i, &vd) == S_OK) {
            printf("%s%lu", i ? "," : "", vd->varkind == VAR_PERINSTANCE ? vd->oInst : 0xFFFFFFFF);
            if (off && i < n) off[i] = vd->oInst;
            ITypeInfo_ReleaseVarDesc(t, vd);
        }
    }
    printf("\n");
    ITypeInfo_ReleaseTypeAttr(t, ta);
}

static void rc_build(void) {
    ICreateTypeLib2 *lib = NULL;
    ICreateTypeInfo *c_inner, *c_rec, *c_enum, *c_iface, *c_alias, *c_none, *c_ptr;
    ITypeLib *std = NULL;
    ITypeInfo *unk = NULL;
    HREFTYPE h_inner = 0, h_enum = 0, h_unk = 0, h_rec = 0;
    HRESULT hr;
    UINT i;
    WCHAR dir[MAX_PATH];
    GetTempPathW(MAX_PATH, dir);
    swprintf(rc_path, MAX_PATH, L"%lsrc1635-%u.tlb", dir, (unsigned)sizeof(void *));
    hr = CreateTypeLib2(sizeof(void *) == 8 ? SYS_WIN64 : SYS_WIN32, rc_path, &lib);
    printf("rc createtypelib2 -> %08lx\n", hr);
    if (hr) return;
    printf("rc lib setguid=%08lx setname=%08lx setversion=%08lx setlcid=%08lx\n", ICreateTypeLib2_SetGuid(lib, &rc_libid),
           ICreateTypeLib2_SetName(lib, L"RcLib"), ICreateTypeLib2_SetVersion(lib, 1, 0), ICreateTypeLib2_SetLcid(lib, 0));
    c_inner = rc_new(lib, L"Inner", TKIND_RECORD, &rc_g_inner);
    rc_var(c_inner, 0, L"a", VT_I4, 0, 0);
    rc_var(c_inner, 1, L"s", VT_BSTR, 0, 0);
    c_enum = rc_new(lib, L"RcEnum", TKIND_ENUM, &rc_g_enum);
    {
        VARDESC vd;
        VARIANT val;
        memset(&vd, 0, sizeof vd);
        VariantInit(&val);
        V_VT(&val) = VT_I4;
        V_I4(&val) = 2;
        vd.memid = 0x40000000;
        vd.varkind = VAR_CONST;
        vd.lpvarValue = &val;
        vd.elemdescVar.tdesc.vt = VT_I4;
        printf("rc enum add=%08lx name=%08lx\n", ICreateTypeInfo_AddVarDesc(c_enum, 0, &vd), ICreateTypeInfo_SetVarName(c_enum, 0, L"RcTwo"));
    }
    c_rec = rc_new(lib, L"Rec", TKIND_RECORD, &rc_g_rec);
    printf("rc addref inner=%08lx enum=%08lx\n", ICreateTypeInfo_AddRefTypeInfo(c_rec, rc_ti(c_inner), &h_inner),
           ICreateTypeInfo_AddRefTypeInfo(c_rec, rc_ti(c_enum), &h_enum));
    for (i = 0; i < RC_N; i++)
        rc_var(c_rec, i, rc_fields[i].name, rc_fields[i].vt, rc_fields[i].ud == 1 ? h_inner : h_enum, rc_fields[i].inner);
    c_iface = rc_new(lib, L"IRc", TKIND_INTERFACE, &rc_g_iface);
    hr = LoadRegTypeLib(&rc_stdole, 2, 0, 0, &std);
    if (hr == S_OK) hr = ITypeLib_GetTypeInfoOfGuid(std, &IID_IUnknown, &unk);
    if (hr == S_OK) hr = ICreateTypeInfo_AddRefTypeInfo(c_iface, unk, &h_unk);
    if (hr == S_OK) hr = ICreateTypeInfo_AddImplType(c_iface, 0, h_unk);
    printf("rc iface base -> %08lx\n", hr);
    c_alias = rc_new(lib, L"RecAlias", TKIND_ALIAS, &rc_g_alias);
    {
        TYPEDESC td;
        hr = ICreateTypeInfo_AddRefTypeInfo(c_alias, rc_ti(c_rec), &h_rec);
        td.vt = VT_USERDEFINED;
        td.hreftype = h_rec;
        printf("rc alias -> %08lx %08lx\n", hr, ICreateTypeInfo_SetTypeDescAlias(c_alias, &td));
    }
    c_none = rc_new(lib, L"NoGuid", TKIND_RECORD, NULL);
    rc_var(c_none, 0, L"x", VT_I4, 0, 0);
    c_ptr = rc_new(lib, L"PtrRec", TKIND_RECORD, &rc_g_ptr);
    rc_var(c_ptr, 0, L"p", VT_PTR, 0, VT_I4);
    rc_var(c_ptr, 1, L"x", VT_I4, 0, 0);
    printf("rc layouts inner=%08lx enum=%08lx rec=%08lx iface=%08lx alias=%08lx none=%08lx ptr=%08lx\n", ICreateTypeInfo_LayOut(c_inner),
           ICreateTypeInfo_LayOut(c_enum), ICreateTypeInfo_LayOut(c_rec), ICreateTypeInfo_LayOut(c_iface), ICreateTypeInfo_LayOut(c_alias),
           ICreateTypeInfo_LayOut(c_none), ICreateTypeInfo_LayOut(c_ptr));
    rc_t_created = rc_ti(c_rec);
    rc_layout("created-Rec", rc_t_created, NULL, 0, NULL);
    printf("rc save -> %08lx\n", ICreateTypeLib2_SaveAllChanges(lib));
    hr = LoadTypeLibEx(rc_path, REGKIND_NONE, &rc_lib);
    printf("rc load -> %08lx\n", hr);
    if (hr) return;
    ITypeLib_GetTypeInfoOfGuid(rc_lib, &rc_g_rec, &rc_t_rec);
    ITypeLib_GetTypeInfoOfGuid(rc_lib, &rc_g_inner, &rc_t_inner);
    ITypeLib_GetTypeInfoOfGuid(rc_lib, &rc_g_enum, &rc_t_enum);
    ITypeLib_GetTypeInfoOfGuid(rc_lib, &rc_g_iface, &rc_t_iface);
    ITypeLib_GetTypeInfoOfGuid(rc_lib, &rc_g_alias, &rc_t_alias);
    ITypeLib_GetTypeInfoOfGuid(rc_lib, &rc_g_ptr, &rc_t_ptr);
    ITypeLib_GetTypeInfo(rc_lib, 5, &rc_t_noguid);
    rc_layout("Rec", rc_t_rec, rc_off, RC_N, &rc_size);
    rc_layout("Inner", rc_t_inner, rc_in_off, 2, &rc_in_size);
    rc_layout("RcEnum", rc_t_enum, NULL, 0, NULL);
    rc_layout("IRc", rc_t_iface, NULL, 0, NULL);
    rc_layout("RecAlias", rc_t_alias, NULL, 0, NULL);
    rc_layout("NoGuid", rc_t_noguid, NULL, 0, NULL);
    rc_layout("PtrRec", rc_t_ptr, rc_ptr_off, 2, &rc_ptr_size);
}

static void rc_ptrword(void *p, void *was) {
    if (!p) printf("0");
    else if (p == RC_CC) printf("cc");
    else if (p == was) printf("same");
    else printf("new");
}

static void rc_bstr_field(BYTE *f, BYTE *g) {
    BSTR b = *(BSTR *)f;
    rc_ptrword(b, g ? *(void **)g : NULL);
    if (b && (void *)b != RC_CC) { putchar(':'); put_bstr(b); }
}

static void rc_show(BYTE *rec, BYTE *ref) {
    UINT i;
    if (!rec) { printf(" rec=null"); return; }
    for (i = 0; i < RC_N; i++) {
        BYTE *f = rec + rc_off[i], *g = ref ? ref + rc_off[i] : NULL;
        printf(" %ls=", rc_fields[i].name);
        switch (rc_fields[i].vt) {
        case VT_I4: printf("%ld", *(LONG *)f); break;
        case VT_I2: printf("%d", *(SHORT *)f); break;
        case VT_UI1: printf("%u", *f); break;
        case VT_R8: put_r8(*(double *)f); break;
        case VT_CY: printf("%lld", *(LONGLONG *)f); break;
        case VT_BOOL: printf("%d", *(SHORT *)f); break;
        case VT_I8: printf("%lld", *(LONGLONG *)f); break;
        case VT_DECIMAL: put_dec((DECIMAL *)f); break;
        case VT_BSTR: rc_bstr_field(f, g); break;
        case VT_UNKNOWN:
        case VT_DISPATCH: {
            void *p = *(void **)f;
            if (p == (void *)FAKE_UNK) printf("obj"); else rc_ptrword(p, g ? *(void **)g : NULL);
            break;
        }
        case VT_VARIANT: {
            VARIANT *v = (VARIANT *)f;
            if (V_VT(v) == 0xCCCC) { printf("cc"); break; }
            printf("%u:", V_VT(v));
            if (V_VT(v) == VT_BSTR) { rc_bstr_field((BYTE *)&V_BSTR(v), g ? (BYTE *)&V_BSTR((VARIANT *)g) : NULL); }
            else if (V_VT(v) == VT_UNKNOWN) { if (V_UNKNOWN(v) == FAKE_UNK) printf("obj"); else rc_ptrword(V_UNKNOWN(v), NULL); }
            else if (V_VT(v) < VT_ARRAY) put_value(v);
            break;
        }
        case VT_SAFEARRAY: {
            SAFEARRAY *s = *(SAFEARRAY **)f;
            rc_ptrword(s, g ? *(void **)g : NULL);
            if (s && (void *)s != RC_CC) printf(":%lu:%ld", s->rgsabound[0].cElements, ((LONG *)s->pvData)[0]);
            break;
        }
        case VT_USERDEFINED:
            if (rc_fields[i].ud == 2) { printf("%ld", *(LONG *)f); break; }
            printf("{a=%ld s=", *(LONG *)(f + rc_in_off[0]));
            rc_bstr_field(f + rc_in_off[1], g ? g + rc_in_off[1] : NULL);
            printf("}");
            break;
        }
    }
}

static void rc_hex(BYTE *p, ULONG n) {
    ULONG i;
    printf(" hex=");
    for (i = 0; i < n; i++) printf("%02x", p[i]);
}

static BYTE *rc_alloc(void) {
    BYTE *p = (BYTE *)CoTaskMemAlloc(rc_size + 64);
    memset(p, 0, rc_size + 64);
    return p;
}

/* A record with every field set; the counted object's reference is the
 * record's own. */
static void rc_fill(BYTE *rec) {
    SAFEARRAY *s;
    memset(rec, 0, rc_size);
    *(LONG *)(rec + rc_off[0]) = 5;
    *(BSTR *)(rec + rc_off[1]) = SysAllocString(L"hi");
    V_VT((VARIANT *)(rec + rc_off[2])) = VT_BSTR;
    V_BSTR((VARIANT *)(rec + rc_off[2])) = SysAllocString(L"vx");
    *(IUnknown **)(rec + rc_off[3]) = FAKE_UNK;
    InterlockedIncrement(&unk_refs);
    *(SHORT *)(rec + rc_off[4]) = -2;
    *(double *)(rec + rc_off[5]) = 1.5;
    *(LONG *)(rec + rc_off[6] + rc_in_off[0]) = 9;
    *(BSTR *)(rec + rc_off[6] + rc_in_off[1]) = SysAllocString(L"in");
    s = SafeArrayCreateVector(VT_I4, 0, 3);
    ((LONG *)s->pvData)[0] = 33;
    *(SAFEARRAY **)(rec + rc_off[7]) = s;
    rec[rc_off[8]] = 200;
    VarDecFromR8(1.5, (DECIMAL *)(rec + rc_off[10]));
    *(LONGLONG *)(rec + rc_off[11]) = 12345;
    *(SHORT *)(rec + rc_off[12]) = VARIANT_TRUE;
    *(LONG *)(rec + rc_off[13]) = 2;
    *(LONGLONG *)(rec + rc_off[14]) = -7;
}

static void rc_from(const char *what, ITypeInfo *t, int out) {
    IRecordInfo *ri = NULL;
    HRESULT hr;
    ULONG before = refs_of((IUnknown *)t);
    __try { hr = GetRecordInfoFromTypeInfo(t, out ? &ri : NULL); } __except (EXCEPTION_EXECUTE_HANDLER) { hr = 0xC0000005; }
    printf("rc from %s -> %08lx ri=%s tirefs=%lu:%lu", what, hr, ri ? "set" : "null", before, refs_of((IUnknown *)t));
    if (ri) printf(" rirefs=%lu", refs_of((IUnknown *)ri));
    printf("\n");
    if (ri) IRecordInfo_Release(ri);
}

static void rc_field_value(VARIANT *v, BYTE *rec, UINT i) {
    BYTE *f = rec + rc_off[i];
    printf(" vt=%u", V_VT(v));
    switch (V_VT(v)) {
    case VT_BSTR: printf(" "); rc_ptrword(V_BSTR(v), *(void **)f); printf(":"); put_bstr(V_BSTR(v)); break;
    case VT_UNKNOWN: case VT_DISPATCH: printf(" %s", V_UNKNOWN(v) == FAKE_UNK ? "obj" : V_UNKNOWN(v) ? "other" : "0"); break;
    case VT_RECORD: {
        IRecordInfo *r = V_RECORDINFO(v);
        printf(" rec=%s info=%s match=%d", V_RECORD(v) == (void *)f ? "field" : V_RECORD(v) ? "new" : "0", r == rc_ri_inner ? "inner" : r ? "other" : "0",
               r && rc_ri_inner ? IRecordInfo_IsMatchingType(r, rc_ri_inner) : -1);
        if (V_RECORD(v)) { printf(" a=%ld s=", *(LONG *)((BYTE *)V_RECORD(v) + rc_in_off[0])); rc_bstr_field((BYTE *)V_RECORD(v) + rc_in_off[1], f + rc_in_off[1]); }
        break;
    }
    case VT_ARRAY | VT_I4: printf(" "); rc_ptrword(V_ARRAY(v), *(void **)f); if (V_ARRAY(v)) printf(":%ld", ((LONG *)V_ARRAY(v)->pvData)[0]); break;
    case VT_VARIANT | VT_BYREF: printf(" ref=%s", V_BYREF(v) == (void *)f ? "field" : "other"); break;
    default:
        if (V_VT(v) & VT_BYREF) printf(" ref=%s", V_BYREF(v) == (void *)f ? "field" : V_BYREF(v) ? "other" : "0");
        else { printf(" "); put_value(v); }
    }
}

static int rc_index(const WCHAR *name) {
    UINT i;
    for (i = 0; i < RC_N; i++) if (name && !_wcsicmp(name, rc_fields[i].name)) return i;
    return 0;
}

static void rc_get(BYTE *rec, const WCHAR *name, int nocopy, int nullvar) {
    VARIANT v;
    void *pv = NULL;
    HRESULT hr;
    VariantInit(&v);
    __try {
        if (nocopy) hr = IRecordInfo_GetFieldNoCopy(rc_ri, rec, name, nullvar ? NULL : &v, &pv);
        else hr = IRecordInfo_GetField(rc_ri, rec, name, nullvar ? NULL : &v);
    } __except (EXCEPTION_EXECUTE_HANDLER) { hr = 0xC0000005; }
    printf("rc %s %ls -> %08lx", nocopy ? "getnocopy" : "get", name ? name : L"(null)", hr);
    if (hr == S_OK) rc_field_value(&v, rec, rc_index(name));
    if (nocopy && hr == S_OK) printf(" pv=%ld", pv ? (long)((BYTE *)pv - rec) : -1L);
    if (nocopy && hr == S_OK && (V_VT(&v) & VT_BYREF)) printf(" off=%ld", (long)((BYTE *)V_BYREF(&v) - rec));
    if (nocopy && hr == S_OK && V_VT(&v) == VT_RECORD) printf(" off=%ld", (long)((BYTE *)V_RECORD(&v) - rec));
    printf(" unk=%ld", unk_refs);
    if (!nocopy && hr == S_OK) { HRESULT c = VariantClear(&v); printf(" clear=%08lx unk=%ld", c, unk_refs); }
    printf("\n");
}

static void rc_put(const char *what, BYTE *rec, ULONG flags, const WCHAR *name, VARIANT *v, int nocopy) {
    HRESULT hr;
    BYTE *old = rc_alloc();
    memcpy(old, rec, rc_size);
    __try {
        if (nocopy) hr = IRecordInfo_PutFieldNoCopy(rc_ri, flags, rec, name, v);
        else hr = IRecordInfo_PutField(rc_ri, flags, rec, name, v);
    } __except (EXCEPTION_EXECUTE_HANDLER) { hr = 0xC0000005; }
    printf("rc %s %s %lu %ls -> %08lx", nocopy ? "putnocopy" : "put", what, flags, name ? name : L"(null)", hr);
    if (v) printf(" invt=%u", V_VT(v));
    if (v && V_VT(v) == VT_BSTR && name && rc_fields[rc_index(name)].vt == VT_BSTR) printf(" field=%s", *(BSTR *)(rec + rc_off[rc_index(name)]) == V_BSTR(v) ? "input" : "copy");
    rc_show(rec, old);
    printf(" unk=%ld\n", unk_refs);
}

static IUnknown *po_unk;
static char po_log[1024];
static HRESULT STDMETHODCALLTYPE po_qi(IUnknown *This, REFIID iid, void **out) {
    char b[32];
    sprintf(b, "QI:%08lx,", iid->Data1);
    if (strlen(po_log) < 1000) strcat(po_log, b);
    if (IsEqualIID(iid, &IID_IUnknown)) { *out = This; return S_OK; }
    *out = NULL;
    return E_NOINTERFACE;
}
static ULONG STDMETHODCALLTYPE po_addref(IUnknown *This) { return 2; }
static ULONG STDMETHODCALLTYPE po_release(IUnknown *This) { return 1; }
static void *po_vtbl[] = {(void *)po_qi, (void *)po_addref, (void *)po_release};
static struct { void **vtbl; } po_obj = {po_vtbl};

static void records(void) {
    IRecordInfo *ri2 = NULL, *rcreated = NULL, *rnone = NULL;
    BYTE *src, *dst, *old, *p;
    HRESULT hr;
    UINT i;
    rc_build();
    if (!rc_lib) return;
    rc_from("null", NULL, 1);
    rc_from("outnull", rc_t_rec, 0);
    rc_from("enum", rc_t_enum, 1);
    rc_from("iface", rc_t_iface, 1);
    rc_from("alias", rc_t_alias, 1);
    rc_from("noguid", rc_t_noguid, 1);
    rc_from("inner", rc_t_inner, 1);
    rc_from("ptr", rc_t_ptr, 1);
    rc_from("created", rc_t_created, 1);
    rc_from("rec", rc_t_rec, 1);
    GetRecordInfoFromTypeInfo(rc_t_rec, &rc_ri);
    GetRecordInfoFromTypeInfo(rc_t_rec, &ri2);
    GetRecordInfoFromTypeInfo(rc_t_inner, &rc_ri_inner);
    GetRecordInfoFromTypeInfo(rc_t_ptr, &rc_ri_ptr);
    GetRecordInfoFromTypeInfo(rc_t_created, &rcreated);
    GetRecordInfoFromTypeInfo(rc_t_noguid, &rnone);
    if (!rc_ri) return;
    printf("rc twice same=%d rirefs=%lu tirefs=%lu\n", rc_ri == ri2, refs_of((IUnknown *)rc_ri), refs_of((IUnknown *)rc_t_rec));
    {
        static const IID *iids[] = {&IID_IUnknown, &IID_IRecordInfo, &IID_IDispatch, &IID_ITypeInfo};
        for (i = 0; i < 4; i++) {
            void *q = NULL;
            hr = IRecordInfo_QueryInterface(rc_ri, iids[i], &q);
            printf("rc qi %08lx -> %08lx same=%d\n", iids[i]->Data1, hr, q == (void *)rc_ri);
            if (q) IUnknown_Release((IUnknown *)q);
        }
        printf("rc addref=%lu release=%lu\n", IRecordInfo_AddRef(rc_ri), IRecordInfo_Release(rc_ri));
    }
    {
        GUID g;
        BSTR name = NULL;
        ULONG n = 0;
        ITypeInfo *t = NULL;
        memset(&g, 0, sizeof g);
        hr = IRecordInfo_GetGuid(rc_ri, &g);
        printf("rc getguid -> %08lx ", hr);
        put_guid(&g);
        GUARDED(hr, IRecordInfo_GetGuid(rc_ri, NULL));
        printf(" null=%08lx\n", hr);
        hr = IRecordInfo_GetName(rc_ri, &name);
        printf("rc getname -> %08lx ", hr);
        put_bstr(name);
        SysFreeString(name);
        GUARDED(hr, IRecordInfo_GetName(rc_ri, NULL));
        printf(" null=%08lx\n", hr);
        hr = IRecordInfo_GetSize(rc_ri, &n);
        printf("rc getsize -> %08lx %lu", hr, n);
        GUARDED(hr, IRecordInfo_GetSize(rc_ri, NULL));
        printf(" null=%08lx\n", hr);
        hr = IRecordInfo_GetTypeInfo(rc_ri, &t);
        printf("rc gettypeinfo -> %08lx same=%d tirefs=%lu", hr, t == rc_t_rec, refs_of((IUnknown *)rc_t_rec));
        if (t) ITypeInfo_Release(t);
        GUARDED(hr, IRecordInfo_GetTypeInfo(rc_ri, NULL));
        printf(" null=%08lx\n", hr);
        if (rnone) {
            memset(&g, 0x55, sizeof g);
            hr = IRecordInfo_GetGuid(rnone, &g);
            printf("rc noguid getguid -> %08lx ", hr);
            put_guid(&g);
            name = NULL;
            hr = IRecordInfo_GetName(rnone, &name);
            printf(" getname -> %08lx ", hr);
            put_bstr(name);
            SysFreeString(name);
            n = 0;
            hr = IRecordInfo_GetSize(rnone, &n);
            printf(" getsize -> %08lx %lu\n", hr, n);
        }
    }
    {
        BSTR names[100];
        ULONG n, j;
        static const ULONG asks[] = {0, 3, 15, 100};
        n = 77;
        hr = IRecordInfo_GetFieldNames(rc_ri, &n, NULL);
        printf("rc fieldnames null -> %08lx n=%lu\n", hr, n);
        for (i = 0; i < 4; i++) {
            memset(names, 0, sizeof names);
            n = asks[i];
            hr = IRecordInfo_GetFieldNames(rc_ri, &n, names);
            printf("rc fieldnames %lu -> %08lx n=%lu", asks[i], hr, n);
            for (j = 0; j < 100; j++) if (names[j]) { printf(" %lu:", j); put_bstr(names[j]); SysFreeString(names[j]); }
            printf("\n");
        }
        GUARDED(hr, IRecordInfo_GetFieldNames(rc_ri, NULL, names));
        printf("rc fieldnames nullcount -> %08lx\n", hr);
    }
    /* RecordInit, RecordCopy, RecordClear */
    src = rc_alloc();
    dst = rc_alloc();
    old = rc_alloc();
    memset(dst, 0xCC, rc_size);
    hr = IRecordInfo_RecordInit(rc_ri, dst);
    printf("rc init -> %08lx", hr);
    rc_hex(dst, rc_size);
    printf("\n");
    GUARDED(hr, IRecordInfo_RecordInit(rc_ri, NULL));
    printf("rc init null -> %08lx\n", hr);
    rc_fill(src);
    printf("rc filled unk=%ld", unk_refs);
    rc_show(src, NULL);
    printf("\n");
    memset(dst, 0, rc_size);
    hr = IRecordInfo_RecordCopy(rc_ri, src, dst);
    printf("rc copy -> %08lx unk=%ld", hr, unk_refs);
    rc_show(dst, src);
    printf("\n");
    memcpy(old, dst, rc_size);
    hr = IRecordInfo_RecordCopy(rc_ri, src, dst);
    printf("rc copy again -> %08lx unk=%ld", hr, unk_refs);
    rc_show(dst, old);
    printf("\n");
    /* (RecordCopy clears the destination first: one of 0xCC bytes crashes
     * it, run 51330809049) */
    memset(old, 0, rc_size);
    GUARDED(hr, IRecordInfo_RecordCopy(rc_ri, NULL, dst));
    printf("rc copy nullsrc -> %08lx", hr);
    GUARDED(hr, IRecordInfo_RecordCopy(rc_ri, src, NULL));
    printf(" nulldst -> %08lx\n", hr);
    hr = IRecordInfo_RecordClear(rc_ri, dst);
    printf("rc clear -> %08lx unk=%ld", hr, unk_refs);
    rc_show(dst, NULL);
    printf("\n");
    hr = IRecordInfo_RecordClear(rc_ri, old);
    printf("rc clear again -> %08lx unk=%ld", hr, unk_refs);
    GUARDED(hr, IRecordInfo_RecordClear(rc_ri, NULL));
    printf(" null -> %08lx\n", hr);
    /* RecordCreate, RecordCreateCopy, RecordDestroy */
    {
        IMalloc *m = NULL;
        CoGetMalloc(1, &m);
        p = (BYTE *)IRecordInfo_RecordCreate(rc_ri);
        printf("rc create -> %s taskmem=%d", p ? "set" : "null", p && m ? IMalloc_DidAlloc(m, p) : -2);
        if (p) rc_hex(p, rc_size);
        printf("\n");
        printf("rc destroy -> %08lx\n", IRecordInfo_RecordDestroy(rc_ri, p));
        p = NULL;
        hr = IRecordInfo_RecordCreateCopy(rc_ri, src, (PVOID *)&p);
        printf("rc createcopy -> %08lx unk=%ld taskmem=%d", hr, unk_refs, p && m ? IMalloc_DidAlloc(m, p) : -2);
        rc_show(p, src);
        printf("\n");
        printf("rc destroy copy -> %08lx unk=%ld\n", IRecordInfo_RecordDestroy(rc_ri, p), unk_refs);
        p = (BYTE *)1;
        GUARDED(hr, IRecordInfo_RecordCreateCopy(rc_ri, NULL, (PVOID *)&p));
        printf("rc createcopy nullsrc -> %08lx out=%s", hr, p == NULL ? "null" : p == (BYTE *)1 ? "kept" : "set");
        GUARDED(hr, IRecordInfo_RecordCreateCopy(rc_ri, src, NULL));
        printf(" nullout -> %08lx", hr);
        GUARDED(hr, IRecordInfo_RecordDestroy(rc_ri, NULL));
        printf(" destroy null -> %08lx\n", hr);
        if (m) IMalloc_Release(m);
    }
    /* GetField, GetFieldNoCopy */
    for (i = 0; i < RC_N; i++) rc_get(src, rc_fields[i].name, 0, 0);
    for (i = 0; i < RC_N; i++) rc_get(src, rc_fields[i].name, 1, 0);
    rc_get(src, L"L", 0, 0);
    rc_get(src, L"IN", 1, 0);
    rc_get(src, L"nope", 0, 0);
    rc_get(src, L"nope", 1, 0);
    rc_get(src, NULL, 0, 0);
    rc_get(src, L"l", 0, 1);
    rc_get(src, L"l", 1, 1);
    rc_get(NULL, L"l", 0, 0);
    rc_get(NULL, L"l", 1, 0);
    {
        VARIANT v;
        VariantInit(&v);
        V_VT(&v) = VT_UNKNOWN;
        V_UNKNOWN(&v) = FAKE_UNK;
        InterlockedIncrement(&unk_refs);
        hr = IRecordInfo_GetField(rc_ri, src, L"l", &v);
        printf("rc get into held -> %08lx vt=%u unk=%ld\n", hr, V_VT(&v), unk_refs);
        VariantClear(&v);
    }
    /* PutField, PutFieldNoCopy */
    {
        VARIANT v;
        BYTE inner[64];
        VariantInit(&v);
        V_VT(&v) = VT_I4; V_I4(&v) = 7;
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"l", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUTREF, L"l", &v, 0);
        rc_put("i4", src, 0, L"l", &v, 0);
        rc_put("i4", src, 3, L"l", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"L", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"nope", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, NULL, &v, 0);
        rc_put("null", src, INVOKE_PROPERTYPUT, L"l", NULL, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"v", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"e", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"c", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"d", &v, 0);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"b", &v, 0);
        V_I4(&v) = 300;
        rc_put("i4big", src, INVOKE_PROPERTYPUT, L"c", &v, 0);
        V_VT(&v) = VT_R8; V_R8(&v) = 2.5;
        rc_put("r8", src, INVOKE_PROPERTYPUT, L"l", &v, 0);
        V_VT(&v) = VT_BSTR; V_BSTR(&v) = SysAllocString(L"12");
        rc_put("bstr", src, INVOKE_PROPERTYPUT, L"l", &v, 0);
        rc_put("bstr", src, INVOKE_PROPERTYPUT, L"b", &v, 0);
        rc_put("bstr", src, INVOKE_PROPERTYPUT, L"v", &v, 0);
        rc_put("bstr", src, INVOKE_PROPERTYPUT, L"u", &v, 0);
        VariantClear(&v);
        V_VT(&v) = VT_BSTR; V_BSTR(&v) = SysAllocString(L"xy");
        rc_put("bstr", src, INVOKE_PROPERTYPUT, L"b", &v, 1);
        VariantInit(&v);
        V_VT(&v) = VT_BSTR; V_BSTR(&v) = SysAllocString(L"vv");
        rc_put("bstr", src, INVOKE_PROPERTYPUT, L"v", &v, 1);
        VariantInit(&v);
        V_VT(&v) = VT_UNKNOWN; V_UNKNOWN(&v) = FAKE_UNK;
        rc_put("unk", src, INVOKE_PROPERTYPUT, L"u", &v, 0);
        rc_put("unk", src, INVOKE_PROPERTYPUTREF, L"u", &v, 0);
        rc_put("unk", src, INVOKE_PROPERTYPUT, L"u", &v, 1);
        rc_put("unk", src, INVOKE_PROPERTYPUT, L"v", &v, 0);
        V_VT(&v) = VT_I4 | VT_BYREF; V_I4REF(&v) = (LONG *)&unk_refs;
        rc_put("i4ref", src, INVOKE_PROPERTYPUT, L"l", &v, 0);
        V_VT(&v) = VT_I4; V_I4(&v) = 8;
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"l", &v, 1);
        rc_put("i4", src, INVOKE_PROPERTYPUT, L"b", &v, 1);
        V_VT(&v) = VT_NULL;
        rc_put("null", src, INVOKE_PROPERTYPUT, L"l", &v, 0);
        V_VT(&v) = VT_EMPTY;
        rc_put("empty", src, INVOKE_PROPERTYPUT, L"b", &v, 0);
        memset(inner, 0, sizeof inner);
        *(LONG *)(inner + rc_in_off[0]) = 41;
        *(BSTR *)(inner + rc_in_off[1]) = SysAllocString(L"pi");
        V_VT(&v) = VT_RECORD; V_RECORD(&v) = inner; V_RECORDINFO(&v) = rc_ri_inner;
        rc_put("record", src, INVOKE_PROPERTYPUT, L"in", &v, 0);
        printf("rc put record inner s=%s\n", *(BSTR *)(src + rc_off[6] + rc_in_off[1]) == *(BSTR *)(inner + rc_in_off[1]) ? "input" : "copy");
        V_RECORDINFO(&v) = rc_ri;
        rc_put("record-wrong", src, INVOKE_PROPERTYPUT, L"in", &v, 0);
        V_VT(&v) = VT_ARRAY | VT_I4; V_ARRAY(&v) = SafeArrayCreateVector(VT_I4, 0, 2);
        ((LONG *)V_ARRAY(&v)->pvData)[0] = 66;
        rc_put("array", src, INVOKE_PROPERTYPUT, L"sa", &v, 0);
        printf("rc put array field=%s\n", *(SAFEARRAY **)(src + rc_off[7]) == V_ARRAY(&v) ? "input" : "copy");
        V_VT(&v) = VT_ARRAY | VT_BSTR;
        rc_put("array-bstr", src, INVOKE_PROPERTYPUT, L"sa", &v, 0);
    }
    /* IsMatchingType */
    printf("rc matching same=%d twice=%d inner=%d created=%d noguid=%d", IRecordInfo_IsMatchingType(rc_ri, rc_ri), IRecordInfo_IsMatchingType(rc_ri, ri2),
           IRecordInfo_IsMatchingType(rc_ri, rc_ri_inner), rcreated ? IRecordInfo_IsMatchingType(rc_ri, rcreated) : -1,
           rnone ? IRecordInfo_IsMatchingType(rc_ri, rnone) : -1);
    rec_log[0] = 0;
    printf(" fake=%d", IRecordInfo_IsMatchingType(rc_ri, FAKE_REC));
    show_log();
    {
        BOOL b;
        __try { b = IRecordInfo_IsMatchingType(rc_ri, NULL); printf(" null=%d\n", b); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" null=crash\n"); }
    }
    /* GetRecordInfoFromGuids */
    {
        SYSKIND sys = sizeof(void *) == 8 ? SYS_WIN64 : SYS_WIN32;
        IRecordInfo *g = NULL;
        ITypeInfo *t = NULL;
        static const GUID unknown = {0x16359999, 0, 0, {0, 0, 0, 0, 0, 0, 0, 0}};
        hr = RegisterTypeLibForUser(rc_lib, rc_path, NULL);
        printf("rc register -> %08lx\n", hr);
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, &rc_g_rec, &g);
        printf("rc guids -> %08lx same=%d match=%d", hr, g == rc_ri, g ? IRecordInfo_IsMatchingType(g, rc_ri) : -1);
        if (g) { IRecordInfo_GetTypeInfo(g, &t); printf(" tisame=%d", t == rc_t_rec); if (t) ITypeInfo_Release(t); IRecordInfo_Release(g); g = NULL; }
        printf("\n");
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 0, 0x409, &rc_g_rec, &g); printf("rc guids 0409 -> %08lx\n", hr); if (g) { IRecordInfo_Release(g); g = NULL; }
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 5, 0, &rc_g_rec, &g); printf("rc guids 1.5 -> %08lx\n", hr); if (g) { IRecordInfo_Release(g); g = NULL; }
        hr = GetRecordInfoFromGuids(&rc_libid, 2, 0, 0, &rc_g_rec, &g); printf("rc guids 2.0 -> %08lx\n", hr); if (g) { IRecordInfo_Release(g); g = NULL; }
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, &unknown, &g); printf("rc guids unknown -> %08lx\n", hr); if (g) { IRecordInfo_Release(g); g = NULL; }
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, &rc_g_enum, &g); printf("rc guids enum -> %08lx\n", hr); if (g) { IRecordInfo_Release(g); g = NULL; }
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, &rc_g_alias, &g); printf("rc guids alias -> %08lx\n", hr); if (g) { IRecordInfo_Release(g); g = NULL; }
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, &rc_g_inner, &g); printf("rc guids inner -> %08lx match=%d\n", hr, g ? IRecordInfo_IsMatchingType(g, rc_ri_inner) : -1); if (g) { IRecordInfo_Release(g); g = NULL; }
        GUARDED(hr, GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, NULL, &g)); printf("rc guids nullguid -> %08lx\n", hr);
        GUARDED(hr, GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, &rc_g_rec, NULL)); printf("rc guids nullout -> %08lx\n", hr);
        GUARDED(hr, GetRecordInfoFromGuids(NULL, 1, 0, 0, &rc_g_rec, &g)); printf("rc guids nulllib -> %08lx\n", hr);
        printf("rc unregister -> %08lx\n", UnRegisterTypeLibForUser(&rc_libid, 1, 0, 0, sys));
        hr = GetRecordInfoFromGuids(&rc_libid, 1, 0, 0, &rc_g_rec, &g); printf("rc guids after -> %08lx\n", hr); if (g) { IRecordInfo_Release(g); g = NULL; }
        (void)rc_g_none;
    }
    /* VARIANTs and SAFEARRAYs of the record */
    {
        VARIANT a, b;
        SAFEARRAY *s;
        LONG ix = 0;
        ULONG before = refs_of((IUnknown *)rc_ri);
        rc_fill(src);
        VariantInit(&a); VariantInit(&b);
        V_VT(&a) = VT_RECORD; V_RECORD(&a) = src; V_RECORDINFO(&a) = rc_ri;
        hr = VariantCopy(&b, &a);
        printf("rc variantcopy -> %08lx rec=%s info=%s rirefs=%lu:%lu unk=%ld", hr, V_RECORD(&b) == src ? "same" : V_RECORD(&b) ? "new" : "0",
               V_RECORDINFO(&b) == rc_ri ? "same" : "other", before, refs_of((IUnknown *)rc_ri), unk_refs);
        rc_show((BYTE *)V_RECORD(&b), src);
        printf("\n");
        hr = VariantClear(&b);
        printf("rc variantclear -> %08lx rirefs=%lu unk=%ld\n", hr, refs_of((IUnknown *)rc_ri), unk_refs);
        s = SafeArrayCreateVectorEx(VT_RECORD, 0, 2, rc_ri);
        printf("rc vector -> %s cb=%lu feat=%04x rirefs=%lu", s ? "set" : "null", s ? s->cbElements : 0, s ? s->fFeatures : 0, refs_of((IUnknown *)rc_ri));
        if (s) rc_hex((BYTE *)s->pvData, rc_size);
        printf("\n");
        if (s) {
            hr = SafeArrayPutElement(s, &ix, src);
            printf("rc vector put -> %08lx unk=%ld", hr, unk_refs);
            rc_show((BYTE *)s->pvData, src);
            printf("\n");
            memset(dst, 0, rc_size);
            hr = SafeArrayGetElement(s, &ix, dst);
            printf("rc vector get -> %08lx unk=%ld", hr, unk_refs);
            rc_show(dst, (BYTE *)s->pvData);
            printf("\n");
            IRecordInfo_RecordClear(rc_ri, dst);
            hr = SafeArrayDestroy(s);
            printf("rc vector destroy -> %08lx rirefs=%lu unk=%ld\n", hr, refs_of((IUnknown *)rc_ri), unk_refs);
        }
        IRecordInfo_RecordClear(rc_ri, src);
        printf("rc cleared unk=%ld\n", unk_refs);
    }
    /* PtrRec: a pointer field */
    if (rc_ri_ptr) {
        BYTE pr[32], pc[32];
        LONG target = 3;
        memset(pr, 0xCC, sizeof pr);
        GUARDED(hr, IRecordInfo_RecordInit(rc_ri_ptr, pr));
        printf("rc ptr init -> %08lx", hr);
        rc_hex(pr, rc_ptr_size);
        *(LONG **)(pr + rc_ptr_off[0]) = &target;
        *(LONG *)(pr + rc_ptr_off[1]) = 4;
        memset(pc, 0, sizeof pc);
        GUARDED(hr, IRecordInfo_RecordCopy(rc_ri_ptr, pr, pc));
        printf(" copy -> %08lx p=%s x=%ld", hr, *(LONG **)(pc + rc_ptr_off[0]) == &target ? "same" : *(void **)(pc + rc_ptr_off[0]) ? "new" : "0", *(LONG *)(pc + rc_ptr_off[1]));
        GUARDED(hr, IRecordInfo_RecordClear(rc_ri_ptr, pr));
        printf(" clear -> %08lx p=%s x=%ld\n", hr, *(LONG **)(pr + rc_ptr_off[0]) == &target ? "same" : *(void **)(pr + rc_ptr_off[0]) ? "new" : "0", *(LONG *)(pr + rc_ptr_off[1]));
        {
            VARIANT v;
            void *pv = NULL;
            VariantInit(&v);
            GUARDED(hr, IRecordInfo_GetField(rc_ri_ptr, pc, L"p", &v));
            printf("rc ptr get -> %08lx vt=%u", hr, V_VT(&v));
            VariantInit(&v);
            GUARDED(hr, IRecordInfo_GetFieldNoCopy(rc_ri_ptr, pc, L"p", &v, &pv));
            printf(" nocopy -> %08lx vt=%u pv=%ld\n", hr, V_VT(&v), pv ? (long)((BYTE *)pv - pc) : -1L);
        }
    }
    printf("rc release ri=%lu ri2=%lu tirefs=%lu\n", IRecordInfo_Release(ri2), IRecordInfo_Release(rc_ri), refs_of((IUnknown *)rc_t_rec));
    DeleteFileW(rc_path);
}

/* ---- round ms1636: the other exports of #1636. Each line starts "ms" or,
 * for the name hashes, "hs" (LHashValOfNameSysA of bytes: syskind, LCID,
 * string, hash) and "hw" (LHashValOfNameSys of UTF-16, with the hash
 * of its ANSI form in the locale's code page). ----------------------- */

static void hs_text(const unsigned char *s) {
    putchar('"');
    for (; *s; s++) {
        if (*s >= 0x20 && *s < 0x7f && *s != '"' && *s != '\\') putchar(*s);
        else printf("\\x%02X", *s);
    }
    putchar('"');
}

static void hs_one(SYSKIND sys, LCID lcid, const char *s) {
    ULONG h;
    printf("hs str %d %04lx ", sys, lcid);
    if (s) hs_text((const unsigned char *)s); else printf("NULL");
    __try { h = LHashValOfNameSysA(sys, lcid, s); printf(" -> %08lx\n", h); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); }
}

/* Every byte alone ("single"), after "a" ("after-a") and before it
 * ("before-a"): 255 hashes on one line. */
static void hs_table(const char *what, SYSKIND sys, LCID lcid) {
    int c;
    printf("hs %s %d %04lx", what, sys, lcid);
    for (c = 1; c < 256; c++) {
        char s[4] = {0};
        if (!strcmp(what, "single")) s[0] = (char)c;
        else if (!strcmp(what, "after-a")) { s[0] = 'a'; s[1] = (char)c; }
        else { s[0] = (char)c; s[1] = 'a'; }
        printf(" %lx", LHashValOfNameSysA(sys, lcid, s));
    }
    printf("\n");
}

static const char *hs_strings[] = {
    "", "a", "A", "z", "Z", "ab", "ba", "AB", "abc", "Hello", "HELLO", "hello", "IUnknown", "QueryInterface", "_NewEnum", "x1", "1x",
    "abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "0123456789", "a_b_c", "\xE9t\xE9", "\xC9T\xC9", "\xC4\xD6\xDC\xE4\xF6\xFC\xDF",
    "\x80\x9F", "\xFF\xFE", "\x8A\x9A", "\xE0\xE1\xE2\xC0\xC1\xC2",
    "The quick brown fox jumps over the lazy dog and keeps running far away from here, 0123456789 times",
    "aexa", "aexb", "aexz",
};

static void hs_lengths(SYSKIND sys, LCID lcid) {
    char s[64];
    int n;
    printf("hs zs %d %04lx", sys, lcid);
    for (n = 1; n <= 40; n++) {
        memset(s, 'z', n);
        s[n] = 0;
        printf(" %lx", LHashValOfNameSysA(sys, lcid, s));
    }
    printf("\n");
}

static void hw_one(SYSKIND sys, LCID lcid, const WCHAR *w) {
    char a[64], cps[16];
    UINT cp = CP_ACP, i;
    ULONG h, ha;
    if (GetLocaleInfoA(lcid, LOCALE_IDEFAULTANSICODEPAGE, cps, sizeof cps)) cp = atoi(cps);
    memset(a, 0, sizeof a);
    WideCharToMultiByte(cp, 0, w, -1, a, sizeof a - 1, NULL, NULL);
    printf("hw %d %04lx cp=%u ", sys, lcid, cp);
    put_wide(w, (UINT)wcslen(w));
    __try { h = LHashValOfNameSys(sys, lcid, w); printf(" -> %08lx", h); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash"); }
    ha = LHashValOfNameSysA(sys, lcid, a);
    printf(" ansi=");
    for (i = 0; a[i]; i++) printf("%02x", (unsigned char)a[i]);
    printf(" A=%08lx\n", ha);
}

static void hashes(void) {
    static const LCID lcids[] = {0x409, 0x407, 0x40C, 0x410, 0x41D, 0x406, 0x413, 0x416, 0x40B, 0x809, 0xC0A, 0x419, 0x422, 0x408, 0x411, 0x804, 0x404,
                                 0x412, 0x40D, 0x401, 0x41F, 0x405, 0x415, 0x40E, 0x41E, 0x42A, 0x0, 0x400, 0x800, 0x7F, 0x1, 0x10409, 0x40411};
    static const WCHAR *wides[] = {L"abc", L"Hello", L"\x00E9t\x00E9", L"\x0436\x0443\x043A", L"\x4E00\x4E8C", L"\x20AC", L"\x0101", L"\x03B1\x03B2", L"\xFF21", L"\x00DF", L"\x3042"};
    UINT i, j;
    SYSKIND s;
    for (i = 0; i < sizeof lcids / sizeof *lcids; i++) {
        hs_table("single", SYS_WIN32, lcids[i]);
        for (j = 0; j < sizeof hs_strings / sizeof *hs_strings; j++) hs_one(SYS_WIN32, lcids[i], hs_strings[j]);
        hs_lengths(SYS_WIN32, lcids[i]);
        for (j = 0; j < sizeof wides / sizeof *wides; j++) hw_one(SYS_WIN32, lcids[i], wides[j]);
    }
    hs_table("after-a", SYS_WIN32, 0x409);
    hs_table("before-a", SYS_WIN32, 0x409);
    hs_table("after-a", SYS_WIN32, 0x419);
    hs_table("after-a", SYS_WIN32, 0x411);
    for (s = SYS_WIN16; s <= 5; s = (SYSKIND)(s + 1)) {
        if (s == SYS_WIN32) continue;
        hs_table("single", s, 0x409);
        hs_table("single", s, 0x419);
        hs_table("single", s, 0x411);
        for (j = 0; j < sizeof hs_strings / sizeof *hs_strings; j++) hs_one(s, 0x409, hs_strings[j]);
        hs_lengths(s, 0x409);
        hw_one(s, 0x409, L"\x00E9t\x00E9");
    }
    hs_one(SYS_WIN32, 0x409, NULL);
    printf("hw null");
    __try { printf(" -> %08lx\n", LHashValOfNameSys(SYS_WIN32, 0x409, NULL)); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" -> crash\n"); }
}

typedef void(WINAPI *void_fn)(void);
typedef HRESULT(WINAPI *addref_fn)(SAFEARRAY *, PVOID *);
typedef ULONG(WINAPI *reldata_fn)(PVOID);
typedef void(WINAPI *reldesc_fn)(SAFEARRAY *);
typedef HRESULT(WINAPI *bstradd_fn)(BSTR);
typedef void(WINAPI *bstrrel_fn)(BSTR);

static int readable(volatile BYTE *p) {
    __try { BYTE b = *p; (void)b; return 1; } __except (EXCEPTION_EXECUTE_HANDLER) { return 0; }
}

static void ms_hidden(const char *what, SAFEARRAY *sa) {
    int i;
    printf(" %s=", what);
    __try { for (i = 0; i < 16; i++) printf("%02x", ((BYTE *)sa)[i - 16]); printf(" feat=%04x locks=%lu", sa->fFeatures, sa->cLocks); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("crash"); }
}

static void ms_arrays(void) {
    HMODULE m = GetModuleHandleA("oleaut32.dll");
    addref_fn addref = (addref_fn)GetProcAddress(m, "SafeArrayAddRef");
    reldata_fn reldata = (reldata_fn)GetProcAddress(m, "SafeArrayReleaseData");
    reldesc_fn reldesc = (reldesc_fn)GetProcAddress(m, "SafeArrayReleaseDescriptor");
    SAFEARRAY *sa;
    PVOID pv = NULL, pv2 = NULL;
    HRESULT hr;
    BYTE *data;
    const ULONG big = 4 * 1024 * 1024;
    printf("ms safearray exports addref=%d reldata=%d reldesc=%d\n", addref != NULL, reldata != NULL, reldesc != NULL);
    if (!addref || !reldata || !reldesc) return;
    /* S1: a vector: AddRef twice, ReleaseData twice, ReleaseDescriptor, Destroy */
    sa = SafeArrayCreateVector(VT_I4, 0, 4);
    ((LONG *)sa->pvData)[0] = 7;
    printf("ms s1");
    ms_hidden("before", sa);
    hr = addref(sa, &pv);
    printf(" addref=%08lx pv=%s", hr, pv == sa->pvData ? "data" : pv ? "other" : "0");
    ms_hidden("after", sa);
    hr = addref(sa, &pv2);
    printf(" addref2=%08lx", hr);
    ms_hidden("after2", sa);
    printf(" reldata=%lu", reldata(pv));
    ms_hidden("r1", sa);
    printf(" reldata=%lu", reldata(pv2));
    ms_hidden("r2", sa);
    reldesc(sa);
    ms_hidden("d1", sa);
    printf(" destroy=%08lx\n", SafeArrayDestroy(sa));
    /* S2: AddRef, Destroy, then the Release functions; a big array tells
     * whether its data is still there (it is decommitted when freed) */
    sa = SafeArrayCreateVector(VT_UI1, 0, big);
    data = (BYTE *)sa->pvData;
    data[0] = 5;
    pv = NULL;
    hr = addref(sa, &pv);
    printf("ms s2 addref=%08lx", hr);
    hr = SafeArrayDestroy(sa);
    printf(" destroy=%08lx readable=%d", hr, readable(data));
    if (readable(data)) printf(" value=%u", data[0]);
    ms_hidden("desc", sa);
    printf(" reldata=%lu readable=%d", reldata(pv), readable(data));
    ms_hidden("desc", sa);
    reldesc(sa);
    printf(" after reldesc readable=%d\n", readable(data));
    /* S3: AddRef, ReleaseData, Destroy */
    sa = SafeArrayCreateVector(VT_UI1, 0, big);
    data = (BYTE *)sa->pvData;
    pv = NULL;
    hr = addref(sa, &pv);
    printf("ms s3 addref=%08lx reldata=%lu readable=%d", hr, reldata(pv), readable(data));
    reldesc(sa);
    printf(" reldesc readable=%d", readable(data));
    hr = SafeArrayDestroy(sa);
    printf(" destroy=%08lx readable=%d\n", hr, readable(data));
    /* S4: AddRef, DestroyData, DestroyDescriptor, ReleaseData, ReleaseDescriptor */
    sa = SafeArrayCreateVector(VT_UI1, 0, big);
    data = (BYTE *)sa->pvData;
    pv = NULL;
    hr = addref(sa, &pv);
    printf("ms s4 addref=%08lx", hr);
    hr = SafeArrayDestroyData(sa);
    printf(" destroydata=%08lx readable=%d", hr, readable(data));
    ms_hidden("desc", sa);
    hr = SafeArrayDestroyDescriptor(sa);
    printf(" destroydesc=%08lx", hr);
    ms_hidden("desc", sa);
    printf(" reldata=%lu readable=%d", reldata(pv), readable(data));
    reldesc(sa);
    printf(" reldesc\n");
    /* S5: a locked array; a static one; NULL */
    sa = SafeArrayCreateVector(VT_I4, 0, 2);
    SafeArrayLock(sa);
    pv = NULL;
    hr = addref(sa, &pv);
    printf("ms s5 locked addref=%08lx pv=%s", hr, pv ? "set" : "0");
    hr = SafeArrayDestroy(sa);
    printf(" destroy=%08lx", hr);
    if (pv) printf(" reldata=%lu", reldata(pv));
    ms_hidden("desc", sa);
    SafeArrayUnlock(sa);
    if (pv) reldesc(sa);
    printf(" destroy=%08lx\n", SafeArrayDestroy(sa));
    {
        SAFEARRAY *st = NULL;
        LONG buf[4];
        SafeArrayAllocDescriptor(1, &st);
        st->cbElements = 4;
        st->rgsabound[0].cElements = 4;
        st->pvData = buf;
        st->fFeatures = FADF_STATIC;
        pv = NULL;
        GUARDED(hr, addref(st, &pv));
        printf("ms s6 static addref=%08lx pv=%s", hr, pv == buf ? "data" : pv ? "other" : "0");
        st->fFeatures = FADF_AUTO;
        pv = NULL;
        GUARDED(hr, addref(st, &pv));
        printf(" auto=%08lx pv=%s", hr, pv == buf ? "data" : pv ? "other" : "0");
        st->fFeatures = FADF_EMBEDDED;
        pv = NULL;
        GUARDED(hr, addref(st, &pv));
        printf(" embedded=%08lx pv=%s", hr, pv == buf ? "data" : pv ? "other" : "0");
        st->fFeatures = FADF_FIXEDSIZE;
        pv = NULL;
        GUARDED(hr, addref(st, &pv));
        printf(" fixed=%08lx pv=%s", hr, pv == buf ? "data" : pv ? "other" : "0");
        ms_hidden("desc", st);
        printf("\n");
    }
    pv = (PVOID)1;
    GUARDED(hr, addref(NULL, &pv));
    printf("ms s7 null addref=%08lx pv=%s", hr, pv == (PVOID)1 ? "kept" : pv ? "set" : "0");
    sa = SafeArrayCreateVector(VT_I4, 0, 2);
    GUARDED(hr, addref(sa, NULL));
    printf(" nullout=%08lx", hr);
    ms_hidden("desc", sa);
    {
        SAFEARRAY *e = NULL;
        SafeArrayAllocDescriptor(1, &e);
        pv = (PVOID)1;
        GUARDED(hr, addref(e, &pv));
        printf(" nodata addref=%08lx pv=%s", hr, pv == (PVOID)1 ? "kept" : pv ? "set" : "0");
    }
    __try { printf(" reldata(null)=%lu", reldata(NULL)); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" reldata(null)=crash"); }
    __try { reldesc(NULL); printf(" reldesc(null)=ok\n"); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" reldesc(null)=crash\n"); }
    /* S8: an array of BSTRs: AddRef, Destroy, ReleaseData, is the string freed? */
    {
        BSTR b;
        LONG ix = 0;
        sa = SafeArrayCreateVector(VT_BSTR, 0, 1);
        b = SysAllocStringLen(NULL, big);
        b[0] = L'q';
        SafeArrayPutElement(sa, &ix, b);
        SysFreeString(b);
        b = ((BSTR *)sa->pvData)[0];
        pv = NULL;
        hr = addref(sa, &pv);
        printf("ms s8 bstrs addref=%08lx", hr);
        hr = SafeArrayDestroy(sa);
        printf(" destroy=%08lx str=%d", hr, readable((BYTE *)b));
        printf(" reldata=%lu str=%d", reldata(pv), readable((BYTE *)b));
        reldesc(sa);
        printf("\n");
    }
}

static void ms_bstr_bytes(const char *what, BSTR b) {
    int i;
    printf(" %s=", what);
    __try { for (i = -8; i < 0; i++) printf("%02x", ((BYTE *)b)[i]); } __except (EXCEPTION_EXECUTE_HANDLER) { printf("crash"); }
}

static void ms_bstrs(void) {
    HMODULE m = GetModuleHandleA("oleaut32.dll");
    bstradd_fn add = (bstradd_fn)GetProcAddress(m, "SysAddRefString");
    bstrrel_fn rel = (bstrrel_fn)GetProcAddress(m, "SysReleaseString");
    const UINT big = 2 * 1024 * 1024;
    BSTR b;
    HRESULT hr;
    printf("ms bstr exports addref=%d release=%d\n", add != NULL, rel != NULL);
    if (!add || !rel) return;
    b = SysAllocString(L"hello");
    printf("ms b1");
    ms_bstr_bytes("before", b);
    hr = add(b);
    printf(" addref=%08lx", hr);
    ms_bstr_bytes("after", b);
    hr = add(b);
    printf(" addref2=%08lx", hr);
    ms_bstr_bytes("after2", b);
    rel(b);
    ms_bstr_bytes("rel", b);
    printf(" len=%u", SysStringLen(b));
    rel(b);
    ms_bstr_bytes("rel2", b);
    SysFreeString(b);
    printf("\n");
    b = SysAllocStringLen(NULL, big);
    b[0] = L'x';
    hr = add(b);
    printf("ms b2 addref=%08lx", hr);
    SysFreeString(b);
    printf(" free readable=%d", readable((BYTE *)b));
    if (readable((BYTE *)b)) printf(" len=%u c=%04x", SysStringLen(b), b[0]);
    rel(b);
    printf(" release readable=%d\n", readable((BYTE *)b));
    b = SysAllocStringLen(NULL, big);
    hr = add(b);
    printf("ms b3 addref=%08lx", hr);
    rel(b);
    printf(" release readable=%d", readable((BYTE *)b));
    SysFreeString(b);
    printf(" free readable=%d\n", readable((BYTE *)b));
    b = SysAllocStringLen(NULL, big);
    rel(b);
    printf("ms b4 release-only readable=%d", readable((BYTE *)b));
    if (readable((BYTE *)b)) SysFreeString(b);
    b = SysAllocStringLen(NULL, big);
    add(b);
    add(b);
    SysFreeString(b);
    printf(" twice free=%d", readable((BYTE *)b));
    rel(b);
    printf(" rel=%d", readable((BYTE *)b));
    rel(b);
    printf(" rel=%d\n", readable((BYTE *)b));
    GUARDED(hr, add(NULL));
    printf("ms b5 addref(null)=%08lx", hr);
    __try { rel(NULL); printf(" release(null)=ok"); } __except (EXCEPTION_EXECUTE_HANDLER) { printf(" release(null)=crash"); }
    b = SysAllocStringLen(NULL, 0);
    hr = add(b);
    printf(" empty addref=%08lx", hr);
    ms_bstr_bytes("bytes", b);
    rel(b);
    SysFreeString(b);
    printf("\n");
}

/* OleCreatePropertyFrame(Indirect): a watchdog cancels any window the
 * call shows, after noting its class, title, size and children. */
static volatile LONG pf_stop, pf_seen_any;
static char pf_seen[2048];
static void pf_add(const char *s) { if (strlen(pf_seen) + strlen(s) < 2000) strcat(pf_seen, s); }
static BOOL CALLBACK pf_child(HWND h, LPARAM l) {
    char cls[64], txt[64], b[200];
    RECT r;
    GetClassNameA(h, cls, sizeof cls);
    GetWindowTextA(h, txt, sizeof txt);
    GetWindowRect(h, &r);
    sprintf(b, "[%s:\"%s\":%ld,%ld:%lx]", cls, txt, r.right - r.left, r.bottom - r.top, (long)GetDlgCtrlID(h));
    pf_add(b);
    return TRUE;
}
static BOOL CALLBACK pf_top(HWND h, LPARAM l) {
    DWORD pid = 0;
    GetWindowThreadProcessId(h, &pid);
    if (pid == GetCurrentProcessId() && IsWindowVisible(h)) {
        if (!pf_seen_any) {
            char cls[64], txt[128], b[300];
            RECT r;
            GetClassNameA(h, cls, sizeof cls);
            GetWindowTextA(h, txt, sizeof txt);
            GetWindowRect(h, &r);
            sprintf(b, "%s:\"%s\":%ld,%ld:style=%08lx:ex=%08lx:", cls, txt, r.right - r.left, r.bottom - r.top, (long)GetWindowLongA(h, GWL_STYLE), (long)GetWindowLongA(h, GWL_EXSTYLE));
            pf_add(b);
            EnumChildWindows(h, pf_child, 0);
            pf_seen_any = 1;
        }
        PostMessageA(h, WM_COMMAND, IDCANCEL, 0);
        PostMessageA(h, WM_CLOSE, 0, 0);
    }
    return TRUE;
}
static DWORD WINAPI pf_watch(LPVOID u) {
    int n = 0;
    while (!pf_stop) {
        Sleep(400);
        EnumWindows(pf_top, 0);
        if (++n > 100) { printf("ms pf hang\n"); fflush(stdout); TerminateProcess(GetCurrentProcess(), 3); }
    }
    return 0;
}

static void pf_case(const char *what, OCPFIPARAMS *p, int plain) {
    HRESULT hr;
    HANDLE t;
    pf_seen[0] = 0;
    po_log[0] = 0;
    pf_seen_any = 0;
    pf_stop = 0;
    t = CreateThread(NULL, 0, pf_watch, NULL, 0, NULL);
    __try {
        if (plain && p) hr = OleCreatePropertyFrame(p->hWndOwner, p->x, p->y, p->lpszCaption, p->cObjects, p->lplpUnk, p->cPages, p->lpPages, p->lcid, 0, NULL);
        else hr = OleCreatePropertyFrameIndirect(p);
    } __except (EXCEPTION_EXECUTE_HANDLER) { hr = 0xC0000005; }
    pf_stop = 1;
    WaitForSingleObject(t, INFINITE);
    CloseHandle(t);
    printf("ms pf %s %s -> %08lx shown=%s log=%s\n", plain ? "frame" : "indirect", what, hr, pf_seen[0] ? pf_seen : "-", po_log[0] ? po_log : "-");
}

static void ms_frames(void) {
    OCPFIPARAMS p;
    IUnknown *objs[1];
    CLSID pages[2];
    static const CLSID font_page = {0x7EBDAAE0, 0x8120, 0x11CF, {0x89, 0x9F, 0x00, 0xAA, 0x00, 0x68, 0x8B, 0x10}};
    static const CLSID color_page = {0x7EBDAAE1, 0x8120, 0x11CF, {0x89, 0x9F, 0x00, 0xAA, 0x00, 0x68, 0x8B, 0x10}};
    static const CLSID none_page = {0x16369999, 0, 0, {0, 0, 0, 0, 0, 0, 0, 1}};
    objs[0] = (IUnknown *)&po_obj;
    pf_case("null", NULL, 0);
    memset(&p, 0, sizeof p);
    pf_case("size0", &p, 0);
    p.cbStructSize = sizeof p + 4;
    pf_case("sizebig", &p, 0);
    p.cbStructSize = sizeof p;
    pf_case("empty", &p, 0);
    p.lpszCaption = L"Cap";
    p.cObjects = 1;
    p.lplpUnk = objs;
    pf_case("obj-nopages", &p, 0);
    pages[0] = none_page;
    p.cPages = 1;
    p.lpPages = pages;
    pf_case("unregistered", &p, 0);
    pages[0] = font_page;
    pf_case("font", &p, 0);
    pages[1] = color_page;
    p.cPages = 2;
    pf_case("font-color", &p, 0);
    p.cObjects = 0;
    p.lplpUnk = NULL;
    pf_case("noobj-font", &p, 0);
    p.cObjects = 1;
    p.lplpUnk = NULL;
    pf_case("nullobjs", &p, 0);
    p.lplpUnk = objs;
    p.cPages = 1;
    p.lpPages = NULL;
    pf_case("nullpages", &p, 0);
    p.lpPages = pages;
    p.lpszCaption = NULL;
    pf_case("nocaption", &p, 0);
    p.lpszCaption = L"Cap";
    p.dispidInitialProperty = 5;
    pf_case("dispid", &p, 0);
    p.dispidInitialProperty = 0;
    p.hWndOwner = (HWND)(ULONG_PTR)0x1234;
    pf_case("badowner", &p, 0);
    p.hWndOwner = NULL;
    pf_case("font", &p, 1);
    p.cPages = 0;
    pf_case("nopages", &p, 1);
    p.cObjects = 0;
    p.lplpUnk = NULL;
    pf_case("empty", &p, 1);
    {
        FONTDESC fd;
        IUnknown *font = NULL;
        HRESULT hr;
        memset(&fd, 0, sizeof fd);
        fd.cbSizeofstruct = sizeof fd;
        fd.lpstrName = L"Arial";
        fd.cySize.int64 = 120000;
        fd.sWeight = FW_NORMAL;
        hr = OleCreateFontIndirect(&fd, &IID_IUnknown, (void **)&font);
        printf("ms pf font object -> %08lx\n", hr);
        if (font) {
            objs[0] = font;
            p.cObjects = 1;
            p.lplpUnk = objs;
            p.cPages = 1;
            pages[0] = font_page;
            pf_case("realfont-font", &p, 0);
            pf_case("realfont-font", &p, 1);
            p.cPages = 0;
            pf_case("realfont-nopages", &p, 0);
            pages[0] = none_page;
            p.cPages = 1;
            pf_case("realfont-unregistered", &p, 0);
            IUnknown_Release(font);
        }
    }
}

static void ms_typelibs(void) {
    WCHAR dir[MAX_PATH], path[MAX_PATH];
    ICreateTypeLib *old = NULL;
    ICreateTypeLib2 *lib = NULL;
    void *q = NULL;
    HRESULT hr;
    GetTempPathW(MAX_PATH, dir);
    swprintf(path, MAX_PATH, L"%lsms1636-%u.tlb", dir, (unsigned)sizeof(void *));
    hr = CreateTypeLib(SYS_WIN32, path, &old);
    printf("ms createtypelib -> %08lx", hr);
    if (old) {
        hr = ICreateTypeLib_QueryInterface(old, &IID_ICreateTypeLib2, &q);
        printf(" qi2=%08lx", hr);
        if (q) IUnknown_Release((IUnknown *)q);
        q = NULL;
        hr = ICreateTypeLib_QueryInterface(old, &IID_ITypeLib, &q);
        printf(" qilib=%08lx", hr);
        if (q) IUnknown_Release((IUnknown *)q);
        q = NULL;
        hr = ICreateTypeLib_QueryInterface(old, &IID_ITypeLib2, &q);
        printf(" qilib2=%08lx", hr);
        if (q) IUnknown_Release((IUnknown *)q);
        printf(" release=%lu", ICreateTypeLib_Release(old));
    }
    printf("\n");
    GUARDED(hr, CreateTypeLib2(SYS_WIN32, NULL, &lib));
    printf("ms createtypelib2 nullpath -> %08lx lib=%s\n", hr, lib ? "set" : "null");
    if (lib) { ICreateTypeLib2_Release(lib); lib = NULL; }
    GUARDED(hr, CreateTypeLib2(SYS_WIN32, path, NULL));
    printf("ms createtypelib2 nullout -> %08lx\n", hr);
    GUARDED(hr, CreateTypeLib2((SYSKIND)7, path, &lib));
    printf("ms createtypelib2 syskind7 -> %08lx\n", hr);
    if (lib) { ICreateTypeLib2_Release(lib); lib = NULL; }
    hr = CreateTypeLib2(SYS_WIN32, L"Z:\\no\\such\\dir\\x.tlb", &lib);
    printf("ms createtypelib2 baddir -> %08lx", hr);
    if (lib) { printf(" save=%08lx", ICreateTypeLib2_SaveAllChanges(lib)); ICreateTypeLib2_Release(lib); lib = NULL; }
    printf("\n");
    hr = CreateTypeLib2(SYS_WIN32, path, &lib);
    printf("ms createtypelib2 -> %08lx", hr);
    if (lib) {
        ITypeLib *tl = NULL;
        TLIBATTR *la = NULL;
        BSTR name = NULL;
        ICreateTypeInfo *ct = NULL;
        hr = ICreateTypeLib2_QueryInterface(lib, &IID_ITypeLib, (void **)&tl);
        printf(" qilib=%08lx same=%d", hr, (void *)tl == (void *)lib);
        if (tl) {
            hr = ITypeLib_GetLibAttr(tl, &la);
            if (la) { printf(" attr=%08lx guid=", hr); put_guid(&la->guid); printf(" lcid=%lx sys=%d ver=%u.%u flags=%x", la->lcid, la->syskind, la->wMajorVerNum, la->wMinorVerNum, la->wLibFlags); ITypeLib_ReleaseTLibAttr(tl, la); }
            hr = ITypeLib_GetDocumentation(tl, -1, &name, NULL, NULL, NULL);
            printf(" doc=%08lx ", hr);
            put_bstr(name);
            SysFreeString(name);
            printf(" count=%u", ITypeLib_GetTypeInfoCount(tl));
        }
        printf(" save-empty=%08lx", ICreateTypeLib2_SaveAllChanges(lib));
        hr = ICreateTypeLib2_CreateTypeInfo(lib, L"T1", TKIND_RECORD, &ct);
        printf(" create=%08lx", hr);
        if (tl) printf(" count=%u", ITypeLib_GetTypeInfoCount(tl));
        hr = ICreateTypeLib2_CreateTypeInfo(lib, L"T1", TKIND_RECORD, &ct);
        printf(" again=%08lx", hr);
        hr = ICreateTypeLib2_CreateTypeInfo(lib, L"t1", TKIND_ENUM, &ct);
        printf(" case=%08lx", hr);
        printf(" setname=%08lx save=%08lx", ICreateTypeLib2_SetName(lib, L"MsLib"), ICreateTypeLib2_SaveAllChanges(lib));
        {
            ITypeLib *loaded = NULL;
            hr = LoadTypeLibEx(path, REGKIND_NONE, &loaded);
            printf(" load=%08lx", hr);
            if (loaded) { printf(" count=%u", ITypeLib_GetTypeInfoCount(loaded)); ITypeLib_Release(loaded); }
        }
        if (tl) ITypeLib_Release(tl);
        printf(" release=%lu", ICreateTypeLib2_Release(lib));
    }
    printf("\n");
    DeleteFileW(path);
}

/* Which hash group (the hash's bits 20-23) each locale is in: every
 * locale Windows lists ("hl LCID:GROUP ..."), then every primary language
 * with sublanguages 0-5 whose group is not 1 ("hp ..."); the bytes' table
 * of each group's first locale, for SYS_WIN32 and SYS_MAC. */
static LCID hl_list[2048];
static int hl_n;
static BOOL CALLBACK hl_add(LPSTR s) { if (hl_n < 2048) hl_list[hl_n++] = strtoul(s, NULL, 16); return TRUE; }

static void hash_groups(void) {
    int i, seen[16] = {0}, col = 0;
    UINT p, sub;
    EnumSystemLocalesA(hl_add, LCID_SUPPORTED);
    EnumSystemLocalesA(hl_add, LCID_ALTERNATE_SORTS);
    printf("hl");
    for (i = 0; i < hl_n; i++) {
        ULONG h = LHashValOfNameSysA(SYS_WIN32, hl_list[i], "");
        printf(" %lx:%lx", hl_list[i], (h >> 20) & 0xF);
        if (++col == 32 && i + 1 < hl_n) { printf("\nhl"); col = 0; }
    }
    printf("\nhp");
    for (p = 0; p < 0x400; p++)
        for (sub = 0; sub < 6; sub++) {
            LCID l = (sub << 10) | p;
            ULONG g = (LHashValOfNameSysA(SYS_WIN32, l, "") >> 20) & 0xF;
            if (g != 1) printf(" %lx:%lx", l, g);
        }
    printf("\n");
    for (i = 0; i < hl_n; i++) {
        ULONG g = (LHashValOfNameSysA(SYS_WIN32, hl_list[i], "") >> 20) & 0xF;
        if (!seen[g]) {
            seen[g] = 1;
            hs_table("single", SYS_WIN32, hl_list[i]);
            hs_table("single", SYS_MAC, hl_list[i]);
        }
    }
}

/* Pinned arrays, more of them: SafeArrayCreate's data apart from the
 * descriptor, what Destroy leaves of a pinned array. */
static void ms_arrays2(void) {
    HMODULE m = GetModuleHandleA("oleaut32.dll");
    addref_fn addref = (addref_fn)GetProcAddress(m, "SafeArrayAddRef");
    reldata_fn reldata = (reldata_fn)GetProcAddress(m, "SafeArrayReleaseData");
    reldesc_fn reldesc = (reldesc_fn)GetProcAddress(m, "SafeArrayReleaseDescriptor");
    SAFEARRAYBOUND b;
    SAFEARRAY *sa;
    PVOID pv;
    BYTE *data;
    LONG *v;
    HRESULT hr;
    const ULONG big = 4 * 1024 * 1024;
    if (!addref) return;
    b.cElements = big;
    b.lLbound = 0;
    sa = SafeArrayCreate(VT_UI1, 1, &b);
    data = (BYTE *)sa->pvData;
    data[0] = 5;
    pv = NULL;
    hr = addref(sa, &pv);
    printf("ms a1 create addref=%08lx pv=%s", hr, pv == data ? "data" : pv ? "other" : "0");
    hr = SafeArrayDestroy(sa);
    printf(" destroy=%08lx readable=%d", hr, readable(data));
    if (readable(data)) printf(" value=%u", data[0]);
    printf(" pvdata=%s dims=%u cb=%lu n=%lu", sa->pvData == data ? "data" : sa->pvData ? "other" : "0", sa->cDims, sa->cbElements, sa->rgsabound[0].cElements);
    ms_hidden("desc", sa);
    if (pv) reldata(pv);
    printf(" reldata readable=%d", readable(data));
    reldesc(sa);
    printf(" reldesc readable=%d\n", readable(data));
    b.cElements = 4;
    sa = SafeArrayCreate(VT_I4, 1, &b);
    v = (LONG *)sa->pvData;
    v[0] = 7; v[1] = 8; v[2] = 9; v[3] = 10;
    pv = NULL;
    hr = addref(sa, &pv);
    printf("ms a2 create-i4 addref=%08lx pv=%s", hr, pv == v ? "data" : pv ? "other" : "0");
    hr = SafeArrayDestroy(sa);
    printf(" destroy=%08lx values=%ld,%ld,%ld,%ld pvdata=%s", hr, v[0], v[1], v[2], v[3], sa->pvData == v ? "data" : sa->pvData ? "other" : "0");
    ms_hidden("desc", sa);
    GUARDED(hr, SafeArrayDestroy(sa));
    printf(" destroy2=%08lx", hr);
    GUARDED(hr, SafeArrayLock(sa));
    printf(" lock=%08lx", hr);
    if (hr == S_OK) SafeArrayUnlock(sa);
    {
        LONG ix = 1, out = -1;
        GUARDED(hr, SafeArrayGetElement(sa, &ix, &out));
        printf(" get=%08lx:%ld", hr, out);
    }
    /* (ReleaseData and ReleaseDescriptor after the second Destroy
     * corrupt the heap, run 51331993793: left out) */
    printf("\n");
    sa = SafeArrayCreateVector(VT_I4, 0, 4);
    v = (LONG *)sa->pvData;
    v[0] = 7; v[1] = 8; v[2] = 9; v[3] = 10;
    pv = NULL;
    hr = addref(sa, &pv);
    hr = SafeArrayDestroy(sa);
    printf("ms a3 vector destroy=%08lx values=%ld,%ld,%ld,%ld pvdata=%s", hr, v[0], v[1], v[2], v[3], sa->pvData == v ? "data" : sa->pvData ? "other" : "0");
    ms_hidden("desc", sa);
    reldesc(sa);
    printf("\n");
    {
        BSTR s;
        LONG ix = 0;
        b.cElements = 1;
        sa = SafeArrayCreate(VT_BSTR, 1, &b);
        s = SysAllocStringLen(NULL, big);
        ((BSTR *)sa->pvData)[0] = s;
        pv = NULL;
        hr = addref(sa, &pv);
        data = (BYTE *)sa->pvData;
        hr = SafeArrayDestroy(sa);
        printf("ms a4 bstr destroy=%08lx str=%d element=%s", hr, readable((BYTE *)s), readable(data) ? (*(BSTR *)data == s ? "same" : *(BSTR *)data ? "other" : "0") : "gone");
        if (pv) reldata(pv);
        printf(" reldata data=%d", readable(data));
        reldesc(sa);
        printf("\n");
        (void)ix;
    }
    b.cElements = big;
    sa = SafeArrayCreate(VT_UI1, 1, &b);
    data = (BYTE *)sa->pvData;
    pv = NULL;
    hr = addref(sa, &pv);
    reldesc(sa);
    if (pv) reldata(pv);
    printf("ms a5 released readable=%d", readable(data));
    hr = SafeArrayDestroy(sa);
    printf(" destroy=%08lx readable=%d\n", hr, readable(data));
}

static void misc1636(void) {
    HMODULE m = GetModuleHandleA("oleaut32.dll");
    void_fn nocache = (void_fn)GetProcAddress(m, "SetOaNoCache");
    printf("ms setoanocache export=%d", nocache != NULL);
    if (nocache) { nocache(); printf(" called"); }
    {
        BSTR b = SysAllocString(L"after");
        printf(" alloc=%s len=%u\n", b ? "set" : "null", SysStringLen(b));
        SysFreeString(b);
    }
    ms_arrays();
    ms_arrays2();
    ms_bstrs();
    ms_typelibs();
    ms_frames();
    hashes();
    hash_groups();
}

/* ---- round bs1683: what lets go of a BSTR that SysAddRefString added a
 * reference to (#1683). Big strings (2 MiB: their own pages, unreadable
 * once freed). Each line: the steps, `r=` whether the string is
 * readable after each. ------------------------------------------------- */

static BSTR bs_big(void) {
    BSTR b = SysAllocStringLen(NULL, 2 * 1024 * 1024);
    if (b) b[0] = L'x';
    return b;
}

static void bstrs1683(void) {
    HMODULE m = GetModuleHandleA("oleaut32.dll");
    bstradd_fn add = (bstradd_fn)GetProcAddress(m, "SysAddRefString");
    bstrrel_fn rel = (bstrrel_fn)GetProcAddress(m, "SysReleaseString");
    BSTR b, c;
    VARIANT v;
    HRESULT hr;
    printf("bs exports addref=%d release=%d\n", add != NULL, rel != NULL);
    if (!add || !rel) return;
    /* f1: one reference added; SysFreeString twice. */
    b = bs_big();
    add(b);
    SysFreeString(b);
    printf("bs f1 add free r=%d", readable((BYTE *)b));
    if (readable((BYTE *)b)) printf(" len=%u c=%04x", SysStringLen(b), b[0]);
    SysFreeString(b);
    printf(" free r=%d\n", readable((BYTE *)b));
    /* f2: two added; three SysFreeString. */
    b = bs_big();
    add(b);
    add(b);
    SysFreeString(b);
    printf("bs f2 add add free r=%d", readable((BYTE *)b));
    SysFreeString(b);
    printf(" free r=%d", readable((BYTE *)b));
    if (readable((BYTE *)b)) SysFreeString(b);
    printf(" free r=%d\n", readable((BYTE *)b));
    /* f3: added, then freed, then added again, released, freed. */
    b = bs_big();
    add(b);
    SysFreeString(b);
    hr = add(b);
    printf("bs f3 add free add=%08lx r=%d", hr, readable((BYTE *)b));
    rel(b);
    printf(" rel r=%d", readable((BYTE *)b));
    if (readable((BYTE *)b)) SysFreeString(b);
    printf(" free r=%d\n", readable((BYTE *)b));
    /* f4: VariantClear of a VT_BSTR holding it. */
    b = bs_big();
    add(b);
    VariantInit(&v);
    V_VT(&v) = VT_BSTR;
    V_BSTR(&v) = b;
    hr = VariantClear(&v);
    printf("bs f4 add variantclear=%08lx vt=%u r=%d", hr, V_VT(&v), readable((BYTE *)b));
    if (readable((BYTE *)b)) rel(b);
    printf(" rel r=%d\n", readable((BYTE *)b));
    /* f5: SysReAllocString over it. */
    b = bs_big();
    c = b;
    add(b);
    hr = SysReAllocString(&c, L"new");
    printf("bs f5 add realloc=%ld same=%d r=%d new=%u", (long)hr, c == b, readable((BYTE *)b), SysStringLen(c));
    if (readable((BYTE *)b)) rel(b);
    printf(" rel r=%d\n", readable((BYTE *)b));
    if (c != b) SysFreeString(c);
    /* f6: SafeArrayDestroy of a BSTR array holding it. */
    {
        SAFEARRAY *sa = SafeArrayCreateVector(VT_BSTR, 0, 1);
        LONG i = 0;
        b = bs_big();
        if (sa) {
            BSTR *data = NULL;
            SafeArrayAccessData(sa, (void **)&data);
            data[0] = b;
            SafeArrayUnaccessData(sa);
            add(b);
            hr = SafeArrayDestroy(sa);
            printf("bs f6 add destroy=%08lx r=%d", hr, readable((BYTE *)b));
            if (readable((BYTE *)b)) rel(b);
            printf(" rel r=%d\n", readable((BYTE *)b));
        }
        (void)i;
    }
    /* f7: a small string (the cache's) added and freed: a string of its
     * size allocated next, whether it is the same and the first intact. */
    b = SysAllocString(L"hello");
    add(b);
    SysFreeString(b);
    c = SysAllocString(L"world");
    printf("bs f7 add free next-same=%d text=%04x%04x len=%u", c == b, b[0], b[1], SysStringLen(b));
    rel(b);
    SysFreeString(c);
    c = SysAllocString(L"other");
    printf(" rel next-same=%d\n", c == b);
    SysFreeString(c);
    /* f8: SysReleaseString of a string never added to, then the same
     * size allocated: whether release puts it in the cache as free does. */
    b = SysAllocString(L"hello");
    rel(b);
    c = SysAllocString(L"world");
    printf("bs f8 rel next-same=%d\n", c == b);
    SysFreeString(c);
}
