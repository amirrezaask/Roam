use super::*;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSDragOperation, NSImageView, NSOutlineView, NSOutlineViewDataSource, NSOutlineViewDelegate,
    NSPasteboardItem, NSPasteboardWriting, NSScrollView,
};
use objc2_foundation::NSArray;
use std::cell::Cell;

const DRAG_TYPE: &str = "dev.roam.sidebar-row";

thread_local! {
    static SCROLL: RefCell<Option<Retained<NSScrollView>>> = const { RefCell::new(None) };
}

pub(super) fn hit(y: f32) -> Option<Option<Row>> {
    SCROLL.with(|slot| {
        let scroll = slot.borrow();
        let scroll = scroll.as_ref()?;
        let doc = scroll.documentView()?;
        let outline = doc.downcast_ref::<RailOutline>()?;
        let point = NSPoint::new(1., scroll.contentView().bounds().origin.y + f64::from(y));
        let item = outline.itemAtRow(outline.rowAtPoint(point));
        Some(item.as_deref().and_then(|item| outline.ivars().row(item)))
    })
}

struct Node {
    token: Retained<NSString>,
    row: Row,
    title: String,
    icon: Option<Retained<NSImage>>,
    children: Vec<usize>,
    open: bool,
}

#[derive(Default)]
struct OutlineState {
    nodes: Vec<Node>,
    roots: Vec<usize>,
    selected: Option<Id>,
    ready: Cell<bool>,
    source: Cell<Option<Row>>,
    drag_started: Cell<bool>,
    font: Option<Retained<NSFont>>,
    secondary: Option<Retained<NSColor>>,
}

impl OutlineState {
    fn index(&self, item: &AnyObject) -> Option<usize> {
        self.nodes.iter().position(|node| {
            std::ptr::eq(
                Retained::as_ptr(&node.token).cast::<AnyObject>(),
                item as *const AnyObject,
            )
        })
    }

    fn row(&self, item: &AnyObject) -> Option<Row> {
        self.index(item).map(|i| self.nodes[i].row)
    }

    fn children(&self, item: Option<&AnyObject>) -> &[usize] {
        match item {
            Some(item) => self.index(item).map_or(&[], |i| &self.nodes[i].children),
            None => &self.roots,
        }
    }

    fn target(&self, item: Option<&AnyObject>, child: isize) -> Option<Row> {
        if child < 0 {
            return item.and_then(|item| self.row(item));
        }
        let children = self.children(item);
        let index = children.get(child as usize).or_else(|| children.last());
        index
            .map(|&i| self.nodes[i].row)
            .or_else(|| item.and_then(|item| self.row(item)))
    }

    fn can_drop(&self, target: Row) -> bool {
        matches!(
            (self.source.get(), target),
            (Some(Row::Tab(_)), Row::Tab(_) | Row::Group(_)) | (Some(Row::Group(_)), Row::Group(_))
        ) && self.source.get() != Some(target)
    }

    fn add(&mut self, parent: Option<usize>, node: Node) -> usize {
        let i = self.nodes.len();
        self.nodes.push(node);
        if let Some(parent) = parent {
            self.nodes[parent].children.push(i);
        } else {
            self.roots.push(i);
        }
        i
    }
}

fn node(ws: &Workspace, row: Row, serial: usize) -> Option<Node> {
    let (title, icon, open) = match row {
        Row::Heading(name) => (name.to_owned(), None, false),
        Row::Tab(k) => {
            let t = &ws.tabs[ws.index(k)?];
            let icon = ws.tab_icon(t);
            let image = icon
                .favicon
                .and_then(|id| ws.side.icons.get(&id))
                .and_then(Favicon::image)
                .or_else(|| symbol(icon.symbol));
            (ws.label(t), image, false)
        }
        Row::Topic(k) => {
            let g = ws.side.topics.header(k)?;
            (
                format!("{}  {}", g.name, g.keys.len()),
                symbol("folder"),
                !g.collapsed && !g.suggested,
            )
        }
        Row::Group(k) => {
            let g = ws.group(k)?;
            (
                g.name.clone(),
                symbol(ICONS[g.icon % ICONS.len()]),
                !g.collapsed,
            )
        }
        Row::Add => ("New Group".into(), symbol("plus"), false),
        Row::Reading => {
            let count = super::super::reading::unread_count();
            let title = if count == 0 {
                "Reading List".into()
            } else {
                format!("Reading List  {count}")
            };
            (
                title,
                symbol("eyeglasses"),
                super::super::reading::expanded(),
            )
        }
        _ => return None,
    };
    Some(Node {
        token: NSString::from_str(&format!("Roam sidebar row {serial}")),
        row,
        title,
        icon,
        children: Vec::new(),
        open,
    })
}

