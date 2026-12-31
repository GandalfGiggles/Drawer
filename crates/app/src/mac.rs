//! What a Mac does differently: the system asks before it ends the program, sends files that are
//! opened from outside, wants a menu for the windows, gives no pictures to a window that nobody
//! sees, and passes a pen on as a mouse.

use std::cell::{Cell, OnceCell};
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use input::Pen;
use objc2::encode::{Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{ffi, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationTerminateReply, NSDocumentController, NSEvent, NSEventButtonMask,
    NSEventMask, NSEventModifierFlags, NSEventPhase, NSEventSubtype, NSEventType, NSMenu,
    NSMenuItem, NSPointingDeviceType, NSScreen, NSView, NSWindow,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString, NSURL,
    NSUserDefaults, ns_string,
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// An event of Core Graphics, which every event of AppKit has underneath.
#[repr(C)]
struct CGEvent {
    _private: [u8; 0],
}

// SAFETY: this is what a `CGEventRef` points to, and it is only passed on.
unsafe impl RefEncode for CGEvent {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventGetDoubleValueField(event: *const CGEvent, field: u32) -> f64;
    fn CGEventGetIntegerValueField(event: *const CGEvent, field: u32) -> i64;
}

// What the system asks

struct Asks {
    /// Whether the program may end now.
    quit: Box<dyn Fn() -> bool>,
    /// Opens a file that came from outside, such as by a double click in Finder.
    open: Box<dyn Fn(PathBuf)>,
}

thread_local! {
    /// AppKit calls on the main thread, which is where `listen` leaves this.
    static ASKS: OnceCell<Asks> = const { OnceCell::new() };
}

/// Teaches the delegate of the program to ask `quit` before the program ends, and to hand files
/// that are opened from outside to `open`. winit made the delegate and panics if another one takes
/// its place, so the methods are added to its class.
pub fn listen(quit: impl Fn() -> bool + 'static, open: impl Fn(PathBuf) + 'static) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // Only the first time counts.
    ASKS.with(|asks| drop(asks.set(Asks { quit: Box::new(quit), open: Box::new(open) })));
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: only used to add methods to its class, and to set it again.
    let Some(delegate) = (unsafe { app.delegate() }) else { return };
    // SAFETY: every object answers this with its class, which stays for ever.
    let class: &AnyClass = unsafe { msg_send![&*delegate, class] };
    teach(class);
    // AppKit looks at what a delegate can do only when it is set.
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
}

/// Adds the methods that answer the system. Returns whether the class has them now.
fn teach(class: &AnyClass) -> bool {
    type ShouldEnd = extern "C" fn(&AnyObject, Sel, &NSApplication) -> NSApplicationTerminateReply;
    type OpenUrls = extern "C" fn(&AnyObject, Sel, &NSApplication, &NSArray<NSURL>);
    // SAFETY: the runtime takes any function, and calls each with the arguments that its type
    // string names, which are the ones that these take.
    let (end, open) = unsafe {
        (
            std::mem::transmute::<ShouldEnd, Imp>(should_end),
            std::mem::transmute::<OpenUrls, Imp>(open_urls),
        )
    };
    // The reply is an unsigned long, "Q".
    let asks = add_method(class, sel!(applicationShouldTerminate:), end, c"Q@:@");
    let opens = add_method(class, sel!(application:openURLs:), open, c"v@:@@");
    asks && opens
}

/// Adds a method to a class that is there already. Doing it twice is harmless.
fn add_method(class: &AnyClass, selector: Sel, method: Imp, types: &CStr) -> bool {
    // SAFETY: the class stays for ever, and `method` takes what `types` says.
    let added = unsafe {
        ffi::class_addMethod(
            std::ptr::from_ref(class).cast_mut().cast(),
            selector.as_ptr(),
            Some(method),
            types.as_ptr(),
        )
    };
    let there = Bool::from_raw(added).as_bool()
        || class
            .instance_method(selector)
            .is_some_and(|old| std::ptr::fn_addr_eq(old.implementation(), method));
    if !there {
        // Unsaved work is still rescued when the program ends.
        eprintln!("The system can't ask Drawer: {} is taken.", selector.name());
    }
    there
}

/// `applicationShouldTerminate:`, for Quit in the menu and in the Dock, and for logging out.
extern "C" fn should_end(_: &AnyObject, _: Sel, _: &NSApplication) -> NSApplicationTerminateReply {
    // Before `listen` there is nothing to lose.
    if ASKS.with(|asks| asks.get().is_none_or(|asks| (asks.quit)())) {
        NSApplicationTerminateReply::NSTerminateNow
    } else {
        NSApplicationTerminateReply::NSTerminateCancel
    }
}

/// `application:openURLs:`, after a double click in Finder or a file dropped on the Dock icon.
extern "C" fn open_urls(_: &AnyObject, _: Sel, _: &NSApplication, urls: &NSArray<NSURL>) {
    // One drawing is open at a time, so the first file is enough.
    let Some(file) = urls.iter().filter_map(file_of).find(|path| path.is_file()) else { return };
    ASKS.with(|asks| {
        if let Some(asks) = asks.get() {
            (asks.open)(file);
        }
    });
}

/// Where the URL of a file points. Others, such as web pages, point nowhere here.
fn file_of(url: &NSURL) -> Option<PathBuf> {
    // SAFETY: only read.
    if !unsafe { url.isFileURL() } {
        return None;
    }
    // SAFETY: only read.
    let path = unsafe { url.path() }?;
    Some(PathBuf::from(path.to_string()))
}

/// A letter that is held in a field repeats there. The Mac would show a little window with accents
/// too, but winit loses the letter that is chosen in it. This holds only for this program, and only
/// as long as it runs.
pub fn repeat_held_letters() {
    let no = Retained::into_super(Retained::into_super(NSNumber::new_bool(false)));
    let yes = || Retained::into_super(Retained::into_super(NSNumber::new_bool(true)));
    // The system puts these two into every menu that is called Edit.
    let names = [
        ns_string!("ApplePressAndHoldEnabled"),
        ns_string!("NSDisabledDictationMenuItem"),
        ns_string!("NSDisabledCharacterPaletteMenuItem"),
    ];
    let values = vec![no, yes(), yes()].into_iter().map(Retained::into_super).collect();
    let defaults = NSDictionary::from_vec(&names, values);
    // SAFETY: there are only names and numbers in it, and all may be there.
    unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(&defaults) };
}

