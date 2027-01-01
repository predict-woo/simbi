//! How the panel comes and goes: out of the item and back into it.

use std::time::Duration;

use objc2::rc::Retained;
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_foundation::{NSNumber, NSString, NSValue, ns_string};
use objc2_quartz_core::{
    CABasicAnimation, CALayer, CAMediaTiming as _, CAMediaTimingFunction, CATransaction, CATransform3D,
    CATransform3DIdentity, NSValueCATransform3DAdditions as _,
};

/// Fast at first, and then ever slower without going too far.
const GROWING: Duration = Duration::from_millis(450);
/// The panel can be read long before it has its full size.
const APPEARING: Duration = Duration::from_millis(200);
pub const SHRINKING: Duration = Duration::from_millis(180);

/// How large the panel is when nothing shows of it, next to its full size.
const SMALLEST: f64 = 0.08;

/// Shows the layer, which grows out of `origin`, a point within it.
pub(crate) fn grow(layer: &CALayer, origin: CGPoint, reduced: bool) {
    // The Mac has to know the layer before it moves. Otherwise it would start with the end.
    CATransaction::flush();
    let slowing_down = CAMediaTimingFunction::functionWithControlPoints(0.16, 1., 0.3, 1.);
    if !reduced {
        let small = transform_value(shrunk(layer.bounds().size, layer.anchorPoint(), origin));
        // SAFETY: a constant of Core Animation.
        let full = transform_value(unsafe { CATransform3DIdentity });
        animate(layer, ns_string!("transform"), &small, &full, GROWING, &slowing_down);
    }
    animate(layer, ns_string!("opacity"), &NSNumber::new_f32(0.), &NSNumber::new_f32(1.), APPEARING, &slowing_down);
    layer.setOpacity(1.);
}

/// The opposite, from wherever the layer is right now. It takes [`SHRINKING`].
pub(crate) fn shrink(layer: &CALayer, origin: CGPoint, reduced: bool) {
    let speeding_up = CAMediaTimingFunction::functionWithControlPoints(0.4, 0., 0.8, 0.8);
    // SAFETY: the copy of the layer is only looked at.
    let now = unsafe { layer.presentationLayer() };
    let (transform, opacity) = now.map_or((layer.transform(), 1.), |now| (now.transform(), now.opacity()));
    if !reduced {
        let small = transform_value(shrunk(layer.bounds().size, layer.anchorPoint(), origin));
        animate(layer, ns_string!("transform"), &transform_value(transform), &small, SHRINKING, &speeding_up);
    }
    let (now, gone) = (NSNumber::new_f32(opacity), NSNumber::new_f32(0.));
    animate(layer, ns_string!("opacity"), &now, &gone, SHRINKING, &speeding_up);
    layer.setOpacity(0.);
}

/// Another one with the same `key` ends here.
fn animate(
    layer: &CALayer,
    key: &NSString,
    from: &NSValue,
    to: &NSValue,
    duration: Duration,
    timing: &CAMediaTimingFunction,
) {
    let animation = CABasicAnimation::animationWithKeyPath(Some(key));
    // SAFETY: the callers pass values of the type that the property has.
    unsafe {
        animation.setFromValue(Some(from));
        animation.setToValue(Some(to));
    }
    animation.setDuration(duration.as_secs_f64());
    animation.setTimingFunction(Some(timing));
    layer.addAnimation_forKey(&animation, Some(key));
}

fn transform_value(transform: CATransform3D) -> Retained<NSValue> {
    // SAFETY: a value can be made of any transform.
    unsafe { NSValue::valueWithCATransform3D(transform) }
}

/// What makes a layer of this size small without moving `origin`. Layers are scaled around their
/// anchor, which is given as a share of their size.
fn shrunk(size: CGSize, anchor: CGPoint, origin: CGPoint) -> CATransform3D {
    let moved = |origin: f64, side: f64, anchor: f64| (origin - anchor * side) * (1. - SMALLEST);
    CATransform3D {
        m11: SMALLEST,
        m22: SMALLEST,
        m41: moved(origin.x, size.width, anchor.x),
        m42: moved(origin.y, size.height, anchor.y),
        // SAFETY: a constant of Core Animation.
        ..unsafe { CATransform3DIdentity }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_shrinks_towards_the_item_wherever_its_layer_is_anchored() {
        let (size, origin) = (CGSize::new(400., 500.), CGPoint::new(150., 480.));
        for anchor in [CGPoint::new(0., 0.), CGPoint::new(0.5, 0.5)] {
            let small = shrunk(size, anchor, origin);
            let place = |x: f64, y: f64| {
                let (left, bottom) = (anchor.x * size.width, anchor.y * size.height);
                ((x - left) * small.m11 + left + small.m41, (y - bottom) * small.m22 + bottom + small.m42)
            };
            let (x, y) = place(origin.x, origin.y);
            assert!((x - origin.x).abs() < 1e-9 && (y - origin.y).abs() < 1e-9, "the origin stays");
            let (left, right) = (place(0., 0.).0, place(size.width, 0.).0);
            assert!((right - left - size.width * SMALLEST).abs() < 1e-9);
        }
    }
}
