//! The flat API's signatures: a letter a parameter, `p` for an integer,
//! handle or pointer and `f` for a REAL. They give the argument counts
//! (stdcall's bytes on 32-bit) and where each float arrives: on the stack
//! on 32-bit x86, in XMM0-3 by position on x64, in S0-S7 by float ordinal
//! on ARM64.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

pub fn signature(name: &str) -> Option<&'static str> {
    Some(match name {
        // ── Start-up and memory ──
        "GdiplusShutdown" | "GdipAlloc" | "GdipFree" | "GdiplusNotificationHook" | "GdiplusNotificationUnhook"
        // GdiplusStartupOutput's hooks (`api::startup`).
        | "OTW_NotificationHook" | "OTW_NotificationUnhook" => "p",
        "GdiplusStartup" => "ppp",
        // An HPALETTE, not a status.
        "GdipCreateHalftonePalette" => "",

        // ── Images ──
        "GdipDisposeImage" | "GdipImageForceValidation" => "p",
        "GdipLoadImageFromFile" | "GdipLoadImageFromFileICM" | "GdipLoadImageFromStream" | "GdipLoadImageFromStreamICM"
        | "GdipCreateBitmapFromFile" | "GdipCreateBitmapFromFileICM" | "GdipCreateBitmapFromStream"
        | "GdipCreateBitmapFromStreamICM" | "GdipCloneImage" | "GdipGetImageWidth" | "GdipGetImageHeight"
        | "GdipGetImagePixelFormat" | "GdipGetImageRawFormat" | "GdipGetImageType" | "GdipGetImageFlags"
        | "GdipGetImageHorizontalResolution" | "GdipGetImageVerticalResolution" | "GdipGetImagePaletteSize"
        | "GdipSetImagePalette" | "GdipGetPropertyCount" | "GdipImageGetFrameDimensionsCount" | "GdipImageRotateFlip"
        | "GdipBitmapUnlockBits" | "GdipGetImageEncodersSize" | "GdipGetImageDecodersSize" | "GdipGetImageGraphicsContext"
        | "GdipCreateBitmapFromHICON" | "GdipCreateHICONFromBitmap"
        | "GdipCloneImageAttributes" | "GdipResetImageAttributes" => "pp",
        "GdipDisposeImageAttributes" | "GdipCreateImageAttributes" => "p",
        "GdipGetImageDimension" | "GdipGetImageBounds" | "GdipGetImagePalette" | "GdipGetPropertyIdList"
        | "GdipGetPropertySize" | "GdipGetPropertyItemSize" | "GdipImageGetFrameDimensionsList" | "GdipImageGetFrameCount"
        | "GdipImageSelectActiveFrame" | "GdipGetImageEncoders" | "GdipGetImageDecoders" | "GdipCreateBitmapFromHBITMAP"
        | "GdipCreateHBITMAPFromBitmap" | "GdipCreateBitmapFromResource" | "GdipSetImageAttributesNoOp" => "ppp",
        "GdipBitmapSetResolution" => "pff",
        "GdipGetPropertyItem" | "GdipBitmapGetPixel" | "GdipBitmapSetPixel" | "GdipSaveImageToFile" | "GdipSaveImageToStream"
        | "GdipCreateBitmapFromGraphics" | "GdipSetImageAttributesWrapMode" | "GdipSetImageAttributesOutputChannel" => "pppp",
        "GdipBitmapLockBits" | "GdipSetImageAttributesColorKeys" | "GdipSetImageAttributesRemapTable" => "ppppp",
        "GdipCreateBitmapFromScan0" | "GdipGetImageThumbnail" | "GdipSetImageAttributesColorMatrix" => "pppppp",
        "GdipRemovePropertyItem" | "GdipSetPropertyItem" | "GdipSaveAdd" | "GdipCreateMetafileFromFile"
        | "GdipCreateMetafileFromStream" | "GdipGetMetafileHeaderFromMetafile" | "GdipGetMetafileHeaderFromFile"
        | "GdipGetMetafileHeaderFromStream" | "GdipSetMetafileDownLevelRasterizationLimit"
        | "GdipGetMetafileDownLevelRasterizationLimit" => "pp",
        "GdipSaveAddImage" | "GdipGetEncoderParameterListSize" => "ppp",
        "GdipGetAllPropertyItems" | "GdipGetEncoderParameterList" => "pppp",
        "GdipRecordMetafile" | "GdipRecordMetafileI" => "pppppp",
        "GdipRecordMetafileFileName" | "GdipRecordMetafileFileNameI" | "GdipRecordMetafileStream"
        | "GdipRecordMetafileStreamI" => "ppppppp",
        "GdipCloneBitmapArea" => "ffffppp",
        "GdipCloneBitmapAreaI" => "ppppppp",
        "GdipSetImageAttributesGamma" | "GdipSetImageAttributesThreshold" => "pppf",
        "GdipDrawImage" => "ppff",
        "GdipDrawImageI" | "GdipDrawImagePoints" | "GdipDrawImagePointsI" => "pppp",
        "GdipDrawImageRect" => "ppffff",
        "GdipDrawImageRectI" => "pppppp",
        "GdipDrawImagePointRect" => "ppffffffp",
        "GdipDrawImagePointRectI" => "ppppppppp",
        "GdipDrawImageRectRect" => "ppffffffffpppp",
        "GdipDrawImageRectRectI" => "pppppppppppppp",
        "GdipDrawImagePointsRect" => "ppppffffpppp",
        "GdipDrawImagePointsRectI" => "pppppppppppp",

        // ── Graphics ──
        "GdipDeleteGraphics" | "GdipResetWorldTransform" | "GdipResetClip" => "p",
        "GdipCreateFromHDC" | "GdipCreateFromHWND" | "GdipCreateFromHWNDICM" | "GdipGetDC" | "GdipReleaseDC" | "GdipFlush"
        | "GdipGetDpiX" | "GdipGetDpiY" | "GdipGetPageUnit" | "GdipGetPageScale" | "GdipSetPageUnit" | "GdipGraphicsClear"
        | "GdipSetSmoothingMode" | "GdipGetSmoothingMode" | "GdipSetTextRenderingHint" | "GdipGetTextRenderingHint"
        | "GdipSetPixelOffsetMode" | "GdipGetPixelOffsetMode" | "GdipSetCompositingMode" | "GdipGetCompositingMode"
        | "GdipSetCompositingQuality" | "GdipGetCompositingQuality" | "GdipSetInterpolationMode"
        | "GdipGetInterpolationMode" | "GdipSetTextContrast" | "GdipGetTextContrast" | "GdipSetWorldTransform"
        | "GdipGetWorldTransform" | "GdipSaveGraphics" | "GdipRestoreGraphics" | "GdipBeginContainer2" | "GdipEndContainer"
        | "GdipGetClip" | "GdipGetClipBounds" | "GdipGetClipBoundsI" | "GdipGetVisibleClipBounds"
        | "GdipGetVisibleClipBoundsI" | "GdipIsClipEmpty" | "GdipIsVisibleClipEmpty" | "GdipGetNearestColor" => "pp",
        "GdipSetPageScale" => "pf",
        "GdipCreateFromHDC2" | "GdipSetRenderingOrigin" | "GdipGetRenderingOrigin" | "GdipMultiplyWorldTransform"
        | "GdipSetClipRegion" | "GdipSetClipPath" | "GdipSetClipGraphics" | "GdipSetClipHrgn" | "GdipTranslateClipI" => "ppp",
        "GdipTranslateWorldTransform" | "GdipScaleWorldTransform" => "pffp",
        "GdipRotateWorldTransform" => "pfp",
        "GdipTransformPoints" | "GdipTransformPointsI" | "GdipBeginContainer" | "GdipBeginContainerI" => "ppppp",
        "GdipSetClipRect" => "pffffp",
        "GdipSetClipRectI" | "GdipIsVisibleRectI" => "pppppp",
        "GdipTranslateClip" => "pff",
        "GdipIsVisiblePoint" => "pffp",
        "GdipIsVisiblePointI" => "pppp",
        "GdipIsVisibleRect" => "pffffp",

        // ── Drawing ──
        "GdipDrawLine" | "GdipDrawRectangle" | "GdipDrawEllipse" | "GdipFillRectangle" | "GdipFillEllipse" => "ppffff",
        "GdipDrawLineI" | "GdipDrawRectangleI" | "GdipDrawEllipseI" | "GdipFillRectangleI" | "GdipFillEllipseI" => "pppppp",
        "GdipDrawLines" | "GdipDrawLinesI" | "GdipDrawRectangles" | "GdipDrawRectanglesI" | "GdipDrawBeziers"
        | "GdipDrawBeziersI" | "GdipDrawPolygon" | "GdipDrawPolygonI" | "GdipDrawCurve" | "GdipDrawCurveI"
        | "GdipDrawClosedCurve" | "GdipDrawClosedCurveI" | "GdipFillRectangles" | "GdipFillRectanglesI"
        | "GdipFillPolygon2" | "GdipFillPolygon2I" | "GdipFillClosedCurve" | "GdipFillClosedCurveI" => "pppp",
        "GdipDrawArc" | "GdipDrawPie" | "GdipFillPie" => "ppffffff",
        "GdipDrawArcI" | "GdipDrawPieI" | "GdipFillPieI" => "pppppppp",
        "GdipDrawBezier" => "ppffffffff",
        "GdipDrawBezierI" => "pppppppppp",
        "GdipDrawPath" | "GdipFillPath" | "GdipFillRegion" => "ppp",
        "GdipDrawCurve2" | "GdipDrawCurve2I" | "GdipDrawClosedCurve2" | "GdipDrawClosedCurve2I" => "ppppf",
        "GdipDrawCurve3" | "GdipDrawCurve3I" => "ppppppf",
        "GdipFillPolygon" | "GdipFillPolygonI" => "ppppp",
        "GdipFillClosedCurve2" | "GdipFillClosedCurve2I" => "ppppfp",
        "GdipDrawString" => "ppppppp",
        "GdipMeasureString" => "ppppppppp",
        "GdipMeasureCharacterRanges" | "GdipDrawDriverString" | "GdipMeasureDriverString" => "pppppppp",

        // ── Brushes ──
        "GdipDeleteBrush" | "GdipResetLineTransform" | "GdipResetTextureTransform" | "GdipResetPathGradientTransform" => "p",
        "GdipCreateSolidFill" | "GdipGetSolidFillColor" | "GdipSetSolidFillColor" | "GdipCloneBrush" | "GdipGetBrushType"
        | "GdipGetHatchStyle" | "GdipGetHatchForegroundColor" | "GdipGetHatchBackgroundColor" | "GdipGetLineColors"
        | "GdipGetLineRect" | "GdipGetLineRectI" | "GdipGetLineBlendCount" | "GdipGetLinePresetBlendCount"
        | "GdipSetLineWrapMode" | "GdipGetLineWrapMode" | "GdipSetLineGammaCorrection" | "GdipGetLineGammaCorrection"
        | "GdipSetLineTransform" | "GdipGetLineTransform" | "GdipGetTextureImage" | "GdipSetTextureTransform"
        | "GdipGetTextureTransform" | "GdipSetTextureWrapMode" | "GdipGetTextureWrapMode" | "GdipCreatePathGradientFromPath"
        | "GdipSetPathGradientCenterColor" | "GdipGetPathGradientCenterColor" | "GdipGetPathGradientSurroundColorCount"
        | "GdipSetPathGradientCenterPoint" | "GdipSetPathGradientCenterPointI" | "GdipGetPathGradientCenterPoint"
        | "GdipGetPathGradientCenterPointI" | "GdipGetPathGradientRect" | "GdipGetPathGradientRectI"
        | "GdipSetPathGradientWrapMode" | "GdipGetPathGradientWrapMode" | "GdipGetPathGradientPointCount"
        | "GdipSetPathGradientTransform" | "GdipGetPathGradientTransform" | "GdipSetPathGradientGammaCorrection"
        | "GdipGetPathGradientGammaCorrection" => "pp",
        "GdipSetLineColors" | "GdipCreateTexture" | "GdipMultiplyLineTransform" | "GdipMultiplyTextureTransform"
        | "GdipSetPathGradientSurroundColorsWithCount" | "GdipGetPathGradientSurroundColorsWithCount"
        | "GdipMultiplyPathGradientTransform" => "ppp",
        "GdipCreateHatchBrush" | "GdipSetLineBlend" | "GdipGetLineBlend" | "GdipSetLinePresetBlend" | "GdipGetLinePresetBlend"
        | "GdipCreatePathGradient" | "GdipCreatePathGradientI" | "GdipSetPathGradientBlend"
        | "GdipSetPathGradientPresetBlend" => "pppp",
        "GdipCreateLineBrush" | "GdipCreateLineBrushI" | "GdipCreateLineBrushFromRect" | "GdipCreateLineBrushFromRectI" => "pppppp",
        "GdipCreateLineBrushFromRectWithAngle" | "GdipCreateLineBrushFromRectWithAngleI" => "pppfppp",
        "GdipSetLineSigmaBlend" | "GdipSetLineLinearBlend" | "GdipSetPathGradientSigmaBlend"
        | "GdipSetPathGradientLinearBlend" | "GdipSetPathGradientFocusScales" => "pff",
        "GdipGetPathGradientFocusScales" => "ppp",
        "GdipTranslateLineTransform" | "GdipScaleLineTransform" | "GdipTranslateTextureTransform"
        | "GdipScaleTextureTransform" | "GdipTranslatePathGradientTransform" | "GdipScalePathGradientTransform" => "pffp",
        "GdipRotateLineTransform" | "GdipRotateTextureTransform" | "GdipRotatePathGradientTransform" => "pfp",
        "GdipCreateTexture2" | "GdipCreateTextureIA" => "ppffffp",
        "GdipCreateTexture2I" | "GdipCreateTextureIAI" => "ppppppp",

        // ── Pens ──
        "GdipDeletePen" | "GdipResetPenTransform" => "p",
        "GdipCreatePen1" | "GdipCreatePen2" => "pfpp",
        "GdipClonePen" | "GdipGetPenColor" | "GdipSetPenColor" | "GdipGetPenWidth" | "GdipGetPenUnit" | "GdipSetPenUnit"
        | "GdipSetPenStartCap" | "GdipSetPenEndCap" | "GdipSetPenDashCap197819" | "GdipGetPenStartCap" | "GdipGetPenEndCap"
        | "GdipGetPenDashCap197819" | "GdipSetPenLineJoin" | "GdipGetPenLineJoin" | "GdipGetPenMiterLimit"
        | "GdipSetPenDashStyle" | "GdipGetPenDashStyle" | "GdipGetPenDashOffset" | "GdipGetPenDashCount"
        | "GdipSetPenMode" | "GdipGetPenMode" | "GdipSetPenBrushFill" | "GdipGetPenBrushFill" | "GdipGetPenFillType"
        | "GdipSetPenTransform" | "GdipGetPenTransform" | "GdipGetPenCompoundCount" | "GdipSetPenCustomStartCap"
        | "GdipSetPenCustomEndCap" | "GdipGetPenCustomStartCap" | "GdipGetPenCustomEndCap" => "pp",
        "GdipSetPenWidth" | "GdipSetPenMiterLimit" | "GdipSetPenDashOffset" => "pf",
        "GdipSetPenDashArray" | "GdipGetPenDashArray" | "GdipSetPenCompoundArray" | "GdipGetPenCompoundArray" => "ppp",
        "GdipSetPenLineCap197819" => "pppp",
        "GdipMultiplyPenTransform" => "ppp",
        "GdipTranslatePenTransform" | "GdipScalePenTransform" => "pffp",
        "GdipRotatePenTransform" => "pfp",

        // ── Custom line caps ──
        "GdipDeleteCustomLineCap" => "p",
        "GdipCloneCustomLineCap" | "GdipGetCustomLineCapType" | "GdipSetCustomLineCapStrokeJoin"
        | "GdipGetCustomLineCapStrokeJoin" | "GdipSetCustomLineCapBaseCap" | "GdipGetCustomLineCapBaseCap"
        | "GdipGetCustomLineCapBaseInset" | "GdipGetCustomLineCapWidthScale" | "GdipGetAdjustableArrowCapHeight"
        | "GdipGetAdjustableArrowCapWidth" | "GdipGetAdjustableArrowCapMiddleInset" | "GdipSetAdjustableArrowCapFillState"
        | "GdipGetAdjustableArrowCapFillState" => "pp",
        "GdipSetCustomLineCapStrokeCaps" | "GdipGetCustomLineCapStrokeCaps" => "ppp",
        "GdipSetCustomLineCapBaseInset" | "GdipSetCustomLineCapWidthScale" | "GdipSetAdjustableArrowCapHeight"
        | "GdipSetAdjustableArrowCapWidth" | "GdipSetAdjustableArrowCapMiddleInset" => "pf",
        "GdipCreateCustomLineCap" => "pppfp",
        "GdipCreateAdjustableArrowCap" => "ffpp",

        // ── Paths ──
        "GdipDeletePath" | "GdipResetPath" | "GdipStartPathFigure" | "GdipClosePathFigure" | "GdipClosePathFigures"
        | "GdipSetPathMarker" | "GdipClearPathMarkers" | "GdipReversePath" => "p",
        "GdipCreatePath" | "GdipClonePath" | "GdipGetPointCount" | "GdipGetPathFillMode" | "GdipSetPathFillMode"
        | "GdipGetPathData" | "GdipGetPathLastPoint" | "GdipTransformPath" => "pp",
        "GdipCreatePath2" | "GdipCreatePath2I" => "ppppp",
        "GdipGetPathTypes" | "GdipGetPathPoints" | "GdipGetPathPointsI" | "GdipAddPathLine2" | "GdipAddPathLine2I"
        | "GdipAddPathBeziers" | "GdipAddPathBeziersI" | "GdipAddPathCurve" | "GdipAddPathCurveI"
        | "GdipAddPathClosedCurve" | "GdipAddPathClosedCurveI" | "GdipAddPathRectangles" | "GdipAddPathRectanglesI"
        | "GdipAddPathPolygon" | "GdipAddPathPolygonI" | "GdipAddPathPath" => "ppp",
        "GdipAddPathLine" | "GdipAddPathRectangle" | "GdipAddPathEllipse" => "pffff",
        "GdipAddPathLineI" | "GdipAddPathRectangleI" | "GdipAddPathEllipseI" => "ppppp",
        "GdipAddPathArc" | "GdipAddPathPie" => "pffffff",
        "GdipAddPathArcI" | "GdipAddPathPieI" => "ppppppp",
        "GdipAddPathBezier" => "pffffffff",
        "GdipAddPathBezierI" => "ppppppppp",
        "GdipAddPathCurve2" | "GdipAddPathCurve2I" | "GdipAddPathClosedCurve2" | "GdipAddPathClosedCurve2I" => "pppf",
        "GdipAddPathCurve3" | "GdipAddPathCurve3I" => "pppppf",
        "GdipAddPathString" | "GdipAddPathStringI" => "pppppfpp",
        "GdipFlattenPath" | "GdipWindingModeOutline" => "ppf",
        "GdipWidenPath" => "pppf",
        "GdipGetPathWorldBounds" | "GdipGetPathWorldBoundsI" => "pppp",
        "GdipIsVisiblePathPoint" => "pffpp",
        "GdipIsVisiblePathPointI" => "ppppp",
        "GdipIsOutlineVisiblePathPoint" => "pffppp",
        "GdipIsOutlineVisiblePathPointI" => "pppppp",

        // ── Regions ──
        "GdipCreateRegion" | "GdipDeleteRegion" | "GdipSetInfinite" | "GdipSetEmpty" => "p",
        "GdipCreateRegionRect" | "GdipCreateRegionRectI" | "GdipCreateRegionPath" | "GdipCreateRegionHrgn"
        | "GdipCloneRegion" | "GdipTransformRegion" => "pp",
        "GdipCombineRegionRect" | "GdipCombineRegionRectI" | "GdipCombineRegionPath" | "GdipCombineRegionRegion"
        | "GdipTranslateRegionI" | "GdipGetRegionBounds" | "GdipGetRegionBoundsI" | "GdipGetRegionHRgn"
        | "GdipIsEmptyRegion" | "GdipIsInfiniteRegion" | "GdipGetRegionScansCount" => "ppp",
        "GdipTranslateRegion" => "pff",
        "GdipIsEqualRegion" | "GdipGetRegionScans" | "GdipGetRegionScansI" => "pppp",
        "GdipIsVisibleRegionPoint" => "pffpp",
        "GdipIsVisibleRegionPointI" => "ppppp",
        "GdipIsVisibleRegionRect" => "pffffpp",
        "GdipIsVisibleRegionRectI" => "ppppppp",

        // ── Matrices ──
        "GdipCreateMatrix" | "GdipDeleteMatrix" | "GdipInvertMatrix" => "p",
        "GdipCloneMatrix" | "GdipGetMatrixElements" | "GdipIsMatrixIdentity" | "GdipIsMatrixInvertible" => "pp",
        "GdipCreateMatrix2" => "ffffffp",
        "GdipCreateMatrix3" | "GdipCreateMatrix3I" | "GdipMultiplyMatrix" | "GdipTransformMatrixPoints"
        | "GdipTransformMatrixPointsI" | "GdipVectorTransformMatrixPoints" | "GdipVectorTransformMatrixPointsI"
        | "GdipIsMatrixEqual" => "ppp",
        "GdipSetMatrixElements" => "pffffff",
        "GdipTranslateMatrix" | "GdipScaleMatrix" | "GdipShearMatrix" => "pffp",
        "GdipRotateMatrix" => "pfp",

        // ── Fonts ──
        "GdipNewInstalledFontCollection" | "GdipGetGenericFontFamilySansSerif" | "GdipGetGenericFontFamilySerif"
        | "GdipGetGenericFontFamilyMonospace" | "GdipDeleteFont" | "GdipDeleteFontFamily" | "GdipNewPrivateFontCollection"
        | "GdipDeletePrivateFontCollection" => "p",
        "GdipCloneFont" | "GdipCloneFontFamily" | "GdipGetFontSize" | "GdipGetFontStyle" | "GdipGetFontUnit" | "GdipGetFamily"
        | "GdipDeleteFontCollection" | "GdipGetFontCollectionFamilyCount" | "GdipCreateFontFromDC"
        | "GdipPrivateAddFontFile" => "pp",
        "GdipCreateFontFromLogfontW" | "GdipCreateFontFromLogfontA" | "GdipGetLogFontW" | "GdipGetLogFontA"
        | "GdipGetFamilyName" | "GdipGetEmHeight" | "GdipGetCellAscent" | "GdipGetCellDescent" | "GdipGetLineSpacing"
        | "GdipIsStyleAvailable" | "GdipGetFontHeight" | "GdipCreateFontFamilyFromName" | "GdipPrivateAddMemoryFont" => "ppp",
        "GdipGetFontHeightGivenDPI" => "pfp",
        "GdipGetFontCollectionFamilyList" => "pppp",
        "GdipCreateFont" => "pfppp",

        // ── String formats ──
        "GdipStringFormatGetGenericDefault" | "GdipStringFormatGetGenericTypographic" | "GdipDeleteStringFormat" => "p",
        "GdipCloneStringFormat" | "GdipSetStringFormatFlags" | "GdipGetStringFormatFlags" | "GdipSetStringFormatAlign"
        | "GdipGetStringFormatAlign" | "GdipSetStringFormatLineAlign" | "GdipGetStringFormatLineAlign"
        | "GdipSetStringFormatTrimming" | "GdipGetStringFormatTrimming" | "GdipSetStringFormatHotkeyPrefix"
        | "GdipGetStringFormatHotkeyPrefix" | "GdipGetStringFormatTabStopCount"
        | "GdipGetStringFormatMeasurableCharacterRangeCount" => "pp",
        "GdipCreateStringFormat" | "GdipSetStringFormatDigitSubstitution" | "GdipGetStringFormatDigitSubstitution"
        | "GdipSetStringFormatMeasurableCharacterRanges" => "ppp",
        "GdipSetStringFormatTabStops" => "pfpp",
        "GdipGetStringFormatTabStops" => "pppp",

        // ── Named, not done: each answers NotImplemented ──
        // (A program that binds the whole flat API by name before its
        // first drawing gives GDI+ up when one name is missing: wxWidgets'
        // wxGraphicsContext resolves 603 names, and PrusaSlicer 2.9.8 then
        // reads through the context it did not get, #2962.)
        "GdipDeletePathIter" | "GdipPathIterRewind" | "GdipResetPageTransform" | "GdipDeleteCachedBitmap" => "p",
        "GdipCreatePathIter" | "GdipPathIterGetCount" | "GdipPathIterGetSubpathCount" | "GdipPathIterIsValid"
        | "GdipPathIterHasCurve" | "GdipGetRegionDataSize" | "GdipGetPathGradientPath" | "GdipSetPathGradientPath"
        | "GdipGetPathGradientBlendCount" | "GdipGetPathGradientPresetBlendCount"
        | "GdipCreateBitmapFromDirectDrawSurface" | "GdipSetImageAttributesToIdentity" | "GdipGetMetafileHeaderFromEmf"
        | "GdipGetHemfFromMetafile" | "GdipSetImageAttributesCachedBackground" | "GdipTestControl"
        | "GdipSetImageAttributesICMMode" => "pp",
        "GdipPathIterNextMarkerPath" | "GdipCreateRegionRgnData" | "GdipCreateBitmapFromGdiDib"
        | "GdipGetImageAttributesAdjustedPalette" | "GdipCreateStreamOnFile" | "GdipCreateMetafileFromEmf"
        | "GdipCreateMetafileFromWmfFile" | "GdipComment" | "GdipCreateCachedBitmap" | "GdipFontCollectionEnumerable" => "ppp",
        "GdipPathIterNextSubpathPath" | "GdipPathIterNextMarker" | "GdipGetRegionData" | "GdipGetPathGradientBlend"
        | "GdipGetPathGradientPresetBlend" | "GdipSetImageAttributesOutputChannelColorProfile"
        | "GdipCreateMetafileFromWmf" | "GdipDrawCachedBitmap" => "pppp",
        "GdipPathIterNextSubpath" | "GdipPathIterNextPathType" | "GdipPathIterEnumerate" | "GdipPlayMetafileRecord"
        | "GdipFontCollectionEnumerate" => "ppppp",
        "GdipPathIterCopyData" | "GdipEnumerateMetafileDestPoint" | "GdipEnumerateMetafileDestPointI"
        | "GdipEnumerateMetafileDestRect" | "GdipEnumerateMetafileDestRectI" => "pppppp",
        "GdipEnumerateMetafileDestPoints" | "GdipEnumerateMetafileDestPointsI" => "ppppppp",
        "GdipEnumerateMetafileSrcRectDestPoint" | "GdipEnumerateMetafileSrcRectDestPointI"
        | "GdipEnumerateMetafileSrcRectDestRect" | "GdipEnumerateMetafileSrcRectDestRectI" => "pppppppp",
        "GdipEnumerateMetafileSrcRectDestPoints" | "GdipEnumerateMetafileSrcRectDestPointsI" => "ppppppppp",
        "GdipWarpPath" => "ppppffffpf",
        _ => return None,
    })
}

