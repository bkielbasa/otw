/* AXHOST.EXE (64-bit): a script host's calls into VLC's ActiveX control
 * and a program file's icons, as a browser or the App Center makes them
 * (#603, #523).
 *
 * VLC's axvlc.dll implements IDispatch through its type library: its
 * GetIDsOfNames and Invoke hand each call to DispGetIDsOfNames and
 * DispInvoke with IVLCControl2's ITypeInfo (LoadRegTypeLib, then
 * GetTypeInfoOfGuid). This program creates VLCPlugin2 in-process, asks
 * IDispatch for VersionInfo (a BSTR property), for audio (an object, then
 * its volume), for input's rate (a double: put, then got back; on x64 the
 * put passes it in XMM1, #610) and position, and for a name it does not
 * have, and prints what came back.
 * Then it asks ExtractIconExW for the icons of vlc.exe, a program file it
 * has not loaded: how many, and the size of the first large and small
 * icon (GetIconInfo, GetObject on its colour bitmap). It wraps the large
 * icon in a picture (OleCreatePictureIndirect, PICTYPE_ICON, as axvlc.dll
 * wraps its logo bitmap: #612), reads its type and size through IPicture
 * and IPictureDisp, and renders it into a bitmap.
 *
 * usage: AXHOST.EXE [program file]   (default: VLC's vlc.exe)
 * Exit code 0 when every step answered as on Windows; else the step that
 * did not (1 CoCreateInstance, 2 GetIDsOfNames, 3 Invoke VersionInfo,
 * 4 audio/volume, 5 an unknown name, 6 ExtractIconExW, 7 input.rate,
 * 8 the picture). */
#define COBJMACROS
#include <windows.h>
#include <ole2.h>
#include <oleauto.h>
#include <olectl.h>
#include <shellapi.h>
#include <stdio.h>
#include <wchar.h>

static const CLSID CLSID_VLCPlugin2 = {0x9BE31822, 0xFDAD, 0x461B, {0xAD, 0x51, 0xBE, 0x1D, 0x1C, 0x15, 0x99, 0x21}};

static DISPID dispid_of(IDispatch *object, const wchar_t *name, HRESULT *hr) {
    LPOLESTR names[1] = {(LPOLESTR)name};
    DISPID id = -1;
    *hr = IDispatch_GetIDsOfNames(object, &IID_NULL, names, 1, LOCALE_USER_DEFAULT, &id);
    printf("GetIDsOfNames(%ls): %#lx, dispid %#lx\n", name, (unsigned long)*hr, (unsigned long)id);
    return id;
}

static HRESULT get(IDispatch *object, DISPID id, VARIANT *result) {
    DISPPARAMS none = {NULL, NULL, 0, 0};
    EXCEPINFO error;
    UINT arg = 0;
    VariantInit(result);
    memset(&error, 0, sizeof error);
    HRESULT hr = IDispatch_Invoke(object, id, &IID_NULL, LOCALE_USER_DEFAULT, DISPATCH_PROPERTYGET, &none, result, &error, &arg);
    printf("Invoke(%#lx, get): %#lx, vt %u\n", (unsigned long)id, (unsigned long)hr, result->vt);
    return hr;
}

static HRESULT put_double(IDispatch *object, DISPID id, double value) {
    VARIANT arg;
    DISPID named = DISPID_PROPERTYPUT;
    DISPPARAMS params = {&arg, &named, 1, 1};
    EXCEPINFO error;
    UINT bad = 0;
    VariantInit(&arg);
    arg.vt = VT_R8;
    arg.dblVal = value;
    memset(&error, 0, sizeof error);
    HRESULT hr = IDispatch_Invoke(object, id, &IID_NULL, LOCALE_USER_DEFAULT, DISPATCH_PROPERTYPUT, &params, NULL, &error, &bad);
    printf("Invoke(%#lx, put %g): %#lx\n", (unsigned long)id, value, (unsigned long)hr);
    return hr;
}

/* The icon in a picture: its type and size through IPicture and
 * IPictureDisp, then rendered into a 32x32 bitmap: 0 when all answered
 * as on Windows. */
