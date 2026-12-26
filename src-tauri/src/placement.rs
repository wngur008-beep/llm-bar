//! 막대 위치 계산. 창 API를 부르지 않는 순수 함수만 두어 단위 테스트로 확인한다.

/// TrayNotifyWnd를 못 찾았을 때 시계와 트레이 몫으로 비워 두는 폭(배율 100% 기준).
const FALLBACK_TRAY_WIDTH: i32 = 320;
/// 막대와 알림 영역 사이의 간격(배율 100% 기준).
const GAP: i32 = 4;
/// 상세 위젯을 작업표시줄과 화면 끝에서 띄우는 간격(배율 100% 기준).
const POPUP_GAP: i32 = 12;

/// 화면 좌표(물리 픽셀) 사각형.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// 막대가 좌우로 움직일 수 있는 구간.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Track {
    left: i32,
    right: i32,
}

impl Track {
    /// 작업표시줄 왼쪽 끝부터 알림 영역 바로 왼쪽까지.
    pub fn new(taskbar: Rect, tray: Option<Rect>, dpi: u32) -> Self {
        let scaled = |px: i32| px * dpi as i32 / 96;
        let tray_left = tray
            .map(|t| t.left)
            // 작업표시줄을 벗어난 좌표는 못 찾은 것으로 본다.
            .filter(|left| (taskbar.left + 1..taskbar.right).contains(left))
            .unwrap_or(taskbar.right - scaled(FALLBACK_TRAY_WIDTH));
        Self { left: taskbar.left, right: tray_left - scaled(GAP) }
    }

    fn room(&self, width: i32) -> i32 {
        (self.right - self.left - width).max(0)
    }

    /// 저장된 위치(0.0 왼쪽 끝 ~ 1.0 알림 영역 옆)를 막대의 왼쪽 좌표로 바꾼다.
    /// 비율로 저장하므로 해상도나 배율이 바뀌어도 구간 안에 남는다.
    pub fn left_at(&self, position: f64, width: i32) -> i32 {
        self.left + (f64::from(self.room(width)) * position.clamp(0.0, 1.0)).round() as i32
    }

    /// 끌어 옮긴 왼쪽 좌표를 저장할 위치로 바꾼다.
    pub fn position_of(&self, left: i32, width: i32) -> f64 {
        match self.room(width) {
            0 => 1.0,
            room => (f64::from(left - self.left) / f64::from(room)).clamp(0.0, 1.0),
        }
    }
}

/// 상세 위젯의 왼쪽 위 좌표. 막대 가운데에 맞추되 화면 끝을 넘지 않는다.
pub fn popup_origin(bar: Rect, monitor: Rect, (width, height): (i32, i32), dpi: u32) -> (i32, i32) {
    let gap = POPUP_GAP * dpi as i32 / 96;
    let centered = (bar.left + bar.right - width) / 2;
    let left = centered.min(monitor.right - gap - width).max(monitor.left + gap);
    let above = bar.top - gap - height;
    // 작업표시줄이 화면 위쪽에 있으면 아래로 편다.
    let top = if above < monitor.top { bar.bottom + gap } else { above };
    (left, top)
}

