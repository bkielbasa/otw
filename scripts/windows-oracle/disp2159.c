/* What the display configuration functions and EnumDisplayDevices say
 * about a screen's path, modes, source, target and monitor (#2159,
 * #2160): Qt 6's qwindows.dll asks GetDisplayConfigBufferSizes,
 * QueryDisplayConfig and DisplayConfigGetDeviceInfo(GET_TARGET_NAME) for
 * each screen's monitor path and name, then the monitor's EDID through
 * SETUPAPI; Chromium asks GET_ADVANCED_COLOR_INFO and GET_SDR_WHITE_LEVEL.
 *
 * Prints KEY=VALUE lines of return values, last errors, counts, sizes,
 * flags and numbers. Of names only Windows' own (\\.\DISPLAYn, the inbox
 * drivers' strings, registry layout); a monitor's PnP ID, instance ID
 * and EDID only as their shape and comparisons, never the runner's own.
 *
 *   cl /nologo /W3 /MT disp2159.c user32.lib setupapi.lib advapi32.lib
 */
#include <windows.h>
#include <initguid.h>
#include <setupapi.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>
#include <wctype.h>

/* GUID_DEVINTERFACE_MONITOR, GUID_DEVINTERFACE_DISPLAY_ADAPTER */
DEFINE_GUID(G_MONITOR_IF, 0xe6f07b5f, 0xee97, 0x4a90, 0xb0, 0x76, 0x33, 0xf5, 0x7b, 0xf4, 0xea, 0xa7);
DEFINE_GUID(G_DISPLAY_IF, 0x5b45201d, 0xf2f2, 0x4f3b, 0x85, 0xbb, 0x30, 0xff, 0x1f, 0x95, 0x35, 0x99);

static WCHAR mon_path[512];
static BYTE edid[256];
static DWORD edid_len;
static WCHAR adapter_paths[8][512];
static int adapter_count;

/* A string's shape: upper letters A, lower a, digits 9, the rest as is. */
static void shape(const WCHAR *s, char *out, size_t n)
{
    size_t i = 0;
    for (; *s && i + 1 < n; s++, i++) {
        WCHAR c = *s;
        out[i] = (char)(c >= L'A' && c <= L'Z' ? 'A' : c >= L'a' && c <= L'z' ? 'a' : c >= L'0' && c <= L'9' ? '9' : c < 128 ? (char)c : '?');
    }
    out[i] = 0;
}

/* Up to the first '#' or '\\' after `skip` characters and from the last. */
static void ends(const WCHAR *s, int sep, char *out, size_t n)
{
    const WCHAR *first, *last;
    char a[128], b[128];
    WCHAR head[128];
    size_t k;
    if (wcsnlen(s, 600) < 5 || wcsnlen(s, 600) >= 600) {
        _snprintf_s(out, n, _TRUNCATE, "short");
        return;
    }
    first = wcschr(s + 4, (WCHAR)sep);
    last = wcsrchr(s, (WCHAR)sep);
    k = first ? (size_t)(first - s) : wcslen(s);
    if (k > 127)
        k = 127;
    wcsncpy_s(head, 128, s, k);
    WideCharToMultiByte(CP_ACP, 0, head, -1, a, sizeof a, NULL, NULL);
    WideCharToMultiByte(CP_ACP, 0, last ? last : L"", -1, b, sizeof b, NULL, NULL);
    _snprintf_s(out, n, _TRUNCATE, "%s...%s", a, b);
}

