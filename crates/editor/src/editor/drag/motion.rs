//! Blocks making room for a dragged one, and it gliding in.

use crate::design::motion::{Fade, QUICK, Spring};
use crate::editor::drag::draw::{PAD, ids_union};
use crate::editor::drag::place::{Flow, Walk};
use crate::editor::view::Editor;
use crate::model::{Block, BlockId};
use gpui::*;
use rustc_hash::FxHashMap;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::Instant;

/// Where something was drawn, known once it is.
type Drawn = Rc<Cell<Option<Bounds<Pixels>>>>;

/// What a slot makes room in: the places in each flow that move down by how much, and the blocks that
/// grow by how much.
type Growth = (Vec<(Flow, usize, f32)>, Vec<(BlockId, f32)>);

/// The springs of a block drag: the blocks making room and those gliding in
/// after the drop, and the slot drawn over the page.
#[derive(Default)]
pub(crate) struct DragFx {
    /// How far each block is drawn from where it was before the drag (x, y),
    /// the frame it was last drawn in, and whether it is a dropped block
    /// gliding in.
    pub(super) moves: FxHashMap<BlockId, (Spring<2>, u64, bool)>,
    pub(super) slot: Option<(Spring<4>, Fade)>,
    /// The slot laid out in a container: fading in, and where it was drawn.
    pub(super) spacer: Option<(Fade, Drawn)>,
    /// A block's top last frame, to carry the slot along when the page scrolls.
    anchor: Option<(BlockId, Pixels)>,
    pub(super) frame: u64,
    last: Option<Instant>,
    dt: f32,
    moving: bool,
}

thread_local! {
    /// How far the blocks being prepainted are drawn from where they were
    /// before the drag; `record_bounds` takes it back off, so drops are
    /// found against that layout while the blocks slide.
    static DRAWN: Cell<(f32, f32)> = const { Cell::new((0., 0.)) };
}

/// Bounds as laid out before the drag.
pub(crate) fn undrawn(b: Bounds<Pixels>) -> Bounds<Pixels> {
    let (x, y) = DRAWN.with(Cell::get);
    Bounds { origin: point(b.origin.x - px(x), b.origin.y - px(y)), size: b.size }
}

/// Draws its child `by` from where it was before the drag, of which `laid`
/// (down) is already in the layout. Nothing is laid out again.
pub(crate) struct Shift {
    child: AnyElement,
    by: (f32, f32),
    laid: f32,
}

impl Shift {
    pub(crate) fn wrap(child: impl IntoElement, by: Option<((f32, f32), f32)>) -> AnyElement {
        match by {
            Some((by, laid)) => Shift { child: child.into_any_element(), by, laid }.into_any_element(),
            None => child.into_any_element(),
        }
    }
}

impl Element for Shift {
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
        (self.child.request_layout(window, cx), ())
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
        let (x, y) = DRAWN.with(Cell::get);
        DRAWN.with(|d| d.set((x + self.by.0, y + self.by.1)));
        window.with_element_offset(point(px(self.by.0), px(self.by.1 - self.laid)), |window| {
            self.child.prepaint(window, cx)
        });
        DRAWN.with(|d| d.set((x, y)));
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
        self.child.paint(window, cx);
    }
}

impl Editor {
    /// A slot `h` tall laid out in `p`: what grows and moves down with it,
    /// up to the page's rows. A grid grows only by what its column now
    /// passes its tallest by.
    pub(super) fn growth(&self, p: BlockId, h: f32) -> Growth {
        let (mut grow, mut grown) = (vec![], vec![(p, h)]);
        let mut cur = p;
        while let Some((flow, i)) = self.place_of(cur) {
            grow.push((flow, i, h));
            let Flow::In(up) = flow else { break };
            grown.push((up, h));
            cur = up;
        }
        (grow, grown)
    }

