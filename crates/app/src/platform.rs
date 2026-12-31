//! Everything that is different on Windows is in this one file, and what a Mac does differently
//! starts here: it is in `mac.rs`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use input::Pen;
use winit::error::EventLoopError;
#[cfg(target_os = "macos")]
use winit::event_loop::EventLoopProxy;
use winit::event_loop::{EventLoop, EventLoopBuilder};
use winit::window::{Window, WindowAttributes};

#[cfg(target_os = "macos")]
pub use crate::mac::{Scrolling, bring_forward, note_recent, remember_place, with_command};
#[cfg(target_os = "macos")]
use crate::shortcuts::Shortcuts;
#[cfg(target_os = "macos")]
use crate::studio::Action;
#[cfg(target_os = "macos")]
use crate::studio::Message;
#[cfg(target_os = "macos")]
use crate::{mac, mac_menus, menus};

/// What drawing tablets say, as soon as it arrives from the system.
#[derive(Clone, Default)]
pub struct Tablet {
    /// Where a tablet that poses as a mouse says the pointer is, on the whole desktop and with
    /// fractions of a pixel. Windows itself moves the pointer only by whole pixels, which makes
    /// lines jagged.
    fine: Rc<Cell<Option<[f64; 2]>>>,
    /// From tablets that say more, such as pressure.
    pen: Rc<RefCell<Vec<PenNews>>>,
    /// A Mac says that with its mouse events: here is what goes with the one that is handled now.
    #[cfg(target_os = "macos")]
    stylus: Rc<Cell<mac::Stylus>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(windows), expect(dead_code, reason = "only Windows sends them"))]
pub enum PenNews {
    /// In pixels of the whole desktop, with fractions.
    At { desktop: [f64; 2], pen: Pen, touches: bool },
    /// Out of reach, or over another window.
    Gone,
}

impl Tablet {
    /// Makes a place from the system, in pixels of the window, finer if the tablet knows better.
    pub fn refine(&self, window: &Window, place: [f64; 2]) -> [f64; 2] {
        let place = exact(place);
        let corner = window.inner_position().map(|corner| [corner.x, corner.y].map(f64::from));
        match (self.fine.get(), corner) {
            (Some(fine), Ok(corner)) => finer(place, [fine[0] - corner[0], fine[1] - corner[1]]),
            _ => place,
        }
    }

    /// Everything that pens did since the last time, the oldest first.
    pub fn take_pen(&self) -> Vec<PenNews> {
        self.pen.take()
    }

    /// The pen of the event that is handled now, and whether it touches. `None` is a mouse.
    #[cfg(target_os = "macos")]
    pub fn pen_now(&self) -> Option<(Pen, bool)> {
        self.stylus.get().now()
    }

    /// The window lost the keyboard. Returns whether the tip was down: then that stroke is over.
    #[cfg(target_os = "macos")]
    pub fn lose_stroke(&self) -> bool {
        let mut stylus = self.stylus.get();
        let was_down = stylus.lose_stroke();
        self.stylus.set(stylus);
        was_down
    }
}

/// Windows says which pixel, the middle of which is half a pixel further. A Mac says exactly
/// where, with fractions.
fn exact(place: [f64; 2]) -> [f64; 2] {
    if cfg!(target_os = "macos") { place } else { place.map(|v| v + 0.5) }
}

/// The fine place only counts if it is about the same pixel. An ordinary mouse never sends one,
/// so an old one from a tablet could still be there.
fn finer(place: [f64; 2], fine: [f64; 2]) -> [f64; 2] {
    let near = (0..2).all(|i| (place[i] - fine[i]).abs() <= 1.0);
    if near { fine } else { place }
}

/// The icon in the title of the window and in the taskbar, which `build.rs` put into the program.
#[cfg(windows)]
pub fn with_icon(window: WindowAttributes) -> WindowAttributes {
    use winit::dpi::PhysicalSize;
    use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
    use winit::window::Icon;
    // As big as on a screen that shows everything twice as big. Windows makes them smaller.
    let icon = |side| Icon::from_resource(1, Some(PhysicalSize::new(side, side))).ok();
    window.with_window_icon(icon(32)).with_taskbar_icon(icon(64))
}

#[cfg(not(windows))]
pub fn with_icon(window: WindowAttributes) -> WindowAttributes {
    window
}

pub fn event_loop<T: 'static>() -> Result<(EventLoop<T>, Tablet), EventLoopError> {
    let tablet = Tablet::default();
    let event_loop = builder(&tablet).build()?;
    #[cfg(target_os = "macos")]
    mac::watch_pens(Rc::clone(&tablet.stylus));
    Ok((event_loop, tablet))
}

