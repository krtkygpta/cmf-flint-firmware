//! Ember's charging screen: our own look in place of the stock charge msgbox (mid 0x106), after the Pixel
//! Watch's — the time in two huge stacked rows, the day at the left and the month at the right, the bolt and
//! the percent at the top, and the charge as an arc of the accent at the rim. The stock's start animation is
//! kept: at layout it runs two `lv_anim`s of 2000 ms (0x10068DF2) that slide everything up 250 px, and its
//! 1 s timer (0x10068B9C) re-runs the second one forever. Reached from `boxes` (fx.rs wp2_box) only while the
//! charge box is the one open, so the stock keeps every other box, the buzz and the close. On ui_service;
//! its state lives in ResFbHeap (like ongoing.rs) and is freed when the box closes.

use core::ffi::c_void;
use core::mem::transmute;
use core::ptr::null_mut;
use wp2_core::cards::FOCUS;

use crate::font::{Font, ICONS36, TEXT28, TEXT104};
use crate::shade::*;
use crate::stock::*;

pub const CHARGE_BOX: u16 = 0x106;
const BOX_IDS: u32 = 0x3800_FAF6;
const LAYOUT: u32 = 3;
const DELETE: u32 = 4;
const PAINT: u32 = 5;
const KEY: u32 = 0xD;

const LV_STYLE_ARC_WIDTH: u32 = 0x50;
const LV_STYLE_ARC_ROUNDED: u32 = 0x51;
const LV_STYLE_TRANSLATE_Y: u32 = 0x6C;
/// the stock presenter of view 62 (fx.rs BOX_PRESENTER): its LAYOUT builds the per-box struct the close
/// path needs, so ours runs it first and hides what it made
const BOX_PRESENTER: usize = 0x100D_8A61;
const NOTIFY_VIEW: u32 = 62;
const INDICATOR: u32 = 0x2_0000;
const KNOB: u32 = 0x3_0000;
const CLICKABLE: u32 = 1 << 1;

const PROP_BATTERY: u32 = 0x0A; // u8 percent, u8 charging
const PROP_12H: u32 = 0x7C; // 1 = 12-hour (fw/wp2-stub/src/wfproc.rs)

const BLACK: u32 = 0;
const GREY: u32 = 0x9CD3;
/// the arc's part still to do (the stock arc's track, 0x2124 at 0x10068F54)
const TRACK: u32 = 0x2124;
/// danger red, the stock's own at 10 % or less (0xF800 in its refresh, 0x10068C4E)
const RED: u32 = 0xF800;
/// the stock slide: 250 px over 2000 ms, twice (root and children), then the 1 s pulse forever
const SLIDE_PX: i32 = 250;
const SLIDE_MS: i32 = 2000;
const TICK_MS: u32 = 1000;

// the arc at the rim, from 12 o'clock clockwise: LVGL rotation is from 3 o'clock, so 270 starts at 12
const ARC_SIZE: i32 = 430;
const ARC_ROTATION: u32 = 270;
const ARC_WIDTH: u32 = 14;

// the root's children, in layout order
const ARC: i32 = 0;
const BOLT: i32 = 1;
const PCT: i32 = 2;
const HOUR: i32 = 3;
const MIN: i32 = 4;
const DATE: i32 = 5;
const MONTH: i32 = 6;
const CHILDREN: i32 = MONTH + 1;

#[repr(C)]
struct State {
    root: Obj,
    timer: *mut u8,
}

// The one charge screen there can be; its State is in ResFbHeap and StubRam.charge points at it (the stub
// has no writable statics), freed when the box closes.
fn state() -> Option<&'static mut State> {
    unsafe { (stub_ram().charge as *mut State).as_mut() }
}

fn digits2(v: u8) -> [u8; 2] {
    [b'0' + v / 10 % 10, b'0' + v % 10]
}

fn prop(id: u32) -> u32 {
    let mut out = [0u32; 2];
    stock!(UX2SYS_GET, fn(u32, *mut u32) -> i32)(id, out.as_mut_ptr());
    out[0]
}

/// {sec, min, hour, mday, mon, wday, year u16, ms u16} (docs/recon.md "RTC")
fn now() -> [u8; 16] {
    let mut t = [0u8; 16];
    stock!(LOCAL_TIME, fn(*mut u8))(t.as_mut_ptr());
    t
}

const MONTHS: [&[u8]; 12] = [
    b"Jan\0", b"Feb\0", b"Mar\0", b"Apr\0", b"May\0", b"Jun\0",
    b"Jul\0", b"Aug\0", b"Sep\0", b"Oct\0", b"Nov\0", b"Dec\0",
];
const WEEKDAYS: [&[u8]; 7] = [
    b"Sun\0", b"Mon\0", b"Tue\0", b"Wed\0", b"Thu\0", b"Fri\0", b"Sat\0",
];

