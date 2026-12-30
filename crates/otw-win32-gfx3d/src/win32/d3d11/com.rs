//! The COM side of Direct3D 11 and DXGI: which objects there are, their
//! interfaces (method order and IIDs, as in d3d11.h and dxgi1_2.h) and
//! the vtables of thunks programs call them through.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Factory,
    Adapter,
    Output,
    Device,
    DxgiDevice,
    Context,
    SwapChain,
    Buffer,
    Texture1D,
    Texture2D,
    Texture3D,
    RenderTargetView,
    DepthStencilView,
    ShaderResourceView,
    UnorderedAccessView,
    InputLayout,
    VertexShader,
    PixelShader,
    GeometryShader,
    HullShader,
    DomainShader,
    ComputeShader,
    BlendState,
    DepthStencilState,
    RasterizerState,
    SamplerState,
    Query,
    ClassLinkage,
    ClassInstance,
    /// ID3DBlob (ID3D10Blob), what d3dcompiler hands out.
    Blob,
    /// IDXGIResource: the DXGI side of a buffer or texture.
    DxgiResource,
    /// IDXGIKeyedMutex: the lock of a texture shared with
    /// D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.
    KeyedMutex,
    /// ID3D10Multithread: a device's lock for calls from several threads.
    Multithread,
    /// IDCompositionDesktopDevice (and IDCompositionDevice2, whose
    /// methods come first): DirectComposition's device (#206).
    DcompDevice,
    /// IDCompositionDevice, Windows 8's: its methods in another order,
    /// and an object of its own (#3020; Qt Quick asks for it).
    DcompFirstDevice,
    /// IDCompositionTarget: a window's composition.
    DcompTarget,
    /// IDCompositionVisual2.
    DcompVisual,
    /// IDCompositionRectangleClip.
    DcompClip,
    /// ID3D11ShaderReflection: what D3DReflect hands out.
    ShaderReflection,
    /// ID3D11ShaderReflectionConstantBuffer, ...Variable, ...Type: a
    /// reflection's parts. They have no IUnknown (their vtables start
    /// with their own methods) and live as long as the reflection.
    ReflectionBuffer,
    ReflectionVariable,
    ReflectionType,
    /// IDCompositionSurface: pixels a program draws into (#235).
    DcompSurface,
    /// IDCompositionVirtualSurface: a surface that may be resized and
    /// trimmed.
    DcompVirtualSurface,
    /// IDCompositionSurfaceFactory: surfaces whose draw textures are
    /// another Direct3D device's (#379).
    DcompSurfaceFactory,
    /// What CreateSurfaceFromHandle and CreateSurfaceFromHwnd hand out:
    /// an IUnknown a visual shows, and nothing else (#379).
    DcompSource,
    /// IDXGIFactoryMedia: swap chains for a composition surface handle
    /// (#379).
    FactoryMedia,
    /// DirectComposition's transform objects (#377): the 2D ones
    /// (IDCompositionTransform) and a group of them, which has no
    /// methods of its own ...
    DcompTranslate,
    DcompScale,
    DcompRotate,
    DcompSkew,
    DcompMatrix,
    DcompTransformGroup,
    /// ... and the 3D ones (IDCompositionTransform3D).
    DcompTranslate3D,
    DcompScale3D,
    DcompRotate3D,
    DcompMatrix3D,
    DcompTransform3DGroup,
    /// IDCompositionEffectGroup: an opacity and a 3D transform (#378).
    DcompEffectGroup,
    /// IDCompositionAnimation: an animation function (#378).
    DcompAnimation,
    /// ID3D11VideoDevice(1): the device's video side (#391).
    VideoDevice,
    /// ID3D11VideoContext(1, 2): the immediate context's video side.
    VideoContext,
    /// ID3D11VideoProcessorEnumerator(1), ID3D11VideoProcessor and the
    /// processor's input and output views.
    VideoProcessorEnumerator,
    VideoProcessor,
    VideoProcessorInputView,
    VideoProcessorOutputView,
    /// IDXGIOutputDuplication: the desktop's frames (#2754).
    Duplication,
}

pub const KINDS: [Kind; 67] = [
    Kind::Factory,
    Kind::Adapter,
    Kind::Output,
    Kind::Device,
    Kind::DxgiDevice,
    Kind::Context,
    Kind::SwapChain,
    Kind::Buffer,
    Kind::Texture1D,
    Kind::Texture2D,
    Kind::Texture3D,
    Kind::RenderTargetView,
    Kind::DepthStencilView,
    Kind::ShaderResourceView,
    Kind::UnorderedAccessView,
    Kind::InputLayout,
    Kind::VertexShader,
    Kind::PixelShader,
    Kind::GeometryShader,
    Kind::HullShader,
    Kind::DomainShader,
    Kind::ComputeShader,
    Kind::BlendState,
    Kind::DepthStencilState,
    Kind::RasterizerState,
    Kind::SamplerState,
    Kind::Query,
    Kind::ClassLinkage,
    Kind::ClassInstance,
    Kind::Blob,
    Kind::DxgiResource,
    Kind::KeyedMutex,
    Kind::Multithread,
    Kind::DcompDevice,
    Kind::DcompFirstDevice,
    Kind::DcompTarget,
    Kind::DcompVisual,
    Kind::DcompClip,
    Kind::ShaderReflection,
    Kind::ReflectionBuffer,
    Kind::ReflectionVariable,
    Kind::ReflectionType,
    Kind::DcompSurface,
    Kind::DcompVirtualSurface,
    Kind::DcompSurfaceFactory,
    Kind::DcompSource,
    Kind::FactoryMedia,
    Kind::DcompTranslate,
    Kind::DcompScale,
    Kind::DcompRotate,
    Kind::DcompSkew,
    Kind::DcompMatrix,
    Kind::DcompTransformGroup,
    Kind::DcompTranslate3D,
    Kind::DcompScale3D,
    Kind::DcompRotate3D,
    Kind::DcompMatrix3D,
    Kind::DcompTransform3DGroup,
    Kind::DcompEffectGroup,
    Kind::DcompAnimation,
    Kind::VideoDevice,
    Kind::VideoContext,
    Kind::VideoProcessorEnumerator,
    Kind::VideoProcessor,
    Kind::VideoProcessorInputView,
    Kind::VideoProcessorOutputView,
    Kind::Duplication,
];

/// Whether an interface starts with IUnknown's three methods (all but a
/// shader reflection's parts).
pub fn has_unknown(kind: Kind) -> bool {
    !matches!(kind, Kind::ReflectionBuffer | Kind::ReflectionVariable | Kind::ReflectionType)
}

/// Every method of an interface in vtable order, IUnknown's included
/// when it has them.
pub fn vtable_methods(kind: Kind) -> Vec<&'static str> {
    let unknown: &[&'static str] = if has_unknown(kind) { &UNKNOWN } else { &[] };
    unknown.iter().copied().chain(methods(kind)).collect()
}

pub const UNKNOWN: [&str; 3] = ["QueryInterface", "AddRef", "Release"];
const OBJECT: [&str; 4] = ["SetPrivateData", "SetPrivateDataInterface", "GetPrivateData", "GetParent"];
const CHILD: [&str; 4] = ["GetDevice", "GetPrivateData", "SetPrivateData", "SetPrivateDataInterface"];

