//! Hover tooltip. gpui draws its built-in tooltips inside the owning window, which would clip
//! them in a 44 px tall widget, so this one is a separate popup window next to the taskbar.

use gpui::{
    App, Bounds, Context, DisplayId, IntoElement, Pixels, Render, Size, Task,
    Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, div,
    point, prelude::*, px, rgb, rgba, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
};

const WIDTH: f32 = 236.0;
const LINE_HEIGHT: f32 = 17.0;
const PADDING: f32 = 8.0;
const GAP: f32 = 6.0;

pub struct TooltipView {
    lines: Vec<String>,
    dark: bool,
    scale: f32,
}

/// Where the hovered block is on screen.
#[derive(Clone, Copy)]
pub struct Anchor {
    pub widget: Bounds<Pixels>,
    /// Horizontal center of the block, relative to the widget.
    pub center_x: Pixels,
    pub display: Option<(DisplayId, Bounds<Pixels>)>,
}

/// Centered over the block and above the widget; below it when there is no room above.
fn place(anchor: &Anchor, size: Size<Pixels>, gap: Pixels) -> Bounds<Pixels> {
    let mut x = anchor.widget.origin.x + anchor.center_x - size.width / 2.;
    let mut y = anchor.widget.origin.y - size.height - gap;
    if let Some((_, screen)) = anchor.display {
        x = x.min(screen.right() - size.width).max(screen.left());
        if y < screen.top() {
            y = anchor.widget.bottom() + gap;
        }
    }
    Bounds::new(point(x, y), size)
}

pub fn open(
    anchor: Anchor,
    lines: Vec<String>,
    dark: bool,
    scale: f32,
    cx: &mut App,
) -> Task<anyhow::Result<WindowHandle<TooltipView>>> {
    let height = LINE_HEIGHT * lines.len() as f32 + 2. * PADDING;
    let bounds = place(&anchor, size(px(WIDTH * scale), px(height * scale)), px(GAP * scale));
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: anchor.display.map(|(id, _)| id),
            titlebar: None,
            kind: WindowKind::PopUp,
            focus: false,
            show: true,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        move |window, cx| {
            raise(window);
            cx.new(|_| TooltipView { lines, dark, scale })
        },
    )
}

/// A window shown without activation can end up beneath another topmost window (the taskbar
/// among them), so move it to the front of that band, still without taking focus.
fn raise(window: &Window) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut _);
    // SAFETY: the handle belongs to `window`, which is alive for the duration of the call.
    let raised = unsafe {
        SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)
    };
    if let Err(e) = raised {
        tracing::warn!("cannot raise tooltip: {e}");
    }
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.scale;
        let (background, border, text) = if self.dark {
            (rgb(0x2c2c2c), rgba(0xffffff1f), rgba(0xffffffe6))
        } else {
            (rgb(0xf9f9f9), rgba(0x0000001f), rgba(0x1b1b1be6))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .px(px(10. * s))
            // The 1 px border takes part of the vertical padding.
            .py(px(PADDING * s - 1.))
            .bg(background)
            .border_1()
            .border_color(border)
            .rounded(px(6. * s))
            .text_color(text)
            .text_size(px(12. * s))
            .line_height(px(LINE_HEIGHT * s))
            .children(self.lines.iter().enumerate().map(|(i, line)| {
                div()
                    .whitespace_nowrap()
                    .when(i == 0, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                    .child(line.clone())
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(x: f32, y: f32) -> Anchor {
        Anchor {
            widget: Bounds::new(point(px(x), px(y)), size(px(264.), px(44.))),
            center_x: px(42.),
            display: Some((
                DisplayId::new(1),
                Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.))),
            )),
        }
    }

    #[test]
    fn above_the_taskbar_and_clamped_to_the_screen() {
        let tip = size(px(236.), px(84.));
        let b = place(&anchor(1000., 1034.), tip, px(6.));
        assert_eq!(b.origin, point(px(924.), px(944.)));
        assert_eq!(place(&anchor(1850., 1034.), tip, px(6.)).origin.x, px(1684.));
    }

    #[test]
    fn below_when_there_is_no_room_above() {
        let b = place(&anchor(0., 0.), size(px(236.), px(84.)), px(6.));
        assert_eq!(b.origin, point(px(0.), px(50.)));
    }
}
