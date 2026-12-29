//! 작업표시줄 위에 겹쳐 띄우는 막대 창.
//!
//! 탐색기에 끼워 넣지 않고, 테두리 없는 최상위 창을 작업표시줄 자리에 맞춰 둔다.
//! 웹뷰는 그리기만 하고 마우스는 이 창이 직접 받는다. 웹뷰가 클릭을 받으면
//! 포커스까지 가져갈 수 있어서다.

use std::cell::Cell;
use std::error::Error;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::detail;
use crate::menu;
use crate::placement::Rect;
use crate::poller::{Latest, Poller};
use crate::settings::SettingsStore;
use crate::taskbar::{self, under_taskbar, window_rect, Taskbar};

const TIMER_ID: usize = 1;
/// 작업표시줄을 확인하는 간격. Pane의 spawn_taskbar_keeper와 같다.
const TICK_MS: u32 = 100;
/// 화면이 잰 내용 폭(물리 픽셀)을 창에 알리는 메시지.
const WM_SET_WIDTH: u32 = WM_APP + 1;

/// 화면에 보내는 값 전부.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BarState {
    claude: Latest,
    /// 설정에서 껐으면 None.
    chatgpt: Option<Latest>,
    light_taskbar: bool,
    show_remaining: bool,
}

#[tauri::command]
pub fn bar_state(app: AppHandle) -> BarState {
    let poller = app.state::<Poller>();
    let settings = app.state::<SettingsStore>().get();
    BarState {
        claude: poller.claude.latest(),
        chatgpt: settings.chatgpt.then(|| poller.chatgpt.latest()),
        light_taskbar: taskbar::is_light(),
        show_remaining: settings.show_remaining,
    }
}

/// 바뀐 상태를 화면에 보낸다.
pub fn push_state(app: &AppHandle) {
    let _ = app.emit("bar-state", bar_state(app.clone()));
}

#[tauri::command]
pub fn resize_bar(window: WebviewWindow, width: u32) -> tauri::Result<()> {
    let hwnd = window.hwnd()?;
    let _ = unsafe { PostMessageW(Some(hwnd), WM_SET_WIDTH, WPARAM(width as usize), LPARAM(0)) };
    Ok(())
}

/// 왼쪽 버튼을 누르고 있는 동안의 상태.
#[derive(Clone, Copy)]
struct Press {
    cursor_x: i32,
    bar_left: i32,
    /// 끌기로 볼 만큼 움직였는지. 아니면 클릭이다.
    moved: bool,
}

struct Bar {
    app: AppHandle,
    /// 화면이 폭을 알려 오기 전에는 0이고, 그동안 막대를 띄우지 않는다.
    width: Cell<i32>,
    press: Cell<Option<Press>>,
    light: Cell<bool>,
}

/// 막대 창의 속성을 바꾸고 작업표시줄을 따라다니기 시작한다.
pub fn attach(window: &WebviewWindow) -> Result<(), Box<dyn Error>> {
    let hwnd = window.hwnd()?;
    let bar = Box::new(Bar {
        app: window.app_handle().clone(),
        width: Cell::new(0),
        press: Cell::new(None),
        light: Cell::new(taskbar::is_light()),
    });
    unsafe {
        // 제목 표시줄 속성이 남아 있으면 창 높이에 최솟값이 생겨 낮은 작업표시줄에 맞지 않는다.
        SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_CLIPSIBLINGS).0 as isize);
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & !WS_EX_APPWINDOW.0
            | WS_EX_TOOLWINDOW.0
            | WS_EX_NOACTIVATE.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style as isize);

        // 비활성화한 자식 창은 마우스를 받지 않으므로 클릭이 막대 창으로 온다.
        let webview = FindWindowExW(Some(hwnd), None, w!("WRY_WEBVIEW"), None)?;
        let _ = EnableWindow(webview, false);

        // `bar`는 앱이 끝날 때까지 창과 함께 살아 있다.
        SetWindowSubclass(hwnd, Some(window_proc), 1, Box::into_raw(bar) as usize).ok()?;
        // 위에서 바꾼 창 속성을 반영한다. 빠뜨리면 창이 활성화되거나 테마가 바뀔 때
        // 옛날식 제목 표시줄이 막대 위에 그려진다.
        let flags = SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, None, 0, 0, 0, 0, flags)?;
        SetTimer(Some(hwnd), TIMER_ID, TICK_MS, None);

        // 타이머만 쓰면 작업표시줄을 클릭할 때 막대가 최대 0.1초 사라져 깜빡인다.
        // OUTOFCONTEXT는 다른 프로세스에 코드를 넣지 않고 알림만 받는 방식이다.
        BAR_WINDOW.set(hwnd);
        let event = EVENT_OBJECT_REORDER;
        SetWinEventHook(event, event, None, Some(on_reorder), 0, 0, WINEVENT_OUTOFCONTEXT);
    }
    Ok(())
}

thread_local! {
    static BAR_WINDOW: Cell<HWND> = Cell::default();
}

