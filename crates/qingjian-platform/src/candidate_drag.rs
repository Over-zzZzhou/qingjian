//! Per-window candidate placement for desktop and in-process shell popups.
//! Only a completed drag changes the saved offset. Layout never writes it back.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use crate::monitor;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
    KillTimer, SetTimer, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

pub const TIMER: usize = 0x514A;
pub type Pixel = (i32, i32);

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct Host {
    root: usize,
    pid: u32,
}

impl Host {
    fn window(self) -> HWND {
        HWND(self.root as *mut core::ffi::c_void)
    }

    fn live(self) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(self.window(), Some(&mut pid)) };
        pid == self.pid
    }

    fn origin(self) -> Option<Pixel> {
        let mut p = POINT::default();
        unsafe { ClientToScreen(self.window(), &mut p) }.as_bool().then_some((p.x, p.y))
    }
}

fn foreground() -> Option<Host> {
    let root = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOT) };
    if root.is_invalid() {
        return None;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(root, Some(&mut pid)) };
    (pid != 0).then_some(Host { root: root.0 as usize, pid })
}

fn plus(a: Pixel, b: Pixel) -> Pixel {
    (a.0.saturating_add(b.0), a.1.saturating_add(b.1))
}

fn minus(a: Pixel, b: Pixel) -> Pixel {
    (a.0.saturating_sub(b.0), a.1.saturating_sub(b.1))
}

// The pointer at release identifies the intended display even if a popup
// wider than the monitor has its top-left corner on the adjacent screen.
#[derive(Clone, Copy)]
struct Pin {
    offset: Pixel,
    grip: Pixel,
}

impl Pin {
    fn save(origin: Pixel, cursor: Pixel, client: Pixel) -> Self {
        Self { offset: minus(origin, client), grip: minus(cursor, origin) }
    }
}

#[derive(Clone, Copy, Default)]
struct Layout {
    host: Option<Host>,
    origin: Pixel,
    display_point: Pixel,
    size: Pixel,
    inset: Pixel,
}

#[derive(Clone, Copy)]
struct Press {
    host: Host,
    down: Pixel,
    start: Pixel,
    moved: bool,
}

thread_local! {
    static LAYOUT: Cell<Layout> = Cell::new(Layout::default());
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
    static PINS: RefCell<HashMap<Host, Pin>> = RefCell::new(HashMap::new());
}

pub fn begin_frame(hwnd: HWND) -> Option<Pixel> {
    let host = foreground();
    let mut layout = LAYOUT.get();
    if layout.host != host {
        cancel(hwnd);
        layout.host = host;
        LAYOUT.set(layout);
    }
    if PRESS.get().is_some() {
        return Some(layout.origin);
    }
    let host = host?;
    let pin = PINS.with(|pins| pins.borrow().get(&host).copied())?;
    let origin = plus(host.origin()?, pin.offset);
    layout.display_point = plus(origin, pin.grip);
    LAYOUT.set(layout);
    Some(origin)
}

// Only the monitor work area constrains placement. A client area is never
// a clipping rectangle. For oversize content let the user pan to either end.
fn axis(value: i32, size: i32, lo: i32, hi: i32) -> i32 {
    let end = hi.saturating_sub(size);
    value.clamp(lo.min(end), lo.max(end))
}

fn bounded(p: Pixel, size: Pixel, work: RECT) -> Pixel {
    (
        axis(p.0, size.0, work.left, work.right),
        axis(p.1, size.1, work.top, work.bottom),
    )
}

fn fit(p: Pixel, size: Pixel, display: Pixel) -> Pixel {
    bounded(p, size, monitor::work_area_near(POINT { x: display.0, y: display.1 }))
}

pub fn place(auto: Pixel, pin: Option<Pixel>, size: Pixel, inset: Pixel) -> Pixel {
    let mut l = LAYOUT.get();
    if pin.is_none() {
        l.display_point = auto;
    }
    let origin = pin.map_or(auto, |p| fit(p, size, l.display_point));
    LAYOUT.set(Layout { origin, size, inset, ..l });
    origin
}

// Choose DPI from the display on which the user released the pointer.
pub fn dpi_anchor(anchor: RECT, pin: Option<Pixel>) -> RECT {
    if pin.is_none() {
        return anchor;
    }
    let (x, y) = LAYOUT.get().display_point;
    RECT { left: x, top: y, right: x, bottom: y }
}

pub fn bitmap_origin() -> Pixel {
    let l = LAYOUT.get();
    minus(l.origin, l.inset)
}

