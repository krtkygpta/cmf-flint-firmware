//! Ember's charging screen: our own look in place of the stock charge msgbox (mid 0x106), after the Pixel
//! Watch's â€” the time in two huge stacked rows, the day at the left and the month at the right, the bolt and
//! the percent at the top, and the charge as an arc of the accent at the rim. Reached from `boxes` (fx.rs
//! wp2_box) only while the charge box is the one open, so the stock keeps every other box, the buzz and the
//! close. It fades in when it opens (no slide, no bolt pulse); a tap fades it out and closes the box, then
//! opens the clock face â€” home, not a blank screen; while still charging a screen wake from off or a double
//! press of the crown reopens the box and fades it back in. On ui_service; its state lives in ResFbHeap
//! (like ongoing.rs) and is freed when the box closes for good (unplug).

use core::ffi::c_void;
use core::mem::transmute;
use core::ptr::null_mut;
use wp2_core::cards::FOCUS;
use wp2_core::stock::KEY_CROWN_PRESS;

use crate::font::{Font, ICONS36, TEXT28, TEXT104};
use crate::shade::*;
use crate::stock::*;

pub const CHARGE_BOX: u16 = 0x106;
const BOX_IDS: u32 = 0x3800_FAF6;
const LAYOUT: u32 = 3;
const DELETE: u32 = 4;
const PAINT: u32 = 5;
const KEY: u32 = 0xD;

/// the stock presenter of view 62 (fx.rs BOX_PRESENTER): its LAYOUT builds the per-box struct the close
/// path needs, so ours runs it first and draws over what it made
const BOX_PRESENTER: usize = 0x100D_8A61;
const NOTIFY_VIEW: u32 = 62;
/// the stock msgbox close (update.rs reads it the same): closes the box, the view under it (the face,
/// or whatever was up) comes back â€” a tap goes home, not to a blank screen
const MSGBOX_CLOSE: usize = 0x101B_9EF7;
const MSGBOX_POPUP: usize = 0x101B_9EEF;
/// the view-stack opener (stock.rs OPEN_VIEW): after the close, open the clock face explicitly
const OPEN_VIEW: usize = 0x1018_98BD;
const CLOCK_VIEW: u32 = 0x10;
const INDICATOR: u32 = 0x2_0000;
const KNOB: u32 = 0x3_0000;
const CLICKABLE: u32 = 1 << 1;
/// LVGL's hidden flag (activity.rs's hide): kept on every stock object from layout on, so the stock
/// charging screen never shows â€” not under ours (faded in), not after a tap (faded out): the face is
/// what is under the box, never the stock animation.
const HIDDEN: u32 = 1;
/// the arc's own opa is its indicator part's (docs/recon-lvgl.md inventory, prop 83)
const LV_STYLE_ARC_OPA: u32 = 83;
const LV_STYLE_ARC_WIDTH: u32 = 0x50;
const LV_STYLE_ARC_ROUNDED: u32 = 0x51;

const PROP_BATTERY: u32 = 0x0A; // u8 percent, u8 charging
const PROP_12H: u32 = 0x7C; // 1 = 12-hour (fw/wp2-stub/src/wfproc.rs)

const BLACK: u32 = 0;
const GREY: u32 = 0x9CD3;
/// the arc's part still to do (the stock arc's track, 0x2124 at 0x10068F54)
const TRACK: u32 = 0x2124;
/// danger red, the stock's own at 10 % or less (0xF800 in its refresh, 0x10068C4E)
const RED: u32 = 0xF800;
const TICK_MS: u32 = 1000;
/// the fade in/out (shade::animate's ease_out is fixed at 250 ms; a basic fade)
const FADE_MS: i32 = 250;
const OPAQUE: i32 = 255;

// the arc at the rim, from 12 o'clock clockwise: LVGL rotation is from 3 o'clock, so 270 starts at 12.
// Sized to the panel: the band's outer edge is the object's edge, so size 466 puts the ring on the rim
// (430 left an 18 px black gap all round, as in the photo).
const ARC_SIZE: i32 = 466;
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

// the panel is 466x466 (activity.rs boxes the same): everything centers on this, not the root's box
const MID: i32 = 233;

#[repr(C)]
struct State {
    root: Obj,
    timer: *mut u8,
    /// 0 = shown, 1 = tapped away (faded out over the face; a wake or double press brings it back)
    hidden: u8,
    /// the last wake count seen (StubRam.wakes) while dismissed
    wake_seen: u32,
}

// The one charge screen there can be; its State is in ResFbHeap and StubRam.charge points at it (the stub
// has no writable statics).
fn state() -> Option<&'static mut State> {
    unsafe { (stub_ram().vibration.charge as *mut State).as_mut() }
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

/// Center `o` on (x, y) of the panel by the stock align: it centers the object's box (a label's line
/// box), and re-centers itself when the text changes width (1-digit hour, 100%) â€” an absolute pos set
/// once at layout would not.
fn centered_on(o: Obj, x: i32, y: i32) {
    align(o, CENTER, x - MID, y - MID);
}

