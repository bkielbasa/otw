/* AXHOST.EXE (64-bit): a script host's calls into VLC's ActiveX control
 * and a program file's icons, as a browser or the App Center makes them
 * (#603, #523).
 *
 * VLC's axvlc.dll implements IDispatch through its type library: its
 * GetIDsOfNames and Invoke hand each call to DispGetIDsOfNames and
 * DispInvoke with IVLCControl2's ITypeInfo (LoadRegTypeLib, then
 * GetTypeInfoOfGuid). This program creates VLCPlugin2 in-process, asks
 * IDispatch for VersionInfo (a BSTR property), for audio (an object, then
 * its volume) and for a name it does not have, and prints what came back.
 * Then it asks ExtractIconExW for the icons of vlc.exe, a program file it
 * has not loaded: how many, and the size of the first large and small
 * icon (GetIconInfo, GetObject on its colour bitmap).
 *
 * usage: AXHOST.EXE [program file]   (default: VLC's vlc.exe)
 * Exit code 0 when every step answered as on Windows; else the step that
 * did not (1 CoCreateInstance, 2 GetIDsOfNames, 3 Invoke VersionInfo,
 * 4 audio/volume, 5 an unknown name, 6 ExtractIconExW). */
#define COBJMACROS
#include <windows.h>
#include <ole2.h>
#include <oleauto.h>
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
    CoUninitialize();
    printf("result: %d\n", failed);
    return failed;
}
