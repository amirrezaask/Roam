use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSColor, NSView, NSWindowOrderingMode};
use objc2_core_graphics::{CGColor, CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSNumber, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{
    CABasicAnimation, CAGradientLayer, CALayer, CAMediaTiming, CAMediaTimingFunction, CAShapeLayer,
    CATransaction,
};

use super::{mtm, root, tiles};

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    struct Landscape;
    unsafe impl NSObjectProtocol for Landscape {}
    impl Landscape {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool { true }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> Option<Retained<NSView>> { None }
    }
);

struct Scene {
    view: Retained<Landscape>,
    frame: NSRect,
    night: bool,
    moving: bool,
}

thread_local! {
    static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) };
}

fn color(rgb: u32) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        f64::from(rgb >> 16) / 255.0,
        f64::from((rgb >> 8) & 255) / 255.0,
        f64::from(rgb & 255) / 255.0,
        1.0,
    )
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

fn line(path: &CGMutablePath, x: f64, y: f64) {
    // SAFETY: a null transform leaves the path coordinates unchanged.
    unsafe { CGMutablePath::add_line_to_point(Some(path), std::ptr::null(), x, y) };
}

fn slope(path: &CGMutablePath, a: NSPoint, b: NSPoint, roughness: f64, seed: u32, depth: u8) {
    if depth == 0 {
        line(path, b.x, b.y);
        return;
    }
    let seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    let mid = NSPoint::new(
        (a.x + b.x) / 2.0,
        (a.y + b.y) / 2.0 + roughness * (f64::from(seed >> 16) / 32768.0 - 1.0),
    );
    slope(path, a, mid, roughness * 0.57, seed, depth - 1);
    slope(path, mid, b, roughness * 0.57, seed ^ 0x92ac31, depth - 1);
}

