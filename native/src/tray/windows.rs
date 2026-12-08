use super::{TrayCommand, TrayRow, TrayState, build_rows, icon_rgba, show_hide_label};
use futures::channel::mpsc::UnboundedSender;
use std::{
    cell::RefCell,
    ffi::OsStr,
    mem,
    os::windows::ffi::OsStrExt,
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            HiDpi::{
                DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
                GetSystemMetricsForDpi, SetThreadDpiAwarenessContext,
            },
            Input::KeyboardAndMouse::GetDoubleClickTime,
            Shell::{
                NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
                NINF_KEY, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, FindWindowW,
                GetCursorPos, GetMessageW, GetSystemMetrics, MF_SEPARATOR, MF_STRING, MSG,
                PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
                SM_CXSMICON, SM_MENUDROPALIGNMENT, SetForegroundWindow, TPM_LEFTALIGN,
                TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTALIGN, TPM_RIGHTBUTTON, TrackPopupMenuEx,
                TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_NULL,
                WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED, HICON,
            },
        },
    },
    core::PCWSTR,
    w,
};

const WM_TRAY: u32 = WM_APP + 1;
const WM_TRAY_REMOVE: u32 = WM_APP + 2;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const ICON_ID: u32 = 1;
const CLASS_NAME: PCWSTR = w!("RaesirTrayWindow");

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    static TRAY_LOCAL: RefCell<Option<WinTrayState>> = const { RefCell::new(None) };
}

struct WinTrayState {
    hwnd: HWND,
    hicon: HICON,
    state: Arc<Mutex<TrayState>>,
    tx: UnboundedSender<TrayCommand>,
    last_click: Option<Instant>,
}

impl WinTrayState {
    fn add_icon(&self) -> bool {
        let mut data = self.icon_data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = self.hicon;
        let tip: Vec<u16> = "Raesir".encode_utf16().collect();
        for (dst, src) in data.szTip.iter_mut().zip(tip.into_iter()) {
            *dst = src;
        }
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                return false;
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &data);
        }
        true
    }

    fn delete_icon(&self) {
        let data = self.icon_data();
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
    }

    fn icon_data(&self) -> NOTIFYICONDATAW {
        let mut data: NOTIFYICONDATAW = unsafe { mem::zeroed() };
        data.cbSize = mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.hwnd;
        data.uID = ICON_ID;
        data
    }

    fn show_menu(&self) {
        let snapshot = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let rows = build_rows(&snapshot);
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let mut actions: Vec<TrayCommand> = Vec::new();
            for row in rows {
                match row {
                    TrayRow::Separator => {
                        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
                    }
                    TrayRow::Recent { key, title } => {
                        actions.push(TrayCommand::Launch(key));
                        let wide = wide_escaped(&title);
                        AppendMenuW(menu, MF_STRING, actions.len(), wide.as_ptr());
                    }
                    TrayRow::ShowHide { window_open } => {
                        actions.push(if window_open {
                            TrayCommand::Toggle
                        } else {
                            TrayCommand::Show
                        });
                        let wide = wide_escaped(show_hide_label(window_open));
                        AppendMenuW(menu, MF_STRING, actions.len(), wide.as_ptr());
                    }
                    TrayRow::Quit => {
                        actions.push(TrayCommand::Quit);
                        let wide = wide_escaped("Quit");
                        AppendMenuW(menu, MF_STRING, actions.len(), wide.as_ptr());
                    }
                }
            }
            let mut pt = mem::zeroed();
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let align = if GetSystemMetrics(SM_MENUDROPALIGNMENT) != 0 {
                TPM_RIGHTALIGN
            } else {
                TPM_LEFTALIGN
            };
            let picked = TrackPopupMenuEx(
                menu,
                align | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                pt.x,
                pt.y,
                self.hwnd,
                ptr::null(),
            );
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(menu);
            if picked > 0
                && let Some(cmd) = actions.into_iter().nth((picked as usize) - 1)
            {
                let _ = self.tx.unbounded_send(cmd);
            }
        }
    }
}

impl Drop for WinTrayState {
    fn drop(&mut self) {
        self.delete_icon();
        if !self.hicon.is_null() {
            unsafe {
                DestroyIcon(self.hicon);
            }
        }
    }
}

fn wide_escaped(text: &str) -> Vec<u16> {
    let escaped = text.replace('&', "&&");
    OsStr::new(&escaped).encode_wide().chain([0]).collect()
}

