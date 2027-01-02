/* ipchg2615.c: NotifyIpInterfaceChange, NotifyUnicastIpAddressChange and
 * NotifyRouteChange2 initial notifications, handle output timing, BOOLEAN
 * argument width, error checks and GetLastError preservation (#2615).
 *
 * cl /nologo /W3 /MT ipchg2615.c iphlpapi.lib
 */
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0A00
#include <winsock2.h>
#include <windows.h>
#include <ws2ipdef.h>
#include <iphlpapi.h>
#include <stdio.h>
#include <string.h>
#pragma comment(lib, "iphlpapi.lib")

#ifdef _WIN64
#define SENTINEL ((HANDLE)(ULONG_PTR)0xDEADBEEFCAFEBABEULL)
#define CTX_VAL  ((PVOID)(ULONG_PTR)0x123456789ABCDEF0ULL)
#else
#define SENTINEL ((HANDLE)(ULONG_PTR)0xDEADBEEFUL)
#define CTX_VAL  ((PVOID)(ULONG_PTR)0x12345678UL)
#endif

static DWORD caller_tid;
static volatile LONG cb_calls;
static volatile LONG cb_in_call;
static volatile LONG cb_same_tid;
static volatile LONG cb_ctx_ok;
static volatile LONG cb_row_null;
static volatile LONG cb_type;
static volatile LONG cb_err_at_entry;
static HANDLE cb_seen_handle;
static HANDLE target_handle;
static volatile LONG in_call_flag;
static int cb_touch_err;

static void record_cb(PVOID ctx, const void *row, MIB_NOTIFICATION_TYPE type)
{
    LONG n = InterlockedIncrement(&cb_calls);
    if (n == 1) {
        cb_in_call = in_call_flag;
        cb_same_tid = (GetCurrentThreadId() == caller_tid) ? 1 : 0;
        cb_ctx_ok = (ctx == CTX_VAL) ? 1 : 0;
        cb_row_null = (row == NULL) ? 1 : 0;
        cb_type = (LONG)type;
        cb_seen_handle = target_handle;
        cb_err_at_entry = (LONG)GetLastError();
        if (cb_touch_err)
            SetLastError(0x7777);
    }
}

static VOID WINAPI on_iface(PVOID ctx, PMIB_IPINTERFACE_ROW row, MIB_NOTIFICATION_TYPE type)
{
    record_cb(ctx, row, type);
}

static VOID WINAPI on_unicast(PVOID ctx, PMIB_UNICASTIPADDRESS_ROW row, MIB_NOTIFICATION_TYPE type)
{
    record_cb(ctx, row, type);
}

static VOID WINAPI on_route(PVOID ctx, PMIB_IPFORWARD_ROW2 row, MIB_NOTIFICATION_TYPE type)
{
    record_cb(ctx, row, type);
}

static void reset_state(int touch_err)
{
    cb_calls = 0;
    cb_in_call = -1;
    cb_same_tid = -1;
    cb_ctx_ok = -1;
    cb_row_null = -1;
    cb_type = -1;
    cb_err_at_entry = -1;
    cb_seen_handle = (HANDLE)(ULONG_PTR)0x1111;
    target_handle = SENTINEL;
    in_call_flag = 0;
    cb_touch_err = touch_err;
}

static const char *handle_state_str(HANDLE h)
{
    if (h == SENTINEL)
        return "sentinel";
    if (h == NULL)
        return "null";
    return "set";
}

typedef DWORD (WINAPI *notify_raw_fn)(ULONG_PTR family, void *cb, void *ctx, ULONG_PTR init, HANDLE *out);

static DWORD call_kind(int kind, ADDRESS_FAMILY fam, int has_cb, BOOLEAN init, HANDLE *out)
{
    switch (kind) {
    case 0:
        return NotifyIpInterfaceChange(fam, has_cb ? on_iface : NULL, CTX_VAL, init, out);
    case 1:
        return NotifyUnicastIpAddressChange(fam, has_cb ? on_unicast : NULL, CTX_VAL, init, out);
    default:
        return NotifyRouteChange2(fam, has_cb ? on_route : NULL, CTX_VAL, init, out);
    }
}

