//! Painted icons. Drawing them keeps them crisp at any fractional scale, and keeps one
//! typeface in the interface.

use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, pos2, vec2};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Crop,
    Heal,
    Masks,
    RedEye,
    Reset,
    Tick,
    Picker,
    Lock,
    Unlock,
    Flip,
    RotateLeft,
    RotateRight,
    FlipHorizontal,
    FlipVertical,
    Plus,
    Close,
    Split,
    SideBySide,
    Clipping,
    Proof,
    Open,
    Star,
    Flag,
    PanelLeft,
    PanelRight,
    Export,
    Grid,
    Loupe,
    Compare,
    Survey,
    Warning,
    SortUp,
    SortDown,
    /// Three sliders: the photo has edits.
    Edited,
    /// Two chasing arrows: a picture is being brought up to date.
    Updating,
}

impl Icon {
    pub const ALL: [Self; 33] = [
        Self::Crop,
        Self::Heal,
        Self::Masks,
        Self::RedEye,
        Self::Reset,
        Self::Tick,
        Self::Picker,
        Self::Lock,
        Self::Unlock,
        Self::Flip,
        Self::RotateLeft,
        Self::RotateRight,
        Self::FlipHorizontal,
        Self::FlipVertical,
        Self::Plus,
        Self::Close,
        Self::Split,
        Self::SideBySide,
        Self::Clipping,
        Self::Proof,
        Self::Open,
        Self::Star,
        Self::Flag,
        Self::PanelLeft,
        Self::PanelRight,
        Self::Export,
        Self::Grid,
        Self::Loupe,
        Self::Compare,
        Self::Survey,
        Self::Warning,
        Self::SortUp,
        Self::SortDown,
    ];
}

const WEIGHT: f32 = 1.25;

/// A disclosure triangle, turning from pointing right to pointing down.
pub fn chevron(painter: &Painter, center: Pos2, openness: f32, color: Color32) {
    let angle = openness * FRAC_PI_2;
    let (sin, cos) = angle.sin_cos();
    let turn = |x: f32, y: f32| center + vec2(x * cos - y * sin, x * sin + y * cos);
    let points = vec![turn(-1.75, -3.5), turn(1.75, 0.0), turn(-1.75, 3.5)];
    painter.line(points, Stroke::new(WEIGHT, color));
}

fn circle_points(center: Pos2, radius: f32, from: f32, to: f32, count: usize) -> Vec<Pos2> {
    (0..=count)
        .map(|index| {
            let angle = from + (to - from) * index as f32 / count as f32;
            center + radius * vec2(angle.cos(), angle.sin())
        })
        .collect()
}

const HEAD: f32 = 3.0;
const HEAD_SPREAD: f32 = 0.75;

/// An arc with an arrow head on its end. Angles run clockwise on screen from the right, and
/// the head follows the arc's tangent, so it points the way the arc is going whichever way
/// that is.
fn arc_arrow(painter: &Painter, center: Pos2, radius: f32, from: f32, to: f32, stroke: Stroke) {
    let arc = circle_points(center, radius, from, to, 24);
    let tip = arc[arc.len() - 1];
    let direction = if to > from { 1.0 } else { -1.0 };
    let forward = vec2(-to.sin(), to.cos()) * direction;
    let wing = |turn: f32| {
        let (sin, cos) = turn.sin_cos();
        let back = -forward;
        tip + HEAD * vec2(back.x * cos - back.y * sin, back.x * sin + back.y * cos)
    };
    painter.line(arc, stroke);
    painter.line(vec![wing(HEAD_SPREAD), tip, wing(-HEAD_SPREAD)], stroke);
}

/// Puts a point on the device pixel grid's centres, where a thin line is sharpest.
fn crisp(painter: &Painter, point: Pos2) -> Pos2 {
    let scale = painter.ctx().pixels_per_point();
    let snap = |value: f32| ((value * scale).floor() + 0.5) / scale;
    pos2(snap(point.x), snap(point.y))
}

