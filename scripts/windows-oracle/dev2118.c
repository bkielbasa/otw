/* How SETUPAPI and CFGMGR32 open a device's registry keys, open the root
 * by an empty instance ID and list the monitors (#2118): Qt 6's
 * qwindows.dll reads a monitor's EDID through SetupDiOpenDeviceInterfaceW
 * and SetupDiOpenDevRegKey; libvpl (OBS Studio) opens display adapters'
 * driver keys with CM_Open_DevNode_Key.
 *
 * Prints KEY=VALUE lines of return values, last errors, CONFIGRETs,
 * counts, sizes and shapes. Of names only Windows' own (the root's, the
 * Basic Display Driver's, registry layout, inbox drivers' strings); a
 * monitor's instance ID, hardware IDs and EDID only as their shape and
 * sizes, never the runner's own.
 *
 *   cl /nologo /W3 /MT dev2118.c setupapi.lib cfgmgr32.lib advapi32.lib user32.lib ole32.lib
 */
#include <windows.h>
#include <initguid.h>
#include <setupapi.h>
#include <cfgmgr32.h>
#include <devguid.h>
#include <stdio.h>
#include <wchar.h>
#include <wctype.h>

/* GUID_DEVINTERFACE_MONITOR */
DEFINE_GUID(G_MONITOR_IF, 0xe6f07b5f, 0xee97, 0x4a90, 0xb0, 0x76, 0x33, 0xf5, 0x7b, 0xf4, 0xea, 0xa7);
/* GUID_DEVINTERFACE_DISPLAY_ADAPTER */
DEFINE_GUID(G_DISPLAY_IF, 0x5b45201d, 0xf2f2, 0x4f3b, 0x85, 0xbb, 0x30, 0xff, 0x1f, 0x95, 0x35, 0x99);

#define BAD ((HDEVINFO)(LONG_PTR)-1)
#define BASIC L"ROOT\\BASICDISPLAY\\0000"
#define BASIC_PATH L"\\\\?\\root#basicdisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}"

typedef LONG(NTAPI *NtQueryKey_t)(HANDLE, int, PVOID, ULONG, PULONG);
static NtQueryKey_t pNtQueryKey;

static const char *hv(HDEVINFO h)
{
    if (h == BAD)
        return "INVALID_HANDLE_VALUE";
    if (h == NULL)
        return "NULL";
    return "set";
}

static const char *bucket(DWORD n)
{
    return n ? (n > 3 ? "many" : (n == 1 ? "1" : "2-3")) : "0";
}

static DWORD devices(HDEVINFO h)
{
    SP_DEVINFO_DATA d;
    DWORD n = 0;
    for (;;) {
        d.cbSize = sizeof d;
        if (!SetupDiEnumDeviceInfo(h, n, &d))
            return n;
        n++;
    }
}

/* A key's full name (KeyNameInformation), into `out`. */
static int key_name(HKEY k, wchar_t *out, int room)
{
    BYTE buf[2048];
    ULONG got = 0;
    if (!pNtQueryKey || pNtQueryKey(k, 3, buf, sizeof buf, &got) < 0)
        return 0;
    {
        ULONG len = *(ULONG *)buf / 2;
        if ((int)len >= room)
            len = room - 1;
        memcpy(out, buf + 4, len * 2);
        out[len] = 0;
    }
    return 1;
}

/* A key's values: their count (as a bucket) and each name with its type
 * and size (names only of Windows' own layout). */
static void key_values(const char *key, HKEY k, int names)
{
    DWORD i, subkeys = 0, values = 0;
    RegQueryInfoKeyW(k, NULL, NULL, NULL, &subkeys, NULL, NULL, &values, NULL, NULL, NULL, NULL);
    printf("%s.subkeys=%s values=%s\n", key, bucket(subkeys), bucket(values));
    for (i = 0; names && i < values && i < 16; i++) {
        wchar_t name[256];
        DWORD nl = 256, type = 0, size = 0;
        if (RegEnumValueW(k, i, name, &nl, NULL, &type, NULL, &size) == ERROR_SUCCESS)
            printf("%s.value[%lu]=%ls type=%lu size=%lu\n", key, i, name, type, size);
    }
    for (i = 0; names && i < subkeys && i < 4; i++) {
        wchar_t name[256];
        DWORD nl = 256;
        if (RegEnumKeyExW(k, i, name, &nl, NULL, NULL, NULL, NULL) == ERROR_SUCCESS)
            printf("%s.subkey[%lu]=%ls\n", key, i, name);
    }
}