/// Answers when the system wants to end the program, and passes on the files that it opens.
/// Returns where to say whether unsaved work would be lost.
#[cfg(target_os = "macos")]
pub fn listen_to_system(proxy: &EventLoopProxy<Message>) -> Rc<Cell<bool>> {
    mac::repeat_held_letters();
    let at_risk = Rc::new(Cell::new(false));
    let (asked, quit, open) = (Rc::clone(&at_risk), proxy.clone(), proxy.clone());
    mac::listen(
        move || {
            if asked.get() {
                // The question about unsaved work comes first.
                drop(quit.send_event(Message::Quit));
            }
            !asked.get()
        },
        move |file| drop(open.send_event(Message::OpenThis(file))),
    );
    at_risk
}

#[cfg_attr(not(windows), expect(unused_variables, reason = "only Windows reads them here"))]
fn builder<T: 'static>(tablet: &Tablet) -> EventLoopBuilder<T> {
    #[cfg_attr(not(windows), expect(unused_mut, reason = "only Windows changes it"))]
    let mut builder = EventLoop::with_user_event();
    #[cfg(windows)]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        let tablet = tablet.clone();
        builder.with_msg_hook(move |message| {
            // SAFETY: winit hands over a message that it just got from Windows.
            let message = unsafe { &*message.cast() };
            if let Some(news) = windows::pen_news(message) {
                tablet.pen.borrow_mut().extend(news);
                // Winit makes a finger of a pen, and Windows a mouse. Both would be too much.
                return true;
            }
            if let Some(fine) = windows::fine_place(message) {
                tablet.fine.set(Some(fine));
            }
            false
        });
    }
    builder
}

/// The menus of the program in the bar of the system. `look` says what they show, and `choose`
/// hears what is chosen.
#[cfg(target_os = "macos")]
pub fn add_menus(
    look: impl Fn() -> (menus::Now, Shortcuts) + 'static,
    choose: impl Fn(Action) + 'static,
) {
    mac_menus::add(look, choose);
}

/// Before the window is used.
pub fn prepare(window: &Window) {
    #[cfg(windows)]
    windows::prepare(window);
    // The menu of winit is there by now.
    #[cfg(target_os = "macos")]
    mac::add_window_menu();
    #[cfg(not(windows))]
    let _ = window;
}

