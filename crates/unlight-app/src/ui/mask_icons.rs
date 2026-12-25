//! Painted icons for the Masks panel: one for each kind of mask and for the row actions.
//! They live apart from the shared set so that panel's look can change on its own.

use crate::state::local::MaskKind;
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskIcon {
    Kind(MaskKind),
    /// A selection made by a model, which doesn't record which kind it was.
    Selection,
    Eye,
    EyeOff,
    More,
    Invert,
    Duplicate,
    Up,
    Down,
    Plus,
    Minus,
    Trash,
}

const WEIGHT: f32 = 1.25;

fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    (0..=14)
        .map(|step| {
            let angle = from + (to - from) * step as f32 / 14.0;
            center + radius * vec2(angle.cos(), angle.sin())
        })
        .collect()
}

/// The icon for what a shape selects.
pub fn for_shape(shape: &unlight_recipe::MaskShape) -> MaskIcon {
    match shape {
        unlight_recipe::MaskShape::Raster { .. } => MaskIcon::Selection,
        other => MaskIcon::Kind(MaskKind::of(other)),
    }
}

pub fn paint(painter: &Painter, rect: Rect, icon: MaskIcon, color: Color32) {
    let stroke = Stroke::new(WEIGHT, color);
    let faint = color.gamma_multiply(0.4);
    let c = rect.center();
    let at = |x: f32, y: f32| c + vec2(x, y);
    match icon {
        MaskIcon::Kind(MaskKind::Subject) => {
            painter.circle_stroke(at(0.0, -3.0), 2.75, stroke);
            painter.line(arc(at(0.0, 8.0), 6.5, PI * 1.12, PI * 1.88), stroke);
        }
        MaskIcon::Kind(MaskKind::Sky) => {
            let mut cloud = arc(at(-3.0, 1.0), 3.0, PI * 0.5, PI * 1.5);
            cloud.extend(arc(at(0.5, -1.5), 4.0, PI, TAU));
            cloud.extend(arc(at(4.0, 1.5), 2.5, -PI * 0.5, PI * 0.5));
            cloud.push(at(-3.0, 4.0));
            painter.add(Shape::closed_line(cloud, stroke));
        }
        MaskIcon::Kind(MaskKind::Background) => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(14.0, 11.0)), 2.0, stroke, StrokeKind::Middle);
            painter.circle_filled(at(0.0, -1.5), 2.5, faint);
            painter.line(arc(at(0.0, 7.0), 4.5, PI * 1.15, PI * 1.85), Stroke::new(WEIGHT, faint));
        }
        MaskIcon::Kind(MaskKind::Brush) => {
            painter.line_segment([at(6.0, -6.0), at(-1.0, 1.0)], Stroke::new(2.5, color));
            painter.circle_filled(at(-3.5, 3.5), 2.5, color);
        }
        MaskIcon::Kind(MaskKind::Linear) => {
            let frame = Rect::from_center_size(c, vec2(14.0, 12.0));
            painter.rect_stroke(frame, 2.0, Stroke::new(WEIGHT, faint), StrokeKind::Middle);
            for (row, strength) in [(-3.5, 1.0), (-0.5, 0.65), (2.5, 0.35)] {
                painter.line_segment(
                    [at(-4.5, row), at(4.5, row)],
                    Stroke::new(1.5, color.gamma_multiply(strength)),
                );
            }
            painter.line_segment([at(-4.5, 5.0), at(4.5, 5.0)], Stroke::new(1.5, color.gamma_multiply(0.15)));
        }
        MaskIcon::Kind(MaskKind::Radial) => {
            painter.circle_stroke(c, 6.5, Stroke::new(WEIGHT, faint));
            painter.circle_stroke(c, 3.5, Stroke::new(WEIGHT, color.gamma_multiply(0.7)));
            painter.circle_filled(c, 1.5, color);
        }
        MaskIcon::Kind(MaskKind::Luminance) => {
            painter.rect_stroke(Rect::from_center_size(c, vec2(14.0, 12.0)), 2.0, Stroke::new(WEIGHT, faint), StrokeKind::Middle);
            for (column, strength) in [(-4.5, 0.15), (-1.5, 0.4), (1.5, 0.7), (4.5, 1.0)] {
                painter.line_segment(
                    [at(column, -3.5), at(column, 3.5)],
                    Stroke::new(1.5, color.gamma_multiply(strength)),
                );
            }
        }
        MaskIcon::Kind(MaskKind::Colour) => {
            for (x, y) in [(0.0, -3.0), (-3.0, 2.0), (3.0, 2.0)] {
                painter.circle_stroke(at(x, y), 3.75, stroke);
            }
        }
        MaskIcon::Selection => {
            for step in 0..8 {
                let from = step as f32 * TAU / 8.0;
                painter.line(arc(c, 6.0, from, from + TAU / 16.0 * 1.2), stroke);
            }
            painter.circle_filled(c, 2.0, faint);
        }
        MaskIcon::Eye | MaskIcon::EyeOff => {
            let mut lid = arc(at(0.0, 5.5), 8.5, PI * 1.2, PI * 1.8);
            lid.extend(arc(at(0.0, -5.5), 8.5, PI * 0.2, PI * 0.8).into_iter().rev());
            painter.add(Shape::closed_line(lid, stroke));
            painter.circle_filled(c, 2.25, color);
            if icon == MaskIcon::EyeOff {
                painter.line_segment([at(-6.5, 5.5), at(6.5, -5.5)], Stroke::new(1.5, color));
            }
        }
        MaskIcon::More => {
            for x in [-4.5, 0.0, 4.5] {
                painter.circle_filled(at(x, 0.0), 1.25, color);
            }
        }
        MaskIcon::Invert => {
            painter.circle_stroke(c, 6.0, stroke);
            let mut half = arc(c, 6.0, PI * 0.5, PI * 1.5);
            half.push(at(0.0, 6.0));
            painter.add(Shape::convex_polygon(half, color, Stroke::NONE));
        }
        MaskIcon::Duplicate => {
            painter.rect_stroke(Rect::from_center_size(at(-1.5, 1.5), vec2(8.0, 8.0)), 1.5, stroke, StrokeKind::Middle);
            painter.line(vec![at(-2.0, -5.5), at(5.5, -5.5), at(5.5, 2.0)], stroke);
        }
        MaskIcon::Up => {
            painter.line(vec![at(-4.0, 2.0), at(0.0, -2.0), at(4.0, 2.0)], stroke);
        }
        MaskIcon::Down => {
            painter.line(vec![at(-4.0, -2.0), at(0.0, 2.0), at(4.0, -2.0)], stroke);
        }
        MaskIcon::Plus => {
            painter.line_segment([at(-4.5, 0.0), at(4.5, 0.0)], stroke);
            painter.line_segment([at(0.0, -4.5), at(0.0, 4.5)], stroke);
        }
        MaskIcon::Minus => {
            painter.line_segment([at(-4.5, 0.0), at(4.5, 0.0)], stroke);
        }
        MaskIcon::Trash => {
            painter.line_segment([at(-6.0, -4.5), at(6.0, -4.5)], stroke);
            painter.line(vec![at(-4.5, -4.5), at(-3.5, 6.0), at(3.5, 6.0), at(4.5, -4.5)], stroke);
            painter.line(vec![at(-2.0, -4.5), at(-2.0, -6.5), at(2.0, -6.5), at(2.0, -4.5)], stroke);
        }
    }
}
