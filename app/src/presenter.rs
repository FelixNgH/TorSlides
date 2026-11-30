//! M7: Presenter view (cua so trinh dien) — DE 07 (sua loi DE 08).
//! Chi su dung cac crate da co (slint, tr-core, tr-export), khong them crate moi.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, CloseRequestResponse, Image, Model, PhysicalPosition, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, invoke_from_event_loop};

use crate::{App, AppWindow, Nav, PresenterWindow, Theme, SOURCE_PDF, PROJECT, HIST, BVP_REG, BVP_BOLD};
use tr_export::{compose_slides, load_fonts};

static PRES_SEQ: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static PRES: RefCell<Option<PresenterWindow>> = const { RefCell::new(None) };
    static PRES_TIMER: RefCell<Option<Timer>> = const { RefCell::new(None) };
    static PRES_T0: Cell<Option<Instant>> = Cell::new(None);
    static PRES_LAST: Cell<(i32, u64)> = Cell::new((-1, 0));
}

/// format thoi gian chay: "MM:SS", qua 1 gio -> "H:MM:SS"
fn format_elapsed(d: Duration) -> String {
    let total = d.as_secs();
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

/// gio dia phuong "HH:MM" (windows); khong-windows: UTC tu SystemTime.
fn clock_hm() -> String {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SYSTEMTIME { year: u16, month: u16, dow: u16, day: u16, hour: u16, minute: u16, second: u16, ms: u16 }
        #[link(name = "kernel32")]
        extern "system" { fn GetLocalTime(lp: *mut SYSTEMTIME) -> i32; }
        let mut st = SYSTEMTIME { year: 0, month: 0, dow: 0, day: 0, hour: 0, minute: 0, second: 0, ms: 0 };
        unsafe { GetLocalTime(&mut st); }
        format!("{:02}:{:02}", st.hour, st.minute)
    }
    #[cfg(not(windows))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
        let secs = since.as_secs() % 86400;
        let h = (secs / 3600) as u32;
        let m = (secs % 3600 / 60) as u32;
        format!("{:02}:{:02}", h, m)
    }
}

