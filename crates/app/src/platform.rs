//! Everything that is different on Windows is in this one file.

use std::cell::Cell;
use std::rc::Rc;

use winit::error::EventLoopError;
use winit::event_loop::EventLoop;
use winit::window::Window;

/// Where a drawing tablet says the pointer is, on the whole desktop and with fractions of a
/// pixel. Windows itself moves the pointer only by whole pixels, which makes lines jagged.
#[derive(Clone, Default)]
pub struct FinePlace(Rc<Cell<Option<[f64; 2]>>>);

impl FinePlace {
    /// Makes a place from Windows, in pixels of the window, finer if the tablet knows better.
    pub fn refine(&self, window: &Window, place: [f64; 2]) -> [f64; 2] {
        // The middle of the pixel that Windows means.
        let place = place.map(|v| v + 0.5);
        let corner = window.inner_position().map(|corner| [corner.x, corner.y].map(f64::from));
        match (self.0.get(), corner) {
            (Some(fine), Ok(corner)) => finer(place, [fine[0] - corner[0], fine[1] - corner[1]]),
            _ => place,
        }
    }
}

/// The fine place only counts if it is about the same pixel. An ordinary mouse never sends one,
/// so an old one from a tablet could still be there.
fn finer(place: [f64; 2], fine: [f64; 2]) -> [f64; 2] {
    let near = (0..2).all(|i| (place[i] - fine[i]).abs() <= 1.0);
    if near { fine } else { place }
}

pub fn event_loop<T: 'static>() -> Result<(EventLoop<T>, FinePlace), EventLoopError> {
    let mut builder = EventLoop::with_user_event();
    let place = FinePlace::default();
    #[cfg(windows)]
    {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        let place = place.clone();
        builder.with_msg_hook(move |message| {
            // SAFETY: winit hands over a message that it just got from Windows.
            if let Some(fine) = unsafe { windows::fine_place(message) } {
                place.0.set(Some(fine));
            }
            false
        });
    }
    Ok((builder.build()?, place))
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;

    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RAWINPUT, RAWINPUTHEADER, RAWMOUSE, RID_INPUT, RIM_TYPEMOUSE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, MSG, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
        SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_INPUT,
    };

    const ABSOLUTE: u16 = 1;
    const WHOLE_DESKTOP: u16 = 2;

    /// Only tablets and such say where they are. A mouse says how far it moved.
    ///
    /// # Safety
    /// `message` has to point to a `MSG` from Windows.
    pub unsafe fn fine_place(message: *const c_void) -> Option<[f64; 2]> {
        // SAFETY: promised by the caller.
        let message = unsafe { &*message.cast::<MSG>() };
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
}