fn join(parts: &[&[&'static str]]) -> Vec<&'static str> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

/// Each interface's methods after IUnknown's, in vtable order.
pub fn methods(kind: Kind) -> Vec<&'static str> {
    match kind {
        Kind::Factory => join(&[
            &OBJECT,
            &["EnumAdapters", "MakeWindowAssociation", "GetWindowAssociation", "CreateSwapChain", "CreateSoftwareAdapter"],
            // IDXGIFactory1
            &["EnumAdapters1", "IsCurrent"],
            // IDXGIFactory2
            &[
                "IsWindowedStereoEnabled",
                "CreateSwapChainForHwnd",
                "CreateSwapChainForCoreWindow",
                "GetSharedResourceAdapterLuid",
                "RegisterStereoStatusWindow",
                "RegisterStereoStatusEvent",
                "UnregisterStereoStatus",
                "RegisterOcclusionStatusWindow",
                "RegisterOcclusionStatusEvent",
                "UnregisterOcclusionStatus",
                "CreateSwapChainForComposition",
            ],
            // IDXGIFactory3 to IDXGIFactory6 (#1821)
            &["GetCreationFlags"],
            &["EnumAdapterByLuid", "EnumWarpAdapter"],
            &["CheckFeatureSupport"],
            &["EnumAdapterByGpuPreference"],
        ]),
        Kind::Adapter => join(&[
            &OBJECT,
            &["EnumOutputs", "GetDesc", "CheckInterfaceSupport", "GetDesc1", "GetDesc2"],
            // IDXGIAdapter3
            &[
                "RegisterHardwareContentProtectionTeardownStatusEvent",
                "UnregisterHardwareContentProtectionTeardownStatus",
                "QueryVideoMemoryInfo",
                "SetVideoMemoryReservation",
                "RegisterVideoMemoryBudgetChangeNotificationEvent",
                "UnregisterVideoMemoryBudgetChangeNotification",
            ],
            // IDXGIAdapter4
            &["GetDesc3"],
        ]),
        Kind::Output => join(&[
            &OBJECT,
            &[
                "GetDesc",
                "GetDisplayModeList",
                "FindClosestMatchingMode",
                "WaitForVBlank",
                "TakeOwnership",
                "ReleaseOwnership",
                "GetGammaControlCapabilities",
                "SetGammaControl",
                "GetGammaControl",
                "SetDisplaySurface",
                "GetDisplaySurfaceData",
                "GetFrameStatistics",
            ],
            // IDXGIOutput1 to IDXGIOutput6 (#391: Firefox asks for
            // overlay and hardware composition support).
            &["GetDisplayModeList1", "FindClosestMatchingMode1", "GetDisplaySurfaceData1", "DuplicateOutput"],
            &["SupportsOverlays"],
            &["CheckOverlaySupport"],
            &["CheckOverlayColorSpaceSupport"],
            &["DuplicateOutput1"],
            &["GetDesc1", "CheckHardwareCompositionSupport"],
        ]),
        Kind::Duplication => join(&[
            &OBJECT,
            &[
                "GetDesc",
                "AcquireNextFrame",
                "GetFrameDirtyRects",
                "GetFrameMoveRects",
                "GetFramePointerShape",
                "MapDesktopSurface",
                "UnMapDesktopSurface",
                "ReleaseFrame",
            ],
        ]),
        Kind::DxgiDevice => join(&[
            &OBJECT,
            &["GetAdapter", "CreateSurface", "QueryResourceResidency", "SetGPUThreadPriority", "GetGPUThreadPriority"],
            &["SetMaximumFrameLatency", "GetMaximumFrameLatency"],
            &["OfferResources", "ReclaimResources", "EnqueueSetEvent"],
            &["Trim"],
        ]),
        Kind::SwapChain => join(&[
            &OBJECT,
            &["GetDevice"],
            &[
                "Present",
                "GetBuffer",
                "SetFullscreenState",
                "GetFullscreenState",
                "GetDesc",
                "ResizeBuffers",
                "ResizeTarget",
                "GetContainingOutput",
                "GetFrameStatistics",
                "GetLastPresentCount",
            ],
            // IDXGISwapChain1
            &[
                "GetDesc1",
                "GetFullscreenDesc",
                "GetHwnd",
                "GetCoreWindow",
                "Present1",
                "IsTemporaryMonoSupported",
                "GetRestrictToOutput",
                "SetBackgroundColor",
                "GetBackgroundColor",
                "SetRotation",
                "GetRotation",
            ],
            // IDXGISwapChain2, 3 and 4 (#391: Firefox's video swap chain
            // sets its colour space).
            &[
                "SetSourceSize",
                "GetSourceSize",
                "SetMaximumFrameLatency",
                "GetMaximumFrameLatency",
                "GetFrameLatencyWaitableObject",
                "SetMatrixTransform",
                "GetMatrixTransform",
            ],
            &["GetCurrentBackBufferIndex", "CheckColorSpaceSupport", "SetColorSpace1", "ResizeBuffers1"],
            &["SetHDRMetaData"],
        ]),
        Kind::Device => vec![
            "CreateBuffer",
            "CreateTexture1D",
            "CreateTexture2D",
            "CreateTexture3D",
            "CreateShaderResourceView",
            "CreateUnorderedAccessView",
            "CreateRenderTargetView",
            "CreateDepthStencilView",
            "CreateInputLayout",
            "CreateVertexShader",
            "CreateGeometryShader",
            "CreateGeometryShaderWithStreamOutput",
            "CreatePixelShader",
            "CreateHullShader",
            "CreateDomainShader",
            "CreateComputeShader",
            "CreateClassLinkage",
            "CreateBlendState",
            "CreateDepthStencilState",
            "CreateRasterizerState",
            "CreateSamplerState",
            "CreateQuery",
            "CreatePredicate",
            "CreateCounter",
            "CreateDeferredContext",
            "OpenSharedResource",
            "CheckFormatSupport",
            "CheckMultisampleQualityLevels",
            "CheckCounterInfo",
            "CheckCounter",
            "CheckFeatureSupport",
            "GetPrivateData",
            "SetPrivateData",
            "SetPrivateDataInterface",
            "GetFeatureLevel",
            "GetCreationFlags",
            "GetDeviceRemovedReason",
            "GetImmediateContext",
            "SetExceptionMode",
            "GetExceptionMode",
            // ID3D11Device1
            "GetImmediateContext1",
            "CreateDeferredContext1",
            "CreateBlendState1",
            "CreateRasterizerState1",
            "CreateDeviceContextState",
            "OpenSharedResource1",
            "OpenSharedResourceByName",
        ],
        Kind::Context => join(&[
            &CHILD,
            &[
                "VSSetConstantBuffers",
                "PSSetShaderResources",
                "PSSetShader",
                "PSSetSamplers",
                "VSSetShader",
                "DrawIndexed",
                "Draw",
                "Map",
                "Unmap",
                "PSSetConstantBuffers",
                "IASetInputLayout",
                "IASetVertexBuffers",
                "IASetIndexBuffer",
                "DrawIndexedInstanced",
                "DrawInstanced",
                "GSSetConstantBuffers",
                "GSSetShader",
                "IASetPrimitiveTopology",
                "VSSetShaderResources",
                "VSSetSamplers",
                "Begin",
                "End",
                "GetData",
                "SetPredication",
                "GSSetShaderResources",
                "GSSetSamplers",
                "OMSetRenderTargets",
                "OMSetRenderTargetsAndUnorderedAccessViews",
                "OMSetBlendState",
                "OMSetDepthStencilState",
                "SOSetTargets",
                "DrawAuto",
                "DrawIndexedInstancedIndirect",
                "DrawInstancedIndirect",
                "Dispatch",
                "DispatchIndirect",
                "RSSetState",
                "RSSetViewports",
                "RSSetScissorRects",
                "CopySubresourceRegion",
                "CopyResource",
                "UpdateSubresource",
                "CopyStructureCount",
                "ClearRenderTargetView",
                "ClearUnorderedAccessViewUint",
                "ClearUnorderedAccessViewFloat",
                "ClearDepthStencilView",
                "GenerateMips",
                "SetResourceMinLOD",
                "GetResourceMinLOD",
                "ResolveSubresource",
                "ExecuteCommandList",
                "HSSetShaderResources",
                "HSSetShader",
                "HSSetSamplers",
                "HSSetConstantBuffers",
                "DSSetShaderResources",
                "DSSetShader",
                "DSSetSamplers",
                "DSSetConstantBuffers",
                "CSSetShaderResources",
                "CSSetUnorderedAccessViews",
                "CSSetShader",
                "CSSetSamplers",
                "CSSetConstantBuffers",
                "VSGetConstantBuffers",
                "PSGetShaderResources",
                "PSGetShader",
                "PSGetSamplers",
                "VSGetShader",
                "PSGetConstantBuffers",
                "IAGetInputLayout",
                "IAGetVertexBuffers",
                "IAGetIndexBuffer",
                "GSGetConstantBuffers",
                "GSGetShader",
                "IAGetPrimitiveTopology",
                "VSGetShaderResources",
                "VSGetSamplers",
                "GetPredication",
                "GSGetShaderResources",
                "GSGetSamplers",
                "OMGetRenderTargets",
                "OMGetRenderTargetsAndUnorderedAccessViews",
                "OMGetBlendState",
                "OMGetDepthStencilState",
                "SOGetTargets",
                "RSGetState",
                "RSGetViewports",
                "RSGetScissorRects",
                "HSGetShaderResources",
                "HSGetShader",
                "HSGetSamplers",
                "HSGetConstantBuffers",
                "DSGetShaderResources",
                "DSGetShader",
                "DSGetSamplers",
                "DSGetConstantBuffers",
                "CSGetShaderResources",
                "CSGetUnorderedAccessViews",
                "CSGetShader",
                "CSGetSamplers",
                "CSGetConstantBuffers",
                "ClearState",
                "Flush",
                "GetType",
                "GetContextFlags",
                "FinishCommandList",
                // ID3D11DeviceContext1 (#1873: Qt 6's Direct3D 11 RHI
                // needs it, and binds its uniforms at offsets)
                "CopySubresourceRegion1",
                "UpdateSubresource1",
                "DiscardResource",
                "DiscardView",
                "VSSetConstantBuffers1",
                "HSSetConstantBuffers1",
                "DSSetConstantBuffers1",
                "GSSetConstantBuffers1",
                "PSSetConstantBuffers1",
                "CSSetConstantBuffers1",
                "VSGetConstantBuffers1",
                "HSGetConstantBuffers1",
                "DSGetConstantBuffers1",
                "GSGetConstantBuffers1",
                "PSGetConstantBuffers1",
                "CSGetConstantBuffers1",
                "SwapDeviceContextState",
                "ClearView",
                "DiscardView1",
            ],
        ]),
        Kind::Buffer | Kind::Texture1D | Kind::Texture2D | Kind::Texture3D => {
            join(&[&CHILD, &["GetType", "SetEvictionPriority", "GetEvictionPriority", "GetDesc"]])
        }
        Kind::RenderTargetView | Kind::DepthStencilView | Kind::ShaderResourceView | Kind::UnorderedAccessView => {
            join(&[&CHILD, &["GetResource", "GetDesc"]])
        }
        Kind::BlendState | Kind::DepthStencilState | Kind::RasterizerState | Kind::SamplerState => join(&[&CHILD, &["GetDesc"]]),
        Kind::Query => join(&[&CHILD, &["GetDataSize", "GetDesc"]]),
        Kind::ClassLinkage => join(&[&CHILD, &["GetClassInstance", "CreateClassInstance"]]),
        Kind::ClassInstance => join(&[&CHILD, &["GetClassLinkage", "GetDesc", "GetInstanceName", "GetTypeName"]]),
        Kind::Blob => vec!["GetBufferPointer", "GetBufferSize"],
        // d3d11shader.h
        Kind::ShaderReflection => vec![
            "GetDesc",
            "GetConstantBufferByIndex",
            "GetConstantBufferByName",
            "GetResourceBindingDesc",
            "GetInputParameterDesc",
            "GetOutputParameterDesc",
            "GetPatchConstantParameterDesc",
            "GetVariableByName",
            "GetResourceBindingDescByName",
            "GetMovInstructionCount",
            "GetMovcInstructionCount",
            "GetConversionInstructionCount",
            "GetBitwiseInstructionCount",
            "GetGSInputPrimitive",
            "IsSampleFrequencyShader",
            "GetNumInterfaceSlots",
            "GetMinFeatureLevel",
            "GetThreadGroupSize",
            "GetRequiresFlags",
        ],
        Kind::ReflectionBuffer => vec!["GetDesc", "GetVariableByIndex", "GetVariableByName"],
        Kind::ReflectionVariable => vec!["GetDesc", "GetType", "GetBuffer", "GetInterfaceSlot"],
        Kind::ReflectionType => vec![
            "GetDesc",
            "GetMemberTypeByIndex",
            "GetMemberTypeByName",
            "GetMemberTypeName",
            "IsEqual",
            "GetSubType",
            "GetBaseClass",
            "GetNumInterfaces",
            "GetInterfaceByIndex",
            "IsOfType",
            "ImplementsInterface",
        ],
        // IDXGIObject, IDXGIDeviceSubObject, IDXGIResource
        Kind::DxgiResource => {
            join(&[
                &OBJECT,
                &["GetDevice", "GetSharedHandle", "GetUsage", "SetEvictionPriority", "GetEvictionPriority"],
                // IDXGIResource1
                &["GetSubresourceSurface", "CreateSharedHandle"],
            ])
        }
        // IDXGIObject, IDXGIDeviceSubObject, IDXGIKeyedMutex
        Kind::KeyedMutex => join(&[&OBJECT, &["GetDevice", "AcquireSync", "ReleaseSync"]]),
        Kind::Multithread => vec!["Enter", "Leave", "SetMultithreadProtected", "GetMultithreadProtected"],
        // IDCompositionDevice2, then IDCompositionDesktopDevice's own.
        Kind::DcompDevice => vec![
            "Commit",
            "WaitForCommitCompletion",
            "GetFrameStatistics",
            "CreateVisual",
            "CreateSurfaceFactory",
            "CreateSurface",
            "CreateVirtualSurface",
            "CreateTranslateTransform",
            "CreateScaleTransform",
            "CreateRotateTransform",
            "CreateSkewTransform",
            "CreateMatrixTransform",
            "CreateTransformGroup",
            "CreateTranslateTransform3D",
            "CreateScaleTransform3D",
            "CreateRotateTransform3D",
            "CreateMatrixTransform3D",
            "CreateTransform3DGroup",
            "CreateEffectGroup",
            "CreateRectangleClip",
            "CreateAnimation",
            "CreateTargetForHwnd",
            "CreateSurfaceFromHandle",
            "CreateSurfaceFromHwnd",
        ],
        Kind::DcompFirstDevice => vec![
            "Commit",
            "WaitForCommitCompletion",
            "GetFrameStatistics",
            "CreateTargetForHwnd",
            "CreateVisual",
            "CreateSurface",
            "CreateVirtualSurface",
            "CreateSurfaceFromHandle",
            "CreateSurfaceFromHwnd",
            "CreateTranslateTransform",
            "CreateScaleTransform",
            "CreateRotateTransform",
            "CreateSkewTransform",
            "CreateMatrixTransform",
            "CreateTransformGroup",
            "CreateTranslateTransform3D",
            "CreateScaleTransform3D",
            "CreateRotateTransform3D",
            "CreateMatrixTransform3D",
            "CreateTransform3DGroup",
            "CreateEffectGroup",
            "CreateRectangleClip",
            "CreateAnimation",
            "CheckDeviceState",
        ],
        Kind::DcompTarget => vec!["SetRoot"],
        // Overloads sit in the vtable in reverse order of their
        // declaration in dcomp.h: the IDCompositionAnimation* (or
        // IDCompositionTransform*, IDCompositionClip*) one first.
        Kind::DcompVisual => vec![
            "SetOffsetXAnimation",
            "SetOffsetX",
            "SetOffsetYAnimation",
            "SetOffsetY",
            "SetTransformObject",
            "SetTransform",
            "SetTransformParent",
            "SetEffect",
            "SetBitmapInterpolationMode",
            "SetBorderMode",
            "SetClipObject",
            "SetClip",
            "SetContent",
            "AddVisual",
            "RemoveVisual",
            "RemoveAllVisuals",
            "SetCompositeMode",
            // IDCompositionVisual2
            "SetOpacityMode",
            "SetBackFaceVisibility",
        ],
        Kind::DcompSurface => SURFACE.to_vec(),
        Kind::DcompVirtualSurface => join(&[&SURFACE, &["Resize", "Trim"]]),
        Kind::DcompSurfaceFactory => vec!["CreateSurface", "CreateVirtualSurface"],
        Kind::DcompSource => Vec::new(),
        Kind::FactoryMedia => vec!["CreateSwapChainForCompositionSurfaceHandle", "CreateDecodeSwapChainForCompositionSurfaceHandle"],
        Kind::DcompClip => CLIP_SETTERS.iter().flat_map(|(animation, value)| [*animation, *value]).collect(),
        Kind::DcompTranslate
        | Kind::DcompScale
        | Kind::DcompRotate
        | Kind::DcompSkew
        | Kind::DcompTranslate3D
        | Kind::DcompScale3D
        | Kind::DcompRotate3D => transform_setters(kind).iter().flat_map(|(animation, value)| [*animation, *value]).collect(),
        // SetMatrix(const D2D_MATRIX_3X2_F& or D3DMATRIX&), then
        // SetMatrixElement's pair (row, column, animation or float).
        Kind::DcompMatrix | Kind::DcompMatrix3D => vec!["SetMatrix", "SetMatrixElementAnimation", "SetMatrixElement"],
        Kind::DcompTransformGroup | Kind::DcompTransform3DGroup => Vec::new(),
        // dcomp.h's, the animation overload first.
        Kind::DcompEffectGroup => vec!["SetOpacityAnimation", "SetOpacity", "SetTransform3D"],
        // dcompanimation.h's.
        Kind::DcompAnimation => vec!["Reset", "SetAbsoluteBeginTime", "AddCubic", "AddSinusoidal", "AddRepeat", "End"],
        Kind::VideoDevice => vec![
            "CreateVideoDecoder",
            "CreateVideoProcessor",
            "CreateAuthenticatedChannel",
            "CreateCryptoSession",
            "CreateVideoDecoderOutputView",
            "CreateVideoProcessorInputView",
            "CreateVideoProcessorOutputView",
            "CreateVideoProcessorEnumerator",
            "GetVideoDecoderProfileCount",
            "GetVideoDecoderProfile",
            "CheckVideoDecoderFormat",
            "GetVideoDecoderConfigCount",
            "GetVideoDecoderConfig",
            "GetContentProtectionCaps",
            "CheckCryptoKeyExchange",
            "SetPrivateData",
            "SetPrivateDataInterface",
            // ID3D11VideoDevice1
            "GetCryptoSessionPrivateDataSize",
            "GetVideoDecoderCaps",
            "CheckVideoDecoderDownsampling",
            "RecommendVideoDecoderDownsampleParameters",
        ],
        Kind::VideoContext => join(&[&CHILD, &VIDEO_CONTEXT]),
        Kind::VideoProcessorEnumerator => join(&[
            &CHILD,
            &[
                "GetVideoProcessorContentDesc",
                "CheckVideoProcessorFormat",
                "GetVideoProcessorCaps",
                "GetVideoProcessorRateConversionCaps",
                "GetVideoProcessorCustomRate",
                "GetVideoProcessorFilterRange",
                // ID3D11VideoProcessorEnumerator1
                "CheckVideoProcessorFormatConversion",
            ],
        ]),
        Kind::VideoProcessor => join(&[&CHILD, &["GetContentDesc", "GetRateConversionCaps"]]),
        Kind::VideoProcessorInputView | Kind::VideoProcessorOutputView => join(&[&CHILD, &["GetResource", "GetDesc"]]),
        Kind::InputLayout
        | Kind::VertexShader
        | Kind::PixelShader
        | Kind::GeometryShader
        | Kind::HullShader
        | Kind::DomainShader
        | Kind::ComputeShader => CHILD.to_vec(),
    }
}

/// ID3D11VideoContext's methods after ID3D11DeviceChild's, then
/// ID3D11VideoContext1's and ID3D11VideoContext2's.
pub const VIDEO_CONTEXT: [&str; 76] = [
    "GetDecoderBuffer",
    "ReleaseDecoderBuffer",
    "DecoderBeginFrame",
    "DecoderEndFrame",
    "SubmitDecoderBuffers",
    "DecoderExtension",
    "VideoProcessorSetOutputTargetRect",
    "VideoProcessorSetOutputBackgroundColor",
    "VideoProcessorSetOutputColorSpace",
    "VideoProcessorSetOutputAlphaFillMode",
    "VideoProcessorSetOutputConstriction",
    "VideoProcessorSetOutputStereoMode",
    "VideoProcessorSetOutputExtension",
    "VideoProcessorGetOutputTargetRect",
    "VideoProcessorGetOutputBackgroundColor",
    "VideoProcessorGetOutputColorSpace",
    "VideoProcessorGetOutputAlphaFillMode",
    "VideoProcessorGetOutputConstriction",
    "VideoProcessorGetOutputStereoMode",
    "VideoProcessorGetOutputExtension",
    "VideoProcessorSetStreamFrameFormat",
    "VideoProcessorSetStreamColorSpace",
    "VideoProcessorSetStreamOutputRate",
    "VideoProcessorSetStreamSourceRect",
    "VideoProcessorSetStreamDestRect",
    "VideoProcessorSetStreamAlpha",
    "VideoProcessorSetStreamPalette",
    "VideoProcessorSetStreamPixelAspectRatio",
    "VideoProcessorSetStreamLumaKey",
    "VideoProcessorSetStreamStereoFormat",
    "VideoProcessorSetStreamAutoProcessingMode",
    "VideoProcessorSetStreamFilter",
    "VideoProcessorSetStreamExtension",
    "VideoProcessorGetStreamFrameFormat",
    "VideoProcessorGetStreamColorSpace",
    "VideoProcessorGetStreamOutputRate",
    "VideoProcessorGetStreamSourceRect",
    "VideoProcessorGetStreamDestRect",
    "VideoProcessorGetStreamAlpha",
    "VideoProcessorGetStreamPalette",
    "VideoProcessorGetStreamPixelAspectRatio",
    "VideoProcessorGetStreamLumaKey",
    "VideoProcessorGetStreamStereoFormat",
    "VideoProcessorGetStreamAutoProcessingMode",
    "VideoProcessorGetStreamFilter",
    "VideoProcessorGetStreamExtension",
    "VideoProcessorBlt",
    "NegotiateCryptoSessionKeyExchange",
    "EncryptionBlt",
    "DecryptionBlt",
    "StartSessionKeyRefresh",
    "FinishSessionKeyRefresh",
    "GetEncryptionBltKey",
    "NegotiateAuthenticatedChannelKeyExchange",
    "QueryAuthenticatedChannel",
    "ConfigureAuthenticatedChannel",
    "VideoProcessorSetStreamRotation",
    "VideoProcessorGetStreamRotation",
    // ID3D11VideoContext1
    "SubmitDecoderBuffers1",
    "GetDataForNewHardwareKey",
    "CheckCryptoSessionStatus",
    "DecoderEnableDownsampling",
    "DecoderUpdateDownsampling",
    "VideoProcessorSetOutputColorSpace1",
    "VideoProcessorSetOutputShaderUsage",
    "VideoProcessorGetOutputColorSpace1",
    "VideoProcessorGetOutputShaderUsage",
    "VideoProcessorSetStreamColorSpace1",
    "VideoProcessorSetStreamMirror",
    "VideoProcessorGetStreamColorSpace1",
    "VideoProcessorGetStreamMirror",
    "VideoProcessorGetBehaviorHints",
    // ID3D11VideoContext2
    "VideoProcessorSetOutputHDRMetaData",
    "VideoProcessorGetOutputHDRMetaData",
    "VideoProcessorSetStreamHDRMetaData",
    "VideoProcessorGetStreamHDRMetaData",
];

/// IDCompositionSurface's methods.
const SURFACE: [&str; 5] = ["BeginDraw", "EndDraw", "SuspendDraw", "ResumeDraw", "Scroll"];

/// IDCompositionRectangleClip's setters: each property's
/// IDCompositionAnimation* overload, then its float one.
pub const CLIP_SETTERS: [(&str, &str); 12] = [
    ("SetLeftAnimation", "SetLeft"),
    ("SetTopAnimation", "SetTop"),
    ("SetRightAnimation", "SetRight"),
    ("SetBottomAnimation", "SetBottom"),
    ("SetTopLeftRadiusXAnimation", "SetTopLeftRadiusX"),
    ("SetTopLeftRadiusYAnimation", "SetTopLeftRadiusY"),
    ("SetTopRightRadiusXAnimation", "SetTopRightRadiusX"),
    ("SetTopRightRadiusYAnimation", "SetTopRightRadiusY"),
    ("SetBottomLeftRadiusXAnimation", "SetBottomLeftRadiusX"),
    ("SetBottomLeftRadiusYAnimation", "SetBottomLeftRadiusY"),
    ("SetBottomRightRadiusXAnimation", "SetBottomRightRadiusX"),
    ("SetBottomRightRadiusYAnimation", "SetBottomRightRadiusY"),
];

/// A transform object's property setters (#377), in the order of the
/// transform's properties (`dcomp::Transform::properties`): each one's
/// IDCompositionAnimation* overload, then its float one.
pub fn transform_setters(kind: Kind) -> &'static [(&'static str, &'static str)] {
    const OFFSET: [(&str, &str); 3] =
        [("SetOffsetXAnimation", "SetOffsetX"), ("SetOffsetYAnimation", "SetOffsetY"), ("SetOffsetZAnimation", "SetOffsetZ")];
    const SCALE: [(&str, &str); 4] = [
        ("SetScaleXAnimation", "SetScaleX"),
        ("SetScaleYAnimation", "SetScaleY"),
        ("SetCenterXAnimation", "SetCenterX"),
        ("SetCenterYAnimation", "SetCenterY"),
    ];
    const ROTATE: [(&str, &str); 3] =
        [("SetAngleAnimation", "SetAngle"), ("SetCenterXAnimation", "SetCenterX"), ("SetCenterYAnimation", "SetCenterY")];
    const SKEW: [(&str, &str); 4] = [
        ("SetAngleXAnimation", "SetAngleX"),
        ("SetAngleYAnimation", "SetAngleY"),
        ("SetCenterXAnimation", "SetCenterX"),
        ("SetCenterYAnimation", "SetCenterY"),
    ];
    const SCALE_3D: [(&str, &str); 6] = [
        ("SetScaleXAnimation", "SetScaleX"),
        ("SetScaleYAnimation", "SetScaleY"),
        ("SetScaleZAnimation", "SetScaleZ"),
        ("SetCenterXAnimation", "SetCenterX"),
        ("SetCenterYAnimation", "SetCenterY"),
        ("SetCenterZAnimation", "SetCenterZ"),
    ];
    const ROTATE_3D: [(&str, &str); 7] = [
        ("SetAngleAnimation", "SetAngle"),
        ("SetAxisXAnimation", "SetAxisX"),
        ("SetAxisYAnimation", "SetAxisY"),
        ("SetAxisZAnimation", "SetAxisZ"),
        ("SetCenterXAnimation", "SetCenterX"),
        ("SetCenterYAnimation", "SetCenterY"),
        ("SetCenterZAnimation", "SetCenterZ"),
    ];
    match kind {
        Kind::DcompTranslate => &OFFSET[..2],
        Kind::DcompTranslate3D => &OFFSET,
        Kind::DcompScale => &SCALE,
        Kind::DcompRotate => &ROTATE,
        Kind::DcompSkew => &SKEW,
        Kind::DcompScale3D => &SCALE_3D,
        Kind::DcompRotate3D => &ROTATE_3D,
        _ => &[],
    }
}

/// A method's arguments after `this`, as a 32-bit caller pushes them:
/// every argument of these interfaces is one stack slot (pointers,
/// handles, UINTs, enums, BOOLs, and FLOATs by value).
pub fn arg_count(kind: Kind, method: &str) -> Option<usize> {
    if matches!(
        kind,
        Kind::DcompDevice
            | Kind::DcompFirstDevice
            | Kind::DcompTarget
            | Kind::DcompVisual
            | Kind::DcompClip
            | Kind::DcompSurface
            | Kind::DcompVirtualSurface
            | Kind::DcompSurfaceFactory
            | Kind::DcompSource
            | Kind::DcompTranslate
            | Kind::DcompScale
            | Kind::DcompRotate
            | Kind::DcompSkew
            | Kind::DcompMatrix
            | Kind::DcompTransformGroup
            | Kind::DcompTranslate3D
            | Kind::DcompScale3D
            | Kind::DcompRotate3D
            | Kind::DcompMatrix3D
            | Kind::DcompTransform3DGroup
            | Kind::DcompEffectGroup
            | Kind::DcompAnimation
    ) {
        return dcomp_arg_count(kind, method);
    }
    if matches!(kind, Kind::ShaderReflection | Kind::ReflectionBuffer | Kind::ReflectionVariable | Kind::ReflectionType) {
        return reflection_arg_count(kind, method);
    }
    if matches!(
        kind,
        Kind::VideoDevice
            | Kind::VideoContext
            | Kind::VideoProcessorEnumerator
            | Kind::VideoProcessor
            | Kind::VideoProcessorInputView
            | Kind::VideoProcessorOutputView
    ) {
        return video_arg_count(kind, method);
    }
    Some(match method {
        "QueryInterface" => 2,
        "AddRef" | "Release" => 0,
        "SetPrivateData" | "GetPrivateData" => 3,
        "SetPrivateDataInterface" | "GetParent" => 2,
        // IDXGIDeviceSubObject::GetDevice(riid, ppv); ID3D11DeviceChild's
        // takes the device pointer only.
        "GetDevice" => if matches!(kind, Kind::SwapChain | Kind::DxgiResource | Kind::KeyedMutex) { 2 } else { 1 },
        // IDXGIKeyedMutex: (UINT64 key, milliseconds) and (UINT64 key); a
        // UINT64 is two slots.
        "AcquireSync" => 3,
        "ReleaseSync" => 2,
        // IDXGIResource1, ID3D11Device1
        "GetSubresourceSurface" | "CreateDeferredContext1" | "CreateBlendState1" | "CreateRasterizerState1" => 2,
        "CreateSharedHandle" | "OpenSharedResourceByName" => 4,
        "GetImmediateContext1" => 1,
        "CreateDeviceContextState" => 7,
        "OpenSharedResource1" => 3,
        // ID3D10Multithread
        "Enter" | "Leave" | "GetMultithreadProtected" => 0,
        "SetMultithreadProtected" => 1,
        // IDXGIResource's (&priority); ID3D11Resource's returns it.
        "GetEvictionPriority" if kind == Kind::DxgiResource => 1,
        "GetSharedHandle" | "GetUsage" => 1,
        // A resource's (dimension out); a context's has none.
        "GetType" => if kind == Kind::Context { 0 } else { 1 },
        "GetDesc" | "GetDesc1" | "GetDesc2" | "GetDesc3" | "GetResource" => 1,
        "GetDataSize" | "GetEvictionPriority" | "GetBufferPointer" | "GetBufferSize" => 0,
        "SetEvictionPriority" => 1,
        "GetClassInstance" => 3,
        "CreateClassInstance" => 6,
        "GetClassLinkage" => 1,
        "GetInstanceName" | "GetTypeName" => 2,
        // IDXGIFactory(1, 2)
        "EnumAdapters" | "EnumAdapters1" | "MakeWindowAssociation" | "CreateSoftwareAdapter" => 2,
        "GetWindowAssociation" => 1,
        "CreateSwapChain" => 3,
        "IsCurrent" | "IsWindowedStereoEnabled" => 0,
        "CreateSwapChainForHwnd" => 6,
        "CreateSwapChainForCoreWindow" => 5,
        "GetSharedResourceAdapterLuid" | "RegisterStereoStatusEvent" | "RegisterOcclusionStatusEvent" => 2,
        "RegisterStereoStatusWindow" | "RegisterOcclusionStatusWindow" => 3,
        "UnregisterStereoStatus" | "UnregisterOcclusionStatus" => 1,
        "CreateSwapChainForComposition" => 4,
        // IDXGIFactory3 to 6 (GetCreationFlags takes none): (LUID by value (two slots), iid, &adapter),
        // (iid, &adapter), (feature, data, size), (index, preference, iid,
        // &adapter)
        "EnumAdapterByLuid" => 4,
        "EnumWarpAdapter" => 2,
        "EnumAdapterByGpuPreference" => 4,
        // IDXGIAdapter3: (event, &cookie), (cookie), (node, group, &info),
        // (node, group, bytes), (event, &cookie), (cookie)
        "RegisterHardwareContentProtectionTeardownStatusEvent" | "RegisterVideoMemoryBudgetChangeNotificationEvent" => 2,
        "UnregisterHardwareContentProtectionTeardownStatus" | "UnregisterVideoMemoryBudgetChangeNotification" => 1,
        "QueryVideoMemoryInfo" | "SetVideoMemoryReservation" => 3,
        // IDXGIFactoryMedia: (device, surface handle, desc, [decode
        // buffers,] output, &swap chain)
        "CreateSwapChainForCompositionSurfaceHandle" => 5,
        "CreateDecodeSwapChainForCompositionSurfaceHandle" => 6,
        // IDXGIAdapter, IDXGIOutput, IDXGIDevice
        "EnumOutputs" | "CheckInterfaceSupport" => 2,
        "GetDisplayModeList" => 4,
        "FindClosestMatchingMode" => 3,
        "WaitForVBlank" | "ReleaseOwnership" => 0,
        "TakeOwnership" => 2,
        "GetGammaControlCapabilities" | "SetGammaControl" | "GetGammaControl" | "SetDisplaySurface" | "GetDisplaySurfaceData"
        | "GetFrameStatistics" => 1,
        "GetAdapter" | "SetGPUThreadPriority" | "GetGPUThreadPriority" | "SetMaximumFrameLatency" | "GetMaximumFrameLatency" => 1,
        "CreateSurface" => 5,
        "QueryResourceResidency" => 3,
        // IDXGIDevice2, IDXGIDevice3
        "OfferResources" | "ReclaimResources" => 3,
        "EnqueueSetEvent" => 1,
        "Trim" => 0,
        // IDXGISwapChain(1)
        "Present" | "SetFullscreenState" | "GetFullscreenState" | "GetCoreWindow" => 2,
        "GetBuffer" | "Present1" => 3,
        "ResizeBuffers" => 5,
        "ResizeTarget" | "GetContainingOutput" | "GetLastPresentCount" | "GetFullscreenDesc" | "GetHwnd" | "GetRestrictToOutput"
        | "SetBackgroundColor" | "GetBackgroundColor" | "SetRotation" | "GetRotation" => 1,
        "IsTemporaryMonoSupported" => 0,
        // IDXGISwapChain2, 3, 4
        "SetSourceSize" | "GetSourceSize" | "CheckColorSpaceSupport" => 2,
        "GetFrameLatencyWaitableObject" | "GetCurrentBackBufferIndex" => 0,
        "SetMatrixTransform" | "GetMatrixTransform" | "SetColorSpace1" => 1,
        "ResizeBuffers1" => 7,
        "SetHDRMetaData" => 3,
        // IDXGIOutput1 to 6
        "GetDisplayModeList1" | "CheckOverlayColorSpaceSupport" => 4,
        "FindClosestMatchingMode1" | "CheckOverlaySupport" => 3,
        "GetDisplaySurfaceData1" | "CheckHardwareCompositionSupport" => 1,
        "DuplicateOutput" => 2,
        "DuplicateOutput1" => 5,
        // IDXGIOutputDuplication
        "AcquireNextFrame" | "GetFrameDirtyRects" | "GetFrameMoveRects" => 3,
        "GetFramePointerShape" => 4,
        "MapDesktopSurface" => 1,
        "UnMapDesktopSurface" | "ReleaseFrame" => 0,
        "SupportsOverlays" => 0,
        // ID3D11Device
        "CreateBuffer" | "CreateTexture1D" | "CreateTexture2D" | "CreateTexture3D" | "CreateShaderResourceView"
        | "CreateUnorderedAccessView" | "CreateRenderTargetView" | "CreateDepthStencilView" | "OpenSharedResource"
        | "CheckMultisampleQualityLevels" | "CheckFeatureSupport" => 3,
        "CreateInputLayout" => 5,
        "CreateVertexShader" | "CreateGeometryShader" | "CreatePixelShader" | "CreateHullShader" | "CreateDomainShader"
        | "CreateComputeShader" => 4,
        "CreateGeometryShaderWithStreamOutput" | "CheckCounter" => 9,
        "CreateClassLinkage" | "CheckCounterInfo" | "GetImmediateContext" | "SetExceptionMode" => 1,
        "CreateBlendState" | "CreateDepthStencilState" | "CreateRasterizerState" | "CreateSamplerState" | "CreateQuery"
        | "CreatePredicate" | "CreateCounter" | "CreateDeferredContext" | "CheckFormatSupport" => 2,
        "GetFeatureLevel" | "GetCreationFlags" | "GetDeviceRemovedReason" | "GetExceptionMode" => 0,
        // ID3D11DeviceContext
        "DrawIndexed" | "IASetIndexBuffer" | "IAGetIndexBuffer" | "OMSetRenderTargets" | "OMGetRenderTargets"
        | "OMSetBlendState" | "OMGetBlendState" | "SOSetTargets" | "Dispatch" | "CopyStructureCount" => 3,
        "Draw" | "Unmap" | "SetPredication" | "GetPredication" | "OMSetDepthStencilState" | "OMGetDepthStencilState"
        | "SOGetTargets" | "DrawIndexedInstancedIndirect" | "DrawInstancedIndirect" | "DispatchIndirect" | "RSSetViewports"
        | "RSSetScissorRects" | "RSGetViewports" | "RSGetScissorRects" | "CopyResource" | "ClearRenderTargetView"
        | "ClearUnorderedAccessViewUint" | "ClearUnorderedAccessViewFloat" | "SetResourceMinLOD" | "ExecuteCommandList"
        | "FinishCommandList" => 2,
        "Map" | "IASetVertexBuffers" | "IAGetVertexBuffers" | "DrawIndexedInstanced" | "ResolveSubresource" => 5,
        "DrawInstanced" | "GetData" | "ClearDepthStencilView" | "CSSetUnorderedAccessViews" => 4,
        "IASetInputLayout" | "IAGetInputLayout" | "IASetPrimitiveTopology" | "IAGetPrimitiveTopology" | "Begin" | "End"
        | "RSSetState" | "RSGetState" | "GenerateMips" | "GetResourceMinLOD" => 1,
        "OMSetRenderTargetsAndUnorderedAccessViews" => 7,
        "OMGetRenderTargetsAndUnorderedAccessViews" => 6,
        "DrawAuto" | "ClearState" | "Flush" | "GetContextFlags" => 0,
        "CopySubresourceRegion" => 8,
        "UpdateSubresource" => 6,
        // ID3D11DeviceContext1: the copies with their flags; (start,
        // count, buffers, &first constants, &constant counts); (view,
        // colour, rects, count); (view, rects, count); (state, &previous)
        "CopySubresourceRegion1" => 9,
        "UpdateSubresource1" => 7,
        "DiscardResource" | "DiscardView" => 1,
        _ if method.ends_with("ConstantBuffers1") => 5,
        "ClearView" => 4,
        "DiscardView1" => 3,
        "SwapDeviceContextState" => 2,
        // The stages' Set/Get of shaders (shader, class instances, count),
        // constant buffers, resources, samplers (start, count, array), and
        // CSGetUnorderedAccessViews (start, count, array).
        _ if method.len() > 2 && matches!(&method[..2], "VS" | "PS" | "GS" | "HS" | "DS" | "CS") => 3,
        _ => return None,
    })
}

/// DirectComposition's methods' arguments after `this` (a float, a
/// pointer, a handle, an enum and a BOOL are a slot each).
fn dcomp_arg_count(kind: Kind, method: &str) -> Option<usize> {
    if !methods(kind).contains(&method) && !UNKNOWN.contains(&method) {
        return None;
    }
    Some(match method {
        "QueryInterface" => 2,
        "AddRef" | "Release" | "Commit" | "WaitForCommitCompletion" | "RemoveAllVisuals" | "EndDraw" | "SuspendDraw"
        | "ResumeDraw" => 0,
        // (rect, iid, &object, &offset); (scroll, clip, dx, dy)
        "BeginDraw" | "Scroll" => 4,
        "Resize" | "Trim" => 2,
        "CreateSurface" | "CreateVirtualSurface" => 5,
        "AddVisual" | "CreateTransformGroup" | "CreateTransform3DGroup" | "CreateTargetForHwnd" | "SetMatrixElement"
        | "SetMatrixElementAnimation" => 3,
        "CreateSurfaceFactory" | "CreateSurfaceFromHandle" | "CreateSurfaceFromHwnd" => 2,
        // IDCompositionAnimation's: a double is two slots, a
        // LARGE_INTEGER too.
        "Reset" => 0,
        "SetAbsoluteBeginTime" => 2,
        "AddCubic" | "AddSinusoidal" => 6,
        "AddRepeat" => 4,
        "End" => 3,
        _ => 1,
    })
}

/// The video interfaces' methods' arguments after `this` (#391): a
/// pointer, handle, enum, BOOL or FLOAT a slot each; a SIZE by value
/// two.
fn video_arg_count(kind: Kind, method: &str) -> Option<usize> {
    if !vtable_methods(kind).contains(&method) {
        return None;
    }
    Some(match method {
        "AddRef" | "Release" | "GetVideoDecoderProfileCount" => 0,
        "GetDevice" | "GetResource" | "GetDesc" | "GetContentDesc" | "GetRateConversionCaps" | "GetVideoProcessorContentDesc"
        | "GetVideoProcessorCaps" | "DecoderEndFrame" | "FinishSessionKeyRefresh" => 1,
        "QueryInterface" | "SetPrivateDataInterface" | "CreateAuthenticatedChannel" | "CreateVideoProcessorEnumerator"
        | "GetVideoDecoderProfile" | "GetVideoDecoderConfigCount" | "CheckVideoProcessorFormat" | "GetVideoProcessorRateConversionCaps"
        | "GetVideoProcessorFilterRange" | "ReleaseDecoderBuffer" | "DecoderExtension" | "CheckCryptoSessionStatus"
        | "DecoderUpdateDownsampling" => 2,
        "GetPrivateData" | "SetPrivateData" | "CreateVideoDecoder" | "CreateVideoProcessor" | "CreateVideoDecoderOutputView"
        | "CheckVideoDecoderFormat" | "GetVideoDecoderConfig" | "GetContentProtectionCaps" | "GetVideoProcessorCustomRate"
        | "SubmitDecoderBuffers" | "SubmitDecoderBuffers1" | "NegotiateCryptoSessionKeyExchange" | "StartSessionKeyRefresh"
        | "GetEncryptionBltKey" | "NegotiateAuthenticatedChannelKeyExchange" => 3,
        "CreateCryptoSession" | "CreateVideoProcessorInputView" | "CreateVideoProcessorOutputView" | "CheckCryptoKeyExchange"
        | "GetDecoderBuffer" | "DecoderBeginFrame" | "ConfigureAuthenticatedChannel" | "GetDataForNewHardwareKey"
        | "DecoderEnableDownsampling" => 4,
        "GetCryptoSessionPrivateDataSize" | "RecommendVideoDecoderDownsampleParameters" | "CheckVideoProcessorFormatConversion"
        | "EncryptionBlt" | "QueryAuthenticatedChannel" | "VideoProcessorBlt" => 5,
        "GetVideoDecoderCaps" | "CheckVideoDecoderDownsampling" | "VideoProcessorGetBehaviorHints" => 7,
        "DecryptionBlt" => 8,
        // (processor, ...)
        "VideoProcessorSetOutputColorSpace" | "VideoProcessorGetOutputColorSpace" | "VideoProcessorSetOutputStereoMode"
        | "VideoProcessorGetOutputStereoMode" | "VideoProcessorSetOutputColorSpace1" | "VideoProcessorGetOutputColorSpace1"
        | "VideoProcessorSetOutputShaderUsage" | "VideoProcessorGetOutputShaderUsage" => 2,
        "VideoProcessorSetOutputTargetRect" | "VideoProcessorGetOutputTargetRect" | "VideoProcessorSetOutputBackgroundColor"
        | "VideoProcessorGetOutputBackgroundColor" | "VideoProcessorSetOutputAlphaFillMode" | "VideoProcessorGetOutputAlphaFillMode"
        | "VideoProcessorGetOutputConstriction" | "VideoProcessorSetStreamFrameFormat" | "VideoProcessorGetStreamFrameFormat"
        | "VideoProcessorSetStreamColorSpace" | "VideoProcessorGetStreamColorSpace" | "VideoProcessorSetStreamAutoProcessingMode"
        | "VideoProcessorGetStreamAutoProcessingMode" | "VideoProcessorSetStreamColorSpace1" | "VideoProcessorGetStreamColorSpace1" => 3,
        // (processor, BOOL, SIZE): a 32-bit caller pushes the SIZE's
        // two LONGs.
        "VideoProcessorSetOutputConstriction" => 4,
        "VideoProcessorSetOutputExtension" | "VideoProcessorGetOutputExtension" | "VideoProcessorSetStreamSourceRect"
        | "VideoProcessorGetStreamSourceRect" | "VideoProcessorSetStreamDestRect" | "VideoProcessorGetStreamDestRect"
        | "VideoProcessorSetStreamAlpha" | "VideoProcessorGetStreamAlpha" | "VideoProcessorSetStreamPalette"
        | "VideoProcessorGetStreamPalette" | "VideoProcessorSetStreamRotation" | "VideoProcessorGetStreamRotation"
        | "VideoProcessorSetOutputHDRMetaData" | "VideoProcessorGetOutputHDRMetaData" => 4,
        "VideoProcessorSetStreamOutputRate" | "VideoProcessorGetStreamOutputRate" | "VideoProcessorSetStreamPixelAspectRatio"
        | "VideoProcessorGetStreamPixelAspectRatio" | "VideoProcessorSetStreamLumaKey" | "VideoProcessorGetStreamLumaKey"
        | "VideoProcessorSetStreamFilter" | "VideoProcessorGetStreamFilter" | "VideoProcessorSetStreamExtension"
        | "VideoProcessorGetStreamExtension" | "VideoProcessorSetStreamMirror" | "VideoProcessorGetStreamMirror"
        | "VideoProcessorSetStreamHDRMetaData" | "VideoProcessorGetStreamHDRMetaData" => 5,
        "VideoProcessorSetStreamStereoFormat" | "VideoProcessorGetStreamStereoFormat" => 8,
        _ => return None,
    })
}

/// A shader reflection's methods' arguments after `this`.
fn reflection_arg_count(kind: Kind, method: &str) -> Option<usize> {
    if !vtable_methods(kind).contains(&method) {
        return None;
    }
    Some(match method {
        "QueryInterface" | "GetResourceBindingDesc" | "GetInputParameterDesc" | "GetOutputParameterDesc"
        | "GetPatchConstantParameterDesc" | "GetResourceBindingDescByName" => 2,
        "GetThreadGroupSize" => 3,
        "AddRef" | "Release" | "GetMovInstructionCount" | "GetMovcInstructionCount" | "GetConversionInstructionCount"
        | "GetBitwiseInstructionCount" | "GetGSInputPrimitive" | "IsSampleFrequencyShader" | "GetNumInterfaceSlots"
        | "GetRequiresFlags" | "GetType" | "GetBuffer" | "GetSubType" | "GetBaseClass" | "GetNumInterfaces" => 0,
        _ => 1,
    })
}

/// ID3D11ShaderReflection's IIDs: d3dcompiler_47's and d3dcompiler_43's.
pub const ID3D11SHADERREFLECTION: &str = "8d536ca1-0cca-4956-a837-786963755584";
pub const ID3D11SHADERREFLECTION_43: &str = "0a233719-3960-4578-9d7c-203b8b1d9cc1";

pub const IUNKNOWN: &str = "00000000-0000-0000-c000-000000000046";
pub const IDXGIOBJECT: &str = "aec22fb8-76f3-4639-9be0-28eb43a67a2e";
pub const IDXGIDEVICE: &str = "54ec77fa-1377-44e6-8c32-88fd5f44c84c";
pub const IDXGIDEVICE1: &str = "77db970f-6276-48ba-ba28-070143b4392c";
pub const IDXGIDEVICE2: &str = "05008617-fbfd-4051-a790-144884b4f6a9";
pub const IDXGIDEVICE3: &str = "6007896c-3244-4afd-bf18-a6d3beda5023";
pub const ID3D11DEVICE: &str = "db6f6ddb-ac77-4e88-8253-819df9bbf140";
pub const ID3D11DEVICECHILD: &str = "1841e5c8-16b0-489b-bcc8-44cfb0d5deae";
pub const ID3D11RESOURCE: &str = "dc8e63f3-d12b-4952-b47b-5e45026a862d";
pub const ID3D11VIEW: &str = "839d1216-bb2e-412b-b7f4-a9dbebe08ed1";
pub const ID3D11ASYNCHRONOUS: &str = "4b35d0cd-1e15-4258-9c98-1b1333f6dd3b";
pub const IDXGIFACTORY: &str = "7b7166ec-21c7-44ae-b21a-c9ae321ae369";
pub const IDXGIFACTORY1: &str = "770aae78-f26f-4dba-a829-253c83d1b387";
pub const IDXGIFACTORY2: &str = "50c83a1c-e072-4c48-87b0-3630fa36a6d0";
pub const IDXGIADAPTER: &str = "2411e7e1-12ac-4ccf-bd14-9798e8534dc0";
pub const IDXGIADAPTER1: &str = "29038f61-3839-4626-91fd-086879011a05";
pub const IDXGIADAPTER2: &str = "0aa1ae0a-fa0e-4b84-8644-e05ff8e5acb5";
pub const IDXGIADAPTER3: &str = "645967a4-1392-4310-a798-8053ce3e93fd";
pub const IDXGIADAPTER4: &str = "3c8d99d1-4fbf-4181-a82c-af66bf7bd24e";
pub const IDXGIFACTORY3: &str = "25483823-cd46-4c7d-86ca-47aa95b837bd";
pub const IDXGIFACTORY4: &str = "1bc6ea02-ef36-464f-bf0c-21ca39e5168a";
pub const IDXGIFACTORY5: &str = "7632e1f5-ee65-4dca-87fd-84cd75f8838d";
pub const IDXGIFACTORY6: &str = "c1b6694f-ff09-44a9-b03c-77900a0a1d17";
pub const ID3D10BLOB: &str = "8ba5fb08-5195-40e2-ac58-0d989c3a0102";
pub const ID3D11TEXTURE2D: &str = "6f15aaf2-d208-4e89-9ab4-489535d34f9c";
pub const IDXGIDEVICESUBOBJECT: &str = "3d3e0379-f9de-4d58-bb6c-18d62992f1a6";
pub const IDXGIRESOURCE: &str = "035f3ab4-482e-4e50-b41f-8a7f8bd8960b";
pub const IDXGIRESOURCE1: &str = "30961379-4609-4a41-998e-54fe567ee0c1";
pub const ID3D11DEVICE1: &str = "a04bfb29-08ef-43d6-a49c-a9bdbdcbe686";
pub const IDXGIKEYEDMUTEX: &str = "9d8e1289-d7b3-465f-8126-250e349af85d";
pub const ID3D10MULTITHREAD: &str = "9b7e4e00-342c-4106-a19f-4f2704f689f0";
pub const IDCOMPOSITIONDEVICE: &str = "c37ea93a-e7aa-450d-b16f-9746cb0407f3";
pub const IDCOMPOSITIONDEVICE2: &str = "75f6468d-1b8e-447c-9bc6-75fea80b5b25";
pub const IDCOMPOSITIONDESKTOPDEVICE: &str = "5f4633fe-1e08-4cb8-8c75-ce24333f5602";
pub const IDCOMPOSITIONSURFACE: &str = "bb8a4953-2c99-4f5a-96f5-4819027fa3ac";
pub const IDCOMPOSITIONVIRTUALSURFACE: &str = "ae471c51-5f53-4a24-8d3e-d0c39c30b3f0";
pub const IDCOMPOSITIONSURFACEFACTORY: &str = "e334bc12-3937-4e02-85eb-fcf4eb30d2c8";
pub const IDCOMPOSITIONEFFECT: &str = "ec81b08f-bfcb-4e8d-b193-a915587999e8";
pub const IDCOMPOSITIONTRANSFORM3D: &str = "71185722-246b-41f2-aad1-0443f7f4bfc2";
pub const IDCOMPOSITIONTRANSFORM: &str = "fd55faa7-37e0-4c20-95d2-9be45bc33f55";
pub const IDCOMPOSITIONEFFECTGROUP: &str = "a7929a74-e6b2-4bd6-8b95-4040119ca34d";
pub const IDCOMPOSITIONANIMATION: &str = "cbfd91d9-51b2-45e4-b3de-d19ccfb863c5";
pub const IDXGIFACTORYMEDIA: &str = "41e7d1f2-a591-4f7b-a2e5-fa9c843e1c12";
pub const IDXGIOUTPUT: &str = "ae02eedb-c735-4690-8d52-5a8dc20213aa";
pub const IDXGIOUTPUTS: [&str; 6] = [
    "00cddea8-939b-4b83-a340-a685226666cc",
    "595e39d1-2724-4663-99b1-da969de28364",
    "8a6bb301-7e7e-41f4-a8e0-5b32f7f99b18",
    "dc7dca35-2196-414d-9f53-617884032a60",
    "80a07424-ab52-42eb-833c-0c42fd282d98",
    "068346e8-aaec-4b84-add7-137f513f77a1",
];
pub const IDXGIOUTPUTDUPLICATION: &str = "191cfac3-a341-470d-b26e-a864f428319c";
pub const IDXGISWAPCHAIN3: &str = "94d99bdb-f1f8-4ab0-b236-7da0170edab1";
pub const ID3D11VIDEODEVICE: &str = "10ec4d5b-975a-4689-b9e4-d0aac30fe333";
pub const ID3D11VIDEODEVICE1: &str = "29da1d51-1321-4454-804b-f5fc9f861f0f";
pub const ID3D11VIDEOCONTEXT: &str = "61f21c45-3c0e-4a74-9cea-67100d9ad5e4";
pub const ID3D11VIDEOCONTEXT1: &str = "a7f026da-a5f8-4487-a564-15e34357651e";
pub const ID3D11VIDEOCONTEXT2: &str = "c4e7374c-6243-4d1b-ae87-52b4f740e261";

/// The interfaces an object answers QueryInterface for with itself.
pub fn interfaces(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Factory => &[IDXGIOBJECT, IDXGIFACTORY, IDXGIFACTORY1, IDXGIFACTORY2, IDXGIFACTORY3, IDXGIFACTORY4, IDXGIFACTORY5, IDXGIFACTORY6],
        Kind::Adapter => &[IDXGIOBJECT, IDXGIADAPTER, IDXGIADAPTER1, IDXGIADAPTER2, IDXGIADAPTER3, IDXGIADAPTER4],
        Kind::Output => &[
            IDXGIOBJECT,
            IDXGIOUTPUT,
            IDXGIOUTPUTS[0],
            IDXGIOUTPUTS[1],
            IDXGIOUTPUTS[2],
            IDXGIOUTPUTS[3],
            IDXGIOUTPUTS[4],
            IDXGIOUTPUTS[5],
        ],
        Kind::Duplication => &[IDXGIOBJECT, IDXGIOUTPUTDUPLICATION],
        Kind::Device => &[ID3D11DEVICE, ID3D11DEVICE1],
        Kind::DxgiDevice => &[IDXGIOBJECT, IDXGIDEVICE, IDXGIDEVICE1, IDXGIDEVICE2, IDXGIDEVICE3],
        Kind::Context => &[
            ID3D11DEVICECHILD,
            "c0bfa96c-e089-44fb-8eaf-26f8796190da",
            // ID3D11DeviceContext1 (#1873)
            "bb2c6faa-b5fb-4082-8e6b-388b8cfa90e1",
        ],
        Kind::SwapChain => &[
            IDXGIOBJECT,
            IDXGIDEVICESUBOBJECT,
            "310d36a0-d2e7-4c0a-aa04-6a9d23b8886a", // IDXGISwapChain
            "790a45f7-0d42-4876-983a-0a55cfe6f4aa", // IDXGISwapChain1
            "a8be2ac4-199f-4946-b331-79599fb98de7", // IDXGISwapChain2
            IDXGISWAPCHAIN3,
            "3d585d5a-bd4a-489e-b1f4-3dbcb6452ffb", // IDXGISwapChain4
        ],
        Kind::Buffer => &[ID3D11DEVICECHILD, ID3D11RESOURCE, "48570b85-d1ee-4fcd-a250-eb350722b037"],
        Kind::Texture1D => &[ID3D11DEVICECHILD, ID3D11RESOURCE, "f8fb5c27-c6b3-4f75-a4c8-439af2ef564c"],
        Kind::Texture2D => &[ID3D11DEVICECHILD, ID3D11RESOURCE, ID3D11TEXTURE2D],
        Kind::Texture3D => &[ID3D11DEVICECHILD, ID3D11RESOURCE, "037e866e-f56d-4357-a8af-9dabbe6e250e"],
        Kind::RenderTargetView => &[ID3D11DEVICECHILD, ID3D11VIEW, "dfdba067-0b8d-4865-875b-d7b4516cc164"],
        Kind::DepthStencilView => &[ID3D11DEVICECHILD, ID3D11VIEW, "9fdac92a-1876-48c3-afad-25b94f84a9b6"],
        Kind::ShaderResourceView => &[ID3D11DEVICECHILD, ID3D11VIEW, "b0e06fe0-8192-4e1a-b1ca-36d7414710b2"],
        Kind::UnorderedAccessView => &[ID3D11DEVICECHILD, ID3D11VIEW, "28acf509-7f5c-48f6-8611-f316010a6380"],
        Kind::InputLayout => &[ID3D11DEVICECHILD, "e4819ddc-4cf0-4025-bd26-5de82a3e07b7"],
        Kind::VertexShader => &[ID3D11DEVICECHILD, "3b301d64-d678-4289-8897-22f8928b72f3"],
        Kind::PixelShader => &[ID3D11DEVICECHILD, "ea82e40d-51dc-4f33-93d4-db7c9125ae8c"],
        Kind::GeometryShader => &[ID3D11DEVICECHILD, "38325b96-effb-4022-ba02-2e795b70275c"],
        Kind::HullShader => &[ID3D11DEVICECHILD, "8e5c6061-628a-4c8e-8264-bbe45cb3d5dd"],
        Kind::DomainShader => &[ID3D11DEVICECHILD, "f582c508-0f36-490c-9977-31eece268cfa"],
        Kind::ComputeShader => &[ID3D11DEVICECHILD, "4f5b196e-c2bd-495e-bd01-1fded38e4969"],
        Kind::BlendState => &[ID3D11DEVICECHILD, "75b68faa-347d-4159-8f45-a0640f01cd9a"],
        Kind::DepthStencilState => &[ID3D11DEVICECHILD, "03823efb-8d8f-4e1c-9aa2-f64bb2cbfdf1"],
        Kind::RasterizerState => &[ID3D11DEVICECHILD, "9bb4ab81-ab1a-4d8f-b506-fc04200b6ee7"],
        Kind::SamplerState => &[ID3D11DEVICECHILD, "da6fea51-564c-4487-9810-f0d0f9b4e3a5"],
        Kind::Query => &[ID3D11DEVICECHILD, ID3D11ASYNCHRONOUS, "d6c00747-87b7-425e-b84d-44d108560afd"],
        Kind::ClassLinkage => &[ID3D11DEVICECHILD, "ddf57cba-9543-46e4-a12b-f207a0fe7fed"],
        Kind::ClassInstance => &[ID3D11DEVICECHILD, "a6cd7faa-b0b7-4a2f-9436-8662a65797cb"],
        Kind::Blob => &[ID3D10BLOB],
        Kind::DxgiResource => &[IDXGIOBJECT, IDXGIDEVICESUBOBJECT, IDXGIRESOURCE, IDXGIRESOURCE1],
        Kind::KeyedMutex => &[IDXGIOBJECT, IDXGIDEVICESUBOBJECT, IDXGIKEYEDMUTEX],
        Kind::Multithread => &[ID3D10MULTITHREAD],
        Kind::DcompDevice => &[IDCOMPOSITIONDEVICE2, IDCOMPOSITIONDESKTOPDEVICE],
        Kind::DcompFirstDevice => &[IDCOMPOSITIONDEVICE],
        Kind::DcompTarget => &["eacdd04c-117e-4e17-88f4-d1b12b0e3d89"],
        Kind::DcompVisual => &["4d93059d-097b-4651-9a60-f0f25116e2f3", "e8de1639-4331-4b26-bc5f-6a321d347a85"],
        Kind::DcompClip => &["64ac3703-9d3f-45ec-a109-7cac0e7a13a7", "9842ad7d-d9cf-4908-aed7-48b51da5e7c2"],
        Kind::ShaderReflection => &[ID3D11SHADERREFLECTION, ID3D11SHADERREFLECTION_43],
        Kind::ReflectionBuffer | Kind::ReflectionVariable | Kind::ReflectionType => &[],
        Kind::DcompSurface => &[IDCOMPOSITIONSURFACE],
        Kind::DcompVirtualSurface => &[IDCOMPOSITIONSURFACE, IDCOMPOSITIONVIRTUALSURFACE],
        Kind::DcompSurfaceFactory => &[IDCOMPOSITIONSURFACEFACTORY],
        Kind::DcompSource => &[],
        Kind::FactoryMedia => &[IDXGIFACTORYMEDIA],
        Kind::DcompTranslate => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, IDCOMPOSITIONTRANSFORM, "06791122-c6f0-417d-8323-269e987f5954"],
        Kind::DcompScale => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, IDCOMPOSITIONTRANSFORM, "71fde914-40ef-45ef-bd51-68b037c339f9"],
        Kind::DcompRotate => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, IDCOMPOSITIONTRANSFORM, "641ed83c-ae96-46c5-90dc-32774cc5c6d5"],
        Kind::DcompSkew => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, IDCOMPOSITIONTRANSFORM, "e57aa735-dcdb-4c72-9c61-0591f58889ee"],
        Kind::DcompMatrix => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, IDCOMPOSITIONTRANSFORM, "16cdff07-c503-419c-83f2-0965c7af1fa6"],
        Kind::DcompTransformGroup => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, IDCOMPOSITIONTRANSFORM],
        Kind::DcompTranslate3D => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, "91636d4b-9ba1-4532-aaf7-e3344994d788"],
        Kind::DcompScale3D => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, "2a9e9ead-364b-4b15-a7c4-a1997f78b389"],
        Kind::DcompRotate3D => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, "d8f5b23f-d429-4a91-b55a-d2f45fd75b18"],
        Kind::DcompMatrix3D => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D, "4b3363f0-643b-41b7-b6e0-ccf22d34467c"],
        Kind::DcompTransform3DGroup => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONTRANSFORM3D],
        Kind::DcompEffectGroup => &[IDCOMPOSITIONEFFECT, IDCOMPOSITIONEFFECTGROUP],
        Kind::DcompAnimation => &[IDCOMPOSITIONANIMATION],
        Kind::VideoDevice => &[ID3D11VIDEODEVICE, ID3D11VIDEODEVICE1],
        Kind::VideoContext => &[ID3D11DEVICECHILD, ID3D11VIDEOCONTEXT, ID3D11VIDEOCONTEXT1, ID3D11VIDEOCONTEXT2],
        Kind::VideoProcessorEnumerator => {
            &[ID3D11DEVICECHILD, "31627037-53ab-4200-9061-05faa9ab45f9", "465217f2-5568-43cf-b5b9-f61d54531ca1"]
        }
        Kind::VideoProcessor => &[ID3D11DEVICECHILD, "1d7b0652-185f-41c6-85ce-0c5be3d4ae6c"],
        Kind::VideoProcessorInputView => &[ID3D11DEVICECHILD, ID3D11VIEW, "11ec5a5f-51dc-4945-ab34-6e8c21300ea5"],
        Kind::VideoProcessorOutputView => &[ID3D11DEVICECHILD, ID3D11VIEW, "a048285e-25a9-4527-bd93-d68b68c44254"],
    }
}

