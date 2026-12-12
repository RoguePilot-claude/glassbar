//! When to show the meter: only while the taskbar it sits on can be seen. Pure decisions, kept
//! apart from the Win32 calls that gather their inputs, so the edge cases are unit-tested.

use crate::ffi::{HWND, RECT};

/// What the decision needs to know about one top-level window.
#[derive(Clone, Copy, Debug, Default)]
pub struct Win {
    pub hwnd: HWND,
    pub rect: RECT,
    pub visible: bool,
    pub minimized: bool,
    /// DWM-cloaked: UWP windows on other virtual desktops, suspended apps, hidden Start
    pub cloaked: bool,
    /// click-through, tool or no-activate window: driver overlays, OSDs, notifications
    pub overlay: bool,
    /// desktop or taskbar window (Progman, WorkerW, Shell_*TrayWnd)
    pub shell: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    /// the taskbar window itself is hidden (Explorer restarting, some kiosk tools)
    TaskbarHidden,
    /// an auto-hiding taskbar has slid off its screen
    AutoHidden,
    /// a fullscreen window is stacked above the taskbar
    Covered(HWND),
    /// the foreground window fills the taskbar's screen but Explorer left the taskbar on top
    /// (a fullscreen video that starts without a focus change): the taskbar is about to drop,
    /// or Explorer missed it; never paint over the video either way
    FullscreenForeground(HWND),
}

impl Hidden {
    pub fn why(self) -> &'static str {
        match self {
            Hidden::TaskbarHidden => "taskbar hidden",
            Hidden::AutoHidden => "taskbar auto-hidden",
            Hidden::Covered(_) => "fullscreen window over the taskbar",
            Hidden::FullscreenForeground(_) => "fullscreen window in front",
        }
    }
    pub fn by(self) -> HWND {
        match self { Hidden::Covered(w) | Hidden::FullscreenForeground(w) => w, _ => 0 }
    }
}

/// Does `w` hide the whole screen `m`? A maximised window doesn't: it stops at the work area,
/// above the taskbar. A fullscreen one (video, F11 browser, borderless game, slide show) does.
pub fn fills(w: &Win, m: &RECT) -> bool {
    w.visible && !w.minimized && !w.cloaked && !w.overlay && !w.shell
        && w.rect.left <= m.left && w.rect.top <= m.top && w.rect.right >= m.right && w.rect.bottom >= m.bottom
}

/// Why the taskbar can't be seen, if it can't.
/// `tb`: the taskbar's rectangle; `m`: its screen; `above`: windows stacked above the taskbar,
/// nearest first; `fg`: the foreground window.
pub fn out_of_sight(taskbar_visible: bool, tb: &RECT, m: &RECT, above: &[Win], fg: Option<&Win>) -> Option<Hidden> {
    if !taskbar_visible { return Some(Hidden::TaskbarHidden); }
    // auto-hide: Explorer slides the taskbar off the screen, leaving a couple of pixels
    let on_screen = tb.bottom.min(m.bottom) - tb.top.max(m.top);
    if on_screen * 2 < tb.bottom - tb.top { return Some(Hidden::AutoHidden); }
    if let Some(w) = above.iter().find(|w| fills(w, m)) { return Some(Hidden::Covered(w.hwnd)); }
    if let Some(w) = fg.filter(|w| fills(w, m)) { return Some(Hidden::FullscreenForeground(w.hwnd)); }
    None
}

/// How to put the meter back into the taskbar's z-order band. The meter must be always-on-top
/// exactly when the taskbar is: a non-topmost window can't be inserted above a topmost one (the
/// call silently does nothing, which left the meter under the taskbar), and a topmost meter
/// would float over fullscreen windows after the taskbar has dropped behind them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band { Keep, MakeTopmost, MakeNotTopmost }

