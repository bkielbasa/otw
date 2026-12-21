//! Segoe UI's cell at each size, for the font standing in for it (#1083).
//!
//! Selawik has Segoe UI's design metrics (an em of 2048 with 2210 above
//! the baseline and 514 below) but none of its device metrics: Segoe UI's
//! VDMX table gives each em from 7 to 255 pixels an ascent and a descent
//! of its own, often a pixel off the design ones scaled (at 12 pixels per
//! em 12 and 3, a cell of 15, where Selawik on Windows has 13 and 3: 16),
//! and a cell height asked for selects an em through that table. A list
//! view's rows, a toolbar's label lines and every other measure taken from
//! the cell follow it, so OTW's Selawik takes Segoe UI's cells where a
//! program asked for Segoe UI.
//!
//! The values are GetTextMetrics' tmAscent and tmDescent of Segoe UI at
//! lfHeight -7..-255 on Windows Server 2025 (the same on Server 2022, and
//! the same for the family's bold, italic, Light, Semilight and Semibold
//! faces): scripts/windows-oracle/segoe1083.c, kept whole in
//! `testdata/segoe1083-windows.txt` and replayed by `segoe_tests.rs`.
//! Below 7 and above 255 pixels per em Windows scales the design metrics
//! as it does for a font without the table.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::fonts::Face;

/// The em of `CELLS`' first entry.
const FIRST_EM: i32 = 7;

/// Segoe UI's (ascent, descent) in pixels at each em from `FIRST_EM` up.
const CELLS: [(u16, u8); 249] = [
    (8, 2), (9, 2), (10, 2), (10, 2), (11, 2), (12, 3), (14, 3), (15, 4), (16, 4), (17, 4), (18, 5), (20, 5),
    (20, 5), (23, 5), (24, 6), (24, 6), (25, 6), (26, 6), (28, 7), (29, 7), (30, 7), (31, 7), (32, 8), (33, 8),
    (34, 8), (36, 9), (36, 9), (37, 9), (38, 9), (39, 9), (40, 10), (41, 10), (42, 10), (43, 11), (44, 11), (46, 11),
    (47, 12), (48, 12), (49, 12), (50, 12), (50, 12), (52, 13), (53, 13), (54, 13), (55, 13), (56, 14), (57, 14), (58, 14),
    (60, 14), (60, 14), (61, 15), (62, 15), (63, 15), (65, 16), (66, 16), (68, 16), (69, 16), (69, 17), (70, 17), (71, 17),
    (72, 17), (73, 18), (74, 18), (75, 18), (76, 18), (77, 19), (79, 19), (80, 19), (81, 19), (81, 20), (82, 20), (84, 20),
    (85, 20), (86, 20), (87, 21), (88, 21), (89, 21), (90, 22), (91, 22), (92, 22), (94, 22), (94, 22), (95, 23), (97, 23),
    (97, 23), (99, 24), (100, 24), (101, 24), (102, 25), (103, 25), (105, 25), (105, 25), (106, 25), (107, 26), (109, 26), (110, 26),
    (111, 26), (112, 27), (113, 27), (114, 27), (115, 27), (117, 28), (118, 28), (118, 28), (119, 28), (121, 28), (121, 29), (123, 29),
    (123, 29), (124, 29), (125, 30), (126, 30), (128, 30), (128, 31), (130, 31), (130, 31), (132, 31), (133, 31), (134, 32), (135, 32),
    (136, 32), (137, 33), (138, 33), (140, 33), (141, 33), (142, 34), (142, 33), (143, 34), (144, 34), (146, 34), (147, 35), (148, 35),
    (149, 35), (150, 36), (151, 36), (153, 36), (154, 36), (154, 37), (155, 37), (156, 37), (158, 37), (159, 38), (160, 38), (161, 38),
    (162, 38), (163, 39), (164, 39), (165, 39), (166, 39), (167, 40), (168, 40), (169, 40), (171, 40), (171, 41), (173, 41), (174, 41),
    (175, 41), (177, 42), (177, 42), (178, 42), (179, 42), (179, 43), (182, 43), (183, 43), (184, 43), (184, 44), (185, 44), (186, 44),
    (187, 45), (190, 45), (190, 45), (191, 45), (192, 45), (193, 46), (194, 46), (195, 46), (197, 46), (197, 47), (198, 47), (200, 47),
    (201, 47), (202, 48), (203, 48), (203, 48), (205, 48), (205, 49), (207, 49), (208, 49), (208, 49), (209, 50), (211, 50), (212, 50),
    (213, 50), (214, 51), (215, 51), (216, 51), (217, 51), (218, 52), (220, 52), (220, 52), (221, 52), (222, 53), (224, 53), (225, 53),
    (226, 53), (227, 54), (228, 54), (229, 54), (230, 54), (231, 55), (232, 55), (234, 55), (235, 55), (235, 56), (237, 56), (238, 56),
    (238, 56), (240, 57), (241, 57), (243, 58), (243, 58), (244, 58), (245, 58), (246, 58), (248, 58), (248, 59), (250, 59), (251, 59),
    (251, 59), (253, 60), (253, 60), (255, 60), (257, 60), (257, 61), (259, 61), (259, 61), (260, 61), (261, 62), (263, 62), (264, 62),
    (265, 62), (266, 63), (267, 63), (268, 63), (269, 63), (271, 64), (272, 64), (272, 64), (275, 64),
];

/// Whether a font asked for as `name` and realized as `face` is OTW's
/// stand-in for one of the Segoe UI text faces, which then has Segoe UI's
/// cells (not another font a host has in Selawik's place, whose design is
/// not Segoe UI's; and not Selawik asked for by its own name, which has
/// its own cell on Windows too).
pub fn stands_in(name: &str, face: &Face) -> bool {
    const NAMES: [&str; 5] = ["Segoe UI", "Segoe UI Light", "Segoe UI Semilight", "Segoe UI Semibold", "Segoe UI Black"];
    face.family == "Selawik" && NAMES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// Segoe UI's records as a VDMX table has them: (em, yMax, yMin).
pub fn records() -> impl Iterator<Item = (i32, i32, i32)> {
    CELLS.iter().enumerate().map(|(i, &(ascent, descent))| (FIRST_EM + i as i32, ascent as i32, -(descent as i32)))
}