// The menu, and what else the system shows

/// winit gives the program a menu, but none for its windows.
pub fn add_window_menu() {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: only read.
    let (bar, there) = unsafe { (app.mainMenu(), app.windowsMenu()) };
    // Once, and next to the menu of winit.
    let (Some(bar), None) = (bar, there) else { return };
    // SAFETY: a new menu of our own.
    let menu = unsafe { NSMenu::initWithTitle(mtm.alloc(), ns_string!("Window")) };
    let command = NSEventModifierFlags::NSEventModifierFlagCommand;
    let control = NSEventModifierFlags::NSEventModifierFlagControl;
    menu.addItem(&item(mtm, "Minimize", sel!(performMiniaturize:), "m", command));
    menu.addItem(&item(mtm, "Zoom", sel!(performZoom:), "", command));
    let full = item(mtm, "Enter Full Screen", sel!(toggleFullScreen:), "f", control | command);
    menu.addItem(&full);
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    // Does what the red button does, so it asks about unsaved work.
    menu.addItem(&item(mtm, "Close", sel!(performClose:), "w", command));
    let holder = NSMenuItem::new(mtm);
    holder.setSubmenu(Some(&menu));
    bar.addItem(&holder);
    // SAFETY: the menu in which AppKit lists the windows.
    unsafe { app.setWindowsMenu(Some(&menu)) };
}

fn item(
    mtm: MainThreadMarker,
    title: &str,
    action: Sel,
    key: &str,
    modifiers: NSEventModifierFlags,
) -> Retained<NSMenuItem> {
    let (title, key) = (NSString::from_str(title), NSString::from_str(key));
    // SAFETY: the action goes to whatever window is in front.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &title, Some(action), &key)
    };
    item.setKeyEquivalentModifierMask(modifiers);
    item
}

/// Puts a drawing on the list of recent files, in the menu of the icon in the Dock.
pub fn note_recent(path: &Path) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let path = NSString::from_str(&path.to_string_lossy());
    // SAFETY: plain calls of AppKit on the main thread.
    unsafe {
        let url = NSURL::fileURLWithPath(&path);
        NSDocumentController::sharedDocumentController(mtm).noteNewRecentDocumentURL(&url);
    }
}

/// So that what the window shows can be seen: the program can be hidden, the window minimized.
pub fn bring_forward(window: &Window) {
    window.set_minimized(false);
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: nobody asks who the sender is.
    unsafe { app.unhide(None) };
    // What replaces this is not there on older systems.
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    window.focus_window();
}

// The window

/// What AppKit calls the window.
fn window_of(window: &Window) -> Option<Retained<NSWindow>> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: the view that winit made. It lives as long as `window`, and winit gives it only to
    // the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window()
}

/// The window opens where it was the last time, and as big. The first time it is made to fit on
/// the screen, which is too narrow for it when it stands upright.
pub fn remember_place(window: &Window) {
    let (Some(window), Some(mtm)) = (window_of(window), MainThreadMarker::new()) else { return };
    if let Some(screen) = window.screen().or_else(|| NSScreen::mainScreen(mtm)) {
        let fitting = fit(window.frame(), screen.visibleFrame());
        window.setFrame_display(fitting, false);
    }
    // From now on AppKit keeps the place, and here it puts back the old one.
    // SAFETY: a plain call of AppKit.
    unsafe { window.setFrameAutosaveName(ns_string!("Drawer")) };
}

/// The same window, or one that is small enough for the room, in the middle of it.
fn fit(window: NSRect, room: NSRect) -> NSRect {
    let size = NSSize::new(
        window.size.width.min(room.size.width),
        window.size.height.min(room.size.height),
    );
    if size == window.size {
        return window;
    }
    let corner = NSPoint::new(
        room.origin.x + (room.size.width - size.width) / 2.0,
        room.origin.y + (room.size.height - size.height) / 2.0,
    );
    NSRect::new(corner, size)
}

/// The window is there, but cannot be seen yet. A Mac gives no pictures to a window that is not
/// there, and an empty one would flash.
pub fn appear_unseen(window: &Window) {
    set_opacity(window, 0.0);
    window.set_visible(true);
}

/// Now it can be seen.
pub fn appear(window: &Window) {
    set_opacity(window, 1.0);
}

fn set_opacity(window: &Window, opacity: f64) {
    if let Some(window) = window_of(window) {
        // SAFETY: a plain call of AppKit.
        unsafe { window.setAlphaValue(opacity) };
    }
}

// Scrolling

/// `kCGEventSourceUnixProcessID` of CGEventTypes.h: the program that made an event. 0 is a device.
const MADE_BY: u32 = 41;

/// Tells a wheel from fingers. Both can say in pixels how far they scroll, but the wheel zooms and
/// the fingers move the drawing.
#[derive(Clone, Copy, Default)]
pub struct Scrolling {
    wheel: bool,
}

impl Scrolling {
    /// Whether the scrolling that is handled now comes from a wheel.
    pub fn is_wheel(&mut self) -> bool {
        let event = MainThreadMarker::new()
            .and_then(|mtm| NSApplication::sharedApplication(mtm).currentEvent());
        if let Some(event) = event {
            self.note(&event);
        }
        self.wheel
    }

    fn note(&mut self, event: &NSEvent) {
        // SAFETY: every event has a type.
        if unsafe { event.r#type() } != NSEventType::ScrollWheel {
            return;
        }
        // SAFETY: an event that scrolls has both.
        let (fingers, momentum) = unsafe { (event.phase(), event.momentumPhase()) };
        if fingers != NSEventPhase::None {
            // Programs that make a wheel smooth imitate fingers. Real ones come from a device.
            self.wheel = made_by(event) != 0;
        } else if momentum == NSEventPhase::None {
            // Fingers always say when they come and go. Only a wheel says nothing.
            self.wheel = true;
        }
        // Otherwise the system goes on with what was before.
    }
}

fn made_by(event: &NSEvent) -> i64 {
    // SAFETY: the event of Core Graphics lives as long as this one.
    let underneath: *const CGEvent = unsafe { msg_send![event, CGEvent] };
    if underneath.is_null() {
        return 0;
    }
    // SAFETY: a field of an event that lives.
    unsafe { CGEventGetIntegerValueField(underneath, MADE_BY) }
}

// Keys

