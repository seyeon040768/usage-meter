//! Pure geometry for placing the widget over the taskbar. All rects are in physical pixels
//! (or in whatever coordinate space the caller's DPI awareness yields, consistently).

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub fn is_empty(&self) -> bool {
        self.width() <= 0 || self.height() <= 0
    }

    /// True when `other` lies entirely inside `self`.
    pub fn contains(&self, other: &Rect) -> bool {
        other.left >= self.left
            && other.top >= self.top
            && other.right <= self.right
            && other.bottom <= self.bottom
    }

    pub fn intersects(&self, other: &Rect) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

impl From<windows::Win32::Foundation::RECT> for Rect {
    fn from(r: windows::Win32::Foundation::RECT) -> Self {
        Self::new(r.left, r.top, r.right, r.bottom)
    }
}

/// Logical px → device px for the given DPI (96 = 100%).
pub(crate) fn scale(logical: f32, dpi: u32) -> i32 {
    (logical * dpi as f32 / 96.0).round() as i32
}

/// Where the widget goes: right edge `offset_x` logical px left of the tray area (or of the
/// taskbar's right edge when the tray rect is unknown / outside the taskbar), vertically
/// centered in the taskbar. `None` for vertical (left/right) taskbars, which are unsupported.
pub(crate) fn widget_rect(
    taskbar: Rect,
    tray_left: Option<i32>,
    dpi: u32,
    offset_x: i32,
    width: f32,
    height: f32,
) -> Option<Rect> {
    if taskbar.is_empty() || taskbar.width() <= taskbar.height() {
        return None;
    }
    let w = scale(width, dpi).max(1);
    let h = scale(height, dpi).max(1);
    let anchor = tray_left
        .filter(|x| *x > taskbar.left && *x <= taskbar.right)
        .unwrap_or(taskbar.right);
    let right = anchor - scale(offset_x as f32, dpi);
    let left = right - w;
    let top = taskbar.top + (taskbar.height() - h) / 2;
    Some(Rect::new(left, top, left + w, top + h))
}

/// The taskbar counts as shown when it lies fully on its monitor (an auto-hidden taskbar
/// slides mostly off-screen).
pub(crate) fn taskbar_on_screen(taskbar: Rect, monitor: Rect) -> bool {
    !taskbar.is_empty() && monitor.contains(&taskbar)
}

/// A window is fullscreen when it covers its whole monitor.
pub(crate) fn is_fullscreen(window: Rect, monitor: Rect) -> bool {
    !monitor.is_empty() && window.contains(&monitor)
}

/// Given a window's current outer and client rects (screen coords), returns the outer rect
/// that puts the client area at `client_target`. Negative insets (no frame) count as zero.
pub(crate) fn outer_for_client(outer: Rect, client: Rect, client_target: Rect) -> Rect {
    let l = (client.left - outer.left).max(0);
    let t = (client.top - outer.top).max(0);
    let r = (outer.right - client.right).max(0);
    let b = (outer.bottom - client.bottom).max(0);
    Rect::new(
        client_target.left - l,
        client_target.top - t,
        client_target.right + r,
        client_target.bottom + b,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = Rect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };
    const TASKBAR: Rect = Rect {
        left: 0,
        top: 1032,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn bottom_taskbar_100_percent() {
        let r = widget_rect(TASKBAR, Some(1700), 96, 8, 264.0, 44.0).unwrap();
        assert_eq!(r, Rect::new(1700 - 8 - 264, 1034, 1700 - 8, 1078));
    }

    #[test]
    fn top_taskbar_is_centered_too() {
        let tb = Rect::new(0, 0, 1920, 48);
        let r = widget_rect(tb, Some(1700), 96, 8, 264.0, 44.0).unwrap();
        assert_eq!((r.top, r.bottom), (2, 46));
    }

    #[test]
    fn scales_with_dpi() {
        // 150 %: taskbar 72 px high on a 2880x1620 monitor.
        let tb = Rect::new(0, 1548, 2880, 1620);
        let r = widget_rect(tb, Some(2500), 144, 8, 264.0, 44.0).unwrap();
        assert_eq!(r.width(), 396);
        assert_eq!(r.height(), 66);
        assert_eq!(r.right, 2500 - 12);
        assert_eq!(r.top, 1548 + 3);
    }

    #[test]
    fn falls_back_to_taskbar_right_edge() {
        let r = widget_rect(TASKBAR, None, 96, 0, 100.0, 40.0).unwrap();
        assert_eq!(r.right, 1920);
        let r = widget_rect(TASKBAR, Some(5000), 96, 0, 100.0, 40.0).unwrap();
        assert_eq!(r.right, 1920);
    }

    #[test]
    fn negative_offset_moves_right() {
        let r = widget_rect(TASKBAR, Some(1700), 96, -10, 100.0, 40.0).unwrap();
        assert_eq!(r.right, 1710);
    }

    #[test]
    fn vertical_taskbar_unsupported() {
        let tb = Rect::new(0, 0, 48, 1080);
        assert_eq!(widget_rect(tb, Some(10), 96, 8, 264.0, 44.0), None);
        assert_eq!(widget_rect(Rect::default(), None, 96, 8, 264.0, 44.0), None);
    }

    #[test]
    fn auto_hidden_taskbar_is_off_screen() {
        assert!(taskbar_on_screen(TASKBAR, MONITOR));
        assert!(!taskbar_on_screen(Rect::new(0, 1078, 1920, 1126), MONITOR));
        assert!(!taskbar_on_screen(Rect::default(), MONITOR));
    }

    #[test]
    fn fullscreen_detection() {
        assert!(is_fullscreen(MONITOR, MONITOR));
        // Borderless windows often extend past the monitor edges.
        assert!(is_fullscreen(Rect::new(-8, -8, 1928, 1088), MONITOR));
        // Maximized window leaves the taskbar visible.
        assert!(!is_fullscreen(Rect::new(0, 0, 1920, 1032), MONITOR));
        assert!(!is_fullscreen(Rect::new(1920, 0, 3840, 1080), MONITOR));
    }

    #[test]
    fn rect_intersection() {
        let a = Rect::new(0, 0, 10, 10);
        assert!(a.intersects(&Rect::new(5, 5, 15, 15)));
        assert!(!a.intersects(&Rect::new(10, 0, 20, 10)));
    }

    #[test]
    fn outer_for_client_adds_frame_insets() {
        let outer = Rect::new(100, 200, 380, 252);
        let client = Rect::new(108, 200, 372, 244);
        let target = Rect::new(1294, 1034, 1558, 1078);
        assert_eq!(outer_for_client(outer, client, target), Rect::new(1286, 1034, 1566, 1086));
        // Frameless window: unchanged.
        assert_eq!(outer_for_client(target, target, target), target);
    }
}
