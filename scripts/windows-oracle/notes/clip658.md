---
program: clip658.c
issues: [658]
prints: "a metafile picture on the clipboard (#658): a 32 x 24 picture recorded into a metafile DC (its own ..."
kept_as:
  - crates/otw-win32-core/src/win32/testdata/clip658-windows.txt
---

# clip658: `clip658.c`

| Program | Prints | Kept as |
| --- | --- | --- |
| `clip658.c` | a metafile picture on the clipboard (#658): a 32 x 24 picture recorded into a metafile DC (its own MM_ANISOTROPIC window, a PatBlt, a rectangle with no outline, a line, a StretchDIBits) put there as CF_METAFILEPICT with HIMETRIC extents and with none, and drawn into an enhanced metafile with a frame and without one put there as CF_ENHMETAFILE: the formats listed and available, GetClipboardData's METAFILEPICT (mode, extents, handle) and enhanced metafile (frame, records), each played into a 64 x 48 DIB section at other sizes as an OLE container draws it (the pixels), and OleGetClipboard's data object: EnumFormatEtc's media, QueryGetData and GetData for each format in each medium; text and a DIB for the same questions. What it showed: either metafile format makes the other and nothing else (no DIB, bitmap or palette); the METAFILEPICT given comes back as it is, its metafile the same handle; the one made of an enhanced metafile is MM_ANISOTROPIC with the frame's size as its extents and GetWinMetaFileBits' metafile; the enhanced metafile made of a METAFILEPICT has the extents as its frame and the metafile in a GDICOMMENT_WINDOWS_METAFILE; OLE lists a METAFILEPICT as TYMED_MFPICT and an enhanced metafile as TYMED_ENHMF and gives them only in those (DV_E_TYMED else), while QueryGetData looks at the format only (S_OK for any medium, DV_E_CLIPFORMAT for a format not there, where GetData says DV_E_FORMATETC); memory formats are listed as TYMED_HGLOBAL with TYMED_ISTREAM. x86 and x64 the same but the METAFILEPICT's size (16, 24) | `crates/otw-win32-core/src/win32/testdata/clip658-windows.txt` (x64), replayed by `clipboard::picture_tests::a_metafile_picture_on_the_clipboard_is_read_back_as_given_and_draws_at_any_size`, `a_metafile_picture_without_extents_still_draws_where_it_is_asked_to`, `wordpads_paste_reads_the_picture_through_ole_as_a_metafilepict`, `an_enhanced_metafile_on_the_clipboard_is_also_a_metafilepict_of_its_frame`, `query_get_data_asks_only_for_the_format_not_the_medium` and `a_recorded_picture_played_with_no_mapping_draws_at_its_window_size`, and `gdi::tests::a_logical_point_maps_to_the_nearest_pixel` (its pixels also showed that LPtoDP rounds to the nearest pixel, that StretchDIBits' height scales by y, #1035, and where OTW still differs: a 2-pixel pen's start, #1032, and PlayEnhMetaFile at twice the size, #1036) |

Runs 50512136039 and 50512458710 (2026-12-19, Windows Server 2025
10.0.26100, a trimmed copy of this workflow on branch `ci-658`, built
with `cl clip658.c user32.lib gdi32.lib ole32.lib` for x64 and x86):
`clip658.c` (#658); the second added section 6.