/// What the key that is handled now gives while `Cmd` is held, by the layout of the keyboard.
pub fn with_command() -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let event = NSApplication::sharedApplication(mtm).currentEvent()?;
    // SAFETY: every event has a type.
    if !matches!(unsafe { event.r#type() }, NSEventType::KeyDown | NSEventType::KeyUp) {
        return None;
    }
    let command = NSEventModifierFlags::NSEventModifierFlagCommand;
    // SAFETY: only asked of an event of a key.
    unsafe { event.charactersByApplyingModifiers(command) }.map(|letters| letters.to_string())
}

// Threads

/// `QOS_CLASS_USER_INTERACTIVE` of sys/qos.h, which is also what the thread of the window has.
const USER_INTERACTIVE: u32 = 0x21;

unsafe extern "C" {
    fn pthread_set_qos_class_self_np(class: u32, less: i32) -> i32;
}

/// This thread gets its turn before those of other programs, and stays off the slow cores.
pub fn hurry() {
    // SAFETY: only changes how soon this thread gets its turn.
    let problem = unsafe { pthread_set_qos_class_self_np(USER_INTERACTIVE, 0) };
    debug_assert_eq!(problem, 0);
}

// Pens

/// What the pen says about the event that AppKit hands on now. OpenTabletDriver sends a pen as
/// mouse events with what a tablet knows in them, and winit only passes on the mouse.
#[derive(Clone, Copy, Default)]
pub struct Stylus {
    /// What the last events of the pen said.
    pressure: f32,
    tilt: [f32; 2],
    /// It is held eraser first. Only coming near says so.
    eraser: bool,
    /// The tip is on the tablet.
    touching: bool,
    /// The stroke was ended while the tip was down. It counts again after the tip came up.
    ignored: bool,
    /// What the event that is handled now says. `None` is a mouse or a trackpad.
    now: Option<(Pen, bool)>,
}

/// What the tip does in an event.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tip {
    /// Comes down, or moves while down.
    Down,
    Up,
    /// Moves above the tablet.
    Above,
    /// A button at the side, which says nothing about the tip.
    Same,
}

/// What one event says that matters for pens.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Said {
    /// A mouse or a trackpad.
    Mouse(Tip),
    /// A pen: how hard it presses, and how it leans, as AppKit counts that.
    Pen(Tip, f32, [f64; 2]),
    /// A pen that just came near, and whether it is held eraser first.
    Near(Tip, Option<bool>),
    /// Only which end of a pen is near. Nothing moves.
    End(Option<bool>),
    /// Nothing that a place comes from.
    Other,
}

impl Stylus {
    /// The pen of the event that is handled now, and whether it touches.
    pub fn now(&self) -> Option<(Pen, bool)> {
        self.now
    }

    /// The window lost the keyboard while the tip was down: what follows until the tip comes up is
    /// not a new stroke. Returns whether it was down.
    pub fn lose_stroke(&mut self) -> bool {
        self.ignored = self.touching;
        self.touching
    }

    fn note(&mut self, said: Said) {
        self.now = match said {
            Said::Pen(tip, pressure, [x, y]) => {
                self.pressure = within(f64::from(pressure), 0.0, 1.0) as f32;
                // AppKit counts the lean away from the user, Drawer towards.
                self.tilt = [x, -y].map(|part| within(part * 90.0, -90.0, 90.0) as f32);
                Some(self.after(tip))
            }
            Said::Near(tip, eraser) => {
                self.eraser = eraser.unwrap_or(self.eraser);
                // Coming near says nothing about how hard.
                if tip != Tip::Down {
                    self.pressure = 0.0;
                }
                Some(self.after(tip))
            }
            Said::End(eraser) => {
                self.eraser = eraser.unwrap_or(self.eraser);
                None
            }
            // The pen came up, in an event that does not say that it is a pen.
            Said::Mouse(Tip::Up) if self.touching => {
                self.pressure = 0.0;
                Some(self.after(Tip::Up))
            }
            Said::Mouse(_) | Said::Other => None,
        };
    }

    /// The pen as it is after the tip did this, and whether it counts as touching.
    fn after(&mut self, tip: Tip) -> (Pen, bool) {
        match tip {
            Tip::Down => self.touching = true,
            Tip::Up | Tip::Above => self.touching = false,
            Tip::Same => {}
        }
        self.ignored &= self.touching;
        let pen = Pen { pressure: self.pressure, tilt: self.tilt, eraser: self.eraser };
        (pen, self.touching && !self.ignored)
    }
}

/// Nothing that a driver says may break a brush.
fn within(value: f64, least: f64, most: f64) -> f64 {
    if value.is_nan() { 0.0 } else { value.clamp(least, most) }
}

/// `kCGTabletEventPointPressure` of CGEventTypes.h.
const TABLET_POINT_PRESSURE: u32 = 19;

/// The pressure as finely as the tablet says it. For a mouse event, AppKit's `pressure` has only
/// 256 steps, which shows in thin lines.
fn pressure_of(event: &NSEvent) -> f32 {
    // SAFETY: the event of Core Graphics lives as long as this one.
    let underneath: *const CGEvent = unsafe { msg_send![event, CGEvent] };
    let fine = if underneath.is_null() {
        0.0
    } else {
        // SAFETY: a field of an event that lives.
        unsafe { CGEventGetDoubleValueField(underneath, TABLET_POINT_PRESSURE) }
    };
    // Some drivers only fill in the pressure of the mouse.
    // SAFETY: mouse events have a pressure.
    if fine > 0.0 { fine as f32 } else { unsafe { event.pressure() } }
}