    /// How far the block at `ix` of `flow` is drawn from where it was before
    /// the drag, making room, and how much of that is in its layout.
    pub(super) fn room(&self, flow: Flow, ix: usize) -> (f32, f32) {
        let Some(d) = self.block_drag.as_ref().filter(|d| d.started) else { return (0., 0.) };
        let Some(land) = &d.land else { return (0., 0.) };
        let (h, l) = (d.pitch, land.run);
        let (mut want, mut laid) = (0., 0.);
        match d.from_run {
            Some(f) if f.flow == flow && l.flow == flow => {
                if l.at >= f.end && ix >= f.end && ix < l.at {
                    want = -h;
                } else if l.at <= f.at && ix >= l.at && ix < f.at {
                    want = h;
                }
            }
            f => {
                // Taken from the page's rows: those below close up.
                if f.is_some_and(|f| f.flow == flow && flow == Flow::Rows && ix >= f.end) {
                    want -= h;
                }
                if l.flow == flow && ix >= l.at {
                    want += h;
                    if land.rect.is_none() {
                        laid += h;
                    }
                }
            }
        }
        for &(gf, gi, g) in &land.grow {
            if gf == flow && ix > gi {
                want += g;
                laid += g;
            }
        }
        (want, laid)
    }

    /// Whether block `id` is a dropped block gliding into its place.
    pub(crate) fn gliding(&self, id: BlockId) -> bool {
        self.drag_fx.borrow().moves.get(&id).is_some_and(|m| m.2)
    }

    /// How the block at `ix` of `flow` is drawn moved this frame (stepping
    /// its spring): None where it is drawn as laid out. `id` is the block,
    /// or the dropped block it glides in with.
    pub(crate) fn drawn_shift(&self, flow: Flow, ix: usize, id: BlockId) -> Option<((f32, f32), f32)> {
        let dragging = self.block_drag.as_ref().is_some_and(|d| d.started);
        let mut fx = self.drag_fx.borrow_mut();
        let fx = &mut *fx;
        if fx.moves.is_empty() && !dragging {
            return None;
        }
        let (want, laid) = self.room(flow, ix);
        let (frame, dt) = (fx.frame, fx.dt);
        if !dragging && !fx.moves.contains_key(&id) {
            return None;
        }
        let m = fx.moves.entry(id).or_insert((Spring::new([0., want]), frame, false));
        if !m.2 {
            m.0.target = [0., want];
            // Off screen last frame: in place at once.
            if m.1 + 1 < frame {
                m.0 = Spring::new([0., want]);
            }
        }
        let mut moving = false;
        if m.1 != frame {
            m.1 = frame;
            moving = m.0.step(dt);
        }
        let p = m.0.p;
        fx.moving |= moving;
        (p != [0.; 2] || laid != 0.).then_some(((p[0], p[1]), if m.2 { 0. } else { laid }))
    }

    /// Where the slot opens in `flow` when it is laid out there: before the
    /// first block from this index on.
    pub(crate) fn drag_slot_at(&self, flow: Flow) -> Option<usize> {
        let l = self.block_drag.as_ref().filter(|d| d.started)?.land.as_ref()?;
        (l.run.flow == flow && l.rect.is_none()).then_some(l.run.at)
    }

