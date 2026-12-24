//! The set's pictures of files and places, and a dialog's icons (#1822):
//! in colour, as the folder and the sheet of [`super::set`] are, a light
//! part kept apart from a light surface by an edge. Drawn for OTW, not
//! traced from anyone's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::set::{circle, clipped, fill, folder, line, rect, sheet, AMBER, AMBER_BACK, BLUE, BLUE_DARK, BLUE_LIGHT, EDGE, NIGHT, PAPER, PAPER_EDGE, RADIUS, SLATE, SLATE_DARK, SLATE_LIGHT, SMALL};
use super::{Art, Layer, Shape};

/// A dialog's red.
const RED: u32 = 0xE0453A;
/// A photograph's green hill.
const GREEN: u32 = 0x3FA45B;

/// The shapes of `art`, bottom first; `None` for what is not one of these.
pub(super) fn layers(art: Art) -> Option<Vec<Layer>> {
    Some(match art {
        Art::Drive => vec![
            fill(rect(3.0, 9.0, 29.0, 24.0, RADIUS), SLATE),
            fill(rect(3.0 + EDGE, 9.0 + EDGE, 29.0 - EDGE, 17.0, RADIUS - EDGE), SLATE_LIGHT),
            fill(rect(3.0 + EDGE, 18.0, 29.0 - EDGE, 24.0 - EDGE, SMALL), SLATE_DARK),
            fill(circle(24.0, 21.0, 1.6), BLUE_LIGHT),
            fill(Shape::Line { x0: 7.5, y0: 21.0, x1: 15.0, y1: 21.0, w: 1.5 }, SLATE),
        ],
        Art::FolderOpen => vec![
            fill(rect(2.0, 5.0, 14.0, 12.0, RADIUS), AMBER_BACK),
            fill(rect(2.0, 7.0, 28.0, 27.0, RADIUS), AMBER_BACK),
            fill(rect(6.0, 9.5, 25.0, 22.0, SMALL), PAPER),
            fill(Shape::Poly(vec![(2.0, 27.0), (6.5, 14.0), (30.0, 14.0), (25.5, 27.0)]), AMBER),
        ],
        Art::File => {
            // Its edge and fold darker than a sheet's (nothing on it shows
            // it apart from a light surface).
            let mut out = sheet();
            for i in [0, 2] {
                out[i].paint = super::Paint::Fill(SLATE);
            }
            out
        }
        Art::Picture => {
            let frame = rect(3.0, 5.0, 29.0, 27.0, RADIUS);
            let photo = rect(3.0 + EDGE, 5.0 + EDGE, 29.0 - EDGE, 27.0 - EDGE, RADIUS - EDGE);
            vec![
                fill(frame, PAPER_EDGE),
                fill(photo.clone(), BLUE_LIGHT),
                fill(circle(22.0, 11.5, 3.0), AMBER),
                clipped(fill(Shape::Poly(vec![(3.0, 27.0), (3.0, 21.0), (11.5, 13.0), (21.0, 22.5), (29.0, 27.0)]), BLUE_DARK), photo.clone()),
                clipped(fill(Shape::Poly(vec![(10.0, 27.0), (20.0, 18.0), (29.0, 23.0), (29.0, 27.0)]), GREEN), photo),
            ]
        }
        Art::Archive => {
            let mut out = folder(11.0);
            out.push(fill(rect(13.5, 11.0, 18.5, 27.0, 0.0), SLATE_DARK));
            for (i, y) in [12.5f32, 15.5, 18.5].iter().enumerate() {
                let x = if i % 2 == 0 { 14.5 } else { 16.0 };
                out.push(fill(rect(x, *y, x + 1.5, y + 1.5, 0.3), PAPER));
            }
            out.push(fill(rect(14.0, 21.0, 18.0, 25.5, 1.0), SLATE_LIGHT));
            out
        }
        Art::RecycleBin => {
            let body = Shape::Poly(vec![(7.5, 10.0), (24.5, 10.0), (22.5, 29.0), (9.5, 29.0)]);
            vec![
                fill(rect(12.5, 3.0, 19.5, 8.0, SMALL), SLATE_DARK),
                fill(body, SLATE),
                fill(rect(5.0, 6.5, 27.0, 10.5, SMALL), SLATE_DARK),
                fill(Shape::Line { x0: 12.5, y0: 14.5, x1: 13.0, y1: 25.0, w: 2.0 }, SLATE_LIGHT),
                fill(Shape::Line { x0: 16.0, y0: 14.5, x1: 16.0, y1: 25.0, w: 2.0 }, SLATE_LIGHT),
                fill(Shape::Line { x0: 19.5, y0: 14.5, x1: 19.0, y1: 25.0, w: 2.0 }, SLATE_LIGHT),
            ]
        }
        Art::Shortcut => vec![
            fill(rect(2.0, 2.0, 30.0, 30.0, 6.0), PAPER_EDGE),
            fill(rect(2.0 + EDGE * 1.5, 2.0 + EDGE * 1.5, 30.0 - EDGE * 1.5, 30.0 - EDGE * 1.5, 5.0), PAPER),
            fill(Shape::Line { x0: 10.0, y0: 24.0, x1: 10.0, y1: 19.0, w: 4.0 }, BLUE_DARK),
            fill(Shape::Line { x0: 10.0, y0: 19.0, x1: 15.0, y1: 14.0, w: 4.0 }, BLUE_DARK),
            fill(Shape::Line { x0: 15.0, y0: 14.0, x1: 18.0, y1: 14.0, w: 4.0 }, BLUE_DARK),
            fill(Shape::Poly(vec![(17.0, 7.0), (25.0, 14.0), (17.0, 21.0)]), BLUE_DARK),
        ],
        Art::Info => vec![
            fill(circle(16.0, 16.0, 14.0), BLUE),
            fill(circle(16.0, 9.5, 2.25), PAPER),
            fill(Shape::Line { x0: 16.0, y0: 14.5, x1: 16.0, y1: 23.5, w: 3.25 }, PAPER),
        ],
        Art::Warning => vec![
            fill(Shape::Poly(vec![(16.0, 3.0), (30.0, 28.0), (2.0, 28.0)]), AMBER),
            fill(Shape::Line { x0: 16.0, y0: 11.5, x1: 16.0, y1: 19.0, w: 3.0 }, NIGHT),
            fill(circle(16.0, 23.5, 1.9), NIGHT),
        ],
        Art::Error => vec![
            fill(circle(16.0, 16.0, 14.0), RED),
            fill(line(11.0, 11.0, 21.0, 21.0), PAPER),
            fill(line(21.0, 11.0, 11.0, 21.0), PAPER),
        ],
        Art::Shield => {
            let shield = Shape::Poly(vec![(16.0, 2.5), (27.5, 6.5), (27.5, 15.0), (25.5, 21.0), (21.0, 26.0), (16.0, 29.5), (11.0, 26.0), (6.5, 21.0), (4.5, 15.0), (4.5, 6.5)]);
            vec![
                fill(shield.clone(), BLUE),
                clipped(fill(shield, BLUE_DARK), rect(16.0, 0.0, 32.0, 32.0, 0.0)),
                fill(Shape::Line { x0: 11.0, y0: 15.5, x1: 14.5, y1: 19.0, w: 2.75 }, PAPER),
                fill(Shape::Line { x0: 14.5, y0: 19.0, x1: 21.0, y1: 12.0, w: 2.75 }, PAPER),
            ]
        }
        _ => return None,
    })
}