fn at(o: Obj, x: i32, y: i32) {
    align(o, CENTER, x - 233, y - 233)
}

fn text(parent: Obj, font: &'static Font, words: &[u8], x: i32, y: i32, color: u32) -> Obj {
    let o = label(parent, font, words);
    style(o, LV_STYLE_TEXT_COLOR, color, 0);
    at(o, x, y);
    o
}

fn layout(scr: Obj) -> Obj {
    let root = boxed(scr, 466, 466, 0, BLACK);
    // the accent arc at the rim: the track in the main part, the charge in the indicator
    let arc = stock!(LV_ARC_CREATE, fn(Obj) -> Obj)(root);
    stock!(LV_OBJ_CLEAR_FLAG, fn(Obj, u32))(arc, CLICKABLE);
    stock!(LV_OBJ_SET_SIZE, fn(Obj, i32, i32))(arc, ARC_SIZE, ARC_SIZE);
    stock!(LV_ARC_SET_ROTATION, fn(Obj, u32))(arc, ARC_ROTATION);
    stock!(LV_ARC_SET_BG_ANGLES, fn(Obj, u32, u32))(arc, 0, 360);
    for part in [0, INDICATOR] {
        style(arc, LV_STYLE_ARC_WIDTH, ARC_WIDTH, part);
        style(arc, LV_STYLE_ARC_ROUNDED, 1, part);
    }
    style(arc, LV_STYLE_ARC_COLOR, TRACK, 0);
    style(arc, LV_STYLE_BG_OPA, 0, KNOB);
    at(arc, 233, 233);

    // bolt (U+E101, the quick settings' charging icon) and percent, centered as a pair at the top
    text(root, &ICONS36, "\u{E101}\0".as_bytes(), 196, 92, 0xFFFF);
    text(root, &TEXT28, b"0%\0", 252, 92, GREY);
    // the time in two stacked rows, the day left and the month right between them
    text(root, &TEXT104, b"00\0", 233, 200, 0xFFFF);
    text(root, &TEXT104, b"00\0", 233, 340, 0xFFFF);
    text(root, &TEXT28, b"1 Jan\0", 104, 270, GREY);
    text(root, &TEXT28, b"Jan\0", 362, 270, GREY);
    root
}

extern "C" fn set_translate_y(o: Obj, v: i32) {
    style(o, LV_STYLE_TRANSLATE_Y, v as u32, 0);
}

/// One `lv_anim` as the stock writes it (0x10068DF2): init, var/exec, start/end/time, start. No path is set,
/// so the stock's default path runs — exactly the stock's motion.
fn slide(var: Obj, exec: usize, from: i32, to: i32, time: i32) {
    let mut a = [0i32; 17];
    stock!(ANIM_INIT, fn(*mut i32))(a.as_mut_ptr());
    a[0] = var as i32;
    a[1] = exec as i32;
    (a[8], a[9], a[10], a[11]) = (from, from, to, time);
    stock!(ANIM_START, fn(*const i32) -> *mut i32)(a.as_ptr());
}

/// The stock's start animation, kept: every object slides 250 px up over 2 s (its setters add 5 to the value,
/// so 0..=250 is 5..=255 px of translate_y — we start at 255 and land at 5... net travel 250, landing where
/// the objects were aligned; the end state matches the stock's rest position).
fn start_slide(root: Obj) {
    for i in 0..CHILDREN {
        slide(child(root, i), set_translate_y as usize, SLIDE_PX + 5, 5, SLIDE_MS);
    }
    slide(root, set_translate_y as usize, SLIDE_PX + 5, 5, SLIDE_MS);
}

/// The stock's 1 s tick (0x10068B9C): it re-runs its second animation, the 5 px pulse. Ours pulses the bolt
/// only, 0 -> 5 -> 0 in translate_y over the same 2 s, and refreshes the numbers.
extern "C" fn tick(_timer: *mut u8) {
    let Some(s) = state() else { return };
    if s.root.is_null() {
        return;
    }
    refresh(s.root);
    slide(child(s.root, BOLT), set_translate_y as usize, 0, 5, SLIDE_MS);
}