fn text(parent: Obj, font: &'static Font, words: &[u8], x: i32, y: i32, color: u32) -> Obj {
    let o = label(parent, font, words);
    style(o, LV_STYLE_TEXT_COLOR, color, 0);
    centered_on(o, x, y);
    o
}

fn layout(scr: Obj) -> Obj {
    let root = boxed(scr, 466, 466, 0, BLACK);
    // a tap anywhere dismisses to the face: `on_click` restores CLICKABLE (boxed clears it) and hooks us
    on_click(root, on_tap, 0);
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
    centered_on(arc, MID, MID);

    // bolt (U+E101, the quick settings' charging icon) and percent, centered as a pair at the top
    text(root, &ICONS36, "\u{E101}\0".as_bytes(), MID - 37, 92, 0xFFFF);
    text(root, &TEXT28, b"0%\0", MID + 19, 92, GREY);
    // the time in two stacked rows centered on the panel (164 + 302) / 2 = MID, the day left and the
    // month right between them on that same center line
    text(root, &TEXT104, b"00\0", MID, 164, 0xFFFF);
    text(root, &TEXT104, b"00\0", MID, 302, 0xFFFF);
    text(root, &TEXT28, b"1 Jan\0", 104, MID, GREY);
    text(root, &TEXT28, b"Jan\0", 362, MID, GREY);
    root
}

/// Hide every stock object the presenter just made on `scr` (all of its children but our root), and keep
/// them hidden: the stock charging animation must never show â€” ours covers the screen while shown, and
/// the face is under the box while tapped away. The stock objects stay alive for its DELETE to free.
fn hide_stock(scr: Obj, ours: Obj) {
    if scr.is_null() {
        return;
    }
    let n = stock!(LV_OBJ_GET_CHILD_CNT, fn(Obj) -> u32)(scr) as i32;
    for i in 0..n {
        let o = child(scr, i);
        if !o.is_null() && o != ours {
            stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(o, HIDDEN);
        }
    }
}

/// One fade step on the root: only its background's opa. The root's opa is NOT a group opacity in this
/// build â€” setting it (or a label's bg_opa) paints the label's box solid. Children multiply against the
/// parent's drawn alpha only through their own parts' opas, which are set per child below.
extern "C" fn set_root_fade(o: Obj, v: i32) {
    style(o, LV_STYLE_BG_OPA, v.clamp(0, 255) as u32, 0);
}

/// A label's fade step: its text's opa only (shade.rs's set_text_opa â€” the proven setter).
extern "C" fn set_label_fade(o: Obj, v: i32) {
    style(o, LV_STYLE_TEXT_OPA, v.clamp(0, 255) as u32, 0);
}

/// The arc's fade step: its parts' arc opa (main + indicator), so the track and the charge go together.
extern "C" fn set_arc_fade(o: Obj, v: i32) {
    let v = v.clamp(0, 255) as u32;
    style(o, LV_STYLE_ARC_OPA, v, 0);
    style(o, LV_STYLE_ARC_OPA, v, INDICATOR);
}

/// Fade the whole screen: the root's background and each child on its own part's opa, no slide, no pulse.
/// shade::animate deletes any running anim on the setter and starts from `from`, applying it at once â€”
/// so a fade-in really starts at 0, not at whatever the layout left behind.
fn fade(root: Obj, from: i32, to: i32) {
    if root.is_null() {
        return;
    }
    animate(root, set_root_fade, from, to);
    for i in 0..CHILDREN {
        let set = if i == ARC { set_arc_fade } else { set_label_fade };
        animate(child(root, i), set, from, to);
    }
}

/// Park the layer at transparent before its first draw, so the fade-in's first frame is 0, not the
/// layout's opaque default â€” the START call alone raced the first paint.
fn park(root: Obj) {
    set_root_fade(root, 0);
    for i in 0..CHILDREN {
        let o = child(root, i);
        if i == ARC { set_arc_fade(o, 0) } else { set_label_fade(o, 0) }
    }
}

fn charging() -> bool {
    prop(PROP_BATTERY) >> 8 & 0xFF != 0
}

/// A tap on the screen: fade it out, then close the box for real â€” the view under it comes back, and we
/// open the clock face on top of that, so the user lands home, not on a blank/off screen. The state stays
/// (the charger is still in): a wake or double crown press reopens the box and fades it back in.
extern "C" fn on_tap(_e: *mut u8) {
    let Some(s) = state() else { return };
    if s.hidden != 0 || s.root.is_null() {
        return;
    }
    s.hidden = 1;
    s.wake_seen = stub_ram().wakes;
    stock!(LV_OBJ_CLEAR_FLAG, fn(Obj, u32))(s.root, CLICKABLE);
    fade(s.root, OPAQUE, 0);
    let close: extern "C" fn(u32, u32) = unsafe { transmute(MSGBOX_CLOSE as usize) };
    close(u32::from(CHARGE_BOX), 0);
    let open: extern "C" fn(u32, u32) -> i32 = unsafe { transmute(OPEN_VIEW as usize) };
    let _ = open(CLOCK_VIEW, 0);
}