pub fn prefix(kind: Kind) -> String {
    format!("D3D_{kind:?}_")
}

/// The exported functions.
pub const EXPORTS: [&str; 6] = [
    "D3D11CreateDevice",
    "D3D11CreateDeviceAndSwapChain",
    "CreateDXGIFactory",
    "CreateDXGIFactory1",
    "CreateDXGIFactory2",
    "DXGIGetDebugInterface1",
];

/// dcomp.dll's functions.
pub const DCOMP_EXPORTS: [&str; 4] =
    ["DCompositionCreateDevice", "DCompositionCreateDevice2", "DCompositionCreateDevice3", "DCompositionCreateSurfaceHandle"];

/// d3dcompiler's functions (`d3dcompiler_47.dll`, and the older names
/// programs try first or after it).
pub const COMPILER_EXPORTS: [&str; 8] =
    ["D3DCompile", "D3DCompile2", "D3DPreprocess", "D3DDisassemble", "D3DCreateBlob", "D3DReflect", "D3DGetBlobPart", "D3DStripShader"];

/// Every method's thunk name (`D3D_<Kind>_<Method>`).
pub fn entry_names() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for kind in KINDS {
        for method in vtable_methods(kind) {
            names.push(format!("{}{method}", prefix(kind)));
        }
    }
    names
}