fn append(
    state: &mut OutlineState,
    ws: &Workspace,
    row: Row,
    parent: Option<usize>,
) -> Option<usize> {
    let n = node(ws, row, state.nodes.len())?;
    Some(state.add(parent, n))
}

fn snapshot(ws: &Workspace) -> OutlineState {
    let mut state = OutlineState {
        selected: Some(ws.displayed().key),
        font: Some(ws.prefs.font(f64::from(ws.prefs.look.size))),
        secondary: Some(ws.prefs.theme().text_secondary.ns()),
        ..Default::default()
    };
    let (mut group, mut topic) = (None, None);
    for row in ws.rows() {
        match row {
            Row::Heading(_) | Row::Add => {
                group = None;
                topic = None;
                append(&mut state, ws, row, None);
            }
            Row::Reading => {
                group = None;
                topic = None;
                let parent = append(&mut state, ws, row, None);
                for (id, title, read) in super::super::reading::items() {
                    let serial = state.nodes.len();
                    state.add(
                        parent,
                        Node {
                            token: NSString::from_str(&format!("Roam sidebar row {serial}")),
                            row: Row::ReadingItem(id),
                            title,
                            icon: symbol(if read { "doc.text" } else { "circle.fill" }),
                            children: Vec::new(),
                            open: false,
                        },
                    );
                }
            }
            Row::Group(k) => {
                topic = None;
                group = append(&mut state, ws, row, None);
                if ws.group(k).is_some_and(|g| g.collapsed) {
                    for t in ws.tabs.iter().filter(|t| t.group == Some(k) && !t.pinned) {
                        append(&mut state, ws, Row::Tab(t.key), group);
                    }
                }
            }
            Row::Topic(k) => {
                topic = append(&mut state, ws, row, group);
                if let Some(g) = ws.side.topics.header(k)
                    && (g.collapsed || g.suggested)
                {
                    for &key in &g.keys {
                        append(&mut state, ws, Row::Tab(key), topic);
                    }
                }
            }
            Row::Tab(k) => {
                if !ws.side.topics.containing(k).is_some_and(|g| {
                    topic.is_some_and(|i| state.nodes[i].row == Row::Topic(g.keys[0]))
                }) {
                    topic = None;
                }
                append(&mut state, ws, row, topic.or(group));
            }
            _ => {}
        }
    }
    state
}

fn queue(action: SidebarAction) {
    ACTIONS.with(|q| q.borrow_mut().push(action));
}

