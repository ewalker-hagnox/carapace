//! Paints a terminal grid: background runs, selection, text runs per style, the cursor and the
//! IME composition. Also routes the mouse and the platform text input to the view.

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::Match;
use alacritty_terminal::vte::ansi::CursorShape;
use gpui_kit::{
    App, Bounds, ContentMask, DispatchPhase, Element, ElementId, ElementInputHandler, Entity,
    FocusHandle, Font, FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    ScrollEvent, ShapedLine, SharedString, StrikethroughStyle, Style, TextAlign, TextRun,
    UnderlineStyle, Window, fill, outline, point, px, relative, size,
};

use super::emulator::grid_size;
use super::palette::{Palette, brighten, dim};
use super::view::{CellLayout, TerminalView};

pub struct TerminalElement {
    view: Entity<TerminalView>,
    focus: FocusHandle,
    font: Font,
    font_size: Pixels,
    palette: Palette,
}

impl TerminalElement {
    pub fn new(
        view: Entity<TerminalView>,
        focus: FocusHandle,
        font: Font,
        font_size: Pixels,
        palette: Palette,
    ) -> Self {
        Self {
            view,
            focus,
            font,
            font_size,
            palette,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct TextStyle {
    color: Hsla,
    bold: bool,
    italic: bool,
    underline: bool,
    undercurl: bool,
    strike: bool,
}

struct Batch {
    row: usize,
    col: usize,
    cells: usize,
    text: String,
    style: TextStyle,
}

enum CursorPaint {
    Block(Bounds<Pixels>, Option<Box<ShapedLine>>),
    Hollow(Bounds<Pixels>),
    Bar(Bounds<Pixels>),
}

pub struct Frame {
    hitbox: Hitbox,
    rects: Vec<(Bounds<Pixels>, Hsla)>,
    texts: Vec<(Point<Pixels>, ShapedLine)>,
    cursor: Option<CursorPaint>,
    marked: Option<(Bounds<Pixels>, ShapedLine)>,
    line_height: Pixels,
}

/// A run of cells on one row sharing a color.
struct Runs {
    out: Vec<(Bounds<Pixels>, Hsla)>,
    current: Option<(usize, usize, usize, Hsla)>,
}

impl Runs {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            current: None,
        }
    }

    fn push(&mut self, row: usize, col: usize, color: Hsla, layout: &CellLayout) {
        if let Some((r, start, len, c)) = &mut self.current
            && *r == row
            && *start + *len == col
            && *c == color
        {
            *len += 1;
            return;
        }
        self.flush(layout);
        self.current = Some((row, col, 1, color));
    }

    fn flush(&mut self, layout: &CellLayout) {
        if let Some((row, col, len, color)) = self.current.take() {
            self.out.push((layout.cells(row, col, len), color));
        }
    }
}

impl CellLayout {
    fn cells(&self, row: usize, col: usize, len: usize) -> Bounds<Pixels> {
        Bounds::new(
            point(
                self.origin.x + self.cell_width * col as f32,
                self.origin.y + self.line_height * row as f32,
            ),
            size(self.cell_width * len as f32, self.line_height),
        )
    }
}

impl TerminalElement {
    fn font_for(&self, style: &TextStyle) -> Font {
        Font {
            weight: if style.bold {
                FontWeight::BOLD
            } else {
                self.font.weight
            },
            style: if style.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            },
            ..self.font.clone()
        }
    }

