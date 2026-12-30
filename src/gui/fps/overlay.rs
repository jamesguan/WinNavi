use super::Corner;
use std::{
    ptr,
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const CLASS: *const u16 = w!("WinNavi.FpsOverlay");
static HIDDEN: AtomicBool = AtomicBool::new(false);

pub(super) struct Target {
    pub pid: u32,
    rect: RECT,
    dpi: u32,
}
pub(super) fn foreground() -> Option<Target> {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null()
            || IsIconic(hwnd) != 0
            || hwnd == GetDesktopWindow()
            || hwnd == GetShellWindow()
        {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 || pid == std::process::id() {
            return None;
        }
        let mut rect = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(hwnd, &mut rect) == 0 || ClientToScreen(hwnd, &mut origin) == 0 {
            return None;
        }
        if rect.right < 160 || rect.bottom < 80 {
            return None;
        }
        rect.left = origin.x;
        rect.top = origin.y;
        rect.right += origin.x;
        rect.bottom += origin.y;
        Some(Target {
            pid,
            rect,
            dpi: GetDpiForWindow(hwnd).max(96),
        })
    }
}
pub(super) fn position(rect: RECT, corner: Corner, dpi: u32) -> (i32, i32, i32, i32) {
    let scale = |n: i32| (n * dpi.clamp(96, 384) as i32 + 48) / 96;
    let margin = scale(14);
    let width = scale(104).min(rect.right - rect.left - 2 * margin);
    let height = scale(34).min(rect.bottom - rect.top - 2 * margin);
    let x = if matches!(corner, Corner::TopLeft | Corner::BottomLeft) {
        rect.left + margin
    } else {
        rect.right - margin - width
    };
    let y = if matches!(corner, Corner::TopLeft | Corner::TopRight) {
        rect.top + margin
    } else {
        rect.bottom - margin - height
    };
    (x, y, width, height)
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_HOTKEY => {
                if !HIDDEN.fetch_xor(true, Ordering::Relaxed) {
                    ShowWindow(hwnd, SW_HIDE);
                }
                0
            }
            WM_NCHITTEST => HTTRANSPARENT as isize,
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                if !dc.is_null() {
                    let mut rect = RECT::default();
                    GetClientRect(hwnd, &mut rect);
                    let bg = CreateSolidBrush(0x0022170f);
                    FillRect(dc, &rect, bg);
                    DeleteObject(bg);
                    let mut title = [0u16; 32];
                    let len = GetWindowTextW(hwnd, title.as_mut_ptr(), 32);
                    let font = CreateFontW(
                        -(rect.bottom * 3 / 5),
                        0,
                        0,
                        0,
                        700,
                        0,
                        0,
                        0,
                        1,
                        0,
                        0,
                        4,
                        0,
                        w!("Consolas"),
                    );
                    let old = SelectObject(dc, font);
                    SetBkMode(dc, TRANSPARENT as i32);
                    SetTextColor(dc, 0x00ccff84);
                    DrawTextW(
                        dc,
                        title.as_mut_ptr(),
                        len,
                        &mut rect,
                        DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX,
                    );
                    SelectObject(dc, old);
                    DeleteObject(font);
                }
                EndPaint(hwnd, &paint);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

// Created, updated and destroyed by iced's window thread.
pub(super) struct Overlay {
    hwnd: isize,
    pub hotkey: bool,
    shown: Option<((i32, i32, i32, i32), u32)>,
}
impl Overlay {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOOLWINDOW,
                CLASS,
                w!("FPS"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if hwnd.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            if SetLayeredWindowAttributes(hwnd, 0, 226, LWA_ALPHA) == 0 {
                let err = std::io::Error::last_os_error();
                DestroyWindow(hwnd);
                return Err(err.to_string());
            }
            HIDDEN.store(false, Ordering::Relaxed);
            let hotkey =
                RegisterHotKey(hwnd, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_F10 as u32) != 0;
            Ok(Self {
                hwnd: hwnd as isize,
                hotkey,
                shown: None,
            })
        }
    }
    pub fn hidden(&self) -> bool {
        HIDDEN.load(Ordering::Relaxed)
    }
    pub fn hide(&mut self) {
        if self.shown.take().is_some() {
            unsafe {
                ShowWindow(self.hwnd as HWND, SW_HIDE);
            }
        }
    }
    pub fn draw(&mut self, target: &Target, corner: Corner, fps: u32) {
        let pos = position(target.rect, corner, target.dpi);
        let (x, y, w, h) = pos;
        if w < 60 || h < 20 || self.hidden() {
            self.hide();
            return;
        }
        let hwnd = self.hwnd as HWND;
        unsafe {
            if self.shown.map(|s| s.1) != Some(fps) {
                let title: Vec<_> = format!("{fps} FPS\0").encode_utf16().collect();
                SetWindowTextW(hwnd, title.as_ptr());
            }
            if self.shown.map(|s| s.0) != Some(pos) || IsWindowVisible(hwnd) == 0 {
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            if self.shown != Some((pos, fps)) {
                InvalidateRect(hwnd, ptr::null(), 0);
                self.shown = Some((pos, fps));
            }
        }
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            if self.hotkey {
                UnregisterHotKey(self.hwnd as HWND, 1);
            }
            DestroyWindow(self.hwnd as HWND);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corners_on_secondary_display() {
        let rect = RECT {
            left: -1920,
            top: 100,
            right: 0,
            bottom: 1180,
        };
        for (corner, expected) in [
            (Corner::TopLeft, (-1906, 114)),
            (Corner::TopRight, (-118, 114)),
            (Corner::BottomLeft, (-1906, 1132)),
            (Corner::BottomRight, (-118, 1132)),
        ] {
            let (x, y, w, h) = position(rect, corner, 96);
            assert_eq!((x, y), expected);
            assert_eq!((w, h), (104, 34));
        }
        assert_eq!(
            position(rect, Corner::BottomRight, 192),
            (-236, 1084, 208, 68)
        );
    }
    #[test]
    #[ignore = "requires interactive Windows desktop"]
    fn fps_window_smoke() {
        let mut o = Overlay::new().unwrap();
        let hwnd = o.hwnd as HWND;
        let t = Target {
            pid: 1,
            rect: RECT {
                left: -4000,
                top: -4000,
                right: -2000,
                bottom: -2000,
            },
            dpi: 96,
        };
        unsafe {
            let before = GetForegroundWindow();
            o.draw(&t, Corner::TopLeft, 144);
            UpdateWindow(hwnd);
            assert_eq!(GetForegroundWindow(), before);
            assert_ne!(IsWindowVisible(hwnd), 0);
            assert_eq!(
                SendMessageW(hwnd, WM_NCHITTEST, 0, 0),
                HTTRANSPARENT as isize
            );
            SendMessageW(hwnd, WM_HOTKEY, 1, 0);
            assert!(o.hidden());
            assert_eq!(IsWindowVisible(hwnd), 0);
            drop(o);
            assert_eq!(IsWindow(hwnd), 0);
        }
    }
}
