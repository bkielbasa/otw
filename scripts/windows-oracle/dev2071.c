/* How SETUPAPI's device information sets and CFGMGR32's device lists
 * answer (#2071): OBS Studio 33.0.3 asks for a class's devices and their
 * interfaces at start.
 *
 * Prints KEY=VALUE lines of return values, last errors, CONFIGRETs,
 * counts and sizes only: never a device's name, hardware ID or instance
 * path (the runner's own). Built x86 and x64 (structure sizes differ).
 *
 *   cl /nologo /W3 /MT dev2071.c setupapi.lib cfgmgr32.lib advapi32.lib
 */
#include <windows.h>
#include <initguid.h>
#include <setupapi.h>
#include <cfgmgr32.h>
#include <devguid.h>
#include <stdio.h>

/* A class and an interface no machine has. */
DEFINE_GUID(G_UNKNOWN, 0x2071d00d, 0x0123, 0x4567, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67);
/* GUID_DEVINTERFACE_DISK: every runner has a disk. */
DEFINE_GUID(G_DISK_IF, 0x53f56307, 0xb6bf, 0x11d0, 0x94, 0xf2, 0x00, 0xa0, 0xc9, 0x1e, 0xfb, 0x8b);
/* GUID_DEVINTERFACE_DISPLAY_ADAPTER */
DEFINE_GUID(G_DISPLAY_IF, 0x5b45201d, 0xf2f2, 0x4f3b, 0x85, 0xbb, 0x30, 0xff, 0x1f, 0x95, 0x35, 0x99);
/* KSCATEGORY_VIDEO_CAMERA, KSCATEGORY_CAPTURE */
DEFINE_GUID(G_CAMERA_IF, 0xe5323777, 0xf976, 0x4f5b, 0x9b, 0x55, 0xb9, 0x46, 0x99, 0xc4, 0x6e, 0x44);
DEFINE_GUID(G_CAPTURE_IF, 0x65e8773d, 0x8f56, 0x11d0, 0xa3, 0xb9, 0x00, 0xa0, 0xc9, 0x22, 0x31, 0x96);
/* GUID_DEVINTERFACE_HID */
DEFINE_GUID(G_HID_IF, 0x4d1e55b2, 0xf16f, 0x11cf, 0x88, 0xcb, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30);

#define BAD ((HDEVINFO)(LONG_PTR)-1)

static const char *hv(HDEVINFO h)
{
    if (h == BAD)
        return "INVALID_HANDLE_VALUE";
    if (h == NULL)
        return "NULL";
    return "set";
}

/* Devices and interfaces of `guid` in `set`, counted; the error that ends each. */
static void count(const char *key, HDEVINFO set, const GUID *guid)
{
    SP_DEVINFO_DATA d;
    SP_DEVICE_INTERFACE_DATA i;
    DWORD n = 0, m = 0, e1, e2 = 0;
    for (;;) {
        d.cbSize = sizeof d;
        if (!SetupDiEnumDeviceInfo(set, n, &d))
            break;
        n++;
    }
    e1 = GetLastError();
    if (guid) {
        for (;;) {
            i.cbSize = sizeof i;
            if (!SetupDiEnumDeviceInterfaces(set, NULL, guid, m, &i))
                break;
            m++;
        }
        e2 = GetLastError();
    }
    printf("%s.devices=%s end=%lu\n", key, n ? (n > 3 ? "many" : (n == 1 ? "1" : "2-3")) : "0", e1);
    if (guid)
        printf("%s.interfaces=%s end=%lu\n", key, m ? (m > 3 ? "many" : (m == 1 ? "1" : "2-3")) : "0", e2);
}

static void classdevs(const char *key, const GUID *g, const char *enumA, DWORD flags, const GUID *ifguid)
{
    HDEVINFO h;
    wchar_t enumW[64];
    char k2[96];
    SetLastError(0xDEAD);
    h = SetupDiGetClassDevsA(g, enumA, NULL, flags);
    printf("%s.A=%s err=%lu\n", key, hv(h), GetLastError());
    if (h != BAD && h != NULL) {
        sprintf(k2, "%s.A", key);
        count(k2, h, ifguid);
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiDestroyDeviceInfoList(h)); DWORD e_ = GetLastError();
          printf("%s.A.destroy=%d err=%lu\n", key, r_, e_); }
    }
    if (enumA)
        MultiByteToWideChar(CP_ACP, 0, enumA, -1, enumW, 64);
    SetLastError(0xDEAD);
    h = SetupDiGetClassDevsW(g, enumA ? enumW : NULL, NULL, flags);
    printf("%s.W=%s err=%lu\n", key, hv(h), GetLastError());
    if (h != BAD && h != NULL) {
        sprintf(k2, "%s.W", key);
        count(k2, h, ifguid);
        SetupDiDestroyDeviceInfoList(h);
    }
}