define_class!(
    // SAFETY: AppKit creates and uses the outline on the main thread. Its
    // delegate and data source references point back to the live outline.
    #[unsafe(super(NSOutlineView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = OutlineState]
    struct RailOutline;

    unsafe impl NSObjectProtocol for RailOutline {}
    unsafe impl NSControlTextEditingDelegate for RailOutline {}

    unsafe impl NSOutlineViewDataSource for RailOutline {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        unsafe fn outline_number_of_children(
            &self, _: &NSOutlineView, item: Option<&AnyObject>,
        ) -> isize {
            self.ivars().children(item).len() as isize
        }

        #[unsafe(method_id(outlineView:child:ofItem:))]
        unsafe fn outline_child(
            &self, _: &NSOutlineView, index: isize, item: Option<&AnyObject>,
        ) -> Retained<AnyObject> {
            let child = self.ivars().children(item)[index as usize];
            // SAFETY: Tokens are retained by the immutable outline snapshot.
            unsafe { Retained::retain(Retained::as_ptr(&self.ivars().nodes[child].token).cast_mut().cast::<AnyObject>()) }.unwrap()
        }

        #[unsafe(method(outlineView:isItemExpandable:))]
        unsafe fn outline_is_expandable(&self, _: &NSOutlineView, item: &AnyObject) -> bool {
            !self.ivars().children(Some(item)).is_empty()
        }

        #[unsafe(method_id(outlineView:pasteboardWriterForItem:))]
        unsafe fn outline_pasteboard_writer(
            &self, _: &NSOutlineView, item: &AnyObject,
        ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            self.pasteboard_writer(item)
        }

        #[unsafe(method(outlineView:validateDrop:proposedItem:proposedChildIndex:))]
        unsafe fn outline_validate_drop(
            &self, _: &NSOutlineView, _: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>,
            item: Option<&AnyObject>, child: isize,
        ) -> NSDragOperation {
            if self.ivars().target(item, child).is_some_and(|target| self.ivars().can_drop(target)) {
                NSDragOperation::Move
            } else {
                NSDragOperation::None
            }
        }

        #[unsafe(method(outlineView:acceptDrop:item:childIndex:))]
        unsafe fn outline_accept_drop(
            &self, _: &NSOutlineView, _: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>,
            item: Option<&AnyObject>, child: isize,
        ) -> bool {
            self.accept_drop(item, child)
        }
    }

    unsafe impl NSOutlineViewDelegate for RailOutline {
        #[unsafe(method_id(outlineView:viewForTableColumn:item:))]
        unsafe fn outline_cell(
            &self, _: &NSOutlineView, _: Option<&NSTableColumn>, item: &AnyObject,
        ) -> Option<Retained<NSView>> {
            self.make_cell(item)
        }

        #[unsafe(method(outlineView:isGroupItem:))]
        unsafe fn outline_is_group(&self, _: &NSOutlineView, item: &AnyObject) -> bool {
            matches!(self.ivars().row(item), Some(Row::Heading(_)))
        }

        #[unsafe(method(outlineView:shouldSelectItem:))]
        unsafe fn outline_should_select(&self, _: &NSOutlineView, item: &AnyObject) -> bool {
            matches!(self.ivars().row(item), Some(Row::Tab(_) | Row::Group(_)))
        }

        #[unsafe(method(outlineViewSelectionDidChange:))]
        fn outline_selection_changed(&self, _: &objc2_foundation::NSNotification) {
            self.selection_changed();
        }

        #[unsafe(method(outlineViewItemDidExpand:))]
        fn outline_item_expanded(&self, notification: &objc2_foundation::NSNotification) {
            self.expansion_changed(notification);
        }

        #[unsafe(method(outlineViewItemDidCollapse:))]
        fn outline_item_collapsed(&self, notification: &objc2_foundation::NSNotification) {
            self.expansion_changed(notification);
        }
    }

    impl RailOutline {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &objc2_app_kit::NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let item = self.itemAtRow(self.rowAtPoint(point));
            let row = item.as_deref().and_then(|item| self.ivars().row(item));
            if event.modifierFlags().contains(objc2_app_kit::NSEventModifierFlags::Control) {
                queue(SidebarAction::Menu(row.unwrap_or(Row::Options)));
                return;
            }
            match row {
                Some(Row::Topic(k)) => queue(SidebarAction::Topic(k)),
                Some(Row::Group(k)) if event.clickCount() == 2 => queue(SidebarAction::RenameGroup(k)),
                Some(Row::Group(k)) => {
                    // SAFETY: The outline owns the supplied group item.
                    let expanded = item.as_deref().is_some_and(|item| unsafe { self.isItemExpanded(Some(item)) });
                    self.ivars().drag_started.set(false);
                    // SAFETY: Let AppKit track a potential group drag or disclosure click.
                    let _: () = unsafe { msg_send![super(self), mouseDown: event] };
                    // SAFETY: The item remains retained across native event tracking.
                    let now_expanded = item.as_deref().is_some_and(|item| unsafe { self.isItemExpanded(Some(item)) });
                    if !self.ivars().drag_started.get() && expanded == now_expanded {
                        queue(SidebarAction::Group(k));
                    }
                }
                Some(Row::Reading) => queue(SidebarAction::Reading),
                Some(Row::ReadingItem(id)) => queue(SidebarAction::ReadingItem(id)),
                Some(Row::Add) => queue(SidebarAction::Shortcut(34)),
                Some(Row::Tab(k)) if event.clickCount() == 2 => queue(SidebarAction::Rename(k)),
                _ => {
                    // SAFETY: Forward unhandled gestures to the native outline.
                    let _: () = unsafe { msg_send![super(self), mouseDown: event] };
                }
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &objc2_app_kit::NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let item = self.itemAtRow(self.rowAtPoint(point));
            let row = item.as_deref().and_then(|item| self.ivars().row(item)).unwrap_or(Row::Options);
            queue(SidebarAction::Menu(row));
        }
    }
);