    fn shape(&self, text: String, style: &TextStyle, window: &Window) -> ShapedLine {
        let run = TextRun {
            len: text.len(),
            font: self.font_for(style),
            color: style.color,
            background_color: None,
            underline: (style.underline || style.undercurl).then_some(UnderlineStyle {
                thickness: px(1.),
                color: Some(style.color),
                wavy: style.undercurl,
            }),
            strikethrough: style.strike.then_some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(style.color),
            }),
        };
        window
            .text_system()
            .shape_line(SharedString::from(text), self.font_size, &[run], None)
    }

    fn build(
        &self,
        layout: &CellLayout,
        hitbox: Hitbox,
        matches: &[Match],
        window: &Window,
        cx: &App,
    ) -> Frame {
        let view = self.view.read(cx);
        let current = view.emulator.current_match();
        let term = view.emulator.term();
        let content = term.renderable_content();
        let offset = content.display_offset as i32;
        let rows = view.emulator.size().rows as usize;
        let palette = &self.palette;
        let colors = content.colors;

        let mut backgrounds = Runs::new();
        let mut selected = Runs::new();
        let mut found = Runs::new();
        let mut texts = Vec::new();
        let mut batch: Option<Batch> = None;
        let flush = |batch: &mut Option<Batch>, texts: &mut Vec<(Point<Pixels>, ShapedLine)>| {
            if let Some(b) = batch.take() {
                let origin = layout.cells(b.row, b.col, b.cells).origin;
                texts.push((origin, self.shape(b.text, &b.style, window)));
            }
        };

        for indexed in content.display_iter {
            let row = (indexed.point.line.0 + offset) as usize;
            let col = indexed.point.column.0;
            let cell = indexed.cell;
            let flags = cell.flags;
            let fg = if flags.contains(Flags::BOLD) {
                brighten(cell.fg)
            } else {
                cell.fg
            };
            let mut fg = palette.resolve(fg, colors);
            let mut bg = palette.resolve(cell.bg, colors);
            if flags.contains(Flags::DIM) {
                fg = dim(fg);
            }
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if flags.contains(Flags::HIDDEN) {
                fg = bg;
            }
            if bg != palette.background {
                backgrounds.push(row, col, bg, layout);
            }
            if let Some(m) = matches.iter().find(|m| m.contains(&indexed.point)) {
                let color = if current == Some(m) {
                    palette.search_current
                } else {
                    palette.search_match
                };
                found.push(row, col, color, layout);
            }
            if content.selection.is_some_and(|s| s.contains(indexed.point)) {
                selected.push(row, col, palette.selection, layout);
            }

            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let style = TextStyle {
                color: fg,
                bold: flags.contains(Flags::BOLD),
                italic: flags.contains(Flags::ITALIC),
                underline: flags.intersects(Flags::ALL_UNDERLINES - Flags::UNDERCURL),
                undercurl: flags.contains(Flags::UNDERCURL),
                strike: flags.contains(Flags::STRIKEOUT),
            };
            let decorated = style.underline || style.undercurl || style.strike;
            if (cell.c == ' ' || cell.c == '\t') && !decorated {
                flush(&mut batch, &mut texts);
                continue;
            }
            let wide = flags.contains(Flags::WIDE_CHAR);
            let joins = batch
                .as_ref()
                .is_some_and(|b| b.row == row && b.col + b.cells == col && b.style == style);
            if wide || !joins {
                flush(&mut batch, &mut texts);
            }
            let b = batch.get_or_insert_with(|| Batch {
                row,
                col,
                cells: 0,
                text: String::new(),
                style,
            });
            b.text.push(if cell.c == '\t' { ' ' } else { cell.c });
            if let Some(extra) = cell.zerowidth() {
                b.text.extend(extra);
            }
            b.cells += if wide { 2 } else { 1 };
            if wide {
                flush(&mut batch, &mut texts);
            }
        }
        flush(&mut batch, &mut texts);
        backgrounds.flush(layout);
        selected.flush(layout);
        found.flush(layout);
        let mut rects = backgrounds.out;
        rects.extend(found.out);
        rects.extend(selected.out);

        let cursor = self.cursor(view, layout, offset, rows, window);
        let marked = view.marked.as_ref().filter(|m| !m.is_empty()).map(|m| {
            let cursor = term.grid().cursor.point;
            let row = (cursor.line.0 + offset).clamp(0, rows as i32 - 1) as usize;
            let style = TextStyle {
                color: palette.foreground,
                bold: false,
                italic: false,
                underline: true,
                undercurl: false,
                strike: false,
            };
            let line = self.shape(m.clone(), &style, window);
            let mut bounds = layout.cells(row, cursor.column.0, 1);
            bounds.size.width = line.width.max(layout.cell_width);
            (bounds, line)
        });

        Frame {
            hitbox,
            rects,
            texts,
            cursor,
            marked,
            line_height: layout.line_height,
        }
    }

    fn cursor(
        &self,
        view: &TerminalView,
        layout: &CellLayout,
        offset: i32,
        rows: usize,
        window: &Window,
    ) -> Option<CursorPaint> {
        let term = view.emulator.term();
        let content = term.renderable_content();
        let cursor = content.cursor;
        if cursor.shape == CursorShape::Hidden || !view.shows_cursor() {
            return None;
        }
        let row = cursor.point.line.0 + offset;
        if row < 0 || row as usize >= rows {
            return None;
        }
        let focused = self.focus.is_focused(window);
        if focused && term.cursor_style().blinking && !view.blink_on {
            return None;
        }
        let cell = &term.grid()[cursor.point];
        let width = if cell.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        let bounds = layout.cells(row as usize, cursor.point.column.0, width);
        if !focused || cursor.shape == CursorShape::HollowBlock {
            return Some(CursorPaint::Hollow(bounds));
        }
        Some(match cursor.shape {
            CursorShape::Beam => {
                CursorPaint::Bar(Bounds::new(bounds.origin, size(px(2.), bounds.size.height)))
            }
            CursorShape::Underline => CursorPaint::Bar(Bounds::new(
                point(
                    bounds.origin.x,
                    bounds.origin.y + bounds.size.height - px(2.),
                ),
                size(bounds.size.width, px(2.)),
            )),
            _ => {
                let glyph = (cell.c != ' ' && !cell.flags.contains(Flags::HIDDEN)).then(|| {
                    let style = TextStyle {
                        color: self.palette.cursor_accent,
                        bold: cell.flags.contains(Flags::BOLD),
                        italic: cell.flags.contains(Flags::ITALIC),
                        underline: false,
                        undercurl: false,
                        strike: false,
                    };
                    Box::new(self.shape(cell.c.to_string(), &style, window))
                });
                CursorPaint::Block(bounds, glyph)
            }
        })
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let text_system = window.text_system().clone();
        let font_id = text_system.resolve_font(&self.font);
        let cell_width = text_system
            .advance(font_id, self.font_size, 'm')
            .map(|s| s.width)
            .unwrap_or(self.font_size * 0.6);
        let line_height = (self.font_size * 1.2).round();
        let layout = CellLayout {
            origin: bounds.origin,
            cell_width,
            line_height,
        };
        let grid = grid_size(
            bounds.size.width.into(),
            bounds.size.height.into(),
            cell_width.into(),
            line_height.into(),
        );
        let matches = self.view.update(cx, |view, _| {
            view.set_layout(layout.clone(), grid);
            view.emulator.visible_matches()
        });
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.build(&layout, hitbox, &matches, window, cx)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for (rect, color) in &frame.rects {
                window.paint_quad(fill(*rect, *color));
            }
            for (origin, line) in &frame.texts {
                let _ = line.paint(
                    *origin,
                    frame.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            match &frame.cursor {
                Some(CursorPaint::Block(rect, glyph)) => {
                    window.paint_quad(fill(*rect, self.palette.cursor));
                    if let Some(glyph) = glyph {
                        let _ = glyph.paint(
                            rect.origin,
                            frame.line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                }
                Some(CursorPaint::Hollow(rect)) => {
                    window.paint_quad(outline(
                        *rect,
                        self.palette.cursor,
                        gpui_kit::BorderStyle::Solid,
                    ));
                }
                Some(CursorPaint::Bar(rect)) => {
                    window.paint_quad(fill(*rect, self.palette.cursor));
                }
                None => {}
            }
            if let Some((rect, line)) = &frame.marked {
                window.paint_quad(fill(*rect, self.palette.background));
                let _ = line.paint(
                    rect.origin,
                    frame.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        });

        window.handle_input(
            &self.focus,
            ElementInputHandler::new(bounds, self.view.clone()),
            cx,
        );
        self.listen(&frame.hitbox, window);
    }
}

impl TerminalElement {
    fn listen(&self, hitbox: &Hitbox, window: &mut Window) {
        let (view, focus, hit) = (self.view.clone(), self.focus.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hit.is_hovered(window) {
                window.focus(&focus, cx);
                if view.update(cx, |v, cx| v.mouse_down(e, cx)) {
                    cx.stop_propagation();
                }
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.mouse_move(e, cx));
            }
        });
        let view = self.view.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                view.update(cx, |v, cx| v.mouse_up(e, cx));
            }
        });
        let (view, hit) = (self.view.clone(), hitbox.clone());
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && hit.is_hovered(window) {
                view.update(cx, |v, cx| v.scroll(e, cx));
                cx.stop_propagation();
            }
        });
    }
}

/// The viewport cell under `position`, and whether it is in the cell's right half.
pub fn cell_at(layout: &CellLayout, position: Point<Pixels>) -> (usize, usize, bool) {
    let x: f32 = ((position.x - layout.origin.x) / layout.cell_width).max(0.);
    let y: f32 = ((position.y - layout.origin.y) / layout.line_height).max(0.);
    (y.floor() as usize, x.floor() as usize, x.fract() > 0.5)
}
