"""Writes slots2756.c (#2756): a C program that prints the IID and the
vtable slot of every method of the DirectShow interfaces OTW makes or
calls, as the SDK's headers have them. A wrong slot calls another method
and shows nowhere, so the numbers are the compiler's.

    python slots2756.py > slots2756.c
    cl /nologo slots2756.c strmiids.lib uuid.lib ole32.lib
"""

DISPATCH = "GetTypeInfoCount GetTypeInfo GetIDsOfNames Invoke"
GRAPH = "AddFilter RemoveFilter EnumFilters FindFilterByName ConnectDirect Reconnect Disconnect SetDefaultSyncSource"
BUILDER = GRAPH + " Connect Render RenderFile AddSourceFilter SetLogFile Abort ShouldOperationContinue"
GRAPH2 = BUILDER + " AddSourceFilterForMoniker ReconnectEx RenderEx"
EVENT = DISPATCH + " GetEventHandle GetEvent WaitForCompletion CancelDefaultHandling RestoreDefaultHandling FreeEventParams"
VIDEO = DISPATCH + (
    " get_AvgTimePerFrame get_BitRate get_BitErrorRate get_VideoWidth get_VideoHeight"
    " put_SourceLeft get_SourceLeft put_SourceWidth get_SourceWidth put_SourceTop get_SourceTop put_SourceHeight get_SourceHeight"
    " put_DestinationLeft get_DestinationLeft put_DestinationWidth get_DestinationWidth put_DestinationTop get_DestinationTop"
    " put_DestinationHeight get_DestinationHeight SetSourcePosition GetSourcePosition SetDefaultSourcePosition"
    " SetDestinationPosition GetDestinationPosition SetDefaultDestinationPosition GetVideoSize GetVideoPaletteEntries"
    " GetCurrentImage IsUsingDefaultSource IsUsingDefaultDestination"
)
SAMPLE = (
    "GetPointer GetSize GetTime SetTime IsSyncPoint SetSyncPoint IsPreroll SetPreroll GetActualDataLength SetActualDataLength"
    " GetMediaType SetMediaType IsDiscontinuity SetDiscontinuity GetMediaTime SetMediaTime"
)
MEDIA_FILTER = "GetClassID Stop Pause Run GetState SetSyncSource GetSyncSource"
MAPPER = "CreateCategory UnregisterFilter RegisterFilter EnumMatchingFilters"
ENUM = "Next Skip Reset Clone"
ALLOCATOR = "SetProperties GetProperties Commit Decommit GetBuffer ReleaseBuffer"