/// 최상위 창의 겹침 순서가 바뀌면 다음 타이머를 기다리지 않고 바로 확인한다.
unsafe extern "system" fn on_reorder(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if hwnd == GetDesktopWindow() {
        SendMessageW(BAR_WINDOW.get(), WM_TIMER, Some(WPARAM(TIMER_ID)), None);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let bar = &*(data as *const Bar);
    match msg {
        WM_TIMER if wparam.0 == TIMER_ID => bar.sync(hwnd),
        WM_SET_WIDTH => {
            bar.width.set(wparam.0 as i32);
            bar.sync(hwnd);
        }
        // tao가 가로채면 Windows가 제목 표시줄이 없어진 것을 모른다.
        WM_NCCALCSIZE => return DefWindowProcW(hwnd, msg, wparam, lparam),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONDOWN => bar.press(hwnd, screen_x(hwnd, lparam)),
        WM_MOUSEMOVE => bar.drag(hwnd, screen_x(hwnd, lparam)),
        WM_LBUTTONUP => bar.release(hwnd),
        WM_RBUTTONUP => bar.open_menu(hwnd),
        WM_CAPTURECHANGED => bar.press.set(None),
        WM_SETTINGCHANGE => {
            bar.follow_theme();
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        _ => return DefSubclassProc(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

/// 마우스 메시지에 담긴 창 기준 좌표를 화면 x 좌표로 바꾼다.
unsafe fn screen_x(hwnd: HWND, lparam: LPARAM) -> i32 {
    let mut point = POINT { x: i32::from(lparam.0 as i16), y: 0 };
    let _ = ClientToScreen(hwnd, &mut point);
    point.x
}

impl Bar {
    fn settings(&self) -> tauri::State<'_, SettingsStore> {
        self.app.state()
    }

    /// 작업표시줄이 보이면 그 위에 막대를 맞춰 두고, 숨으면 같이 숨긴다.
    unsafe fn sync(&self, hwnd: HWND) {
        let width = self.width.get();
        let settings = self.settings().get();
        let wanted = width > 0 && !settings.hidden;
        let Some(taskbar) = Taskbar::find().filter(|t| wanted && t.is_shown()) else {
            let _ = ShowWindow(hwnd, SW_HIDE);
            return;
        };
        // 끄는 동안의 위치는 drag가 정한다.
        if !self.press.get().is_some_and(|p| p.moved) {
            let left = taskbar.track().left_at(settings.position, width);
            let target = Rect { left, right: left + width, ..taskbar.rect };
            if window_rect(hwnd) != Some(target) || !IsWindowVisible(hwnd).as_bool() {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    target.left,
                    target.top,
                    target.width(),
                    target.height(),
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
        // 작업표시줄도 최상위 창이라 클릭하면 막대를 덮는다. 그때만 다시 올린다.
        if under_taskbar(hwnd) {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        }
    }

    unsafe fn press(&self, hwnd: HWND, cursor_x: i32) {
        let Some(rect) = window_rect(hwnd) else { return };
        self.press.set(Some(Press { cursor_x, bar_left: rect.left, moved: false }));
        SetCapture(hwnd);
    }

    unsafe fn drag(&self, hwnd: HWND, cursor_x: i32) {
        let Some(mut press) = self.press.get() else { return };
        let distance = cursor_x - press.cursor_x;
        if !press.moved {
            if distance.abs() < GetSystemMetrics(SM_CXDRAG) {
                return;
            }
            press.moved = true;
            self.press.set(Some(press));
        }
        if self.settings().get().locked {
            return;
        }
        let Some(taskbar) = Taskbar::find() else { return };
        let (track, width) = (taskbar.track(), self.width.get());
        // 비율로 바꿨다가 되돌리면 움직일 수 있는 구간 안으로 들어온다.
        let left = track.left_at(track.position_of(press.bar_left + distance, width), width);
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(hwnd, None, left, taskbar.rect.top, 0, 0, flags);
    }

    unsafe fn release(&self, hwnd: HWND) {
        let Some(press) = self.press.take() else { return };
        let _ = ReleaseCapture();
        if !press.moved {
            detail::toggle(&self.app);
            return;
        }
        if self.settings().get().locked {
            return;
        }
        if let (Some(taskbar), Some(rect)) = (Taskbar::find(), window_rect(hwnd)) {
            let position = taskbar.track().position_of(rect.left, self.width.get());
            self.settings().update(|s| s.position = position);
        }
    }

    unsafe fn open_menu(&self, hwnd: HWND) {
        let (Some(window), Ok(menu)) =
            (self.app.get_webview_window("bar"), menu::build(&self.app))
        else {
            return;
        };
        // 위젯이 열려 있으면 먼저 닫아야 쓰던 창을 알 수 있다.
        if let Some(widget) = self.app.get_webview_window("detail") {
            detail::close_detail(widget);
        }
        let previous = GetForegroundWindow();
        let _ = window.popup_menu(&menu);
        // 메뉴는 바깥을 눌렀을 때 닫히려고 잠깐 포커스를 가져간다. 쓰던 창에 돌려준다.
        if GetForegroundWindow() == hwnd {
            let _ = SetForegroundWindow(previous);
        }
    }

    fn follow_theme(&self) {
        let light = taskbar::is_light();
        if self.light.replace(light) != light {
            push_state(&self.app);
        }
    }
}
