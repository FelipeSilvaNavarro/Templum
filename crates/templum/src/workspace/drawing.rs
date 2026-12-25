//! The drawing tools: ink, texts, the eraser, undo and redo, and the layer that paints the drawings.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Context, Entity, Focusable as _, MouseButton, MouseDownEvent, Subscription,
    TestSupportExt, Window, canvas, div, px,
};
use templum_canvas::{Color, Drawing, HIT_PX, MAX_TEXT, Point, ShapeKind, Size, clean_text};

use crate::ink;

use super::remote::Deed;
use super::{Drag, INK_UNDO, Tool, Workspace};

/// Left of the text in its field (`Size::XSmall`'s padding), screen pixels.
const FIELD_PAD: f32 = 4.0;

/// A text being written on the canvas, in a field where it will be drawn.
pub(crate) struct TextEdit {
    /// The workspace it is on.
    space: String,
    /// The text edited, by its index in the space's `ink`; None for a new one.
    index: Option<usize>,
    /// Its top left corner.
    at: Point,
    /// Its font's size; its color is the tool's.
    size: f32,
    pub(super) input: Entity<TextareaState>,
    /// What the field holds, and the box it fills: kept as it is typed, so the text can be kept
    /// where there is no window to measure it.
    text: String,
    extent: Size,
    _typing: Subscription,
}

impl Workspace {
    /// The toolbar's tool; the keyboard goes back to the canvas. A wire being drawn is given up.
    pub(crate) fn set_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        let deed = match tool {
            Tool::Select | Tool::Hand => None,
            Tool::Wire => Some(Deed::Wire),
            _ => Some(Deed::Draw),
        };
        if deed.is_some_and(|deed| self.why_not(deed).is_some()) {
            return;
        }
        if matches!(self.drag, Some(Drag::Wire { .. })) {
            self.drag = None;
        }
        self.keep_text();
        self.tool = tool;
        self.menu = None;
        self.shapes_open = false;
        self.space.selected_ink = None;
        self.space.selected_wire = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn set_ink_color(&mut self, color: Color, cx: &mut Context<Self>) {
        self.ink_color = color;
        cx.notify();
    }

    /// The next strokes' width; the size of the text being written, or of the next one.
    pub(crate) fn set_ink_width(
        &mut self,
        width: ink::Width,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ink_width = width;
        if let Some(edit) = &mut self.text_edit {
            edit.size = width.text_size();
        }
        self.measure_text(window, cx);
        cx.notify();
    }

    /// A press with the Text tool: keeps the text being written, else writes one there.
    pub(crate) fn press_text(
        &mut self,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.text_edit.is_some() {
            self.finish_text(window, cx);
        } else {
            let at = self.space.canvas.camera.to_world(self.local(e.position));
            self.begin_text(at, window, cx);
        }
    }