fn create_hicon() -> HICON {
    let size = unsafe {
        let dpi = GetDpiForSystem();
        let px = if dpi > 0 {
            GetSystemMetricsForDpi(SM_CXSMICON, dpi)
        } else {
            GetSystemMetrics(SM_CXSMICON)
        };
        px.clamp(16, 64) as u32
    };
    let (w, h, rgba) = icon_rgba(size);
    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.chunks_exact(4) {
        bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    let mask_bytes = ((w as usize).div_ceil(8) * h as usize).max(1);
    let and_mask = vec![0u8; mask_bytes];
    unsafe {
        CreateIcon(
            ptr::null_mut(),
            w as i32,
            h as i32,
            1,
            32,
            and_mask.as_ptr(),
            bgra.as_ptr(),
        )
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        TRAY_LOCAL.with(|cell| {
            if let Some(state) = cell.borrow().as_ref() {
                state.add_icon();
            }
        });
        return 0;
    }
    match msg {
        WM_TRAY => {
            let event = (lparam as u32) & 0xFFFF;
            match event {
                NIN_SELECT | NIN_KEYSELECT => {
                    TRAY_LOCAL.with(|cell| {
                        if let Some(state) = cell.borrow_mut().as_mut() {
                            let dbl = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
                            let now = Instant::now();
                            if state
                                .last_click
                                .is_none_or(|prev| now.saturating_duration_since(prev) >= dbl)
                            {
                                state.last_click = Some(now);
                                let _ = state.tx.unbounded_send(TrayCommand::Toggle);
                            }
                        }
                    });
                }
                WM_CONTEXTMENU => {
                    TRAY_LOCAL.with(|cell| {
                        if let Some(state) = cell.borrow().as_ref() {
                            state.show_menu();
                        }
                    });
                }
                _ => {}
            }
            0
        }
        WM_TRAY_REMOVE => {
            unsafe {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_CLOSE => {
            TRAY_LOCAL.with(|cell| {
                if let Some(state) = cell.borrow().as_ref() {
                    let _ = state.tx.unbounded_send(TrayCommand::Quit);
                }
            });
            0
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub struct PlatformTray {
    hwnd: isize,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl PlatformTray {
    pub fn spawn(state: Arc<Mutex<TrayState>>, tx: UnboundedSender<TrayCommand>) -> Option<Self> {
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread = std::thread::Builder::new()
            .name("raesir-tray".into())
            .spawn(move || run_win_tray(state, tx, ready_tx))
            .ok()?;
        match ready_rx.recv() {
            Ok(Some(hwnd)) => Some(Self {
                hwnd,
                thread: Mutex::new(Some(thread)),
            }),
            _ => {
                let _ = thread.join();
                None
            }
        }
    }

    pub fn refresh(&self) {}

    pub fn shutdown(&self) {
        let Some(thread) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_TRAY_REMOVE, 0, 0);
        }
        let deadline = Instant::now() + Duration::from_secs(1);
        while !thread.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        if thread.is_finished() {
            let _ = thread.join();
        }
    }
}

impl Drop for PlatformTray {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_win_tray(
    state: Arc<Mutex<TrayState>>,
    tx: UnboundedSender<TrayCommand>,
    ready_tx: mpsc::SyncSender<Option<isize>>,
) {
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );
        let hinst: HINSTANCE = GetModuleHandleW(ptr::null());
        let class = WNDCLASSEXW {
            cbSize: mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: hinst,
            lpszClassName: CLASS_NAME,
            ..mem::zeroed()
        };
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            let _ = ready_tx.send(None);
            return;
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!(""),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinst,
            ptr::null(),
        );
        if hwnd.is_null() {
            let _ = ready_tx.send(None);
            return;
        }
        let tray_state = WinTrayState {
            hwnd,
            hicon: create_hicon(),
            state,
            tx,
            last_click: None,
        };
        if !tray_state.add_icon() && FindWindowW(w!("Shell_TrayWnd"), ptr::null()).is_null() {
            drop(tray_state);
            DestroyWindow(hwnd);
            let _ = ready_tx.send(None);
            return;
        }
        TRAY_LOCAL.with(|cell| *cell.borrow_mut() = Some(tray_state));
        let _ = ready_tx.send(Some(hwnd as isize));

        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        TRAY_LOCAL.with(|cell| {
            cell.borrow_mut().take();
        });
    }
}