static void monitor_setup(void)
{
    HDEVINFO h = SetupDiGetClassDevsW(&G_MONITOR_IF, NULL, NULL, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
    SP_DEVICE_INTERFACE_DATA ifd;
    BYTE buf[1200];
    SP_DEVICE_INTERFACE_DETAIL_DATA_W *detail = (SP_DEVICE_INTERFACE_DETAIL_DATA_W *)buf;
    SP_DEVINFO_DATA dev;
    HKEY key;
    DWORD type, i;
    ifd.cbSize = sizeof ifd;
    if (SetupDiEnumDeviceInterfaces(h, NULL, &G_MONITOR_IF, 0, &ifd)) {
        detail->cbSize = sizeof *detail;
        dev.cbSize = sizeof dev;
        if (SetupDiGetDeviceInterfaceDetailW(h, &ifd, detail, sizeof buf, NULL, &dev)) {
            wcscpy_s(mon_path, 512, detail->DevicePath);
            key = SetupDiOpenDevRegKey(h, &dev, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ);
            if (key != INVALID_HANDLE_VALUE) {
                edid_len = sizeof edid;
                if (RegQueryValueExW(key, L"EDID", NULL, &type, edid, &edid_len))
                    edid_len = 0;
                RegCloseKey(key);
            }
        }
    }
    SetupDiDestroyDeviceInfoList(h);
    printf("setup.monitor_path=%d edid_len=%lu\n", mon_path[0] != 0, edid_len);
    h = SetupDiGetClassDevsW(&G_DISPLAY_IF, NULL, NULL, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
    for (i = 0; i < 8; i++) {
        ifd.cbSize = sizeof ifd;
        if (!SetupDiEnumDeviceInterfaces(h, NULL, &G_DISPLAY_IF, i, &ifd))
            break;
        detail->cbSize = sizeof *detail;
        if (SetupDiGetDeviceInterfaceDetailW(h, &ifd, detail, sizeof buf, NULL, NULL)) {
            char s[300];
            ends(detail->DevicePath, '#', s, sizeof s);
            wcscpy_s(adapter_paths[adapter_count++], 512, detail->DevicePath);
            printf("setup.adapter.%lu=%s\n", i, s);
        }
    }
    SetupDiDestroyDeviceInfoList(h);
}

/* How far a call wrote into a buffer filled with 0xCC. */
static size_t written_end(const BYTE *b, size_t n)
{
    size_t end = 0, i;
    for (i = 0; i < n; i++)
        if (b[i] != 0xCC)
            end = i + 1;
    return end;
}

static void edd_print(const char *tag, BOOL r, DWORD e, DISPLAY_DEVICEW *d, size_t end)
{
    char s[300], k[300], n[200], str[200];
    if (!r) {
        printf("%s=0 err=%lu written_end=%u\n", tag, e, (unsigned)end);
        return;
    }
    shape(d->DeviceID, s, sizeof s);
    WideCharToMultiByte(CP_ACP, 0, d->DeviceKey, -1, k, sizeof k, NULL, NULL);
    WideCharToMultiByte(CP_ACP, 0, d->DeviceName, -1, n, sizeof n, NULL, NULL);
    WideCharToMultiByte(CP_ACP, 0, d->DeviceString, -1, str, sizeof str, NULL, NULL);
    printf("%s=1 err=%lu cb=%lu name=%s string=%s flags=0x%lx id_shape=%s key=%s written_end=%u id_is_monitor_path_icase=%d id_is_monitor_path=%d\n", tag, e, d->cb, n, str,
           d->StateFlags, s, k, (unsigned)end, mon_path[0] && !_wcsicmp(d->DeviceID, mon_path), mon_path[0] && !wcscmp(d->DeviceID, mon_path));
}

static void edd(void)
{
    BYTE buf[2000];
    DISPLAY_DEVICEW *d = (DISPLAY_DEVICEW *)buf;
    DISPLAY_DEVICEA *da = (DISPLAY_DEVICEA *)buf;
    DWORD i, e, cbs[] = {0, 4, 100, 328, 584, sizeof(DISPLAY_DEVICEW) - 1, sizeof(DISPLAY_DEVICEW) + 100, sizeof(DISPLAY_DEVICEA)};
    DWORD flags[] = {0, 1, 2, 0x80000000};
    const WCHAR *names[] = {L"\\\\.\\DISPLAY1", L"\\\\.\\display1", L"DISPLAY1", L"", L"\\\\.\\DISPLAY9", L"\\\\.\\DISPLAY1\\Monitor0", L"\\\\.\\DISPLAY1 "};
    BOOL r;
    char tag[100];
    printf("sizeof.DISPLAY_DEVICEW=%u sizeof.DISPLAY_DEVICEA=%u\n", (unsigned)sizeof(DISPLAY_DEVICEW), (unsigned)sizeof(DISPLAY_DEVICEA));
    for (i = 0; i < 12; i++) {
        memset(buf, 0xCC, sizeof buf);
        d->cb = sizeof *d;
        SetLastError(0xDEAD);
        r = EnumDisplayDevicesW(NULL, i, d, 0);
        e = GetLastError();
        _snprintf_s(tag, sizeof tag, _TRUNCATE, "edd.null.%lu", i);
        edd_print(tag, r, e, d, written_end(buf, sizeof buf));
        if (!r)
            break;
    }
    for (i = 0; i < 3; i++) {
        DWORD f;
        for (f = 0; f < 4; f++) {
            memset(buf, 0xCC, sizeof buf);
            d->cb = sizeof *d;
            SetLastError(0xDEAD);
            r = EnumDisplayDevicesW(L"\\\\.\\DISPLAY1", i, d, flags[f]);
            e = GetLastError();
            _snprintf_s(tag, sizeof tag, _TRUNCATE, "edd.d1.%lu.flags%lx", i, flags[f]);
            edd_print(tag, r, e, d, written_end(buf, sizeof buf));
        }
    }
    for (i = 0; i < sizeof names / sizeof *names; i++) {
        memset(buf, 0xCC, sizeof buf);
        d->cb = sizeof *d;
        SetLastError(0xDEAD);
        r = EnumDisplayDevicesW(names[i], 0, d, 0);
        e = GetLastError();
        _snprintf_s(tag, sizeof tag, _TRUNCATE, "edd.name%lu", i);
        edd_print(tag, r, e, d, written_end(buf, sizeof buf));
    }
    for (i = 0; i < sizeof cbs / sizeof *cbs; i++) {
        memset(buf, 0xCC, sizeof buf);
        d->cb = cbs[i];
        SetLastError(0xDEAD);
        r = EnumDisplayDevicesW(NULL, 0, d, 0);
        e = GetLastError();
        printf("edd.cb%lu.null=%d err=%lu written_end=%u cb_after=%lu\n", cbs[i], r, e, (unsigned)written_end(buf + 4, sizeof buf - 4) + 4, d->cb);
        memset(buf, 0xCC, sizeof buf);
        d->cb = cbs[i];
        SetLastError(0xDEAD);
        r = EnumDisplayDevicesW(L"\\\\.\\DISPLAY1", 0, d, 1);
        e = GetLastError();
        printf("edd.cb%lu.mon=%d err=%lu written_end=%u cb_after=%lu\n", cbs[i], r, e, (unsigned)written_end(buf + 4, sizeof buf - 4) + 4, d->cb);
    }
    __try {
        SetLastError(0xDEAD);
        r = EnumDisplayDevicesW(NULL, 0, NULL, 0);
        printf("edd.nullbuf=%d err=%lu\n", r, GetLastError());
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("edd.nullbuf=fault\n");
    }
    /* The ANSI forms. */
    memset(buf, 0xCC, sizeof buf);
    da->cb = sizeof *da;
    SetLastError(0xDEAD);
    r = EnumDisplayDevicesA(NULL, 0, da, 0);
    e = GetLastError();
    printf("edda.null.0=%d err=%lu name=%s string=%s flags=0x%lx written_end=%u\n", r, e, r ? da->DeviceName : "", r ? da->DeviceString : "", r ? da->StateFlags : 0, (unsigned)written_end(buf, sizeof buf));
    for (i = 0; i < 2; i++) {
        DWORD f;
        for (f = 0; f < 2; f++) {
            memset(buf, 0xCC, sizeof buf);
            da->cb = sizeof *da;
            SetLastError(0xDEAD);
            r = EnumDisplayDevicesA("\\\\.\\DISPLAY1", i, da, f);
            e = GetLastError();
            if (r) {
                WCHAR id[128];
                char s[300];
                MultiByteToWideChar(CP_ACP, 0, da->DeviceID, -1, id, 128);
                shape(id, s, sizeof s);
                printf("edda.d1.%lu.flags%lu=1 name=%s string=%s flags=0x%lx id_shape=%s key=%s id_is_monitor_path_icase=%d written_end=%u\n", i, f, da->DeviceName, da->DeviceString, da->StateFlags, s, da->DeviceKey,
                       mon_path[0] && !_wcsicmp(id, mon_path), (unsigned)written_end(buf, sizeof buf));
            } else {
                printf("edda.d1.%lu.flags%lu=0 err=%lu\n", i, f, e);
            }
        }
    }
    memset(buf, 0xCC, sizeof buf);
    da->cb = sizeof(DISPLAY_DEVICEW);
    SetLastError(0xDEAD);
    r = EnumDisplayDevicesA(NULL, 0, da, 0);
    printf("edda.cbW=%d err=%lu written_end=%u\n", r, GetLastError(), (unsigned)written_end(buf + 4, sizeof buf - 4) + 4);
}

static void gdcbs(void)
{
    UINT32 flags[] = {0, QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS, QDC_DATABASE_CURRENT, 3, 8, 0x10, 0x12, 0x11, 0x14, 0x20, 0x22, 0x40, 0x42, 0x52, 0x80, 0x100, 0x200, 0x1000, 0x80000002};
    size_t i;
    for (i = 0; i < sizeof flags / sizeof *flags; i++) {
        UINT32 np = 0xCCCC, nm = 0xCCCC;
        LONG r = GetDisplayConfigBufferSizes(flags[i], &np, &nm);
        printf("gdcbs.0x%x=%ld paths=%u modes=%u\n", flags[i], r, np, nm);
    }
    {
        UINT32 np = 0xCCCC;
        __try {
            printf("gdcbs.nullpaths=%ld\n", GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, NULL, &np));
            printf("gdcbs.nullmodes=%ld paths=%u\n", GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &np, NULL), np);
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("gdcbs.null=fault\n");
        }
    }
}

