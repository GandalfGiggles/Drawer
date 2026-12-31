//! The menus of `menus.rs` in the menu bar of a Mac.

use std::cell::RefCell;
use std::rc::Rc;

use objc2::encode::{Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, ProtocolObject};
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability, sel};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags, NSMenu, NSMenuDelegate, NSMenuItem,
};
use objc2_foundation::{MainThreadMarker, NSObjectProtocol, NSString};

use crate::menus::{Entry, NAMES, Now, entries};
use crate::shortcuts::Shortcuts;
use crate::studio::Action;

/// Where a selector could be written to. Nothing is.
#[repr(C)]
struct SelOut {
    _private: [u8; 0],
}

// SAFETY: a pointer to this is what AppKit calls a `SEL *`.
unsafe impl RefEncode for SelOut {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Sel);
}

type Look = Rc<dyn Fn() -> (Now, Shortcuts)>;

pub struct Inside {
    menu: usize,
    look: Look,
    choose: Rc<dyn Fn(Action)>,
    /// What the entries do that are shown now, by their tag.
    actions: RefCell<Vec<Action>>,
}

declare_class!(
    /// Fills one menu whenever it opens, and hears what is chosen in it.
    struct Keeper;

    // SAFETY: NSObject wants nothing of its subclasses, and this has no `Drop`.
    unsafe impl ClassType for Keeper {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "DrawerMenuKeeper";
    }

    impl DeclaredClass for Keeper {
        type Ivars = Inside;
    }

    unsafe impl NSObjectProtocol for Keeper {}

    unsafe impl NSMenuDelegate for Keeper {
        #[method(menuNeedsUpdate:)]
        fn needs_update(&self, menu: &NSMenu) {
            self.fill(menu, true);
        }

        /// The window hears all keys itself: it knows when a letter belongs to a field, and the
        /// user can change what a key does. The menu only shows them, and only while it is open.
        /// Otherwise the system would keep the keys of entries that were off when it was seen
        /// last, whatever `has_key` says.
        #[method(menuDidClose:)]
        fn did_close(&self, menu: &NSMenu) {
            // SAFETY: plain calls of AppKit on the main thread.
            unsafe {
                for item in menu.itemArray() {
                    item.setKeyEquivalent(&NSString::new());
                }
            }
        }

        #[method(menuHasKeyEquivalent:forEvent:target:action:)]
        fn has_key(&self, _: &NSMenu, _: &NSEvent, _: *mut *mut AnyObject, _: *mut SelOut) -> bool {
            false
        }
    }

    unsafe impl Keeper {
        #[method(chosen:)]
        fn chosen(&self, item: &NSMenuItem) {
            // SAFETY: only read.
            let tag = unsafe { item.tag() };
            let action = usize::try_from(tag)
                .ok()
                .and_then(|tag| self.ivars().actions.borrow().get(tag).cloned());
            if let Some(action) = action {
                (self.ivars().choose)(action);
            }
        }
    }
);

impl Keeper {
    fn new(mtm: MainThreadMarker, inside: Inside) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(inside);
        // SAFETY: the usual way to begin an object.
        unsafe { msg_send_id![super(this), init] }
    }

    fn fill(&self, menu: &NSMenu, with_keys: bool) {
        let mtm = MainThreadMarker::from(self);
        let inside = self.ivars();
        let (now, keys) = (inside.look)();
        let mut actions = inside.actions.borrow_mut();
        actions.clear();
        // SAFETY: plain calls of AppKit on the main thread, with items of our own. This object
        // lives as long as the menu, see `add`.
        unsafe {
            menu.removeAllItems();
            for entry in entries(inside.menu, now) {
                let Some(Entry { text, help, on, action }) = entry else {
                    menu.addItem(&NSMenuItem::separatorItem(mtm));
                    continue;
                };
                let (key, [command, shift, alt]) =
                    keys.menu_key(&action).filter(|_| with_keys).unwrap_or_default();
                let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                    mtm.alloc(),
                    &NSString::from_str(&text),
                    Some(sel!(chosen:)),
                    &NSString::from_str(&key),
                );
                let mut held = NSEventModifierFlags::empty();
                held.set(NSEventModifierFlags::NSEventModifierFlagCommand, command);
                held.set(NSEventModifierFlags::NSEventModifierFlagShift, shift);
                held.set(NSEventModifierFlags::NSEventModifierFlagOption, alt);
                item.setKeyEquivalentModifierMask(held);
                item.setTarget(Some(self));
                item.setTag(actions.len().try_into().unwrap_or(-1));
                item.setEnabled(on);
                if !help.is_empty() {
                    item.setToolTip(Some(&NSString::from_str(help)));
                }
                menu.addItem(&item);
                actions.push(action);
            }
        }
    }
}

thread_local! {
    /// A menu doesn't hold its delegate, so they are kept here.
    static KEEPERS: RefCell<Vec<Retained<Keeper>>> = const { RefCell::new(Vec::new()) };
}

/// Puts the menus behind the one with the name of the program, once.
pub fn add(look: impl Fn() -> (Now, Shortcuts) + 'static, choose: impl Fn(Action) + 'static) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: only read.
    let Some(bar) = (unsafe { NSApplication::sharedApplication(mtm).mainMenu() }) else { return };
    if KEEPERS.with(|keepers| !keepers.borrow().is_empty()) {
        return;
    }
    let (look, choose): (Look, Rc<dyn Fn(Action)>) = (Rc::new(look), Rc::new(choose));
    for (index, name) in NAMES.into_iter().enumerate() {
        let inside = Inside {
            menu: index,
            look: Rc::clone(&look),
            choose: Rc::clone(&choose),
            actions: RefCell::default(),
        };
        let keeper = Keeper::new(mtm, inside);
        // SAFETY: a new menu of our own, and a delegate that is kept for ever.
        unsafe {
            let menu = NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(name));
            menu.setAutoenablesItems(false);
            menu.setDelegate(Some(ProtocolObject::from_ref(&*keeper)));
            // AppKit skips a menu that is empty.
            keeper.fill(&menu, false);
            let holder = NSMenuItem::new(mtm);
            holder.setSubmenu(Some(&menu));
            let place = isize::try_from(index + 1).unwrap_or(1).min(bar.numberOfItems());
            bar.insertItem_atIndex(&holder, place);
        }
        KEEPERS.with(|keepers| keepers.borrow_mut().push(keeper));
    }
}