/// The window goes to where it can get its first picture, without being seen.
pub fn appear_unseen(window: &Window) {
    #[cfg(target_os = "macos")]
    mac::appear_unseen(window);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

/// The window has its first picture.
pub fn appear(window: &Window) {
    #[cfg(target_os = "macos")]
    mac::appear(window);
    #[cfg(not(target_os = "macos"))]
    window.set_visible(true);
}

/// For a thread that the hand waits for. When a Mac is busy, it lets other programs go first
/// unless a thread says this. Windows runs all threads as they are.
pub fn hurry() {
    #[cfg(target_os = "macos")]
    mac::hurry();
}

#[cfg(windows)]
mod windows {
    use std::sync::atomic::{AtomicIsize, Ordering};

    use input::Pen;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows_sys::Win32::UI::Controls::SetWindowFeedbackSetting;
    use windows_sys::Win32::UI::Input::Pointer::{
        GetPointerDeviceRects, GetPointerPenInfoHistory, GetPointerType, POINTER_PEN_INFO,
    };
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RAWINPUT, RAWINPUTHEADER, RAWMOUSE, RID_INPUT, RIM_TYPEMOUSE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, GetSystemMetrics, MSG, PT_PEN, SC_KEYMENU,
        SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, SetPropW, SetWindowLongPtrW, WM_INPUT, WM_POINTERCAPTURECHANGED,
        WM_POINTERDOWN, WM_POINTERLEAVE, WM_POINTERUP, WM_POINTERUPDATE, WM_SYSCOMMAND,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use winit::window::Window;

    use super::{PenNews, finer};

    const ABSOLUTE: u16 = 1;
    const WHOLE_DESKTOP: u16 = 2;

    // From the documentation of Windows.
    const IN_CONTACT: u32 = 4;
    const PEN_INVERTED: u32 = 2;
    const PEN_ERASER: u32 = 4;
    const HAS_PRESSURE: u32 = 1;
    const FULL_PRESSURE: f32 = 1024.0;

    /// `None` if the message is not about a pen.
    pub fn pen_news(message: &MSG) -> Option<Vec<PenNews>> {
        if !matches!(
            message.message,
            WM_POINTERDOWN
                | WM_POINTERUPDATE
                | WM_POINTERUP
                | WM_POINTERLEAVE
                | WM_POINTERCAPTURECHANGED
        ) {
            return None;
        }
        let id = (message.wParam & 0xffff) as u32;
        let mut kind = 0;
        // SAFETY: Windows only writes the kind.
        if unsafe { GetPointerType(id, &mut kind) } == 0 || kind != PT_PEN {
            return None;
        }
        if matches!(message.message, WM_POINTERLEAVE | WM_POINTERCAPTURECHANGED) {
            return Some(vec![PenNews::Gone]);
        }
        // Everything since the last message, so no place is lost if Drawer was busy.
        let mut count = 0;
        // SAFETY: without space for the answer, Windows only says how much it needs.
        if unsafe { GetPointerPenInfoHistory(id, &mut count, std::ptr::null_mut()) } == 0 {
            return Some(Vec::new());
        }
        // SAFETY: all zeros is a possible value.
        let mut all = vec![unsafe { std::mem::zeroed::<POINTER_PEN_INFO>() }; count as usize];
        // SAFETY: there is space for `count` of them.
        if unsafe { GetPointerPenInfoHistory(id, &mut count, all.as_mut_ptr()) } == 0 {
            return Some(Vec::new());
        }
        all.truncate(count as usize);
        let rects = all.first().and_then(|newest| {
            let (mut device, mut display) = (NOWHERE, NOWHERE);
            let source = newest.pointerInfo.sourceDevice;
            // SAFETY: Windows writes the two rectangles.
            let known = unsafe { GetPointerDeviceRects(source, &mut device, &mut display) } != 0;
            known.then_some((device, display))
        });
        // The newest comes first.
        Some(all.iter().rev().map(|info| pen_at(info, rects)).collect())
    }

    const NOWHERE: RECT = RECT { left: 0, top: 0, right: 0, bottom: 0 };

    /// `rects`: how big the tablet is, and the part of the desktop that belongs to it.
    pub fn pen_at(info: &POINTER_PEN_INFO, rects: Option<(RECT, RECT)>) -> PenNews {
        let about = &info.pointerInfo;
        // "Raw" is where the pen is. Without it Windows guesses where it will be soon.
        let POINT { x, y } = about.ptPixelLocationRaw;
        let pixel = [f64::from(x) + 0.5, f64::from(y) + 0.5];
        let desktop = rects.map_or(pixel, |(device, display)| {
            let POINT { x, y } = about.ptHimetricLocationRaw;
            let place = |at: i32, device: [i32; 2], display: [i32; 2]| {
                let part = f64::from(at) / f64::from(device[1] - device[0]);
                f64::from(display[0]) + part * f64::from(display[1] - display[0])
            };
            finer(
                pixel,
                [
                    place(x, [device.left, device.right], [display.left, display.right]),
                    place(y, [device.top, device.bottom], [display.top, display.bottom]),
                ],
            )
        });
        let touches = about.pointerFlags & IN_CONTACT != 0;
        let pressure = if info.penMask & HAS_PRESSURE != 0 {
            (info.pressure as f32 / FULL_PRESSURE).clamp(0.0, 1.0)
        } else {
            1.0
        };
        // Windows leaves the tilt at 0 if the pen does not know it.
        let tilt = [info.tiltX as f32, info.tiltY as f32];
        let eraser = info.penFlags & (PEN_INVERTED | PEN_ERASER) != 0;
        PenNews::At { desktop, pen: Pen { pressure, tilt, eraser }, touches }
    }

    /// What winit does with the messages of the window.
    static WINIT: AtomicIsize = AtomicIsize::new(0);

    /// No rings and circles around the pen, no waiting for a long press, and `Alt` belongs to
    /// Drawer.
    pub fn prepare(window: &Window) {
        let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) else {
            return;
        };
        let window: HWND = handle.hwnd.get();
        // The pictures of Windows for a pen: button, tap, double tap, long press, right tap.
        for picture in 2..=6 {
            let no = 0i32;
            // SAFETY: `no` is as big as Windows is told. If it fails, the pictures stay.
            unsafe {
                SetWindowFeedbackSetting(window, picture, 0, 4, std::ptr::from_ref(&no).cast());
            }
        }
        let name: Vec<u16> = "MicrosoftTabletPenServiceProperty\0".encode_utf16().collect();
        // No long press, no feedback for taps and the button, no flicks.
        const NOTHING_EXTRA: isize = 0x1 | 0x8 | 0x10 | 0x1_0000;
        // SAFETY: the name ends with 0. The number is not a pointer, Windows only looks at it.
        unsafe { SetPropW(window, name.as_ptr(), NOTHING_EXTRA) };
        // SAFETY: it is our window on our thread, and `messages` passes everything on.
        let before =
            unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, messages as *const () as isize) };
        WINIT.store(before, Ordering::Relaxed);
    }

    /// Without this, the next key after `Alt` would go to a menu that is not there.
    unsafe extern "system" fn messages(
        window: HWND,
        message: u32,
        first: WPARAM,
        second: LPARAM,
    ) -> LRESULT {
        // With a letter, such as the space bar, it is a real shortcut of Windows.
        if message == WM_SYSCOMMAND && first & 0xfff0 == SC_KEYMENU as usize && second == 0 {
            return 0;
        }
        match WINIT.load(Ordering::Relaxed) {
            // SAFETY: everything is passed on as it came.
            0 => unsafe { DefWindowProcW(window, message, first, second) },
            winit => {
                // SAFETY: Windows gave this when `messages` took its place.
                unsafe {
                    let winit = std::mem::transmute::<
                        isize,
                        unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
                    >(winit);
                    CallWindowProcW(Some(winit), window, message, first, second)
                }
            }
        }
    }

    /// Only tablets and such say where they are. A mouse says how far it moved.
    pub fn fine_place(message: &MSG) -> Option<[f64; 2]> {
        if message.message != WM_INPUT {
            return None;
        }
        let mut input = std::mem::MaybeUninit::<RAWINPUT>::zeroed();
        let mut size = size_of::<RAWINPUT>() as u32;
        // SAFETY: Windows writes no more than `size` bytes, and `lParam` is a raw input handle,
        // because this is a WM_INPUT message.
        let written = unsafe {
            GetRawInputData(
                message.lParam as _,
                RID_INPUT,
                input.as_mut_ptr().cast(),
                &mut size,
                size_of::<RAWINPUTHEADER>() as u32,
            )
        };
        if written == u32::MAX || written == 0 {
            return None;
        }
        // SAFETY: it was all zeros, which is a possible value, before Windows wrote to it.
        let input = unsafe { input.assume_init() };
        if input.header.dwType != RIM_TYPEMOUSE {
            return None;
        }
        // SAFETY: the type says that it is a mouse.
        place_of(unsafe { &input.data.mouse }, |which| {
            // SAFETY: always allowed.
            unsafe { GetSystemMetrics(which) }
        })
    }

    pub fn place_of(mouse: &RAWMOUSE, metric: impl Fn(i32) -> i32) -> Option<[f64; 2]> {
        if mouse.usFlags & ABSOLUTE == 0 {
            return None;
        }
        let [left, top, width, height] = if mouse.usFlags & WHOLE_DESKTOP != 0 {
            [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN]
                .map(&metric)
        } else {
            [0, 0, metric(SM_CXSCREEN), metric(SM_CYSCREEN)]
        };
        // The desktop is 65536 steps wide and high, however many pixels it has.
        let place = |step: i32, start: i32, side: i32| {
            f64::from(start) + f64::from(step) * f64::from(side) / 65536.0
        };
        Some([place(mouse.lLastX, left, width), place(mouse.lLastY, top, height)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fine_place_counts_only_nearby() {
        assert_eq!(finer([100.5, 50.5], [100.13, 50.9]), [100.13, 50.9]);
        assert_eq!(finer([100.5, 50.5], [103.0, 50.9]), [100.5, 50.5]);
    }

    #[test]
    fn a_place_of_windows_is_the_middle_of_its_pixel_and_one_of_a_mac_stays() {
        let expected = if cfg!(target_os = "macos") { [100.25, 50.0] } else { [100.75, 50.5] };
        assert_eq!(exact([100.25, 50.0]), expected);
    }

    #[cfg(windows)]
    #[test]
    fn steps_of_a_tablet_become_pixels() {
        use windows_sys::Win32::UI::Input::RAWMOUSE;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        };
        // Two screens, the second one to the left of the main one.
        let metric = |which| match which {
            SM_XVIRTUALSCREEN => -2000,
            SM_CXVIRTUALSCREEN => 6000,
            SM_CYVIRTUALSCREEN | SM_CYSCREEN => 2000,
            SM_CXSCREEN => 4000,
            _ => 0,
        };
        // SAFETY: all zeros is a possible value.
        let mut mouse: RAWMOUSE = unsafe { std::mem::zeroed() };
        (mouse.lLastX, mouse.lLastY) = (32768, 16385);
        assert_eq!(windows::place_of(&mouse, metric), None);
        mouse.usFlags = 1;
        let [x, y] = windows::place_of(&mouse, metric).unwrap();
        assert!(x == 2000.0 && (y - 500.03).abs() < 0.01, "{x}, {y}");
        mouse.usFlags = 3;
        assert_eq!(windows::place_of(&mouse, metric).unwrap()[0], 1000.0);
    }

    #[cfg(windows)]
    #[test]
    fn a_pen_says_where_it_is_and_how_hard_it_presses() {
        use windows_sys::Win32::Foundation::{POINT, RECT};
        use windows_sys::Win32::UI::Input::Pointer::POINTER_PEN_INFO;
        // SAFETY: all zeros is a possible value.
        let mut info: POINTER_PEN_INFO = unsafe { std::mem::zeroed() };
        info.pointerInfo.ptPixelLocationRaw = POINT { x: 1920, y: 540 };
        info.pointerInfo.ptHimetricLocationRaw = POINT { x: 5001, y: 2501 };
        info.pointerInfo.pointerFlags = 2 | 4;
        (info.penMask, info.pressure, info.tiltX) = (1, 256, -30);
        let device = RECT { left: 0, top: 0, right: 10_000, bottom: 10_000 };
        let display = RECT { left: 0, top: 0, right: 3840, bottom: 2160 };
        let PenNews::At { desktop, pen, touches } = windows::pen_at(&info, Some((device, display)))
        else {
            panic!("it is there");
        };
        assert!((desktop[0] - 1920.384).abs() < 1e-6 && (desktop[1] - 540.216).abs() < 1e-6);
        assert_eq!(pen, Pen { pressure: 0.25, tilt: [-30.0, 0.0], eraser: false });
        assert!(touches);

        // Without pressure it draws fully, and without a size the pixel counts.
        (info.penMask, info.penFlags, info.pointerInfo.pointerFlags) = (0, 4, 2);
        for rects in [None, Some((windows_sys_nowhere(), display))] {
            let pen = Pen { pressure: 1.0, tilt: [-30.0, 0.0], eraser: true };
            let wanted = PenNews::At { desktop: [1920.5, 540.5], pen, touches: false };
            assert_eq!(windows::pen_at(&info, rects), wanted);
        }
    }

    #[cfg(windows)]
    fn windows_sys_nowhere() -> windows_sys::Win32::Foundation::RECT {
        windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 }
    }

    /// With a real window that nobody can see.
    #[cfg(windows)]
    #[test]
    fn the_window_works_and_alt_opens_no_menu() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            PostMessageW, SC_KEYMENU, SendMessageW, WM_GETTEXTLENGTH, WM_POINTERUPDATE,
            WM_SYSCOMMAND,
        };
        use winit::application::ApplicationHandler;
        use winit::event::WindowEvent;
        use winit::event_loop::ActiveEventLoop;
        use winit::platform::windows::EventLoopBuilderExtWindows;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use winit::window::WindowId;

        #[derive(Default)]
        struct App(Option<Window>, usize);

        impl ApplicationHandler for App {
            fn resumed(&mut self, event_loop: &ActiveEventLoop) {
                let hidden = Window::default_attributes().with_title("12345").with_visible(false);
                let window = event_loop.create_window(hidden).unwrap();
                prepare(&window);
                let RawWindowHandle::Win32(handle) = window.window_handle().unwrap().as_raw()
                else {
                    panic!("this is Windows");
                };
                let handle = handle.hwnd.get();
                // SAFETY: the window is there, and these messages have no pointers in them.
                unsafe {
                    assert_eq!(SendMessageW(handle, WM_SYSCOMMAND, SC_KEYMENU as usize, 0), 0);
                    // Everything else still gets to winit and Windows.
                    assert_eq!(SendMessageW(handle, WM_GETTEXTLENGTH, 0, 0), 5);
                    // A pointer that does not exist must not break anything.
                    PostMessageW(handle, WM_POINTERUPDATE, 77, 0);
                }
                let _ = window.request_inner_size(winit::dpi::PhysicalSize::new(300, 200));
                self.0 = Some(window);
            }

            fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
                self.1 += usize::from(matches!(event, WindowEvent::Resized(_)));
            }

            fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
                if self.1 > 0 {
                    event_loop.exit();
                }
            }
        }

        let tablet = Tablet::default();
        let mut builder = builder::<()>(&tablet);
        let event_loop = builder.with_any_thread(true).build().unwrap();
        let mut app = App::default();
        event_loop.run_app(&mut app).unwrap();
        assert!(app.1 > 0 && tablet.take_pen().is_empty());
    }
}