/// The kind a thunk's name (`D3D_<Kind>_<Method>`) names. Compared as
/// its name is written out, a piece at a time, not formatted into a
/// string: every Direct3D call looks its kind up (twice: for its argument
/// count, then for the call), and a string per kind tried was most of the
/// heap allocations of WebRender's COM calls (#394).
pub fn kind_named(name: &str) -> Option<Kind> {
    KINDS.into_iter().find(|k| named(k, name))
}

/// Whether `value` written with `Debug` is `name`, with no string made.
fn named(value: &dyn core::fmt::Debug, name: &str) -> bool {
    struct Rest<'a>(Option<&'a str>);
    impl core::fmt::Write for Rest<'_> {
        fn write_str(&mut self, piece: &str) -> core::fmt::Result {
            self.0 = self.0.and_then(|rest| rest.strip_prefix(piece));
            if self.0.is_some() { Ok(()) } else { Err(core::fmt::Error) }
        }
    }
    let mut rest = Rest(Some(name));
    core::fmt::write(&mut rest, format_args!("{value:?}")).is_ok() && rest.0 == Some("")
}

/// A GUID as written (`aec22fb8-76f3-...`) in its in-memory layout.
pub fn guid_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    let byte = |i: usize| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&[byte(3), byte(2), byte(1), byte(0)]);
    out[4..6].copy_from_slice(&[byte(5), byte(4)]);
    out[6..8].copy_from_slice(&[byte(7), byte(6)]);
    for (i, slot) in out.iter_mut().enumerate().skip(8) {
        *slot = byte(i);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_is_found_by_its_name_without_the_heap() {
        // #394: every COM call looks its kind up twice; formatting each
        // kind tried made a string apiece.
        for kind in KINDS {
            let name = format!("{kind:?}");
            let (found, allocations) = crate::kernel::sized::TestHeap::counted(|| kind_named(&name));
            assert_eq!(found, Some(kind));
            assert_eq!(allocations, 0, "{name}");
        }
        // A prefix, a longer name, an empty one: none.
        assert_eq!(kind_named("Texture"), None);
        assert_eq!(kind_named("Texture2DX"), None);
        assert_eq!(kind_named(""), None);
    }

    #[test]
    fn vtables_are_as_long_as_the_sdk_says() {
        // Method counts with IUnknown's (mingw-w64's d3d11.h, dxgi1_2.h).
        let total = |k| 3 + methods(k).len();
        // ID3D11Device1's seven after ID3D11Device's.
        assert_eq!(total(Kind::Device), 50);
        // ID3D11DeviceContext1's nineteen after ID3D11DeviceContext's
        // 115 (#1873).
        assert_eq!(total(Kind::Context), 134);
        assert_eq!(total(Kind::Factory), 30);
        assert_eq!(total(Kind::Adapter), 19);
        // IDXGIOutput6 (#391).
        assert_eq!(total(Kind::Output), 29);
        // IDXGIOutputDuplication (#2754).
        assert_eq!(total(Kind::Duplication), 15);
        // IDXGISwapChain4 (#391).
        assert_eq!(total(Kind::SwapChain), 41);
        assert_eq!(total(Kind::DxgiDevice), 18);
        assert_eq!(total(Kind::Texture2D), 11);
        assert_eq!(total(Kind::RenderTargetView), 9);
        assert_eq!(total(Kind::SamplerState), 8);
        assert_eq!(total(Kind::Query), 9);
        assert_eq!(total(Kind::VertexShader), 7);
        assert_eq!(total(Kind::ClassLinkage), 9);
        assert_eq!(total(Kind::ClassInstance), 11);
        assert_eq!(total(Kind::Blob), 5);
        assert_eq!(total(Kind::DxgiResource), 14);
        assert_eq!(total(Kind::KeyedMutex), 10);
        assert_eq!(total(Kind::Multithread), 7);
        // IDCompositionDesktopDevice: IDCompositionDevice2's 24 and 3.
        assert_eq!(total(Kind::DcompDevice), 27);
        // dcomp.h's IDCompositionDevice (#3020).
        assert_eq!(total(Kind::DcompFirstDevice), 27);
        assert_eq!(total(Kind::DcompTarget), 4);
        // IDCompositionVisual's 20 and IDCompositionVisual2's 2.
        assert_eq!(total(Kind::DcompVisual), 22);
        assert_eq!(total(Kind::DcompClip), 27);
        // d3d11shader.h: ID3D11ShaderReflection's 3 and 19; its parts
        // have no IUnknown.
        assert_eq!(vtable_methods(Kind::ShaderReflection).len(), 22);
        assert_eq!(vtable_methods(Kind::ReflectionBuffer).len(), 3);
        assert_eq!(vtable_methods(Kind::ReflectionVariable).len(), 4);
        assert_eq!(vtable_methods(Kind::ReflectionType).len(), 11);
        let at = |k, m: &str| vtable_methods(k).iter().position(|x| *x == m).unwrap();
        assert_eq!(at(Kind::ShaderReflection, "GetConstantBufferByName"), 5);
        assert_eq!(at(Kind::ShaderReflection, "GetResourceBindingDescByName"), 11);
        assert_eq!(at(Kind::ShaderReflection, "GetThreadGroupSize"), 20);
        assert_eq!(at(Kind::ShaderReflection, "GetRequiresFlags"), 21);
        assert_eq!(at(Kind::ReflectionVariable, "GetType"), 1);
        assert_eq!(at(Kind::ReflectionType, "GetMemberTypeName"), 3);
        // IDCompositionSurface's 5; IDCompositionVirtualSurface's 2 more
        // (#235).
        assert_eq!(total(Kind::DcompSurface), 8);
        assert_eq!(total(Kind::DcompVirtualSurface), 10);
        // dcomp.h's IDCompositionSurfaceFactory, dxgi1_3.h's
        // IDXGIFactoryMedia (#379).
        assert_eq!(total(Kind::DcompSurfaceFactory), 5);
        assert_eq!(total(Kind::DcompSource), 3);
        assert_eq!(total(Kind::FactoryMedia), 5);
        // dcomp.h's transforms (#377): a pair per property; a matrix's
        // SetMatrix and SetMatrixElement pair; groups none.
        assert_eq!(total(Kind::DcompTranslate), 7);
        assert_eq!(total(Kind::DcompScale), 11);
        assert_eq!(total(Kind::DcompRotate), 9);
        assert_eq!(total(Kind::DcompSkew), 11);
        assert_eq!(total(Kind::DcompMatrix), 6);
        assert_eq!(total(Kind::DcompTransformGroup), 3);
        assert_eq!(total(Kind::DcompTranslate3D), 9);
        assert_eq!(total(Kind::DcompScale3D), 15);
        assert_eq!(total(Kind::DcompRotate3D), 17);
        assert_eq!(total(Kind::DcompMatrix3D), 6);
        assert_eq!(total(Kind::DcompTransform3DGroup), 3);
        // #378: dcomp.h's IDCompositionEffectGroup, dcompanimation.h's
        // IDCompositionAnimation.
        assert_eq!(total(Kind::DcompEffectGroup), 6);
        assert_eq!(total(Kind::DcompAnimation), 9);
        // #391: d3d11_1.h's ID3D11VideoDevice1, d3d11_4.h's
        // ID3D11VideoContext2, ID3D11VideoProcessorEnumerator1.
        assert_eq!(total(Kind::VideoDevice), 24);
        assert_eq!(total(Kind::VideoContext), 83);
        assert_eq!(total(Kind::VideoProcessorEnumerator), 14);
        assert_eq!(total(Kind::VideoProcessor), 9);
        assert_eq!(total(Kind::VideoProcessorInputView), 9);
        assert_eq!(total(Kind::VideoProcessorOutputView), 9);
        let at = |k, m: &str| vtable_methods(k).iter().position(|x| *x == m).unwrap();
        assert_eq!(at(Kind::VideoContext, "VideoProcessorBlt"), 53);
        assert_eq!(at(Kind::VideoContext, "VideoProcessorSetOutputColorSpace1"), 70);
        assert_eq!(at(Kind::VideoContext, "VideoProcessorSetStreamColorSpace1"), 74);
        assert_eq!(at(Kind::VideoDevice, "CreateVideoProcessorEnumerator"), 10);
        assert_eq!(at(Kind::Output, "CheckOverlaySupport"), 24);
        assert_eq!(at(Kind::SwapChain, "SetColorSpace1"), 38);
    }

    #[test]
    fn methods_sit_where_programs_call_them() {
        let at = |k, m: &str| 3 + methods(k).iter().position(|x| *x == m).unwrap();
        assert_eq!(at(Kind::Device, "CreateBuffer"), 3);
        assert_eq!(at(Kind::Device, "GetImmediateContext"), 40);
        assert_eq!(at(Kind::Context, "Draw"), 13);
        assert_eq!(at(Kind::Context, "OMSetRenderTargets"), 33);
        assert_eq!(at(Kind::Context, "ClearRenderTargetView"), 50);
        assert_eq!(at(Kind::Context, "ClearState"), 110);
        assert_eq!(at(Kind::Context, "CopySubresourceRegion1"), 115);
        assert_eq!(at(Kind::Context, "VSSetConstantBuffers1"), 119);
        assert_eq!(at(Kind::Context, "PSSetConstantBuffers1"), 123);
        assert_eq!(at(Kind::Context, "ClearView"), 132);
        assert_eq!(at(Kind::SwapChain, "Present"), 8);
        assert_eq!(at(Kind::SwapChain, "GetBuffer"), 9);
        assert_eq!(at(Kind::Factory, "CreateSwapChainForHwnd"), 15);
        // dcomp.h's (#206): an overload pair's float or reference one
        // second.
        assert_eq!(at(Kind::DcompDevice, "CreateVisual"), 6);
        assert_eq!(at(Kind::DcompDevice, "CreateRectangleClip"), 22);
        assert_eq!(at(Kind::DcompDevice, "CreateTargetForHwnd"), 24);
        assert_eq!(at(Kind::DcompVisual, "SetOffsetX"), 4);
        assert_eq!(at(Kind::DcompVisual, "SetTransform"), 8);
        assert_eq!(at(Kind::DcompVisual, "SetClip"), 14);
        assert_eq!(at(Kind::DcompVisual, "SetContent"), 15);
        assert_eq!(at(Kind::DcompVisual, "AddVisual"), 16);
        assert_eq!(at(Kind::DcompClip, "SetLeft"), 4);
        assert_eq!(at(Kind::DcompClip, "SetBottomRightRadiusY"), 26);
        assert_eq!(at(Kind::DcompDevice, "CreateSurface"), 8);
        assert_eq!(at(Kind::DcompDevice, "CreateVirtualSurface"), 9);
        assert_eq!(at(Kind::DcompVirtualSurface, "BeginDraw"), 3);
        assert_eq!(at(Kind::DcompVirtualSurface, "EndDraw"), 4);
        assert_eq!(at(Kind::DcompVirtualSurface, "Scroll"), 7);
        assert_eq!(at(Kind::DcompVirtualSurface, "Resize"), 8);
        assert_eq!(at(Kind::DcompVirtualSurface, "Trim"), 9);
        assert_eq!(arg_count(Kind::DcompSurface, "BeginDraw"), Some(4));
        assert_eq!(arg_count(Kind::DcompVirtualSurface, "Trim"), Some(2));
        assert_eq!(at(Kind::DcompDevice, "CreateSurfaceFactory"), 7);
        assert_eq!(at(Kind::DcompDevice, "CreateSurfaceFromHandle"), 25);
        assert_eq!(at(Kind::DcompDevice, "CreateSurfaceFromHwnd"), 26);
        assert_eq!(at(Kind::DcompSurfaceFactory, "CreateVirtualSurface"), 4);
        assert_eq!(arg_count(Kind::DcompSurfaceFactory, "CreateSurface"), Some(5));
        assert_eq!(at(Kind::FactoryMedia, "CreateSwapChainForCompositionSurfaceHandle"), 3);
        assert_eq!(arg_count(Kind::FactoryMedia, "CreateSwapChainForCompositionSurfaceHandle"), Some(5));
        assert_eq!(arg_count(Kind::FactoryMedia, "CreateDecodeSwapChainForCompositionSurfaceHandle"), Some(6));
        // #377: the animation overload first, as for a visual's.
        assert_eq!(at(Kind::DcompTranslate, "SetOffsetXAnimation"), 3);
        assert_eq!(at(Kind::DcompTranslate, "SetOffsetY"), 6);
        assert_eq!(at(Kind::DcompScale, "SetCenterY"), 10);
        assert_eq!(at(Kind::DcompRotate, "SetAngle"), 4);
        assert_eq!(at(Kind::DcompSkew, "SetAngleY"), 6);
        assert_eq!(at(Kind::DcompMatrix, "SetMatrix"), 3);
        assert_eq!(at(Kind::DcompMatrix, "SetMatrixElement"), 5);
        assert_eq!(at(Kind::DcompRotate3D, "SetAxisZ"), 10);
        assert_eq!(at(Kind::DcompRotate3D, "SetCenterZ"), 16);
        assert_eq!(arg_count(Kind::DcompMatrix, "SetMatrixElement"), Some(3));
        assert_eq!(arg_count(Kind::DcompMatrix3D, "SetMatrix"), Some(1));
        assert_eq!(arg_count(Kind::DcompScale, "SetScaleX"), Some(1));
        assert_eq!(arg_count(Kind::DcompDevice, "CreateTransformGroup"), Some(3));
        // #378
        assert_eq!(at(Kind::DcompEffectGroup, "SetOpacity"), 4);
        assert_eq!(at(Kind::DcompEffectGroup, "SetTransform3D"), 5);
        assert_eq!(at(Kind::DcompAnimation, "AddCubic"), 5);
        assert_eq!(at(Kind::DcompAnimation, "End"), 8);
        assert_eq!(at(Kind::DcompVisual, "SetEffect"), 10);
        assert_eq!(at(Kind::DcompVisual, "SetCompositeMode"), 19);
        assert_eq!(at(Kind::DcompVisual, "SetOpacityMode"), 20);
        assert_eq!(at(Kind::DcompDevice, "CreateEffectGroup"), 21);
        assert_eq!(at(Kind::DcompDevice, "CreateAnimation"), 23);
        assert_eq!(arg_count(Kind::DcompAnimation, "AddCubic"), Some(6));
        assert_eq!(arg_count(Kind::DcompAnimation, "AddRepeat"), Some(4));
        assert_eq!(arg_count(Kind::DcompAnimation, "End"), Some(3));
        assert_eq!(arg_count(Kind::DcompAnimation, "SetAbsoluteBeginTime"), Some(2));
        assert_eq!(arg_count(Kind::DcompAnimation, "Reset"), Some(0));
    }

    #[test]
    fn every_method_has_its_32_bit_argument_count() {
        for kind in KINDS {
            for method in vtable_methods(kind) {
                assert!(arg_count(kind, method).is_some(), "{kind:?}.{method}");
            }
        }
        // The stack each call pops (stdcall), `this` not counted.
        assert_eq!(arg_count(Kind::Context, "Draw"), Some(2));
        assert_eq!(arg_count(Kind::Context, "DrawIndexed"), Some(3));
        assert_eq!(arg_count(Kind::Context, "ClearDepthStencilView"), Some(4));
        assert_eq!(arg_count(Kind::Context, "CopySubresourceRegion"), Some(8));
        assert_eq!(arg_count(Kind::Context, "CopySubresourceRegion1"), Some(9));
        assert_eq!(arg_count(Kind::Context, "VSSetConstantBuffers1"), Some(5));
        assert_eq!(arg_count(Kind::Context, "CSGetConstantBuffers1"), Some(5));
        assert_eq!(arg_count(Kind::Context, "ClearView"), Some(4));
        assert_eq!(arg_count(Kind::Context, "PSSetShaderResources"), Some(3));
        assert_eq!(arg_count(Kind::Context, "CSSetUnorderedAccessViews"), Some(4));
        assert_eq!(arg_count(Kind::Context, "GetType"), Some(0));
        assert_eq!(arg_count(Kind::Texture2D, "GetType"), Some(1));
        assert_eq!(arg_count(Kind::SwapChain, "GetDevice"), Some(2));
        assert_eq!(arg_count(Kind::RenderTargetView, "GetDevice"), Some(1));
        assert_eq!(arg_count(Kind::DxgiResource, "GetDevice"), Some(2));
        assert_eq!(arg_count(Kind::KeyedMutex, "GetDevice"), Some(2));
        assert_eq!(arg_count(Kind::KeyedMutex, "AcquireSync"), Some(3));
        assert_eq!(arg_count(Kind::KeyedMutex, "ReleaseSync"), Some(2));
        assert_eq!(arg_count(Kind::Texture2D, "GetEvictionPriority"), Some(0));
        assert_eq!(arg_count(Kind::DxgiResource, "GetEvictionPriority"), Some(1));
        assert_eq!(arg_count(Kind::Device, "CreateInputLayout"), Some(5));
        assert_eq!(arg_count(Kind::Factory, "CreateSwapChainForHwnd"), Some(6));
    }

    #[test]
    fn guids_are_laid_out_as_in_memory() {
        assert_eq!(
            guid_bytes(ID3D11TEXTURE2D),
            [0xf2, 0xaa, 0x15, 0x6f, 0x08, 0xd2, 0x89, 0x4e, 0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c]
        );
    }
}