static void *cb_for_kind(int kind)
{
    switch (kind) {
    case 0: return (void *)on_iface;
    case 1: return (void *)on_unicast;
    default: return (void *)on_route;
    }
}

static const char *kind_name(int kind)
{
    switch (kind) {
    case 0: return "NotifyIpInterfaceChange";
    case 1: return "NotifyUnicastIpAddressChange";
    default: return "NotifyRouteChange2";
    }
}

static const char *fam_name(ADDRESS_FAMILY fam)
{
    switch (fam) {
    case AF_UNSPEC: return "AF_UNSPEC";
    case AF_INET: return "AF_INET";
    case AF_INET6: return "AF_INET6";
    default: return "OTHER";
    }
}

static DWORD safe_call_kind(int kind, ADDRESS_FAMILY fam, int has_cb, BOOLEAN init, HANDLE *out, DWORD *exc_code)
{
    DWORD ret = 0;
    *exc_code = 0;
    __try {
        ret = call_kind(kind, fam, has_cb, init, out);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        *exc_code = GetExceptionCode();
    }
    return ret;
}

static DWORD safe_cancel(HANDLE h, DWORD *exc_code)
{
    DWORD ret = 0;
    *exc_code = 0;
    __try {
        ret = CancelMibChangeNotify2(h);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        *exc_code = GetExceptionCode();
    }
    return ret;
}