static void print_paths(const char *tag, UINT32 flags, DISPLAYCONFIG_PATH_INFO *p, UINT32 np, DISPLAYCONFIG_MODE_INFO *m, UINT32 nm)
{
    UINT32 i;
    for (i = 0; i < np; i++) {
        DISPLAYCONFIG_PATH_SOURCE_INFO *s = &p[i].sourceInfo;
        DISPLAYCONFIG_PATH_TARGET_INFO *t = &p[i].targetInfo;
        printf("%s.path%u.flags=0x%x src.adapter_high=%ld src.adapter_low_nonzero=%d src.adapter_eq_tgt=%d src.id=%u src.modeidx=0x%x src.status=0x%x "
               "tgt.id=0x%x tgt.modeidx=0x%x tgt.tech=%d tgt.rot=%d tgt.scaling=%d tgt.refresh=%u/%u tgt.scan=%d tgt.available=%d tgt.status=0x%x\n",
               tag, i, p[i].flags, s->adapterId.HighPart, s->adapterId.LowPart != 0,
               s->adapterId.LowPart == t->adapterId.LowPart && s->adapterId.HighPart == t->adapterId.HighPart, s->id, s->modeInfoIdx, s->statusFlags,
               t->id, t->modeInfoIdx, (int)t->outputTechnology, (int)t->rotation, (int)t->scaling, t->refreshRate.Numerator, t->refreshRate.Denominator,
               (int)t->scanLineOrdering, t->targetAvailable, t->statusFlags);
        if (i >= 3)
            break;
    }
    for (i = 0; i < nm; i++) {
        DISPLAYCONFIG_MODE_INFO *x = &m[i];
        int same = np && x->adapterId.LowPart == p[0].sourceInfo.adapterId.LowPart && x->adapterId.HighPart == p[0].sourceInfo.adapterId.HighPart;
        if (x->infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) {
            DISPLAYCONFIG_SOURCE_MODE *sm = &x->sourceMode;
            printf("%s.mode%u.type=1 id=0x%x adapter_same=%d w=%u h=%u fmt=%d pos=%ld,%ld\n", tag, i, x->id, same, sm->width, sm->height, (int)sm->pixelFormat, sm->position.x, sm->position.y);
        } else if (x->infoType == DISPLAYCONFIG_MODE_INFO_TYPE_TARGET) {
            DISPLAYCONFIG_VIDEO_SIGNAL_INFO *v = &x->targetMode.targetVideoSignalInfo;
            printf("%s.mode%u.type=2 id=0x%x adapter_same=%d pixelrate=%llu hsync=%u/%u vsync=%u/%u active=%ux%u total=%ux%u std=0x%x scan=%d\n", tag, i, x->id, same,
                   (unsigned long long)v->pixelRate, v->hSyncFreq.Numerator, v->hSyncFreq.Denominator, v->vSyncFreq.Numerator, v->vSyncFreq.Denominator,
                   v->activeSize.cx, v->activeSize.cy, v->totalSize.cx, v->totalSize.cy, v->videoStandard, (int)v->scanLineOrdering);
        } else {
            BYTE *raw = (BYTE *)&x->desktopImageInfo;
            DISPLAYCONFIG_DESKTOP_IMAGE_INFO *di = (DISPLAYCONFIG_DESKTOP_IMAGE_INFO *)raw;
            printf("%s.mode%u.type=%d id=0x%x adapter_same=%d pathsrc=%ld,%ld region=%ld,%ld,%ld,%ld clip=%ld,%ld,%ld,%ld\n", tag, i, (int)x->infoType, x->id, same,
                   di->PathSourceSize.x, di->PathSourceSize.y, di->DesktopImageRegion.left, di->DesktopImageRegion.top, di->DesktopImageRegion.right, di->DesktopImageRegion.bottom,
                   di->DesktopImageClip.left, di->DesktopImageClip.top, di->DesktopImageClip.right, di->DesktopImageClip.bottom);
        }
        if (i >= 7)
            break;
    }
    (void)flags;
}

