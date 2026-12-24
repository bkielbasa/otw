/* raw1612: raw input, pointer messages for a mouse, touch and gestures on
 * a machine without a digitizer (#1612).
 *
 *   raw1612        raw input: devices, registration, WM_INPUT for
 *                  SendInput's mouse and keys, GetRawInputData,
 *                  GetRawInputBuffer, DefRawInputProc; touch, gestures
 *                  and the pointer API without EnableMouseInPointer.
 *   raw1612 ptr    EnableMouseInPointer(TRUE), then the pointer messages
 *                  SendInput's mouse makes and the pointer API for them.
 *
 * Handles and device names differ per machine: printed so the reader can
 * see what kind they are (null or not, the name's shape).
 */
#define _WIN32_WINNT 0x0A00
#define WINVER 0x0A00
#include <windows.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>
#include <wchar.h>

/* (NEXTRAWINPUTBLOCK's 64-bit form names it; no header defines it.) */
typedef unsigned __int64 QWORD;

#pragma comment(lib, "user32.lib")

static HWND win;
static int logging = 1;
static int nolegacy_seen;

static void hex(const char *tag, const void *p, UINT n) {
    const unsigned char *b = (const unsigned char *)p;
    UINT i;
    printf("%s len=%u:", tag, n);
    for (i = 0; i < n; i++) printf("%s%02x", (i % 4) ? "" : " ", b[i]);
    printf("\n");
}

static void err(const char *tag, UINT_PTR r) {
    printf("%s ret=%lld err=%lu\n", tag, (long long)(INT_PTR)r, GetLastError());
}

static void print_raw(const char *tag, RAWINPUT *ri) {
    printf("%s type=%lu size=%lu dev=%s wparam=%llu", tag, ri->header.dwType, ri->header.dwSize,
           ri->header.hDevice ? "set" : "null", (unsigned long long)ri->header.wParam);
    if (ri->header.dwType == RIM_TYPEMOUSE) {
        RAWMOUSE *m = &ri->data.mouse;
        printf(" usFlags=%#x btnflags=%#x btndata=%d rawbtn=%#lx x=%ld y=%ld extra=%#lx\n", m->usFlags, m->usButtonFlags,
               (short)m->usButtonData, m->ulRawButtons, m->lLastX, m->lLastY, m->ulExtraInformation);
    } else if (ri->header.dwType == RIM_TYPEKEYBOARD) {
        RAWKEYBOARD *k = &ri->data.keyboard;
        printf(" make=%#x flags=%#x res=%#x vkey=%#x msg=%#x extra=%#lx\n", k->MakeCode, k->Flags, k->Reserved, k->VKey,
               k->Message, k->ExtraInformation);
    } else {
        printf("\n");
    }
}