impl RailOutline {
    fn pasteboard_writer(
        &self,
        item: &AnyObject,
    ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
        let row = self.ivars().row(item)?;
        if !matches!(row, Row::Tab(_) | Row::Group(_)) {
            return None;
        }
        let pasteboard = NSPasteboardItem::new();
        if !pasteboard.setString_forType(
            &NSString::from_str("Sidebar row"),
            &NSString::from_str(DRAG_TYPE),
        ) {
            return None;
        }
        self.ivars().source.set(Some(row));
        self.ivars().drag_started.set(true);
        // SAFETY: NSPasteboardItem conforms to NSPasteboardWriting.
        unsafe {
            Retained::retain(
                (ProtocolObject::from_ref(&*pasteboard)
                    as *const ProtocolObject<dyn NSPasteboardWriting>)
                    .cast_mut(),
            )
        }
    }

    fn accept_drop(&self, item: Option<&AnyObject>, child: isize) -> bool {
        let Some(target) = self.ivars().target(item, child) else {
            return false;
        };
        if let Some(source) = self.ivars().source.get()
            && self.ivars().can_drop(target)
        {
            queue(SidebarAction::Drop(source, target));
            self.ivars().source.set(None);
            return true;
        }
        false
    }

    fn selection_changed(&self) {
        if !self.ivars().ready.get() {
            return;
        }
        if let Some(item) = self.itemAtRow(self.selectedRow())
            && let Some(Row::Tab(key)) = self.ivars().row(&item)
            && Some(key) != self.ivars().selected
        {
            queue(SidebarAction::Tab(key));
        }
    }

    fn make_cell(&self, item: &AnyObject) -> Option<Retained<NSView>> {
        let n = &self.ivars().nodes[self.ivars().index(item)?];
        let mtm = MainThreadMarker::new()?;
        let cell = NSTableCellView::initWithFrame(
            NSTableCellView::alloc(mtm),
            rect(0., 0., 220., self.rowHeight() as f32),
        );
        let heading = matches!(n.row, Row::Heading(_));
        let left = if n.icon.is_some() { 30. } else { 6. };
        if let Some(image) = &n.icon {
            let view = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(6., 4., 18., 18.));
            view.setImage(Some(image));
            cell.addSubview(&view);
        }
        let label = NSTextField::labelWithString(&NSString::from_str(&n.title), mtm);
        label.setFrame(rect(left, 1., 180. - left, self.rowHeight() as f32 - 2.));
        label.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        if heading {
            label.setFont(Some(&NSFont::systemFontOfSize_weight(11.5, 0.3)));
            label.setTextColor(self.ivars().secondary.as_deref());
        } else {
            label.setFont(self.ivars().font.as_deref());
        }
        cell.addSubview(&label);
        // SAFETY: The cell retains the label as a subview for the full outlet lifetime.
        unsafe { cell.setTextField(Some(&label)) };
        if let Row::Heading("Groups") = n.row {
            let add = button(
                mtm,
                rect(186., 0., 28., self.rowHeight() as f32),
                "",
                self.ivars().font.as_deref()?,
                symbol("plus").as_deref(),
                SidebarAction::Shortcut(34),
            );
            add.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
            cell.addSubview(&add);
        }
        Some(cell.into_super())
    }

    fn expansion_changed(&self, notification: &objc2_foundation::NSNotification) {
        if !self.ivars().ready.get() {
            return;
        }
        // SAFETY: Outline expansion notifications identify the item in userInfo.
        let info: Option<Retained<AnyObject>> = unsafe { msg_send![notification, userInfo] };
        let item: Option<Retained<AnyObject>> = info.as_deref().and_then(|info| {
            // SAFETY: userInfo is an NSDictionary and the key is AppKit's item key.
            unsafe { msg_send![info, objectForKey: &*NSString::from_str("NSObject")] }
        });
        match item.as_deref().and_then(|item| self.ivars().row(item)) {
            Some(Row::Topic(k)) => queue(SidebarAction::Topic(k)),
            Some(Row::Group(k)) => queue(SidebarAction::Group(k)),
            Some(Row::Reading) => queue(SidebarAction::Reading),
            _ => {}
        }
    }
}