    /// Opens a field on the text at the world point `p`, or on a new one whose first line is
    /// centered on it.
    pub(super) fn begin_text(&mut self, p: Point, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_remote() {
            return;
        }
        self.space.pristine = false;
        self.press = None;
        let index = self
            .ink_at(p)
            .filter(|i| matches!(self.space.ink[*i], Drawing::Text { .. }));
        let (at, size, text) = match index.map(|i| &self.space.ink[i]) {
            Some(Drawing::Text {
                at,
                size,
                color,
                text,
                ..
            }) => {
                self.ink_color = *color;
                if let Some(width) = (ink::Width::ALL.into_iter()).find(|w| w.text_size() == *size)
                {
                    self.ink_width = width;
                }
                (*at, *size, text.clone())
            }
            _ => {
                let size = self.ink_width.text_size();
                let top = p.y - size * ink::TEXT_LINE / 2.0;
                (Point::new(p.x, top), size, String::new())
            }
        };
        let input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx)
                .auto_grow(1, MAX_TEXT)
                .default_value(text.clone());
            // Lines end where the person ends them, as they are drawn.
            input.set_soft_wrap(false, window, cx);
            input
        });
        let typing = cx.subscribe_in(&input, window, |ws, input, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::Change)
                && let Some(edit) = ws.text_edit.as_mut().filter(|edit| edit.input == *input)
            {
                edit.text = clean_text(&input.read(cx).value());
                ws.measure_text(window, cx);
                cx.notify();
            }
        });
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            let line = text.split('\n').count() - 1;
            let end = text
                .rsplit('\n')
                .next()
                .map_or(0, |l| l.encode_utf16().count());
            input.set_cursor_position(
                gpui_kit::component::input::Position::new(line as u32, end as u32),
                window,
                cx,
            );
        });
        self.space.selected_ink = None;
        self.space.selected_wire = None;
        self.tool = Tool::Text;
        self.text_edit = Some(TextEdit {
            space: self.space.id.clone(),
            index,
            at,
            size,
            input,
            text,
            extent: Size::default(),
            _typing: typing,
        });
        self.measure_text(window, cx);
        cx.notify();
    }

    fn measure_text(&mut self, window: &Window, cx: &App) {
        if let Some(edit) = &mut self.text_edit {
            edit.extent = ink::measure(&edit.text, edit.size, &ink::text_font(cx), window);
        }
    }

    /// The field of the text being written has the keyboard.
    pub(super) fn writing(&self, window: &Window, cx: &App) -> bool {
        self.text_edit
            .as_ref()
            .is_some_and(|edit| edit.input.focus_handle(cx).is_focused(window))
    }

    /// Keeps the text being written, and gives the keyboard back to the canvas.
    pub(super) fn finish_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_text();
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// Puts the text being written among the drawings, as one undo step, and goes back to Select.
    /// A blank one is dropped, or deletes the text it was.
    pub(super) fn keep_text(&mut self) {
        let Some(edit) = self.text_edit.take() else {
            return;
        };
        self.tool = Tool::Select;
        if edit.space != self.space.id {
            return;
        }
        let text = edit.text.trim_end().to_string();
        let lines = text.split('\n').count() as f32;
        let drawing = Drawing::Text {
            at: edit.at,
            extent: Size::new(edit.extent.w, lines * edit.size * ink::TEXT_LINE),
            size: edit.size,
            color: self.ink_color,
            text,
        };
        match edit.index {
            Some(i) if self.space.ink.get(i).is_none_or(|was| *was == drawing) => {}
            Some(i) => {
                self.remember_ink();
                if drawing.is_empty() {
                    self.space.ink.remove(i);
                } else {
                    self.space.ink[i] = drawing;
                }
            }
            None if drawing.is_empty() => {}
            None => {
                self.remember_ink();
                self.space.ink.push(drawing);
            }
        }
    }

    /// The field of the text being written, over where it will be drawn.
    pub(super) fn text_field(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let edit = self.text_edit.as_ref()?;
        let camera = &self.space.view;
        let (z, at) = (camera.zoom(), camera.to_screen(edit.at));
        let size = edit.size * z;
        Some(
            div()
                .id("ink-text")
                .absolute()
                .left(px(at.x - FIELD_PAD))
                .top(px(at.y))
                // Room for the caret and the next letter: the field never scrolls sideways.
                .w(px(edit.extent.w * z + 2.0 * size + 4.0 * FIELD_PAD))
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(
                    Textarea::new(&edit.input)
                        .appearance(false)
                        .bordered(false)
                        .xsmall()
                        .font(ink::text_font(cx))
                        .text_size(px(size))
                        .line_height(px(size * ink::TEXT_LINE))
                        .text_color(ink::color_of(self.ink_color, &self.theme, false)),
                )
                .test_support(),
        )
    }

    /// The shapes pill above the toolbar, or closes it.
    pub(crate) fn toggle_shapes(&mut self, cx: &mut Context<Self>) {
        if self.why_not(Deed::Draw).is_some() {
            return;
        }
        self.shapes_open = !self.shapes_open;
        cx.notify();
    }

    pub(crate) fn pick_shape(
        &mut self,
        kind: ShapeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.last_shape = Some(kind);
        self.set_tool(Tool::Shape(kind), window, cx);
    }

    /// The topmost drawing under a world point, within the eraser's reach. None on a mirrored
    /// workspace: home's ink is painted there, never picked.
    pub(super) fn ink_at(&self, world: Point) -> Option<usize> {
        if self.on_remote() {
            return None;
        }
        let tolerance = HIT_PX / self.space.canvas.camera.zoom();
        self.space.ink.iter().rposition(|d| d.hit(world, tolerance))
    }

    /// Before a change to the drawings: the current ones go on the undo stack.
    pub(super) fn remember_ink(&mut self) {
        self.space.ink_undo.push(self.space.ink.clone());
        if self.space.ink_undo.len() > INK_UNDO {
            self.space.ink_undo.remove(0);
        }
        self.space.ink_redo.clear();
    }

    pub(crate) fn delete_ink(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.space.ink.len() {
            return;
        }
        self.remember_ink();
        self.space.ink.remove(index);
        self.space.selected_ink = None;
        cx.notify();
    }

    pub(super) fn undo_ink(&mut self, cx: &mut Context<Self>) {
        if let Some(previous) = self.space.ink_undo.pop() {
            let current = std::mem::replace(&mut self.space.ink, previous);
            self.space.ink_redo.push(current);
            self.space.selected_ink = None;
            cx.notify();
        }
    }

    pub(super) fn redo_ink(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.space.ink_redo.pop() {
            let current = std::mem::replace(&mut self.space.ink, next);
            self.space.ink_undo.push(current);
            self.space.selected_ink = None;
            cx.notify();
        }
    }

    /// Removes every drawing the eraser passes over from `from` to `to` (world points); true when
    /// any was. The first removal of a drag (`!erased_before`) takes an undo step.
    pub(super) fn erase_along(&mut self, from: Point, to: Point, erased_before: bool) -> bool {
        let tolerance = HIT_PX / self.space.canvas.camera.zoom();
        // Points along the way no farther apart than the eraser's reach: one move can cross a
        // stroke without landing near it.
        let len = (to.x - from.x).hypot(to.y - from.y);
        let steps = (len / tolerance).ceil().max(1.0) as usize;
        let along = |i: usize| {
            let t = i as f32 / steps as f32;
            Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
        };
        let hit = |d: &Drawing| (0..=steps).any(|i| d.hit(along(i), tolerance));
        if !self.space.ink.iter().any(hit) {
            return false;
        }
        if !erased_before {
            self.remember_ink();
        }
        self.space.ink.retain(|d| !hit(d));
        true
    }

    /// A press on the ink layer: starts the tool's drawing at the pointer.
    pub(crate) fn begin_ink(&mut self, e: &MouseDownEvent) {
        // A mirrored workspace is only looked at and moved around in, for now.
        if self.on_remote() {
            return;
        }
        self.space.pristine = false;
        self.press = None;
        let p = self.space.canvas.camera.to_world(self.local(e.position));
        let drawing = match self.tool {
            Tool::Pen => Drawing::Stroke {
                points: vec![p],
                width: self.ink_width.units(),
                color: self.ink_color,
                highlight: false,
            },
            Tool::Highlighter => Drawing::Stroke {
                points: vec![p],
                width: ink::HIGHLIGHTER_WIDTH,
                color: self.ink_color,
                highlight: true,
            },
            Tool::Shape(kind) => Drawing::Shape {
                kind,
                from: p,
                to: p,
                width: self.ink_width.units(),
                color: self.ink_color,
            },
            Tool::Eraser => {
                let erased = self.erase_along(p, p, false);
                self.drag = Some(Drag::Erase { erased, last: p });
                return;
            }
            Tool::Select | Tool::Hand | Tool::Wire | Tool::Text => return,
        };
        self.drag = Some(Drag::Ink(drawing));
    }

    /// The drawings, painted above the blocks. No listeners: the pointer goes through it. It
    /// reads the workspace when it paints: cloning every stroke into the closure each frame is
    /// what it avoids.
    pub(super) fn ink_layer(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let cache = self.ink_cache.clone();
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let ws = entity.read(cx);
                let live = match &ws.drag {
                    Some(Drag::Ink(d)) => Some(d),
                    _ => None,
                };
                ink::paint(
                    &ws.space.ink,
                    live,
                    ws.space.selected_ink,
                    &ws.space.view,
                    &ws.theme,
                    ws.ui,
                    bounds,
                    &mut cache.borrow_mut(),
                    window,
                );
                let texts = ink::text_lines(
                    &ws.space.ink,
                    ws.text_edit.as_ref().and_then(|edit| edit.index),
                    &ws.space.view,
                    &ws.theme,
                    &ink::text_font(cx),
                    bounds,
                    window,
                );
                for line in texts {
                    line.paint(window, cx);
                }
            },
        )
        .absolute()
        .size_full()
    }
}