pub fn contains(x: i32, y: i32) -> bool {
    let l = LAYOUT.get();
    let p = minus((x, y), l.origin);
    (0..l.size.0).contains(&p.0) && (0..l.size.1).contains(&p.1)
}

fn cursor() -> Option<Pixel> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some((p.x, p.y))
}

pub fn cancel(hwnd: HWND) {
    if PRESS.take().is_some() {
        let _ = unsafe { KillTimer(Some(hwnd), TIMER) };
    }
}

pub fn down(hwnd: HWND, click: fn()) {
    let Some(down) = cursor() else { return };
    let l = LAYOUT.get();
    let Some(host) = l.host else { return click() };
    if foreground() != Some(host) || !contains(down.0, down.1) {
        return;
    }
    // No-activate windows cannot rely on foreground capture outside their bounds.
    if unsafe { SetTimer(Some(hwnd), TIMER, 16, None) } == 0 {
        return click();
    }
    PRESS.set(Some(Press { host, down, start: l.origin, moved: false }));
}

fn moved(start: Pixel, now: Pixel) -> bool {
    start.0.abs_diff(now.0).max(start.1.abs_diff(now.1)) >= 5
}

pub fn tick(hwnd: HWND, up: bool, click: fn(), move_origin: fn(Pixel)) {
    let Some(mut press) = PRESS.get() else { return };
    let Some(now) = cursor() else { return cancel(hwnd) };
    if foreground() != Some(press.host) {
        return cancel(hwnd);
    }
    let released = up || unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) >= 0 };
    press.moved |= moved(press.down, now);
    PRESS.set(Some(press));
    if press.moved {
        let mut l = LAYOUT.get();
        let target = plus(press.start, minus(now, press.down));
        let p = fit(target, l.size, now);
        if l.origin != p {
            let pos = minus(p, l.inset);
            let ok = unsafe {
                SetWindowPos(hwnd, None, pos.0, pos.1, 0, 0,
                             SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)
            };
            if ok.is_err() || PRESS.get().is_none() {
                return cancel(hwnd);
            }
            move_origin(p);
        }
        l.origin = p;
        l.display_point = now;
        LAYOUT.set(l);
    }
    if !released {
        return;
    }
    cancel(hwnd);
    if !press.moved {
        click();
    } else if let Some(client) = press.host.origin() {
        let pin = Pin::save(LAYOUT.get().origin, now, client);
        PINS.with(|pins| {
            let mut pins = pins.borrow_mut();
            pins.retain(|host, _| host.live());
            pins.insert(press.host, pin);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };

    #[test]
    fn threshold() {
        assert!(!moved((10, 10), (14, 6)));
        assert!(moved((10, 10), (10, 5)));
    }

    #[test]
    fn client_is_an_origin_not_a_clip() {
        let client = (100, 100);
        let pin = Pin::save((400, 840), (420, 850), client);
        let pos = plus(pin.offset, client);
        assert_eq!(bounded(pos, (1500, 90), AREA), (400, 840));
        assert_eq!(plus(pin.offset, (200, 120)), (500, 860));
    }

    #[test]
    fn edge_correction_never_replaces_pin() {
        let pin = Pin::save((1460, 930), (1470, 945), (0, 0));
        assert_eq!(bounded(pin.offset, (900, 200), AREA), (1020, 840));
        assert_eq!(bounded(pin.offset, (320, 70), AREA), (1460, 930));
    }

    #[test]
    fn wider_than_monitor_can_reveal_both_ends() {
        assert_eq!(axis(-999, 1700, 0, 1280), -420);
        assert_eq!(axis(30, 1700, 0, 1280), 0);
        assert_eq!(axis(-136, 1700, 0, 1280), -136);
    }

    #[test]
    fn independent_windows_and_repin() {
        let a = Host { root: 1, pid: 40 };
        let b = Host { root: 2, pid: 40 };
        let mut pins = HashMap::new();
        pins.insert(a, Pin::save((40, 70), (42, 77), (0, 0)));
        assert!(!pins.contains_key(&b));
        pins.insert(a, Pin::save((90, 10), (92, 14), (0, 0)));
        assert_eq!(pins[&a].offset, (90, 10));
        assert!(!pins.contains_key(&Host { root: 1, pid: 41 }));
    }

    #[test]
    fn negative_monitor_coordinates() {
        let work = RECT { left: -1600, top: -100, right: 0, bottom: 860 };
        assert_eq!(bounded((-60, 800), (400, 80), work), (-400, 780));
        assert_eq!(bounded((-500, -40), (300, 100), work), (-500, -40));
    }
}