    /// The slot laid out in a container: the margin above, then grey, as
    /// tall as the moved blocks.
    pub(crate) fn slot_el(&self) -> AnyElement {
        let Some(d) = self.block_drag.as_ref() else { return div().into_any_element() };
        let mut fx = self.drag_fx.borrow_mut();
        let (a, at) = fx.spacer.get_or_insert_with(|| (QUICK.from(0., 1.), Rc::new(Cell::new(None)))).clone();
        let h = d.size.height;
        div()
            .pt(px(d.pitch) - h)
            .child(
                div().h(h).relative().child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(px(-PAD))
                        .right(px(-PAD))
                        .rounded(px(crate::design::radius::ROW))
                        .bg(crate::theme::Theme::drop_slot().opacity(a.unit()))
                        .child(canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).size_full()),
                ),
            )
            .into_any_element()
    }

    /// Steps the slot's springs once a frame, before the page is drawn, and
    /// lets settled blocks go.
    pub(crate) fn tick_drag_fx(&mut self, window: &mut Window) {
        let started = self.block_drag.as_ref().filter(|d| d.started);
        // The slot over the page; with no drop, the place the blocks left.
        let target = started.and_then(|d| match &d.land {
            Some(l) => l.rect,
            None if d.drop.is_none() => {
                let bb = self.block_bounds.borrow();
                let w = Walk { bb: &bb, ids: &HashSet::new(), p: d.at };
                let index: rustc_hash::FxHashMap<BlockId, &Block> =
                    d.ids.iter().filter_map(|id| Some((*id, self.core.block(*id)?))).collect();
                ids_union(&w, &index, &d.ids).map(|b| Bounds {
                    origin: point(b.left() - px(PAD), b.top()),
                    size: size(b.size.width + px(2. * PAD), b.size.height),
                })
            }
            None => None,
        });
        let spacer = started.and_then(|d| d.land.as_ref()).is_some_and(|l| l.rect.is_none());
        let anchor = started
            .and_then(|d| d.drop.as_ref().map(|x| x.target).or(d.ids.first().copied()))
            .and_then(|id| Some((id, self.block_bounds.borrow().get(&id)?.top())));
        let fx = self.drag_fx.get_mut();
        let now = crate::design::motion::now();
        fx.dt = fx.last.replace(now).map_or(1. / 120., |l| now.duration_since(l).as_secs_f32().min(0.032));
        fx.frame += 1;
        let frame = fx.frame;
        let dt = fx.dt;
        // The page scrolled: the slot goes with it.
        if let (Some((id, top)), Some((was, then)), Some((s, _))) = (anchor, fx.anchor, &mut fx.slot)
            && id == was
        {
            s.p[1] += f32::from(top - then);
        }
        fx.anchor = anchor;
        let t = target
            .map(|r| [f32::from(r.left()), f32::from(r.top()), f32::from(r.size.width), f32::from(r.size.height)]);
        match (t, &mut fx.slot) {
            (Some(t), Some((s, a))) => {
                if a.p < 0.02 {
                    *s = Spring::new(t);
                }
                // Bounds come back rounded to the pixel as blocks slide: a
                // move under a pixel is that, not a new place.
                if t.iter().zip(s.target).any(|(a, b)| (a - b).abs() >= 1.) {
                    s.target = t;
                }
                a.to = 1.;
            }
            (Some(t), None) => fx.slot = Some((Spring::new(t), QUICK.from(0., 1.))),
            (None, Some((_, a))) => a.to = 0.,
            (None, None) => {}
        }
        let mut moving = std::mem::take(&mut fx.moving);
        if let Some((s, a)) = &mut fx.slot {
            let m = s.step(dt) | a.step(dt);
            moving |= m;
            if !m && a.to == 0. {
                fx.slot = None;
            }
        }
        if !spacer {
            fx.spacer = None;
        } else if let Some((a, _)) = &mut fx.spacer {
            moving |= a.step(dt);
        }
        let dragging = started.is_some();
        fx.moves.retain(|_, (s, seen, _)| *seen + 1 >= frame && (dragging || s.p != [0.; 2] || s.v != [0.; 2]));
        moving |= fx.moves.values().any(|(s, _, _)| s.p != s.target || s.v != [0.; 2]);
        if moving {
            window.request_animation_frame();
        } else if !dragging {
            fx.last = None;
        }
    }

    /// Whether blocks are moving or settling: only then are they drawn moved.
    pub(crate) fn drag_fx_live(&self) -> bool {
        self.block_drag.as_ref().is_some_and(|d| d.started) || !self.drag_fx.borrow().moves.is_empty()
    }

    /// Asks for another frame while a block drawn this frame still moves.
    pub(crate) fn drag_fx_moving(&self) -> bool {
        self.drag_fx.borrow().moving
    }
}