static int picture_of(HICON icon) {
    PICTDESC desc;
    IPicture *picture = NULL;
    memset(&desc, 0, sizeof desc);
    desc.cbSizeofstruct = sizeof desc;
    desc.picType = PICTYPE_ICON;
    desc.icon.hicon = icon;
    HRESULT hr = OleCreatePictureIndirect(&desc, &IID_IPicture, FALSE, (void **)&picture);
    printf("OleCreatePictureIndirect(icon): %#lx\n", (unsigned long)hr);
    if (FAILED(hr) || !picture) {
        return 1;
    }
    SHORT type = 0;
    OLE_XSIZE_HIMETRIC width = 0;
    OLE_YSIZE_HIMETRIC height = 0;
    OLE_HANDLE handle = 0;
    IPicture_get_Type(picture, &type);
    IPicture_get_Width(picture, &width);
    IPicture_get_Height(picture, &height);
    IPicture_get_Handle(picture, &handle);
    printf("picture: type %d, %ldx%ld HIMETRIC, the icon %s\n", type, (long)width, (long)height, (HICON)(UINT_PTR)handle == icon ? "kept" : "lost");
    int failed = type != PICTYPE_ICON || width <= 0 || (HICON)(UINT_PTR)handle != icon;
    IPictureDisp *disp = NULL;
    hr = IPicture_QueryInterface(picture, &IID_IPictureDisp, (void **)&disp);
    if (SUCCEEDED(hr) && disp) {
        VARIANT value;
        if (SUCCEEDED(get((IDispatch *)disp, DISPID_PICT_TYPE, &value))) {
            printf("IPictureDisp Type: %d\n", value.iVal);
            failed |= value.vt != VT_I2 || value.iVal != PICTYPE_ICON;
        }
        if (SUCCEEDED(get((IDispatch *)disp, DISPID_PICT_WIDTH, &value))) {
            printf("IPictureDisp Width: %ld\n", value.lVal);
            failed |= value.vt != VT_I4 || value.lVal != width;
        }
        IPictureDisp_Release(disp);
    } else {
        failed = 1;
    }
    HDC screen = GetDC(NULL);
    HDC dc = CreateCompatibleDC(screen);
    HBITMAP target = CreateCompatibleBitmap(screen, 32, 32);
    HGDIOBJ previous = SelectObject(dc, target);
    RECT all = {0, 0, 32, 32};
    FillRect(dc, &all, (HBRUSH)GetStockObject(BLACK_BRUSH));
    hr = IPicture_Render(picture, dc, 0, 0, 32, 32, 0, height, width, -height, NULL);
    int coloured = 0;
    for (int y = 0; y < 32; y++) {
        for (int x = 0; x < 32; x++) {
            coloured += GetPixel(dc, x, y) != 0;
        }
    }
    printf("Render: %#lx, %d of 1024 pixels drawn\n", (unsigned long)hr, coloured);
    failed |= FAILED(hr) || coloured == 0;
    SelectObject(dc, previous);
    DeleteObject(target);
    DeleteDC(dc);
    ReleaseDC(NULL, screen);
    ULONG left = IPicture_Release(picture);
    printf("picture released: %lu left\n", left);
    return failed;
}