fn refresh(root: Obj) {
    let battery = prop(PROP_BATTERY);
    let percent = (battery as u8).min(100);
    let (accent, _) = crate::accent::system();
    let arc = child(root, ARC);
    style(arc, LV_STYLE_ARC_COLOR, u32::from(accent), INDICATOR);
    stock!(LV_ARC_SET_VALUE, fn(Obj, i32))(arc, i32::from(percent));

    let t = now();
    let hour = if prop(PROP_12H) == 1 { (t[2] + 11) % 12 + 1 } else { t[2] };
    let hh = digits2(hour);
    set_text(child(root, HOUR), &[hh[0], hh[1], 0]);
    let mm = digits2(t[1]);
    set_text(child(root, MIN), &[mm[0], mm[1], 0]);

    // "2 Mon" at the left, as in the photo
    let mut date = [0u8; 9];
    let day = t[3].min(31);
    let mut n = 0;
    if day >= 10 {
        date[n] = b'0' + day / 10;
        n += 1;
    }
    date[n] = b'0' + day % 10;
    n += 1;
    date[n] = b' ';
    n += 1;
    let wd = WEEKDAYS[(t[5] % 7) as usize];
    date[n..n + wd.len() - 1].copy_from_slice(&wd[..wd.len() - 1]);
    n += wd.len() - 1;
    date[n] = 0;
    set_text(child(root, DATE), &date[..=n]);
    if (1..=12).contains(&t[4]) {
        set_text(child(root, MONTH), MONTHS[(t[4] - 1) as usize]);
    }

    let bolt = child(root, BOLT);
    style(bolt, LV_STYLE_TEXT_COLOR, if percent <= 10 { RED } else { u32::from(accent) }, 0);
    let mut pct = [0u8; 5];
    let mut n = 0;
    if percent >= 100 {
        pct[n] = b'1';
        n += 1;
    }
    if percent >= 10 {
        pct[n] = b'0' + percent / 10 % 10;
        n += 1;
    }
    pct[n] = b'0' + percent % 10;
    n += 1;
    pct[n] = b'%';
    n += 1;
    pct[n] = 0;
    set_text(child(root, PCT), &pct[..=n]);
}

fn alloc_state() -> Option<&'static mut State> {
    let s = alloc(core::mem::size_of::<State>() as u32) as *mut State;
    if s.is_null() {
        return None;
    }
    unsafe {
        s.write(State { root: null_mut(), timer: null_mut() });
    }
    stub_ram().charge = s as u32;
    state()
}

fn teardown(s: &mut State) {
    if !s.timer.is_null() {
        stock!(LV_TIMER_DEL, fn(*mut u8) -> ())(s.timer);
        s.timer = null_mut();
    }
    if !s.root.is_null() {
        stock!(LV_OBJ_DEL, fn(Obj))(s.root);
        s.root = null_mut();
    }
    stub_ram().charge = 0;
    free(s as *mut State);
}

/// The header flag's value (header version 26): Ember sets it, the stock keeps its screen without it.
pub extern "C" fn charge_on() -> bool {
    true
}

/// Our screen is up (its state exists). The DELETE arrives after the close has already cleared BOX_IDS,
/// so fx.rs gates on this as well as on the box ids.
pub fn active() -> bool {
    state().is_some()
}

/// True while the charge box is one of the two open (BOX_IDS; fx.rs box_in reads the same words).
pub fn is_charge_open() -> bool {
    let ids: [u16; 2] = unsafe { *(BOX_IDS as *const [u16; 2]) };
    ids.contains(&CHARGE_BOX)
}

/// View 62's messages while our charge screen shows, all on ui_service. `Some(rc)` = handled here; `None` =
/// the stock presenter keeps the message (keys, everything else).
pub fn on_box_msg(msg: u32, data: *mut c_void, arg: *mut c_void) -> Option<i32> {
    match msg {
        LAYOUT if !data.is_null() => {
            if let Some(s) = state() {
                teardown(s); // a box after a box is drawn into the same view: ours goes
            }
            // the screen first: the stock layout rewrites *data, so get_scr_act after it reads garbage
            let scr = stock!(LV_DISP_GET_SCR_ACT, fn(Obj) -> Obj)(unsafe { *(data as *const Obj) });
            // the stock layout next: it builds its per-box struct (the close path saves through it) and
            // its objects; ours draws over them, and its DELETE frees them as usual.
            let stock_rc = stock!(BOX_PRESENTER, fn(u32, *mut c_void, u32, *mut c_void) -> i32)(
                NOTIFY_VIEW, data, LAYOUT, arg);
            if scr.is_null() {
                return None;
            }
            let _ = stock_rc;
            let s = alloc_state()?;
            let root = layout(scr);
            s.root = root;
            refresh(root);
            start_slide(root);
            s.timer = stock!(LV_TIMER_CREATE, fn(extern "C" fn(*mut u8), u32, *mut c_void) -> *mut u8)(
                tick, TICK_MS, null_mut());
            Some(0)
        }
        PAINT | FOCUS => {
            if let Some(s) = state() {
                if !s.root.is_null() {
                    refresh(s.root);
                }
            }
            Some(0)
        }
        DELETE => {
            // ours first, then the stock's: its DELETE stops its timer and frees its objects (now that
            // its layout ran, they exist); swallowing DELETE left its timer firing on freed objects.
            if let Some(s) = state() {
                teardown(s);
            }
            None
        }
        KEY => {
            // the stock's: its callback (ev 0x1D) closes the box on the crown press, as stock does;
            // handling keys here skipped its msgbox_sem dance and the release saved+fauled instead.
            let _ = arg;
            None
        }
        _ => None,
    }
}
