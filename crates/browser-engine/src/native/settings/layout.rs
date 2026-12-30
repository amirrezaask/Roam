//! AppKit layout for preference sections and shortcut controls.

use super::{Object, add, frame, label, rect};
use objc2::{class, msg_send};
use objc2_foundation::{NSArray, NSRect};

fn remove(view: &Object) {
    let _: () = message![&**view, removeFromSuperview];
}

fn constrain(view: &Object, dimension: objc2::runtime::Sel, value: f64) {
    let anchor: Object = message![&**view, performSelector: dimension];
    let constraint: Object = message![&*anchor, constraintEqualToConstant: value];
    let _: () = message![&*constraint, setActive: true];
}

fn size(view: &Object, width: f64, height: f64) {
    let _: () = message![&**view, setTranslatesAutoresizingMaskIntoConstraints: false];
    constrain(view, objc2::sel!(widthAnchor), width);
    constrain(view, objc2::sel!(heightAnchor), height);
}

/// Build a stack with explicit sizes for its arranged views.
pub(super) fn stack(items: &[(Object, f64, f64)], vertical: bool, spacing: f64) -> Object {
    let stack: Object = message![class!(NSStackView), new];
    let _: () = message![&*stack, setOrientation: if vertical { 1_isize } else { 0_isize }];
    let _: () = message![&*stack, setAlignment: if vertical { 5_isize } else { 16_isize }];
    let _: () = message![&*stack, setSpacing: spacing];
    for (view, width, height) in items {
        remove(view);
        size(view, *width, *height);
        let _: () = message![&*stack, addArrangedSubview: &**view];
    }
    stack
}

/// Place a labeled grid inside a vertical stack, optionally with a heading.
pub(super) fn section(
    parent: &objc2_foundation::NSObject,
    y: f64,
    heading: Option<&str>,
    rows: &[(Object, Object)],
) -> f64 {
    if rows.is_empty() {
        return y;
    }
    let bounds: NSRect = message![parent, bounds];
    let width = (bounds.size.width - 56.0).max(480.0);
    let grid_rows: Vec<_> = rows
        .iter()
        .map(|(caption, control)| {
            remove(caption);
            remove(control);
            let _: () = message![&**caption, setTranslatesAutoresizingMaskIntoConstraints: false];
            let _: () = message![&**control, setTranslatesAutoresizingMaskIntoConstraints: false];
            let field: bool = message![&**control, isKindOfClass: class!(NSTextField)];
            let popup: bool = message![&**control, isKindOfClass: class!(NSPopUpButton)];
            if field || popup {
                let frame: NSRect = message![&**control, frame];
                constrain(
                    control,
                    objc2::sel!(widthAnchor),
                    frame.size.width.min(width - 216.0),
                );
            }
            NSArray::from_retained_slice(&[caption.clone(), control.clone()])
        })
        .collect();
    let views = NSArray::from_retained_slice(&grid_rows);
    let grid: Object = message![class!(NSGridView), gridViewWithViews: &*views];
    let _: () = message![&*grid, setColumnSpacing: 12.0_f64];
    let _: () = message![&*grid, setRowSpacing: 0.0_f64];
    let _: () = message![&*grid, setYPlacement: 4_isize];
    let _: () = message![&*grid, setXPlacement: 2_isize];
    let first: Object = message![&*grid, columnAtIndex: 0_isize];
    let _: () = message![&*first, setWidth: 204.0_f64];
    let _: () = message![&*first, setXPlacement: 3_isize];
    let second: Object = message![&*grid, columnAtIndex: 1_isize];
    let _: () = message![&*second, setWidth: width - 216.0];
    for i in 0..rows.len() {
        let row: Object = message![&*grid, rowAtIndex: i as isize];
        let _: () = message![&*row, setHeight: 34.0_f64];
        let _: () = message![&*row, setRowAlignment: 1_isize];
    }
    let grid_height = rows.len() as f64 * 34.0;
    let mut items = Vec::new();
    if let Some(heading) = heading {
        let label = label(parent, rect(0.0, 0.0, width, 22.0), heading, true);
        let font = crate::native::profiles::font(13.0, 0.3);
        let _: () = message![&*label, setFont: &*font];
        items.push((label, width, 22.0));
    }
    items.push((grid, width, grid_height));
    let stack = stack(&items, true, 4.0);
    let height = grid_height + if heading.is_some() { 26.0 } else { 0.0 };
    frame(&stack, rect(28.0, y, width, height));
    add(parent, &stack);
    height
}

pub(super) fn caption(parent: &objc2_foundation::NSObject, name: &str) -> Object {
    let caption = label(parent, rect(0.0, 0.0, 204.0, 22.0), name, false);
    let _: () = message![&*caption, setAlignment: objc2_app_kit::NSTextAlignment::Right];
    caption
}