static DISPLAYCONFIG_PATH_INFO g_path;
static int have_path;

static void qdc(void)
{
    DISPLAYCONFIG_PATH_INFO p[64];
    DISPLAYCONFIG_MODE_INFO m[128];
    UINT32 flags[] = {QDC_ONLY_ACTIVE_PATHS, QDC_ALL_PATHS, 0x12, 0x11, 0x52, 0x22};
    size_t i;
    UINT32 np, nm;
    LONG r;
    DISPLAYCONFIG_TOPOLOGY_ID topo;
    LUID first = {0};
    printf("sizeof.PATH_INFO=%u sizeof.MODE_INFO=%u sizeof.PATH_SOURCE=%u sizeof.PATH_TARGET=%u sizeof.TARGET_NAME=%u sizeof.SOURCE_NAME=%u sizeof.ADAPTER_NAME=%u sizeof.PREFERRED=%u sizeof.ACI=%u sizeof.SDR=%u sizeof.BASE=%u\n",
           (unsigned)sizeof(DISPLAYCONFIG_PATH_INFO), (unsigned)sizeof(DISPLAYCONFIG_MODE_INFO), (unsigned)sizeof(DISPLAYCONFIG_PATH_SOURCE_INFO), (unsigned)sizeof(DISPLAYCONFIG_PATH_TARGET_INFO),
           (unsigned)sizeof(DISPLAYCONFIG_TARGET_DEVICE_NAME), (unsigned)sizeof(DISPLAYCONFIG_SOURCE_DEVICE_NAME), (unsigned)sizeof(DISPLAYCONFIG_ADAPTER_NAME),
           (unsigned)sizeof(DISPLAYCONFIG_TARGET_PREFERRED_MODE), (unsigned)sizeof(DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO), (unsigned)sizeof(DISPLAYCONFIG_SDR_WHITE_LEVEL),
           (unsigned)sizeof(DISPLAYCONFIG_TARGET_BASE_TYPE));
    for (i = 0; i < sizeof flags / sizeof *flags; i++) {
        char tag[40];
        np = 64;
        nm = 128;
        memset(p, 0xCC, sizeof p);
        memset(m, 0xCC, sizeof m);
        r = QueryDisplayConfig(flags[i], &np, p, &nm, m, NULL);
        printf("qdc.0x%x=%ld paths=%u modes=%u path_after_end_untouched=%d mode_after_end_untouched=%d\n", flags[i], r, np, nm, r == 0 && np < 64 && ((BYTE *)&p[np])[0] == 0xCC,
               r == 0 && nm < 128 && ((BYTE *)&m[nm])[0] == 0xCC);
        _snprintf_s(tag, sizeof tag, _TRUNCATE, "qdc.0x%x", flags[i]);
        if (r == 0) {
            UINT32 j, active = 0, avail = 0;
            for (j = 0; j < np; j++) {
                active += (p[j].flags & 1) != 0;
                avail += p[j].targetInfo.targetAvailable != 0;
            }
            printf("%s.active=%u available=%u\n", tag, active, avail);
            print_paths(tag, flags[i], p, np, m, nm);
            if (flags[i] == QDC_ONLY_ACTIVE_PATHS && np) {
                g_path = p[0];
                have_path = 1;
                first = p[0].sourceInfo.adapterId;
            }
        }
    }
    /* The adapter's LUID again. */
    np = 64;
    nm = 128;
    r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, m, NULL);
    printf("qdc.again=%ld luid_same=%d\n", r, r == 0 && np && p[0].sourceInfo.adapterId.LowPart == first.LowPart && p[0].sourceInfo.adapterId.HighPart == first.HighPart);
    /* QDC_DATABASE_CURRENT. */
    np = 64;
    nm = 128;
    topo = (DISPLAYCONFIG_TOPOLOGY_ID)0xCC;
    r = QueryDisplayConfig(QDC_DATABASE_CURRENT, &np, p, &nm, m, &topo);
    printf("qdc.db=%ld paths=%u modes=%u topology=0x%x\n", r, np, nm, (unsigned)topo);
    if (r == 0)
        print_paths("qdc.db", QDC_DATABASE_CURRENT, p, np, m, nm);
    np = 64;
    nm = 128;
    r = QueryDisplayConfig(QDC_DATABASE_CURRENT, &np, p, &nm, m, NULL);
    printf("qdc.db_nulltopo=%ld\n", r);
    np = 64;
    nm = 128;
    topo = (DISPLAYCONFIG_TOPOLOGY_ID)0xCC;
    r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, m, &topo);
    printf("qdc.active_topo=%ld topology=0x%x\n", r, (unsigned)topo);
    np = 64;
    nm = 128;
    r = QueryDisplayConfig(QDC_DATABASE_CURRENT | QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, m, &topo);
    printf("qdc.db_active=%ld\n", r);
    np = 64;
    nm = 128;
    r = QueryDisplayConfig(0, &np, p, &nm, m, NULL);
    printf("qdc.flags0=%ld\n", r);
    np = 64;
    nm = 128;
    r = QueryDisplayConfig(3, &np, p, &nm, m, NULL);
    printf("qdc.flags3=%ld\n", r);
    np = 64;
    nm = 128;
    r = QueryDisplayConfig(0x80000002, &np, p, &nm, m, NULL);
    printf("qdc.flags_high=%ld\n", r);
    /* Too small, and empty. */
    np = 0;
    nm = 128;
    memset(p, 0xCC, sizeof p);
    r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, m, NULL);
    printf("qdc.paths0=%ld paths=%u modes=%u touched=%d\n", r, np, nm, ((BYTE *)p)[0] != 0xCC);
    np = 64;
    nm = 1;
    r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, m, NULL);
    printf("qdc.modes1=%ld paths=%u modes=%u\n", r, np, nm);
    np = 64;
    nm = 0;
    r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, m, NULL);
    printf("qdc.modes0=%ld paths=%u modes=%u\n", r, np, nm);
    __try {
        np = 64;
        nm = 128;
        r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, NULL, &nm, m, NULL);
        printf("qdc.nullpaths=%ld\n", r);
        np = 64;
        nm = 128;
        r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, NULL, NULL);
        printf("qdc.nullmodes=%ld\n", r);
        nm = 128;
        r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, NULL, p, &nm, m, NULL);
        printf("qdc.nullcount=%ld\n", r);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("qdc.null=fault\n");
    }
}