fn paint(view: &NSView, night: bool, moving: bool) {
    let Some(base) = view.layer() else { return };
    let bounds = view.bounds();
    let (w, h) = (bounds.size.width, bounds.size.height);
    // SAFETY: nil removes the existing layers before rebuilding the scene.
    unsafe { base.setSublayers(None) };
    let sky = CAGradientLayer::new();
    sky.setFrame(bounds);
    let haze = color(if night { 0x534773 } else { 0xffcda3 });
    let clear = haze.colorWithAlphaComponent(0.0).CGColor();
    let opaque = haze.CGColor();
    // SAFETY: CGColor is toll-free bridged to an Objective-C object, retained by the array.
    let colors = unsafe {
        let a = &*((&*clear as *const CGColor).cast::<objc2::runtime::AnyObject>());
        let b = &*((&*opaque as *const CGColor).cast::<objc2::runtime::AnyObject>());
        NSArray::<objc2::runtime::AnyObject>::from_slice(&[a, b])
    };
    // SAFETY: the array contains CGColor objects as required by CAGradientLayer.
    unsafe { sky.setColors(Some(&colors)) };
    sky.setEndPoint(NSPoint::new(0.5, 0.67));
    base.addSublayer(&sky);

    let radius = (h * 0.105).min(w * 0.045);
    let sun = CALayer::new();
    sun.setFrame(rect(
        w * 0.72 - radius,
        h * 0.33 - radius,
        2.0 * radius,
        2.0 * radius,
    ));
    sun.setCornerRadius(radius);
    let sun_color = color(if night { 0xefeaff } else { 0xfff8d4 }).CGColor();
    sun.setBackgroundColor(Some(&sun_color));
    sun.setShadowColor(Some(&sun_color));
    sun.setShadowOpacity(0.85);
    sun.setShadowRadius(radius);
    base.addSublayer(&sun);

    const RIDGES: [[u32; 13]; 5] = [
        [43, 32, 40, 23, 39, 48, 36, 47, 38, 46, 29, 39, 28],
        [51, 48, 36, 46, 50, 59, 57, 51, 60, 54, 49, 42, 55],
        [52, 48, 57, 52, 62, 69, 65, 68, 64, 59, 62, 55, 49],
        [58, 64, 61, 73, 71, 77, 82, 74, 71, 68, 61, 67, 62],
        [71, 73, 79, 80, 87, 89, 85, 81, 83, 78, 76, 71, 69],
    ];
    const DAY: [u32; 5] = [0xdba398, 0xb38fa0, 0x807e99, 0x516886, 0x2c475e];
    const DUSK: [u32; 5] = [0x625980, 0x47486f, 0x32395c, 0x222944, 0x11182c];
    for i in 0..5 {
        let path = CGMutablePath::new();
        let mut a = NSPoint::new(-w * 0.1, f64::from(RIDGES[i][0]) * h / 100.0);
        // SAFETY: the null transform preserves the supplied coordinates.
        unsafe { CGMutablePath::move_to_point(Some(&path), std::ptr::null(), a.x, a.y) };
        for (j, &height) in RIDGES[i].iter().enumerate().skip(1) {
            let b = NSPoint::new(w * (j - 1) as f64 / 10.0, f64::from(height) * h / 100.0);
            slope(
                &path,
                a,
                b,
                h * (0.045 - i as f64 * 0.006),
                (12341 * j + 527 * i) as u32,
                6,
            );
            a = b;
        }
        line(&path, 1.1 * w, h);
        line(&path, -0.1 * w, h);
        CGMutablePath::close_subpath(Some(&path));
        let layer = CAShapeLayer::new();
        let path_ref: &CGPath = &path;
        layer.setPath(Some(path_ref));
        let fill = color(if night { DUSK[i] } else { DAY[i] }).CGColor();
        layer.setFillColor(Some(&fill));
        base.addSublayer(&layer);
        if moving {
            let drift = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str(
                "transform.translation.x",
            )));
            let start = NSNumber::new_f64(-w * 0.009 * (i + 1) as f64);
            let end = NSNumber::new_f64(w * 0.009 * (i + 1) as f64);
            // SAFETY: translation values are numbers.
            unsafe {
                drift.setFromValue(Some(&start));
                drift.setToValue(Some(&end));
            }
            drift.setDuration((34 - i * 4) as f64);
            drift.setAutoreverses(true);
            drift.setRepeatCount(f32::INFINITY);
            // The named system timing function is available on all supported macOS versions.
            let timing = CAMediaTimingFunction::functionWithControlPoints(0.42, 0.0, 0.58, 1.0);
            drift.setTimingFunction(Some(&timing));
            layer.addAnimation_forKey(&drift, Some(&NSString::from_str("drift")));
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn roam_landscape(visible: bool, night: bool, moving: bool) {
    SCENE.with(|slot| {
        let mut slot = slot.borrow_mut();
        let canvas = if visible { tiles::canvas() } else { None };
        let Some(canvas) = canvas else {
            if let Some(scene) = slot.take() {
                scene.view.removeFromSuperview();
            }
            return;
        };
        let mut frame = canvas.frame();
        let height = (frame.size.height * 0.5).floor();
        let parent = root();
        if parent.isFlipped() {
            frame.origin.y += frame.size.height - height;
        }
        frame.size.height = height;
        if slot
            .as_ref()
            .is_some_and(|s| s.frame == frame && s.night == night && s.moving == moving)
        {
            return;
        }
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let scene = slot.get_or_insert_with(|| {
            let this = Landscape::alloc(mtm()).set_ivars(());
            // SAFETY: NSView's initializer consumes the allocated instance.
            let view: Retained<Landscape> = unsafe { msg_send![super(this), initWithFrame: frame] };
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                layer.setMasksToBounds(true);
                layer.setZPosition(5.0);
            }
            parent.addSubview_positioned_relativeTo(
                &view,
                NSWindowOrderingMode::Below,
                Some(&canvas),
            );
            Scene {
                view,
                frame,
                night,
                moving,
            }
        });
        scene.view.setFrame(frame);
        scene.frame = frame;
        scene.night = night;
        scene.moving = moving;
        paint(&scene.view, night, moving);
        CATransaction::commit();
    });
}
