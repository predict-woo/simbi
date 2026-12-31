//! The element that draws a block's text with its selection and caret.

use std::{cell::RefCell, ops::Range, rc::Rc};

use fdl_core::model::BlockId;
use gpui_kit::*;

use super::{CaretStop, LayoutCache, StyledText, TextLayout, TextStyle};

const CARET_WIDTH: Pixels = px(1.5);

#[derive(Clone, Copy)]
pub(crate) struct Caret {
    pub stop: CaretStop,
    pub color: Hsla,
}

/// Text of one block. It leaves its layout in the cache for the editor to
/// place the caret and find what was clicked.
pub(crate) struct RichTextElement {
    id: BlockId,
    text: StyledText,
    style: TextStyle,
    layouts: LayoutCache,
    align: TextAlign,
    selection: Option<(Range<usize>, Hsla)>,
    composing: Option<Range<usize>>,
    caret: Option<Caret>,
    clickable: Vec<Range<usize>>,
}

impl RichTextElement {
    pub fn new(id: BlockId, text: StyledText, style: TextStyle, layouts: LayoutCache) -> Self {
        Self {
            id,
            text,
            style,
            layouts,
            align: TextAlign::Left,
            selection: None,
            composing: None,
            caret: None,
            clickable: Vec::new(),
        }
    }

    pub fn align(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }

    pub fn selection(mut self, range: Option<Range<usize>>, color: Hsla) -> Self {
        self.selection = range.map(|range| (range, color));
        self
    }

    /// Text an input method is still composing.
    pub fn composing(mut self, range: Option<Range<usize>>) -> Self {
        self.composing = range;
        self
    }

    pub fn caret(mut self, caret: Option<Caret>) -> Self {
        self.caret = caret;
        self
    }

    /// Ranges a plain click acts on, which show a pointing hand.
    pub fn clickable(mut self, ranges: Vec<Range<usize>>) -> Self {
        self.clickable = ranges;
        self
    }
}

pub(crate) struct Prepaint {
    layout: Rc<TextLayout>,
    links: Vec<Hitbox>,
}

impl Element for RichTextElement {
    /// The width the text was last shaped for, and the result.
    type RequestLayoutState = Rc<RefCell<Option<(Option<Pixels>, TextLayout)>>>;
    type PrepaintState = Option<Prepaint>;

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
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let shaped = Self::RequestLayoutState::default();
        let (text, style, state) = (self.text.clone(), self.style.clone(), shaped.clone());
        let full_width = Style { size: Size { width: relative(1.).into(), height: Length::Auto }, ..Style::default() };
        let id = window.request_measured_layout(full_width, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                AvailableSpace::MinContent | AvailableSpace::MaxContent => None,
            });
            let mut state = state.borrow_mut();
            if state.as_ref().is_none_or(|(shaped_for, _)| *shaped_for != width) {
                *state = Some((width, TextLayout::shape(&text, &style, width, window)));
            }
            let size = state.as_ref().map(|(_, layout)| layout.size()).unwrap_or_default();
            Size { width: known.width.unwrap_or(size.width), height: size.height }
        });
        (id, shaped)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaped: &mut Self::RequestLayoutState,
        window: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
        let (_, mut layout) = shaped.borrow_mut().take()?;
        layout.place(bounds, self.align);
        let layout = Rc::new(layout);
        self.layouts.borrow_mut().insert(self.id, layout.clone());
        let links = self
            .clickable
            .iter()
            .flat_map(|range| layout.boxes(range))
            .map(|bounds| window.insert_hitbox(bounds, HitboxBehavior::Normal))
            .collect();
        Some(Prepaint { layout, links })
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(Prepaint { layout, links }) = prepaint else { return };
        layout.paint_chips(window);
        if let Some((range, color)) = &self.selection {
            for bounds in layout.boxes(range) {
                window.paint_quad(fill(bounds, *color));
            }
        }
        layout.paint_text(window, cx);
        for bounds in self.composing.iter().flat_map(|range| layout.boxes(range)) {
            let line = Bounds::new(bounds.bottom_left() - point(px(0.), px(2.)), size(bounds.size.width, px(1.)));
            window.paint_quad(fill(line, self.style.color));
        }
        if let Some(caret) = self.caret {
            let mut bounds = layout.caret_bounds(caret.stop);
            bounds.size.width = CARET_WIDTH;
            window.paint_quad(fill(bounds, caret.color).corner_radii(CARET_WIDTH / 2.));
        }
        for hitbox in links {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
    }
}