INTERFACES = {
    "IFilterGraph": GRAPH,
    "IGraphBuilder": BUILDER,
    "IFilterGraph2": GRAPH2,
    "IFilterGraph3": GRAPH2 + " SetSyncSourceEx",
    "IMediaControl": DISPATCH + " Run Pause Stop GetState RenderFile AddSourceFilter get_FilterCollection get_RegFilterCollection StopWhenReady",
    "IMediaEvent": EVENT,
    "IMediaEventEx": EVENT + " SetNotifyWindow SetNotifyFlags GetNotifyFlags",
    "IMediaPosition": DISPATCH
    + " get_Duration put_CurrentPosition get_CurrentPosition get_StopTime put_StopTime get_PrerollTime put_PrerollTime put_Rate get_Rate CanSeekForward CanSeekBackward",
    "IMediaSeeking": "GetCapabilities CheckCapabilities IsFormatSupported QueryPreferredFormat GetTimeFormat IsUsingTimeFormat SetTimeFormat GetDuration"
    " GetStopPosition GetCurrentPosition ConvertTimeFormat SetPositions GetPositions GetAvailable SetRate GetRate GetPreroll",
    "IBasicAudio": DISPATCH + " put_Volume get_Volume put_Balance get_Balance",
    "IBasicVideo": VIDEO,
    "IBasicVideo2": VIDEO + " GetPreferredAspectRatio",
    "IVideoWindow": DISPATCH
    + " put_Caption get_Caption put_WindowStyle get_WindowStyle put_WindowStyleEx get_WindowStyleEx put_AutoShow get_AutoShow put_WindowState get_WindowState"
    " put_BackgroundPalette get_BackgroundPalette put_Visible get_Visible put_Left get_Left put_Width get_Width put_Top get_Top put_Height get_Height"
    " put_Owner get_Owner put_MessageDrain get_MessageDrain get_BorderColor put_BorderColor get_FullScreenMode put_FullScreenMode SetWindowForeground"
    " NotifyOwnerMessage SetWindowPosition GetWindowPosition GetMinIdealImageSize GetMaxIdealImageSize GetRestorePosition HideCursor IsCursorHidden",
    "IMediaFilter": MEDIA_FILTER,
    "IBaseFilter": MEDIA_FILTER + " EnumPins FindPin QueryFilterInfo JoinFilterGraph QueryVendorInfo",
    "IPin": "Connect ReceiveConnection Disconnect ConnectedTo ConnectionMediaType QueryPinInfo QueryDirection QueryId QueryAccept EnumMediaTypes"
    " QueryInternalConnections EndOfStream BeginFlush EndFlush NewSegment",
    "IEnumPins": ENUM,
    "IEnumFilters": ENUM,
    "IEnumMoniker": ENUM,
    "IMediaEventSink": "Notify",
    "IGraphConfig": "Reconnect Reconfigure AddFilterToCache EnumCacheFilter RemoveFilterFromCache GetStartTime PushThroughData SetFilterFlags GetFilterFlags RemoveFilterEx",
    "IGraphVersion": "QueryVersion",
    "IVideoFrameStep": "Step CanStep CancelStep",
    "IReferenceClock": "GetTime AdviseTime AdvisePeriodic Unadvise",
    "IMemAllocator": ALLOCATOR,
    "IMemAllocatorCallbackTemp": ALLOCATOR + " SetNotify GetFreeCount",
    "IMediaSample": SAMPLE,
    "IMediaSample2": SAMPLE + " GetProperties SetProperties",
    "ISeekingPassThru": "Init",
    "IFilterMapper2": MAPPER,
    "IFilterMapper3": MAPPER + " GetICreateDevEnum",
    "IRegisterServiceProvider": "RegisterService",
    "IServiceProvider": "QueryService",
    "IObjectWithSite": "SetSite GetSite",
    "IAMFilterMiscFlags": "GetMiscFlags",
    "IFileSourceFilter": "Load GetCurFile",
}


def main():
    print("#define COBJMACROS\n#define CINTERFACE\n#include <windows.h>\n#include <initguid.h>\n#include <ocidl.h>\n#include <servprov.h>\n#include <dshow.h>")
    print("#include <stddef.h>\n#include <stdio.h>")
    print("static void iid(const char *name, const GUID *g) {")
    print("    int i;\n    printf(\"iid %s %08lX-%04X-%04X-\", name, g->Data1, g->Data2, g->Data3);")
    print("    for (i = 0; i < 8; i++) printf(i == 1 ? \"%02X-\" : \"%02X\", g->Data4[i]);\n    printf(\"\\n\");\n}")
    print("#define SLOT(i, m) printf(\"slot \" #i \" \" #m \" %d\\n\", (int)(offsetof(i##Vtbl, m) / sizeof(void *)))")
    for number, (interface, methods) in enumerate(INTERFACES.items()):
        print("static void f%d(void) {\n    iid(\"%s\", &IID_%s);" % (number, interface, interface))
        for method in methods.split():
            print("    SLOT(%s, %s);" % (interface, method))
        print("}")
    print("int main(void) {")
    for number in range(len(INTERFACES)):
        print("    f%d();" % number)
    print("    return 0;\n}")


main()
