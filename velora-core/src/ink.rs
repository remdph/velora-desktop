//! Shapes drawn by hand: strokes with round ends, polygons and arrows. Velora Capture and Velora Preview write with them.

use crate::gfx::{Canvas, RectF, rect};
use crate::theme::Color;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::Result;
use windows_numerics::Vector2;

pub type Point = (f32, f32);

fn v(p: Point) -> Vector2 {
    Vector2 { x: p.0, y: p.1 }
}

/// Lines with round ends and corners, in one piece or in dashes.
fn round(c: &Canvas, dashed: bool) -> Result<ID2D1StrokeStyle> {
    let look = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 10.0,
        dashStyle: if dashed { D2D1_DASH_STYLE_CUSTOM } else { D2D1_DASH_STYLE_SOLID },
        dashOffset: 0.0,
    };
    unsafe { c.dc.GetFactory()?.CreateStrokeStyle(&look, dashed.then_some(&DASHES)) }
}

/// Of a dash and of the space after it, in widths of the line. Round ends take one more.
pub const DASHES: [f32; 2] = [2.0, 2.4];

pub fn trace(c: &Canvas, points: &[Point], closed: bool) -> Result<ID2D1PathGeometry> {
    unsafe {
        let shape = c.dc.GetFactory()?.CreatePathGeometry()?;
        let sink = shape.Open()?;
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        sink.BeginFigure(v(points[0]), if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
        if closed {
            points[1..].iter().for_each(|p| sink.AddLine(v(*p)));
        } else {
            // Through the middle of each stretch, bending at the points: a hand does not draw corners.
            let middle = |a: Point, b: Point| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
            for pair in points[1..].windows(2) {
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: v(pair[0]), point2: v(middle(pair[0], pair[1])) });
            }
            if let Some(last) = points.last() {
                sink.AddLine(v(*last));
            }
        }
        sink.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        sink.Close()?;
        Ok(shape)
    }
}

pub fn stroke(c: &Canvas, points: &[Point], width: f32, color: Color) -> Result<()> {
    if points.len() < 2 {
        let p = points.first().copied().unwrap_or_default();
        c.fill_round(rect(p.0 - width / 2.0, p.1 - width / 2.0, width, width), width / 2.0, color);
        return Ok(());
    }
    unsafe { c.dc.DrawGeometry(&trace(c, points, false)?, c.brush(color), width, &round(c, false)?) };
    Ok(())
}

/// The edge of a closed shape.
pub fn outline(c: &Canvas, points: &[Point], width: f32, dashed: bool, color: Color) -> Result<()> {
    unsafe { c.dc.DrawGeometry(&trace(c, points, true)?, c.brush(color), width, &round(c, dashed)?) };
    Ok(())
}

/// Straight from point to point.
pub fn straight(c: &Canvas, from: Point, to: Point, width: f32, dashed: bool, color: Color) -> Result<()> {
    unsafe { c.dc.DrawLine(v(from), v(to), c.brush(color), width, &round(c, dashed)?) };
    Ok(())
}

pub fn polygon(c: &Canvas, points: &[Point], color: Color) -> Result<()> {
    unsafe { c.dc.FillGeometry(&trace(c, points, true)?, c.brush(color), None) };
    Ok(())
}

pub fn ellipse(c: &Canvas, r: RectF, width: f32, color: Color) {
    let shape = D2D1_ELLIPSE {
        point: Vector2 { x: (r.left + r.right) / 2.0, y: (r.top + r.bottom) / 2.0 },
        radiusX: (r.right - r.left) / 2.0,
        radiusY: (r.bottom - r.top) / 2.0,
    };
    unsafe {
        if width > 0.0 {
            c.dc.DrawEllipse(&shape, c.brush(color), width, None);
        } else {
            c.dc.FillEllipse(&shape, c.brush(color));
        }
    }
}


/// The outline of an arrow of some width, from its tail to its tip and back.
pub fn arrow(from: Point, to: Point, size: f32) -> [Point; 7] {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let long = dx.hypot(dy).max(0.01);
    let (ux, uy) = (dx / long, dy / long);
    // A short one is all head, and keeps its shape.
    let head = (size * 3.4 + 6.0).min(long);
    let (wide, thin) = (head * 0.46, (size / 2.0).min(head * 0.2));
    let at = |along: f32, aside: f32| (from.0 + ux * along - uy * aside, from.1 + uy * along + ux * aside);
    let neck = long - head * 0.86;
    [at(0.0, thin * 0.55), at(neck, thin), at(long - head, wide), at(long, 0.0), at(long - head, -wide), at(neck, -thin), at(0.0, -thin * 0.55)]
}