static void sets(void)
{
    classdevs("unknown.0", &G_UNKNOWN, NULL, 0, &G_UNKNOWN);
    classdevs("unknown.present", &G_UNKNOWN, NULL, DIGCF_PRESENT, &G_UNKNOWN);
    classdevs("unknown.interface", &G_UNKNOWN, NULL, DIGCF_DEVICEINTERFACE, &G_UNKNOWN);
    classdevs("unknown.interface_present", &G_UNKNOWN, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_UNKNOWN);
    classdevs("unknown.allclasses", &G_UNKNOWN, NULL, DIGCF_ALLCLASSES, NULL);
    classdevs("unknown.profile", &G_UNKNOWN, NULL, DIGCF_PROFILE, NULL);
    classdevs("unknown.default", &G_UNKNOWN, NULL, DIGCF_DEFAULT, NULL);
    classdevs("unknown.badflag", &G_UNKNOWN, NULL, 0x100, NULL);
    classdevs("null.0", NULL, NULL, 0, NULL);
    classdevs("null.present", NULL, NULL, DIGCF_PRESENT, NULL);
    classdevs("null.interface", NULL, NULL, DIGCF_DEVICEINTERFACE, NULL);
    classdevs("null.interface_present", NULL, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, NULL);
    classdevs("null.allclasses", NULL, NULL, DIGCF_ALLCLASSES, NULL);
    classdevs("null.allclasses_present", NULL, NULL, DIGCF_ALLCLASSES | DIGCF_PRESENT, NULL);
    classdevs("null.allclasses_interface", NULL, NULL, DIGCF_ALLCLASSES | DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_DISK_IF);
    classdevs("null.allclasses_interface_unknown", NULL, NULL, DIGCF_ALLCLASSES | DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_UNKNOWN);
    classdevs("enum_root.allclasses", NULL, "ROOT", DIGCF_ALLCLASSES, NULL);
    classdevs("enum_nosuch.allclasses", NULL, "NOSUCHENUM", DIGCF_ALLCLASSES, NULL);
    classdevs("enum_nosuch.allclasses_present", NULL, "NOSUCHENUM", DIGCF_ALLCLASSES | DIGCF_PRESENT, NULL);
    classdevs("enum_nosuchid.allclasses", NULL, "ROOT\\NOSUCH\\0000", DIGCF_ALLCLASSES, NULL);
    classdevs("enum_nosuch.unknown", &G_UNKNOWN, "NOSUCHENUM", 0, NULL);
    classdevs("enum_nosuch.unknown_interface", &G_UNKNOWN, "NOSUCHENUM", DIGCF_DEVICEINTERFACE, &G_UNKNOWN);
    classdevs("enum_empty.allclasses", NULL, "", DIGCF_ALLCLASSES, NULL);
    classdevs("disk_if.interface_present", &G_DISK_IF, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_DISK_IF);
    classdevs("display_if.interface_present", &G_DISPLAY_IF, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_DISPLAY_IF);
    classdevs("camera_if.interface_present", &G_CAMERA_IF, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_CAMERA_IF);
    classdevs("capture_if.interface_present", &G_CAPTURE_IF, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_CAPTURE_IF);
    classdevs("hid_if.interface_present", &G_HID_IF, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, &G_HID_IF);
    classdevs("display_class.present", &GUID_DEVCLASS_DISPLAY, NULL, DIGCF_PRESENT, NULL);
    classdevs("media_class.present", &GUID_DEVCLASS_MEDIA, NULL, DIGCF_PRESENT, NULL);
    classdevs("camera_class.present", &GUID_DEVCLASS_CAMERA, NULL, DIGCF_PRESENT, NULL);
    classdevs("image_class.present", &GUID_DEVCLASS_IMAGE, NULL, DIGCF_PRESENT, NULL);
    classdevs("bluetooth_class.present", &GUID_DEVCLASS_BLUETOOTH, NULL, DIGCF_PRESENT, NULL);
    classdevs("bluetooth_class.0", &GUID_DEVCLASS_BLUETOOTH, NULL, 0, NULL);
}

/* SetupDiEnumDeviceInfo / SetupDiEnumDeviceInterfaces on a set with `cb`. */
static void enum_sizes(const char *key, HDEVINFO set, const GUID *g)
{
    static const DWORD sizes[] = {0, 1, 24, 28, 32, 36, 64};
    BYTE buf[128];
    int i;
    for (i = 0; i < (int)(sizeof sizes / sizeof sizes[0]); i++) {
        ZeroMemory(buf, sizeof buf);
        *(DWORD *)buf = sizes[i];
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiEnumDeviceInfo(set, 0, (SP_DEVINFO_DATA *)buf)); DWORD e_ = GetLastError();
          printf("%s.enuminfo.cb%lu=%d err=%lu\n", key, sizes[i], r_, e_); }
        ZeroMemory(buf, sizeof buf);
        *(DWORD *)buf = sizes[i];
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiEnumDeviceInterfaces(set, NULL, g, 0, (SP_DEVICE_INTERFACE_DATA *)buf)); DWORD e_ = GetLastError();
          printf("%s.enumif.cb%lu=%d err=%lu\n", key, sizes[i], r_, e_); }
    }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiEnumDeviceInfo(set, 0, NULL)); DWORD e_ = GetLastError();
      printf("%s.enuminfo.null=%d err=%lu\n", key, r_, e_); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiEnumDeviceInterfaces(set, NULL, g, 0, NULL)); DWORD e_ = GetLastError();
      printf("%s.enumif.null=%d err=%lu\n", key, r_, e_); }
    {
        SP_DEVICE_INTERFACE_DATA ifd;
        ifd.cbSize = sizeof ifd;
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiEnumDeviceInterfaces(set, NULL, NULL, 0, &ifd)); DWORD e_ = GetLastError();
          printf("%s.enumif.nullguid=%d err=%lu\n", key, r_, e_); }
        ifd.cbSize = sizeof ifd;
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiEnumDeviceInterfaces(set, NULL, g, 5000, &ifd)); DWORD e_ = GetLastError();
          printf("%s.enumif.index5=%d err=%lu\n", key, r_, e_); }
    }
}