/* The text of an inbox driver's values (Windows' own strings). */
static void key_texts(const char *key, HKEY k)
{
    static const wchar_t *names[] = {L"DriverDesc", L"ProviderName", L"DriverDate", L"InfPath", L"InfSection", L"MatchingDeviceId", L"MaxResolution", L"DPMS"};
    int i;
    for (i = 0; i < 8; i++) {
        wchar_t buf[256];
        DWORD type = 0, size = sizeof buf - 2;
        ZeroMemory(buf, sizeof buf);
        if (RegQueryValueExW(k, names[i], NULL, &type, (BYTE *)buf, &size) == ERROR_SUCCESS && type == REG_SZ)
            printf("%s.text.%ls=%ls\n", key, names[i], buf);
    }
}

/* What a key opened as `key` is: the part of its name before `\Enum\` or
 * `\Control\Class\` and what follows, or whether it is `id`'s. */
static void key_where(const char *key, HKEY k, const wchar_t *id)
{
    wchar_t name[1024], want[512];
    wchar_t *at;
    if (!key_name(k, name, 1024)) {
        printf("%s.name=unknown\n", key);
        return;
    }
    at = wcsstr(name, L"\\Enum\\");
    if (at && id) {
        swprintf(want, 512, L"\\Enum\\%ls\\Device Parameters", id);
        printf("%s.name_enum_prefix=%.*ls is_device_parameters=%d\n", key, (int)(at - name), name, !_wcsicmp(at, want));
        swprintf(want, 512, L"\\Enum\\%ls", id);
        if (_wcsicmp(at, want) == 0)
            printf("%s.name_is_instance_key=1\n", key);
        return;
    }
    at = wcsstr(name, L"\\Control\\Class\\");
    if (at) {
        printf("%s.name=%ls\n", key, name);
        return;
    }
    printf("%s.name_other_len=%d\n", key, (int)wcslen(name));
}

/* The shape of an instance ID's third part: `&`-separated fields as
 * `h<length>`, or `UID<digits>`. */
static void id_shape(const char *key, const wchar_t *id)
{
    const wchar_t *p = id, *q;
    char shape[256] = "";
    int parts = 1, len2 = 0;
    const wchar_t *second = wcschr(id, L'\\');
    for (q = id; *q; q++)
        if (*q == L'\\')
            parts++;
    if (second) {
        const wchar_t *third = wcschr(second + 1, L'\\');
        len2 = third ? (int)(third - second - 1) : (int)wcslen(second + 1);
        p = third ? third + 1 : L"";
    }
    while (*p) {
        const wchar_t *end = wcschr(p, L'&');
        int n = end ? (int)(end - p) : (int)wcslen(p);
        char field[32];
        if (n > 3 && !wcsncmp(p, L"UID", 3))
            sprintf(field, "UID%d", n - 3);
        else
            sprintf(field, "h%d", n);
        strcat(shape, field);
        if (!end)
            break;
        strcat(shape, "&");
        p = end + 1;
    }
    printf("%s.enum=%.*ls parts=%d part2_len=%d part3=%s\n", key, second ? (int)(second - id) : 0, id, parts, len2, shape);
}

/* SetupDiGetDeviceRegistryPropertyW: ok, error, type, size, and the text
 * when `show`. */
static void prop(const char *key, HDEVINFO h, SP_DEVINFO_DATA *d, DWORD which, int show)
{
    BYTE buf[2048];
    DWORD type = 0xDEAD, size = 0;
    int r;
    DWORD e;
    SetLastError(0xDEAD);
    r = SetupDiGetDeviceRegistryPropertyW(h, d, which, &type, buf, sizeof buf, &size);
    e = GetLastError();
    if (r && show)
        printf("%s=1 err=0x%lx type=%lu size=%lu text=%ls\n", key, e, type, size, (wchar_t *)buf);
    else
        printf("%s=%d err=0x%lx type=%lu size=%lu\n", key, r, e, r ? type : 0, r ? size : 0);
}