int main(int argc, char **argv) {
    int failed = 0;
    setvbuf(stdout, NULL, _IONBF, 0);
    HRESULT hr = CoInitialize(NULL);
    IDispatch *vlc = NULL;
    hr = CoCreateInstance(&CLSID_VLCPlugin2, NULL, CLSCTX_INPROC_SERVER, &IID_IDispatch, (void **)&vlc);
    printf("CoCreateInstance(VLCPlugin2, IDispatch): %#lx\n", (unsigned long)hr);
    if (FAILED(hr) || !vlc) {
        failed = 1;
    } else {
        UINT count = 0;
        IDispatch_GetTypeInfoCount(vlc, &count);
        printf("GetTypeInfoCount: %u\n", count);
        DISPID version = dispid_of(vlc, L"versioninfo", &hr);
        if (FAILED(hr)) {
            failed = 2;
        } else {
            VARIANT result;
            hr = get(vlc, version, &result);
            if (FAILED(hr) || result.vt != VT_BSTR || !result.bstrVal) {
                failed = 3;
            } else {
                printf("VersionInfo: %ls\n", result.bstrVal);
            }
            VariantClear(&result);
        }
        DISPID audio = dispid_of(vlc, L"audio", &hr);
        VARIANT object;
        if (!failed && (FAILED(hr) || FAILED(get(vlc, audio, &object)) || object.vt != VT_DISPATCH || !object.pdispVal)) {
            failed = 4;
        } else if (!failed) {
            DISPID volume = dispid_of(object.pdispVal, L"volume", &hr);
            VARIANT level;
            if (FAILED(hr) || FAILED(get(object.pdispVal, volume, &level)) || level.vt != VT_I4) {
                failed = 4;
            } else {
                printf("audio.volume: %ld\n", level.lVal);
            }
            printf("releasing audio\n");
            VariantClear(&object);
        }
        // input.rate: a double property; the put passes it by value (in
        // XMM1 on x64), the get through a double* [retval].
        DISPID input = dispid_of(vlc, L"input", &hr);
        VARIANT player;
        if (!failed && (FAILED(hr) || FAILED(get(vlc, input, &player)) || player.vt != VT_DISPATCH || !player.pdispVal)) {
            failed = 7;
        } else if (!failed) {
            DISPID rate = dispid_of(player.pdispVal, L"rate", &hr);
            VARIANT value;
            if (FAILED(hr) || FAILED(get(player.pdispVal, rate, &value)) || value.vt != VT_R8) {
                failed = 7;
            } else {
                printf("input.rate: %g\n", value.dblVal);
                if (FAILED(put_double(player.pdispVal, rate, 2.5)) || FAILED(get(player.pdispVal, rate, &value)) || value.vt != VT_R8 || value.dblVal != 2.5) {
                    failed = 7;
                } else {
                    printf("input.rate after the put: %g\n", value.dblVal);
                }
                put_double(player.pdispVal, rate, 1.0);
            }
            DISPID position = dispid_of(player.pdispVal, L"position", &hr);
            if (SUCCEEDED(hr) && SUCCEEDED(get(player.pdispVal, position, &value)) && value.vt == VT_R8) {
                printf("input.position: %g\n", value.dblVal);
            }
            VariantClear(&player);
        }
        dispid_of(vlc, L"NoSuchName", &hr);
        if (!failed && hr != DISP_E_UNKNOWNNAME) {
            failed = 5;
        }
        printf("releasing the control\n");
        ULONG left = IDispatch_Release(vlc);
        printf("released: %lu left\n", left);
    }
    wchar_t file[MAX_PATH] = L"C:\\Program Files\\VideoLAN\\VLC\\vlc.exe";
    if (argc > 1) {
        MultiByteToWideChar(CP_ACP, 0, argv[1], -1, file, MAX_PATH);
    }
    UINT icons = ExtractIconExW(file, -1, NULL, NULL, 0);
    HICON large = NULL, small = NULL;
    UINT made = ExtractIconExW(file, 0, &large, &small, 1);
    printf("ExtractIconExW(%ls): %u icons, %u extracted\n", file, icons, made);
    HICON sizes[2] = {large, small};
    for (int i = 0; i < 2; i++) {
        ICONINFO info;
        BITMAP bitmap;
        if (sizes[i] && GetIconInfo(sizes[i], &info) && info.hbmColor && GetObjectW(info.hbmColor, sizeof bitmap, &bitmap)) {
            printf("%s icon: %ldx%ld\n", i ? "small" : "large", bitmap.bmWidth, bitmap.bmHeight);
        } else {
            printf("%s icon: none\n", i ? "small" : "large");
        }
    }
    if (!failed && (icons == 0 || made != 1 || !large || !small)) {
        failed = 6;
    }
    if (large && picture_of(large) && !failed) {
        failed = 8;
    }
    CoUninitialize();
    printf("result: %d\n", failed);
    return failed;
}
