use crate::{
    schedule::{date_parts, Event, Now},
    shutdown::{Outcome, Request},
    surface,
    ui::{Art, Key, Model, HEIGHT, WIDTH},
};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::{
    w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{LibraryLoader::GetModuleHandleW, Power::*, SystemInformation::*, Threading::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

const APP_CLASS: *const u16 = w!("NightTimer.Window.F69216");
const TITLE: *const u16 = w!("定时关机");
const TRAY: u32 = WM_APP + 1;
const RESTORE: u32 = WM_APP + 2;
const RUN_DO: u32 = WM_APP + 3;
const REPORT: u32 = WM_APP + 4;
const QUIT: u32 = WM_APP + 5;
const POLL: usize = 1;
const REPEAT: usize = 2;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn now() -> Now {
    Now {
        wall: chrono::Utc::now().timestamp_millis(),
        ticks: unsafe { GetTickCount64() } as i64,
    }
}
// Both confirmation dialogs default to No. Integration tests answer in memory.
#[cfg(not(test))]
fn confirm(h: HWND, message: &str) -> bool {
    info(h, message, MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING) == IDYES
}
#[cfg(test)]
thread_local! {static ANSWER:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};}
#[cfg(test)]
fn confirm(_: HWND, _: &str) -> bool {
    ANSWER.with(|a| a.take())
}

fn info(h: HWND, text: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(h, wide(text).as_ptr(), TITLE, flags) }
}
fn pt(l: isize) -> (i32, i32) {
    (l as i16 as i32, (l >> 16) as i16 as i32)
}
fn write_text<const N: usize>(target: &mut [u16; N], s: &str) {
    for (slot, val) in target.iter_mut().take(N - 1).zip(s.encode_utf16()) {
        *slot = val
    }
}

thread_local! {static STATE:RefCell<Option<App>>=const {RefCell::new(None)};}
fn state<T: Default>(f: impl FnOnce(&mut App) -> T) -> T {
    STATE.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(a) = b.as_mut() {
                return f(a);
            }
        }
        T::default()
    })
}