/// Fade it back in (screen wake from off, or a double press of the crown, while still charging). The tap
/// closed the box, so reopen it first â€” that brings view 62 (and our root, rebuilt by its LAYOUT if the
/// stock dropped it) back on top of the face â€” then park transparent and fade in.
fn reshow(s: &mut State) {
    if s.hidden == 0 || s.root.is_null() || !charging() {
        return;
    }
    s.hidden = 0;
    s.wake_seen = stub_ram().wakes;
    let popup: extern "C" fn(u32, u32) = unsafe { transmute(MSGBOX_POPUP as usize) };
    popup(u32::from(CHARGE_BOX), 0);
    // The box may have been rebuilt by the popup's LAYOUT (fresh state, already fading in): only touch
    // the objects that are still ours to fade.
    if let Some(cur) = state() {
        if cur.root.is_null() {
            return;
        }
        let root = cur.root;
        stock!(LV_OBJ_ADD_FLAG, fn(Obj, u32))(root, CLICKABLE);
        if cur.hidden != 0 {
            cur.hidden = 0;
            park(root);
        }
        refresh(root);
        fade(root, 0, OPAQUE);
    }
}

/// The 1 s tick: refresh the numbers, and while dismissed watch for a wake (double-press is key.rs's).
extern "C" fn tick(_timer: *mut u8) {
    let Some(s) = state() else { return };
    if s.root.is_null() {
        return;
    }
    if s.hidden == 0 {
        refresh(s.root);
    } else if stub_ram().wakes != s.wake_seen {
        reshow(s);
    }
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
        s.write(State { root: null_mut(), timer: null_mut(), hidden: 0, wake_seen: 0 });
    }
    stub_ram().vibration.charge = s as u32;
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
    stub_ram().vibration.charge = 0;
    free(s as *mut State);
}

/// The header flag's value (header version 26): Ember sets it, the stock keeps its screen without it.
pub extern "C" fn charge_on() -> bool {
    true
}

/// Our screen is up (its state exists, shown or tapped away). The DELETE arrives after the close has
/// already cleared BOX_IDS, so fx.rs gates on this as well as on the box ids.
pub fn active() -> bool {
    state().is_some()
}

/// True while the charge box is one of the two open (BOX_IDS; fx.rs box_in reads the same words).
pub fn is_charge_open() -> bool {
    let ids: [u16; 2] = unsafe { *(BOX_IDS as *const [u16; 2]) };
    ids.contains(&CHARGE_BOX)
}

/// A screen wake from off (wfproc.rs wp2_wake, just counted in StubRam.wakes) while the charge screen is
/// tapped away: fade it back in. The 1 s tick would catch the count too; this is immediate.
pub fn on_wake() {
    if let Some(s) = state() {
        if s.hidden != 0 && stub_ram().wakes != s.wake_seen {
            reshow(s);
        }
    }
}

/// A double press of the crown (key.rs wp2_key) while the charge screen is tapped away: fade it back in.
/// True = taken (the double-press action does not run).
pub fn on_double_press() -> bool {
    let Some(s) = state() else { return false };
    if s.hidden == 0 {
        return false;
    }
    reshow(s);
    true
}

/// View 62's messages while our charge screen shows, all on ui_service. `Some(rc)` = handled here; `None` =
/// the stock presenter keeps the message (keys, everything else).
pub fn on_box_msg(msg: u32, data: *mut c_void, arg: *mut c_void) -> Option<i32> {
    match msg {
        LAYOUT if !data.is_null() => {
            // A fresh box in the same view: ours goes first (the old root is deleted, never leaked),
            // then the new one is built below â€” a re-popup of a tapped-away screen rebuilds the same way.
            if let Some(s) = state() {
                teardown(s);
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
            hide_stock(scr, root);
            s.hidden = 0;
            s.wake_seen = stub_ram().wakes;
            park(root);
            refresh(root);
            fade(root, 0, OPAQUE);
            s.timer = stock!(LV_TIMER_CREATE, fn(extern "C" fn(*mut u8), u32, *mut c_void) -> *mut u8)(
                tick, TICK_MS, null_mut());
            Some(0)
        }
        PAINT | FOCUS => {
            if let Some(s) = state() {
                if !s.root.is_null() && s.hidden == 0 {
                    refresh(s.root);
                }
            }
            Some(0)
        }
        DELETE => {
            // Ours first, then the stock's: its DELETE stops its timer and frees its objects (now that
            // its layout ran, they exist); swallowing DELETE left its timer firing on freed objects.
            if let Some(s) = state() {
                teardown(s);
            }
            None
        }
        KEY => {
            // A crown press while shown: the stock's own close (its callback closes the box, as stock
            // does) â€” handling keys here skipped its msgbox_sem dance and the release saved+fauled.
            // A crown press while tapped away is the wake path's business (key.rs / tick see it).
            let _ = (arg, KEY_CROWN_PRESS);
            None
        }
        _ => None,
    }
}
