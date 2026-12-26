//! 작업표시줄의 위치와 상태를 읽는다. 읽기만 하고 탐색기의 창은 건드리지 않는다.

use windows::core::w;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, FindWindowW, GetClassNameW, GetWindow, GetWindowLongPtrW, GetWindowRect,
    IsWindowVisible, GWL_EXSTYLE, GW_HWNDPREV, WS_EX_TOPMOST,
};

use crate::placement::{slid_off, Rect, Track};

pub fn window_rect(hwnd: HWND) -> Option<Rect> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

/// 주 모니터의 작업표시줄.
pub struct Taskbar {
    hwnd: HWND,
    pub rect: Rect,
    tray: Option<Rect>,
}

impl Taskbar {
    /// 탐색기가 다시 시작하는 동안에는 None이다.
    pub fn find() -> Option<Self> {
        unsafe {
            let hwnd = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
            let tray = FindWindowExW(Some(hwnd), None, w!("TrayNotifyWnd"), None).ok();
            Some(Self { hwnd, rect: window_rect(hwnd)?, tray: tray.and_then(window_rect) })
        }
    }

    pub fn track(&self) -> Track {
        Track::new(self.rect, self.tray, unsafe { GetDpiForWindow(self.hwnd) })
    }

    /// 작업표시줄이 지금 화면에 보이는지. 막대는 이 값을 따라 숨고 나타난다.
    pub fn is_shown(&self) -> bool {
        // 같은 모니터에 전체 화면 앱이 뜨면 탐색기가 작업표시줄에서 '항상 위' 속성을 떼고,
        // 끝나면 돌려놓는다. 창 크기로 직접 판단하면 화면 크기의 투명 오버레이를
        // 전체 화면 앱으로 잘못 본다.
        let topmost =
            unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
        // 세로 작업표시줄에는 가로 막대가 들어갈 자리가 없다.
        let horizontal = self.rect.width() > self.rect.height();
        topmost
            && horizontal
            && unsafe { IsWindowVisible(self.hwnd) }.as_bool()
            && primary_monitor().is_some_and(|monitor| !slid_off(self.rect, monitor))
    }
}

/// 주 모니터는 언제나 (0, 0)을 포함한다. 숨은 작업표시줄은 아래쪽 모니터에 걸칠 수 있어서
/// 작업표시줄의 좌표로 모니터를 찾지 않는다.
pub fn primary_monitor() -> Option<Rect> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        GetMonitorInfoW(monitor, &mut info).ok().ok()?;
    }
    let r = info.rcMonitor;
    Some(Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

/// 보이는 작업표시줄이 `hwnd`보다 위에 있으면서 겹치는지.
/// Pane(MIT)의 widget.rs `under_taskbar`에서 옮겼다.
pub fn under_taskbar(hwnd: HWND) -> bool {
    let Some(ours) = window_rect(hwnd) else { return false };
    unsafe {
        let mut above = GetWindow(hwnd, GW_HWNDPREV);
        while let Ok(w) = above {
            let mut class = [0u16; 32];
            let len = GetClassNameW(w, &mut class) as usize;
            if String::from_utf16_lossy(&class[..len]).ends_with("TrayWnd")
                && IsWindowVisible(w).as_bool()
                && window_rect(w).is_some_and(|r| {
                    r.left < ours.right
                        && ours.left < r.right
                        && r.top < ours.bottom
                        && ours.top < r.bottom
                })
            {
                return true;
            }
            above = GetWindow(w, GW_HWNDPREV);
        }
    }
    false
}

/// 작업표시줄이 밝은 테마인지. 앱 테마(AppsUseLightTheme)와는 따로 설정된다.
pub fn is_light() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    result.is_ok() && value != 0
}