struct App {
    hwnd: HWND,
    icon: HICON,
    model: Model,
    art: Art,
    tray: bool,
    taskbar: u32,
    last_display: i64,
    last_tip: String,
    scale: f32,
    pixels: Vec<u8>,
    dirty: bool,
    pending: Option<Request>,
    notice: String,
    repeat: bool,
    suspended: bool,
    wheel: i32,
}
impl App {
    unsafe fn new(h: HWND, icon: HICON) -> Self {
        Self {
            hwnd: h,
            icon,
            model: Model::new(now()),
            art: Art::new(),
            tray: false,
            taskbar: RegisterWindowMessageW(w!("TaskbarCreated")),
            last_display: -1,
            last_tip: String::new(),
            scale: 1.,
            pixels: vec![],
            dirty: true,
            pending: None,
            notice: String::new(),
            repeat: false,
            suspended: false,
            wheel: 0,
        }
    }
    unsafe fn redraw(&mut self) {
        self.dirty = true;
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn paint(&mut self, dc: HDC) {
        let mut rc: RECT = zeroed();
        GetClientRect(self.hwnd, &mut rc);
        let (w, h) = (rc.right, rc.bottom);
        if w <= 0 || h <= 0 {
            return;
        }
        if self.dirty || self.pixels.len() != (w * h * 4) as usize {
            if let Some(p) = surface::render(&mut self.art, &self.model, now(), w, h) {
                self.pixels = p;
                self.dirty = false;
            }
        }
        surface::blit(dc, w, h, &self.pixels);
    }
    unsafe fn position(&mut self, center: bool, suggested: Option<(RECT, u32)>) {
        let h = self.hwnd;
        let mut old: RECT = zeroed();
        GetWindowRect(h, &mut old);
        let (rc, dpi) = suggested.unwrap_or((old, GetDpiForWindow(h)));
        let monitor = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
        let mut monitor_info: MONITORINFO = zeroed();
        monitor_info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut monitor_info);
        let work = monitor_info.rcWork;
        let (ww, wh) = (work.right - work.left, work.bottom - work.top);
        let scale = (dpi.max(96) as f32 / 96.)
            .min((wh - 16) as f32 / HEIGHT as f32)
            .min((ww - 16) as f32 / WIDTH as f32)
            .max(0.5);
        let (w, ht) = (
            (WIDTH as f32 * scale).round() as i32,
            (self.model.height() as f32 * scale).round() as i32,
        );
        let (cx, cy) = if center {
            (work.left + ww / 2, work.top + wh / 2)
        } else {
            ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2)
        };
        let x = (cx - w / 2).clamp(work.left, (work.right - w).max(work.left));
        let y = (cy - ht / 2).clamp(work.top, (work.bottom - ht).max(work.top));
        self.scale = w as f32 / WIDTH as f32;
        let z = if self.model.alert() {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        SetWindowPos(h, z, x, y, w, ht, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        let d = (35. * self.scale).round() as i32;
        let region = CreateRoundRectRgn(0, 0, w + 1, ht + 1, d, d);
        if !region.is_null() && SetWindowRgn(h, region, 1) == 0 {
            DeleteObject(region);
        }
        self.redraw();
    }
    unsafe fn show(&mut self) {
        let h = self.hwnd;
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        } else {
            ShowWindow(h, SW_SHOW);
        }
        self.redraw();
        SetForegroundWindow(h);
    }
    unsafe fn refresh_tray(&mut self, n: Now, force: bool) {
        let description = if let Some(p) = &self.model.plan {
            let (d, t) = date_parts(n, p.target(n));
            let mode = if p.force_when_locked {
                " · 锁屏时可强制关机"
            } else {
                ""
            };
            format!("定时关机 · {d} {t} 关机{mode}")
        } else {
            "定时关机 · 尚未设置".to_string()
        };
        if self.tray && self.last_tip == description && !force {
            return;
        }
        self.last_tip = description;
        let mut a: NOTIFYICONDATAW = zeroed();
        a.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        a.hWnd = self.hwnd;
        a.uID = 1;
        a.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        a.uCallbackMessage = TRAY;
        a.hIcon = self.icon;
        write_text(&mut a.szTip, &self.last_tip);
        self.tray = Shell_NotifyIconW(if self.tray { NIM_MODIFY } else { NIM_ADD }, &a) != 0;
        if !self.tray {
            self.tray = Shell_NotifyIconW(NIM_ADD, &a) != 0;
        }
    }
    unsafe fn remove_tray(&mut self) {
        let mut a: NOTIFYICONDATAW = zeroed();
        a.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        a.hWnd = self.hwnd;
        a.uID = 1;
        Shell_NotifyIconW(NIM_DELETE, &a);
        self.tray = false;
    }
    unsafe fn hide(&mut self) {
        if self.model.alert() {
            return;
        }
        self.refresh_tray(now(), true);
        ShowWindow(self.hwnd, if self.tray { SW_HIDE } else { SW_MINIMIZE });
    }
    unsafe fn update(&mut self) {
        self.model.clear();
        self.last_display = -1;
        self.redraw();
        self.refresh_tray(now(), false);
    }
    unsafe fn alert(&mut self) {
        if IsIconic(self.hwnd) != 0 {
            ShowWindow(self.hwnd, SW_RESTORE);
        }
        self.model.clear();
        self.position(true, None);
        self.show();
        if !cfg!(test) {
            FlashWindow(self.hwnd, 1);
        }
    }
    unsafe fn cancel(&mut self) {
        let small = self.model.alert();
        self.model.plan = None;
        SetThreadExecutionState(ES_CONTINUOUS);
        if small {
            self.position(false, None)
        }
        self.update();
    }
    unsafe fn dispatch(&mut self, key: Key, n: Now) {
        use Key::*;
        if self.pending.is_some() {
            return;
        }
        if !self.model.targets(false).contains(&key) {
            return;
        }
        self.model.typing = None;
        self.model.focus = None;
        match key {
            Exit => {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                return;
            }
            Hide => {
                self.hide();
                return;
            }
            Field(h) => self.model.focus = Some(Field(h)),
            Step(h, by) => self.model.form.step(h, by),
            Preset(i) => self.model.form.preset(i),
            Reminder => self.model.form.remind = !self.model.form.remind,
            ForceWhenLocked => {
                self.model.form.force_when_locked = !self.model.form.force_when_locked &&
                    confirm(self.hwnd,"本次计划允许在锁屏时强制关机吗？\n\n如果到点时 Windows 因锁屏拒绝普通关机，程序会在确认仍锁屏后强制关闭应用。所有用户未保存的内容都可能丢失。");
            }
            Mode(f) => {
                self.model.form.fixed = f;
                self.model.clear()
            }
            Start => {
                if let Ok(plan) = self.model.form.plan(n) {
                    self.model.plan = Some(plan);
                    self.model.form.force_when_locked = false;
                    self.suspended = false;
                    SetThreadExecutionState(ES_SYSTEM_REQUIRED | ES_CONTINUOUS);
                    self.update();
                    self.tick(n);
                }
            }
            Cancel => {
                self.cancel();
                self.show()
            }
            Later => {
                let small = self.model.alert();
                if self.model.plan.as_mut().is_some_and(|p| p.extend(n)) {
                    if small {
                        self.position(false, None)
                    }
                    self.update();
                } else {
                    self.notice = String::from("剩余时间不能达到 100 小时。");
                    PostMessageW(self.hwnd, REPORT, 0, 0);
                }
            }
        }
        self.redraw()
    }
    unsafe fn tick(&mut self, n: Now) {
        let Some(p) = &mut self.model.plan else {
            let label = n.wall / 60_000;
            if self.last_display != label {
                self.last_display = label;
                self.redraw()
            }
            return;
        };
        let second = p.seconds(n);
        let event = if self.suspended && p.left(n) <= 0 {
            Event::Missed
        } else {
            p.poll(n)
        };
        self.suspended = false;
        match event {
            Event::Missed => {
                self.cancel();
                self.notice = "已错过关机时间，本次计划已取消。".to_string();
                PostMessageW(self.hwnd, REPORT, 0, 0);
            }
            Event::Expired => {
                self.pending = Some(Request {
                    force_when_locked: p.force_when_locked,
                });
                self.cancel();
                PostMessageW(self.hwnd, RUN_DO, 0, 0);
            }
            Event::Alert => self.alert(),
            Event::None => {}
        }
        if second != self.last_display {
            self.last_display = second;
            self.redraw();
            if second % 60 == 0 {
                self.refresh_tray(n, false)
            }
        }
    }
    unsafe fn hover(&mut self, l: isize) -> Option<Key> {
        let (x, y) = pt(l);
        let k = self.model.hit(x as f32 / self.scale, y as f32 / self.scale);
        if k != self.model.hover {
            self.model.hover = k;
            self.redraw();
        }
        let mut tracker = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd,
            dwHoverTime: 0,
        };
        TrackMouseEvent(&mut tracker);
        let cur = match k {
            Some(Key::Field(_)) => IDC_IBEAM,
            Some(_) => IDC_HAND,
            None => IDC_ARROW,
        };
        SetCursor(LoadCursorW(null_mut(), cur));
        k
    }
    unsafe fn key(&mut self, v: u16, is_repeat: bool) {
        use Key::*;
        let n = now();
        let setup = self.model.plan.is_none();
        if self.pending.is_some() {
            return;
        }
        match v {
            VK_TAB => self.model.tab(GetKeyState(VK_SHIFT as i32) < 0),
            VK_ESCAPE if self.model.focus.is_some() => self.model.clear(),
            VK_ESCAPE if !self.model.alert() => self.hide(),
            VK_LEFT | VK_RIGHT if setup => {
                self.model.focus = Some(Field(v == VK_LEFT));
                self.model.typing = None
            }
            VK_UP | VK_DOWN if setup => {
                let h = self.model.focus != Some(Field(false));
                self.model.focus = Some(Field(h));
                self.model.typing = None;
                self.model.form.step(h, if v == VK_UP { 1 } else { -1 });
            }
            VK_BACK | VK_DELETE if setup => {
                if let Some(Field(h)) = self.model.focus {
                    self.model.form.put(h, 0);
                    self.model.typing = None
                }
            }
            VK_0..=VK_9 if setup => self.model.digit((v - VK_0).into(), n),
            VK_NUMPAD0..=VK_NUMPAD9 if setup => self.model.digit((v - VK_NUMPAD0).into(), n),
            VK_RETURN | VK_SPACE if !is_repeat => match self.model.focus {
                Some(Field(_)) => self.model.clear(),
                Some(k) => self.dispatch(k, n),
                _ => (),
            },
            _ => return,
        }
        self.redraw();
    }
}

