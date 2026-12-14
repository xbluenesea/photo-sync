//! Windows 멀티모니터 DPI 워크어라운드
//!
//! winit 0.30.x의 `WM_DPICHANGED` 핸들러는 창을 드래그 중 다른 DPI 모니터로
//! 이동할 때 X축(수평)만 커서 기준 보정하고 Y축은 보정하지 않은 채
//! `SetWindowPos`로 창을 강제 재배치한다. 그 결과 창이 세로로 튀면서
//! 극심한 떨림이 발생한다.
//!
//! 이 모듈은 HWND를 서브클래싱하여 `WM_DPICHANGED` 발생 시
//! winit의 잘못된 재배치 위에 "커서↔창 상대 오프셋(양 축) 보존" 위치를
//! 덮어씌워 떨림을 제거한다. winit에는 메시지를 그대로 통과시켜
//! ScaleFactorChanged 이벤트/스케일 갱신은 정상 동작한다.

use std::sync::atomic::{AtomicIsize, Ordering};

type HWND = isize;
type WPARAM = usize;
type LPARAM = isize;
type LRESULT = isize;
type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

const WM_DPICHANGED: u32 = 0x02E0;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const GWLP_WNDPROC: isize = -4;

#[repr(C)]
#[derive(Clone, Copy)]
struct RECT {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct POINT {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowLongPtrW(hwnd: HWND, index: isize, value: isize) -> isize;
    fn CallWindowProcW(proc: WndProc, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT;
    fn GetCursorPos(point: *mut POINT) -> i32;
    fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> i32;
    fn SetWindowPos(
        hwnd: HWND,
        after: HWND,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> i32;
    fn IsZoomed(hwnd: HWND) -> i32;
}

/// 원본 wndproc (단일 창 앱이므로 static 하나로 충분)
static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: 이 wndproc은 Win32 메시지 디스패치 안에서만 호출되며,
    // 아래 모든 FFI 호출은 유효한 HWND/파라미터로 수행된다.
    unsafe {
        let orig_ptr = ORIG_WNDPROC.load(Ordering::Relaxed);

        if msg == WM_DPICHANGED && orig_ptr != 0 && IsZoomed(hwnd) == 0 {
            // 커서↔창 상대 오프셋 보존 (양 축)
            let mut cursor = POINT { x: 0, y: 0 };
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetCursorPos(&mut cursor) != 0 && GetWindowRect(hwnd, &mut rect) != 0 {
                let off_x = cursor.x - rect.left;
                let off_y = cursor.y - rect.top;
                let suggested = &*(lp as *const RECT);

                // 먼저 winit이 처리하게 한다 (스케일 팩터 갱신 + ScaleFactorChanged 이벤트)
                let orig: WndProc = std::mem::transmute(orig_ptr as usize);
                let res = CallWindowProcW(orig, hwnd, msg, wp, lp);

                // winit의 잘못된 재배치를 커서 기준 위치로 덮어쓴다
                SetWindowPos(
                    hwnd,
                    0,
                    cursor.x - off_x,
                    cursor.y - off_y,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return res;
            }
        }

        if orig_ptr != 0 {
            let orig: WndProc = std::mem::transmute(orig_ptr as usize);
            CallWindowProcW(orig, hwnd, msg, wp, lp)
        } else {
            0
        }
    }
}

/// 창 HWND에 DPI 떨림 방지 서브클래싱을 설치한다.
pub fn install(hwnd: HWND) {
    unsafe {
        let orig = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, wndproc as *const () as isize);
        if orig != 0 {
            ORIG_WNDPROC.store(orig, Ordering::Relaxed);
        }
    }
}
