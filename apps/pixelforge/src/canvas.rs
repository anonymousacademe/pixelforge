//! The zoomable, pannable pixel canvas.

use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, TextureHandle, TextureId, Vec2, pos2, vec2};

pub const ZOOMS: [f32; 17] = [0.25, 0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0, 24.0, 32.0, 48.0, 64.0];

pub struct View {
    pub zoom: f32,
    /// Offset of the image center from the canvas center, in screen points.
    pub pan: Vec2,
    /// Fit the image to the canvas on the next frame (after opening a document).
    pub fit: bool,
}

impl Default for View {
    fn default() -> Self {
        View { zoom: 4.0, pan: Vec2::ZERO, fit: true }
    }
}

impl View {
    pub fn step(&mut self, up: bool) {
        let i = ZOOMS.iter().position(|&z| z >= self.zoom).unwrap_or(ZOOMS.len() - 1);
        let j = if up { (i + usize::from(ZOOMS[i] <= self.zoom)).min(ZOOMS.len() - 1) } else { i.saturating_sub(1) };
        self.zoom = ZOOMS[j];
    }

    fn fit_to(&mut self, size: Vec2, avail: Vec2) {
        let room = avail * 0.92;
        self.zoom = ZOOMS.iter().rev().copied().find(|&z| size.x * z <= room.x && size.y * z <= room.y).unwrap_or(ZOOMS[0]);
        self.pan = Vec2::ZERO;
    }
}

#[derive(Default)]
pub struct Overlay {
    /// Pixel grid at high zoom.
    pub grid: bool,
    /// Tile grid (tilesets, orthogonal maps), in image pixels.
    pub tile_grid: Option<[usize; 2]>,
    /// Outline the pixel under the pointer (sprite drawing).
    pub pixel_cursor: bool,
    /// Outlines and markers drawn over the image, in image pixels.
    pub shapes: Vec<Shape>,
    pub labels: Vec<Label>,
    /// A see-through preview of the tile a brush would place.
    pub ghost: Option<Ghost>,
}

/// A polygon (closed) or polyline in image pixels.
pub struct Shape {
    pub points: Vec<Pos2>,
    pub closed: bool,
    pub fill: Color32,
    pub stroke: Stroke,
}

pub struct Label {
    pub at: Pos2,
    pub text: String,
    pub color: Color32,
}

pub struct Ghost {
    pub tex: TextureId,
    /// Part of the texture to show (0..1).
    pub uv: Rect,
    /// Where, in image pixels.
    pub rect: Rect,
}

/// Where the pointer is, in image pixels.
pub struct Hover {
    /// The image pixel under the pointer, if it's over the image.
    pub pixel: Option<(usize, usize)>,
    /// The pointer's image pixel even outside the image (shape tools can start or end there).
    pub point: Option<(i64, i64)>,
    /// The pointer is over the canvas (not a panel).
    pub over: bool,
    /// The canvas is being panned, so clicks shouldn't paint.
    pub panning: bool,
}