static void on_input(WPARAM wp, LPARAM lp) {
    UINT size = 0, r;
    BYTE buf[256];
    RAWINPUTHEADER hdr;
    printf("WM_INPUT wparam=%llu\n", (unsigned long long)wp);
    SetLastError(0);
    r = GetRawInputData((HRAWINPUT)lp, RID_INPUT, NULL, &size, sizeof(RAWINPUTHEADER));
    printf("  query input ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
    size = 0;
    r = GetRawInputData((HRAWINPUT)lp, RID_HEADER, NULL, &size, sizeof(RAWINPUTHEADER));
    printf("  query header ret=%d size=%u\n", (int)r, size);
    size = sizeof hdr;
    r = GetRawInputData((HRAWINPUT)lp, RID_HEADER, &hdr, &size, sizeof(RAWINPUTHEADER));
    printf("  header ret=%d type=%lu dwsize=%lu\n", (int)r, hdr.dwType, hdr.dwSize);
    size = 4;
    SetLastError(0);
    r = GetRawInputData((HRAWINPUT)lp, RID_INPUT, buf, &size, sizeof(RAWINPUTHEADER));
    printf("  small ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
    size = sizeof buf;
    SetLastError(0);
    r = GetRawInputData((HRAWINPUT)lp, RID_INPUT, buf, &size, sizeof(RAWINPUTHEADER) + 1);
    printf("  badhdr ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
    size = sizeof buf;
    SetLastError(0);
    r = GetRawInputData((HRAWINPUT)lp, 0x1234, buf, &size, sizeof(RAWINPUTHEADER));
    printf("  badcmd ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
    size = sizeof buf;
    r = GetRawInputData((HRAWINPUT)lp, RID_INPUT, buf, &size, sizeof(RAWINPUTHEADER));
    printf("  read ret=%d size=%u\n", (int)r, size);
    if ((int)r > 0) {
        print_raw("  raw", (RAWINPUT *)buf);
        hex("  bytes", buf, r);
    }
}

static LRESULT CALLBACK proc(HWND h, UINT m, WPARAM wp, LPARAM lp) {
    if (logging && ((m >= 0x0200 && m <= 0x02FF) || m == WM_INPUT || m == WM_INPUT_DEVICE_CHANGE || m == WM_KEYDOWN ||
                    m == WM_KEYUP || m == WM_CHAR || m == WM_SYSKEYDOWN || m == WM_TOUCH || m == WM_GESTURE)) {
        if (m != WM_INPUT) printf("msg %#x wparam=%#llx lparam=%#llx\n", m, (unsigned long long)wp, (unsigned long long)lp);
    }
    if (m == WM_INPUT) {
        if (logging) on_input(wp, lp);
        return DefWindowProcW(h, m, wp, lp);
    }
    if (m == WM_INPUT_DEVICE_CHANGE && logging) {
        RID_DEVICE_INFO info;
        UINT size = sizeof info;
        info.cbSize = sizeof info;
        UINT r = GetRawInputDeviceInfoW((HANDLE)lp, RIDI_DEVICEINFO, &info, &size);
        printf("  device-change info ret=%d type=%lu\n", (int)r, info.dwType);
    }
    if (m == WM_POINTERUPDATE || m == WM_POINTERDOWN || m == WM_POINTERUP || m == WM_POINTERENTER || m == WM_POINTERLEAVE ||
        m == WM_POINTERWHEEL) {
        UINT32 id = GET_POINTERID_WPARAM(wp);
        POINTER_INPUT_TYPE type = 0;
        POINTER_INFO info;
        BOOL ok;
        if (!logging) return DefWindowProcW(h, m, wp, lp);
        SetLastError(0);
        ok = GetPointerType(id, &type);
        printf("  GetPointerType(%u) ok=%d type=%lu err=%lu\n", id, ok, (unsigned long)type, GetLastError());
        memset(&info, 0xCC, sizeof info);
        SetLastError(0);
        ok = GetPointerInfo(id, &info);
        printf("  GetPointerInfo ok=%d err=%lu type=%lu id=%u frame=%u flags=%#x src=%s target=%s px=(%ld,%ld) hm=(%ld,%ld) "
               "raw=(%ld,%ld) hmraw=(%ld,%ld) time=%s hist=%u in=%d keys=%#x perf=%s btn=%d\n",
               ok, GetLastError(), (unsigned long)info.pointerType, info.pointerId, info.frameId, info.pointerFlags,
               info.sourceDevice ? "set" : "null", info.hwndTarget == h ? "win" : (info.hwndTarget ? "other" : "null"),
               info.ptPixelLocation.x, info.ptPixelLocation.y, info.ptHimetricLocation.x, info.ptHimetricLocation.y,
               info.ptPixelLocationRaw.x, info.ptPixelLocationRaw.y, info.ptHimetricLocationRaw.x,
               info.ptHimetricLocationRaw.y, info.dwTime ? "set" : "0", info.historyCount, info.InputData, info.dwKeyStates,
               info.PerformanceCount ? "set" : "0", (int)info.ButtonChangeType);
        hex("  info", &info, sizeof info);
        {
            POINTER_PEN_INFO pen;
            POINTER_TOUCH_INFO touch;
            POINTER_INFO frame[4];
            UINT32 count = 0, entries = 0, pointers = 0;
            SetLastError(0);
            ok = GetPointerPenInfo(id, &pen);
            printf("  GetPointerPenInfo ok=%d err=%lu\n", ok, GetLastError());
            SetLastError(0);
            ok = GetPointerTouchInfo(id, &touch);
            printf("  GetPointerTouchInfo ok=%d err=%lu\n", ok, GetLastError());
            SetLastError(0);
            ok = GetPointerFrameInfo(id, &count, NULL);
            printf("  GetPointerFrameInfo(null) ok=%d count=%u err=%lu\n", ok, count, GetLastError());
            count = 4;
            SetLastError(0);
            ok = GetPointerFrameInfo(id, &count, frame);
            printf("  GetPointerFrameInfo ok=%d count=%u err=%lu first=%u\n", ok, count, GetLastError(), ok ? frame[0].pointerId : 0);
            count = 0;
            SetLastError(0);
            ok = GetPointerFrameInfo(id, &count, frame);
            printf("  GetPointerFrameInfo(0) ok=%d count=%u err=%lu\n", ok, count, GetLastError());
            entries = 4;
            SetLastError(0);
            ok = GetPointerInfoHistory(id, &entries, frame);
            printf("  GetPointerInfoHistory ok=%d count=%u err=%lu\n", ok, entries, GetLastError());
            entries = 2; pointers = 2;
            SetLastError(0);
            ok = GetPointerFrameInfoHistory(id, &entries, &pointers, frame);
            printf("  GetPointerFrameInfoHistory ok=%d entries=%u pointers=%u err=%lu\n", ok, entries, pointers, GetLastError());
            {
                POINTER_TOUCH_INFO t[2];
                count = 2;
                SetLastError(0);
                ok = GetPointerFrameTouchInfo(id, &count, t);
                printf("  GetPointerFrameTouchInfo ok=%d count=%u err=%lu\n", ok, count, GetLastError());
                count = 1;
                SetLastError(0);
                ok = GetPointerFramePenInfo(id, &count, &pen);
                printf("  GetPointerFramePenInfo ok=%d count=%u err=%lu\n", ok, count, GetLastError());
            }
            {
                INPUT_TRANSFORM tr[2];
                memset(tr, 0xCC, sizeof tr);
                SetLastError(0);
                ok = GetPointerInputTransform(id, 1, tr);
                printf("  GetPointerInputTransform ok=%d err=%lu\n", ok, GetLastError());
                if (ok) hex("  transform", tr, sizeof tr[0]);
            }
            if (ok && info.sourceDevice) {
                RECT dev, disp;
                SetLastError(0);
                ok = GetPointerDeviceRects(info.sourceDevice, &dev, &disp);
                printf("  GetPointerDeviceRects ok=%d err=%lu dev=(%ld,%ld,%ld,%ld) disp=(%ld,%ld,%ld,%ld)\n", ok, GetLastError(),
                       dev.left, dev.top, dev.right, dev.bottom, disp.left, disp.top, disp.right, disp.bottom);
            }
            if (info.sourceDevice) {
                RECT dev, disp;
                POINTER_DEVICE_INFO di;
                UINT32 n = 0;
                memset(&dev, 0xCC, sizeof dev);
                memset(&disp, 0xCC, sizeof disp);
                SetLastError(0);
                ok = GetPointerDeviceRects(info.sourceDevice, &dev, &disp);
                printf("  GetPointerDeviceRects(src) ok=%d err=%lu dev=(%ld,%ld,%ld,%ld) disp=(%ld,%ld,%ld,%ld) screen=(%d,%d)\n", ok,
                       GetLastError(), dev.left, dev.top, dev.right, dev.bottom, disp.left, disp.top, disp.right, disp.bottom,
                       GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
                SetLastError(0);
                ok = GetPointerDevice(info.sourceDevice, &di);
                printf("  GetPointerDevice(src) ok=%d err=%lu\n", ok, GetLastError());
                SetLastError(0);
                ok = GetPointerDeviceProperties(info.sourceDevice, &n, NULL);
                printf("  GetPointerDeviceProperties(src) ok=%d n=%u err=%lu\n", ok, n, GetLastError());
            }
            SetLastError(0);
            ok = SkipPointerFrameMessages(id);
            printf("  SkipPointerFrameMessages ok=%d err=%lu\n", ok, GetLastError());
        }
    }
    if (m == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcW(h, m, wp, lp);
}

static void pump(void) {
    MSG msg;
    DWORD until = GetTickCount() + 300;
    while (GetTickCount() < until) {
        while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Sleep(10);
    }
}

static void mouse(LONG dx, LONG dy, DWORD data, DWORD flags) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_MOUSE;
    in.mi.dx = dx;
    in.mi.dy = dy;
    in.mi.mouseData = data;
    in.mi.dwFlags = flags;
    in.mi.dwExtraInfo = 0x1234;
    printf("SendInput mouse dx=%ld dy=%ld data=%ld flags=%#lx ret=%u\n", dx, dy, (long)data, flags, SendInput(1, &in, sizeof in));
}

static void key(WORD vk, WORD scan, DWORD flags) {
    INPUT in;
    memset(&in, 0, sizeof in);
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = scan;
    in.ki.dwFlags = flags;
    in.ki.dwExtraInfo = 0x5678;
    printf("SendInput key vk=%#x scan=%#x flags=%#lx ret=%u\n", vk, scan, flags, SendInput(1, &in, sizeof in));
}

static void make_window(void) {
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"raw1612";
    wc.hCursor = LoadCursor(NULL, IDC_ARROW);
    RegisterClassW(&wc);
    win = CreateWindowExW(WS_EX_TOPMOST, L"raw1612", L"raw1612", WS_POPUP | WS_VISIBLE, 100, 100, 400, 300, NULL, NULL,
                          wc.hInstance, NULL);
    SetForegroundWindow(win);
    SetCursorPos(300, 250);
    pump();
}

static void devices(void) {
    UINT n = 0, r, i;
    RAWINPUTDEVICELIST list[32];
    printf("sizeof RAWINPUTDEVICELIST=%u RAWINPUTHEADER=%u RAWINPUT=%u RAWMOUSE=%u RAWKEYBOARD=%u RAWHID=%u RID_DEVICE_INFO=%u "
           "RAWINPUTDEVICE=%u\n",
           (UINT)sizeof(RAWINPUTDEVICELIST), (UINT)sizeof(RAWINPUTHEADER), (UINT)sizeof(RAWINPUT), (UINT)sizeof(RAWMOUSE),
           (UINT)sizeof(RAWKEYBOARD), (UINT)sizeof(RAWHID), (UINT)sizeof(RID_DEVICE_INFO), (UINT)sizeof(RAWINPUTDEVICE));
    SetLastError(0);
    r = GetRawInputDeviceList(NULL, &n, sizeof(RAWINPUTDEVICELIST));
    printf("list count ret=%d n=%u err=%lu\n", (int)r, n, GetLastError());
    SetLastError(0);
    r = GetRawInputDeviceList(NULL, &n, sizeof(RAWINPUTDEVICELIST) + 1);
    err("list badsize", r);
    {
        UINT one = 1;
        SetLastError(0);
        r = GetRawInputDeviceList(list, &one, sizeof(RAWINPUTDEVICELIST));
        printf("list small ret=%d n=%u err=%lu\n", (int)r, one, GetLastError());
    }
    SetLastError(0);
    r = GetRawInputDeviceList(NULL, NULL, sizeof(RAWINPUTDEVICELIST));
    err("list nullcount", r);
    n = 32;
    r = GetRawInputDeviceList(list, &n, sizeof(RAWINPUTDEVICELIST));
    printf("list ret=%d n=%u\n", (int)r, n);
    for (i = 0; i < r && i < 32; i++) {
        WCHAR name[512];
        char nameA[512];
        UINT size = 0, got;
        RID_DEVICE_INFO info;
        HANDLE d = list[i].hDevice;
        printf("dev %u type=%lu handle=%#llx\n", i, list[i].dwType, (unsigned long long)(UINT_PTR)d);
        SetLastError(0);
        got = GetRawInputDeviceInfoW(d, RIDI_DEVICENAME, NULL, &size);
        printf("  nameW query ret=%d size=%u err=%lu\n", (int)got, size, GetLastError());
        size = 512;
        got = GetRawInputDeviceInfoW(d, RIDI_DEVICENAME, name, &size);
        printf("  nameW ret=%d size=%u name=%ls\n", (int)got, size, name);
        size = 3;
        SetLastError(0);
        got = GetRawInputDeviceInfoW(d, RIDI_DEVICENAME, name, &size);
        printf("  nameW small ret=%d size=%u err=%lu\n", (int)got, size, GetLastError());
        size = 0;
        got = GetRawInputDeviceInfoA(d, RIDI_DEVICENAME, NULL, &size);
        printf("  nameA query ret=%d size=%u\n", (int)got, size);
        size = 512;
        got = GetRawInputDeviceInfoA(d, RIDI_DEVICENAME, nameA, &size);
        printf("  nameA ret=%d size=%u\n", (int)got, size);
        size = 0;
        SetLastError(0);
        got = GetRawInputDeviceInfoW(d, RIDI_DEVICEINFO, NULL, &size);
        printf("  info query ret=%d size=%u err=%lu\n", (int)got, size, GetLastError());
        memset(&info, 0xCC, sizeof info);
        info.cbSize = sizeof info;
        size = sizeof info;
        got = GetRawInputDeviceInfoW(d, RIDI_DEVICEINFO, &info, &size);
        printf("  info ret=%d size=%u type=%lu\n", (int)got, size, info.dwType);
        hex("  info", &info, sizeof info);
        info.cbSize = 0;
        size = sizeof info;
        SetLastError(0);
        got = GetRawInputDeviceInfoW(d, RIDI_DEVICEINFO, &info, &size);
        printf("  info cbsize0 ret=%d size=%u err=%lu\n", (int)got, size, GetLastError());
        info.cbSize = sizeof info;
        size = 8;
        SetLastError(0);
        got = GetRawInputDeviceInfoW(d, RIDI_DEVICEINFO, &info, &size);
        printf("  info small ret=%d size=%u err=%lu\n", (int)got, size, GetLastError());
        size = 0;
        SetLastError(0);
        got = GetRawInputDeviceInfoW(d, RIDI_PREPARSEDDATA, NULL, &size);
        printf("  preparsed query ret=%d size=%u err=%lu\n", (int)got, size, GetLastError());
        size = 0;
        SetLastError(0);
        got = GetRawInputDeviceInfoW(d, 0x12345, NULL, &size);
        printf("  badcmd ret=%d size=%u err=%lu\n", (int)got, size, GetLastError());
    }
    {
        UINT size = 64;
        RID_DEVICE_INFO info;
        info.cbSize = sizeof info;
        size = sizeof info;
        SetLastError(0);
        r = GetRawInputDeviceInfoW(NULL, RIDI_DEVICEINFO, &info, &size);
        printf("info nullhandle ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
        size = sizeof info;
        SetLastError(0);
        r = GetRawInputDeviceInfoW((HANDLE)(UINT_PTR)0x12345, RIDI_DEVICEINFO, &info, &size);
        printf("info badhandle ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
    }
}

static void registered(const char *tag) {
    RAWINPUTDEVICE got[8];
    UINT n = 0, r, i;
    SetLastError(0);
    r = GetRegisteredRawInputDevices(NULL, &n, sizeof(RAWINPUTDEVICE));
    printf("%s registered count ret=%d n=%u err=%lu\n", tag, (int)r, n, GetLastError());
    if (n > 1) {
        UINT one = 1;
        SetLastError(0);
        r = GetRegisteredRawInputDevices(got, &one, sizeof(RAWINPUTDEVICE));
        printf("%s registered small ret=%d n=%u err=%lu\n", tag, (int)r, one, GetLastError());
    }
    n = 8;
    r = GetRegisteredRawInputDevices(got, &n, sizeof(RAWINPUTDEVICE));
    printf("%s registered ret=%d n=%u\n", tag, (int)r, n);
    for (i = 0; i < r && i < 8; i++)
        printf("  page=%#x usage=%#x flags=%#lx target=%s\n", got[i].usUsagePage, got[i].usUsage, got[i].dwFlags,
               got[i].hwndTarget == win ? "win" : (got[i].hwndTarget ? "other" : "null"));
}

static BOOL reg(const char *tag, USHORT page, USHORT usage, DWORD flags, HWND target, UINT size) {
    RAWINPUTDEVICE d;
    BOOL ok;
    d.usUsagePage = page;
    d.usUsage = usage;
    d.dwFlags = flags;
    d.hwndTarget = target;
    SetLastError(0);
    ok = RegisterRawInputDevices(&d, 1, size);
    printf("reg %s ok=%d err=%lu\n", tag, ok, GetLastError());
    return ok;
}

static void registration(void) {
    UINT s = sizeof(RAWINPUTDEVICE);
    registered("none");
    reg("badsize", 1, 2, 0, win, s + 1);
    reg("remove-hwnd", 1, 2, RIDEV_REMOVE, win, s);
    reg("remove-unreg", 1, 2, RIDEV_REMOVE, NULL, s);
    reg("sink-null", 1, 2, RIDEV_INPUTSINK, NULL, s);
    reg("exinputsink-null", 1, 2, RIDEV_EXINPUTSINK, NULL, s);
    reg("pageonly-usage", 1, 2, RIDEV_PAGEONLY, win, s);
    reg("pageonly", 1, 0, RIDEV_PAGEONLY, win, s);
    registered("pageonly");
    reg("remove-pageonly", 1, 0, RIDEV_REMOVE | RIDEV_PAGEONLY, NULL, s);
    reg("excludeonly", 1, 2, RIDEV_EXCLUDE, NULL, s);
    registered("exclude");
    reg("remove-exclude", 1, 2, RIDEV_REMOVE, NULL, s);
    reg("badflag", 1, 2, 0x80000000, win, s);
    reg("nolegacy-kbd-hotkeys", 1, 6, RIDEV_NOHOTKEYS, win, s);
    reg("capture-without-nolegacy", 1, 2, RIDEV_CAPTUREMOUSE, win, s);
    reg("capture-mouse", 1, 2, RIDEV_CAPTUREMOUSE | RIDEV_NOLEGACY, win, s);
    reg("nolegacy-hid", 1, 4, RIDEV_NOLEGACY, win, s);
    reg("badhwnd", 1, 2, 0, (HWND)(UINT_PTR)0x1234560, s);
    reg("null-target", 1, 2, 0, NULL, s);
    registered("null-target");
    reg("mouse", 1, 2, 0, win, s);
    reg("mouse-again", 1, 2, RIDEV_DEVNOTIFY, win, s);
    {
        RAWINPUTDEVICE d[2] = {{1, 6, 0, win}, {1, 6, RIDEV_REMOVE, NULL}};
        SetLastError(0);
        printf("reg pair-same ok=%d err=%lu\n", RegisterRawInputDevices(d, 2, s), GetLastError());
    }
    registered("mouse");
    SetLastError(0);
    printf("reg zero ok=%d err=%lu\n", RegisterRawInputDevices(NULL, 0, s), GetLastError());
    SetLastError(0);
    printf("reg null1 ok=%d err=%lu\n", RegisterRawInputDevices(NULL, 1, s), GetLastError());
    {
        UINT n = 8;
        SetLastError(0);
        UINT r = GetRegisteredRawInputDevices(NULL, &n, s + 1);
        printf("registered badsize ret=%d n=%u err=%lu\n", (int)r, n, GetLastError());
    }
}

static void read_buffer(const char *tag) {
    UINT size = 0, r, i;
    __declspec(align(8)) BYTE buf[4096];
    SetLastError(0);
    r = GetRawInputBuffer(NULL, &size, sizeof(RAWINPUTHEADER));
    printf("%s buffer query ret=%d size=%u err=%lu\n", tag, (int)r, size, GetLastError());
    size = 8;
    SetLastError(0);
    r = GetRawInputBuffer((RAWINPUT *)buf, &size, sizeof(RAWINPUTHEADER));
    printf("%s buffer small ret=%d size=%u err=%lu\n", tag, (int)r, size, GetLastError());
    size = sizeof buf;
    SetLastError(0);
    r = GetRawInputBuffer((RAWINPUT *)buf, &size, sizeof(RAWINPUTHEADER) + 1);
    printf("%s buffer badhdr ret=%d size=%u err=%lu\n", tag, (int)r, size, GetLastError());
    size = sizeof buf;
    SetLastError(0);
    r = GetRawInputBuffer((RAWINPUT *)buf, &size, sizeof(RAWINPUTHEADER));
    printf("%s buffer ret=%d size=%u err=%lu\n", tag, (int)r, size, GetLastError());
    if ((int)r > 0) {
        RAWINPUT *p = (RAWINPUT *)buf;
        for (i = 0; i < r; i++) {
            UINT offset = (UINT)((BYTE *)p - buf);
            printf("  rec %u offset=%u\n", i, offset);
            hex("  rec", p, p->header.dwSize ? p->header.dwSize + 8 : 32);
            print_raw("  raw", p);
            p = NEXTRAWINPUTBLOCK(p);
        }
        printf("  end offset=%u\n", (UINT)((BYTE *)p - buf));
    }
    {
        RAWINPUT *list[1] = {(RAWINPUT *)buf};
        SetLastError(0);
        printf("%s DefRawInputProc(0) ret=%lld err=%lu\n", tag, (long long)DefRawInputProc(list, 0, sizeof(RAWINPUTHEADER)), GetLastError());
        SetLastError(0);
        printf("%s DefRawInputProc(1) ret=%lld err=%lu\n", tag, (long long)DefRawInputProc(list, 1, sizeof(RAWINPUTHEADER)), GetLastError());
        SetLastError(0);
        printf("%s DefRawInputProc(badhdr) ret=%lld err=%lu\n", tag, (long long)DefRawInputProc(list, 1, sizeof(RAWINPUTHEADER) - 1), GetLastError());
        SetLastError(0);
        printf("%s DefRawInputProc(null) ret=%lld err=%lu\n", tag, (long long)DefRawInputProc(NULL, 1, sizeof(RAWINPUTHEADER)), GetLastError());
    }
}

/* `raw1612 child FLAGS`: a background process with the keyboard and the
   mouse registered with FLAGS for a window of its own that is not the
   foreground, printing what it gets while the parent types. */
static int child_main(DWORD flags) {
    HANDLE ready = OpenEventW(EVENT_MODIFY_STATE, FALSE, L"raw1612-ready");
    RAWINPUTDEVICE d[2];
    WNDCLASSW wc;
    memset(&wc, 0, sizeof wc);
    wc.lpfnWndProc = proc;
    wc.hInstance = GetModuleHandleW(NULL);
    wc.lpszClassName = L"raw1612c";
    RegisterClassW(&wc);
    win = CreateWindowExW(0, L"raw1612c", L"child", WS_POPUP, 0, 0, 50, 50, NULL, NULL, wc.hInstance, NULL);
    d[0].usUsagePage = 1; d[0].usUsage = 6; d[0].dwFlags = flags; d[0].hwndTarget = win;
    d[1].usUsagePage = 1; d[1].usUsage = 2; d[1].dwFlags = flags; d[1].hwndTarget = win;
    SetLastError(0);
    printf("child flags=%#lx reg ok=%d err=%lu\n", flags, RegisterRawInputDevices(d, 2, sizeof d[0]), GetLastError());
    SetEvent(ready);
    {
        MSG msg;
        DWORD until = GetTickCount() + 1500;
        while (GetTickCount() < until) {
            while (PeekMessageW(&msg, NULL, 0, 0, PM_REMOVE)) DispatchMessageW(&msg);
            Sleep(10);
        }
    }
    printf("child done\n");
    return 0;
}

static void sink_child(const char *flags) {
    HANDLE ready = CreateEventW(NULL, TRUE, FALSE, L"raw1612-ready");
    WCHAR self[MAX_PATH], line[MAX_PATH + 40];
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    HANDLE out = GetStdHandle(STD_OUTPUT_HANDLE);
    SetHandleInformation(out, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
    GetModuleFileNameW(NULL, self, MAX_PATH);
    swprintf(line, MAX_PATH + 40, L"\"%ls\" child %hs", self, flags);
    memset(&si, 0, sizeof si);
    si.cb = sizeof si;
    si.dwFlags = STARTF_USESTDHANDLES;
    si.hStdOutput = out;
    si.hStdError = out;
    si.hStdInput = GetStdHandle(STD_INPUT_HANDLE);
    if (!CreateProcessW(NULL, line, NULL, NULL, TRUE, 0, NULL, NULL, &si, &pi)) {
        printf("child start failed err=%lu\n", GetLastError());
        return;
    }
    WaitForSingleObject(ready, 5000);
    SetForegroundWindow(win);
    pump();
    printf("parent foreground=%d\n", GetForegroundWindow() == win);
    logging = 0;
    key('G', 0, 0);
    key('G', 0, KEYEVENTF_KEYUP);
    mouse(1, 0, 0, MOUSEEVENTF_MOVE);
    pump();
    logging = 1;
    WaitForSingleObject(pi.hProcess, 10000);
    CloseHandle(pi.hProcess);
    CloseHandle(pi.hThread);
    CloseHandle(ready);
}

static void events(void) {
    MSG msg;
    printf("== mouse moves, buttons, wheel\n");
    mouse(5, -3, 0, MOUSEEVENTF_MOVE);
    pump();
    mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN);
    mouse(0, 0, 0, MOUSEEVENTF_LEFTUP);
    mouse(0, 0, 0, MOUSEEVENTF_RIGHTDOWN | MOUSEEVENTF_RIGHTUP);
    mouse(0, 0, 0, MOUSEEVENTF_MIDDLEDOWN);
    mouse(0, 0, 0, MOUSEEVENTF_MIDDLEUP);
    mouse(0, 0, XBUTTON1, MOUSEEVENTF_XDOWN);
    mouse(0, 0, XBUTTON1, MOUSEEVENTF_XUP);
    pump();
    mouse(0, 0, (DWORD)-120, MOUSEEVENTF_WHEEL);
    mouse(0, 0, 60, MOUSEEVENTF_HWHEEL);
    pump();
    printf("== absolute moves\n");
    mouse(32768, 32768, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE);
    mouse(16384, 16384, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK);
    SetCursorPos(300, 250);
    pump();
    printf("== moves with button\n");
    mouse(2, 2, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_LEFTDOWN);
    mouse(0, 0, 0, MOUSEEVENTF_LEFTUP);
    pump();
    printf("== keyboard\n");
    reg("keyboard", 1, 6, 0, win, sizeof(RAWINPUTDEVICE));
    key('A', 0, 0);
    key('A', 0, KEYEVENTF_KEYUP);
    key('B', 0x30, 0);
    key('B', 0x30, KEYEVENTF_KEYUP);
    key(VK_RCONTROL, 0, 0);
    key(VK_RCONTROL, 0, KEYEVENTF_KEYUP);
    key(VK_CONTROL, 0x1D, KEYEVENTF_EXTENDEDKEY);
    key(VK_CONTROL, 0x1D, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    key(0, 0x1E, KEYEVENTF_SCANCODE);
    key(0, 0x1E, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP);
    key(0, 0x104, KEYEVENTF_UNICODE);
    key(0, 0x104, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
    key(VK_LEFT, 0, KEYEVENTF_EXTENDEDKEY);
    key(VK_LEFT, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    pump();
    printf("== GetRawInputBuffer with three moves waiting\n");
    logging = 0;
    mouse(1, 1, 0, MOUSEEVENTF_MOVE);
    mouse(2, 2, 0, MOUSEEVENTF_MOVE);
    key('C', 0, 0);
    Sleep(100);
    /* (Only the messages before WM_INPUT: the raw input stays.) */
    while (PeekMessageW(&msg, NULL, 0, WM_INPUT - 1, PM_REMOVE)) DispatchMessageW(&msg);
    logging = 1;
    read_buffer("buf");
    printf("  WM_INPUT left: %d\n", PeekMessageW(&msg, NULL, WM_INPUT, WM_INPUT, PM_NOREMOVE));
    key('C', 0, KEYEVENTF_KEYUP);
    logging = 0;
    pump();
    logging = 1;
    printf("== nolegacy\n");
    reg("mouse-nolegacy", 1, 2, RIDEV_NOLEGACY, win, sizeof(RAWINPUTDEVICE));
    reg("kbd-nolegacy", 1, 6, RIDEV_NOLEGACY, win, sizeof(RAWINPUTDEVICE));
    mouse(3, 0, 0, MOUSEEVENTF_MOVE);
    mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN);
    mouse(0, 0, 0, MOUSEEVENTF_LEFTUP);
    key('D', 0, 0);
    key('D', 0, KEYEVENTF_KEYUP);
    pump();
    printf("== background (no inputsink)\n");
    reg("mouse", 1, 2, 0, win, sizeof(RAWINPUTDEVICE));
    reg("kbd", 1, 6, 0, win, sizeof(RAWINPUTDEVICE));
    {
        HWND other = CreateWindowExW(WS_EX_TOPMOST, L"STATIC", L"other", WS_POPUP | WS_VISIBLE, 600, 100, 200, 200, NULL, NULL,
                                      NULL, NULL);
        SetForegroundWindow(other);
        pump();
        printf("foreground other=%d\n", GetForegroundWindow() == other);
        key('E', 0, 0);
        key('E', 0, KEYEVENTF_KEYUP);
        pump();
        reg("kbd-sink", 1, 6, RIDEV_INPUTSINK, win, sizeof(RAWINPUTDEVICE));
        key('F', 0, 0);
        key('F', 0, KEYEVENTF_KEYUP);
        pump();
        DestroyWindow(other);
        SetForegroundWindow(win);
        pump();
    }
    printf("== another process in the background\n");
    sink_child("0");
    sink_child("256");
    sink_child("4096");
    printf("== remove\n");
    reg("remove-mouse", 1, 2, RIDEV_REMOVE, NULL, sizeof(RAWINPUTDEVICE));
    reg("remove-kbd", 1, 6, RIDEV_REMOVE, NULL, sizeof(RAWINPUTDEVICE));
    registered("removed");
    mouse(1, 0, 0, MOUSEEVENTF_MOVE);
    pump();
    printf("== devnotify\n");
    reg("devnotify", 1, 2, RIDEV_DEVNOTIFY, win, sizeof(RAWINPUTDEVICE));
    pump();
    reg("devnotify-kbd", 1, 6, RIDEV_DEVNOTIFY, win, sizeof(RAWINPUTDEVICE));
    pump();
    registered("devnotify");
    printf("== destroy target\n");
    DestroyWindow(win);
    registered("destroyed");
}

/* GetGestureConfig for GID_ZOOM ... GID_PRESSANDTAP. */
static void gesture_ids(const char *tag, DWORD flags) {
    GESTURECONFIG cfg[5];
    UINT n = 5, i;
    BOOL ok;
    memset(cfg, 0xCC, sizeof cfg);
    for (i = 0; i < 5; i++) cfg[i].dwID = GID_ZOOM + i;
    SetLastError(0);
    ok = GetGestureConfig(win, 0, flags, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig %s ok=%d n=%u err=%lu\n", tag, ok, n, GetLastError());
    for (i = 0; ok && i < n && i < 5; i++) printf("  id=%lu want=%#lx block=%#lx\n", cfg[i].dwID, cfg[i].dwWant, cfg[i].dwBlock);
}

static void touch(void) {
    BOOL ok;
    ULONG flags = 0xCC;
    TOUCHINPUT ti[2];
    GESTUREINFO gi;
    GESTURECONFIG cfg[8];
    UINT n, i;
    printf("SM_DIGITIZER=%d SM_MAXIMUMTOUCHES=%d SM_TABLETPC=%d SM_MOUSEPRESENT=%d SM_CMOUSEBUTTONS=%d SM_MOUSEWHEELPRESENT=%d "
           "SM_MOUSEHORIZONTALWHEELPRESENT=%d SM_CONVERTIBLESLATEMODE=%d SM_SYSTEMDOCKED=%d\n",
           GetSystemMetrics(SM_DIGITIZER), GetSystemMetrics(SM_MAXIMUMTOUCHES), GetSystemMetrics(SM_TABLETPC),
           GetSystemMetrics(SM_MOUSEPRESENT), GetSystemMetrics(SM_CMOUSEBUTTONS), GetSystemMetrics(SM_MOUSEWHEELPRESENT),
           GetSystemMetrics(SM_MOUSEHORIZONTALWHEELPRESENT), GetSystemMetrics(SM_CONVERTIBLESLATEMODE),
           GetSystemMetrics(SM_SYSTEMDOCKED));
    printf("sizeof TOUCHINPUT=%u GESTUREINFO=%u GESTURECONFIG=%u POINTER_INFO=%u POINTER_TOUCH_INFO=%u POINTER_PEN_INFO=%u "
           "POINTER_DEVICE_INFO=%u INPUT_TRANSFORM=%u\n",
           (UINT)sizeof(TOUCHINPUT), (UINT)sizeof(GESTUREINFO), (UINT)sizeof(GESTURECONFIG), (UINT)sizeof(POINTER_INFO),
           (UINT)sizeof(POINTER_TOUCH_INFO), (UINT)sizeof(POINTER_PEN_INFO), (UINT)sizeof(POINTER_DEVICE_INFO),
           (UINT)sizeof(INPUT_TRANSFORM));
    SetLastError(0);
    ok = IsTouchWindow(win, &flags);
    printf("IsTouchWindow before ok=%d flags=%#lx err=%lu\n", ok, flags, GetLastError());
    SetLastError(0);
    ok = IsTouchWindow(win, NULL);
    printf("IsTouchWindow null ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = RegisterTouchWindow(win, 0);
    printf("RegisterTouchWindow ok=%d err=%lu\n", ok, GetLastError());
    flags = 0xCC;
    ok = IsTouchWindow(win, &flags);
    printf("IsTouchWindow after ok=%d flags=%#lx\n", ok, flags);
    SetLastError(0);
    ok = RegisterTouchWindow(win, TWF_FINETOUCH | TWF_WANTPALM);
    flags = 0xCC;
    printf("RegisterTouchWindow fine ok=%d err=%lu is=%d", ok, GetLastError(), IsTouchWindow(win, &flags));
    printf(" flags=%#lx\n", flags);
    SetLastError(0);
    ok = RegisterTouchWindow(win, 0x100);
    printf("RegisterTouchWindow badflag ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = RegisterTouchWindow(NULL, 0);
    printf("RegisterTouchWindow null ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = UnregisterTouchWindow(win);
    printf("UnregisterTouchWindow ok=%d err=%lu is=%d\n", ok, GetLastError(), IsTouchWindow(win, NULL));
    SetLastError(0);
    ok = UnregisterTouchWindow(win);
    printf("UnregisterTouchWindow again ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = UnregisterTouchWindow(NULL);
    printf("UnregisterTouchWindow null ok=%d err=%lu\n", ok, GetLastError());
    {
        HWND other = CreateWindowExW(0, L"STATIC", L"x", WS_POPUP, 0, 0, 10, 10, NULL, NULL, NULL, NULL);
        DWORD tid = GetWindowThreadProcessId(GetDesktopWindow(), NULL);
        SetLastError(0);
        ok = RegisterTouchWindow(GetDesktopWindow(), 0);
        printf("RegisterTouchWindow desktop ok=%d err=%lu (desktop tid %s)\n", ok, GetLastError(), tid == GetCurrentThreadId() ? "ours" : "other");
        DestroyWindow(other);
    }
    SetLastError(0);
    ok = GetTouchInputInfo((HTOUCHINPUT)(UINT_PTR)0x1234, 1, ti, sizeof(TOUCHINPUT));
    printf("GetTouchInputInfo bad ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = GetTouchInputInfo(NULL, 1, ti, sizeof(TOUCHINPUT));
    printf("GetTouchInputInfo null ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = GetTouchInputInfo((HTOUCHINPUT)(UINT_PTR)0x1234, 1, ti, sizeof(TOUCHINPUT) - 1);
    printf("GetTouchInputInfo badsize ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = CloseTouchInputHandle((HTOUCHINPUT)(UINT_PTR)0x1234);
    printf("CloseTouchInputHandle bad ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = CloseTouchInputHandle(NULL);
    printf("CloseTouchInputHandle null ok=%d err=%lu\n", ok, GetLastError());
    gi.cbSize = sizeof gi;
    SetLastError(0);
    ok = GetGestureInfo((HGESTUREINFO)(UINT_PTR)0x1234, &gi);
    printf("GetGestureInfo bad ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = GetGestureInfo(NULL, &gi);
    printf("GetGestureInfo null ok=%d err=%lu\n", ok, GetLastError());
    gi.cbSize = 0;
    SetLastError(0);
    ok = GetGestureInfo((HGESTUREINFO)(UINT_PTR)0x1234, &gi);
    printf("GetGestureInfo cbsize0 ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = GetGestureExtraArgs((HGESTUREINFO)(UINT_PTR)0x1234, 4, (PBYTE)&n);
    printf("GetGestureExtraArgs bad ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = CloseGestureInfoHandle((HGESTUREINFO)(UINT_PTR)0x1234);
    printf("CloseGestureInfoHandle bad ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = CloseGestureInfoHandle(NULL);
    printf("CloseGestureInfoHandle null ok=%d err=%lu\n", ok, GetLastError());
    /* Gesture configuration. */
    gesture_ids("valid-default", 0);
    gesture_ids("valid-default-ancestors", GCF_INCLUDE_ANCESTORS);
    {
        HWND child = CreateWindowExW(0, L"STATIC", L"c", WS_CHILD | WS_VISIBLE, 0, 0, 10, 10, win, NULL, NULL, NULL);
        GESTURECONFIG one = {GID_ZOOM, 0, GC_ZOOM};
        SetLastError(0);
        ok = SetGestureConfig(win, 0, 1, &one, sizeof one);
        printf("SetGestureConfig parent-block-zoom ok=%d err=%lu\n", ok, GetLastError());
        n = 1;
        one.dwID = GID_ZOOM;
        ok = GetGestureConfig(child, 0, 0, &n, &one, sizeof one);
        printf("GetGestureConfig child ok=%d n=%u id=%lu want=%#lx block=%#lx\n", ok, n, one.dwID, one.dwWant, one.dwBlock);
        n = 1;
        one.dwID = GID_ZOOM;
        ok = GetGestureConfig(child, 0, GCF_INCLUDE_ANCESTORS, &n, &one, sizeof one);
        printf("GetGestureConfig child-ancestors ok=%d n=%u id=%lu want=%#lx block=%#lx\n", ok, n, one.dwID, one.dwWant, one.dwBlock);
        DestroyWindow(child);
    }
    {
        GESTURECONFIG two[2] = {{GID_ROTATE, GC_ROTATE, 0}, {GID_PRESSANDTAP, 0, GC_PRESSANDTAP}};
        SetLastError(0);
        ok = SetGestureConfig(win, 0, 2, two, sizeof two[0]);
        printf("SetGestureConfig rotate-pat ok=%d err=%lu\n", ok, GetLastError());
        gesture_ids("valid-after-rotate-pat", 0);
        two[0].dwID = GID_TWOFINGERTAP; two[0].dwWant = 0x2; two[0].dwBlock = 0;
        SetLastError(0);
        ok = SetGestureConfig(win, 0, 1, two, sizeof two[0]);
        printf("SetGestureConfig tft-badbit ok=%d err=%lu\n", ok, GetLastError());
        gesture_ids("valid-after-tft-badbit", 0);
        two[0].dwID = GID_BEGIN; two[0].dwWant = 1; two[0].dwBlock = 0;
        SetLastError(0);
        ok = SetGestureConfig(win, 0, 1, two, sizeof two[0]);
        printf("SetGestureConfig begin ok=%d err=%lu\n", ok, GetLastError());
        SetLastError(0);
        ok = SetGestureConfig(win, 1, 1, two, sizeof two[0]);
        printf("SetGestureConfig reserved1 ok=%d err=%lu\n", ok, GetLastError());
        n = 1;
        two[0].dwID = GID_ZOOM;
        SetLastError(0);
        ok = GetGestureConfig(win, 0, 0x4, &n, two, sizeof two[0]);
        printf("GetGestureConfig badflag ok=%d err=%lu\n", ok, GetLastError());
    }
    n = 8;
    memset(cfg, 0xCC, sizeof cfg);
    for (i = 0; i < 8; i++) cfg[i].dwID = i;
    SetLastError(0);
    ok = GetGestureConfig(win, 0, 0, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig default ok=%d n=%u err=%lu\n", ok, n, GetLastError());
    for (i = 0; ok && i < n && i < 8; i++) printf("  id=%lu want=%#lx block=%#lx\n", cfg[i].dwID, cfg[i].dwWant, cfg[i].dwBlock);
    n = 8;
    memset(cfg, 0, sizeof cfg);
    SetLastError(0);
    ok = GetGestureConfig(win, 0, 0, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig ids0 ok=%d n=%u err=%lu\n", ok, n, GetLastError());
    for (i = 0; ok && i < n && i < 8; i++) printf("  id=%lu want=%#lx block=%#lx\n", cfg[i].dwID, cfg[i].dwWant, cfg[i].dwBlock);
    n = 3;
    cfg[0].dwID = GID_ZOOM; cfg[1].dwID = GID_PAN; cfg[2].dwID = GID_ROTATE;
    SetLastError(0);
    ok = GetGestureConfig(win, 0, GCF_INCLUDE_ANCESTORS, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig ancestors ok=%d n=%u err=%lu\n", ok, n, GetLastError());
    for (i = 0; ok && i < n && i < 3; i++) printf("  id=%lu want=%#lx block=%#lx\n", cfg[i].dwID, cfg[i].dwWant, cfg[i].dwBlock);
    n = 1;
    SetLastError(0);
    ok = GetGestureConfig(win, 0, 0, &n, cfg, sizeof(GESTURECONFIG) - 1);
    printf("GetGestureConfig badsize ok=%d n=%u err=%lu\n", ok, n, GetLastError());
    n = 0;
    SetLastError(0);
    ok = GetGestureConfig(win, 0, 0, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig n0 ok=%d n=%u err=%lu\n", ok, n, GetLastError());
    n = 1;
    SetLastError(0);
    ok = GetGestureConfig(NULL, 0, 0, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig nullwin ok=%d n=%u err=%lu\n", ok, n, GetLastError());
    cfg[0].dwID = GID_PAN; cfg[0].dwWant = GC_PAN_WITH_SINGLE_FINGER_VERTICALLY; cfg[0].dwBlock = GC_PAN_WITH_GUTTER;
    cfg[1].dwID = 0; cfg[1].dwWant = GC_ALLGESTURES; cfg[1].dwBlock = 0;
    SetLastError(0);
    ok = SetGestureConfig(win, 0, 1, cfg, sizeof(GESTURECONFIG));
    printf("SetGestureConfig pan ok=%d err=%lu\n", ok, GetLastError());
    n = 8;
    memset(cfg, 0xCC, sizeof cfg);
    for (i = 0; i < 8; i++) cfg[i].dwID = i;
    ok = GetGestureConfig(win, 0, 0, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig after ok=%d n=%u\n", ok, n);
    for (i = 0; ok && i < n && i < 8; i++) printf("  id=%lu want=%#lx block=%#lx\n", cfg[i].dwID, cfg[i].dwWant, cfg[i].dwBlock);
    gesture_ids("valid-after-pan", 0);
    cfg[0].dwID = 0; cfg[0].dwWant = GC_ALLGESTURES; cfg[0].dwBlock = 0;
    SetLastError(0);
    ok = SetGestureConfig(win, 0, 1, cfg, sizeof(GESTURECONFIG));
    printf("SetGestureConfig all ok=%d err=%lu\n", ok, GetLastError());
    n = 8;
    memset(cfg, 0xCC, sizeof cfg);
    for (i = 0; i < 8; i++) cfg[i].dwID = i;
    ok = GetGestureConfig(win, 0, 0, &n, cfg, sizeof(GESTURECONFIG));
    printf("GetGestureConfig after-all ok=%d n=%u\n", ok, n);
    for (i = 0; ok && i < n && i < 8; i++) printf("  id=%lu want=%#lx block=%#lx\n", cfg[i].dwID, cfg[i].dwWant, cfg[i].dwBlock);
    gesture_ids("valid-after-all", 0);
    cfg[0].dwID = 99; cfg[0].dwWant = 1; cfg[0].dwBlock = 0;
    SetLastError(0);
    ok = SetGestureConfig(win, 0, 1, cfg, sizeof(GESTURECONFIG));
    printf("SetGestureConfig badid ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = SetGestureConfig(win, 0, 1, cfg, sizeof(GESTURECONFIG) + 4);
    printf("SetGestureConfig badsize ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = SetGestureConfig(win, 0, 0, cfg, sizeof(GESTURECONFIG));
    printf("SetGestureConfig n0 ok=%d err=%lu\n", ok, GetLastError());
    SetLastError(0);
    ok = SetGestureConfig(NULL, 0, 1, cfg, sizeof(GESTURECONFIG));
    printf("SetGestureConfig nullwin ok=%d err=%lu\n", ok, GetLastError());
}

static void pointer_api(const char *tag) {
    UINT32 n = 0;
    BOOL ok, enabled;
    POINTER_DEVICE_INFO devs[8];
    POINTER_INPUT_TYPE type = 0xCC;
    POINTER_INFO info;
    SetLastError(0);
    enabled = IsMouseInPointerEnabled();
    printf("%s IsMouseInPointerEnabled=%d err=%lu\n", tag, enabled, GetLastError());
    SetLastError(0);
    ok = GetPointerDevices(&n, NULL);
    printf("%s GetPointerDevices ok=%d n=%u err=%lu\n", tag, ok, n, GetLastError());
    n = 8;
    SetLastError(0);
    ok = GetPointerDevices(&n, devs);
    printf("%s GetPointerDevices buf ok=%d n=%u err=%lu\n", tag, ok, n, GetLastError());
    for (UINT32 i = 0; ok && i < n && i < 8; i++)
        printf("  type=%u maxActive=%u dev=%s product=%ls\n", (unsigned)devs[i].pointerDeviceType, devs[i].maxActiveContacts,
               devs[i].device ? "set" : "null", devs[i].productString);
    for (UINT32 id = 0; id < 3; id++) {
        type = 0xCC;
        SetLastError(0);
        ok = GetPointerType(id, &type);
        printf("%s GetPointerType(%u) ok=%d type=%lu err=%lu\n", tag, id, ok, (unsigned long)type, GetLastError());
        SetLastError(0);
        ok = GetPointerInfo(id, &info);
        printf("%s GetPointerInfo(%u) ok=%d err=%lu\n", tag, id, ok, GetLastError());
    }
    SetLastError(0);
    ok = GetPointerType(1, NULL);
    printf("%s GetPointerType(1,null) ok=%d err=%lu\n", tag, ok, GetLastError());
    {
        RECT a, b;
        POINTER_DEVICE_INFO di;
        SetLastError(0);
        ok = GetPointerDeviceRects(NULL, &a, &b);
        printf("%s GetPointerDeviceRects(null) ok=%d err=%lu\n", tag, ok, GetLastError());
        SetLastError(0);
        ok = GetPointerDevice(NULL, &di);
        printf("%s GetPointerDevice(null) ok=%d err=%lu\n", tag, ok, GetLastError());
        SetLastError(0);
        ok = SkipPointerFrameMessages(1);
        printf("%s SkipPointerFrameMessages(1) ok=%d err=%lu\n", tag, ok, GetLastError());
    }
}

int main(int argc, char **argv) {
    setvbuf(stdout, NULL, _IONBF, 0);
    if (argc > 2 && !strcmp(argv[1], "child")) return child_main((DWORD)atoi(argv[2]));
    printf("ptrsize=%u\n", (UINT)sizeof(void *));
    if (argc > 1 && !strcmp(argv[1], "ptr")) {
        BOOL ok;
        pointer_api("before");
        /* (A first EnableMouseInPointer(FALSE) succeeds and settles it:
           TRUE after it is ERROR_ACCESS_DENIED, run 51596183513.) */
        SetLastError(0);
        ok = EnableMouseInPointer(TRUE);
        printf("EnableMouseInPointer(TRUE) ok=%d err=%lu\n", ok, GetLastError());
        SetLastError(0);
        ok = EnableMouseInPointer(TRUE);
        printf("EnableMouseInPointer(TRUE) again ok=%d err=%lu\n", ok, GetLastError());
        SetLastError(0);
        ok = EnableMouseInPointer(FALSE);
        printf("EnableMouseInPointer(FALSE) after ok=%d err=%lu\n", ok, GetLastError());
        make_window();
        pointer_api("enabled");
        printf("== pointer move\n");
        mouse(5, -3, 0, MOUSEEVENTF_MOVE);
        pump();
        printf("== pointer press\n");
        mouse(0, 0, 0, MOUSEEVENTF_LEFTDOWN);
        pump();
        printf("== pointer move pressed\n");
        mouse(4, 4, 0, MOUSEEVENTF_MOVE);
        pump();
        printf("== pointer release\n");
        mouse(0, 0, 0, MOUSEEVENTF_LEFTUP);
        pump();
        printf("== pointer right\n");
        mouse(0, 0, 0, MOUSEEVENTF_RIGHTDOWN);
        mouse(0, 0, 0, MOUSEEVENTF_RIGHTUP);
        pump();
        printf("== pointer wheel\n");
        mouse(0, 0, 120, MOUSEEVENTF_WHEEL);
        pump();
        printf("== pointer leave\n");
        mouse(65535, 65535, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE);
        pump();
        pointer_api("after");
        return 0;
    }
    if (argc > 1 && !strcmp(argv[1], "r3")) {
        /* Round 3: GetRawInputData of no record, GetRawInputBuffer with
           nothing or a key first, a record after its message was
           handled. */
        BYTE buf[256];
        UINT size = sizeof buf, r;
        make_window();
        SetLastError(0);
        r = GetRawInputData((HRAWINPUT)(UINT_PTR)0x1234, RID_INPUT, buf, &size, sizeof(RAWINPUTHEADER));
        printf("r3 data badhandle ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
        size = sizeof buf;
        SetLastError(0);
        r = GetRawInputData(NULL, RID_INPUT, buf, &size, sizeof(RAWINPUTHEADER));
        printf("r3 data null ret=%d size=%u err=%lu\n", (int)r, size, GetLastError());
        reg("mouse", 1, 2, 0, win, sizeof(RAWINPUTDEVICE));
        reg("kbd", 1, 6, 0, win, sizeof(RAWINPUTDEVICE));
        read_buffer("r3-empty");
        logging = 0;
        key('H', 0, 0);
        mouse(1, 1, 0, MOUSEEVENTF_MOVE);
        Sleep(100);
        {
            MSG msg;
            HRAWINPUT kept = NULL;
            while (PeekMessageW(&msg, NULL, 0, WM_INPUT - 1, PM_REMOVE)) DispatchMessageW(&msg);
            logging = 1;
            size = 0;
            r = GetRawInputBuffer(NULL, &size, sizeof(RAWINPUTHEADER));
            printf("r3 key-first query ret=%d size=%u\n", (int)r, size);
            if (PeekMessageW(&msg, NULL, WM_INPUT, WM_INPUT, PM_REMOVE)) {
                kept = (HRAWINPUT)msg.lParam;
                printf("r3 took WM_INPUT wparam=%llu\n", (unsigned long long)msg.wParam);
                DefWindowProcW(win, WM_INPUT, msg.wParam, msg.lParam);
                size = sizeof buf;
                SetLastError(0);
                r = GetRawInputData(kept, RID_INPUT, buf, &size, sizeof(RAWINPUTHEADER));
                printf("r3 data after DefWindowProc ret=%d err=%lu\n", (int)r, GetLastError());
            }
            size = 0;
            r = GetRawInputBuffer(NULL, &size, sizeof(RAWINPUTHEADER));
            printf("r3 after-take query ret=%d size=%u\n", (int)r, size);
            logging = 0;
            key('H', 0, KEYEVENTF_KEYUP);
            pump();
            if (kept) {
                size = sizeof buf;
                SetLastError(0);
                r = GetRawInputData(kept, RID_INPUT, buf, &size, sizeof(RAWINPUTHEADER));
                printf("r3 data after more input ret=%d err=%lu\n", (int)r, GetLastError());
            }
        }
        return 0;
    }
    pointer_api("plain");
    devices();
    make_window();
    touch();
    registration();
    events();
    return 0;
}
