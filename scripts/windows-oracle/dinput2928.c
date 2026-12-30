// What DirectInput8Create and IDirectInput8 answer on a machine without a
// game controller (#2928): the versions and interfaces it takes, whose
// pointer QueryInterface gives, the counts, the devices of each class, and
// the calls about a device that is not there.
//
//   cl /MT dinput2928.c dinput8.lib dxguid.lib ole32.lib user32.lib
#define DIRECTINPUT_VERSION 0x0800
#define COBJMACROS
#include <windows.h>
#include <dinput.h>
#include <dinputd.h>
#include <stdio.h>
#include <string.h>

#define NOWHERE ((void *)0x77)
static const char *pointer(void *p) { return p == NOWHERE ? "unwritten" : p ? "some" : "null"; }
static const GUID NOT_ONE = {0x12345678, 0x1234, 0x1234, {1, 2, 3, 4, 5, 6, 7, 8}};
static int listed, answer;

static BOOL CALLBACK each_w(const DIDEVICEINSTANCEW *d, void *data)
{
    listed++;
    printf("  listed: size %lu type %08lx keyboard %d mouse %d data %d\n", d->dwSize, d->dwDevType, IsEqualGUID(&d->guidInstance, &GUID_SysKeyboard), IsEqualGUID(&d->guidInstance, &GUID_SysMouse), data == (void *)0x55);
    return answer;
}
static void list(IDirectInput8W *di, const char *what, DWORD kind, DWORD flags)
{
    HRESULT hr;
    listed = 0;
    hr = IDirectInput8_EnumDevices(di, kind, each_w, (void *)0x55, flags);
    printf("enum %s kind %lu flags %lx: %08lx listed %d\n", what, kind, flags, hr, listed);
}
static void made(const char *what, DWORD version, HINSTANCE module, const GUID *iid)
{
    void *out = NOWHERE;
    HRESULT hr = DirectInput8Create(module, version, iid, &out, NULL);
    printf("create %s: %08lx out %s\n", what, hr, pointer(out));
    if (SUCCEEDED(hr) && out && out != NOWHERE) printf("  release %lu\n", IUnknown_Release((IUnknown *)out));
}
static void asked(IDirectInput8W *di, const char *what, const GUID *iid)
{
    void *out = NOWHERE;
    HRESULT hr = IDirectInput8_QueryInterface(di, iid, &out);
    printf("query %s: %08lx out %s same %d\n", what, hr, pointer(out), out == di);
    if (SUCCEEDED(hr) && out && out != NOWHERE) printf("  release %lu\n", IUnknown_Release((IUnknown *)out));
}
static void device(IDirectInput8W *di, const char *what, const GUID *guid)
{
    IDirectInputDevice8W *out = NOWHERE;
    HRESULT hr = IDirectInput8_CreateDevice(di, guid, &out, NULL);
    printf("device %s: %08lx out %s\n", what, hr, pointer(out));
    if (SUCCEEDED(hr) && out && out != NOWHERE) printf("  release %lu\n", IUnknown_Release((IUnknown *)out));
    printf("status %s: %08lx\n", what, IDirectInput8_GetDeviceStatus(di, guid));
}