unsafe fn tray_menu(h: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let mut cursor: POINT = zeroed();
    GetCursorPos(&mut cursor);
    let active = state(|a| a.model.plan.is_some());
    AppendMenuW(menu, MF_STRING, 1, w!("显示窗口"));
    if active {
        AppendMenuW(menu, MF_STRING, 2, w!("延后 10 分钟"));
        AppendMenuW(menu, MF_STRING, 3, w!("取消关机"));
    }
    AppendMenuW(menu, MF_SEPARATOR, 0, null());
    AppendMenuW(
        menu,
        MF_STRING,
        4,
        if active {
            w!("取消计划并退出")
        } else {
            w!("退出")
        },
    );
    SetForegroundWindow(h);
    let id = TrackPopupMenu(
        menu,
        TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
        cursor.x,
        cursor.y,
        0,
        h,
        null(),
    );
    DestroyMenu(menu);
    PostMessageW(h, WM_NULL, 0, 0);
    match id {
        1 => state(|a| a.show()),
        2 => state(|a| a.dispatch(Key::Later, now())),
        3 => state(|a| a.dispatch(Key::Cancel, now())),
        4 => {
            PostMessageW(h, QUIT, 0, 0);
        }
        _ => (),
    }
}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(h, &mut ps);
            if !dc.is_null() {
                state(|a| a.paint(dc));
            }
            EndPaint(h, &ps);
        }
        WM_ERASEBKGND => return 1,
        WM_PRINTCLIENT => state(|a| a.paint(w as HDC)),
        WM_DPICHANGED if l != 0 => {
            state(|a| a.position(false, Some((*(l as *const RECT), (w & 65535) as u32))))
        }
        WM_DISPLAYCHANGE => state(|a| a.position(false, None)),
        WM_POWERBROADCAST => {
            if w == 4 {
                state(|a| a.suspended = true)
            }
            if w == 18 || w == 7 {
                state(|a| a.tick(now()))
            }
            return 1;
        }
        WM_TIMECHANGE => state(|a| {
            a.tick(now());
            a.refresh_tray(now(), true);
            a.redraw();
        }),
        WM_TIMER if w == POLL => state(|a| a.tick(now())),
        WM_TIMER if w == REPEAT => state(|a| {
            if let Some(Key::Step(hour, dir)) = a.model.down {
                if a.model.down == a.model.hover && a.model.plan.is_none() {
                    a.model.form.step(hour, dir);
                    a.repeat = true;
                    SetTimer(h, REPEAT, 92, None);
                    a.redraw()
                }
            } else {
                KillTimer(h, REPEAT);
            }
        }),
        WM_KEYDOWN => state(|a| a.key(w as u16, (l & (1 << 30)) != 0)),
        WM_KILLFOCUS => state(|a| {
            a.model.clear();
            KillTimer(h, REPEAT);
            a.redraw()
        }),
        WM_MOUSEMOVE => {
            state(|a| a.hover(l));
        }
        0x02a3 => state(|a| {
            a.model.hover = None;
            a.redraw()
        }), // WM_MOUSELEAVE
        WM_SETCURSOR if l & 0xffff == HTCLIENT as isize => {
            let cursor = match state(|a| a.model.hover) {
                Some(Key::Field(_)) => IDC_IBEAM,
                Some(_) => IDC_HAND,
                None => IDC_ARROW,
            };
            SetCursor(LoadCursorW(null_mut(), cursor));
            return 1;
        }
        WM_MOUSEWHEEL => state(|a| {
            if a.model.plan.is_some() {
                return;
            }
            let (x, y) = pt(l);
            let mut p = POINT { x, y };
            ScreenToClient(h, &mut p);
            let x = p.x as f32 / a.scale;
            let y = p.y as f32 / a.scale;
            if (111.0..238.0).contains(&y) && (26.0..382.0).contains(&x) {
                a.wheel += (w >> 16) as i16 as i32;
                let step = a.wheel / 120;
                a.wheel %= 120;
                if step != 0 {
                    a.model.form.step(x < 204., step);
                    a.model.focus = None;
                    a.model.typing = None;
                    a.redraw();
                }
            }
        }),
        WM_LBUTTONDOWN => {
            let drag = state(|a| {
                let hit = a.hover(l);
                a.model.down = hit;
                a.repeat = false;
                a.model.focus = None;
                if let Some(k) = hit {
                    if let Key::Step(_, _) = k {
                        SetTimer(h, REPEAT, 420, None);
                    }
                    SetCapture(h);
                }
                a.redraw();
                hit.is_none()
                    && (pt(l).1 as f32) < (if a.model.alert() { 88. } else { 53. }) * a.scale
            });
            if drag {
                ReleaseCapture();
                let mut p: POINT = zeroed();
                GetCursorPos(&mut p);
                SendMessageW(
                    h,
                    WM_NCLBUTTONDOWN,
                    HTCAPTION as usize,
                    ((p.y as isize) << 16) | (p.x as u16 as isize),
                );
            }
        }
        WM_LBUTTONUP => {
            let key = state(|a| {
                KillTimer(h, REPEAT);
                let key = a
                    .model
                    .down
                    .take()
                    .filter(|&k| Some(k) == a.hover(l) && !a.repeat);
                a.redraw();
                key
            });
            ReleaseCapture();
            if let Some(k) = key {
                state(|a| a.dispatch(k, now()))
            }
        }
        WM_CAPTURECHANGED => state(|a| {
            KillTimer(h, REPEAT);
            a.model.down = None;
            a.redraw()
        }),
        TRAY => match (l as u32) & 0xffff {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => state(|a| a.show()),
            WM_RBUTTONUP | WM_CONTEXTMENU => tray_menu(h),
            _ => (),
        },
        WM_SYSCOMMAND if w as u32 & 0xfff0 == SC_MINIMIZE => state(|a| a.hide()),
        RESTORE => state(|a| a.show()),
        RUN_DO => {
            if let Some(request) = state(|a| a.pending.take()) {
                let result = request.submit(|| {
                    // This stays on the user's desktop. Unlocking on its own never retries.
                    state(|a| a.show());
                    confirm(h, "到点时电脑已锁屏，Windows 未执行关机。现在要正常关机吗？\n\n请先保存文件。选择“否”会结束本次计划。")
                });
                match result {
                    Ok(Outcome::Submitted) => {
                        PostMessageW(h, QUIT, 0, 0);
                    }
                    Ok(Outcome::Declined) => state(|a| a.show()),
                    Err(e) => {
                        state(|a| a.show());
                        info(h, &e.message(), MB_ICONERROR | MB_OK);
                    }
                }
            }
        }
        REPORT => {
            let notice = state(|a| {
                a.show();
                std::mem::take(&mut a.notice)
            });
            if !notice.is_empty() {
                info(h, &notice, MB_ICONINFORMATION | MB_OK);
            }
        }
        WM_CLOSE => {
            if state(|a| a.model.plan.is_some())
                && info(
                    h,
                    "退出会取消当前关机计划。确定退出吗？",
                    MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                ) != IDYES
            {
                return 0;
            }
            DestroyWindow(h);
        }
        QUIT => {
            DestroyWindow(h);
        }
        WM_DESTROY => {
            KillTimer(h, POLL);
            KillTimer(h, REPEAT);
            state(|a| {
                a.remove_tray();
                a.model.plan = None;
            });
            SetThreadExecutionState(ES_CONTINUOUS);
            PostQuitMessage(0);
        }
        _ => {
            if msg >= 0xc000 && state(|a| a.taskbar == msg) {
                state(|a| {
                    a.tray = false;
                    a.refresh_tray(now(), true);
                    if !a.tray {
                        a.show()
                    }
                });
                return 0;
            }
            return DefWindowProcW(h, msg, w, l);
        }
    }
    0
}
unsafe fn load_icon(instance: HINSTANCE, size: i32) -> HICON {
    let icon = LoadImageW(
        instance,
        1 as *const u16,
        IMAGE_ICON,
        size,
        size,
        LR_DEFAULTCOLOR,
    );
    if !icon.is_null() {
        return icon;
    }
    let png = include_bytes!("../assets/moon.png");
    CreateIconFromResourceEx(
        png.as_ptr(),
        png.len() as u32,
        1,
        0x00030000,
        size,
        size,
        LR_DEFAULTCOLOR,
    )
}