/// Danh sach monitor (x, y, w, h) pixel vat ly. Chi windows co thuc te.
fn monitors() -> Vec<(i32, i32, i32, i32)> {
    #[cfg(windows)]
    {
        use std::ptr;
        #[repr(C)]
        struct RECT { left: i32, top: i32, right: i32, bottom: i32 }
        type MonitorEnumProc = unsafe extern "system" fn(isize, isize, *mut RECT, isize) -> i32;
        #[link(name = "user32")]
        extern "system" { fn EnumDisplayMonitors(hdc: isize, clip: *const RECT, proc: MonitorEnumProc, data: isize) -> i32; }

        unsafe extern "system" fn monitor_cb(_h: isize, _hdc: isize, rect: *mut RECT, data: isize) -> i32 {
            if rect.is_null() { return 1; }
            let r = unsafe { &*rect };
            let v: &mut Vec<(i32, i32, i32, i32)> = unsafe { &mut *(data as *mut Vec<(i32, i32, i32, i32)>) };
            v.push((r.left, r.top, r.right - r.left, r.bottom - r.top));
            1
        }

        let mut out: Vec<(i32, i32, i32, i32)> = Vec::new();
        unsafe {
            let _ = EnumDisplayMonitors(0, ptr::null(), monitor_cb, &mut out as *mut Vec<(i32, i32, i32, i32)> as isize);
        }
        out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Dong bo che do giao dien (0 Sang, 1 Toi, 2 HC) sang cua so Presenter neu dang mo.
pub fn set_theme_mode(m: i32) {
    PRES.with(|p| {
        if let Some(p) = p.borrow().as_ref() {
            p.global::<Theme>().set_mode(m);
        }
    });
}

/// Dung toan bo presenter (dung timer, xoa cua so).
pub fn close() {
    PRES_TIMER.with(|t| {
        if let Some(t) = t.borrow_mut().take() {
            t.stop();
        }
    });
    let w = PRES.with(|p| p.borrow_mut().take());
    if let Some(w) = w { let _ = w.hide(); }
}

/// Bat/tat tu nut Present (duoc goi tu main.rs on_present_changed).
pub fn on_present_changed(app: &AppWindow, present: bool) {
    if present && monitors().len() >= 2 {
        let ok = PRES.with(|p| p.borrow().is_none());
        if ok {
            open(app, true);
        }
    } else if !present {
        close();
    }
}

/// Mo cua so presenter. `auto_second_monitor` = true khi tu Present bat (>= 2 man hinh => man 2, fullscreen).
pub fn open(app: &AppWindow, auto_second_monitor: bool) {
    if PRES.with(|p| p.borrow().is_some()) {
        return;
    }

    // khoi tao dong ho khoi hanh khi mo cua so
    PRES_T0.with(|t| t.set(Some(Instant::now())));

    let pres = match PresenterWindow::new() {
        Ok(p) => p,
        Err(e) => { eprintln!("[M7] tao PresenterWindow that bai: {e}"); return; }
    };
    let pres_h = pres.as_weak();

    // che do giao dien ban dau = che do hien tai cua cua so chinh
    pres.global::<Theme>().set_mode(app.global::<Theme>().get_mode());

    // ---- callbacks nut bam / phim (moi closure co weak rieng, khong bi move xung dot)
    let app_n = app.as_weak();
    pres.on_next(move || {
        let Some(app) = app_n.upgrade() else { return };
        let nav = app.global::<Nav>();
        let g = app.global::<App>();
        let cur = nav.get_cur() as i32;
        let n = g.get_slide_count() as i32;
        if cur + 1 < n {
            let _ = nav.invoke_go(cur + 1, 1);
        }
    });
    let app_p = app.as_weak();
    pres.on_prev(move || {
        let Some(app) = app_p.upgrade() else { return };
        let nav = app.global::<Nav>();
        let cur = nav.get_cur() as i32;
        if cur > 0 {
            let _ = nav.invoke_go(cur - 1, -1);
        }
    });
    let app_f = app.as_weak();
    pres.on_first(move || {
        let Some(app) = app_f.upgrade() else { return };
        let _ = app.global::<Nav>().invoke_go(0, -1);
    });
    let app_l = app.as_weak();
    pres.on_last(move || {
        let Some(app) = app_l.upgrade() else { return };
        let n = app.global::<App>().get_slide_count() as i32;
        if n > 0 { let _ = app.global::<Nav>().invoke_go(n - 1, 1); }
    });
    pres.on_close_request(|| {
        Timer::single_shot(Duration::from_millis(0), || close());
    });
    pres.on_reset_timer(move || {
        PRES_T0.with(|t| t.set(Some(Instant::now())));
    });

    // ---- vi tri / man hinh (PhysicalPosition/PhysicalSize la TRUONG, khong co dau ngoac)
    let pos = app.window().position();
    let size = app.window().size();
    let cx = pos.x + size.width as i32 / 2;
    let cy = pos.y + size.height as i32 / 2;

    let mons = monitors();
    let mut host: Option<(i32, i32, i32, i32)> = mons.first().copied();
    for &m in &mons {
        if cx >= m.0 && cx < m.0 + m.2 && cy >= m.1 && cy < m.1 + m.3 {
            host = Some(m);
            break;
        }
    }

    let second = mons.len() >= 2 && auto_second_monitor;
    if second {
        if let Some((hx, hy, _hw, _hh)) = host {
            for &m in &mons {
                if m != (hx, hy, _hw, _hh) {
                    pres.window().set_position(PhysicalPosition::new(m.0 + 40, m.1 + 40));
                    break;
                }
            }
        }
        if let Err(e) = pres.show() { eprintln!("presenter show: {e}"); }
        pres.window().set_fullscreen(true);
    } else {
        if let Err(e) = pres.show() { eprintln!("presenter show: {e}"); } // cua so thuong, khong fullscreen, khong ep vi tri
    }

    // ---- nut X cua he dieu hanh: don dep qua timer (khong drop cua so dang goi callback)
    pres.window().on_close_requested(move || {
        Timer::single_shot(Duration::from_millis(0), || close());
        CloseRequestResponse::HideWindow
    });

    // ---- luu cua so khoi tao timer
    PRES.with(|p| *p.borrow_mut() = Some(pres));

    let app_w = app.as_weak();
    let timer = Timer::default();
    timer.start(
        TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            let Some(pres) = pres_h.upgrade() else { return };
            let Some(app) = app_w.upgrade() else { return };
            let now = Instant::now();
            let elapsed = PRES_T0.with(|t| t.get().map(|t0| now.duration_since(t0)).unwrap_or(Duration::ZERO));
            pres.set_elapsed(format_elapsed(elapsed).into());
            pres.set_clock(clock_hm().into());

            let nav = app.global::<Nav>();
            let cur = nav.get_cur() as i32;
            let changes = HIST.with(|h| h.borrow().changes);
            let last = PRES_LAST.with(|l| l.get());
            if (cur, changes) != last {
                PRES_LAST.with(|l| l.set((cur, changes)));
                refresh(&app);
            }
        },
    );
    PRES_TIMER.with(|t| *t.borrow_mut() = Some(timer));

    // khoi tao PRES_LAST + render lan dau
    {
        let nav = app.global::<Nav>();
        PRES_LAST.with(|l| l.set((nav.get_cur() as i32, HIST.with(|h| h.borrow().changes))));
    }
    refresh(app);

    // log mo
    let host_txt = match host {
        Some((x, y, w, h)) => format!("{x},{y},{w}x{h}"),
        None => "-".into(),
    };
    eprintln!("[M7] presenter open monitors={} second={} host={}", mons.len(), second, host_txt);
}

/// Cap nhat nhan slide, notes, aspect va render anh hien tai/ke tiep.
pub fn refresh(app: &AppWindow) {
    let app_h = app.clone_strong();
    let g = app_h.global::<App>();
    let nav = app_h.global::<Nav>();
    let cur = nav.get_cur() as usize;
    let n = g.get_slide_count() as usize;

    let (notes, notes_len) = PROJECT.with(|p| {
        let b = p.borrow();
        let Some(proj_rc) = b.as_ref() else { return (String::new(), 0usize); };
        let proj = proj_rc.borrow();
        let texts: Vec<String> = proj
            .slides
            .get(cur)
            .into_iter()
            .flat_map(|s| &s.marks)
            .filter(|m| m.is_text_kind())
            .filter_map(|m| if m.text.is_empty() { None } else { Some(m.text.clone()) })
            .collect();
        (texts.join("\n"), texts.len())
    });

    let mut res_w = g.get_res_w() as f32;
    let mut res_h = g.get_res_h() as f32;
    if res_w <= 0.0 { res_w = 1920.0; }
    if res_h <= 0.0 { res_h = 1080.0; }
    let aspect = res_w / res_h;

    let seq = PRES_SEQ.fetch_add(1, Ordering::SeqCst) + 1;

    let src = match SOURCE_PDF.with(|s| s.borrow().clone()) {
        Some(s) => s,
        None => return,
    };
    let project = PROJECT.with(|p| {
        let b = p.borrow();
        let Some(rc) = b.as_ref() else { return None };
        let x = rc.borrow().clone();
        Some(x)
    });
    let Some(project) = project else { return };
    let aspects = collect_aspects(&g);

    let w: u32 = 960;
    let h = ((960.0 * res_h / res_w).round() as u32).max(2);
    let indices: Vec<usize> = if cur + 1 < n { vec![cur, cur + 1] } else { vec![cur] };

    PRES.with(|p| {
        let b = p.borrow();
        let Some(pres) = b.as_ref() else { return };
        pres.set_slide_label(format!("{} / {}", cur + 1, n).into());
        pres.set_has_next(cur + 1 < n);
        pres.set_notes(notes.into());
        pres.set_cur_aspect(aspect);
        let pres_h = pres.as_weak();
        let _ = std::thread::Builder::new()
            .name("presenter-render".into())
            .spawn(move || {
            let fonts = match load_fonts(BVP_REG, BVP_BOLD) {
                Ok(f) => f,
                Err(e) => { eprintln!("[M7] load_fonts: {e}"); return; }
            };
            // sao chép RGBA → bộ đệm Slint trên luồng nền; UI chỉ bọc lại (không đứng khi lật)
            let r = compose_slides(&src, &project, &indices, w, h, &aspects, &fonts).map(|v| {
                v.iter()
                    .map(|i| SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&i.rgba, i.w, i.h))
                    .collect::<Vec<_>>()
            });
            let _ = invoke_from_event_loop(move || {
                if seq != PRES_SEQ.load(Ordering::SeqCst) {
                    return;
                }
                let Some(pres) = pres_h.upgrade() else { return };
                let t_ui = std::time::Instant::now();
                match r {
                    Ok(imgs) => {
                        let mut it = imgs.into_iter();
                        if let Some(buf) = it.next() {
                            pres.set_cur_img(Image::from_rgba8(buf));
                        }
                        let t_cur = t_ui.elapsed();
                        if let Some(buf) = it.next() {
                            pres.set_next_img(Image::from_rgba8(buf));
                        } else {
                            // trang cuối: bỏ ảnh «kế tiếp» cũ, nếu không chữ «Hết trang trình chiếu» đè lên bản xem trước trang trước
                            pres.set_next_img(Image::default());
                        }
                        // đo từng bước trên luồng UI (Windows): >8 ms mới in
                        if t_ui.elapsed().as_millis() > 8 {
                            eprintln!("[ui-slow] presenter apply cur={:?} tổng={:?}", t_cur, t_ui.elapsed());
                        }
                    }
                    Err(e) => eprintln!("[M7] compose_slides: {e}"),
                }
                eprintln!("[M7] presenter refresh cur={} notes_len={}", cur, notes_len);
            });
        });
    });
}

