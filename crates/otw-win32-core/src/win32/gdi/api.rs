//! The API surface: the argument count of each GDI32 call.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

// ── API surface ────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "AbortDoc"
        | "CloseMetaFile"
        | "CreateCompatibleDC"
        | "CreateFontIndirectA"
        | "CreateHalftonePalette"
        | "CreateMetaFileA"
        | "CreatePalette"
        | "CreatePatternBrush"
        | "CreateRectRgnIndirect"
        | "CreateSolidBrush"
        | "DeleteDC"
        | "DeleteObject"
        | "EndDoc"
        | "EndPage"
        | "GetArcDirection"
        | "GetBkColor"
        | "GetBkMode"
        | "GetMapMode"
        | "GetObjectType"
        | "GetPolyFillMode"
        | "GetROP2"
        | "GetStockObject"
        | "GetStretchBltMode"
        | "GetTextAlign"
        | "GetTextCharset"
        | "GetTextColor"
        | "RealizePalette"
        | "SaveDC"
        | "StartPage"
        | "UnrealizeObject"
        | "CreateBrushIndirect"
        | "CreatePenIndirect" => 1,
        "CreateHatchBrush"
        | "GetClipBox"
        | "GetClipRgn"
        | "GetCurrentPositionEx"
        | "GetDeviceCaps"
        | "GetNearestColor"
        | "GetNearestPaletteIndex"
        | "GetTextMetricsA"
        | "GetViewportExtEx"
        | "GetViewportOrgEx"
        | "GetWindowExtEx"
        | "GetWindowOrgEx"
        | "RectVisible"
        | "ResizePalette"
        | "RestoreDC"
        | "SelectClipRgn"
        | "SelectObject"
        | "SetAbortProc"
        | "SetArcDirection"
        | "SetBkColor"
        | "SetBkMode"
        | "SetColorAdjustment"
        | "SetMapMode"
        | "SetMapperFlags"
        | "SetPolyFillMode"
        | "SetROP2"
        | "SetStretchBltMode"
        | "SetTextAlign"
        | "SetTextCharacterExtra"
        | "SetTextColor"
        | "StartDocA"
        | "GetDCOrgEx"
        | "GetRgnBox"
        | "GetCurrentObject"
        | "CreateDIBPatternBrushPt"
        | "SetDCBrushColor"
        | "SetDCPenColor"
        | "PaintRgn"
        | "InvertRgn"
        | "GetMiterLimit" => 2,
        "GetDCBrushColor" | "GetDCPenColor" => 1,
        "SetMiterLimit" => 3,
        "PolyPolyline" => 4,
        "CreateCompatibleBitmap"
        | "CreatePen"
        | "CreatePolygonRgn"
        | "DPtoLP"
        | "ExtSelectClipRgn"
        | "FillRgn"
        | "GetObjectA"
        | "GetPixel"
        | "GetTextFaceA"
        | "LPtoDP"
        | "LineTo"
        | "OffsetClipRgn"
        | "OffsetRgn"
        | "PolyBezier"
        | "PolyBezierTo"
        | "Polygon"
        | "Polyline"
        | "PolylineTo"
        | "PtVisible"
        | "SelectPalette"
        | "SetTextJustification"
        | "PtInRegion" => 3,
        "RectInRegion" | "SetLayout" => 2,
        "GetLayout" => 1,
        "GdiEntry13" => 0,
        "CombineRgn"
        | "CreateDCA"
        | "CreateICA"
        | "CreateRectRgn"
        | "EnumFontFamiliesA"
        | "EnumMetaFile"
        | "GetCharWidthA"
        | "GetDIBColorTable"
        | "GetPaletteEntries"
        | "GetTextExtentPointA"
        | "GetTextExtentPoint32A"
        | "MoveToEx"
        | "OffsetViewportOrgEx"
        | "OffsetWindowOrgEx"
        | "PlayMetaFileRecord"
        | "PolyDraw"
        | "SetBrushOrgEx"
        | "SetDIBColorTable"
        | "SetPaletteEntries"
        | "SetPixel"
        | "SetPixelV"
        | "SetViewportExtEx"
        | "SetViewportOrgEx"
        | "SetWindowExtEx"
        | "SetWindowOrgEx"
        | "CreateEllipticRgn"
        | "PolyPolygon" => 4,
        "CreateBitmap"
        | "Ellipse"
        | "EnumFontFamiliesExA"
        | "Escape"
        | "ExcludeClipRect"
        | "ExtCreatePen"
        | "ExtFloodFill"
        | "IntersectClipRect"
        | "Rectangle"
        | "SetRectRgn"
        | "TextOutA"
        | "FloodFill" => {
            if name == "FloodFill" {
                4
            } else {
                5
            }
        }
        "CreateDIBSection" | "CreateDIBitmap" | "PatBlt" | "AngleArc" | "ScaleViewportExtEx"
        | "ScaleWindowExtEx" => 6,
        "GetDIBits" | "RoundRect" | "SetDIBits" => 7,
        "ExtTextOutA" | "ExtTextOutW" => 8,
        "ArcTo" | "BitBlt" | "Arc" | "Pie" | "Chord" => 9,
        "StretchBlt" | "GdiTransparentBlt" | "GdiAlphaBlend" => 11,
        "GdiGradientFill" => 6,
        "GetRegionData" | "ExtCreateRegion" | "GetBitmapBits" | "SetBitmapBits" => 3,
        "PlgBlt" => 10,
        "CreateRoundRectRgn" => 6,
        "FrameRgn" => 5,
        "CreateEllipticRgnIndirect" => 1,
        "SetDIBitsToDevice" | "MaskBlt" => 12,
        "StretchDIBits" => 13,
        "CreateFontA" => 14,
        _ => return None,
    })
}