static LONG get(void *packet, UINT32 type, UINT32 size, LUID adapter, UINT32 id)
{
    DISPLAYCONFIG_DEVICE_INFO_HEADER *h = (DISPLAYCONFIG_DEVICE_INFO_HEADER *)packet;
    h->type = (DISPLAYCONFIG_DEVICE_INFO_TYPE)type;
    h->size = size;
    h->adapterId = adapter;
    h->id = id;
    return DisplayConfigGetDeviceInfo(h);
}

static void devinfo(void)
{
    BYTE buf[1024];
    LONG r;
    LUID a, bad;
    UINT32 sid, tid, t;
    if (!have_path) {
        printf("di.nopath=1\n");
        return;
    }
    a = g_path.sourceInfo.adapterId;
    sid = g_path.sourceInfo.id;
    tid = g_path.targetInfo.id;
    bad.LowPart = a.LowPart + 0x777;
    bad.HighPart = a.HighPart;
    {
        DISPLAYCONFIG_SOURCE_DEVICE_NAME *s = (DISPLAYCONFIG_SOURCE_DEVICE_NAME *)buf;
        char n[64];
        memset(buf, 0xCC, sizeof buf);
        r = get(s, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof *s, a, sid);
        WideCharToMultiByte(CP_ACP, 0, s->viewGdiDeviceName, -1, n, sizeof n, NULL, NULL);
        printf("di.source=%ld name=%s written_end=%u header_after=%u,%u\n", r, r ? "" : n, (unsigned)written_end(buf, sizeof buf), s->header.type, s->header.size);
        {
            MONITORINFOEXW mi;
            POINT origin = {0, 0};
            HMONITOR hm = MonitorFromPoint(origin, MONITOR_DEFAULTTOPRIMARY);
            mi.cbSize = sizeof mi;
            GetMonitorInfoW(hm, (MONITORINFO *)&mi);
            printf("di.source_is_monitorinfo=%d\n", r == 0 && !wcscmp(mi.szDevice, s->viewGdiDeviceName));
        }
        r = get(s, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof *s, a, sid + 7);
        printf("di.source_badid=%ld\n", r);
        r = get(s, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof *s, bad, sid);
        printf("di.source_badadapter=%ld\n", r);
        r = get(s, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof *s - 1, a, sid);
        printf("di.source_small=%ld\n", r);
        r = get(s, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof *s + 4, a, sid);
        printf("di.source_big=%ld\n", r);
        r = get(s, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, 0, a, sid);
        printf("di.source_size0=%ld\n", r);
        r = get(s, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof *s, a, tid);
        printf("di.source_with_target_id=%ld\n", r);
    }
    {
        DISPLAYCONFIG_TARGET_DEVICE_NAME *tn = (DISPLAYCONFIG_TARGET_DEVICE_NAME *)buf;
        memset(buf, 0xCC, sizeof buf);
        r = get(tn, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, sizeof *tn, a, tid);
        if (r == 0) {
            char ps[300], name[128];
            size_t nlen = wcslen(tn->monitorFriendlyDeviceName);
            UINT16 e8 = (UINT16)(edid[8] | edid[9] << 8), e10 = (UINT16)(edid[10] | edid[11] << 8);
            int name_is_edid = 0, k;
            /* The EDID's name descriptor (tag 0xFC). */
            for (k = 54; k < 126 && edid_len >= 128; k += 18) {
                if (edid[k] == 0 && edid[k + 1] == 0 && edid[k + 3] == 0xFC) {
                    char text[14];
                    int c;
                    memcpy(text, edid + k + 5, 13);
                    text[13] = 0;
                    for (c = 0; c < 13; c++)
                        if (text[c] == '\n') {
                            text[c] = 0;
                            break;
                        }
                    WideCharToMultiByte(CP_ACP, 0, tn->monitorFriendlyDeviceName, -1, name, sizeof name, NULL, NULL);
                    name_is_edid = !strcmp(name, text) ? 1 : 2;
                }
            }
            ends(tn->monitorDevicePath, '#', ps, sizeof ps);
            printf("di.target=0 flags=0x%x tech=%d mfg_eq_edid_le=%d mfg_eq_edid_be=%d product_eq_edid=%d connector=%u name_len=%u name_is_edid=%d path=%s path_is_setup=%d path_is_setup_icase=%d written_end=%u\n",
                   tn->flags.value, (int)tn->outputTechnology, tn->edidManufactureId == e8, tn->edidManufactureId == (UINT16)(edid[8] << 8 | edid[9]), tn->edidProductCodeId == e10,
                   tn->connectorInstance, (unsigned)nlen, name_is_edid, ps, !wcscmp(tn->monitorDevicePath, mon_path), !_wcsicmp(tn->monitorDevicePath, mon_path), (unsigned)written_end(buf, sizeof buf));
            {
                /* The path's case, segment by segment. */
                char sh[300];
                shape(tn->monitorDevicePath, sh, sizeof sh);
                printf("di.target.path_shape=%s\n", sh);
            }
        } else {
            printf("di.target=%ld\n", r);
        }
        r = get(tn, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, sizeof *tn, a, sid == tid ? tid + 1 : sid);
        printf("di.target_with_source_id=%ld\n", r);
        r = get(tn, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, sizeof *tn, bad, tid);
        printf("di.target_badadapter=%ld\n", r);
        r = get(tn, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, sizeof *tn - 2, a, tid);
        printf("di.target_small=%ld\n", r);
    }
    {
        DISPLAYCONFIG_ADAPTER_NAME *an = (DISPLAYCONFIG_ADAPTER_NAME *)buf;
        int k, match = -1, exact = 0;
        char ps[300];
        memset(buf, 0xCC, sizeof buf);
        r = get(an, DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME, sizeof *an, a, 0);
        for (k = 0; k < adapter_count; k++)
            if (!_wcsicmp(an->adapterDevicePath, adapter_paths[k])) {
                match = k;
                exact = !wcscmp(an->adapterDevicePath, adapter_paths[k]);
            }
        ends(an->adapterDevicePath, '#', ps, sizeof ps);
        printf("di.adapter=%ld match=%d exact=%d path=%s\n", r, match, exact, r ? "" : ps);
        r = get(an, DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME, sizeof *an, a, 12345);
        printf("di.adapter_anyid=%ld\n", r);
        r = get(an, DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME, sizeof *an, bad, 0);
        printf("di.adapter_badadapter=%ld\n", r);
    }
    {
        DISPLAYCONFIG_TARGET_PREFERRED_MODE *pm = (DISPLAYCONFIG_TARGET_PREFERRED_MODE *)buf;
        memset(buf, 0xCC, sizeof buf);
        r = get(pm, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE, sizeof *pm, a, tid);
        if (r == 0) {
            DISPLAYCONFIG_VIDEO_SIGNAL_INFO *v = &pm->targetMode.targetVideoSignalInfo;
            printf("di.preferred=0 w=%u h=%u pixelrate=%llu hsync=%u/%u vsync=%u/%u active=%ux%u total=%ux%u std=0x%x scan=%d\n", pm->width, pm->height, (unsigned long long)v->pixelRate,
                   v->hSyncFreq.Numerator, v->hSyncFreq.Denominator, v->vSyncFreq.Numerator, v->vSyncFreq.Denominator, v->activeSize.cx, v->activeSize.cy, v->totalSize.cx, v->totalSize.cy,
                   v->videoStandard, (int)v->scanLineOrdering);
        } else {
            printf("di.preferred=%ld\n", r);
        }
    }
    {
        DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO *ci = (DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO *)buf;
        memset(buf, 0xCC, sizeof buf);
        r = get(ci, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, sizeof *ci, a, tid);
        printf("di.aci=%ld value=0x%x encoding=%d bpc=%u written_end=%u\n", r, ci->value, (int)ci->colorEncoding, ci->bitsPerColorChannel, (unsigned)written_end(buf, sizeof buf));
        r = get(ci, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, sizeof *ci, a, sid == tid ? tid + 1 : sid);
        printf("di.aci_source_id=%ld\n", r);
    }
    {
        DISPLAYCONFIG_SDR_WHITE_LEVEL *w = (DISPLAYCONFIG_SDR_WHITE_LEVEL *)buf;
        memset(buf, 0xCC, sizeof buf);
        r = get(w, DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, sizeof *w, a, tid);
        printf("di.sdr=%ld level=%lu\n", r, w->SDRWhiteLevel);
    }
    {
        DISPLAYCONFIG_TARGET_BASE_TYPE *b = (DISPLAYCONFIG_TARGET_BASE_TYPE *)buf;
        memset(buf, 0xCC, sizeof buf);
        r = get(b, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_BASE_TYPE, sizeof *b, a, tid);
        printf("di.base=%ld tech=%d\n", r, (int)b->baseOutputTechnology);
    }
    {
        DISPLAYCONFIG_SUPPORT_VIRTUAL_RESOLUTION *v = (DISPLAYCONFIG_SUPPORT_VIRTUAL_RESOLUTION *)buf;
        memset(buf, 0xCC, sizeof buf);
        r = get(v, DISPLAYCONFIG_DEVICE_INFO_GET_SUPPORT_VIRTUAL_RESOLUTION, sizeof *v, a, tid);
        printf("di.virtres=%ld value=0x%x size=%u\n", r, v->value, (unsigned)sizeof *v);
    }
    /* Every type number, with a 1 KiB packet and with the header only:
     * which exist for Get (the error a size gives). */
    for (t = 0; t <= 20; t++) {
        LONG big, header_only;
        memset(buf, 0, sizeof buf);
        big = get(buf, t, 1024, a, tid);
        header_only = get(buf, t, sizeof(DISPLAYCONFIG_DEVICE_INFO_HEADER), a, tid);
        printf("di.type%u=%ld header_only=%ld\n", t, big, header_only);
    }
    memset(buf, 0, sizeof buf);
    printf("di.type_max=%ld\n", get(buf, 0xFFFFFFFF, 64, a, tid));
    __try {
        printf("di.null=%ld\n", DisplayConfigGetDeviceInfo(NULL));
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        printf("di.null=fault\n");
    }
    /* DisplayConfigSetDeviceInfo. */
    {
        DISPLAYCONFIG_DEVICE_INFO_HEADER *h = (DISPLAYCONFIG_DEVICE_INFO_HEADER *)buf;
        for (t = 0; t <= 20; t++) {
            LONG big;
            memset(buf, 0, sizeof buf);
            h->type = (DISPLAYCONFIG_DEVICE_INFO_TYPE)t;
            h->size = 1024;
            h->adapterId = a;
            h->id = tid;
            big = DisplayConfigSetDeviceInfo(h);
            printf("dset.type%u=%ld\n", t, big);
        }
        {
            DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE *s = (DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE *)buf;
            memset(buf, 0, sizeof buf);
            s->header.type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
            s->header.size = sizeof *s;
            s->header.adapterId = a;
            s->header.id = tid;
            s->enableAdvancedColor = 0;
            printf("dset.aci_off=%ld size=%u\n", DisplayConfigSetDeviceInfo(&s->header), (unsigned)sizeof *s);
            s->enableAdvancedColor = 1;
            printf("dset.aci_on=%ld\n", DisplayConfigSetDeviceInfo(&s->header));
            s->header.size = sizeof *s + 4;
            printf("dset.aci_big=%ld\n", DisplayConfigSetDeviceInfo(&s->header));
            s->header.size = sizeof *s;
            s->header.adapterId = bad;
            printf("dset.aci_badadapter=%ld\n", DisplayConfigSetDeviceInfo(&s->header));
        }
        {
            DISPLAYCONFIG_SET_TARGET_PERSISTENCE *s = (DISPLAYCONFIG_SET_TARGET_PERSISTENCE *)buf;
            memset(buf, 0, sizeof buf);
            s->header.type = DISPLAYCONFIG_DEVICE_INFO_SET_TARGET_PERSISTENCE;
            s->header.size = sizeof *s;
            s->header.adapterId = a;
            s->header.id = tid;
            s->value = 0;
            printf("dset.persist_off=%ld size=%u\n", DisplayConfigSetDeviceInfo(&s->header), (unsigned)sizeof *s);
        }
        {
            DISPLAYCONFIG_SUPPORT_VIRTUAL_RESOLUTION *s = (DISPLAYCONFIG_SUPPORT_VIRTUAL_RESOLUTION *)buf;
            memset(buf, 0, sizeof buf);
            s->header.type = DISPLAYCONFIG_DEVICE_INFO_SET_SUPPORT_VIRTUAL_RESOLUTION;
            s->header.size = sizeof *s;
            s->header.adapterId = a;
            s->header.id = tid;
            s->value = 0;
            printf("dset.virtres_off=%ld\n", DisplayConfigSetDeviceInfo(&s->header));
        }
        __try {
            printf("dset.null=%ld\n", DisplayConfigSetDeviceInfo(NULL));
        } __except (EXCEPTION_EXECUTE_HANDLER) {
            printf("dset.null=fault\n");
        }
    }
}