/// Doc page-aspects tu App thanh Vec<f32> (giong ham collect_aspects trong main.rs, viet lai o module).
fn collect_aspects(g: &App) -> Vec<f32> {
    let m = g.get_page_aspects();
    (0..m.row_count()).filter_map(|i| m.row_data(i)).collect()
}

/// Gan `on_toggle_presenter` + `on_close_requested` cua so chinh. Goi 1 lan sau cac callback khac, TRUOC app.show().
pub fn setup(app: &AppWindow) {
    let app_h = app.clone_strong();
    let weak = app.as_weak();

    // tu dong mo cua so presenter sau 1.5s khi bien truong TR_TEST_PRESENTER duoc dat (chuyen tu cuoi open())
    if std::env::var_os("TR_TEST_PRESENTER").is_some() {
        Timer::single_shot(Duration::from_millis(1500), move || {
            if let Some(app) = weak.upgrade() {
                open(&app, false);
            }
        });
    }

    app.global::<App>().on_toggle_presenter(move || {
        // dang mo -> dong; chua mo -> mo (tu dong sang man hinh 2 neu dang Present)
        if PRES.with(|p| p.borrow().is_some()) {
            close();
        } else {
            let present = app_h.global::<App>().get_present();
            open(&app_h, present);
        }
    });

    // cua so chinh an/dong -> dong presenter de run_event_loop khong bi treo (presenter la cua so thuong)
    // L4-05: việc đóng do main.rs quyết (hỏi Lưu/Không lưu/Hủy nếu còn sửa chưa lưu), rồi tự ẩn cửa sổ
    let app_c = app.as_weak();
    app.window().on_close_requested(move || {
        if let Some(a) = app_c.upgrade() {
            a.global::<App>().invoke_confirm_answer("close-request".into());
        }
        CloseRequestResponse::KeepWindowShown
    });
}
