//! Sprite editing: tools, strokes, undo/redo, and layer/frame/palette changes.
//! No UI code here, so it can be tested directly.

use pixelforge_core::color::MAX_COLORS;
use pixelforge_core::ops::Canvas;
use pixelforge_core::sprite::Tag;
use pixelforge_core::{Cel, Layer, Rgba, Sprite};

const UNDO_LIMIT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pencil,
    Eraser,
    Line,
    Rect,
    Ellipse,
    Fill,
    Picker,
}

impl Tool {
    pub const ALL: [Tool; 7] = [Tool::Pencil, Tool::Eraser, Tool::Line, Tool::Rect, Tool::Ellipse, Tool::Fill, Tool::Picker];

    pub fn label(self) -> &'static str {
        match self {
            Tool::Pencil => "Pencil",
            Tool::Eraser => "Eraser",
            Tool::Line => "Line",
            Tool::Rect => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Fill => "Fill",
            Tool::Picker => "Picker",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Tool::Pencil => "B",
            Tool::Eraser => "E",
            Tool::Line => "L",
            Tool::Rect => "U",
            Tool::Ellipse => "O",
            Tool::Fill => "G",
            Tool::Picker => "I",
        }
    }
}

struct Stroke {
    tool: Tool,
    color: u8,
    /// The edited cel as it was when the stroke began (shape tools redraw over it).
    base: Vec<u8>,
    /// The whole sprite before the stroke, for undo.
    before: Sprite,
    start: (i64, i64),
    last: (i64, i64),
    secondary: bool,
}

pub struct Editor {
    pub tool: Tool,
    /// Rectangles and ellipses are filled.
    pub filled: bool,
    /// Fill replaces only the connected area (otherwise every pixel of that color).
    pub contiguous: bool,
    pub layer: usize,
    /// Palette indices for the left and right mouse buttons (0 = transparent).
    pub primary: u8,
    pub secondary: u8,
    pub unsaved: bool,
    undo: Vec<Sprite>,
    redo: Vec<Sprite>,
    stroke: Option<Stroke>,
    /// The palette entry being changed by the color picker, so one drag is one undo step.
    palette_edit: Option<u8>,
}

impl Editor {
    pub fn new(s: &Sprite) -> Editor {
        Editor {
            tool: Tool::Pencil,
            filled: false,
            contiguous: true,
            layer: s.layers.len().saturating_sub(1),
            primary: u8::from(!s.palette.is_empty()),
            secondary: 0,
            unsaved: false,
            undo: vec![],
            redo: vec![],
            stroke: None,
            palette_edit: None,
        }
    }