static void sdc(void)
{
    DISPLAYCONFIG_PATH_INFO p[64];
    DISPLAYCONFIG_MODE_INFO m[128];
    UINT32 np = 64, nm = 128;
    LONG r = QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &np, p, &nm, m, NULL);
    if (r)
        return;
    printf("sdc.validate_supplied=%ld\n", SetDisplayConfig(np, p, nm, m, SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG));
    printf("sdc.validate_supplied_nomodes=%ld\n", SetDisplayConfig(np, p, 0, NULL, SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG));
    printf("sdc.validate_internal=%ld\n", SetDisplayConfig(0, NULL, 0, NULL, SDC_VALIDATE | SDC_TOPOLOGY_INTERNAL));
    printf("sdc.validate_extend=%ld\n", SetDisplayConfig(0, NULL, 0, NULL, SDC_VALIDATE | SDC_TOPOLOGY_EXTEND));
    printf("sdc.validate_clone=%ld\n", SetDisplayConfig(0, NULL, 0, NULL, SDC_VALIDATE | SDC_TOPOLOGY_CLONE));
    printf("sdc.validate_external=%ld\n", SetDisplayConfig(0, NULL, 0, NULL, SDC_VALIDATE | SDC_TOPOLOGY_EXTERNAL));
    printf("sdc.validate_supplied_topo=%ld\n", SetDisplayConfig(0, NULL, 0, NULL, SDC_VALIDATE | SDC_TOPOLOGY_SUPPLIED));
    printf("sdc.flags0=%ld\n", SetDisplayConfig(np, p, nm, m, 0));
    printf("sdc.validate_only=%ld\n", SetDisplayConfig(np, p, nm, m, SDC_VALIDATE));
    printf("sdc.validate_both=%ld\n", SetDisplayConfig(np, p, nm, m, SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_TOPOLOGY_INTERNAL));
    printf("sdc.supplied_nullpaths=%ld\n", SetDisplayConfig(0, NULL, 0, NULL, SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG));
    printf("sdc.apply_same=%ld\n", SetDisplayConfig(np, p, nm, m, SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES));
    {
        DISPLAYCONFIG_MODE_INFO m2[128];
        UINT32 i;
        memcpy(m2, m, sizeof m);
        for (i = 0; i < nm; i++)
            if (m2[i].infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) {
                m2[i].sourceMode.width = 12345;
                m2[i].sourceMode.height = 777;
            }
        printf("sdc.validate_badmode=%ld\n", SetDisplayConfig(np, p, nm, m2, SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG));
    }
}

int main(void)
{
    printf("arch=%s\n", sizeof(void *) == 8 ? "x64" : "x86");
    monitor_setup();
    edd();
    gdcbs();
    qdc();
    devinfo();
    sdc();
    printf("done=1\n");
    return 0;
}