static void empty_sets(void)
{
    HDEVINFO h;
    SP_DEVINFO_DATA d;
    printf("sizeof.SP_DEVINFO_DATA=%u\n", (unsigned)sizeof(SP_DEVINFO_DATA));
    printf("sizeof.SP_DEVICE_INTERFACE_DATA=%u\n", (unsigned)sizeof(SP_DEVICE_INTERFACE_DATA));
    printf("sizeof.SP_DEVICE_INTERFACE_DETAIL_DATA_A=%u\n", (unsigned)sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_A));
    printf("sizeof.SP_DEVICE_INTERFACE_DETAIL_DATA_W=%u\n", (unsigned)sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W));

    h = SetupDiGetClassDevsW(&G_UNKNOWN, NULL, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT);
    enum_sizes("empty_if", h, &G_UNKNOWN);
    SetupDiDestroyDeviceInfoList(h);

    h = SetupDiGetClassDevsW(&G_DISK_IF, NULL, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT);
    enum_sizes("disk_if", h, &G_DISK_IF);
    SetupDiDestroyDeviceInfoList(h);

    enum_sizes("invalid", BAD, &G_UNKNOWN);
    enum_sizes("nullset", NULL, &G_UNKNOWN);

    SetLastError(0xDEAD);
    h = SetupDiCreateDeviceInfoList(NULL, NULL);
    printf("create.null=%s err=%lu\n", hv(h), GetLastError());
    count("create.null", h, &G_UNKNOWN);
    {
        GUID cls = {0};
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceInfoListClass(h, &cls)); DWORD e_ = GetLastError();
          printf("create.null.classinfo=%d err=%lu nullguid=%d\n", r_, e_, IsEqualGUID(&cls, &GUID_NULL)); }
    }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiDestroyDeviceInfoList(h)); DWORD e_ = GetLastError();
      printf("create.null.destroy=%d err=%lu\n", r_, e_); }
    SetLastError(0xDEAD);
    h = SetupDiCreateDeviceInfoList(&G_UNKNOWN, NULL);
    printf("create.unknown=%s err=%lu\n", hv(h), GetLastError());
    {
        GUID cls = {0};
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceInfoListClass(h, &cls)); DWORD e_ = GetLastError();
          printf("create.unknown.classinfo=%d err=%lu same=%d\n", r_, e_, IsEqualGUID(&cls, &G_UNKNOWN)); }
    }
    SetupDiDestroyDeviceInfoList(h);
    SetLastError(0xDEAD);
    h = SetupDiCreateDeviceInfoListExW(NULL, NULL, NULL, NULL);
    printf("createexw.null=%s err=%lu\n", hv(h), GetLastError());
    SetupDiDestroyDeviceInfoList(h);
    SetLastError(0xDEAD);
    h = SetupDiGetClassDevsExW(&G_UNKNOWN, NULL, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, NULL, NULL, NULL);
    printf("classdevsexw.unknown=%s err=%lu\n", hv(h), GetLastError());
    count("classdevsexw.unknown", h, &G_UNKNOWN);
    SetupDiDestroyDeviceInfoList(h);
    SetLastError(0xDEAD);
    h = SetupDiGetClassDevsExA(&G_UNKNOWN, NULL, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT, NULL, NULL, NULL);
    printf("classdevsexa.unknown=%s err=%lu\n", hv(h), GetLastError());
    SetupDiDestroyDeviceInfoList(h);

    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiDestroyDeviceInfoList(BAD)); DWORD e_ = GetLastError();
      printf("destroy.invalid=%d err=%lu\n", r_, e_); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiDestroyDeviceInfoList(NULL)); DWORD e_ = GetLastError();
      printf("destroy.null=%d err=%lu\n", r_, e_); }
    {
        /* A pointer to memory that is no set. */
        static BYTE junk[256];
        BOOL r = 0;
        DWORD e = 0;
        SetLastError(0xDEAD);
        __try {
            r = SetupDiDestroyDeviceInfoList((HDEVINFO)junk);
            e = GetLastError();
            printf("destroy.junk=%d err=%lu\n", r, e);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("destroy.junk=exception 0x%08lx\n", GetExceptionCode());
        }
    }

    /* Registry properties: on an empty set, an invalid set. */
    {
        BYTE buf[512];
        DWORD type = 0xDEAD, size = 0xDEAD;
        h = SetupDiCreateDeviceInfoList(NULL, NULL);
        ZeroMemory(&d, sizeof d);
        d.cbSize = sizeof d;
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_DEVICEDESC, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
          printf("prop.empty_set.W=%d err=%lu type=%lu size=%lu\n", r_, e_, type, size); }
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceRegistryPropertyA(h, &d, SPDRP_DEVICEDESC, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
          printf("prop.empty_set.A=%d err=%lu\n", r_, e_); }
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, NULL, SPDRP_DEVICEDESC, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
          printf("prop.empty_set.nulldata=%d err=%lu\n", r_, e_); }
        SetupDiDestroyDeviceInfoList(h);
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(BAD, &d, SPDRP_DEVICEDESC, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
          printf("prop.invalid_set=%d err=%lu\n", r_, e_); }
    }
}