/* SetupDiOpenDevRegKey(scope, profile, key type) on a device. */
static HKEY devregkey(const char *key, HDEVINFO h, SP_DEVINFO_DATA *d, DWORD scope, DWORD profile, DWORD type, REGSAM sam)
{
    HKEY k;
    DWORD e;
    SetLastError(0xDEAD);
    k = SetupDiOpenDevRegKey(h, d, scope, profile, type, sam);
    e = GetLastError();
    printf("%s=%s err=0x%lx\n", key, k == INVALID_HANDLE_VALUE ? "INVALID_HANDLE_VALUE" : (k == NULL ? "NULL" : "key"), e);
    return k == INVALID_HANDLE_VALUE ? NULL : k;
}

/* CM_Open_DevNode_Key(devinst, sam, profile, disposition, &key, flags). */
static HKEY cmkey(const char *key, DEVINST dn, ULONG profile, ULONG disp, ULONG flags, int nullout)
{
    HKEY k = (HKEY)(ULONG_PTR)0x1234;
    CONFIGRET r = CM_Open_DevNode_Key(dn, KEY_READ, profile, disp, nullout ? NULL : &k, flags);
    printf("%s=0x%lx out=%s\n", key, r, nullout ? "null" : (k == (HKEY)(ULONG_PTR)0x1234 ? "untouched" : (k == NULL ? "NULL" : (k == INVALID_HANDLE_VALUE ? "INVALID_HANDLE_VALUE" : "key"))));
    return (r == CR_SUCCESS && !nullout) ? k : NULL;
}