pub(super) fn render(window: &Window, root: &NSView, width: f32, height: f32) {
    let mtm = MainThreadMarker::new().expect("sidebar is on the main thread");
    let mut scroll_y = 0.;
    let mut previous = None;
    let mut focused = false;
    for view in root.subviews().iter() {
        if let Some(scroll) = view.downcast_ref::<NSScrollView>() {
            scroll_y = scroll.contentView().bounds().origin.y;
            if let Some(doc) = scroll.documentView()
                && let Some(outline) = doc.downcast_ref::<RailOutline>()
            {
                previous = outline.ivars().selected;
                focused = outline
                    .window()
                    .and_then(|window| window.firstResponder())
                    .is_some_and(|responder| {
                        std::ptr::eq(
                            &*responder as *const _ as *const (),
                            outline as *const _ as *const (),
                        )
                    });
            }
        }
        view.removeFromSuperview();
    }
    if width <= 0. || height <= RAIL_PADDING {
        SCROLL.with(|slot| slot.borrow_mut().take());
        return;
    }
    let bounds = rect(0., 0., width, height);
    let material = objc2_app_kit::NSVisualEffectView::initWithFrame(
        objc2_app_kit::NSVisualEffectView::alloc(mtm),
        bounds,
    );
    material.setMaterial(objc2_app_kit::NSVisualEffectMaterial::Sidebar);
    material.setBlendingMode(objc2_app_kit::NSVisualEffectBlendingMode::BehindWindow);
    material.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    root.addSubview(&material);

    let scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        rect(0., RAIL_PADDING, width, height - RAIL_PADDING),
    );
    scroll.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    scroll.setDrawsBackground(false);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    let state = snapshot(&window.ws);
    let selected = state.selected;
    let alloc = RailOutline::alloc(mtm).set_ivars(state);
    // SAFETY: Initialize the AppKit outline with its local content bounds.
    let outline: Retained<RailOutline> =
        unsafe { msg_send![super(alloc), initWithFrame: rect(0., 0., width, height)] };
    outline.setStyle(NSTableViewStyle::SourceList);
    outline.setBackgroundColor(&NSColor::clearColor());
    outline.setUsesAutomaticRowHeights(false);
    outline.setIntercellSpacing(NSSize::ZERO);
    outline.setRowHeight(f64::from(window.ws.prefs.row()));
    outline.setAllowsEmptySelection(true);
    outline.setAllowsMultipleSelection(false);
    outline.setIndentationPerLevel(13.);
    outline.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    let column =
        NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &NSString::from_str("Tabs"));
    column.setWidth(f64::from(width));
    outline.addTableColumn(&column);
    // SAFETY: The outline owns its column and implements both protocols.
    unsafe {
        let _: () = msg_send![&*outline, setHeaderView: None::<&NSObject>];
        outline.setOutlineTableColumn(Some(&column));
        outline.setDataSource(Some(ProtocolObject::from_ref(&*outline)));
        outline.setDelegate(Some(ProtocolObject::from_ref(&*outline)));
    }
    outline.registerForDraggedTypes(&NSArray::from_retained_slice(&[NSString::from_str(
        DRAG_TYPE,
    )]));
    outline.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);
    scroll.setDocumentView(Some(&outline));
    root.addSubview(&scroll);
    SCROLL.with(|slot| *slot.borrow_mut() = Some(scroll.clone()));
    outline.reloadData();
    for n in &outline.ivars().nodes {
        if n.open && !n.children.is_empty() {
            // SAFETY: The token belongs to this outline's snapshot.
            unsafe { outline.expandItem(Some(&n.token)) };
        }
    }
    let selected_row = selected.and_then(|key| {
        let n = outline
            .ivars()
            .nodes
            .iter()
            .find(|n| n.row == Row::Tab(key))?;
        // SAFETY: The token belongs to this outline's snapshot.
        let row = unsafe { outline.rowForItem(Some(&n.token)) };
        (row >= 0).then_some(row)
    });
    if let Some(row) = selected_row {
        outline.selectRowIndexes_byExtendingSelection(
            &NSIndexSet::indexSetWithIndex(row as usize),
            false,
        );
    }
    let clip = scroll.contentView();
    clip.scrollToPoint(NSPoint::new(0., scroll_y));
    scroll.reflectScrolledClipView(&clip);
    if previous != selected
        && let Some(row) = selected_row
    {
        outline.scrollRowToVisible(row);
    }
    outline.ivars().ready.set(true);
    if focused && let Some(window) = root.window() {
        window.makeFirstResponder(Some(&outline));
    }
}