/* A real device's properties and a real interface's detail (disks). */
static void real_disk(void)
{
    HDEVINFO h = SetupDiGetClassDevsW(&G_DISK_IF, NULL, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT);
    SP_DEVICE_INTERFACE_DATA ifd;
    SP_DEVINFO_DATA d;
    BYTE buf[4096];
    DWORD need = 0xDEAD, type, size, cb;
    static const DWORD cbs[] = {0, 4, 5, 6, 8, 12};
    int i;
    ifd.cbSize = sizeof ifd;
    if (!SetupDiEnumDeviceInterfaces(h, NULL, &G_DISK_IF, 0, &ifd)) {
        printf("disk=none err=%lu\n", GetLastError());
        return;
    }
    printf("disk.ifd.flags=0x%lx reserved_nonzero=%d sameguid=%d\n", ifd.Flags, ifd.Reserved != 0, IsEqualGUID(&ifd.InterfaceClassGuid, &G_DISK_IF));
    /* The two-call size protocol. */
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, NULL, 0, &need, NULL)); DWORD e_ = GetLastError();
      printf("detail.W.size_query=%d err=%lu\n", r_, e_); }
    printf("detail.W.need_minus_cb=%ld even=%d\n", (long)need - (long)sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W), (int)(need % 2 == 0));
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, NULL, 100, &need, NULL)); DWORD e_ = GetLastError();
      printf("detail.W.nullbuf_size=%d err=%lu\n", r_, e_); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, NULL, 0, NULL, NULL)); DWORD e_ = GetLastError();
      printf("detail.W.nullneed_nullbuf=%d err=%lu\n", r_, e_); }
    for (i = 0; i < (int)(sizeof cbs / sizeof cbs[0]); i++) {
        ZeroMemory(buf, sizeof buf);
        ((SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf)->cbSize = cbs[i];
        cb = 0xDEAD;
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, (SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf, need, &cb, NULL)); DWORD e_ = GetLastError();
          printf("detail.W.cb%lu=%d err=%lu\n", cbs[i], r_, e_); }
        ZeroMemory(buf, sizeof buf);
        ((SP_DEVICE_INTERFACE_DETAIL_DATA_A *)buf)->cbSize = cbs[i];
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceInterfaceDetailA(h, &ifd, (SP_DEVICE_INTERFACE_DETAIL_DATA_A *)buf, sizeof buf, &cb, NULL)); DWORD e_ = GetLastError();
          printf("detail.A.cb%lu=%d err=%lu\n", cbs[i], r_, e_); }
    }
    ZeroMemory(buf, sizeof buf);
    ((SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf)->cbSize = sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W);
    cb = 0xDEAD;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, (SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf, need, &cb, NULL)); DWORD e_ = GetLastError();
      printf("detail.W.exact=%d err=%lu cb_same=%d\n", r_, e_, cb == need); }
    printf("detail.W.path_prefix=%.4ls pathlen_plus=%ld\n", ((SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf)->DevicePath,
           (long)need - (long)(offsetof(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath) + 2 * (wcslen(((SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf)->DevicePath) + 1)));
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, (SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf, need - 2, &cb, NULL)); DWORD e_ = GetLastError();
      printf("detail.W.short=%d err=%lu\n", r_, e_); }
    ZeroMemory(buf, sizeof buf);
    ((SP_DEVICE_INTERFACE_DETAIL_DATA_A *)buf)->cbSize = sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_A);
    need = 0xDEAD;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailA(h, &ifd, NULL, 0, &need, NULL)); DWORD e_ = GetLastError();
      printf("detail.A.size_query=%d err=%lu\n", r_, e_); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailA(h, &ifd, (SP_DEVICE_INTERFACE_DETAIL_DATA_A *)buf, need, &cb, NULL)); DWORD e_ = GetLastError();
      printf("detail.A.exact=%d err=%lu\n", r_, e_); }
    printf("detail.A.pathlen_plus=%ld\n", (long)need - (long)(offsetof(SP_DEVICE_INTERFACE_DETAIL_DATA_A, DevicePath) + strlen(((SP_DEVICE_INTERFACE_DETAIL_DATA_A *)buf)->DevicePath) + 1));
    /* With the device's SP_DEVINFO_DATA out. */
    ZeroMemory(&d, sizeof d);
    d.cbSize = sizeof d;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, NULL, 0, &need, &d)); DWORD e_ = GetLastError();
      printf("detail.W.devinfo_sizequery=%d err=%lu devinst_nonzero=%d class_disk=%d\n", r_, e_, d.DevInst != 0, IsEqualGUID(&d.ClassGuid, &GUID_DEVCLASS_DISKDRIVE)); }
    d.cbSize = 0;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceInterfaceDetailW(h, &ifd, NULL, 0, &need, &d)); DWORD e_ = GetLastError();
      printf("detail.W.devinfo_cb0=%d err=%lu\n", r_, e_); }
    /* The device: properties. */
    ZeroMemory(&d, sizeof d);
    d.cbSize = sizeof d;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiEnumDeviceInfo(h, 0, &d)); DWORD e_ = GetLastError();
      printf("disk.enuminfo0=%d err=%lu\n", r_, e_); }
    type = size = 0xDEAD;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_DEVICEDESC, &type, NULL, 0, &size)); DWORD e_ = GetLastError();
      printf("prop.W.desc.query=%d err=%lu type=%lu size_even=%d\n", r_, e_, type, (int)(size % 2 == 0)); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_DEVICEDESC, &type, buf, 0, &size)); DWORD e_ = GetLastError();
      printf("prop.W.desc.buf_nonnull_0=%d err=%lu\n", r_, e_); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_DEVICEDESC, &type, NULL, 100, &size)); DWORD e_ = GetLastError();
      printf("prop.W.desc.nullbuf_size=%d err=%lu\n", r_, e_); }
    {
        DWORD s2 = 0;
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_DEVICEDESC, &type, buf, sizeof buf, &s2)); DWORD e_ = GetLastError();
          printf("prop.W.desc.full=%d err=%lu terminated=%d\n", r_, e_, s2 >= 2 && buf[s2 - 1] == 0 && buf[s2 - 2] == 0); }
        SetLastError(0xDEAD);
        { int r_ = (int)(SetupDiGetDeviceRegistryPropertyA(h, &d, SPDRP_DEVICEDESC, &type, NULL, 0, &s2)); DWORD e_ = GetLastError();
          printf("prop.A.desc.query=%d err=%lu\n", r_, e_); }
        printf("prop.A.desc.size_vs_W=%ld\n", (long)s2 * 2 - (long)size);
    }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_HARDWAREID, &type, NULL, 0, &size)); DWORD e_ = GetLastError();
      printf("prop.W.hwid.query=%d err=%lu type=%lu\n", r_, e_, type); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_UI_NUMBER_DESC_FORMAT, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
      printf("prop.W.0x1D_absent=%d err=%lu\n", r_, e_); }
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, 0x100, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
      printf("prop.W.0x100_bad=%d err=0x%lx\n", r_, e_); }
    d.cbSize = 0;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_DEVICEDESC, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
      printf("prop.W.cb0=%d err=%lu\n", r_, e_); }
    d.cbSize = sizeof d;
    d.DevInst = 0x7FFFFFF0;
    SetLastError(0xDEAD);
    { int r_ = (int)(SetupDiGetDeviceRegistryPropertyW(h, &d, SPDRP_DEVICEDESC, &type, buf, sizeof buf, &size)); DWORD e_ = GetLastError();
      printf("prop.W.baddevinst=%d err=0x%lx\n", r_, e_); }
    SetupDiDestroyDeviceInfoList(h);
}