static void test_one_api(HMODULE iphlp, int kind)
{
    static const ADDRESS_FAMILY fams[3] = { AF_UNSPEC, AF_INET, AF_INET6 };
    const char *name = kind_name(kind);
    notify_raw_fn raw = (notify_raw_fn)GetProcAddress(iphlp, name);
    int fi;

    for (fi = 0; fi < 3; fi++) {
        ADDRESS_FAMILY fam = fams[fi];
        DWORD ret, err_after, cancel_ret, cancel_err;
        LONG calls_ret;

        /* InitialNotification = TRUE */
        reset_state(fi == 0 ? 1 : 0);
        SetLastError(0xBEEF);
        in_call_flag = 1;
        ret = call_kind(kind, fam, 1, TRUE, &target_handle);
        in_call_flag = 0;
        err_after = GetLastError();
        calls_ret = cb_calls;
        if (calls_ret == 0)
            Sleep(50);

        SetLastError(0xCAFE);
        cancel_ret = target_handle && target_handle != SENTINEL ? CancelMibChangeNotify2(target_handle) : 999999;
        cancel_err = GetLastError();

        printf("%s %s init=1: ret=%lu calls_at_ret=%ld calls_end=%ld in_call=%ld same_tid=%ld ctx_ok=%ld row_null=%ld type=%ld "
               "cb_h=%s cb_h_eq_final=%d final_h=%s cb_err=%lx after_err=%lx cancel=%lu cancel_err=%lx\n",
               name, fam_name(fam), ret, calls_ret, cb_calls, cb_in_call, cb_same_tid,
               cb_ctx_ok, cb_row_null, cb_type,
               handle_state_str(cb_seen_handle),
               (cb_seen_handle == target_handle && target_handle != SENTINEL && target_handle != NULL) ? 1 : 0,
               handle_state_str(target_handle),
               (unsigned long)cb_err_at_entry, (unsigned long)err_after,
               cancel_ret, (unsigned long)cancel_err);

        /* InitialNotification = FALSE */
        reset_state(0);
        SetLastError(0xBEEF);
        in_call_flag = 1;
        ret = call_kind(kind, fam, 1, FALSE, &target_handle);
        in_call_flag = 0;
        err_after = GetLastError();
        Sleep(30);
        cancel_ret = target_handle && target_handle != SENTINEL ? CancelMibChangeNotify2(target_handle) : 999999;
        printf("%s %s init=0: ret=%lu calls=%ld final_h=%s after_err=%lx cancel=%lu\n",
               name, fam_name(fam), ret, cb_calls, handle_state_str(target_handle),
               (unsigned long)err_after, cancel_ret);
    }

    /* Raw 4th argument width: 0x100 (low byte 0) vs 0x02 (low byte 2) */
    if (raw) {
        ULONG_PTR vals[2] = { 0x100, 0x02 };
        int vi;
        for (vi = 0; vi < 2; vi++) {
            DWORD ret, cancel_ret;
            reset_state(0);
            in_call_flag = 1;
            ret = raw(AF_INET, cb_for_kind(kind), CTX_VAL, vals[vi], &target_handle);
            in_call_flag = 0;
            if (cb_calls == 0 && vals[vi] != 0x100)
                Sleep(30);
            cancel_ret = (ret == 0 && target_handle && target_handle != SENTINEL) ? CancelMibChangeNotify2(target_handle) : 999999;
            printf("%s raw_init=0x%llx: ret=%lu calls=%ld in_call=%ld same_tid=%ld cancel=%lu\n",
                   name, (unsigned long long)vals[vi], ret, cb_calls, cb_in_call, cb_same_tid, cancel_ret);
        }
    }

    /* Invalid parameters */
    {
        DWORD exc = 0, ret, err_after;

        /* Bad family (6 = AF_IPX) */
        reset_state(0);
        SetLastError(0xBEEF);
        ret = safe_call_kind(kind, 6, 1, TRUE, &target_handle, &exc);
        err_after = GetLastError();
        printf("%s bad_fam=6: ret=%lu exc=0x%lx calls=%ld h=%s err=%lx\n",
               name, ret, (unsigned long)exc, cb_calls, handle_state_str(target_handle), (unsigned long)err_after);

        /* NULL callback with init=1 and init=0 */
        reset_state(0);
        SetLastError(0xBEEF);
        ret = safe_call_kind(kind, AF_UNSPEC, 0, TRUE, &target_handle, &exc);
        err_after = GetLastError();
        printf("%s null_cb init=1: ret=%lu exc=0x%lx h=%s err=%lx\n",
               name, ret, (unsigned long)exc, handle_state_str(target_handle), (unsigned long)err_after);

        reset_state(0);
        SetLastError(0xBEEF);
        ret = safe_call_kind(kind, AF_UNSPEC, 0, FALSE, &target_handle, &exc);
        err_after = GetLastError();
        printf("%s null_cb init=0: ret=%lu exc=0x%lx h=%s err=%lx\n",
               name, ret, (unsigned long)exc, handle_state_str(target_handle), (unsigned long)err_after);

        /* NULL NotificationHandle with init=1 and init=0 */
        reset_state(0);
        SetLastError(0xBEEF);
        in_call_flag = 1;
        ret = safe_call_kind(kind, AF_UNSPEC, 1, TRUE, NULL, &exc);
        in_call_flag = 0;
        err_after = GetLastError();
        printf("%s null_handle init=1: ret=%lu exc=0x%lx calls=%ld err=%lx\n",
               name, ret, (unsigned long)exc, cb_calls, (unsigned long)err_after);

        reset_state(0);
        SetLastError(0xBEEF);
        ret = safe_call_kind(kind, AF_UNSPEC, 1, FALSE, NULL, &exc);
        err_after = GetLastError();
        printf("%s null_handle init=0: ret=%lu exc=0x%lx calls=%ld err=%lx\n",
               name, ret, (unsigned long)exc, cb_calls, (unsigned long)err_after);

        /* Bad family AND NULL handle */
        reset_state(0);
        ret = safe_call_kind(kind, 6, 1, FALSE, NULL, &exc);
        printf("%s bad_fam_and_null_handle: ret=%lu exc=0x%lx\n", name, ret, (unsigned long)exc);
    }
}

int main(void)
{
    HMODULE iphlp = GetModuleHandleW(L"iphlpapi.dll");
    DWORD exc = 0, ret, err_after;
    int k;

    caller_tid = GetCurrentThreadId();
    for (k = 0; k < 3; k++)
        test_one_api(iphlp, k);

    SetLastError(0xBEEF);
    ret = safe_cancel(NULL, &exc);
    err_after = GetLastError();
    printf("CancelMibChangeNotify2(NULL): ret=%lu exc=0x%lx err=%lx\n",
           ret, (unsigned long)exc, (unsigned long)err_after);

    fflush(stdout);
    return 0;
}
