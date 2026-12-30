//! Native, horizontally scrolling collection of composer attachments.

use std::cell::RefCell;
use std::rc::Weak;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{MainThreadMarker, NSIndexPath, NSObject, NSObjectProtocol, NSSize};

use super::{Core, Object, file_name, frame, ns, object, rect};

#[derive(Default)]
pub(super) struct SourceIvars {
    pub core: RefCell<Weak<Core>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit calls this
    // data source and flow-layout delegate on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = SourceIvars]
    pub(super) struct AttachmentSource;

    // SAFETY: NSObject supplies the protocol implementation.
    unsafe impl NSObjectProtocol for AttachmentSource {}

    impl AttachmentSource {
        #[unsafe(method(collectionView:numberOfItemsInSection:))]
        fn count(&self, _: &AnyObject, section: isize) -> isize {
            if section != 0 {
                return 0;
            }
            self.ivars().core.borrow().upgrade().map_or(0, |core| {
                core.state.borrow().attachments.len() as isize
            })
        }

        #[unsafe(method(collectionView:layout:sizeForItemAtIndexPath:))]
        fn item_size(&self, _: &AnyObject, _: &AnyObject, index: &NSIndexPath) -> NSSize {
            let item: usize = send![index, item];
            let width = self.ivars().core.borrow().upgrade()
                .and_then(|core| core.state.borrow().attachments.get(item).map(|p| item_width(p)))
                .unwrap_or(82.0);
            NSSize::new(width, 40.0)
        }

        #[unsafe(method_id(collectionView:itemForRepresentedObjectAtIndexPath:))]
        fn item(&self, collection: &AnyObject, index: &NSIndexPath) -> Retained<AnyObject> {
            let item: Object = send![collection, makeItemWithIdentifier: &*ns("Attachment"), forIndexPath: index];
            let index: usize = send![index, item];
            let view = self.ivars().core.borrow().upgrade().and_then(|core| {
                let path = core.state.borrow().attachments.get(index).cloned()?;
                Some(core.attachment_view(index, &path))
            }).unwrap_or_else(|| object(c"NSView"));
            let _: () = send![&*item, setView: &*view];
            item
        }
    }
);

pub(super) fn item_width(path: &str) -> f64 {
    (file_name(path).chars().count() as f64 * 7.0 + 67.0).clamp(82.0, 220.0)
}

pub(super) fn collection() -> (Object, Retained<AttachmentSource>) {
    let source = AttachmentSource::alloc(MainThreadMarker::new().expect("main thread"))
        .set_ivars(SourceIvars::default());
    // SAFETY: NSObject's initializer initializes the allocated subclass.
    let source: Retained<AttachmentSource> = unsafe { msg_send![super(source), init] };
    let collection = object(c"NSCollectionView");
    let layout = object(c"NSCollectionViewFlowLayout");
    let _: () = send![&*layout, setScrollDirection: 1_isize];
    let _: () = send![&*layout, setItemSize: NSSize::new(120.0, 40.0)];
    let _: () = send![&*layout, setMinimumLineSpacing: 6.0_f64];
    let _: () = send![&*layout, setMinimumInteritemSpacing: 6.0_f64];
    let _: () = send![&*collection, setCollectionViewLayout: &*layout];
    let _: () = send![&*collection, registerClass: objc2::class!(NSCollectionViewItem), forItemWithIdentifier: &*ns("Attachment")];
    let _: () = send![&*collection, setSelectable: false];
    let _: () = send![&*collection, setBackgroundColors: &*object(c"NSArray")];
    let _: () = send![&*collection, setDataSource: &*source];
    let _: () = send![&*collection, setDelegate: &*source];
    frame(&collection, rect(0.0, 0.0, 1.0, 44.0));
    (collection, source)
}