static void cm(void)
{
    ULONG len = 0xDEAD;
    CONFIGRET r;
    DEVINST dn = 0xDEAD;
    wchar_t buf[256];
    WCHAR *big;
    GUID g = G_UNKNOWN;

    r = CM_Get_Device_ID_List_SizeW(&len, NULL, CM_GETIDLIST_FILTER_NONE);
    printf("cm.idlist_size.none=0x%lx len_nonzero=%d\n", r, len > 1);
    len = 0xDEAD;
    r = CM_Get_Device_ID_List_SizeW(&len, L"NOSUCHENUM", CM_GETIDLIST_FILTER_ENUMERATOR);
    printf("cm.idlist_size.enum_nosuch=0x%lx len=%lu\n", r, len);
    len = 0xDEAD;
    r = CM_Get_Device_ID_List_SizeW(&len, L"{2071d00d-0123-4567-89ab-cdef01234567}", CM_GETIDLIST_FILTER_CLASS);
    printf("cm.idlist_size.class_unknown=0x%lx len=%lu\n", r, len);
    len = 0xDEAD;
    r = CM_Get_Device_ID_List_SizeW(&len, L"{2071d00d-0123-4567-89ab-cdef01234567}", CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT);
    printf("cm.idlist_size.class_unknown_present=0x%lx len=%lu\n", r, len);
    len = 0xDEAD;
    r = CM_Get_Device_ID_List_SizeW(&len, L"NOSUCHENUM\\X\\0", CM_GETIDLIST_FILTER_SERVICE);
    printf("cm.idlist_size.service_nosuch=0x%lx len=%lu\n", r, len);
    r = CM_Get_Device_ID_List_SizeW(NULL, NULL, 0);
    printf("cm.idlist_size.nullout=0x%lx\n", r);
    len = 0xDEAD;
    r = CM_Get_Device_ID_List_SizeA(&len, "NOSUCHENUM", CM_GETIDLIST_FILTER_ENUMERATOR);
    printf("cm.idlist_size.A.enum_nosuch=0x%lx len=%lu\n", r, len);
    buf[0] = buf[1] = 0x55;
    r = CM_Get_Device_ID_ListW(L"{2071d00d-0123-4567-89ab-cdef01234567}", buf, 256, CM_GETIDLIST_FILTER_CLASS);
    printf("cm.idlist.class_unknown=0x%lx first=%u second=%u\n", r, buf[0], buf[1]);
    r = CM_Get_Device_ID_ListW(NULL, buf, 2, CM_GETIDLIST_FILTER_NONE);
    printf("cm.idlist.small=0x%lx\n", r);
    r = CM_Get_Device_ID_List_SizeW(&len, NULL, CM_GETIDLIST_FILTER_NONE);
    big = (WCHAR *)calloc(len, 2);
    r = CM_Get_Device_ID_ListW(NULL, big, len, CM_GETIDLIST_FILTER_NONE);
    printf("cm.idlist.full=0x%lx\n", r);
    free(big);

    len = 0xDEAD;
    r = CM_Get_Device_Interface_List_SizeW(&len, &g, NULL, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    printf("cm.iflist_size.unknown=0x%lx len=%lu\n", r, len);
    len = 0xDEAD;
    r = CM_Get_Device_Interface_List_SizeW(&len, &g, NULL, CM_GET_DEVICE_INTERFACE_LIST_ALL_DEVICES);
    printf("cm.iflist_size.unknown_all=0x%lx len=%lu\n", r, len);
    len = 0xDEAD;
    r = CM_Get_Device_Interface_List_SizeA(&len, &g, NULL, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    printf("cm.iflist_size.A.unknown=0x%lx len=%lu\n", r, len);
    buf[0] = buf[1] = 0x55;
    r = CM_Get_Device_Interface_ListW(&g, NULL, buf, 256, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    printf("cm.iflist.unknown=0x%lx first=%u second=%u\n", r, buf[0], buf[1]);
    r = CM_Get_Device_Interface_ListW(&g, NULL, buf, 0, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    printf("cm.iflist.unknown_len0=0x%lx\n", r);
    len = 0xDEAD;
    r = CM_Get_Device_Interface_List_SizeW(&len, (GUID *)&G_DISK_IF, NULL, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    printf("cm.iflist_size.disk=0x%lx len_gt1=%d\n", r, len > 1);
    r = CM_Get_Device_Interface_ListW((GUID *)&G_DISK_IF, NULL, buf, 1, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    printf("cm.iflist.disk_len1=0x%lx\n", r);
    len = 0xDEAD;
    r = CM_Get_Device_Interface_List_SizeW(&len, &g, L"NOSUCH\\X\\0", CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
    printf("cm.iflist_size.unknown_nosuchdev=0x%lx len=%lu\n", r, len);

    r = CM_Locate_DevNodeW(&dn, NULL, CM_LOCATE_DEVNODE_NORMAL);
    printf("cm.locate.root=0x%lx dn_nonzero=%d\n", r, dn != 0);
    if (r == CR_SUCCESS) {
        ULONG st = 0, pr = 0;
        DEVINST child = 0;
        r = CM_Get_Device_IDW(dn, buf, 256, 0);
        printf("cm.root.id=0x%lx id=%ls\n", r, buf);
        r = CM_Get_DevNode_Status(&st, &pr, dn, 0);
        printf("cm.root.status=0x%lx status=0x%lx problem=%lu\n", r, st, pr);
        r = CM_Get_Child(&child, dn, 0);
        printf("cm.root.child=0x%lx\n", r);
        r = CM_Get_Parent(&child, dn, 0);
        printf("cm.root.parent=0x%lx\n", r);
    }
    dn = 0xDEAD;
    r = CM_Locate_DevNodeW(&dn, L"ROOT\\NOSUCH\\0000", CM_LOCATE_DEVNODE_NORMAL);
    printf("cm.locate.nosuch=0x%lx dn=0x%lx\n", r, dn);
    dn = 0xDEAD;
    r = CM_Locate_DevNodeW(&dn, L"ROOT\\NOSUCH\\0000", CM_LOCATE_DEVNODE_PHANTOM);
    printf("cm.locate.nosuch_phantom=0x%lx dn=0x%lx\n", r, dn);
    dn = 0xDEAD;
    r = CM_Locate_DevNodeW(&dn, L"not a device id", CM_LOCATE_DEVNODE_NORMAL);
    printf("cm.locate.malformed=0x%lx dn=0x%lx\n", r, dn);
    dn = 0xDEAD;
    r = CM_Locate_DevNodeW(&dn, L"ROOT\\BASICDISPLAY\\0000", CM_LOCATE_DEVNODE_NORMAL);
    printf("cm.locate.basicdisplay=0x%lx\n", r);
    dn = 0xDEAD;
    r = CM_Locate_DevNodeA(&dn, "ROOT\\NOSUCH\\0000", CM_LOCATE_DEVNODE_NORMAL);
    printf("cm.locate.A.nosuch=0x%lx dn=0x%lx\n", r, dn);
    r = CM_Locate_DevNodeW(NULL, NULL, 0);
    printf("cm.locate.nullout=0x%lx\n", r);
    r = CM_Get_Device_IDW(0x7FFFFFF0, buf, 256, 0);
    printf("cm.id.baddevinst=0x%lx\n", r);
    {
        ULONG st = 0, pr = 0;
        r = CM_Get_DevNode_Status(&st, &pr, 0x7FFFFFF0, 0);
        printf("cm.status.baddevinst=0x%lx\n", r);
    }
}

/* The device tree around the Basic Display Driver (a root device every
 * Windows has) and the root: only Windows' own names are compared. */
static void tree(void)
{
    ULONG len = 0, n = 0, st = 0, pr = 0, idlen = 0;
    WCHAR *list, *p;
    wchar_t buf[256];
    DEVINST dn = 0, parent = 0, root = 0, child = 0;
    CONFIGRET r;
    int first_root = 0, has_display = 0, upper = 1;
    HDEVINFO h;
    SP_DEVINFO_DATA d;
    GUID cls;

    CM_Get_Device_ID_List_SizeW(&len, NULL, CM_GETIDLIST_FILTER_NONE);
    list = (WCHAR *)calloc(len + 1, 2);
    CM_Get_Device_ID_ListW(NULL, list, len, CM_GETIDLIST_FILTER_NONE);
    for (p = list; *p; p += wcslen(p) + 1) {
        WCHAR *c;
        if (n == 0)
            first_root = !wcscmp(p, L"HTREE\\ROOT\\0");
        if (!wcscmp(p, L"ROOT\\BASICDISPLAY\\0000"))
            has_display = 1;
        for (c = p; *c; c++)
            if (*c >= L'a' && *c <= L'z')
                upper = 0;
        n++;
    }
    printf("tree.list.first_is_htree_root=%d has_basicdisplay=%d all_upper=%d size_is_sum_plus1=%d\n", first_root, has_display, upper, (ULONG)(p - list) + 1 == len);
    /* Windows' own root devices, as the list spells them. */
    for (p = list; *p; p += wcslen(p) + 1)
        if (!_wcsicmp(p, L"HTREE\\ROOT\\0") || !_wcsicmp(p, L"ROOT\\BASICDISPLAY\\0000") || !_wcsicmp(p, L"ROOT\\BASICRENDER\\0000"))
            printf("tree.list.entry[%s]=%ls\n", p == list ? "first" : "later", p);
    free(list);
    len = 0;
    r = CM_Get_Device_ID_List_SizeW(&len, L"ROOT", CM_GETIDLIST_FILTER_ENUMERATOR);
    list = (WCHAR *)calloc(len + 1, 2);
    CM_Get_Device_ID_ListW(L"ROOT", list, len, CM_GETIDLIST_FILTER_ENUMERATOR);
    has_display = 0;
    first_root = 0;
    for (p = list; *p; p += wcslen(p) + 1) {
        if (!wcscmp(p, L"ROOT\\BASICDISPLAY\\0000"))
            has_display = 1;
        if (!wcscmp(p, L"HTREE\\ROOT\\0"))
            first_root = 1;
    }
    printf("tree.list.enum_root=0x%lx has_basicdisplay=%d has_htree_root=%d\n", r, has_display, first_root);
    for (p = list; *p; p += wcslen(p) + 1)
        if (!_wcsicmp(p, L"ROOT\\BASICDISPLAY\\0000"))
            printf("tree.list.enum_root.entry=%ls\n", p);
    {
        ULONG l2 = 0;
        CONFIGRET r2 = CM_Get_Device_ID_List_SizeW(&l2, L"root", CM_GETIDLIST_FILTER_ENUMERATOR);
        printf("tree.list.enum_root_lower=0x%lx same=%d\n", r2, l2 == len);
        l2 = 0;
        r2 = CM_Get_Device_Interface_List_SizeW(&l2, (GUID *)&G_DISPLAY_IF, L"ROOT\\BASICDISPLAY\\0000", CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
        printf("tree.iflist_size.display_of_basicdisplay=0x%lx len=%lu\n", r2, l2);
        {
            WCHAR il[512];
            r2 = CM_Get_Device_Interface_ListW((GUID *)&G_DISPLAY_IF, L"ROOT\\BASICDISPLAY\\0000", il, 512, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
            printf("tree.iflist.display_of_basicdisplay=0x%lx first=%ls\n", r2, il);
        }
        l2 = 0;
        r2 = CM_Get_Device_Interface_List_SizeW(&l2, (GUID *)&G_DISPLAY_IF, NULL, CM_GET_DEVICE_INTERFACE_LIST_PRESENT);
        printf("tree.iflist_size.display=0x%lx len_gt1=%d\n", r2, l2 > 1);
    }
    free(list);
    len = 0;
    r = CM_Get_Device_ID_List_SizeW(&len, L"ROOT\\BASICDISPLAY\\0000", CM_GETIDLIST_FILTER_ENUMERATOR);
    printf("tree.list.enum_instance=0x%lx len=%lu\n", r, len);
    len = 0;
    r = CM_Get_Device_ID_List_SizeW(&len, L"{4d36e97d-e325-11ce-bfc1-08002be10318}", CM_GETIDLIST_FILTER_CLASS);
    printf("tree.list.class_system=0x%lx len_gt1=%d\n", r, len > 1);

    CM_Locate_DevNodeW(&root, NULL, CM_LOCATE_DEVNODE_NORMAL);
    printf("tree.root.devinst=%lu\n", root);
    r = CM_Locate_DevNodeW(&dn, L"root\\basicdisplay\\0000", CM_LOCATE_DEVNODE_NORMAL);
    printf("tree.locate.lowercase=0x%lx\n", r);
    r = CM_Locate_DevNodeW(&dn, L"ROOT\\BasicDisplay", CM_LOCATE_DEVNODE_NORMAL);
    printf("tree.locate.hwid=0x%lx\n", r);
    r = CM_Locate_DevNodeW(&dn, L"ROOT\\BASICDISPLAY\\0000", CM_LOCATE_DEVNODE_NORMAL);
    printf("tree.locate.display=0x%lx\n", r);
    r = CM_Get_DevNode_Status(&st, &pr, dn, 0);
    printf("tree.display.status=0x%lx status=0x%lx problem=%lu\n", r, st, pr);
    r = CM_Get_Parent(&parent, dn, 0);
    printf("tree.display.parent=0x%lx is_root=%d\n", r, parent == root);
    r = CM_Get_Child(&child, dn, 0);
    printf("tree.display.child=0x%lx\n", r);
    r = CM_Get_Sibling(&child, dn, 0);
    printf("tree.display.sibling=0x%lx\n", r);
    r = CM_Get_Device_ID_Size(&idlen, dn, 0);
    printf("tree.display.id_size=0x%lx len=%lu\n", r, idlen);
    r = CM_Get_Device_IDW(dn, buf, idlen, 0);
    printf("tree.display.id_exact=0x%lx\n", r);
    r = CM_Get_Device_IDW(dn, buf, idlen - 1, 0);
    printf("tree.display.id_short=0x%lx\n", r);
    r = CM_Get_Device_IDW(dn, buf, 256, 0);
    printf("tree.display.id=0x%lx is_display=%d\n", r, !wcscmp(buf, L"ROOT\\BASICDISPLAY\\0000"));
    {
        char abuf[256];
        r = CM_Get_Device_IDA(dn, abuf, 256, 0);
        printf("tree.display.idA=0x%lx is_display=%d\n", r, !strcmp(abuf, "ROOT\\BASICDISPLAY\\0000"));
    }
    r = CM_Get_Device_ID_Size(&idlen, root, 0);
    printf("tree.root.id_size=0x%lx len=%lu\n", r, idlen);

    /* SetupDi views of the same device. */
    {
        static const char *keys[] = {"ROOT\\BASICDISPLAY\\0000", "root\\basicdisplay\\0000", "ROOT\\BasicDisplay", "ROOT", "HTREE\\ROOT\\0"};
        int i;
        for (i = 0; i < 5; i++) {
            DWORD k = 0, e;
            SetLastError(0xDEAD);
            h = SetupDiGetClassDevsA(NULL, keys[i], NULL, DIGCF_ALLCLASSES);
            e = GetLastError();
            if (h != BAD) {
                for (;;) {
                    d.cbSize = sizeof d;
                    if (!SetupDiEnumDeviceInfo(h, k, &d))
                        break;
                    k++;
                }
                SetupDiDestroyDeviceInfoList(h);
            }
            printf("tree.classdevs[%d]=%s err=%lu devices=%s\n", i, hv(h), e, k > 3 ? "many" : (k == 0 ? "0" : (k == 1 ? "1" : "2-3")));
        }
    }
    h = SetupDiGetClassDevsW(NULL, L"ROOT\\BasicDisplay", NULL, DIGCF_ALLCLASSES);
    d.cbSize = sizeof d;
    {
        int r1 = SetupDiEnumDeviceInfo(h, 0, &d);
        printf("tree.sd.enum=%d devinst_is_dn=%d class_system=%d\n", r1, d.DevInst == dn, IsEqualGUID(&d.ClassGuid, &GUID_DEVCLASS_SYSTEM));
    }
    {
        DWORD need = 0xDEAD;
        int r1;
        DWORD e;
        SetLastError(0xDEAD);
        r1 = SetupDiGetDeviceInstanceIdW(h, &d, NULL, 0, &need);
        e = GetLastError();
        printf("tree.sd.instid.query=%d err=%lu need=%lu\n", r1, e, need);
        SetLastError(0xDEAD);
        r1 = SetupDiGetDeviceInstanceIdW(h, &d, buf, need, &need);
        e = GetLastError();
        printf("tree.sd.instid=%d err=%lu is_display=%d\n", r1, e, !wcscmp(buf, L"ROOT\\BASICDISPLAY\\0000"));
        SetLastError(0xDEAD);
        r1 = SetupDiGetDeviceInstanceIdW(BAD, &d, buf, 256, &need);
        e = GetLastError();
        printf("tree.sd.instid.invalid=%d err=%lu\n", r1, e);
        SetLastError(0xDEAD);
        r1 = SetupDiGetDeviceInfoListClass(h, &cls);
        e = GetLastError();
        printf("tree.sd.listclass=%d err=0x%lx\n", r1, e);
    }
    SetupDiDestroyDeviceInfoList(h);
    {
        DWORD e, k = 0;
        int r1;
        SP_DEVICE_INTERFACE_DATA ifd;
        SetLastError(0xDEAD);
        h = SetupDiGetClassDevsW(&G_DISPLAY_IF, L"ROOT\\BASICDISPLAY\\0000", NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT);
        e = GetLastError();
        if (h != BAD) {
            for (;;) {
                ifd.cbSize = sizeof ifd;
                if (!SetupDiEnumDeviceInterfaces(h, NULL, &G_DISPLAY_IF, k, &ifd))
                    break;
                k++;
            }
        }
        printf("tree.display_if_of_basicdisplay=%s err=%lu interfaces=%lu\n", hv(h), e, k);
        if (h != BAD) {
            BYTE dbuf[1024];
            SP_DEVICE_INTERFACE_DETAIL_DATA_W *det = (SP_DEVICE_INTERFACE_DETAIL_DATA_W *)dbuf;
            DWORD need = 0, devs = 0;
            for (;;) {
                d.cbSize = sizeof d;
                if (!SetupDiEnumDeviceInfo(h, devs, &d))
                    break;
                devs++;
            }
            printf("tree.dif.devices=%lu devinst_is_dn=%d class_display=%d class_system=%d\n", devs, d.DevInst == dn, IsEqualGUID(&d.ClassGuid, &GUID_DEVCLASS_DISPLAY), IsEqualGUID(&d.ClassGuid, &GUID_DEVCLASS_SYSTEM));
            ifd.cbSize = sizeof ifd;
            r1 = SetupDiEnumDeviceInterfaces(h, NULL, &G_DISPLAY_IF, 0, &ifd);
            printf("tree.dif.if0=%d flags=0x%lx\n", r1, ifd.Flags);
            ifd.cbSize = sizeof ifd;
            r1 = SetupDiEnumDeviceInterfaces(h, &d, &G_DISPLAY_IF, 0, &ifd);
            e = GetLastError();
            printf("tree.dif.if0_of_device=%d err=%lu\n", r1, e);
            ifd.cbSize = sizeof ifd;
            SetLastError(0xDEAD);
            r1 = SetupDiEnumDeviceInterfaces(h, NULL, &G_UNKNOWN, 0, &ifd);
            e = GetLastError();
            printf("tree.dif.other_guid=%d err=%lu\n", r1, e);
            ifd.cbSize = sizeof ifd;
            SetupDiEnumDeviceInterfaces(h, NULL, &G_DISPLAY_IF, 0, &ifd);
            SetLastError(0xDEAD);
            r1 = SetupDiGetDeviceInterfaceDetailW(h, &ifd, NULL, 0, &need, NULL);
            e = GetLastError();
            printf("tree.dif.detail.query=%d err=%lu need=%lu\n", r1, e, need);
            det->cbSize = sizeof *det;
            d.cbSize = sizeof d;
            SetLastError(0xDEAD);
            r1 = SetupDiGetDeviceInterfaceDetailW(h, &ifd, det, sizeof dbuf, &need, &d);
            e = GetLastError();
            printf("tree.dif.detail=%d err=%lu need=%lu devinst_is_dn=%d path=%ls\n", r1, e, need, d.DevInst == dn, det->DevicePath);
            {
                SP_DEVICE_INTERFACE_DETAIL_DATA_A *da = (SP_DEVICE_INTERFACE_DETAIL_DATA_A *)dbuf;
                da->cbSize = sizeof *da;
                SetLastError(0xDEAD);
                r1 = SetupDiGetDeviceInterfaceDetailA(h, &ifd, da, sizeof dbuf, &need, NULL);
                e = GetLastError();
                printf("tree.dif.detailA=%d err=%lu need=%lu path=%s\n", r1, e, need, da->DevicePath);
            }
            {
                wchar_t id[256];
                DWORD n2 = 0xDEAD;
                SetLastError(0xDEAD);
                r1 = SetupDiGetDeviceInstanceIdW(h, &d, NULL, 0, &n2);
                e = GetLastError();
                printf("tree.dif.instid.query=%d err=%lu need=%lu\n", r1, e, n2);
                SetLastError(0xDEAD);
                r1 = SetupDiGetDeviceInstanceIdW(h, &d, id, 256, &n2);
                e = GetLastError();
                printf("tree.dif.instid=%d err=%lu id=%ls\n", r1, e, r1 ? id : L"");
            }
        }
        SetupDiDestroyDeviceInfoList(h);
        SetLastError(0xDEAD);
        h = SetupDiGetClassDevsW(&G_DISPLAY_IF, NULL, NULL, DIGCF_DEVICEINTERFACE | DIGCF_PRESENT | DIGCF_DEFAULT);
        e = GetLastError();
        printf("tree.display_if_default=%s err=%lu\n", hv(h), e);
        SetupDiDestroyDeviceInfoList(h);
        SetLastError(0xDEAD);
        h = SetupDiGetClassDevsW(&GUID_DEVCLASS_SYSTEM, NULL, NULL, DIGCF_PRESENT);
        e = GetLastError();
        SetLastError(0xDEAD);
        r1 = SetupDiGetDeviceInfoListClass(h, &cls);
        printf("tree.system_class_set=%s err=%lu listclass=%d err=0x%lx same=%d\n", hv(h), e, r1, GetLastError(), IsEqualGUID(&cls, &GUID_DEVCLASS_SYSTEM));
        SetupDiDestroyDeviceInfoList(h);
    }
}

/* Opening a device by its instance ID and an interface by its path into
 * a set (win-dshow, Qt's monitor lookup), deleting it again. */
static void open_into(void)
{
    static const wchar_t *paths[] = {
        L"\\\\?\\root#basicdisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}",
        L"\\\\?\\ROOT#BasicDisplay#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}",
        L"\\\\?\\root#nosuch#0000#{5b45201d-f2f2-4f3b-85bb-30ff1f953599}",
        L"\\\\?\\root#basicdisplay#0000#{2071d00d-0123-4567-89ab-cdef01234567}",
        L"not a path",
        L"",
    };
    static const wchar_t *ids[] = {L"ROOT\\BASICDISPLAY\\0000", L"root\\basicdisplay\\0000", L"ROOT\\NOSUCH\\0000", L"not an id", L""};
    HDEVINFO h;
    SP_DEVICE_INTERFACE_DATA ifd;
    SP_DEVINFO_DATA d;
    int i, r;
    DWORD e;
    for (i = 0; i < 6; i++) {
        DWORD n = 0;
        h = SetupDiCreateDeviceInfoList(NULL, NULL);
        ifd.cbSize = sizeof ifd;
        SetLastError(0xDEAD);
        r = SetupDiOpenDeviceInterfaceW(h, paths[i], 0, &ifd);
        e = GetLastError();
        for (;;) {
            d.cbSize = sizeof d;
            if (!SetupDiEnumDeviceInfo(h, n, &d))
                break;
            n++;
        }
        printf("open.if[%d]=%d err=0x%lx flags=0x%lx devices=%lu\n", i, r, e, r ? ifd.Flags : 0, n);
        if (i == 0) {
            HKEY k;
            ifd.cbSize = sizeof ifd;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(h, paths[0], 0, &ifd);
            e = GetLastError();
            printf("open.if.again=%d err=0x%lx\n", r, e);
            ifd.cbSize = sizeof ifd;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(h, paths[0], 0, NULL);
            e = GetLastError();
            printf("open.if.nullout=%d err=0x%lx\n", r, e);
            ifd.cbSize = 0;
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInterfaceW(h, paths[0], 0, &ifd);
            e = GetLastError();
            printf("open.if.cb0=%d err=0x%lx\n", r, e);
            d.cbSize = sizeof d;
            SetupDiEnumDeviceInfo(h, 0, &d);
            SetLastError(0xDEAD);
            k = SetupDiOpenDevRegKey(h, &d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
            e = GetLastError();
            printf("open.devregkey=%s err=0x%lx\n", k == INVALID_HANDLE_VALUE ? "INVALID_HANDLE_VALUE" : "key", e);
            if (k != INVALID_HANDLE_VALUE)
                RegCloseKey(k);
            SetLastError(0xDEAD);
            r = SetupDiDeleteDeviceInfo(h, &d);
            e = GetLastError();
            n = 0;
            for (;;) {
                d.cbSize = sizeof d;
                if (!SetupDiEnumDeviceInfo(h, n, &d))
                    break;
                n++;
            }
            printf("open.delete=%d err=0x%lx devices_after=%lu\n", r, e, n);
            SetLastError(0xDEAD);
            r = SetupDiDeleteDeviceInfo(h, &d);
            e = GetLastError();
            printf("open.delete_again=%d err=0x%lx\n", r, e);
        }
        SetupDiDestroyDeviceInfoList(h);
    }
    SetLastError(0xDEAD);
    r = SetupDiOpenDeviceInterfaceW(BAD, paths[0], 0, &ifd);
    e = GetLastError();
    printf("open.if.invalid_set=%d err=0x%lx\n", r, e);
    for (i = 0; i < 5; i++) {
        DWORD n = 0;
        h = SetupDiCreateDeviceInfoList(NULL, NULL);
        d.cbSize = sizeof d;
        SetLastError(0xDEAD);
        r = SetupDiOpenDeviceInfoW(h, ids[i], NULL, 0, &d);
        e = GetLastError();
        if (r)
            printf("open.info.devinst_nonzero=%d class_system=%d\n", d.DevInst != 0, IsEqualGUID(&d.ClassGuid, &GUID_DEVCLASS_SYSTEM));
        for (;;) {
            d.cbSize = sizeof d;
            if (!SetupDiEnumDeviceInfo(h, n, &d))
                break;
            n++;
        }
        printf("open.info[%d]=%d err=0x%lx devices=%lu\n", i, r, e, n);
        if (i == 0) {
            SetLastError(0xDEAD);
            r = SetupDiOpenDeviceInfoW(h, ids[0], NULL, 0, NULL);
            e = GetLastError();
            printf("open.info.again_null=%d err=0x%lx\n", r, e);
        }
        SetupDiDestroyDeviceInfoList(h);
    }
    SetLastError(0xDEAD);
    r = SetupDiOpenDeviceInfoW(BAD, ids[0], NULL, 0, &d);
    e = GetLastError();
    printf("open.info.invalid_set=%d err=0x%lx\n", r, e);
    /* A set made for another class. */
    h = SetupDiCreateDeviceInfoList(&GUID_DEVCLASS_DISPLAY, NULL);
    d.cbSize = sizeof d;
    SetLastError(0xDEAD);
    r = SetupDiOpenDeviceInfoW(h, ids[0], NULL, 0, &d);
    e = GetLastError();
    printf("open.info.other_class=%d err=0x%lx\n", r, e);
    SetupDiDestroyDeviceInfoList(h);
}

int main(void)
{
    printf("arch=%s\n", sizeof(void *) == 8 ? "x64" : "x86");
    sets();
    empty_sets();
    real_disk();
    cm();
    tree();
    open_into();
    printf("done=1\n");
    return 0;
}
