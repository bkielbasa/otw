//! The measured tables of Windows' widened lines (#1032), from the
//! `caps1032b` rounds of scripts/windows-oracle/caps1032.c (GetPath of
//! WidenPath in sixteenths of a pixel on Windows Server 2025 and 2022,
//! identical): the pen polygons of the narrow widths.

/// The nib of each width up to six pixels: the vertices of the polygon
/// Windows widens with, in sixteenths of a pixel, unpulled, the half
/// from the +x axis round through -y (the rest is their negation). From
/// seven pixels the nib is a flattened ellipse (`nib`).
pub(super) const NIBS: [&[(i16, i16)]; 6] = [
    &[(8, 0), (0, -8)],
    &[(16, 0), (8, -16), (-8, -16)],
    &[(24, -8), (8, -24), (-8, -24), (-24, -8)],
    &[(32, -8), (24, -24), (8, -32), (-8, -32), (-24, -24), (-32, -8)],
    &[(40, -8), (32, -24), (24, -32), (8, -40), (-8, -40), (-24, -32), (-32, -24), (-40, -8)],
    &[(48, -8), (40, -24), (24, -40), (8, -48), (-8, -48), (-24, -40), (-40, -24), (-48, -8)],
];