/// The registers or stack slots each parameter arrives in, as indexes
/// into the integer arguments (a float in a register is `None`'s place:
/// its index among the float registers).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slot {
    Int(usize),
    FloatReg(usize),
    Stack(usize),
}

/// Where the parameters of `sig` are for an ABI: x86 (all on the stack,
/// in order), x64 (by position: XMM0-3 for the first four floats) or
/// ARM64 (X0-X7 and S0-S7 by their own ordinals, then the stack).
pub fn slots(sig: &str, x86: bool, arm64: bool) -> Vec<Slot> {
    let mut out = Vec::with_capacity(sig.len());
    if x86 {
        return (0..sig.len()).map(Slot::Int).collect();
    }
    if !arm64 {
        for (i, c) in sig.bytes().enumerate() {
            out.push(if c == b'f' && i < 4 { Slot::FloatReg(i) } else { Slot::Int(i) });
        }
        return out;
    }
    let (mut ints, mut floats, mut stack) = (0, 0, 0);
    for c in sig.bytes() {
        if c == b'f' && floats < 8 {
            out.push(Slot::FloatReg(floats));
            floats += 1;
        } else if c != b'f' && ints < 8 {
            out.push(Slot::Int(ints));
            ints += 1;
        } else {
            out.push(Slot::Stack(stack));
            stack += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_arrive_where_each_abi_puts_them() {
        let sig = signature("GdipCreatePen1").unwrap();
        assert_eq!(slots(sig, true, false), [Slot::Int(0), Slot::Int(1), Slot::Int(2), Slot::Int(3)]);
        assert_eq!(slots(sig, false, false), [Slot::Int(0), Slot::FloatReg(1), Slot::Int(2), Slot::Int(3)]);
        assert_eq!(slots(sig, false, true), [Slot::Int(0), Slot::FloatReg(0), Slot::Int(1), Slot::Int(2)]);
        // Past the fourth parameter x64 floats are on the stack.
        let sig = signature("GdipDrawLine").unwrap();
        assert_eq!(slots(sig, false, false)[4], Slot::Int(4));
        assert_eq!(slots(sig, false, true)[4], Slot::FloatReg(2));
        // ARM64: nine floats spill one onto the stack after X registers.
        assert_eq!(slots("pffffffffff", false, true)[9], Slot::Stack(0));
    }

    #[test]
    fn every_signature_is_ints_and_floats() {
        for name in ["GdipDrawImageRectRect", "GdipAddPathString", "GdipCreateMatrix2", "GdipMeasureString"] {
            let sig = signature(name).unwrap();
            assert!(sig.bytes().all(|c| c == b'p' || c == b'f'), "{name}");
        }
        assert_eq!(signature("GdipDrawImageRectRect").unwrap().len(), 14);
        assert!(signature("GdipNoSuchThing").is_none());
        // (Names a program binds without calling them, #2962.)
        assert_eq!(signature("GdipWindingModeOutline"), Some("ppf"));
        assert_eq!(signature("GdipWarpPath").map(str::len), Some(10));
        assert_eq!(signature("GdipPathIterNextSubpath").map(str::len), Some(5));
        assert_eq!(signature("GdipEnumerateMetafileSrcRectDestPointsI").map(str::len), Some(9));
    }
}