/// Draw `tex` on the canvas, handling pan and zoom input. When `edit` is on, the left and
/// right buttons are left for drawing: pan with the middle button or Space + drag.
pub fn show(ui: &mut egui::Ui, view: &mut View, tex: &TextureHandle, checker: &TextureHandle, overlay: &Overlay, edit: bool) -> Hover {
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let [w, h] = tex.resolution();
    let size = vec2(w as f32, h as f32);
    if view.fit {
        view.fit_to(size, rect.size());
        view.fit = false;
    }

    let space = ui.input(|i| i.key_down(egui::Key::Space));
    let panning = response.dragged_by(egui::PointerButton::Middle)
        || (response.dragged_by(egui::PointerButton::Primary) && (!edit || space));
    if panning {
        view.pan += response.drag_delta();
    }
    if edit && response.hovered() {
        ui.ctx().set_cursor_icon(if space { egui::CursorIcon::Grab } else { egui::CursorIcon::Crosshair });
    }
    if let Some(pointer) = response.hover_pos() {
        let (zoom_delta, scroll) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta().y));
        let before = view.zoom;
        if zoom_delta != 1.0 {
            view.step(zoom_delta > 1.0);
        } else if scroll.abs() > 0.5 {
            view.step(scroll > 0.0);
        }
        if view.zoom != before {
            // Keep the image point under the pointer where it is.
            let center = rect.center() + view.pan;
            view.pan += (pointer - center) * (1.0 - view.zoom / before);
        }
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, Color32::from_gray(32));
    let img = Rect::from_center_size(rect.center() + view.pan, size * view.zoom);
    // Checkerboard behind transparency: 8-pixel squares, or one per pixel when zoomed in.
    let cell = if view.zoom >= 8.0 { 1.0 } else { 8.0 };
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(size.x / cell / 2.0, size.y / cell / 2.0));
    painter.image(checker.id(), img, uv, Color32::WHITE);
    painter.image(tex.id(), img, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);

    let visible = img.intersect(rect);
    if overlay.grid && view.zoom >= 8.0 {
        let stroke = Stroke::new(1.0, Color32::from_black_alpha(50));
        lines(&painter, img, visible, view.zoom, 1, 1, stroke);
    }
    if let Some([tw, th]) = overlay.tile_grid
        && view.zoom * tw.min(th) as f32 >= 8.0
    {
        lines(&painter, img, visible, view.zoom, tw, th, Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 0, 255, 110)));
    }
    painter.rect_stroke(img, 0.0, Stroke::new(1.0, Color32::from_gray(70)), egui::StrokeKind::Outside);
    let to_screen = |p: Pos2| img.min + p.to_vec2() * view.zoom;
    if let Some(g) = &overlay.ghost {
        let r = Rect::from_min_max(to_screen(g.rect.min), to_screen(g.rect.max));
        painter.image(g.tex, r, g.uv, Color32::from_white_alpha(150));
    }
    for sh in &overlay.shapes {
        let pts: Vec<Pos2> = sh.points.iter().map(|&p| to_screen(p)).collect();
        if sh.closed {
            painter.add(egui::Shape::convex_polygon(pts, sh.fill, sh.stroke));
        } else {
            painter.add(egui::Shape::line(pts, sh.stroke));
        }
    }
    for l in &overlay.labels {
        let at = to_screen(l.at);
        let font = egui::FontId::proportional(12.0);
        // Dark backing so labels read over any tile.
        let galley = painter.layout_no_wrap(l.text.clone(), font, l.color);
        let r = Rect::from_center_size(at, galley.size()).expand(2.0);
        painter.rect_filled(r, 3.0, Color32::from_black_alpha(160));
        painter.galley(r.min + vec2(2.0, 2.0), galley, l.color);
    }

    let point = ui.input(|i| i.pointer.latest_pos()).map(|p| {
        let q = (p - img.min) / view.zoom;
        (q.x.floor() as i64, q.y.floor() as i64)
    });
    let over = response.hovered();
    let pixel = point.filter(|&(x, y)| over && x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h).map(|(x, y)| (x as usize, y as usize));
    if overlay.pixel_cursor && !space && let Some((x, y)) = pixel {
        // Outline the pixel the brush will paint.
        let r = Rect::from_min_size(img.min + vec2(x as f32, y as f32) * view.zoom, Vec2::splat(view.zoom));
        painter.rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_white_alpha(180)), egui::StrokeKind::Inside);
    }
    Hover { pixel, point, over, panning: panning || space }
}

/// Grid lines every (sx, sy) image pixels, only across the visible part.
fn lines(painter: &egui::Painter, img: Rect, visible: Rect, zoom: f32, sx: usize, sy: usize, stroke: Stroke) {
    let (w, h) = (img.width() / zoom, img.height() / zoom);
    let first = |lo: f32, origin: f32, step: f32| (((lo - origin) / zoom / step).floor().max(1.0) * step) as usize;
    let mut x = first(visible.left(), img.left(), sx as f32);
    while (x as f32) < w {
        let px = img.left() + x as f32 * zoom;
        if px > visible.right() {
            break;
        }
        painter.vline(px, visible.y_range(), stroke);
        x += sx;
    }
    let mut y = first(visible.top(), img.top(), sy as f32);
    while (y as f32) < h {
        let py = img.top() + y as f32 * zoom;
        if py > visible.bottom() {
            break;
        }
        painter.hline(visible.x_range(), py, stroke);
        y += sy;
    }
}