/* The Basic Display Driver's keys, both ways. */
static void basic_keys(void)
{
    HDEVINFO h = SetupDiCreateDeviceInfoList(NULL, NULL), other;
    SP_DEVINFO_DATA d, od;
    HKEY k;
    DEVINST dn = 0, root = 0;
    BYTE bad[64];
    d.cbSize = sizeof d;
    SetupDiOpenDeviceInfoW(h, BASIC, NULL, 0, &d);
    k = devregkey("bd.dev", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
    if (k) {
        key_where("bd.dev", k, BASIC);
        key_values("bd.dev", k, 1);
        RegCloseKey(k);
    }
    k = devregkey("bd.drv", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ);
    if (k) {
        key_where("bd.drv", k, BASIC);
        key_values("bd.drv", k, 1);
        RegCloseKey(k);
    }
    k = devregkey("bd.both", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_BOTH, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.type0", h, &d, DICS_FLAG_GLOBAL, 0, 0, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.type8", h, &d, DICS_FLAG_GLOBAL, 0, 8, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.scope0", h, &d, 0, 0, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.scope_config", h, &d, DICS_FLAG_CONFIGSPECIFIC, 0, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.scope_config_drv", h, &d, DICS_FLAG_CONFIGSPECIFIC, 0, DIREG_DRV, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.scope8", h, &d, 8, 0, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.profile1", h, &d, DICS_FLAG_GLOBAL, 1, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.sam0", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, 0);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.nulldata", h, NULL, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    ZeroMemory(bad, sizeof bad);
    memcpy(bad, &d, sizeof d);
    ((SP_DEVINFO_DATA *)bad)->cbSize = 0;
    k = devregkey("bd.cb0", h, (SP_DEVINFO_DATA *)bad, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    k = devregkey("bd.invalid_set", BAD, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    /* Another set's device. */
    other = SetupDiCreateDeviceInfoList(NULL, NULL);
    od.cbSize = sizeof od;
    SetupDiOpenDeviceInfoW(other, BASIC, NULL, 0, &od);
    k = devregkey("bd.other_sets", h, &od, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
    if (k)
        RegCloseKey(k);
    SetupDiDestroyDeviceInfoList(other);
    SetupDiDestroyDeviceInfoList(h);

    /* CM_Open_DevNode_Key on it and on the root. */
    CM_Locate_DevNodeW(&dn, BASIC, 0);
    CM_Locate_DevNodeW(&root, NULL, 0);
    k = cmkey("cm.bd.hw", dn, 0, RegDisposition_OpenExisting, CM_REGISTRY_HARDWARE, 0);
    if (k) {
        key_where("cm.bd.hw", k, BASIC);
        RegCloseKey(k);
    }
    k = cmkey("cm.bd.sw", dn, 0, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 0);
    if (k) {
        key_where("cm.bd.sw", k, BASIC);
        RegCloseKey(k);
    }
    k = cmkey("cm.bd.sw_always", dn, 0, RegDisposition_OpenAlways, CM_REGISTRY_SOFTWARE, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.bd.user", dn, 0, RegDisposition_OpenExisting, CM_REGISTRY_USER, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.bd.config", dn, 0, RegDisposition_OpenExisting, CM_REGISTRY_CONFIG, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.bd.flags8", dn, 0, RegDisposition_OpenExisting, 0x8, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.bd.flags1000", dn, 0, RegDisposition_OpenExisting, 0x1000, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.bd.disp2", dn, 0, 2, CM_REGISTRY_SOFTWARE, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.bd.profile1", dn, 1, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 0);
    if (k)
        RegCloseKey(k);
    cmkey("cm.bd.nullout", dn, 0, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 1);
    k = cmkey("cm.root.hw", root, 0, RegDisposition_OpenExisting, CM_REGISTRY_HARDWARE, 0);
    if (k) {
        key_where("cm.root.hw", k, L"HTREE\\ROOT\\0");
        RegCloseKey(k);
    }
    k = cmkey("cm.root.sw", root, 0, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.root.hw_always", root, 0, RegDisposition_OpenAlways, CM_REGISTRY_HARDWARE, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.root.sw_always", root, 0, RegDisposition_OpenAlways, CM_REGISTRY_SOFTWARE, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.bd.hw_always", dn, 0, RegDisposition_OpenAlways, CM_REGISTRY_HARDWARE, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.dn0.sw", 0, 0, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 0);
    if (k)
        RegCloseKey(k);
    k = cmkey("cm.baddn.sw", 0x7FFFFFF0, 0, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 0);
    if (k)
        RegCloseKey(k);
    /* libvpl's walk: display adapters by class, each opened. */
    {
        wchar_t cls[40];
        ULONG len = 0, n = 0;
        CONFIGRET r;
        WCHAR *list, *p;
        StringFromGUID2(&GUID_DEVCLASS_DISPLAY, cls, 40);
        r = CM_Get_Device_ID_List_SizeW(&len, cls, CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT);
        printf("vpl.size=0x%lx len_gt1=%d\n", r, len > 1);
        list = (WCHAR *)calloc(len + 1, 2);
        r = CM_Get_Device_ID_ListW(cls, list, len, CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT);
        printf("vpl.list=0x%lx\n", r);
        for (p = list; *p && n < 4; p += wcslen(p) + 1, n++) {
            char key[32];
            DEVINST d2 = 0;
            r = CM_Locate_DevNodeW(&d2, p, CM_LOCATE_DEVNODE_NORMAL);
            sprintf(key, "vpl[%lu].sw", n);
            printf("vpl[%lu].locate=0x%lx\n", n, r);
            k = cmkey(key, d2, 0, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 0);
            if (k) {
                key_values(key, k, 1);
                RegCloseKey(k);
            }
        }
        printf("vpl.count=%s\n", bucket(n));
        free(list);
    }
}

/* The root by an empty instance ID. */
static void root(void)
{
    static const wchar_t *ids[] = {L"", L"HTREE\\ROOT\\0", L"htree\\root\\0"};
    HDEVINFO h;
    SP_DEVINFO_DATA d;
    DEVINST dn = 0;
    int i, r;
    DWORD e;
    wchar_t buf[256];
    DWORD need = 0;
    CM_Locate_DevNodeW(&dn, NULL, 0);
    for (i = 0; i < 3; i++) {
        h = SetupDiCreateDeviceInfoList(NULL, NULL);
        d.cbSize = sizeof d;
        SetLastError(0xDEAD);
        r = SetupDiOpenDeviceInfoW(h, ids[i], NULL, 0, &d);
        e = GetLastError();
        printf("root.open[%d]=%d err=0x%lx devices=%lu\n", i, r, e, devices(h));
        if (r) {
            wchar_t g[40];
            StringFromGUID2(&d.ClassGuid, g, 40);
            printf("root.open[%d].devinst_is_dn=%d class=%ls\n", i, d.DevInst == dn, g);
        }
        if (r && i == 0) {
            HKEY k;
            SP_DEVICE_INTERFACE_DATA ifd;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInfoW(h, ids[0], NULL, 0, &d);
            e = GetLastError();
            printf("root.again=%d err=0x%lx devices=%lu\n", r, e, devices(h));
            SetLastError(0xDEAD);
            r = SetupDiGetDeviceInstanceIdW(h, &d, buf, 256, &need);
            e = GetLastError();
            printf("root.instid=%d err=0x%lx need=%lu id=%ls\n", r, e, need, r ? buf : L"");
            prop("root.prop.desc", h, &d, SPDRP_DEVICEDESC, 1);
            prop("root.prop.hwid", h, &d, SPDRP_HARDWAREID, 1);
            prop("root.prop.class", h, &d, SPDRP_CLASS, 1);
            prop("root.prop.classguid", h, &d, SPDRP_CLASSGUID, 1);
            prop("root.prop.driver", h, &d, SPDRP_DRIVER, 1);
            prop("root.prop.mfg", h, &d, SPDRP_MFG, 1);
            prop("root.prop.service", h, &d, SPDRP_SERVICE, 1);
            ifd.cbSize = sizeof ifd;
            SetLastError(0xDEAD);
            r = SetupDiEnumDeviceInterfaces(h, &d, &G_DISPLAY_IF, 0, &ifd);
            e = GetLastError();
            printf("root.enumif=%d err=0x%lx\n", r, e);
            k = devregkey("root.dev", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
            if (k) {
                key_where("root.dev", k, L"HTREE\\ROOT\\0");
                RegCloseKey(k);
            }
            k = devregkey("root.drv", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ);
            if (k)
                RegCloseKey(k);
        }
        SetupDiDestroyDeviceInfoList(h);
    }
    /* In a set of a class. */
    h = SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_SYSTEM, NULL);
    d.cbSize = sizeof d;
    SetLastError(0xDEAD);
    r = SetupDiOpenDeviceInfoW(h, L"", NULL, 0, &d);
    e = GetLastError();
    printf("root.system_set=%d err=0x%lx\n", r, e);
    SetupDiDestroyDeviceInfoList(h);
    /* NULL as the ID. */
    h = SetupDiCreateDeviceInfoList(NULL, NULL);
    d.cbSize = sizeof d;
    SetLastError(0xDEAD);
    r = SetupDiOpenDeviceInfoW(h, NULL, NULL, 0, &d);
    e = GetLastError();
    printf("root.null_id=%d err=0x%lx devices=%lu\n", r, e, devices(h));
    SetupDiDestroyDeviceInfoList(h);
}

/* An EDID block's facts: size, header, checksum, version, extensions. */
static void edid(const char *key, HKEY k)
{
    BYTE buf[1024];
    DWORD type = 0, size = 0;
    LONG r = RegQueryValueExW(k, L"EDID", NULL, &type, NULL, &size);
    printf("%s.edid.query=%ld type=%lu size=%lu\n", key, r, type, size);
    size = sizeof buf;
    r = RegQueryValueExW(k, L"EDID", NULL, &type, buf, &size);
    if (r == ERROR_SUCCESS && size >= 128) {
        static const BYTE header[8] = {0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0};
        BYTE sum = 0;
        int i;
        for (i = 0; i < 128; i++)
            sum += buf[i];
        printf("%s.edid=%ld header=%d checksum0=%d version=%u.%u extensions=%u digital=%d\n", key, r, !memcmp(buf, header, 8), sum == 0, buf[18], buf[19], buf[126], buf[20] >> 7);
    } else {
        printf("%s.edid=%ld size=%lu\n", key, r, size);
    }
}

/* The monitors, as Qt finds them. */
static void monitors(void)
{
    HDEVINFO h;
    SP_DEVICE_INTERFACE_DATA ifd;
    DWORD n = 0, m;
    DWORD flags[] = {DIGCF_DEVICEINTERFACE, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT};
    int f;
    for (f = 0; f < 2; f++) {
        DWORD e;
        SetLastError(0xDEAD);
        h = SetupDiGetClassDevsW(&G_MONITOR_IF, NULL, NULL, flags[f]);
        e = GetLastError();
        printf("mon.set[%d]=%s err=0x%lx devices=%s\n", f, hv(h), e, bucket(devices(h)));
        for (m = 0;; m++) {
            ifd.cbSize = sizeof ifd;
            if (!SetupDiEnumDeviceInterfaces(h, NULL, &G_MONITOR_IF, m, &ifd))
                break;
        }
        printf("mon.set[%d].interfaces=%s end=%lu\n", f, bucket(m), GetLastError());
        if (f == 1)
            n = m;
        SetupDiDestroyDeviceInfoList(h);
    }
    h = SetupDiGetClassDevsW(&GUID_DEVCLASS_MONITOR, NULL, NULL, DIGCF_PRESENT);
    printf("mon.class_present=%s\n", bucket(devices(h)));
    SetupDiDestroyDeviceInfoList(h);
    h = SetupDiGetClassDevsW(NULL, L"DISPLAY", NULL, DIGCF_ALLCLASSES);
    printf("mon.enum_display=%s devices=%s\n", hv(h), bucket(devices(h)));
    SetupDiDestroyDeviceInfoList(h);
    h = SetupDiGetClassDevsW(&GUID_DEVCLASS_MONITOR, L"DISPLAY", NULL, DIGCF_PRESENT);
    printf("mon.enum_display_class=%s devices=%s\n", hv(h), bucket(devices(h)));
    SetupDiDestroyDeviceInfoList(h);
    h = SetupDiGetClassDevsW(NULL, NULL, NULL, DIGCF_ALLCLASSES | DIGCF_DEVICEINTERFACE | DIGCF_PRESENT);
    for (m = 0;; m++) {
        ifd.cbSize = sizeof ifd;
        if (!SetupDiEnumDeviceInterfaces(h, NULL, &G_MONITOR_IF, m, &ifd))
            break;
    }
    printf("mon.allclasses_interfaces=%s\n", bucket(m));
    SetupDiDestroyDeviceInfoList(h);
    {
        wchar_t cls[40];
        ULONG len = 0;
        CONFIGRET r;
        StringFromGUID2(&GUID_DEVCLASS_MONITOR, cls, 40);
        r = CM_Get_Device_ID_List_SizeW(&len, cls, CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT);
        printf("mon.cm_class=0x%lx len_gt1=%d\n", r, len > 1);
        r = CM_Get_Device_ID_List_SizeW(&len, L"DISPLAY", CM_GETIDLIST_FILTER_ENUMERATOR);
        printf("mon.cm_enum_display=0x%lx len_gt1=%d\n", r, len > 1);
    }

    /* Qt's walk, on the first: the interface, its detail, the device's
     * key and its EDID. */
    h = SetupDiGetClassDevsW(&G_MONITOR_IF, NULL, NULL, DIGCF_DEVICEINTERFACE);
    for (m = 0; m < n && m < 2; m++) {
        BYTE store[2048];
        SP_DEVICE_INTERFACE_DETAIL_DATA_W *detail = (SP_DEVICE_INTERFACE_DETAIL_DATA_W *)store;
        SP_DEVINFO_DATA d;
        DWORD need = 0, e;
        int r;
        wchar_t id[512], want[600], *c;
        char key[32];
        HKEY k;
        DEVINST parent = 0;
        ULONG st = 0, pr = 0;
        sprintf(key, "mon[%lu]", m);
        ifd.cbSize = sizeof ifd;
        if (!SetupDiEnumDeviceInterfaces(h, NULL, &G_MONITOR_IF, m, &ifd))
            break;
        printf("%s.flags=0x%lx\n", key, ifd.Flags);
        SetLastError(0xDEAD);
        r = SetupDiGetDeviceInterfaceDetailW(h, &ifd, NULL, 0, &need, NULL);
        e = GetLastError();
        printf("%s.detail.query=%d err=%lu\n", key, r, e);
        detail->cbSize = sizeof *detail;
        d.cbSize = sizeof d;
        r = SetupDiGetDeviceInterfaceDetailW(h, &ifd, detail, sizeof store, NULL, &d);
        if (!r)
            continue;
        SetupDiGetDeviceInstanceIdW(h, &d, id, 512, NULL);
        id_shape(key, id);
        /* The path: `\\?\`, the instance ID in lower case with `#`, `#` and the class. */
        swprintf(want, 600, L"\\\\?\\%ls#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}", id);
        for (c = want; *c; c++) {
            if (*c == L'\\' && c > want + 3)
                *c = L'#';
            *c = towlower(*c);
        }
        printf("%s.path_rule=%d path_lower=%d need_rule=%d\n", key, !wcscmp(detail->DevicePath, want), !_wcsicmp(detail->DevicePath, want),
               need == 4 + 2 * (wcslen(detail->DevicePath) + 1));
        {
            wchar_t g[40];
            StringFromGUID2(&d.ClassGuid, g, 40);
            printf("%s.class=%ls\n", key, g);
        }
        prop("mon.prop.desc", h, &d, SPDRP_DEVICEDESC, 1);
        prop("mon.prop.friendly", h, &d, SPDRP_FRIENDLYNAME, 0);
        prop("mon.prop.class", h, &d, SPDRP_CLASS, 1);
        prop("mon.prop.classguid", h, &d, SPDRP_CLASSGUID, 1);
        prop("mon.prop.mfg", h, &d, SPDRP_MFG, 1);
        prop("mon.prop.service", h, &d, SPDRP_SERVICE, 1);
        prop("mon.prop.driver", h, &d, SPDRP_DRIVER, 1);
        prop("mon.prop.hwid", h, &d, SPDRP_HARDWAREID, 0);
        prop("mon.prop.compat", h, &d, SPDRP_COMPATIBLEIDS, 1);
        prop("mon.prop.enumerator", h, &d, SPDRP_ENUMERATOR_NAME, 1);
        {
            BYTE buf[1024];
            DWORD type = 0, size = 0;
            if (SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_HARDWAREID, &type, buf, sizeof buf, &size)) {
                wchar_t *p;
                int i = 0;
                for (p = (wchar_t *)buf; *p && i < 4; p += wcslen(p) + 1, i++) {
                    wchar_t *slash = wcschr(p, L'\\');
                    printf("mon.hwid[%d].prefix=%.*ls rest_len=%d\n", i, slash ? (int)(slash - p) : 0, p, slash ? (int)wcslen(slash + 1) : 0);
                }
            }
        }
        k = devregkey("mon.dev", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
        if (k) {
            key_where("mon.dev", k, id);
            key_values("mon.dev", k, 1);
            edid("mon.dev", k);
            RegCloseKey(k);
        }
        k = devregkey("mon.drv", h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DRV, KEY_READ);
        if (k) {
            key_where("mon.drv", k, id);
            key_values("mon.drv", k, 1);
            key_texts("mon.drv", k);
            RegCloseKey(k);
        }
        /* CFGMGR32: the device, its keys, its parent. */
        {
            DEVINST dn = 0;
            CONFIGRET cr = CM_Locate_DevNodeW(&dn, id, 0);
            printf("mon.cm.locate=0x%lx\n", cr);
            k = cmkey("mon.cm.hw", dn, 0, RegDisposition_OpenExisting, CM_REGISTRY_HARDWARE, 0);
            if (k) {
                key_where("mon.cm.hw", k, id);
                RegCloseKey(k);
            }
            k = cmkey("mon.cm.sw", dn, 0, RegDisposition_OpenExisting, CM_REGISTRY_SOFTWARE, 0);
            if (k)
                RegCloseKey(k);
            cr = CM_Get_DevNode_Status(&st, &pr, dn, 0);
            printf("mon.cm.status=0x%lx status=0x%lx problem=%lu\n", cr, st, pr);
            cr = CM_Get_Parent(&parent, dn, 0);
            {
                wchar_t pid[256] = L"";
                CM_Get_Device_IDW(parent, pid, 256, 0);
                printf("mon.cm.parent=0x%lx parent_is_basicdisplay=%d\n", cr, !_wcsicmp(pid, BASIC));
            }
            {
                DEVINST child = 0;
                cr = CM_Get_Child(&child, dn, 0);
                printf("mon.cm.child=0x%lx\n", cr);
            }
        }
        /* CFGMGR32's interface list: SETUPAPI's path in the registry's case? */
        {
            ULONG len = 0;
            WCHAR *list;
            CM_Get_Device_Interface_List_SizeW(&len, (GUID *)&G_MONITOR_IF, NULL, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
            list = (WCHAR *)calloc(len + 1, 2);
            CM_Get_Device_Interface_ListW((GUID *)&G_MONITOR_IF, NULL, list, len, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
            printf("mon.cm.iflist_same_icase=%d same_case=%d\n", !_wcsicmp(list, detail->DevicePath), !wcscmp(list, detail->DevicePath));
            free(list);
        }
        /* Opening the interface by its path: into the set it is in (Qt's
         * DIODI_NO_ADD), into an empty set with and without the flag. */
        {
            SP_DEVICE_INTERFACE_DATA o;
            HDEVINFO empty;
            o.cbSize = sizeof o;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(h, detail->DevicePath, DIODI_NO_ADD, &o);
            e = GetLastError();
            printf("mon.openif.noadd_in_set=%d err=0x%lx flags=0x%lx devices=%s same_reserved=%d\n", r, e, r ? o.Flags : 0, bucket(devices(h)), o.Reserved == ifd.Reserved);
            empty = SetupDiCreateDeviceInfoList(NULL, NULL);
            o.cbSize = sizeof o;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(empty, detail->DevicePath, DIODI_NO_ADD, &o);
            e = GetLastError();
            printf("mon.openif.noadd_empty=%d err=0x%lx devices=%lu\n", r, e, devices(empty));
            if (r) {
                SP_DEVINFO_DATA d2;
                d2.cbSize = sizeof d2;
                SetLastError(0xDEAD);
                r = SetupDiGetDeviceInterfaceDetailW(empty, &o, NULL, 0, &need, &d2);
                e = GetLastError();
                printf("mon.openif.noadd_empty.detail=%d err=%lu\n", r, e);
            }
            o.cbSize = sizeof o;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(empty, detail->DevicePath, 0, &o);
            e = GetLastError();
            printf("mon.openif.add_empty=%d err=0x%lx devices=%lu\n", r, e, devices(empty));
            o.cbSize = sizeof o;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(empty, detail->DevicePath, 2, &o);
            e = GetLastError();
            printf("mon.openif.flag2=%d err=0x%lx\n", r, e);
            SetupDiDestroyDeviceInfoList(empty);
            empty = SetupDiCreateDeviceInfoList(NULL, NULL);
            o.cbSize = sizeof o;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(empty, BASIC_PATH, DIODI_NO_ADD, &o);
            e = GetLastError();
            printf("bd.openif.noadd_empty=%d err=0x%lx devices=%lu\n", r, e, devices(empty));
            SetupDiDestroyDeviceInfoList(empty);
        }
        /* EnumDisplayDevices' monitor of the first display, by interface name. */
        if (m == 0) {
            DISPLAY_DEVICEW dd;
            DWORD i;
            for (i = 0; i < 4; i++) {
                DISPLAY_DEVICEW mon;
                dd.cb = sizeof dd;
                if (!EnumDisplayDevicesW(NULL, i, &dd, 0))
                    break;
                if (!(dd.StateFlags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP))
                    continue;
                mon.cb = sizeof mon;
                r = EnumDisplayDevicesW(dd.DeviceName, 0, &mon, EDD_GET_DEVICE_INTERFACE_NAME);
                printf("edd.monitor=%d id_is_path_icase=%d\n", r, r && !_wcsicmp(mon.DeviceID, detail->DevicePath));
                break;
            }
        }
    }
    SetupDiDestroyDeviceInfoList(h);
}

int main(void)
{
    pNtQueryKey = (NtQueryKey_t)GetProcAddress(GetModuleHandleW(L"ntdll.dll"), "NtQueryKey");
    printf("arch=%s\n", sizeof(void *) == 8 ? "x64" : "x86");
    printf("sizeof.SP_DEVINFO_DATA=%u\n", (unsigned)sizeof(SP_DEVINFO_DATA));
    basic_keys();
    root();
    monitors();
    printf("done=1\n");
    return 0;
}