/// Asks an event only what AppKit allows for its kind. Asking more raises an exception.
fn read(event: &NSEvent) -> Said {
    // SAFETY: every event has a type.
    let tip = match unsafe { event.r#type() } {
        NSEventType::LeftMouseDown | NSEventType::LeftMouseDragged => Tip::Down,
        NSEventType::LeftMouseUp => Tip::Up,
        NSEventType::MouseMoved => Tip::Above,
        NSEventType::RightMouseDown
        | NSEventType::RightMouseUp
        | NSEventType::RightMouseDragged
        | NSEventType::OtherMouseDown
        | NSEventType::OtherMouseUp
        | NSEventType::OtherMouseDragged => Tip::Same,
        NSEventType::TabletProximity => return Said::End(eraser_end(event)),
        _ => return Said::Other,
    };
    // SAFETY: mouse events have a subtype.
    match unsafe { event.subtype() } {
        NSEventSubtype::TabletPoint => {
            // SAFETY: mouse events of a tablet have a tilt and the buttons of the pen that are down.
            let (tilt, buttons) = unsafe { (event.tilt(), event.buttonMask()) };
            // OpenTabletDriver says "moved" and not "dragged" from when a button at the side comes
            // up until the tip does, so a line would end there. The buttons still have the tip.
            let held = tip == Tip::Above && buttons.contains(NSEventButtonMask::PenTip);
            let tip = if held { Tip::Same } else { tip };
            Said::Pen(tip, pressure_of(event), [tilt.x, tilt.y])
        }
        NSEventSubtype::TabletProximity => Said::Near(tip, eraser_end(event)),
        _ => Said::Mouse(tip),
    }
}

fn eraser_end(event: &NSEvent) -> Option<bool> {
    // SAFETY: only asked of events about a pen that comes near.
    match unsafe { event.pointingDeviceType() } {
        NSPointingDeviceType::Pen => Some(false),
        NSPointingDeviceType::Eraser => Some(true),
        _ => None,
    }
}

