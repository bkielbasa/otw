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
 *         (#1634).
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