    /// Carry the tool settings and selection over from `old` (when a file reloads).
    pub fn keep_tools(&mut self, old: &Editor, s: &Sprite) {
        self.tool = old.tool;
        self.filled = old.filled;
        self.contiguous = old.contiguous;
        self.layer = old.layer;
        self.primary = old.primary;
        self.secondary = old.secondary;
        self.clamp(s);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn stroking(&self) -> bool {
        self.stroke.is_some()
    }

    /// Record the current state before a change, so it can be undone.
    pub fn checkpoint(&mut self, s: &Sprite) {
        self.push_undo(s.clone());
        self.palette_edit = None;
    }

    fn push_undo(&mut self, before: Sprite) {
        self.undo.push(before);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.unsaved = true;
    }

    pub fn undo(&mut self, s: &mut Sprite) -> bool {
        self.swap(s, true)
    }

    pub fn redo(&mut self, s: &mut Sprite) -> bool {
        self.swap(s, false)
    }

    fn swap(&mut self, s: &mut Sprite, back: bool) -> bool {
        if self.stroke.is_some() {
            return false;
        }
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        let Some(prev) = from.pop() else { return false };
        to.push(std::mem::replace(s, prev));
        self.palette_edit = None;
        self.unsaved = true;
        self.clamp(s);
        true
    }

    /// Keep the selection valid after the sprite changed shape.
    pub fn clamp(&mut self, s: &Sprite) {
        self.layer = self.layer.min(s.layers.len().saturating_sub(1));
        let n = s.palette.len() as u8;
        if self.primary > n {
            self.primary = n;
        }
        if self.secondary > n {
            self.secondary = 0;
        }
    }

    /// The color under (x, y) from the topmost shown layer that has one.
    pub fn pick(s: &Sprite, frame: usize, shown: &[bool], x: i64, y: i64) -> Option<u8> {
        if x < 0 || y < 0 || x as usize >= s.width || y as usize >= s.height {
            return None;
        }
        let i = y as usize * s.width + x as usize;
        Some((0..s.layers.len()).rev().filter(|&l| shown.get(l).copied().unwrap_or(true)).map(|l| s.cels[l][frame].pixels[i]).find(|&v| v != 0).unwrap_or(0))
    }

    /// Start a stroke at image point `p`. Returns whether pixels changed.
    pub fn begin(&mut self, s: &mut Sprite, frame: usize, shown: &[bool], tool: Tool, p: (i64, i64), secondary: bool) -> bool {
        self.stroke = None;
        if tool == Tool::Picker {
            if let Some(c) = Self::pick(s, frame, shown, p.0, p.1) {
                *if secondary { &mut self.secondary } else { &mut self.primary } = c;
            }
            self.stroke = Some(Stroke { tool, color: 0, base: vec![], before: s.clone(), start: p, last: p, secondary });
            return false;
        }
        let color = match tool {
            Tool::Eraser => 0,
            _ if secondary => self.secondary,
            _ => self.primary,
        };
        let base = s.cels[self.layer][frame].pixels.clone();
        self.stroke = Some(Stroke { tool, color, base, before: s.clone(), start: p, last: p, secondary });
        self.paint(s, frame, shown, p)
    }

    /// Continue the stroke to `p`.
    pub fn drag(&mut self, s: &mut Sprite, frame: usize, shown: &[bool], p: (i64, i64)) -> bool {
        match &self.stroke {
            Some(st) if st.last != p => self.paint(s, frame, shown, p),
            _ => false,
        }
    }

    /// Finish the stroke; it becomes one undo step if it changed anything.
    pub fn end(&mut self, s: &Sprite) {
        if let Some(st) = self.stroke.take()
            && st.before != *s
        {
            self.push_undo(st.before);
            self.palette_edit = None;
        }
    }

    fn paint(&mut self, s: &mut Sprite, frame: usize, shown: &[bool], p: (i64, i64)) -> bool {
        let Some(st) = &mut self.stroke else { return false };
        let w = s.width;
        let layer = self.layer;
        let before = s.cels[layer][frame].pixels.clone();
        match st.tool {
            Tool::Picker => {
                if let Some(c) = Self::pick(s, frame, shown, p.0, p.1) {
                    *if st.secondary { &mut self.secondary } else { &mut self.primary } = c;
                }
            }
            Tool::Pencil | Tool::Eraser => {
                let px = &mut s.cels[layer][frame].pixels;
                Canvas::new(w, px).line(st.last.0, st.last.1, p.0, p.1, st.color);
            }
            Tool::Fill => {
                if st.last == st.start && p == st.start {
                    let px = &mut s.cels[layer][frame].pixels;
                    Canvas::new(w, px).flood_fill(p.0, p.1, st.color, self.contiguous);
                }
            }
            Tool::Line | Tool::Rect | Tool::Ellipse => {
                let px = &mut s.cels[layer][frame].pixels;
                px.copy_from_slice(&st.base);
                let mut c = Canvas::new(w, px);
                let (a, b) = (st.start, p);
                let (x0, y0, x1, y1) = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
                match st.tool {
                    Tool::Line => c.line(a.0, a.1, b.0, b.1, st.color),
                    Tool::Rect => c.rect(x0, y0, x1 - x0 + 1, y1 - y0 + 1, st.color, self.filled),
                    _ => c.ellipse(x0, y0, x1 - x0 + 1, y1 - y0 + 1, st.color, self.filled),
                }
            }
        }
        st.last = p;
        s.cels[layer][frame].pixels != before
    }

    // --- palette -------------------------------------------------------------

    /// Change palette entry `idx` (1-based); consecutive changes to one entry are one undo step.
    pub fn set_color(&mut self, s: &mut Sprite, idx: u8, c: Rgba) {
        if idx == 0 || s.palette[idx as usize - 1] == c {
            return;
        }
        if self.palette_edit != Some(idx) {
            self.checkpoint(s);
            self.palette_edit = Some(idx);
        }
        s.palette[idx as usize - 1] = c;
        self.unsaved = true;
    }

    pub fn add_color(&mut self, s: &mut Sprite, c: Rgba) -> bool {
        if s.palette.len() >= MAX_COLORS {
            return false;
        }
        self.checkpoint(s);
        s.palette.push(c);
        self.primary = s.palette.len() as u8;
        true
    }

    // --- layers --------------------------------------------------------------

    /// Add an empty layer above the active one and make it active.
    pub fn add_layer(&mut self, s: &mut Sprite, shown: &mut Vec<bool>) {
        self.checkpoint(s);
        let at = (self.layer + 1).min(s.layers.len());
        let mut n = s.layers.len() + 1;
        while s.layers.iter().any(|l| l.name == format!("Layer {n}")) {
            n += 1;
        }
        s.layers.insert(at, Layer { name: format!("Layer {n}"), visible: true });
        let blank = Cel { pixels: vec![0; s.width * s.height] };
        s.cels.insert(at, vec![blank; s.frame_count()]);
        shown.insert(at, true);
        self.layer = at;
    }

    pub fn delete_layer(&mut self, s: &mut Sprite, shown: &mut Vec<bool>) -> bool {
        if s.layers.len() < 2 {
            return false;
        }
        self.checkpoint(s);
        s.layers.remove(self.layer);
        s.cels.remove(self.layer);
        shown.remove(self.layer);
        self.layer = self.layer.min(s.layers.len() - 1);
        true
    }

    /// Move the active layer up (toward the top of the stack) or down.
    pub fn move_layer(&mut self, s: &mut Sprite, shown: &mut [bool], up: bool) -> bool {
        let to = if up { self.layer + 1 } else { self.layer.wrapping_sub(1) };
        if to >= s.layers.len() {
            return false;
        }
        self.checkpoint(s);
        s.layers.swap(self.layer, to);
        s.cels.swap(self.layer, to);
        shown.swap(self.layer, to);
        self.layer = to;
        true
    }

    // --- frames --------------------------------------------------------------

    /// Insert a copy of `frame` after it. Returns the new frame's index.
    pub fn duplicate_frame(&mut self, s: &mut Sprite, frame: usize) -> usize {
        self.checkpoint(s);
        for layer in &mut s.cels {
            let c = layer[frame].clone();
            layer.insert(frame + 1, c);
        }
        s.durations.insert(frame + 1, s.durations[frame]);
        for t in &mut s.tags {
            shift_tag_insert(t, frame + 1);
        }
        frame + 1
    }

    pub fn delete_frame(&mut self, s: &mut Sprite, frame: usize) -> bool {
        if s.frame_count() < 2 {
            return false;
        }
        self.checkpoint(s);
        for layer in &mut s.cels {
            layer.remove(frame);
        }
        s.durations.remove(frame);
        s.tags.retain_mut(|t| shift_tag_remove(t, frame));
        true
    }
}

/// A copy of frame `at - 1` was inserted at `at`: later tags move, a tag holding that frame grows.
fn shift_tag_insert(t: &mut Tag, at: usize) {
    if t.start >= at {
        t.start += 1;
        t.end += 1;
    } else if t.end + 1 >= at {
        t.end += 1;
    }
}

/// Frame `at` was removed. Returns false if the tag is now empty.
fn shift_tag_remove(t: &mut Tag, at: usize) -> bool {
    if t.start > at {
        t.start -= 1;
        t.end -= 1;
    } else if t.end >= at {
        if t.start == t.end {
            return false;
        }
        t.end -= 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelforge_core::sprite::Tag;

    fn sprite() -> Sprite {
        let json = serde_json::json!({
            "format": "pixelforge/1", "name": "t", "width": 4, "height": 4,
            "palette": ["#ff0000", "#00ff00"],
            "layers": [{"name": "a", "visible": true}],
            "durations": [100, 100],
            "cels": [["....", "....", "....", "...."], ["....", "....", "....", "...."]],
            "tags": [{"name": "walk", "start": 0, "end": 1, "direction": "forward"}]
        });
        Sprite::from_json(json).unwrap()
    }

    #[test]
    fn pencil_stroke_is_one_undo_step() {
        let mut s = sprite();
        let mut e = Editor::new(&s);
        let shown = vec![true];
        assert!(e.begin(&mut s, 0, &shown, Tool::Pencil, (0, 0), false));
        e.drag(&mut s, 0, &shown, (3, 0));
        e.end(&s);
        assert_eq!(&s.cels[0][0].pixels[..4], &[1, 1, 1, 1]);
        assert!(e.unsaved && e.can_undo());
        assert!(e.undo(&mut s));
        assert!(s.cels[0][0].pixels.iter().all(|&v| v == 0));
        assert!(e.redo(&mut s));
        assert_eq!(&s.cels[0][0].pixels[..4], &[1, 1, 1, 1]);
    }

    #[test]
    fn shapes_redraw_from_the_start_point() {
        let mut s = sprite();
        let mut e = Editor::new(&s);
        let shown = vec![true];
        e.begin(&mut s, 0, &shown, Tool::Rect, (0, 0), true);
        e.secondary = 2;
        e.begin(&mut s, 0, &shown, Tool::Rect, (0, 0), true);
        e.drag(&mut s, 0, &shown, (3, 3));
        e.drag(&mut s, 0, &shown, (1, 1));
        e.end(&s);
        let px = &s.cels[0][0].pixels;
        assert_eq!(px.iter().filter(|&&v| v == 2).count(), 4);
        assert_eq!(px[5], 2);
        assert_eq!(px[15], 0);
    }

    #[test]
    fn fill_picker_and_empty_strokes() {
        let mut s = sprite();
        let mut e = Editor::new(&s);
        let shown = vec![true];
        e.begin(&mut s, 1, &shown, Tool::Fill, (2, 2), false);
        e.end(&s);
        assert!(s.cels[0][1].pixels.iter().all(|&v| v == 1));
        e.primary = 0;
        e.begin(&mut s, 1, &shown, Tool::Picker, (1, 1), false);
        e.end(&s);
        assert_eq!(e.primary, 1);
        let steps = e.undo.len();
        e.begin(&mut s, 0, &shown, Tool::Eraser, (0, 0), false);
        e.end(&s);
        assert_eq!(e.undo.len(), steps, "erasing nothing is not an undo step");
    }

    #[test]
    fn layers_frames_and_tags() {
        let mut s = sprite();
        let mut e = Editor::new(&s);
        let mut shown = vec![true];
        e.add_layer(&mut s, &mut shown);
        assert_eq!((s.layers.len(), s.cels.len(), shown.len(), e.layer), (2, 2, 2, 1));
        assert_eq!(s.layers[1].name, "Layer 2");
        assert!(e.move_layer(&mut s, &mut shown, false));
        assert_eq!(s.layers[0].name, "Layer 2");
        assert!(e.delete_layer(&mut s, &mut shown));
        assert_eq!(s.layers[0].name, "a");

        assert_eq!(e.duplicate_frame(&mut s, 1), 2);
        assert_eq!((s.frame_count(), s.cels[0].len(), s.tags[0].end), (3, 3, 2));
        assert!(e.delete_frame(&mut s, 0));
        assert_eq!((s.tags[0].start, s.tags[0].end), (0, 1));
        let mut t = Tag { name: "x".into(), start: 1, end: 1, direction: "forward".into() };
        assert!(!shift_tag_remove(&mut t, 1));
        let json = s.to_json();
        assert!(Sprite::from_json(json).is_ok());
    }

    #[test]
    fn palette_edits_coalesce() {
        let mut s = sprite();
        let mut e = Editor::new(&s);
        e.set_color(&mut s, 1, [1, 2, 3, 255]);
        e.set_color(&mut s, 1, [4, 5, 6, 255]);
        assert_eq!(e.undo.len(), 1);
        assert!(e.add_color(&mut s, [9, 9, 9, 255]));
        assert_eq!((s.palette.len(), e.primary), (3, 3));
        e.undo(&mut s);
        e.undo(&mut s);
        assert_eq!(s.palette[0], [255, 0, 0, 255]);
    }
}
