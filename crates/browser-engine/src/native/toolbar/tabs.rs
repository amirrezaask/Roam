//! A horizontally scrolling collection of native tab items.
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBezierPath, NSCollectionView, NSCollectionViewDataSource, NSCollectionViewDelegate,
    NSCollectionViewDelegateFlowLayout, NSCollectionViewDropOperation, NSCollectionViewFlowLayout,
    NSCollectionViewItem, NSCollectionViewLayout, NSCollectionViewScrollDirection,
    NSCollectionViewScrollPosition, NSColor, NSDragOperation, NSDraggingInfo, NSEvent,
    NSImageScaling, NSImageView, NSIndexPathNSCollectionViewAdditions, NSLineBreakMode,
    NSPasteboardItem, NSPasteboardWriting, NSScrollView, NSScrollerStyle, NSTextField, NSView,
};
use objc2_foundation::{
    NSArray, NSEdgeInsets, NSIndexPath, NSIndexSet, NSObjectProtocol, NSRect, NSSet, NSSize,
};
use serde_json::Value;

use super::{ToolbarTarget, emit, font, mtm, num, rect, string, symbol, txt};

const HEIGHT: f64 = 32.0;
const MIN_TAB: f64 = 116.0;
const MAX_TAB: f64 = 280.0;

#[derive(Default)]
struct SourceState {
    items: RefCell<Vec<Value>>,
    widths: RefCell<Vec<f64>>,
    usage: RefCell<Value>,
    selected: Cell<Option<usize>>,
    dragging: Cell<Option<usize>>,
    updating: Cell<bool>,
}

#[derive(Default)]
struct SurfaceState {
    key: Cell<i64>,
    header: Cell<bool>,
    selected: Cell<bool>,
}