/// 자동 숨김으로 작업표시줄이 절반 넘게 화면 밖으로 나갔는지.
pub fn slid_off(taskbar: Rect, monitor: Rect) -> bool {
    let on_screen = taskbar.bottom.min(monitor.bottom) - taskbar.top.max(monitor.top);
    on_screen * 2 < taskbar.height()
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect { left, top, right, bottom }
    }

    // 1920x1080, 배율 100%에서 실제로 잰 값.
    const MONITOR: Rect = rect(0, 0, 1920, 1080);
    const TASKBAR: Rect = rect(0, 1032, 1920, 1080);
    const TRAY: Rect = rect(1670, 1032, 1920, 1080);

    #[test]
    fn default_position_is_just_left_of_the_tray() {
        let track = Track::new(TASKBAR, Some(TRAY), 96);
        assert_eq!(track.left_at(1.0, 300), 1670 - 4 - 300);
    }

    #[test]
    fn follows_the_tray_when_it_grows() {
        let wider = rect(1600, 1032, 1920, 1080);
        let track = Track::new(TASKBAR, Some(wider), 96);
        assert_eq!(track.left_at(1.0, 300) + 300, 1600 - 4);
    }

    #[test]
    fn missing_or_bogus_tray_falls_back_to_the_right_edge() {
        let expected = 1920 - 320 - 4 - 300;
        for tray in [None, Some(rect(0, 0, 0, 0)), Some(rect(5000, 1032, 5250, 1080))] {
            assert_eq!(Track::new(TASKBAR, tray, 96).left_at(1.0, 300), expected, "{tray:?}");
        }
    }

    #[test]
    fn gap_and_fallback_scale_with_dpi() {
        // (dpi, 간격, 대체 폭): 100%, 125%, 150%
        for (dpi, gap, fallback) in [(96, 4, 320), (120, 5, 400), (144, 6, 480)] {
            let with_tray = Track::new(TASKBAR, Some(TRAY), dpi);
            assert_eq!(with_tray.left_at(1.0, 300) + 300, 1670 - gap, "dpi {dpi}");
            let without = Track::new(TASKBAR, None, dpi);
            assert_eq!(without.left_at(1.0, 300) + 300, 1920 - fallback - gap, "dpi {dpi}");
        }
    }

    #[test]
    fn dragged_position_survives_a_round_trip() {
        let track = Track::new(TASKBAR, Some(TRAY), 96);
        for left in [0, 1, 417, 800, 1365, 1366] {
            let position = track.position_of(left, 300);
            assert_eq!(track.left_at(position, 300), left);
        }
    }

    #[test]
    fn saved_position_stays_on_screen_after_a_resolution_change() {
        let position = Track::new(TASKBAR, Some(TRAY), 96).position_of(1200, 300);
        let small = Track::new(rect(0, 720, 1280, 768), Some(rect(1030, 720, 1280, 768)), 96);
        let left = small.left_at(position, 300);
        assert!(left >= 0 && left + 300 <= 1030, "left {left}");
    }

    #[test]
    fn positions_outside_the_track_are_clamped() {
        let track = Track::new(TASKBAR, Some(TRAY), 96);
        assert_eq!(track.position_of(-50, 300), 0.0);
        assert_eq!(track.position_of(1900, 300), 1.0);
        assert_eq!(track.left_at(7.5, 300), track.left_at(1.0, 300));
        assert_eq!(track.left_at(-1.0, 300), 0);
    }

    #[test]
    fn a_track_narrower_than_the_bar_pins_to_the_left() {
        let track = Track::new(rect(0, 1032, 400, 1080), Some(rect(150, 1032, 400, 1080)), 96);
        assert_eq!(track.left_at(1.0, 300), 0);
        assert_eq!(track.position_of(0, 300), 1.0);
    }

    #[test]
    fn works_when_the_primary_monitor_does_not_start_at_zero() {
        let taskbar = rect(-1920, 1032, 0, 1080);
        let track = Track::new(taskbar, Some(rect(-250, 1032, 0, 1080)), 96);
        assert_eq!(track.left_at(1.0, 300), -250 - 4 - 300);
        assert_eq!(track.left_at(0.0, 300), -1920);
    }

    #[test]
    fn popup_opens_above_the_middle_of_the_bar() {
        let bar = rect(800, 1032, 1100, 1080);
        assert_eq!(popup_origin(bar, MONITOR, (320, 400), 96), (790, 1032 - 12 - 400));
        // 배율 150%에서는 간격도 1.5배다.
        assert_eq!(popup_origin(bar, MONITOR, (480, 600), 144), (710, 1032 - 18 - 600));
    }

    #[test]
    fn popup_stays_on_the_monitor() {
        let left_of = |bar_left: i32| {
            popup_origin(rect(bar_left, 1032, bar_left + 100, 1080), MONITOR, (320, 400), 96).0
        };
        assert_eq!(left_of(0), 12);
        assert_eq!(left_of(1820), 1920 - 12 - 320);
        // 주 모니터의 왼쪽 끝이 0이 아닐 때.
        let shifted = rect(-1920, 0, 0, 1080);
        assert_eq!(popup_origin(rect(-1920, 1032, -1800, 1080), shifted, (320, 400), 96).0, -1908);
    }

    #[test]
    fn popup_opens_downward_from_a_taskbar_at_the_top() {
        let bar = rect(800, 0, 1100, 48);
        assert_eq!(popup_origin(bar, MONITOR, (320, 400), 96), (790, 60));
    }

    #[test]
    fn auto_hidden_taskbar_counts_as_slid_off() {
        assert!(!slid_off(TASKBAR, MONITOR));
        // 아래로 숨어 2픽셀만 남은 상태.
        assert!(slid_off(rect(0, 1078, 1920, 1126), MONITOR));
        // 위쪽 작업표시줄도 같은 기준을 쓴다.
        assert!(!slid_off(rect(0, 0, 1920, 48), MONITOR));
        assert!(slid_off(rect(0, -46, 1920, 2), MONITOR));
    }
}