pub fn band(taskbar_topmost: bool, meter_topmost: bool) -> Band {
    match (taskbar_topmost, meter_topmost) {
        (true, false) => Band::MakeTopmost,
        (false, true) => Band::MakeNotTopmost,
        _ => Band::Keep,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RECT = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    const SCREEN2: RECT = RECT { left: 1920, top: 0, right: 4480, bottom: 1440 }; // second monitor, right
    const TASKBAR: RECT = RECT { left: 0, top: 1040, right: 1920, bottom: 1080 };

    fn win(hwnd: HWND, rect: RECT) -> Win { Win { hwnd, rect, visible: true, ..Default::default() } }
    fn fullscreen(hwnd: HWND) -> Win { win(hwnd, SCREEN) }
    fn maximised(hwnd: HWND) -> Win { win(hwnd, RECT { left: -8, top: -8, right: 1928, bottom: 1048 }) } // stops at the work area
    fn check(above: &[Win], fg: Option<&Win>) -> Option<Hidden> { out_of_sight(true, &TASKBAR, &SCREEN, above, fg) }

    #[test]
    fn nothing_in_front_shows() { assert_eq!(check(&[], None), None); }

    #[test]
    fn hidden_taskbar_hides() { assert_eq!(out_of_sight(false, &TASKBAR, &SCREEN, &[], None), Some(Hidden::TaskbarHidden)); }

    #[test]
    fn auto_hide_tucked_away_hides_and_slid_in_shows() {
        let tucked = RECT { left: 0, top: 1078, right: 1920, bottom: 1118 };
        assert_eq!(out_of_sight(true, &tucked, &SCREEN, &[], None), Some(Hidden::AutoHidden));
        let half = RECT { left: 0, top: 1060, right: 1920, bottom: 1100 }; // sliding: half on screen counts as shown
        assert_eq!(out_of_sight(true, &half, &SCREEN, &[], None), None);
    }

    #[test]
    fn auto_hide_top_taskbar() {
        let top = RECT { left: 0, top: -38, right: 1920, bottom: 2 };
        assert_eq!(out_of_sight(true, &top, &SCREEN, &[], None), Some(Hidden::AutoHidden));
    }

    #[test]
    fn fullscreen_window_above_taskbar_hides() { assert_eq!(check(&[fullscreen(7)], None), Some(Hidden::Covered(7))); }

    #[test]
    fn borderless_game_bigger_than_screen_hides() {
        assert_eq!(check(&[win(3, RECT { left: -1, top: -1, right: 1921, bottom: 1081 })], None), Some(Hidden::Covered(3)));
    }

    #[test]
    fn maximised_window_shows() {
        let w = maximised(5);
        assert_eq!(check(&[w], Some(&w)), None);
    }

    #[test]
    fn maximised_video_window_is_not_fullscreen() {
        // a browser playing video in a maximised (not F11 / fullscreen) window keeps the taskbar
        let w = maximised(6);
        assert_eq!(check(&[], Some(&w)), None);
    }

    #[test]
    fn new_fullscreen_foreground_with_taskbar_still_on_top_hides() {
        // the reported bug: a video goes fullscreen in its own (already foreground) window and
        // the taskbar is still above it: the meter must not paint over the video
        let v = fullscreen(9);
        assert_eq!(check(&[], Some(&v)), Some(Hidden::FullscreenForeground(9)));
    }

    #[test]
    fn minimised_fullscreen_window_shows() {
        let v = Win { minimized: true, ..fullscreen(9) };
        assert_eq!(check(&[v], Some(&v)), None);
    }

    #[test]
    fn alt_tab_away_from_fullscreen_shows() {
        // the fullscreen window is still there but now behind the taskbar; the new foreground is a normal window
        let other = win(2, RECT { left: 200, top: 200, right: 900, bottom: 600 });
        assert_eq!(check(&[other], Some(&other)), None);
    }

    #[test]
    fn start_menu_over_fullscreen_shows() {
        // Win pressed during a video: Start (not screen-sized) is in front and the taskbar comes up
        let start = win(4, RECT { left: 0, top: 400, right: 650, bottom: 1040 });
        assert_eq!(check(&[], Some(&start)), None);
    }

    #[test]
    fn overlays_and_cloaked_and_shell_windows_dont_count() {
        let overlay = Win { overlay: true, ..fullscreen(1) }; // e.g. NVIDIA GeForce overlay
        let cloaked = Win { cloaked: true, ..fullscreen(2) };
        let desktop = Win { shell: true, ..fullscreen(3) };
        let hidden = Win { visible: false, ..fullscreen(4) };
        assert_eq!(check(&[overlay, cloaked, desktop, hidden], Some(&overlay)), None);
    }

    #[test]
    fn nearest_covering_window_is_reported() {
        let small = win(1, RECT { left: 10, top: 10, right: 20, bottom: 20 });
        assert_eq!(check(&[small, fullscreen(2), fullscreen(3)], None), Some(Hidden::Covered(2)));
    }

    #[test]
    fn fullscreen_on_other_monitor_shows() {
        let other_screen = win(8, SCREEN2);
        assert_eq!(check(&[other_screen], Some(&other_screen)), None);
    }

    #[test]
    fn fullscreen_spanning_both_monitors_hides() {
        let span = win(8, RECT { left: 0, top: 0, right: 4480, bottom: 1440 });
        assert_eq!(check(&[span], None), Some(Hidden::Covered(8)));
    }

    #[test]
    fn taskbar_on_secondary_monitor_uses_that_screen() {
        let tb2 = RECT { left: 1920, top: 1400, right: 4480, bottom: 1440 };
        assert_eq!(out_of_sight(true, &tb2, &SCREEN2, &[fullscreen(1)], None), None); // fullscreen on the other screen
        assert_eq!(out_of_sight(true, &tb2, &SCREEN2, &[win(2, SCREEN2)], None), Some(Hidden::Covered(2)));
    }

    #[test]
    fn negative_coordinate_monitor() {
        let left = RECT { left: -2560, top: 0, right: 0, bottom: 1440 };
        let tb = RECT { left: -2560, top: 1400, right: 0, bottom: 1440 };
        assert_eq!(out_of_sight(true, &tb, &left, &[win(1, left)], None), Some(Hidden::Covered(1)));
        assert_eq!(out_of_sight(true, &tb, &left, &[fullscreen(2)], None), None);
    }

    #[test]
    fn band_follows_the_taskbar() {
        assert_eq!(band(true, false), Band::MakeTopmost); // the stuck-under-the-taskbar case
        assert_eq!(band(false, true), Band::MakeNotTopmost);
        assert_eq!(band(true, true), Band::Keep);
        assert_eq!(band(false, false), Band::Keep);
    }

    #[test]
    fn show_hide_sequence_never_goes_stale() {
        // replay of the reported sequence; each state is decided from scratch, so nothing carries over
        let v = fullscreen(9);
        let other = win(2, RECT { left: 200, top: 200, right: 900, bottom: 600 });
        let steps: [(&[Win], Option<&Win>, bool); 7] = [
            (&[], Some(&other), true),                                    // normal desktop
            (&[], Some(&v), false),                                       // new video goes fullscreen, taskbar not yet dropped
            (&[v], Some(&v), false),                                      // taskbar dropped behind it
            (&[], Some(&other), true),                                    // Alt+Tab away: taskbar back on top
            (&[v], Some(&v), false),                                      // Alt+Tab back
            (&[Win { minimized: true, ..v }], None, true),               // minimised
            (&[], Some(&win(4, RECT { left: 0, top: 400, right: 650, bottom: 1040 })), true), // opened an app from Start
        ];
        for (i, (above, fg, show)) in steps.iter().enumerate() {
            assert_eq!(check(above, *fg).is_none(), *show, "step {i}");
        }
    }
}