/// Looks at every event right before AppKit hands it to winit, and keeps what the pen says.
pub fn watch_pens(stylus: Rc<Cell<Stylus>>) {
    // Otherwise quick curves lose points.
    // SAFETY: a setting of this program only.
    unsafe { NSEvent::setMouseCoalescingEnabled(false) };
    let look = RcBlock::new(move |event: NonNull<NSEvent>| {
        // SAFETY: AppKit hands over an event that lives during this call.
        let said = read(unsafe { event.as_ref() });
        let mut now = stylus.get();
        now.note(said);
        stylus.set(now);
        event.as_ptr()
    });
    // SAFETY: AppKit calls the block on this thread, and the block gives back the event as it is.
    let watching =
        unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::Any, &look) };
    // It watches as long as the program runs.
    std::mem::forget(watching);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::null;

    use objc2::declare::ClassBuilder;
    use objc2::runtime::NSObject;
    use objc2::{ClassType, msg_send_id};
    use objc2_foundation::NSPoint;

    use super::*;

    /// Notes one event and returns what the pen says: how hard, and whether it touches.
    fn heard(stylus: &mut Stylus, said: Said) -> Option<(f32, bool)> {
        stylus.note(said);
        stylus.now().map(|(pen, touches)| (pen.pressure, touches))
    }

    fn pen(stylus: &Stylus) -> Pen {
        stylus.now().unwrap().0
    }

    const FLAT: [f64; 2] = [0.0; 2];

    #[test]
    fn a_thread_can_hurry() {
        unsafe extern "C" {
            fn qos_class_self() -> u32;
        }
        let class = std::thread::spawn(|| {
            // SAFETY: only asks about this thread.
            let before = unsafe { qos_class_self() };
            hurry();
            // SAFETY: the same.
            [before, unsafe { qos_class_self() }]
        });
        let [before, after] = class.join().unwrap();
        assert!(before != USER_INTERACTIVE && after == USER_INTERACTIVE);
    }

    #[test]
    fn held_letters_repeat() {
        repeat_held_letters();
        // SAFETY: only read.
        let accents = unsafe {
            NSUserDefaults::standardUserDefaults()
                .boolForKey(ns_string!("ApplePressAndHoldEnabled"))
        };
        assert!(!accents);
    }

    #[test]
    fn a_mouse_and_a_trackpad_stay_a_mouse() {
        let mut stylus = Stylus::default();
        for tip in [Tip::Above, Tip::Down, Tip::Same, Tip::Up] {
            assert_eq!(heard(&mut stylus, Said::Mouse(tip)), None);
        }
        assert_eq!(heard(&mut stylus, Said::Other), None);
    }

    #[test]
    fn a_pen_touches_from_down_to_up_and_says_how_hard() {
        let mut stylus = Stylus::default();
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Above, 0.0, FLAT)), Some((0.0, false)));
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Down, 0.25, FLAT)), Some((0.25, true)));
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Down, 0.75, FLAT)), Some((0.75, true)));
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Up, 0.0, FLAT)), Some((0.0, false)));
        assert_eq!(heard(&mut stylus, Said::Mouse(Tip::Above)), None);
    }

    #[test]
    fn a_pen_leans_as_drawer_counts_it() {
        let mut stylus = Stylus::default();
        // AppKit says: half way to the right, and half way away from the user.
        stylus.note(Said::Pen(Tip::Down, 0.5, [0.5, 0.5]));
        assert_eq!(pen(&stylus).tilt, [45.0, -45.0]);
        stylus.note(Said::Pen(Tip::Down, 0.5, [-1.0, -0.2]));
        assert_eq!(pen(&stylus).tilt, [-90.0, 18.0]);
    }

    #[test]
    fn wild_numbers_of_a_driver_are_kept_in_bounds() {
        let mut stylus = Stylus::default();
        stylus.note(Said::Pen(Tip::Down, f32::NAN, [f64::NAN, 7.0]));
        assert_eq!((pen(&stylus).pressure, pen(&stylus).tilt), (0.0, [0.0, -90.0]));
        stylus.note(Said::Pen(Tip::Down, 3.0, [-7.0, f64::NEG_INFINITY]));
        assert_eq!((pen(&stylus).pressure, pen(&stylus).tilt), (1.0, [-90.0, 90.0]));
    }

    #[test]
    fn which_end_of_a_pen_is_near_is_kept_until_it_is_said_again() {
        let mut stylus = Stylus::default();
        assert_eq!(heard(&mut stylus, Said::End(Some(true))), None);
        stylus.note(Said::Pen(Tip::Down, 0.5, FLAT));
        assert!(pen(&stylus).eraser);
        stylus.note(Said::Near(Tip::Above, None));
        assert!(pen(&stylus).eraser);
        stylus.note(Said::Near(Tip::Above, Some(false)));
        assert!(!pen(&stylus).eraser);
    }

    #[test]
    fn the_first_news_of_a_pen_that_comes_near_is_a_pen_above_the_tablet() {
        let mut stylus = Stylus::default();
        stylus.note(Said::Pen(Tip::Down, 0.8, FLAT));
        stylus.note(Said::Pen(Tip::Up, 0.8, FLAT));
        // Not a mouse, and not pressing, whatever was before.
        assert_eq!(heard(&mut stylus, Said::Near(Tip::Above, Some(false))), Some((0.0, false)));
    }

    #[test]
    fn a_pen_that_comes_up_without_saying_so_ends_the_stroke() {
        let mut stylus = Stylus::default();
        stylus.note(Said::Pen(Tip::Down, 0.5, FLAT));
        // A mouse that moves meanwhile changes nothing.
        assert_eq!(heard(&mut stylus, Said::Mouse(Tip::Above)), None);
        assert_eq!(heard(&mut stylus, Said::Mouse(Tip::Down)), None);
        assert_eq!(heard(&mut stylus, Said::Mouse(Tip::Up)), Some((0.0, false)));
        // It ended once. After that a click is the click of a mouse.
        assert_eq!(heard(&mut stylus, Said::Mouse(Tip::Up)), None);
    }

    #[test]
    fn a_button_at_the_side_changes_nothing_about_the_tip() {
        let mut stylus = Stylus::default();
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Same, 0.0, FLAT)), Some((0.0, false)));
        stylus.note(Said::Pen(Tip::Down, 0.5, FLAT));
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Same, 0.5, FLAT)), Some((0.5, true)));
    }

    #[test]
    fn a_stroke_that_was_lost_goes_on_only_after_the_tip_came_up() {
        let mut stylus = Stylus::default();
        assert!(!stylus.lose_stroke());
        stylus.note(Said::Pen(Tip::Down, 0.5, FLAT));
        assert!(stylus.lose_stroke());
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Down, 0.5, FLAT)), Some((0.5, false)));
        stylus.note(Said::Pen(Tip::Up, 0.0, FLAT));
        assert_eq!(heard(&mut stylus, Said::Pen(Tip::Down, 0.5, FLAT)), Some((0.5, true)));
    }

    // Events like those of the tablet driver, made in this process and never sent

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut CGEvent;
        fn CGEventCreateMouseEvent(
            source: *const c_void,
            kind: u32,
            place: NSPoint,
            button: u32,
        ) -> *mut CGEvent;
        fn CGEventSetType(event: *mut CGEvent, kind: u32);
        fn CGEventSetIntegerValueField(event: *mut CGEvent, field: u32, value: i64);
        fn CGEventSetDoubleValueField(event: *mut CGEvent, field: u32, value: f64);
        fn CFRelease(object: *const c_void);
    }

    // Numbers from CGEventTypes.h of Apple.
    const LEFT_DOWN: u32 = 1;
    const LEFT_UP: u32 = 2;
    const MOVED: u32 = 5;
    const DRAGGED: u32 = 6;
    const SCROLLED: u32 = 22;
    const PROXIMITY: u32 = 24;
    const OTHER_DOWN: u32 = 25;
    const MOUSE_PRESSURE: u32 = 2;
    const SUBTYPE: u32 = 7;
    const BUTTONS: u32 = 18;
    const TABLET_PRESSURE: u32 = 19;
    const TILT_X: u32 = 20;
    const TILT_Y: u32 = 21;
    const POINTER_TYPE: u32 = 37;
    const IN_PIXELS: u32 = 88;
    const PHASE: u32 = 99;
    const MOMENTUM: u32 = 123;
    const ENTERS: u32 = 38;

    /// An event of AppKit made of one of Core Graphics, as it arrives from the system. Making one
    /// needs no permission, only sending it would.
    fn made(kind: u32, place: [f64; 2], fill: impl FnOnce(*mut CGEvent)) -> Retained<NSEvent> {
        // SAFETY: a new event of ours.
        let event = unsafe {
            if kind == PROXIMITY || kind == SCROLLED {
                let event = CGEventCreate(null());
                CGEventSetType(event, kind);
                event
            } else {
                CGEventCreateMouseEvent(null(), kind, NSPoint::new(place[0], place[1]), 2)
            }
        };
        assert!(!event.is_null());
        fill(event);
        // SAFETY: AppKit keeps what it needs of it.
        let made: Option<Retained<NSEvent>> =
            unsafe { msg_send_id![NSEvent::class(), eventWithCGEvent: event] };
        // SAFETY: we made it.
        unsafe { CFRelease(event.cast()) };
        made.expect("AppKit makes an event of it")
    }

    fn set(event: *mut CGEvent, field: u32, value: i64) {
        // SAFETY: an event that lives.
        unsafe { CGEventSetIntegerValueField(event, field, value) };
    }

    /// As the driver fills in an event of a pen that is near enough to feel.
    fn feels(event: *mut CGEvent, pressure: f64, tilt: [f64; 2]) {
        set(event, SUBTYPE, 1);
        let fields = [
            (MOUSE_PRESSURE, pressure),
            (TABLET_PRESSURE, pressure),
            (TILT_X, tilt[0]),
            (TILT_Y, tilt[1]),
        ];
        for (field, value) in fields {
            // SAFETY: an event that lives.
            unsafe { CGEventSetDoubleValueField(event, field, value) };
        }
    }

    /// As the driver fills in the first event of a pen that comes near. 1 is the tip, 3 the eraser.
    fn comes_near(event: *mut CGEvent, end: i64) {
        set(event, POINTER_TYPE, end);
        set(event, ENTERS, 1);
    }

    #[test]
    fn events_are_read_as_the_tablet_driver_sends_them() {
        let place = [100.0, 100.0];
        // An ordinary mouse, and a trackpad with its own kind of events.
        assert_eq!(read(&made(MOVED, place, |_| {})), Said::Mouse(Tip::Above));
        let trackpad = made(LEFT_DOWN, place, |event| set(event, SUBTYPE, 3));
        assert_eq!(read(&trackpad), Said::Mouse(Tip::Down));
        assert_eq!(read(&made(LEFT_UP, place, |_| {})), Said::Mouse(Tip::Up));
        assert_eq!(read(&made(SCROLLED, place, |_| {})), Said::Other);

        let touching = made(DRAGGED, place, |event| feels(event, 0.25, [0.5, -0.5]));
        let Said::Pen(Tip::Down, pressure, tilt) = read(&touching) else {
            panic!("{:?}", read(&touching));
        };
        // As finely as the driver says it, not in the 256 steps of a mouse.
        let near = |a: f64, b: f64| (a - b).abs() < 0.0001;
        assert!(
            near(pressure.into(), 0.25) && near(tilt[0], 0.5) && near(tilt[1], -0.5),
            "{pressure} {tilt:?}"
        );
        // A driver that only fills in the pressure of a mouse still counts.
        let coarse = made(DRAGGED, place, |event| {
            set(event, SUBTYPE, 1);
            // SAFETY: an event that lives.
            unsafe { CGEventSetDoubleValueField(event, MOUSE_PRESSURE, 0.5) };
        });
        let Said::Pen(_, pressure, _) = read(&coarse) else { panic!("{:?}", read(&coarse)) };
        assert!((pressure - 0.5).abs() < 0.01, "{pressure}");
        let button = made(OTHER_DOWN, place, |event| feels(event, 0.0, FLAT));
        assert!(matches!(read(&button), Said::Pen(Tip::Same, ..)));

        for (end, eraser) in [(1, false), (3, true)] {
            let first = made(MOVED, place, |event| {
                set(event, SUBTYPE, 2);
                comes_near(event, end);
            });
            assert_eq!(read(&first), Said::Near(Tip::Above, Some(eraser)));
            let alone = made(PROXIMITY, place, |event| comes_near(event, end));
            assert_eq!(read(&alone), Said::End(Some(eraser)));
        }
    }

    #[test]
    fn a_button_at_the_side_that_comes_up_does_not_lift_the_tip() {
        let place = [100.0, 100.0];
        // The driver says which buttons of the pen are down, and 1 is the tip.
        let pen = |kind, buttons| {
            made(kind, place, |event| {
                feels(event, 0.5, FLAT);
                set(event, BUTTONS, buttons);
            })
        };
        let mut stylus = Stylus::default();
        let mut touches =
            |event: Retained<NSEvent>| heard(&mut stylus, read(&event)).map(|two| two.1);
        assert_eq!(touches(pen(LEFT_DOWN, 1)), Some(true));
        // From when a button at the side comes up, the driver says "moved" and not "dragged".
        for _ in 0..2 {
            assert_eq!(touches(pen(MOVED, 1)), Some(true));
        }
        // Above the tablet the tip is not among them.
        assert_eq!(touches(pen(MOVED, 0)), Some(false));
        // It does not begin a stroke that never touched down.
        assert_eq!(touches(pen(MOVED, 1)), Some(false));
    }

    /// An event that scrolls in pixels, as a device (0) or a program (its number) sends it.
    fn scrolls(phase: i64, momentum: i64, from: i64) -> Retained<NSEvent> {
        made(SCROLLED, [100.0, 100.0], |event| {
            let fields = [(IN_PIXELS, 1), (PHASE, phase), (MOMENTUM, momentum), (MADE_BY, from)];
            for (field, value) in fields {
                set(event, field, value);
            }
        })
    }

    #[test]
    fn fingers_move_and_every_kind_of_wheel_zooms() {
        const BEGIN: i64 = 1;
        const GO_ON: i64 = 2;
        const END: i64 = 4;
        const DEVICE: i64 = 0;
        const PROGRAM: i64 = 4711;
        let mut scrolling = Scrolling::default();
        let mut is_wheel = |phase, momentum, from| {
            scrolling.note(&scrolls(phase, momentum, from));
            scrolling.wheel
        };
        // Fingers, and what the system goes on with when they are gone, whoever makes that.
        for (phase, momentum, from) in [
            (BEGIN, 0, DEVICE),
            (GO_ON, 0, DEVICE),
            (END, 0, DEVICE),
            (0, 1, DEVICE),
            (0, 2, PROGRAM),
            (0, 3, PROGRAM),
        ] {
            assert!(!is_wheel(phase, momentum, from), "{phase} {momentum} {from}");
        }
        // A wheel that counts in pixels never says when it is touched.
        assert!(is_wheel(0, 0, DEVICE));
        assert!(is_wheel(0, 0, PROGRAM));
        // Fingers right after it are fingers.
        assert!(!is_wheel(GO_ON, 0, DEVICE));
        // A program that makes the wheel smooth imitates all of it.
        for (phase, momentum) in [(BEGIN, 0), (GO_ON, 0), (END, 0), (0, 1), (0, 2), (0, 3)] {
            assert!(is_wheel(phase, momentum, PROGRAM), "{phase} {momentum}");
        }
        assert!(!is_wheel(BEGIN, 0, DEVICE));
    }

    #[test]
    fn a_window_fits_on_the_screen() {
        let rect =
            |x, y, width, height| NSRect::new(NSPoint::new(x, y), NSSize::new(width, height));
        // An upright screen with a menu bar above and the Dock below.
        let room = rect(0.0, 80.0, 1080.0, 1800.0);
        assert_eq!(fit(rect(-100.0, 700.0, 1280.0, 828.0), room), rect(0.0, 566.0, 1080.0, 828.0));
        // The screen of a small MacBook, beside another one.
        let room = rect(1080.0, 70.0, 1440.0, 806.0);
        let high = fit(rect(1160.0, 40.0, 1280.0, 828.0), room);
        assert_eq!(high, rect(1160.0, 70.0, 1280.0, 806.0));
        // What fits stays where it is.
        assert_eq!(fit(high, room), high);
    }

    #[test]
    fn places_of_a_tablet_keep_their_fractions() {
        let event = made(MOVED, [100.25, 200.75], |event| feels(event, 0.0, FLAT));
        // Without a window this is the place on the screen, counted from below.
        // SAFETY: only read.
        let place = unsafe { event.locationInWindow() };
        assert!((place.x - 100.25).abs() < 1e-9, "{}", place.x);
        assert!((place.y.rem_euclid(1.0) - 0.25).abs() < 1e-9, "{}", place.y);
    }

    #[test]
    fn the_delegate_asks_before_it_ends_and_hands_over_the_first_file() {
        let class = ClassBuilder::new("DrawerTestDelegate", NSObject::class()).unwrap().register();
        assert!(teach(class));
        assert!(teach(class), "doing it twice must be harmless");

        let may_end = Rc::new(Cell::new(false));
        let opened = Rc::new(RefCell::new(Vec::new()));
        let (asked, got) = (Rc::clone(&may_end), Rc::clone(&opened));
        let asks = Asks {
            quit: Box::new(move || asked.get()),
            open: Box::new(move |file| got.borrow_mut().push(file)),
        };
        assert!(ASKS.with(|here| here.set(asks)).is_ok());

        // SAFETY: a new object of the class above.
        let delegate: Retained<NSObject> = unsafe { msg_send_id![class, new] };
        let nobody: *const AnyObject = null();
        let end = || -> NSApplicationTerminateReply {
            // SAFETY: the method that `teach` added.
            unsafe { msg_send![&*delegate, applicationShouldTerminate: nobody] }
        };
        assert_eq!(end(), NSApplicationTerminateReply::NSTerminateCancel);
        may_end.set(true);
        assert_eq!(end(), NSApplicationTerminateReply::NSTerminateNow);

        // A web page, a folder, and two files. The first file counts.
        let folder = std::env::temp_dir().join(format!("drawer-urls-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (first, second) = (folder.join("cat \u{1f408}.drawer"), folder.join("dog.png"));
        std::fs::write(&first, b"").unwrap();
        std::fs::write(&second, b"").unwrap();
        // SAFETY: only makes URLs.
        let file = |path: &Path| unsafe {
            NSURL::fileURLWithPath(&NSString::from_str(path.to_str().unwrap()))
        };
        // SAFETY: only makes a URL.
        let page = unsafe { NSURL::URLWithString(ns_string!("https://example.com/cat.png")) };
        let urls =
            NSArray::from_vec(vec![page.unwrap(), file(&folder), file(&first), file(&second)]);
        // SAFETY: the method that `teach` added, with what it takes.
        let _: () = unsafe { msg_send![&*delegate, application: nobody, openURLs: &*urls] };
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(*opened.borrow(), [first]);
    }

    // What the studio does about all of this, without a window

    mod studio_tests {
        use std::path::{Path, PathBuf};
        use std::time::{Duration, Instant};

        use canvas::Document;
        use input::Pen;

        use crate::headless::{Headless, write_png};
        use crate::options::Options;
        use crate::shared::{Question, Tool, lock};
        use crate::studio::{Action, Answer, Button, Hand, Message, Wish};

        fn start(folder: Option<&Path>) -> Headless {
            let recovery = folder.map(|folder| folder.join("recovery"));
            let options = Options { canvas: [800, 600], recovery, ..Default::default() };
            Headless::start([1200, 800], 1.0, &options).unwrap()
        }

        struct Folder(PathBuf);

        impl Folder {
            fn new(name: &str) -> Self {
                let name = format!("drawer-mac-{name}-{}", std::process::id());
                let folder = std::env::temp_dir().join(name);
                std::fs::create_dir_all(&folder).unwrap();
                Self(folder)
            }

            /// A saved drawing with a line in it.
            fn drawing(&self, name: &str) -> PathBuf {
                let file = self.0.join(name);
                let mut drawer = start(None);
                draw(&mut drawer);
                drawer.save(&file).unwrap();
                drawer.crew.stop();
                file
            }
        }

        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn draw(drawer: &mut Headless) {
            drawer.line(&[[100.0, 100.0], [600.0, 400.0]], [3000.0; 2]);
        }

        fn question(drawer: &Headless) -> Option<Question> {
            lock(&drawer.crew.shared().status).question.clone()
        }

        /// As the window does: it hears news, and then opens what waits.
        fn hear(drawer: &mut Headless, message: Message) {
            drawer.crew.studio.hear(message);
            drawer.crew.studio.open_waiting();
        }

        fn answer(drawer: &mut Headless, answer: Answer) {
            drawer.crew.studio.act(Action::Answer(answer));
            drawer.crew.studio.open_waiting();
        }

        fn wait(drawer: &mut Headless, wanted: impl Fn(&Message) -> bool) {
            let message = drawer.wait_for(wanted).unwrap();
            hear(drawer, message);
        }

        fn wait_for_question(drawer: &mut Headless) {
            let begun = Instant::now();
            while question(drawer).is_none() {
                assert!(begun.elapsed() < Duration::from_secs(20), "no question came");
                drawer.document().unwrap();
            }
        }

        fn title(drawer: &Headless) -> String {
            drawer.crew.studio.title()
        }

        fn painted(document: &Document) -> bool {
            let mut layers = document.layers.iter();
            layers.any(|layer| (0..layer.tiles.len()).any(|i| layer.tiles.get(i).is_some()))
        }

        #[test]
        fn quitting_asks_only_while_something_could_be_lost() {
            let folder = Folder::new("quit");
            let mut drawer = start(None);
            assert!(!drawer.crew.studio.at_risk());
            draw(&mut drawer);
            assert!(drawer.crew.studio.at_risk());
            // Also in the middle of a stroke.
            drawer.hand(Hand::Down);
            hear(&mut drawer, Message::Quit);
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            drawer.hand(Hand::Up);
            answer(&mut drawer, Answer::Cancel);
            assert_eq!(drawer.crew.studio.wish(), None);

            // While it is being saved, too.
            drawer.crew.studio.hear(Message::SaveTo(Some(folder.0.join("a.drawer"))));
            assert!(drawer.crew.studio.at_risk());
            wait(&mut drawer, |m| matches!(m, Message::Saved { .. }));
            assert!(!drawer.crew.studio.at_risk());
            // Then quitting is closing the window.
            hear(&mut drawer, Message::Quit);
            assert_eq!((question(&drawer), drawer.crew.studio.wish()), (None, Some(Wish::Close)));

            // What is lifted counts too, to be safe.
            drawer.crew.studio.act(Action::Use(Tool::Move));
            assert!(drawer.crew.studio.at_risk());
            drawer.crew.stop();
        }

        #[test]
        fn a_file_from_finder_asks_about_unsaved_work_first() {
            let folder = Folder::new("finder");
            let file = folder.drawing("cat.drawer");
            let mut drawer = start(None);
            draw(&mut drawer);
            hear(&mut drawer, Message::OpenThis(file.clone()));
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            answer(&mut drawer, Answer::Cancel);
            assert!(!title(&drawer).contains("cat"), "{}", title(&drawer));

            hear(&mut drawer, Message::OpenThis(file));
            answer(&mut drawer, Answer::DontSave);
            wait(&mut drawer, |m| matches!(m, Message::Opened { .. }));
            assert_eq!(title(&drawer), "cat - Drawer");

            // A picture becomes a drawing of its own.
            let picture = folder.0.join("dog.png");
            write_png(&picture, [3, 2], &[90; 18]).unwrap();
            hear(&mut drawer, Message::OpenThis(picture));
            wait(&mut drawer, |m| matches!(m, Message::Picture { .. }));
            assert!(title(&drawer).contains("dog"), "{}", title(&drawer));
            assert_eq!(drawer.document().unwrap().0.width(), 3);
            drawer.crew.stop();
        }

        #[test]
        fn a_file_from_finder_waits_for_other_questions_and_the_hand() {
            let folder = Folder::new("waits");
            let file = folder.drawing("cat.drawer");
            let mut drawer = start(None);
            drawer.crew.studio.act(Action::New);
            let asked = question(&drawer);
            assert!(matches!(asked, Some(Question::NewSize(_))), "{asked:?}");
            hear(&mut drawer, Message::OpenThis(file.clone()));
            assert_eq!(question(&drawer), asked);
            answer(&mut drawer, Answer::Cancel);
            wait(&mut drawer, |m| matches!(m, Message::Opened { .. }));
            assert_eq!(title(&drawer), "cat - Drawer");

            // Not in the middle of a stroke either.
            draw(&mut drawer);
            drawer.hand(Hand::Down);
            hear(&mut drawer, Message::OpenThis(file));
            assert_eq!(question(&drawer), None);
            drawer.hand(Hand::Up);
            drawer.crew.studio.open_waiting();
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            drawer.crew.stop();
        }

        #[test]
        fn a_file_from_finder_and_a_drawing_left_by_a_crash_are_both_kept() {
            let folder = Folder::new("finder-crash");
            let file = folder.drawing("cat.drawer");
            let mut crashed = start(Some(&folder.0));
            draw(&mut crashed);
            crashed.crew.studio.rescue();
            crashed.crew.stop();

            // The question is on the screen when the file comes: it waits for the answer.
            let mut drawer = start(Some(&folder.0));
            wait_for_question(&mut drawer);
            hear(&mut drawer, Message::OpenThis(file.clone()));
            assert!(matches!(question(&drawer), Some(Question::Recover { .. })));
            answer(&mut drawer, Answer::Cancel);
            wait(&mut drawer, |m| matches!(m, Message::Opened { .. }));
            assert_eq!(title(&drawer), "cat - Drawer");
            drawer.crew.stop();

            // Restored first, then the file, which asks to save what was restored.
            let mut drawer = start(Some(&folder.0));
            wait_for_question(&mut drawer);
            hear(&mut drawer, Message::OpenThis(file.clone()));
            answer(&mut drawer, Answer::Restore);
            assert_eq!(question(&drawer), None);
            wait(&mut drawer, |m| matches!(m, Message::Restored { .. }));
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            assert!(title(&drawer).starts_with('\u{2022}'), "{}", title(&drawer));
            assert!(painted(&drawer.document().unwrap().0));
            answer(&mut drawer, Answer::Cancel);
            drawer.crew.studio.rescue();
            drawer.crew.stop();

            // Opened already when the question comes, as at a start by a double click: restored
            // work comes first then, too, and the file is opened again after it.
            let mut drawer = start(Some(&folder.0));
            wait_for_question(&mut drawer);
            lock(&drawer.crew.shared().status).question = None;
            hear(&mut drawer, Message::OpenThis(file));
            wait(&mut drawer, |m| matches!(m, Message::Opened { .. }));
            hear(&mut drawer, Message::Found { name: "New drawing".into(), minutes: 0 });
            answer(&mut drawer, Answer::Restore);
            wait(&mut drawer, |m| matches!(m, Message::Restored { .. }));
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            answer(&mut drawer, Answer::DontSave);
            wait(&mut drawer, |m| matches!(m, Message::Opened { .. }));
            assert_eq!(title(&drawer), "cat - Drawer");
            drawer.crew.stop();
        }

        #[test]
        fn a_drag_that_leaves_the_window_goes_on_there() {
            let mut drawer = start(None);
            let at = drawer.time;
            drawer.hand(Hand::Move([600.0, 400.0]));
            let view = |drawer: &Headless| lock(&drawer.crew.shared().show).motion.view();
            let before = view(&drawer);
            drawer.crew.studio.held.space = true;
            assert!(drawer.crew.studio.button_down(Button::Left, at));
            // The panels are not told, or they would think that the button stays down.
            assert!(!drawer.crew.studio.pointer_left(at));
            drawer.hand(Hand::Move([1300.0, 400.0]));
            drawer.crew.studio.button_up(Button::Left, at);
            // Not a step is lost.
            let moved = (view(&drawer).middle[0] - before.middle[0]) * before.zoom;
            assert!((moved + 700.0).abs() < 1.0, "{moved}");
            // With a free hand they have to know.
            assert!(drawer.crew.studio.pointer_left(at));
            drawer.crew.stop();
        }

        #[test]
        fn a_pen_ends_its_stroke_however_it_comes_up() {
            let mut drawer = start(None);
            draw(&mut drawer);
            let place = lock(&drawer.crew.shared().show).pointer.unwrap();
            let pen = Pen { pressure: 0.5, tilt: [0.0; 2], eraser: false };
            let at = drawer.time;
            let pointer = |drawer: &Headless| lock(&drawer.crew.shared().show).pointer;
            let studio = |drawer: &mut Headless, touches| {
                drawer.crew.studio.pen(place, pen, touches, at);
                drawer.crew.studio.is_busy()
            };

            // Lifted where the window hears no place, and lifted twice.
            assert!(studio(&mut drawer, true));
            drawer.crew.studio.pen_lifted(at);
            drawer.crew.studio.pen_lifted(at);
            assert!(!drawer.crew.studio.is_busy());

            // Out of the window a pen that touches goes on, one above the tablet is gone.
            assert!(studio(&mut drawer, true));
            drawer.crew.studio.pointer_left(at);
            assert!(drawer.crew.studio.is_busy());
            assert!(!studio(&mut drawer, false));
            drawer.crew.studio.pointer_left(at);
            assert_eq!(pointer(&drawer), None);
            drawer.crew.studio.mouse(Some(place), at);
            assert_eq!(pointer(&drawer), Some(place));

            // The window lost the keyboard: as the window does it then.
            assert!(studio(&mut drawer, true));
            drawer.crew.studio.pen_gone(at);
            drawer.crew.studio.let_go(at);
            // Until the tip comes up, the tablet says that it does not touch.
            assert!(!studio(&mut drawer, false));
            assert!(studio(&mut drawer, true));
            drawer.crew.stop();
        }
    }
}