int main(void)
{
    HINSTANCE own = GetModuleHandleW(NULL);
    IDirectInput8W *di = NULL;
    HRESULT hr;
    GUID found;
    DWORD kind;
    setvbuf(stdout, NULL, _IONBF, 0);
    made("W 0800", 0x0800, own, &IID_IDirectInput8W);
    made("A 0800", 0x0800, own, &IID_IDirectInput8A);
    made("IUnknown 0800", 0x0800, own, &IID_IUnknown);
    made("IDirectInput2W 0800", 0x0800, own, &IID_IDirectInput2W);
    made("no interface 0800", 0x0800, own, &NOT_ONE);
    made("W 0700", 0x0700, own, &IID_IDirectInput8W);
    made("W 0500", 0x0500, own, &IID_IDirectInput8W);
    made("W 0801", 0x0801, own, &IID_IDirectInput8W);
    made("W 0900", 0x0900, own, &IID_IDirectInput8W);
    made("W 0", 0, own, &IID_IDirectInput8W);
    made("W no module", 0x0800, NULL, &IID_IDirectInput8W);
    made("W wrong module", 0x0800, (HINSTANCE)0x12340000, &IID_IDirectInput8W);
    printf("create NULL out: %08lx\n", DirectInput8Create(own, 0x0800, &IID_IDirectInput8W, NULL, NULL));

    hr = DirectInput8Create(own, 0x0800, &IID_IDirectInput8W, (void **)&di, NULL);
    printf("create: %08lx\n", hr);
    if (FAILED(hr)) return 1;
    printf("addref %lu\n", IDirectInput8_AddRef(di));
    printf("release %lu\n", IDirectInput8_Release(di));
    asked(di, "IUnknown", &IID_IUnknown);
    asked(di, "W", &IID_IDirectInput8W);
    asked(di, "A", &IID_IDirectInput8A);
    asked(di, "IDirectInputJoyConfig8", &IID_IDirectInputJoyConfig8);
    asked(di, "no interface", &NOT_ONE);
    printf("query NULL out: %08lx\n", IDirectInput8_QueryInterface(di, &IID_IUnknown, NULL));

    answer = DIENUM_CONTINUE;
    for (kind = 0; kind <= 5; kind++) list(di, "class", kind, DIEDFL_ALLDEVICES);
    list(di, "class attached", DI8DEVCLASS_GAMECTRL, DIEDFL_ATTACHEDONLY);
    list(di, "class attached", DI8DEVCLASS_ALL, DIEDFL_ATTACHEDONLY);
    list(di, "class attached feedback", DI8DEVCLASS_GAMECTRL, DIEDFL_ATTACHEDONLY | DIEDFL_FORCEFEEDBACK);
    list(di, "type", DI8DEVTYPE_KEYBOARD, DIEDFL_ALLDEVICES);
    list(di, "type", DI8DEVTYPE_GAMEPAD, DIEDFL_ALLDEVICES);
    list(di, "type", 0x1d, DIEDFL_ALLDEVICES);
    list(di, "bad flags", DI8DEVCLASS_GAMECTRL, 0x80000000);
    list(di, "bad flags", DI8DEVCLASS_GAMECTRL, 2);
    answer = DIENUM_STOP;
    list(di, "stop", DI8DEVCLASS_ALL, DIEDFL_ALLDEVICES);
    printf("enum NULL callback: %08lx\n", IDirectInput8_EnumDevices(di, DI8DEVCLASS_GAMECTRL, NULL, NULL, 0));

    device(di, "joystick", &GUID_Joystick);
    device(di, "unknown", &NOT_ONE);
    device(di, "keyboard", &GUID_SysKeyboard);
    device(di, "mouse", &GUID_SysMouse);
    printf("device NULL out: %08lx\n", IDirectInput8_CreateDevice(di, &GUID_Joystick, NULL, NULL));
    printf("device NULL guid: %08lx\n", IDirectInput8_GetDeviceStatus(di, NULL));
    memset(&found, 0xcc, sizeof found);
    hr = IDirectInput8_FindDevice(di, &GUID_Joystick, L"none", &found);
    printf("find: %08lx first %08lx\n", hr, found.Data1);
    printf("initialize 0800: %08lx\n", IDirectInput8_Initialize(di, own, 0x0800));
    printf("initialize 0700: %08lx\n", IDirectInput8_Initialize(di, own, 0x0700));
    printf("initialize 0900: %08lx\n", IDirectInput8_Initialize(di, own, 0x0900));
    printf("initialize no module: %08lx\n", IDirectInput8_Initialize(di, NULL, 0x0800));
    printf("panel bad flags: %08lx\n", IDirectInput8_RunControlPanel(di, NULL, 1));
    printf("panel bad window: %08lx\n", IDirectInput8_RunControlPanel(di, (HWND)0x1234, 0));
    printf("last release %lu\n", IDirectInput8_Release(di));

    CoInitialize(NULL);
    di = NOWHERE;
    hr = CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_INPROC_SERVER, &IID_IDirectInput8W, (void **)&di);
    printf("CoCreateInstance: %08lx out %s\n", hr, pointer(di));
    if (SUCCEEDED(hr)) {
        list(di, "before Initialize", DI8DEVCLASS_GAMECTRL, DIEDFL_ATTACHEDONLY);
        printf("initialize: %08lx\n", IDirectInput8_Initialize(di, own, 0x0800));
        list(di, "after Initialize", DI8DEVCLASS_GAMECTRL, DIEDFL_ATTACHEDONLY);
        printf("last release %lu\n", IDirectInput8_Release(di));
    }
    printf("done\n");
    return 0;
}