define_class!(
    // SAFETY: AppKit owns these views and invokes their methods on the main thread.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SurfaceState]
    struct TabSurface;

    impl TabSurface {
        #[unsafe(method(drawRect:))]
        fn draw(&self, _dirty: NSRect) {
            let b = self.bounds();
            if self.ivars().selected.get() {
                let fill = NSColor::labelColor().colorWithAlphaComponent(0.13);
                fill.setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                    rect(2.0, 2.0, b.size.width - 4.0, b.size.height - 4.0),
                    12.0,
                    12.0,
                ).fill();
            } else {
                let line = NSColor::separatorColor().colorWithAlphaComponent(0.55);
                line.setFill();
                NSBezierPath::bezierPathWithRect(rect(b.size.width - 1.0, 9.0, 1.0, 14.0)).fill();
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn context(&self, _event: &NSEvent) {
            emit(if self.ivars().header.get() { 109 } else { 97 },
                 self.ivars().key.get() as f32, 0.0);
        }
    }
);

define_class!(
    // SAFETY: Data source and delegate callbacks use the snapshot owned by this object.
    #[unsafe(super(objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SourceState]
    struct TabSource;

    unsafe impl NSObjectProtocol for TabSource {}
    unsafe impl NSCollectionViewDataSource for TabSource {
        #[unsafe(method(collectionView:numberOfItemsInSection:))]
        fn count(&self, _: &NSCollectionView, _: isize) -> isize {
            self.ivars().items.borrow().len() as isize
        }

        #[unsafe(method_id(collectionView:itemForRepresentedObjectAtIndexPath:))]
        fn item(
            &self,
            collection: &NSCollectionView,
            path: &NSIndexPath,
        ) -> Retained<NSCollectionViewItem> {
            let item = collection.makeItemWithIdentifier_forIndexPath(&string("RoamTab"), path);
            let index = path.item() as usize;
            let data = self.ivars().items.borrow().get(index).cloned();
            if let Some(data) = data {
                let width = self
                    .ivars()
                    .widths
                    .borrow()
                    .get(index)
                    .copied()
                    .unwrap_or(MIN_TAB);
                let surface = item
                    .viewIfLoaded()
                    .and_then(|v| v.downcast::<TabSurface>().ok())
                    .unwrap_or_else(|| {
                        let this = TabSurface::alloc(mtm()).set_ivars(SurfaceState::default());
                        // SAFETY: NSView initializes the allocated subclass.
                        let v: Retained<TabSurface> = unsafe {
                            msg_send![super(this), initWithFrame: rect(0.0, 0.0, width, HEIGHT)]
                        };
                        item.setView(&v);
                        v
                    });
                surface.configure(&data, width, &self.ivars().usage.borrow());
            }
            item
        }
    }

    unsafe impl NSCollectionViewDelegate for TabSource {
        #[unsafe(method(collectionView:didSelectItemsAtIndexPaths:))]
        fn selected(&self, _: &NSCollectionView, paths: &NSSet<NSIndexPath>) {
            if self.ivars().updating.get() {
                return;
            }
            if let Some(path) = paths.anyObject()
                && let Some(item) = self.ivars().items.borrow().get(path.item() as usize)
            {
                emit(
                    if num(item, 7) > 0.0 { 99 } else { 96 },
                    num(item, 0) as f32,
                    0.0,
                );
            }
        }

        #[unsafe(method(collectionView:canDragItemsAtIndexPaths:withEvent:))]
        fn can_drag(&self, _: &NSCollectionView, paths: &NSSet<NSIndexPath>, _: &NSEvent) -> bool {
            paths.count() == 1
                && paths.anyObject().is_some_and(|p| {
                    self.ivars()
                        .items
                        .borrow()
                        .get(p.item() as usize)
                        .is_some_and(|t| num(t, 7) == 0.0)
                })
        }

        #[unsafe(method_id(collectionView:pasteboardWriterForItemAtIndexPath:))]
        fn writer(
            &self,
            _: &NSCollectionView,
            path: &NSIndexPath,
        ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            self.write_item(path)
        }

        #[unsafe(method(collectionView:validateDrop:proposedIndexPath:dropOperation:))]
        unsafe fn validate_drop(
            &self,
            collection: &NSCollectionView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            _: &mut Retained<NSIndexPath>,
            operation: NonNull<NSCollectionViewDropOperation>,
        ) -> NSDragOperation {
            let source = info.draggingSource();
            let local = source.as_ref().is_some_and(|s| {
                std::ptr::eq(
                    &**s as *const _ as *const (),
                    collection as *const _ as *const (),
                )
            });
            if local && self.ivars().dragging.get().is_some() {
                // SAFETY: AppKit supplies a writable drop-operation pointer.
                unsafe {
                    *operation.as_ptr() = NSCollectionViewDropOperation::Before;
                }
                NSDragOperation::Move
            } else {
                NSDragOperation::None
            }
        }

        #[unsafe(method(collectionView:acceptDrop:indexPath:dropOperation:))]
        fn accept_drop(
            &self,
            _: &NSCollectionView,
            _: &ProtocolObject<dyn NSDraggingInfo>,
            path: &NSIndexPath,
            _: NSCollectionViewDropOperation,
        ) -> bool {
            self.finish_drop(path)
        }
    }

    unsafe impl NSCollectionViewDelegateFlowLayout for TabSource {
        #[unsafe(method(collectionView:layout:sizeForItemAtIndexPath:))]
        fn item_size(
            &self,
            _: &NSCollectionView,
            _: &NSCollectionViewLayout,
            path: &NSIndexPath,
        ) -> NSSize {
            NSSize::new(
                self.ivars()
                    .widths
                    .borrow()
                    .get(path.item() as usize)
                    .copied()
                    .unwrap_or(MIN_TAB),
                HEIGHT,
            )
        }
    }
);

define_class!(
    // SAFETY: The scroll view retains its document view and its source for their entire lifetime.
    #[unsafe(super(NSScrollView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TabsState]
    pub struct Tabs;
);

pub struct TabsState {
    source: Retained<TabSource>,
    collection: Retained<NSCollectionView>,
    layout: Retained<NSCollectionViewFlowLayout>,
    width: Cell<f64>,
}

impl TabSource {
    fn write_item(
        &self,
        path: &NSIndexPath,
    ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
        let index = path.item() as usize;
        let items = self.ivars().items.borrow();
        let item = items.get(index)?;
        if num(item, 7) > 0.0 {
            return None;
        }
        self.ivars().dragging.set(Some(index));
        let pasteboard = NSPasteboardItem::new();
        if !pasteboard
            .setString_forType(&string(&num(item, 0).to_string()), &string("com.roam.tab"))
        {
            self.ivars().dragging.set(None);
            return None;
        }
        Some(ProtocolObject::from_retained(pasteboard))
    }

    fn finish_drop(&self, path: &NSIndexPath) -> bool {
        let Some(from) = self.ivars().dragging.take() else {
            return false;
        };
        let items = self.ivars().items.borrow();
        let Some(source) = items.get(from) else {
            return false;
        };
        let before = path.item() as usize;
        let to = if before > from {
            (0..before.min(items.len()))
                .rev()
                .find(|&i| num(&items[i], 7) == 0.0)
        } else {
            (before..items.len()).find(|&i| num(&items[i], 7) == 0.0)
        };
        let Some(to) = to else { return false };
        if to != from {
            emit(149, num(source, 0) as f32, num(&items[to], 0) as f32);
        }
        true
    }
}

impl TabSurface {
    fn configure(&self, item: &Value, width: f64, usage: &Value) {
        super::super::widgets::detach_close(self.ivars().key.get(), self);
        while let Some(child) = self.subviews().lastObject() {
            child.removeFromSuperview();
        }
        let header = num(item, 7) > 0.0;
        let pinned = item.get(8).and_then(Value::as_bool).unwrap_or(false);
        self.ivars().key.set(num(item, 0) as i64);
        self.ivars().header.set(header);
        self.ivars()
            .selected
            .set(item.get(2).and_then(Value::as_bool).unwrap_or(false));
        self.setFrameSize(NSSize::new(width, HEIGHT));
        let icon = item
            .get(4)
            .and_then(Value::as_i64)
            .and_then(|id| super::super::tiles::tile_icon(id as i32))
            .or_else(|| symbol(txt(item, 3)));
        let image = NSImageView::new(mtm());
        image.setFrame(rect(
            if pinned && !header {
                (width - 16.0) / 2.0
            } else {
                10.0
            },
            8.0,
            16.0,
            16.0,
        ));
        image.setImageScaling(NSImageScaling::ScaleProportionallyDown);
        image.setImage(icon.as_deref());
        self.addSubview(&image);
        if !pinned || header {
            let title = if header {
                format!("{}  {}", txt(item, 1), num(item, 7) as usize)
            } else {
                txt(item, 1).to_owned()
            };
            let label = NSTextField::labelWithString(&string(&title), mtm());
            label.setFont(Some(&font(13.0, if header { 0.3 } else { 0.0 })));
            label.setTextColor(Some(&NSColor::labelColor()));
            label.setFrame(rect(32.0, 7.0, width - 40.0, 18.0));
            // SAFETY: A label's cell is an NSCell with standard text formatting.
            unsafe {
                let cell: Retained<objc2::runtime::AnyObject> = msg_send![&*label, cell];
                let _: () = msg_send![&*cell, setLineBreakMode: NSLineBreakMode::ByTruncatingTail];
            }
            self.addSubview(&label);
        }
        // SAFETY: NSView supports these standard accessibility and tooltip setters.
        unsafe {
            let title = string(txt(item, 1));
            let _: () = msg_send![self, setAccessibilityLabel: &*title];
            let _: () = msg_send![self, setToolTip: &*title];
        }
        if !header && !pinned {
            super::super::widgets::place_close(self, self.bounds(), item, usage);
        }
        self.setNeedsDisplay(true);
    }
}

fn widths(items: &[Value], available: f64) -> Vec<f64> {
    let fixed = |item: &Value| {
        if num(item, 7) > 0.0 {
            Some((txt(item, 1).chars().count() as f64 * 7.0 + 56.0).clamp(82.0, 190.0))
        } else if item.get(8).and_then(Value::as_bool).unwrap_or(false) {
            Some(44.0)
        } else {
            None
        }
    };
    let fixed_width: f64 = items.iter().filter_map(fixed).sum();
    let regular = items.iter().filter(|item| fixed(item).is_none()).count();
    let width = if regular == 0 {
        MIN_TAB
    } else {
        ((available - fixed_width) / regular as f64)
            .clamp(MIN_TAB, MAX_TAB)
            .floor()
    };
    items
        .iter()
        .map(|item| fixed(item).unwrap_or(width))
        .collect()
}

impl Tabs {
    pub(super) fn new(frame: NSRect, _: &ToolbarTarget) -> Retained<Self> {
        let source: Retained<TabSource> = {
            let this = TabSource::alloc(mtm()).set_ivars(SourceState::default());
            // SAFETY: NSObject initializes the source subclass.
            unsafe { msg_send![super(this), init] }
        };
        let collection = NSCollectionView::initWithFrame(
            NSCollectionView::alloc(mtm()),
            rect(0.0, 0.0, frame.size.width, HEIGHT),
        );
        let layout = NSCollectionViewFlowLayout::new(mtm());
        layout.setScrollDirection(NSCollectionViewScrollDirection::Horizontal);
        layout.setMinimumLineSpacing(0.0);
        layout.setMinimumInteritemSpacing(0.0);
        layout.setSectionInset(NSEdgeInsets {
            top: 0.0,
            left: 0.0,
            bottom: 0.0,
            right: 0.0,
        });
        collection.setCollectionViewLayout(Some(&layout));
        collection.setBackgroundColors(Some(&NSArray::from_slice(&[&*NSColor::clearColor()])));
        collection.setSelectable(true);
        collection.setAllowsEmptySelection(true);
        collection.setAllowsMultipleSelection(false);
        collection.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);
        // SAFETY: NSCollectionViewItem is the registered reusable item class.
        unsafe {
            collection.registerClass_forItemWithIdentifier(
                Some(NSCollectionViewItem::class()),
                &string("RoamTab"),
            );
        }
        collection.setDataSource(Some(ProtocolObject::from_ref(&*source)));
        collection.setDelegate(Some(ProtocolObject::from_ref(&*source)));
        let this = Self::alloc(mtm()).set_ivars(TabsState {
            source,
            collection: collection.clone(),
            layout,
            width: Cell::new(-1.0),
        });
        // SAFETY: NSScrollView initializes the allocated subclass.
        let tabs: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        tabs.setDrawsBackground(false);
        tabs.setHasVerticalScroller(false);
        tabs.setHasHorizontalScroller(true);
        tabs.setScrollerStyle(NSScrollerStyle::Overlay);
        tabs.setDocumentView(Some(&collection));
        tabs
    }

    pub(super) fn set_items(&self, items: Vec<Value>, usage: &Value) {
        let state = self.ivars();
        let width = self.bounds().size.width;
        let source = state.source.ivars();
        if *source.items.borrow() == items
            && *source.usage.borrow() == *usage
            && state.width.get() == width
        {
            return;
        }
        let old_width = state.width.get();
        let previous_key = source
            .selected
            .get()
            .and_then(|i| source.items.borrow().get(i).map(|t| num(t, 0) as i64));
        let selected = items
            .iter()
            .position(|t| t.get(2).and_then(Value::as_bool).unwrap_or(false) && num(t, 7) == 0.0);
        let selected_key = selected.and_then(|i| items.get(i).map(|t| num(t, 0) as i64));
        let widths = widths(&items, width);
        let content_width: f64 = widths.iter().sum();
        source.updating.set(true);
        source.selected.set(selected);
        *source.items.borrow_mut() = items;
        *source.widths.borrow_mut() = widths;
        *source.usage.borrow_mut() = usage.clone();
        state.width.set(width);
        state
            .collection
            .setFrameSize(NSSize::new(content_width.max(width), HEIGHT));
        state.layout.invalidateLayout();
        state.collection.reloadData();
        let selection = selected.map_or_else(NSIndexSet::new, NSIndexSet::indexSetWithIndex);
        state.collection.setSelectionIndexes(&selection);
        if (previous_key != selected_key || width != old_width)
            && let Some(index) = selected
        {
            let path = NSIndexPath::indexPathForItem_inSection(index as isize, 0);
            state.collection.scrollToItemsAtIndexPaths_scrollPosition(
                &NSSet::setWithObject(&*path),
                NSCollectionViewScrollPosition::NearestHorizontalEdge,
            );
        }
        source.updating.set(false);
    }

    pub(super) fn check(&self) -> bool {
        let s = self.ivars();
        let items = s.source.ivars().items.borrow();
        let widths = s.source.ivars().widths.borrow();
        if items.len() != widths.len() || widths.iter().any(|w| *w < 44.0) {
            return false;
        }
        let sample = vec![
            serde_json::json!([1, "Long title", true, "globe", null, false, null, 0, false]),
            serde_json::json!([2, "Pinned", false, "pin.fill", null, false, null, 0, true]),
            serde_json::json!([
                3,
                "Topic",
                false,
                "chevron.down",
                null,
                false,
                null,
                2,
                false
            ]),
        ];
        let narrow = super::tabs::widths(&sample, 150.0);
        let wide = super::tabs::widths(&sample, 600.0);
        let this = TabSurface::alloc(mtm()).set_ivars(SurfaceState::default());
        // SAFETY: NSView initializes the allocated subclass for the rendering probe.
        let surface: Retained<TabSurface> =
            unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 200.0, HEIGHT)] };
        let capture = |selected| {
            surface.ivars().selected.set(selected);
            surface.setNeedsDisplay(true);
            let bounds = surface.bounds();
            let image = surface.bitmapImageRepForCachingDisplayInRect(bounds)?;
            surface.cacheDisplayInRect_toBitmapImageRep(bounds, &image);
            Some(image)
        };
        let (Some(idle), Some(active)) = (capture(false), capture(true)) else {
            return false;
        };
        let x = active.pixelsWide() / 2;
        let y = active.pixelsHigh() / 2;
        let selection_visible = !super::equal_color(idle.colorAtX_y(x, y), active.colorAtX_y(x, y));
        let favicons_valid = items.iter().all(|item| {
            item.get(4)
                .and_then(Value::as_i64)
                .and_then(|id| super::super::tiles::tile_icon(id as i32))
                .is_none_or(|image| !image.isTemplate())
        });
        narrow == vec![MIN_TAB, 44.0, 91.0]
            && wide[0] > narrow[0]
            && wide[1..] == narrow[1..]
            && s.collection.isSelectable()
            && !s.collection.allowsMultipleSelection()
            && selection_visible
            && favicons_valid
    }
}
