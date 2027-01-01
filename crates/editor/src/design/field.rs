//! Form fields (shadcn's `Input`, `SelectTrigger`, `Textarea`, `Label`): the box a text input or a
//! value sits in. The text editing itself stays with the caller's input (`crate::input`); these draw
//! its box.
//!
//! ```ignore
//! Field::new("title").focused(editing).child(input)
//! ```

use super::base::{element, label, under};
use super::{color, geo, shadow};
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FieldSize {
    /// h-9: forms and dialogs.
    Default,
    /// h-8: a search box in a menu, a value in a panel line.
    Sm,
}

/// A one-line field: `input` hairline with shadow-xs, `rounded-md`, px-2.5 (white in the light look,
/// `input/30` in the dark). With the keyboard in it (`focused`), a `ring` edge and a 3pt `ring/50`
/// halo.
#[derive(IntoElement)]
pub(crate) struct Field {
    base: Stateful<Div>,
    size: FieldSize,
    focused: bool,
    children: Vec<AnyElement>,
}
element!(Field);
impl ParentElement for Field {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements)
    }
}

impl Field {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Field { base: div().id(id), size: FieldSize::Default, focused: false, children: vec![] }
    }
    pub(crate) fn sized(mut self, s: FieldSize) -> Self {
        self.size = s;
        self
    }
    /// The keyboard is in it.
    pub(crate) fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }
}

impl RenderOnce for Field {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        let h = match self.size {
            FieldSize::Default => g.field_h,
            FieldSize::Sm => g.field_sm_h,
        };
        let r = match self.size {
            FieldSize::Default => g.field_r,
            FieldSize::Sm => g.field_sm_r,
        };
        let (focused, children) = (self.focused, self.children);
        let slot = Slot::default();
        Scoped(
            slot.clone(),
            under(self.base, |d| {
                let d = d
                    .flex_none()
                    .h(px(h))
                    .px(px(g.field_px))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(r))
                    .border_1()
                    .text_size(px(g.text))
                    .text_color(color::foreground())
                    .bg(color::field());
                // a text field takes the I-beam over its whole box, its padding too, not only over the text inside
                edge(d, r, focused, &slot).cursor(CursorStyle::IBeam).children(children)
            })
            .into_any_element(),
        )
    }
}

/// A field's edge (corners `r`): `ring` and a 3pt `ring/50` halo with the keyboard in it, else `input` with shadow-xs.
/// The halo is the focus ring's hollow band, not a spread shadow: GPUI paints a shadow under the
/// whole box, and the dark field's `input/30` would let it through.
fn edge(mut d: Stateful<Div>, r: f32, focused: bool, slot: &Slot) -> Stateful<Div> {
    if !focused {
        return held(d.border_color(color::input()).shadow(shadow::xs()), r, slot.clone());
    }
    let positioned = d.style().position.is_some();
    d.border_color(color::ring()).when(!positioned, |d| d.relative()).child(super::focus::halo(
        r,
        true,
        color::focus_ring(),
        super::focus::RING_W,
    ))
}

/// A field its caller didn't mark `.focused`: the same edge and halo while the text input inside it
/// has the focus (shadcn puts `focus-visible:` on the input itself, so every field rings, its caller
/// tracking the focus or not). The input (`crate::input::TextField`) leaves its focus in the field's
/// `slot` as it renders inside it (`note_input`); the ring is painted over the field's own edge.
fn held(mut d: Stateful<Div>, r: f32, slot: Slot) -> Stateful<Div> {
    let positioned = d.style().position.is_some();
    d.when(!positioned, |d| d.relative()).child(
        canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                if !slot.borrow().as_ref().and_then(|h| h.upgrade()).is_some_and(|h| h.is_focused(window)) {
                    return;
                }
                // `b` is inside the 1pt border
                let (w, edge) = (super::focus::RING_W, b.dilate(px(1.)));
                window.paint_quad(quad(edge, px(r), transparent_black(), px(1.), color::ring(), BorderStyle::Solid));
                window.paint_quad(quad(
                    edge.dilate(px(w)),
                    px(r + w),
                    transparent_black(),
                    px(w),
                    color::focus_ring(),
                    BorderStyle::Solid,
                ));
            },
        )
        .absolute()
        .inset_0(),
    )
}

/// Where a field's text input leaves its focus handle.
type Slot = std::rc::Rc<std::cell::RefCell<Option<WeakFocusHandle>>>;
thread_local! {
    /// The fields being laid out around the current element, innermost last.
    static FIELDS: std::cell::RefCell<Vec<Slot>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A text input rendering: the field it is laid out in (if any) rings while it has the focus.
pub(crate) fn note_input(focus: &FocusHandle) {
    FIELDS.with(|f| {
        if let Some(s) = f.borrow().last() {
            *s.borrow_mut() = Some(focus.downgrade())
        }
    });
}

/// A field's box, laid out with its slot on top of `FIELDS` (the input inside renders then).
struct Scoped(Slot, AnyElement);
impl Element for Scoped {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        FIELDS.with(|f| f.borrow_mut().push(self.0.clone()));
        let id = self.1.request_layout(window, cx);
        FIELDS.with(|f| f.borrow_mut().pop());
        (id, ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.1.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.1.paint(window, cx)
    }
}

/// A box that holds more than a line (`Textarea`: `rounded-md`, px-2.5 py-2, at least 64 tall).
#[derive(IntoElement)]
pub(crate) struct Textarea {
    base: Stateful<Div>,
    focused: bool,
}
element!(Textarea, parent);
impl Textarea {
    pub(crate) fn new(id: impl Into<ElementId>) -> Self {
        Textarea { base: div().id(id), focused: false }
    }
    pub(crate) fn focused(mut self, on: bool) -> Self {
        self.focused = on;
        self
    }
}
impl RenderOnce for Textarea {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let (g, focused) = (geo(), self.focused);
        let slot = Slot::default();
        Scoped(
            slot.clone(),
            under(self.base, |d| {
                let d = d
                    .min_h(px(64.))
                    .px(px(g.area_px))
                    .py(px(g.area_py))
                    .rounded(px(g.area_r))
                    .bg(color::field())
                    .border_1()
                    .text_size(px(g.text))
                    .text_color(color::foreground());
                edge(d, g.area_r, focused, &slot)
            })
            .into_any_element(),
        )
    }
}

/// A field's label (`Label`: text-sm `leading-none`, `foreground`), `label_gap` above its control.
#[derive(IntoElement)]
pub(crate) struct Label {
    text: SharedString,
}
impl Label {
    pub(crate) fn new(text: impl Into<SharedString>) -> Self {
        Label { text: text.into() }
    }
}
impl RenderOnce for Label {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let g = geo();
        div()
            .flex_none()
            .whitespace_nowrap()
            .text_size(px(g.text))
            .text_color(color::foreground())
            .line_height(px(g.text))
            .child(label(self.text))
    }
}