fn rounded_outline(center: Pos2, half: [f32; 2], radius: f32, turn: f32) -> Vec<Pos2> {
    let corners = [(1.0, 1.0, 0.0), (-1.0, 1.0, FRAC_PI_2), (-1.0, -1.0, 2.0 * FRAC_PI_2), (1.0, -1.0, 3.0 * FRAC_PI_2)];
    let (sin, cos) = turn.sin_cos();
    let mut points = Vec::new();
    for (sx, sy, start) in corners {
        let middle = vec2(sx * (half[0] - radius), sy * (half[1] - radius));
        for step in 0..=4 {
            let angle = start + FRAC_PI_2 * step as f32 / 4.0;
            let local = middle + radius * vec2(angle.cos(), angle.sin());
            points.push(center + vec2(local.x * cos - local.y * sin, local.x * sin + local.y * cos));
        }
    }
    points.push(points[0]);
    points
}

pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let stroke = Stroke::new(WEIGHT, color);
    let c = crisp(painter, rect.center());
    let at = |x: f32, y: f32| c + vec2(x, y);
    match icon {
        Icon::Crop => {
            painter.line(vec![at(-4.0, -7.0), at(-4.0, 4.0), at(7.0, 4.0)], stroke);
            painter.line(vec![at(-7.0, -4.0), at(4.0, -4.0), at(4.0, 7.0)], stroke);
        }
        Icon::Heal => {
            painter.line(rounded_outline(c, [7.0, 3.0], 2.5, -FRAC_PI_4), stroke);
            for side in [-1.75, 1.75] {
                let along = vec2(side, 0.0);
                let (sin, cos) = (-FRAC_PI_4).sin_cos();
                let rotate = |v: Vec2| vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos);
                painter.line_segment([c + rotate(along + vec2(0.0, -3.0)), c + rotate(along + vec2(0.0, 3.0))], stroke);
            }
        }
        Icon::Masks => {
            let frame = Rect::from_center_size(c, vec2(14.0, 12.0));
            painter.rect_stroke(frame, 2.0, stroke, StrokeKind::Middle);
            painter.circle_filled(c, 3.5, color.gamma_multiply(0.45));
            painter.circle_stroke(c, 3.5, stroke);
        }
        Icon::RedEye => {
            let (half_width, half_height): (f32, f32) = (7.0, 4.5);
            let reach = (half_width * half_width + half_height * half_height) / (2.0 * half_height);
            let angle = (reach - half_height).atan2(half_width);
            let top = circle_points(at(0.0, reach - half_height), reach, -PI + angle, -angle, 16);
            let bottom = circle_points(at(0.0, half_height - reach), reach, angle, PI - angle, 16);
            painter.line(top, stroke);
            painter.line(bottom, stroke);
            painter.circle_stroke(c, 2.75, stroke);
            painter.circle_filled(c, 1.25, color);
        }
        Icon::Reset => {
            arc_arrow(painter, c, 5.5, PI, -PI * 0.78, stroke);
        }
        Icon::Tick => {
            painter.line(
                vec![at(-3.5, 0.0), at(-1.0, 2.5), at(3.5, -2.5)],
                Stroke::new(1.75, color),
            );
        }
        Icon::Picker => {
            let (sin, cos) = (-FRAC_PI_4).sin_cos();
            let place = |along: f32, across: f32| {
                c + vec2(along * cos - across * sin, along * sin + across * cos) + vec2(-0.75, 0.75)
            };
            // Tip at the lower left, bulb at the upper right.
            painter.line(
                vec![place(-6.0, 0.0), place(-3.0, -1.5), place(3.0, -1.5), place(3.0, 1.5), place(-3.0, 1.5), place(-6.0, 0.0)],
                stroke,
            );
            painter.line_segment([place(3.0, -3.5), place(3.0, 3.5)], Stroke::new(2.0, color));
            painter.circle_filled(place(5.5, 0.0), 2.0, color);
        }
        Icon::Lock | Icon::Unlock => {
            let body = Rect::from_min_max(at(-4.0, 0.0), at(4.0, 6.0));
            painter.rect_stroke(body, 1.5, stroke, StrokeKind::Middle);
            painter.circle_filled(at(0.0, 3.0), 0.9, color);
            let open = icon == Icon::Unlock;
            let lift = if open { -1.5 } else { 0.0 };
            let mut shackle = vec![at(-2.5, 0.0)];
            shackle.push(at(-2.5, -3.0 + lift));
            shackle.extend(circle_points(at(0.0, -3.0 + lift), 2.5, -PI, 0.0, 10));
            shackle.push(at(2.5, if open { -3.0 + lift } else { 0.0 }));
            painter.line(shackle, stroke);
        }
        Icon::Flip => {
            let tall = Rect::from_center_size(c, vec2(6.0, 12.0));
            painter.rect_filled(tall, 1.0, color.gamma_multiply(0.4));
            painter.rect_stroke(tall, 1.0, stroke, StrokeKind::Middle);
            painter.rect_stroke(Rect::from_center_size(c, vec2(14.0, 8.0)), 1.0, stroke, StrokeKind::Middle);
        }
        Icon::RotateLeft | Icon::RotateRight => {
            let side = if icon == Icon::RotateRight { 1.0 } else { -1.0 };
            let frame = Rect::from_center_size(at(0.0, 3.0), vec2(10.0, 6.0));
            painter.rect_stroke(frame, 1.0, stroke, StrokeKind::Middle);
            let (from, to) = if side > 0.0 { (-2.6, -0.6) } else { (-0.6, -2.6) };
            arc_arrow(painter, at(0.0, 0.0), 5.5, from, to, stroke);
        }
        Icon::FlipHorizontal | Icon::FlipVertical => {
            let across = |x: f32, y: f32| {
                if icon == Icon::FlipHorizontal { at(x, y) } else { at(y, x) }
            };
            painter.line_segment([across(0.0, -7.0), across(0.0, 7.0)], stroke);
            let solid = vec![across(-2.0, -5.0), across(-2.0, 5.0), across(-7.0, 5.0)];
            painter.add(Shape::convex_polygon(solid, color.gamma_multiply(0.45), stroke));
            let outline = vec![across(2.0, -5.0), across(2.0, 5.0), across(7.0, 5.0), across(2.0, -5.0)];
            painter.line(outline, stroke);
        }
        Icon::Plus => {
            painter.line_segment([at(0.0, -5.0), at(0.0, 5.0)], stroke);
            painter.line_segment([at(-5.0, 0.0), at(5.0, 0.0)], stroke);
        }
        Icon::Close => {
            painter.line_segment([at(-4.0, -4.0), at(4.0, 4.0)], stroke);
            painter.line_segment([at(-4.0, 4.0), at(4.0, -4.0)], stroke);
        }
        Icon::Split => {
            let frame = Rect::from_center_size(c, vec2(16.0, 12.0));
            painter.rect_stroke(frame, 1.5, stroke, StrokeKind::Middle);
            painter.rect_filled(
                Rect::from_min_max(frame.min, pos2(c.x, frame.max.y)),
                1.5,
                color.gamma_multiply(0.45),
            );
            painter.line_segment([pos2(c.x, frame.top()), pos2(c.x, frame.bottom())], stroke);
        }
        Icon::SideBySide => {
            for x in [-4.5, 4.5] {
                let frame = Rect::from_center_size(at(x, 0.0), vec2(7.0, 12.0));
                painter.rect_stroke(frame, 1.5, stroke, StrokeKind::Middle);
            }
        }
        Icon::Clipping => {
            let frame = Rect::from_center_size(c, vec2(14.0, 14.0));
            painter.rect_stroke(frame, 1.5, stroke, StrokeKind::Middle);
            super::paint::triangle(
                painter,
                [frame.left_top() + vec2(1.0, 1.0), frame.right_top() + vec2(-1.0, 1.0), frame.left_bottom() + vec2(1.0, -1.0)],
                color.gamma_multiply(0.55),
            );
        }
        Icon::Proof => {
            let sheet = Rect::from_center_size(c, vec2(12.0, 14.0));
            painter.rect_stroke(sheet, 1.0, stroke, StrokeKind::Middle);
            painter.circle_filled(c, 3.0, color);
        }
        Icon::Open => {
            painter.line(
                vec![
                    at(-7.0, 5.0),
                    at(-7.0, -5.0),
                    at(-3.0, -5.0),
                    at(-1.0, -3.0),
                    at(7.0, -3.0),
                    at(7.0, 5.0),
                    at(-7.0, 5.0),
                ],
                stroke,
            );
        }
        Icon::Star => star(painter, c, 6.5, color),
        Icon::Export => {
            painter.line(
                vec![at(-6.0, 1.0), at(-6.0, 6.0), at(6.0, 6.0), at(6.0, 1.0)],
                stroke,
            );
            painter.line_segment([at(0.0, 3.0), at(0.0, -6.0)], stroke);
            painter.line(vec![at(-3.5, -2.5), at(0.0, -6.0), at(3.5, -2.5)], stroke);
        }
        Icon::Grid => {
            for x in [-5.0, 0.0, 5.0] {
                for y in [-5.0, 0.0, 5.0] {
                    painter.rect_filled(Rect::from_center_size(at(x, y), vec2(4.0, 4.0)), 0.5, color);
                }
            }
        }
        Icon::Loupe => {
            let frame = Rect::from_center_size(c, vec2(14.0, 10.0));
            painter.rect_filled(frame, 1.0, color.gamma_multiply(0.5));
            painter.rect_stroke(frame, 1.0, stroke, StrokeKind::Middle);
        }
        Icon::Compare => {
            for x in [-4.5, 4.5] {
                let frame = Rect::from_center_size(at(x, 0.0), vec2(7.0, 10.0));
                painter.rect_filled(frame, 1.0, color.gamma_multiply(0.5));
            }
            painter.rect_stroke(
                Rect::from_center_size(at(4.5, 0.0), vec2(7.0, 10.0)),
                1.0,
                stroke,
                StrokeKind::Middle,
            );
        }
        Icon::Survey => {
            for (x, y) in [(-4.0, -3.0), (4.0, -3.0), (-4.0, 3.0), (4.0, 3.0)] {
                painter.rect_stroke(
                    Rect::from_center_size(at(x, y), vec2(6.0, 4.0)),
                    0.5,
                    stroke,
                    StrokeKind::Middle,
                );
            }
        }
        Icon::Warning => {
            let thin = Stroke::new(1.5, color);
            painter.line(
                vec![at(0.0, -6.0), at(7.0, 6.0), at(-7.0, 6.0), at(0.0, -6.0)],
                thin,
            );
            painter.line_segment([at(0.0, -2.0), at(0.0, 1.5)], thin);
            painter.circle_filled(at(0.0, 3.75), 0.9, color);
        }
        Icon::SortUp | Icon::SortDown => {
            let flip = if icon == Icon::SortUp { 1.0 } else { -1.0 };
            painter.line_segment([at(0.0, 5.0 * flip), at(0.0, -5.0 * flip)], stroke);
            painter.line(
                vec![at(-3.5, -1.5 * flip), at(0.0, -5.0 * flip), at(3.5, -1.5 * flip)],
                stroke,
            );
        }
        Icon::PanelLeft | Icon::PanelRight => {
            let frame = Rect::from_center_size(c, vec2(16.0, 12.0));
            painter.rect_stroke(frame, 1.5, stroke, StrokeKind::Middle);
            let x = if icon == Icon::PanelLeft {
                frame.left() + 5.0
            } else {
                frame.right() - 5.0
            };
            painter.line_segment([pos2(x, frame.top()), pos2(x, frame.bottom())], stroke);
        }
        Icon::Flag => {
            painter.line_segment([at(-4.0, -6.0), at(-4.0, 6.0)], stroke);
            painter.line(vec![at(-4.0, -6.0), at(5.0, -3.0), at(-4.0, 0.0)], stroke);
        }
        Icon::Edited => {
            for (y, knob) in [(-4.5, 2.5), (0.0, -2.5), (4.5, 1.0)] {
                painter.line_segment([at(-6.0, y), at(6.0, y)], stroke);
                painter.circle_filled(at(knob, y), 2.0, color);
            }
        }
        Icon::Updating => {
            for start in [-2.4_f32, 0.74] {
                let end = start + 2.6;
                painter.line(circle_points(c, 4.5, start, end, 12), stroke);
                let tip = c + 4.5 * vec2(end.cos(), end.sin());
                let along = vec2(-end.sin(), end.cos());
                let across = vec2(end.cos(), end.sin());
                painter.line_segment([tip, tip - 2.6 * along + 1.8 * across], stroke);
                painter.line_segment([tip, tip - 2.6 * along - 1.8 * across], stroke);
            }
        }
    }
}

/// A filled five-point star.
pub fn star(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let point = |index: usize, reach: f32| {
        let angle = -FRAC_PI_2 + TAU * index as f32 / 10.0;
        center + reach * vec2(angle.cos(), angle.sin())
    };
    for index in 0..5 {
        let outer = index * 2;
        super::paint::triangle(
            painter,
            [
                point((outer + 9) % 10, radius * 0.42),
                point(outer, radius),
                point(outer + 1, radius * 0.42),
            ],
            color,
        );
        super::paint::triangle(
            painter,
            [
                center,
                point(outer + 1, radius * 0.42),
                point((outer + 9) % 10, radius * 0.42),
            ],
            color,
        );
    }
}