unsafe fn start(instance: HINSTANCE, name: *const u16) -> HWND {
    let small = load_icon(instance, 24);
    let mut wc: WNDCLASSW = zeroed();
    wc.style = CS_DROPSHADOW;
    wc.hInstance = instance;
    wc.hIcon = load_icon(instance, 48);
    wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
    wc.lpszClassName = name;
    wc.lpfnWndProc = Some(proc);
    if RegisterClassW(&wc) == 0 {
        return null_mut();
    }
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW,
        name,
        TITLE,
        WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU,
        0,
        0,
        WIDTH,
        HEIGHT,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    if hwnd.is_null() {
        return null_mut();
    }
    SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small as isize);
    STATE.with(|s| s.replace(Some(App::new(hwnd, small))));
    state(|a| a.position(true, None));
    hwnd
}

pub fn run() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(null());
        let lock = CreateMutexW(null(), 0, w!("Local\\NightTimer.F69216.1"));
        if lock.is_null() {
            info(null_mut(), "无法创建程序实例。", MB_ICONERROR);
            return;
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            for _ in 0..40 {
                let h = FindWindowW(APP_CLASS, null());
                if !h.is_null() {
                    PostMessageW(h, RESTORE, 0, 0);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            CloseHandle(lock);
            return;
        }
        let hwnd = start(instance, APP_CLASS);
        if hwnd.is_null() || SetTimer(hwnd, POLL, 250, None) == 0 {
            info(null_mut(), "无法创建窗口或启动计时器。", MB_ICONERROR);
            CloseHandle(lock);
            return;
        }
        state(|a| {
            a.refresh_tray(now(), true);
            a.show()
        });
        UpdateWindow(hwnd);
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        STATE.with(|s| s.take());
        CloseHandle(lock);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shutdown::{CALLS, REJECT_NEXT};

    #[test]
    fn hit_targets_and_key_entry() {
        let mut m = Model::new(now());
        for fixed in [false, true] {
            m.form.fixed = fixed;
            for k in m.targets(false) {
                let a = m.bounds(k);
                assert_eq!(m.hit(a.0 + a.2 / 2., a.1 + a.3 / 2.), Some(k))
            }
        }
        m.focus = Some(Key::Field(true));
        for d in [2, 3, 5, 9] {
            m.digit(d, now())
        }
        assert_eq!(m.form.value(), 1439);
        m.plan = m.form.plan(now()).ok();
        assert_eq!(m.hit(282., 411.), Some(Key::Cancel));
        assert_eq!(m.hit(65., 411.), Some(Key::Later));
        assert_eq!(m.hit(150., 357.), None);
    }

    unsafe fn click(h: HWND, x: f32, y: f32) {
        let s = state(|a| a.scale);
        let l = (((y * s).round() as isize) << 16) | ((x * s).round() as isize);
        for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            SendMessageW(h, msg, 0, l);
        }
    }
    #[test]
    #[ignore = "interactive Windows desktop, mock shutdown only"]
    fn native_window_flow() {
        unsafe {
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let h = start(
                GetModuleHandleW(null()),
                w!("NightTimer.InternalTest.97238"),
            );
            assert!(!h.is_null());
            state(|a| a.refresh_tray(now(), true));
            assert!(state(|a| a.tray));
            ShowWindow(h, SW_SHOWNOACTIVATE);
            UpdateWindow(h);
            click(h, 282., 80.);
            assert!(state(|a| a.model.form.fixed));
            click(h, 245., 263.);
            assert_eq!(state(|a| a.model.form.value()), 0);
            click(h, 115., 84.);
            click(h, 61., 263.);
            click(h, 349., 310.);
            assert!(!state(|a| a.model.form.remind));
            click(h, 349., 310.);
            assert!(!state(|a| a.model.form.force_when_locked));
            click(h, 361., 355.);
            assert!(!state(|a| a.model.form.force_when_locked));
            ANSWER.with(|r| r.set(true));
            click(h, 361., 355.);
            assert!(state(|a| a.model.form.force_when_locked));
            click(h, 209., 416.);
            assert!(state(|a| a
                .model
                .plan
                .as_ref()
                .is_some_and(|p| p.force_when_locked)));
            assert!(!state(|a| a.model.form.force_when_locked));
            assert_eq!(
                state(|a| a.model.plan.as_ref().map(|p| p.span)),
                Some(900_000)
            );
            click(h, 340., 27.);
            assert_eq!(IsWindowVisible(h), 0);
            SendMessageW(h, TRAY, 1, WM_LBUTTONUP as isize);
            assert_ne!(IsWindowVisible(h), 0);
            click(h, 112., 414.);
            assert!(state(|a| a
                .model
                .plan
                .as_ref()
                .is_some_and(|p| p.force_when_locked)));
            assert_eq!(
                state(|a| a.model.plan.as_ref().map(|p| p.span)),
                Some(1500_000)
            );
            click(h, 300., 415.);
            assert!(state(|a| a.model.plan.is_none()));
            let n = now();
            state(|a| {
                a.tick(Now {
                    wall: n.wall + 2_000_000,
                    ticks: n.ticks + 2_000_000,
                })
            });
            assert!(state(|a| a.pending.is_none()));
            assert!(!state(|a| a.model.form.force_when_locked));
            click(h, 100., 180.);
            for k in [VK_0, VK_0, VK_0, VK_1] {
                SendMessageW(h, WM_KEYDOWN, k as usize, 0);
            }
            assert_eq!(state(|a| a.model.form.value()), 1);
            click(h, 209., 416.);
            assert!(state(|a| a.model.alert()));
            click(h, 98., 250.);
            assert!(!state(|a| a.model.alert()));
            click(h, 295., 418.);
            assert!(state(|a| a.model.plan.is_none()));
            click(h, 209., 416.);
            assert!(state(|a| a.model.alert()));
            click(h, 299., 252.);
            assert!(state(|a| a.model.plan.is_none()));
            SendMessageW(h, RUN_DO, 0, 0);
            assert!(CALLS.with(|r| r.borrow().is_empty()));
            let n = now();
            state(|a| {
                a.dispatch(Key::Start, n);
                for delay in [59_800i64, 60_120, 60_400] {
                    a.tick(Now {
                        wall: n.wall + delay,
                        ticks: n.ticks + delay,
                    })
                }
            });
            assert!(state(|a| a.pending.is_some_and(|p| !p.force_when_locked)));
            REJECT_NEXT.with(|r| r.set(Some(1271)));
            SendMessageW(h, RUN_DO, 0, 0);
            SendMessageW(h, RUN_DO, 0, 0);
            assert_eq!(CALLS.with(|r| r.borrow().len()), 1);
            assert!(state(|a| a.pending.is_none() && a.model.plan.is_none()));
            // Accepting the retry after unlocking must still use the normal command.
            state(|a| {
                a.dispatch(Key::Start, n);
                for delay in [59_800i64, 60_120] {
                    a.tick(Now {
                        wall: n.wall + delay,
                        ticks: n.ticks + delay,
                    });
                }
            });
            ANSWER.with(|r| r.set(true));
            REJECT_NEXT.with(|r| r.set(Some(1271)));
            SendMessageW(h, RUN_DO, 0, 0);
            SendMessageW(h, RUN_DO, 0, 0);
            assert_eq!(CALLS.with(|r| r.borrow().len()), 3);
            assert!(CALLS.with(|r| r.borrow().iter().all(|args| args.iter().all(|s| s != "/f"))));
            DestroyWindow(h);
            STATE.with(|s| s.take());
        }
    }
}
