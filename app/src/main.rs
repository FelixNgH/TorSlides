// 🔴 WINDOWS (24/10 22:1x — máy Windows thật): bản Release phải ẩn cửa sổ console
// (trước đây console đen che app — lỗi thấy lúc Claude chạy win_kiem.sh 21:5x).
// Bản debug giữ console để xem log.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use slint::{ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, SharedString, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use tr_core::{Crop, History, PlacedPage, Project};

slint::include_modules!();

mod i18n;
mod presenter;
use i18n::tr;

const THUMB_W: u32 = tr_render::THUMB_W; // 2x cell 100px để hover zoom còn nét (cache đĩa + pool dùng cùng bề rộng)
const THUMB_SLIDE_TAG: u64 = tr_render::TOKEN_THUMB_TAG;
const VIEWER_TAG: u64 = 0xFFFF_FFFE;
const REGION_TAG: u64 = tr_render::TOKEN_REGION_TAG;

// Nhan + icon cua thanh cong cu (dung cho --ui-dump va tham chieu khi doi icon).
const TOOLBAR_ICONS: &[(&str, &str)] = &[
    ("Select", "mouse-pointer-2"),
    ("Pen", "pencil"),
    ("Highlighter", "highlighter"),
    ("Line", "minus"),
    ("Arrow", "arrow-up-right"),
    ("Rect", "square"),
    ("Ellipse", "circle"),
    ("Cloud", "cloud"),
    ("Text", "type"),
    ("Note", "sticky-note"),
    ("Eraser", "eraser"),
    ("Undo", "undo-2"),
    ("Clear", "trash-2"),
    ("Present", "play"),
    ("Export", "download"),
    ("Open", "folder-open"),
    ("Save", "save"),
    ("View", "sun"),
    ("About", "info"),
];

/// cạnh tối đa ảnh nền viewer (A8 RAM: 4096² ≈ 64 MB ×(bản cũ+mới+texture)); đo Linux CR9 zoom sâu: 3072 ⇒ RSS 265 MB, 2048 ⇒ 222 MB. Vượt ~1,6× thì vùng nhìn dựng riêng từ đệm tile/PDF gốc (28 ms)
const VIEWER_BASE_MAX: u32 = 2048;

thread_local! {
    // Chủ sở hữu duy nhất của các model; truy cập được cả từ callback Slint lẫn
    // dispatcher sự kiện worker (cả hai đều chạy trên main/UI thread).
    /// đã ghi mốc «thumbnail trong khung nhìn sẵn sàng» của tài liệu hiện tại chưa
    static VIEW_THUMBS_LOGGED: Cell<bool> = const { Cell::new(false) };
    static THUMB_MODEL: RefCell<Option<Rc<VecModel<ThumbItem>>>> = const { RefCell::new(None) };
    static SLIDE_MODELS: RefCell<Vec<Rc<VecModel<PageItem>>>> = const { RefCell::new(Vec::new()) };
    static TAB_COUNTS: RefCell<Option<Rc<VecModel<i32>>>> = const { RefCell::new(None) };
    static PROJECT: RefCell<Option<Rc<RefCell<Project>>>> = const { RefCell::new(None) };
    static VIEWER_SEQ: Cell<u64> = Cell::new(1);
    /// số thứ tự vùng zoom sâu hiện hành + (trang, cỡ ảnh nền) đã xin gần nhất của viewer
    static REGION_SEQ: Cell<u64> = Cell::new(1);
    static VIEWER_BASE: Cell<Option<(i32, u32)>> = Cell::new(None);
    static HIST: RefCell<History> = RefCell::new(History::default());
    static NUDGE_LAST: RefCell<Option<(u64, std::time::Instant, u64)>> = const { RefCell::new(None) };
    static GEST_ORIG: RefCell<Option<PlacedPage>> = const { RefCell::new(None) };
    // snapshot TRƯỚC gesture gần nhất + cờ "đã commit" — Esc phải huỷ được cả khi
    // chuột đã nhả (pointer-up gọi gesture-end => commit_op ăn mất pending)
    static CANCEL_SNAP: RefCell<Option<Vec<tr_core::Slide>>> = const { RefCell::new(None) };
    static CANCEL_DIRTY: Cell<bool> = Cell::new(false);
    static MARK_MODELS: RefCell<Vec<Rc<VecModel<MarkItem>>>> = const { RefCell::new(Vec::new()) };
    static MARK_DRAFT: RefCell<Option<tr_core::markup::Mark>> = const { RefCell::new(None) };
    static MARK_SEL_ORIG: RefCell<Option<tr_core::markup::Mark>> = const { RefCell::new(None) };
    static KB_TIMER: RefCell<Option<slint::Timer>> = const { RefCell::new(None) };
    static RENDERER: RefCell<Option<tr_render::Renderer>> = const { RefCell::new(None) };
    // (trang, w, h) -> (số thứ tự chèn, ảnh dùng chung)
    static ITEM_IMG: RefCell<HashMap<(i32, u32, u32), (u64, Image)>> = RefCell::new(HashMap::new());
    static ITEM_SEQ: Cell<u64> = Cell::new(0);
    static NAV_GEN: Cell<u64> = const { Cell::new(0) };
    static CUR_SLIDE: Cell<usize> = Cell::new(0);
    // M4: thời điểm lật slide gần nhất — timer tick-ms chạy 700ms sau đó (chuyển cảnh)
    static LAST_NAV: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    // M5: PDF nguồn hiện hành (mở từ CLI hoặc giải nén từ .pdfsl) + mốc autosave
    static SOURCE_PDF: RefCell<Option<std::path::PathBuf>> = const { RefCell::new(None) };
    static LAST_SAVED: Cell<u64> = Cell::new(0);
    // L4-05: mốc LẦN LƯU CỦA NGƯỜI DÙNG (autosave không tính) + việc làm tiếp sau khi lưu xong
    static USER_SAVED: Cell<u64> = Cell::new(0);
    // Nội dung slide lúc mở / lúc người dùng lưu: sửa rồi hoàn tác hết ⇒ giống mốc ⇒ không phải "chưa lưu", không cần nháp.
    // None = không biết (vừa khôi phục nháp) ⇒ luôn coi là còn sửa.
    static BASE_SLIDES: RefCell<Option<Vec<tr_core::Slide>>> = const { RefCell::new(None) };
    // L5-01: bản nháp của phiên chết đang chờ hỏi (nháp, PDF nguồn) + PDF nguồn gốc khi đang làm tiếp từ nháp
    static RECOVER: RefCell<Option<(std::path::PathBuf, std::path::PathBuf)>> = const { RefCell::new(None) };
    static KEEP_AUTOSAVE: Cell<bool> = Cell::new(false); // "Để sau": không xoá nháp khi thoát
    // khoá hệ điều hành trên nháp đang dùng: giữ đến khi tiến trình chết (sập cũng nhả) ⇒ cửa sổ thứ hai biết nháp có chủ
    static AUTOSAVE_LOCK: RefCell<Option<(std::path::PathBuf, std::fs::File)>> = const { RefCell::new(None) };
    static AUTOSAVE_SRC: RefCell<Option<std::path::PathBuf>> = const { RefCell::new(None) };
    static AFTER_SAVE: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    // M8: bitmap slide cho transition Cube (slide_idx -> (HIST.changes lúc render, RGBA))
    // + token chống race khi flip liên tiếp (thread cũ xong sau không ghi đè kết quả mới)
    static CUBE_CACHE: RefCell<HashMap<usize, (u64, std::vec::Vec<u8>)>> =
        RefCell::new(HashMap::new());
    static CUBE_CHANGES: Cell<u64> = Cell::new(0);
    static CUBE_GEN: Cell<u64> = Cell::new(0);
    // scene mẫu ban đầu chỉ dựng cho lần mở PDF ĐẦU TIÊN của tiến trình —
    // do_open (.pdfsl) phải tắt nó, nếu không mở lại dự án bị cộng thêm 2 trang giả
    static MOCK_FILL: Cell<bool> = Cell::new(false);
    // tên hiển thị ưu tiên khi doc-opened về từ .pdfsl (giữ tên bộ gốc, không phải tạm rt-*.pdf)
    // .pdfsl truyền qua đối số dòng lệnh (bấm đúp trong Explorer) — run_open lấy một lần
    static STARTUP_PROJECT: RefCell<Option<std::path::PathBuf>> = const { RefCell::new(None) };
    static DISPLAY_NAME: RefCell<Option<String>> = const { RefCell::new(None) };
    // tên đang hiện trên thanh trên (DISPLAY_NAME bị take() lúc mở) — gốc của tên gợi ý khi Lưu/Xuất
    static SHOWN_NAME: RefCell<String> = const { RefCell::new(String::new()) };
    // "+ Thêm bản vẽ" / Tệp > Mở khi chọn PDF: một đường mở PDF dùng chung
    static ADD_PDF: RefCell<Option<Rc<dyn Fn(std::path::PathBuf)>>> = const { RefCell::new(None) };
}

/// Kích thước bitmap cube: rộng 560, cao theo aspect canvas — warp mỗi tick trên
/// UI thread (đo 22fps khi 960 vì warp + 3 lần clone 2MB/tick; 560 + warp thẳng
/// vào SharedPixelBuffer: median 55.2fps ở 640 → ~62fps ở 560, ngưỡng §5.3 ≥55).
const CUBE_W: u32 = 560;

thread_local! {
    /// chẩn đoán Present: cỡ cửa sổ lần trước (w<<32|h) — in "[sz]" khi đổi
    static LAST_SZ: Cell<u64> = const { Cell::new(0) };
    /// UX đợt 2: cờ "đang có gesture item" (gesture-begin..end) — poll vẽ Bút dự phòng
    /// phải nhịn khi item đang kéo, tránh vẽ nét + kéo item cùng lúc.
    static GEST_ACTIVE: Cell<bool> = const { Cell::new(false) };
    static POLL_DOWN: Cell<bool> = const { Cell::new(false) };
    /// Opus UX A6: số tick liên tiếp nút trái giữ (poll) + cờ "nét này do poll mở".
    /// Poll chỉ mở nét khi giữ ≥ 2 tick mà dta vẫn chưa mở (tránh mở kép cùng dta), và chỉ
    /// cấp mark-move cho nét DO NÓ mở (nét của dta đã có moved đúng toạ độ — trộn điểm poll
    /// vào sẽ làm nét răng cưa nếu gốc toạ độ lệch).
    static POLL_TICKS: Cell<u32> = const { Cell::new(0) };
    static POLL_OWN: Cell<bool> = const { Cell::new(false) };
    // Tẩy không bật App.drawing ⇒ cờ riêng: phiên xoá (begin_op ở mark-begin, commit ở mark-end) đang mở.
    // Thiếu cờ này, poll Windows gọi mark-begin lần 2 sau khi dta đã xoá ⇒ ghi đè pending ⇒ Ctrl+Z bỏ qua bước Tẩy.
    static ERASE_ACTIVE: Cell<bool> = const { Cell::new(false) };
    // Điểm Tẩy trước đó (%): kéo nhanh bước chuột > bán kính trúng ⇒ phải quét cả đoạn, không chỉ điểm cuối.
    static ERASE_LAST: Cell<(f32, f32)> = const { Cell::new((0.0, 0.0)) };
}

#[cfg(windows)]
fn win_lbutton_down() -> bool {
    #[link(name = "user32")]
    extern "system" { fn GetAsyncKeyState(v: i32) -> i16; }
    let st = unsafe { GetAsyncKeyState(0x01) }; // VK_LBUTTON
    (st as u16) & 0x8000 != 0
}

#[cfg(windows)]
fn win_cursor_screen() -> Option<(i32, i32)> {
    #[repr(C)]
    struct POINT { x: i32, y: i32 }
    #[link(name = "user32")]
    extern "system" { fn GetCursorPos(lp: *mut POINT) -> i32; }
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    Some((pt.x, pt.y))
}

/// Opus UX đợt 4: Windows đặt cửa sổ kiểu bậc thang (CW_USEDEFAULT) — mỗi lần mở lệch
/// +26 px; tới ~234,234 đáy cửa sổ 859 px lọt dưới thanh taskbar (win_ux 214915: bấm "+"
/// / Trình chiếu trúng icon Edge). Căn giữa trong VÙNG LÀM VIỆC (trừ taskbar) — không đổi
/// kích thước/bố cục.
#[cfg(windows)]
fn win_work_area() -> Option<(i32, i32, i32, i32)> {
    #[repr(C)]
    struct RECT { l: i32, t: i32, r: i32, b: i32 }
    #[link(name = "user32")]
    extern "system" {
        fn SystemParametersInfoW(action: u32, uparam: u32, pv: *mut RECT, fwinini: u32) -> i32;
    }
    let mut wa = RECT { l: 0, t: 0, r: 0, b: 0 };
    if unsafe { SystemParametersInfoW(0x0030, 0, &mut wa, 0) } == 0 { // SPI_GETWORKAREA
        return None;
    }
    Some((wa.l, wa.t, wa.r - wa.l, wa.b - wa.t))
}

/// Toạ độ góc ngoài để cửa sổ (w×h px vật lý) nằm giữa vùng làm việc.
#[cfg(windows)]
fn win_centered_pos(w: i32, h: i32) -> Option<(i32, i32)> {
    let (l, t, ww, wh) = win_work_area()?;
    Some((l + ((ww - w) / 2).max(0), t + ((wh - h) / 2).max(0)))
}

/// TRƯỚC app.show(): winit chưa có cửa sổ ⇒ Slint giữ vị trí trong thuộc tính tạo cửa sổ
/// (không nhảy chỗ khi hiện). Cỡ ngoài ước theo DPI hệ thống (1440×850 logic + viền ≈
/// 1456×859 ở 100 %); sau khi hiện, `win_fix_position_after_show` chỉnh lại theo cỡ thật.
#[cfg(windows)]
fn win_center_before_show(app: &AppWindow) {
    #[link(name = "user32")]
    extern "system" { fn GetDpiForSystem() -> u32; }
    let s = (unsafe { GetDpiForSystem() }.max(96)) as f32 / 96.0;
    let (w, h) = ((1456.0 * s) as i32, (859.0 * s) as i32);
    if let Some((x, y)) = win_centered_pos(w, h) {
        app.window().set_position(slint::PhysicalPosition::new(x, y));
        eprintln!("[win] đặt giữa vùng làm việc (ước {w}x{h}) → {x},{y}");
    }
}

#[cfg(windows)]
fn win_fix_position_after_show(app: &AppWindow) {
    let weak = app.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(0), move || {
        let Some(app) = weak.upgrade() else { return };
        use slint::winit_030::WinitWindowAccessor;
        app.window().with_winit_window(|ww| {
            let sz = ww.outer_size();
            let Some((l, t, aw, ah)) = win_work_area() else { return };
            let Ok(p) = ww.outer_position() else { return };
            let (w, h) = (sz.width as i32, sz.height as i32);
            let fits = p.x >= l && p.y >= t && p.x + w <= l + aw && p.y + h <= t + ah;
            if !fits {
                if let Some((x, y)) = win_centered_pos(w, h) {
                    app.window().set_position(slint::PhysicalPosition::new(x, y));
                    eprintln!("[win] chỉnh vị trí sau khi hiện {w}x{h}: {},{} → {x},{y}", p.x, p.y);
                }
            }
        });
    });
}

/// UX Present (Opus đợt 8): lần ĐẦU vào Present, winit (`set_fullscreen`) gọi
/// `CoCreateInstance(CLSID_TaskbarList)` + `HrInit` NGAY TRÊN LUỒNG UI để đánh dấu cửa sổ
/// toàn màn với taskbar — nạp explorerframe.dll + RPC sang explorer lần đầu ⇒ luồng UI đứng
/// (win_ux 234321: 2 nhịp 65+63 ms lúc vào ⇒ dung_ui [55]). Nạp sẵn ở luồng nền lúc khởi động
/// (giữ đối tượng sống ⇒ DLL ở lại tiến trình) — lần winit tạo sau chỉ còn rẻ.
#[cfg(windows)]
fn win_prewarm_taskbar_com() {
    let _ = std::thread::Builder::new().name("taskbar-prewarm".into()).spawn(|| {
        #[repr(C)]
        struct Guid(u32, u16, u16, [u8; 8]);
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(r: *mut core::ffi::c_void, co: u32) -> i32;
            fn CoCreateInstance(cls: *const Guid, outer: *mut core::ffi::c_void, ctx: u32,
                                iid: *const Guid, out: *mut *mut core::ffi::c_void) -> i32;
        }
        const CLSID_TASKBARLIST: Guid = Guid(0x56FDF344, 0xFD6D, 0x11d0, [0x95, 0x8A, 0x00, 0x60, 0x97, 0xC9, 0xA0, 0x90]);
        const IID_ITASKBARLIST2: Guid = Guid(0x602D4995, 0xB13A, 0x429b, [0xA6, 0x6E, 0x19, 0x35, 0xE4, 0x4F, 0x43, 0x17]);
        let t = std::time::Instant::now();
        unsafe {
            let _ = CoInitializeEx(std::ptr::null_mut(), 0x2); // COINIT_APARTMENTTHREADED
            let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
            let hr = CoCreateInstance(&CLSID_TASKBARLIST, std::ptr::null_mut(), 0x17, &IID_ITASKBARLIST2, &mut p);
            if hr == 0 && !p.is_null() {
                // vtable: QueryInterface, AddRef, Release, HrInit, …
                let vt = *(p as *const *const usize);
                let hr_init: unsafe extern "system" fn(*mut core::ffi::c_void) -> i32 = std::mem::transmute(*vt.add(3));
                let hi = hr_init(p);
                eprintln!("[win] taskbar COM nạp sẵn {} ms (hr={hr:#x} init={hi:#x})", t.elapsed().as_millis());
                // KHÔNG Release và không CoUninitialize: giữ DLL + kết nối explorer cho winit.
            } else {
                eprintln!("[win] taskbar COM nạp sẵn hỏng hr={hr:#x}");
            }
        }
    });
}

/// UX đợt 2: dự phòng VẼ BÚT trên Windows — bộ đo ghi 2/2 lần pointer-down KHÔNG tới
/// dta (không [M3] nào) dù mọi thử tay trên máy đều ra nét. Timer 16 ms dò con trỏ:
/// nút trái GIỮ trong canvas + tool != select ⇒ tự mark-begin/move/end đi đúng đường
/// dta dùng. dta hoạt động bình thường thì App.drawing đã true ⇒ poll chỉfeeding move
/// (mark-move tự lọc quãng đường) — không vẽ kép.
#[allow(dead_code)]
fn pen_tool_index(tool: &str) -> i32 {
    match tool {
        "pen" => 0, "hi" => 1, "line" => 2, "arrow" => 3, "rect" => 4,
        "ellipse" => 5, "cloud" => 6, "text" => 7, "note" => 8, "eraser" => 9,
        _ => -1,
    }
}

/// Font Be Vietnam Pro (OFL) nhúng lúc biên dịch — dùng cho render Presenter (M7).
const BVP_REG: &[u8] = include_bytes!("../../assets/fonts/BeVietnamPro-Regular.ttf");
const BVP_BOLD: &[u8] = include_bytes!("../../assets/fonts/BeVietnamPro-Bold.ttf");

thread_local! {
    /// nền render đã áp cho ảnh bản vẽ đang giữ (so với `render_basis` để biết có cần dựng lại)
    static RENDERED_BASIS: Cell<f32> = Cell::new(0.0);
}

/// nền render cho trang đặt trên slide. A8 RAM (Private ≤250 MB): ngoài Present chỉ cần đủ điểm ảnh vật lý của canvas
/// (tròn lên bội 128, tối đa res_w) — ảnh res_w đầy đủ chiếm gấp ~(res_w/canvas)² RAM; Present dùng res_w để nét 1:1.
fn render_basis(app_h: &AppWindow) -> f32 {
    let g = app_h.global::<App>();
    let rw = g.get_res_w() as f32;
    let cv = app_h.get_probe_stage_w() * app_h.window().scale_factor();
    if g.get_present() || cv < 1.0 {
        return rw; // Present, hoặc chưa bố cục xong
    }
    ((cv / 128.0).ceil() * 128.0).max(640.0).min(rw)
}

/// canvas lớn lên / vào Present ⇒ dựng lại ảnh đang giữ cho nét; thu nhỏ rõ rệt / thoát Present ⇒ dựng nhỏ lại để trả RAM
fn refresh_item_renders(app_h: &AppWindow) {
    let t = render_basis(app_h);
    let rb = RENDERED_BASIS.with(|c| c.get());
    if t == rb || (t < rb && t * 1.25 >= rb) { return; }
    RENDERED_BASIS.with(|c| c.set(t));
    let held: Vec<(usize, Vec<i32>)> = SLIDE_MODELS.with(|sm| {
        sm.borrow().iter().enumerate().map(|(s, m)| {
            (s, (0..m.row_count()).filter_map(|r| m.row_data(r)).filter(|it| it.tag != 0).map(|it| it.id).collect())
        }).collect()
    });
    for (s, ids) in held {
        for id in ids {
            let it = PROJECT.with(|p| p.borrow().as_ref().and_then(|rp| rp.borrow().find(s, id as u64).cloned()));
            if let Some(it) = it { request_item_render(app_h, s, &it, t); }
        }
    }
}

fn get_thumb_model() -> Option<Rc<VecModel<ThumbItem>>> {
    THUMB_MODEL.with(|tm| tm.borrow().clone())
}

// ================= M2: đồng bộ model <-> project =================

/// rebuild model của 1 slide từ Project (giữ ảnh theo id, sắp theo z)
/// cập nhật App.pages-used theo slide hiện hành (viền thumbnail "đang dùng")
fn update_pages_used(app_h: &AppWindow) {
    let g = app_h.global::<App>();
    let n_pages = g.get_page_count().max(0) as usize;
    let mut v = vec![0i32; n_pages];
    let proj = PROJECT.with(|p| p.borrow().as_ref().unwrap().borrow().snapshot());
    if let Some(sl) = proj.get(app_h.global::<Nav>().get_cur() as usize) {
        for it in &sl.items {
            if (it.page as usize) < n_pages {
                v[it.page as usize] = 1;
            }
        }
    }
    g.set_pages_used(ModelRc::new(VecModel::from(v)));
}

/// L4-03: đưa số model (slide/tab/mark) khớp Project sau thêm slide / Hoàn tác / Làm lại;
/// Nav.cur vượt quá thì về slide cuối.
fn sync_slide_count(app_h: &AppWindow) {
    let n = PROJECT.with(|p| p.borrow().as_ref().unwrap().borrow().slides.len()).max(1);
    SLIDE_MODELS.with(|sm| {
        let mut sm = sm.borrow_mut();
        sm.truncate(n);
        while sm.len() < n {
            sm.push(Rc::new(VecModel::default()));
        }
    });
    MARK_MODELS.with(|m| {
        let mut m = m.borrow_mut();
        m.truncate(n);
        while m.len() < n {
            m.push(Rc::new(VecModel::default()));
        }
    });
    TAB_COUNTS.with(|t| {
        let t = t.borrow();
        let t = t.as_ref().unwrap();
        while t.row_count() > n {
            t.remove(t.row_count() - 1);
        }
        while t.row_count() < n {
            t.push(0);
        }
    });
    let g = app_h.global::<App>();
    g.set_slide_count(n as i32);
    let nav = app_h.global::<Nav>();
    let old = nav.get_cur();
    if old as usize >= n {
        let last = n as i32 - 1;
        nav.set_prev(old.min(last));
        nav.set_cur(last);
        nav.set_flip(nav.get_flip() + 1);
        g.invoke_nav_applied(last, old.min(last));
    }
}

fn rebuild_slide_model(app_h: &AppWindow, i: usize) {
    // UX A4: row dựng lại từ Project (đã có hình học mới nhất) ⇒ bỏ lớp sống của slide này
    if app_h.global::<App>().get_live_id() >= 0 && LIVE_SLIDE.with(|s| s.get()) == i {
        app_h.global::<App>().set_live_id(-1);
    }
    let mut need_render: Vec<(u64, PlacedPage)> = Vec::new();
    SLIDE_MODELS.with(|sm| {
        let sm = sm.borrow();
        let m = &sm[i];
        let mut imgs: HashMap<u64, Image> = HashMap::new();
        for row in 0..m.row_count() {
            if let Some(it) = m.row_data(row) {
                if it.tag != 0 { imgs.insert(it.id as u64, it.img); }
            }
        }
        let project = PROJECT.with(|p| p.borrow().as_ref().unwrap().borrow().snapshot());
        let Some(slide) = project.get(i) else { return };
        let mut items: Vec<PlacedPage> = slide.items.clone();
        items.sort_by_key(|it| it.z);
        let rows: Vec<PageItem> = items
            .iter()
            .map(|it| {
                let has_img = imgs.contains_key(&it.id);
                if !has_img {
                    need_render.push((it.id, it.clone()));
                }
                PageItem {
                    id: it.id as i32,
                    page: it.page as i32,
                    x: it.x,
                    y: it.y,
                    w: it.w,
                    aspect: it.aspect,
                    img: imgs.get(&it.id).cloned().unwrap_or_default(),
                    tag: if has_img { 1 } else { 0 },
                    cl: it.crop.left,
                    cr: it.crop.right,
                    ct: it.crop.top,
                    cb: it.crop.bottom,
                    z: it.z as i32,
                }
            })
            .collect();
        m.set_vec(rows);
        TAB_COUNTS.with(|t| {
            t.borrow().as_ref().unwrap().set_row_data(i, m.row_count() as i32)
        });
    });
    // "đang dùng" cho viền thumbnail: trang nào nằm trên slide hiện hành
    update_pages_used(app_h);
    if !need_render.is_empty() {
        let _g = app_h.global::<App>();
        let basis = render_basis(app_h);
        for (_id, it) in need_render {
            request_item_render(app_h, i, &it, basis);
        }
    }
    // trang cuối của slide hiện tại đổi -> tông nền đổi (KIỂU KODI)
    if i == app_h.global::<Nav>().get_cur() as usize {
        update_bg(app_h, -1);
    }
}

/// A8 RAM (Private ≤250 MB): mỗi slide giữ ~58 MB ảnh bản vẽ (đệm Slint + Skia + texture). Thả ảnh các slide
/// ngoài `keep`, thay bằng thumbnail trang (đã có sẵn, như lúc vừa đặt) + tag=0 ⇒ lật tới thì render lại,
/// người dùng thấy ngay bản mờ rồi nét dần, không thấy trang trắng.
fn evict_slide_imgs(app_h: &AppWindow, keep: &[usize]) {
    let g = app_h.global::<App>();
    let thumbs = g.get_thumbs();
    SLIDE_MODELS.with(|sm| {
        for (i, m) in sm.borrow().iter().enumerate() {
            if keep.contains(&i) { continue; }
            for r in 0..m.row_count() {
                if let Some(mut it) = m.row_data(r) {
                    if it.tag != 0 {
                        it.img = thumbs.row_data(it.page as usize).map(|t| t.img).unwrap_or_default();
                        it.tag = 0;
                        m.set_row_data(r, it);
                    }
                }
            }
        }
    });
    ITEM_IMG.with(|c| c.borrow_mut().clear());
}

/// slide cần giữ ảnh: hiện hành, kế khi Present (vẽ ẩn trước), và slide trước nếu `with_prev` (đang chuyển cảnh)
fn keep_slides(app_h: &AppWindow, with_prev: Option<usize>) -> Vec<usize> {
    let cur = app_h.global::<Nav>().get_cur() as usize;
    let mut v = vec![cur];
    if app_h.global::<App>().get_present() { v.push(cur + 1); }
    v.extend(with_prev);
    v
}

/// Ảnh bản vẽ dùng chung theo (trang, w, h); giữ tối đa «số bản vẽ đang đặt trang đó» ảnh mỗi trang (bỏ cũ nhất).
fn share_item_img(
    c: &mut HashMap<(i32, u32, u32), (u64, Image)>,
    used: &HashMap<i32, usize>,
    key: (i32, u32, u32),
    seq: u64,
    img: Image,
) -> Image {
    c.retain(|k, _| used.contains_key(&k.0));
    let img = c.entry(key).or_insert((seq, img)).1.clone();
    let cap = used.get(&key.0).copied().unwrap_or(1).max(1);
    while c.keys().filter(|k| k.0 == key.0).count() > cap {
        let old = c.iter().filter(|(k, _)| k.0 == key.0).min_by_key(|(_, v)| v.0).map(|(k, _)| *k).unwrap();
        c.remove(&old);
    }
    img
}

#[cfg(test)]
mod item_img_tests {
    use super::*;
    #[test]
    fn doi_co_nhieu_lan_khong_phinh() {
        let (mut c, used) = (HashMap::new(), HashMap::from([(3, 1usize)]));
        for i in 0..50u32 { share_item_img(&mut c, &used, (3, 100 + i, 70), i as u64 + 1, Image::default()); }
        assert_eq!(c.len(), 1);
        assert!(c.contains_key(&(3, 149, 70)));
        let used = HashMap::from([(3, 2usize), (4, 1)]);
        share_item_img(&mut c, &used, (4, 9, 9), 99, Image::default());
        assert_eq!(c.len(), 2); // trang 3 còn 1 + trang 4
        let used = HashMap::from([(4, 1usize)]);
        share_item_img(&mut c, &used, (4, 9, 9), 100, Image::default());
        assert_eq!(c.len(), 1); // trang 3 hết được đặt ⇒ bỏ
    }
}

/// yêu cầu render FULL trang đủ nét cho vùng crop hiển thị 1:1
fn request_item_render(app_h: &AppWindow, slide: usize, it: &PlacedPage, basis: f32) {
    let g = app_h.global::<App>();
    let (vw, _vh) = it.visible_vw_vh();
    let page_aspect = g
        .get_page_aspects()
        .row_data(it.page as usize)
        .unwrap_or(1.414);
    let w_px = ((it.w / 100.0 * basis / vw) as u32).clamp(64, 4096);
    let h_px = (w_px as f32 / page_aspect) as u32 + 4;
    RENDERER.with(|r| {
        if let Some(r) = r.borrow().as_ref() {
            r.request(it.page, w_px, h_px, token_item(slide, it.id));
        }
    });
}

/// cập nhật 1 row trong model slide theo id
fn update_item_row(slide: usize, id: u64, f: impl FnOnce(&mut PageItem)) {
    SLIDE_MODELS.with(|sm| {
        let sm = sm.borrow();
        let m = &sm[slide];
        for row in 0..m.row_count() {
            if let Some(mut it) = m.row_data(row) {
                if it.id == id as i32 {
                    f(&mut it);
                    m.set_row_data(row, it);
                    return;
                }
            }
        }
    });
}

/// scale chung: Some(aspect) = tự do (Shift)
fn scale_common(app_h: &AppWindow, id: i32, w: Option<f32>, aspect: Option<f32>) {
    let cur = nav_cur();
    let (nw, na) = PROJECT.with(|p| {
        let proj = p.borrow();
        let mut proj = proj.as_ref().unwrap().borrow_mut();
        let ok = proj.set_item(cur, id as u64, |it| {
            if let Some(w) = w {
                it.w = w.clamp(6.0, 120.0);
            }
            if let Some(a) = aspect {
                it.aspect = a.clamp(0.2, 10.0);
            }
        });
        if ok {
            let it = proj.find(cur, id as u64).unwrap();
            (it.w, it.aspect)
        } else {
            (0.0, 1.0)
        }
    });
    live_item(app_h, cur, id as u64, |it| {
        it.w = nw;
        it.aspect = na;
    });
}

thread_local! {
    /// slide của cử chỉ đang "sống" (App.live-id) — ghi row đúng slide khi nhả chuột
    static LIVE_SLIDE: Cell<usize> = Cell::new(0);
}

/// UX A4 (kéo trang 48 fps, khung max 91 ms trên Windows GPU): trong cử chỉ kéo/co giãn/cắt
/// KHÔNG set_row_data mỗi nhịp chuột — đổi row làm bẩn binding `source` của Image ⇒ renderer
/// Skia chép lại pixel + quét alpha + tải lại cả ảnh trang (~5 MB) lên GPU MỖI khung. Hình học
/// sống đi qua App.live-it (stage.slint PageItemView); row model ghi 1 lần ở live_commit.
fn live_item(app_h: &AppWindow, slide: usize, id: u64, f: impl FnOnce(&mut PageItem)) {
    let g = app_h.global::<App>();
    let mut li = if g.get_live_id() == id as i32 && LIVE_SLIDE.with(|s| s.get()) == slide {
        g.get_live_it()
    } else {
        live_commit(app_h);
        let row = SLIDE_MODELS.with(|sm| {
            let sm = sm.borrow();
            let m = sm.get(slide)?;
            (0..m.row_count()).filter_map(|r| m.row_data(r)).find(|it| it.id == id as i32)
        });
        match row {
            Some(mut r) => {
                r.img = Image::default();
                r
            }
            None => return,
        }
    };
    f(&mut li);
    LIVE_SLIDE.with(|s| s.set(slide));
    g.set_live_it(li);
    g.set_live_id(id as i32);
}

/// ghi hình học sống vào row model (1 lần khi nhả chuột) rồi tắt lớp sống
fn live_commit(app_h: &AppWindow) {
    let g = app_h.global::<App>();
    let id = g.get_live_id();
    if id < 0 {
        return;
    }
    let li = g.get_live_it();
    update_item_row(LIVE_SLIDE.with(|s| s.get()), id as u64, |it| {
        it.x = li.x;
        it.y = li.y;
        it.w = li.w;
        it.aspect = li.aspect;
        it.cl = li.cl;
        it.cr = li.cr;
        it.ct = li.ct;
        it.cb = li.cb;
    });
    g.set_live_id(-1);
}

fn nav_cur() -> usize {
    // đọc Nav.cur qua AppWindow toàn cục không được — callbacks đã có app_h;
    // helper này dùng biến thread-local CUR_SLIDE được cập nhật trong nav-applied
    CUR_SLIDE.with(|c| c.get())
}

/// M8: đảm bảo bitmap cube cho slide `idx` còn mới (HIST.changes khớp); thiếu/stale
/// thì spawn luồng nền compose (960×h theo aspect) rồi ghi CUBE_CACHE. Token theo
/// idx: kết quả của request cũ hơn không ghi đè request mới (flip liên tiếp).
fn cube_request_cache(app_h: &AppWindow, idx: usize) {
    let Some(src) = SOURCE_PDF.with(|s| s.borrow().clone()) else { return };
    let changes = HIST.with(|h| h.borrow().changes);
    let fresh = CUBE_CACHE.with(|c| {
        c.borrow().get(&idx).map(|(ch, _)| *ch == changes).unwrap_or(false)
    });
    if fresh {
        return;
    }
    let g = app_h.global::<App>();
    let project = PROJECT.with(|p| p.borrow().as_ref().unwrap().borrow().clone());
    let aspects: Vec<f32> = {
        let m = g.get_page_aspects();
        (0..m.row_count()).filter_map(|i| m.row_data(i)).collect()
    };
    let aspect = g.get_res_w() as f32 / g.get_res_h() as f32;
    let w = CUBE_W;
    let h = ((CUBE_W as f32 / aspect).round() as u32).max(2);
    let gen = CUBE_GEN.with(|c| {
        let v = c.get() + 1;
        c.set(v);
        v
    });
    std::thread::Builder::new()
        .name("cube-cache".into())
        .spawn(move || {
            let r = tr_export::load_fonts(BVP_REG, BVP_BOLD).and_then(|f| {
                tr_export::compose_slides(&src, &project, &[idx], w, h, &aspects, &f)
            });
            let data: Option<(u32, u32, Vec<u8>)> = r
                .ok()
                .and_then(|mut v| v.pop())
                .map(|s| (s.w, s.h, s.rgba));
            let _ = slint::invoke_from_event_loop(move || {
                if CUBE_GEN.get() != gen {
                    return; // đã có request mới hơn — bỏ kết quả cũ
                }
                if let Some((_w, _h, rgba)) = data {
                    CUBE_CACHE.with(|c| {
                        c.borrow_mut().insert(idx, (changes, rgba));
                    });
                }
            });
        })
        .ok();
}

/// item -> PageItem cho model
fn to_page_item(it: &PlacedPage, img: Image) -> PageItem {
    PageItem {
        id: it.id as i32,
        page: it.page as i32,
        x: it.x,
        y: it.y,
        w: it.w,
        aspect: it.aspect,
        img,
        tag: 1,
        cl: it.crop.left,
        cr: it.crop.right,
        ct: it.crop.top,
        cb: it.crop.bottom,
        z: it.z as i32,
    }
}

/// Present: slide kế (cur+1) → App.warm-items (vẽ ẩn, upload GPU sớm) + dựng sẵn ảnh item chưa có.
fn set_warm_next(app_h: &AppWindow, cur: usize) {
    let g = app_h.global::<App>();
    let next = if g.get_present() { SLIDE_MODELS.with(|sm| sm.borrow().get(cur + 1).cloned()) } else { None };
    let Some(m) = next else {
        g.set_warm_items(ModelRc::new(VecModel::<PageItem>::default()));
        return;
    };
    let basis = render_basis(app_h);
    for row in 0..m.row_count() {
        let Some(it) = m.row_data(row) else { continue };
        if it.tag == 0 {
            let vw = f32::max(0.05, 1.0 - it.cl - it.cr);
            let page_aspect = g.get_page_aspects().row_data(it.page as usize).unwrap_or(1.414);
            let w_px = ((it.w / 100.0 * basis / vw) as u32).clamp(64, 4096);
            let h_px = (w_px as f32 / page_aspect) as u32 + 4;
            RENDERER.with(|r| {
                if let Some(r) = r.borrow().as_ref() { r.request(it.page as u32, w_px, h_px, token_item(cur + 1, it.id as u64)); }
            });
        }
    }
    g.set_warm_items(ModelRc::from(m));
}

fn token_item(slide: usize, id: u64) -> u64 {
    ((slide as u64) << 32) | (id & 0xFFFF_FFFF)
}

/// M4: true nếu vị trí chuột đổi so với lần poll trước (lưu vào `last`).
#[cfg(windows)]
fn cfg_windows_cursor_moved(last: &Cell<(i32, i32)>) -> bool {
    #[repr(C)]
    struct POINT { x: i32, y: i32 }
    #[link(name = "user32")]
    extern "system" { fn GetCursorPos(lp: *mut POINT) -> i32; }
    let mut pt = POINT { x: 0, y: 0 };
    // GetCursorPos hiếm khi fail (rất kỳ); fail coi như không di chuyển
    let ok = unsafe { GetCursorPos(&mut pt) };
    if ok == 0 {
        return false;
    }
    let cur = (pt.x, pt.y);
    let moved = cur != last.get();
    last.set(cur);
    moved
}

#[cfg(not(windows))]
fn cfg_windows_cursor_moved(_last: &Cell<(i32, i32)>) -> bool {
    false // nền khác: chrome Present luôn hiện (M6)
}

/// UX A8: (working set, private) MB của tiến trình — chỉ để log `--fps` ([mem@…])
#[cfg(windows)]
fn mem_mb() -> Option<(u64, u64)> {
    #[repr(C)]
    #[derive(Default)]
    struct Pmc {
        cb: u32,
        page_fault_count: u32,
        peak_ws: usize,
        ws: usize,
        qpp: usize,
        qp: usize,
        qnpp: usize,
        qnp: usize,
        pagefile: usize,
        peak_pagefile: usize,
        private: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(h: isize, p: *mut Pmc, cb: u32) -> i32;
    }
    let mut p = Pmc { cb: std::mem::size_of::<Pmc>() as u32, ..Default::default() };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut p, p.cb) };
    (ok != 0).then(|| ((p.ws >> 20) as u64, (p.private >> 20) as u64))
}
#[cfg(not(windows))]
fn mem_mb() -> Option<(u64, u64)> {
    let s = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb = |k: &str| -> Option<u64> {
        s.lines().find(|l| l.starts_with(k))?.split_whitespace().nth(1)?.parse().ok()
    };
    Some((kb("VmRSS:")? >> 10, kb("RssAnon:")? >> 10))
}

/// Vị trí con trỏ LÚC SINH thông điệp đang xử lý (GetMessagePos — đúng toạ độ của
/// WM_LBUTTONDOWN/UP mà winit bỏ đi), toạ độ màn hình px vật lý — chỉ Windows.
#[cfg(windows)]
fn real_cursor_screen() -> Option<(f64, f64)> {
    #[link(name = "user32")]
    extern "system" { fn GetMessagePos() -> u32; }
    let p = unsafe { GetMessagePos() };
    Some(((p & 0xFFFF) as u16 as i16 as f64, (p >> 16) as u16 as i16 as f64))
}
#[cfg(not(windows))]
fn real_cursor_screen() -> Option<(f64, f64)> {
    None
}

/// UX A6 (kéo Bút trên slide KHÔNG ra nét trên Windows): winit gửi MouseInput KHÔNG kèm toạ
/// độ; Slint lấy vị trí của CursorMoved gần nhất. Khi con trỏ nhảy tới chỗ mới rồi bấm ngay
/// (bút cảm ứng / màn chạm / RDP / con trỏ đặt bằng phần mềm — bộ đo dùng SetCursorPos rồi
/// mouse_event không nghỉ), WM_LBUTTONDOWN tới TRƯỚC WM_MOUSEMOVE ⇒ Slint hiểu cú bấm nằm ở
/// chỗ CŨ (nút Bút ở cột trái) — nút đó giữ chuột suốt cú kéo, vùng vẽ không nhận gì.
/// Bộ lọc: khi bấm/nhả mà vị trí thật lệch vị trí Slint đang biết > 1 px ⇒ tự phát
/// PointerMoved + PointerPressed/Released ở vị trí THẬT (đúng thứ tự), bỏ sự kiện gốc.
/// Bình thường (đã có CursorMoved đúng chỗ) thì không can thiệp.
/// Phủ một lớp gần như trong suốt toàn cửa sổ ~60 ms (rồi gỡ) để Slint coi MỌI điểm ảnh là dirty và blit lại hết.
fn nudge_repaint(weak: &slint::Weak<AppWindow>) {
    let w1 = weak.clone();
    slint::Timer::single_shot(std::time::Duration::from_millis(30), move || {
        let Some(a) = w1.upgrade() else { return };
        a.global::<App>().set_repaint_nudge(true);
        slint::Timer::single_shot(std::time::Duration::from_millis(60), move || {
            if let Some(a) = w1.upgrade() {
                a.global::<App>().set_repaint_nudge(false);
            }
        });
    });
}

fn install_press_position_fix(app: &AppWindow) {
    use slint::winit_030::{winit, EventResult, WinitWindowAccessor};
    use winit::event::{ElementState, MouseButton, WindowEvent as WE};
    // TR_INPUT_FIX_TEST=1: kiểm đường phát lại trên Linux (coi vị trí CursorMoved là "thật",
    // luôn can thiệp) — chỉ để hồi quy logic, không dùng khi chạy thật
    let test = std::env::var("TR_INPUT_FIX_TEST").map(|v| v == "1").unwrap_or(false);
    let last = Rc::new(Cell::new((f64::NAN, f64::NAN))); // CursorMoved gần nhất (px vật lý, client)
    let weak_nudge = app.as_weak();
    let weak_drop = app.as_weak();
    let last_drop = Cell::new(None::<std::time::Instant>);
    let was_zero = Cell::new(false);
    let was_occluded = Cell::new(false);
    // X11 (openbox/GNOME): thu nhỏ rồi khôi phục KHÔNG gửi Resized(0)/Occluded — chỉ mất rồi lấy lại tiêu điểm
    #[cfg(not(windows))]
    let was_unfocused = Cell::new(false);
    app.window().on_winit_window_event(move |w, ev| {
        // chẩn đoán Present (Opus đợt 8): 1,5 s sau khi bật/tắt Present ghi từng sự kiện winit
        // (RedrawRequested → sự kiện kế = thời gian vẽ+present) để biết UI đứng ở đâu.
        if let Some(pt) = PRES_DIAG.with(|d| d.get()) {
            let ms = pt.elapsed().as_secs_f64() * 1000.0;
            if ms < 1500.0 {
                let mut s = format!("{ev:?}");
                s.truncate(48);
                eprintln!("[ev] +{ms:.1}ms {s}");
            } else {
                PRES_DIAG.with(|d| d.set(None));
            }
        }
        if PRES_TRACE.with(|t| t.borrow().is_some()) {
            let mut s = format!("{ev:?}");
            s.truncate(22);
            pres_trace(&s);
        }
        // UX A4: mốc thao tác cho probe --fps (chỉ ép vẽ liên tục khi đang thao tác)
        match ev {
            WE::CursorMoved { .. } | WE::MouseWheel { .. } | WE::KeyboardInput { .. } => {
                LAST_INPUT.with(|l| l.set(std::time::Instant::now()));
            }
            WE::MouseInput { state, .. } => {
                LAST_INPUT.with(|l| l.set(std::time::Instant::now()));
                BTN_HELD.with(|b| b.set(*state == ElementState::Pressed));
            }
            WE::Focused(false) => BTN_HELD.with(|b| b.set(false)),
            _ => {}
        }
        match ev {
        // L4-06: thu nhỏ rồi khôi phục ⇒ vùng client trống/thủng (softbuffer chỉ blit vùng "dirty"
        // mà Slint cho là rỗng) ⇒ ép vẽ lại TOÀN cửa sổ một nhịp
        WE::Resized(sz) => {
            if sz.width == 0 || sz.height == 0 {
                was_zero.set(true);
            } else if was_zero.replace(false) {
                nudge_repaint(&weak_nudge);
            }
            EventResult::Propagate
        }
        WE::Occluded(occ) => {
            if *occ {
                was_occluded.set(true);
            } else if was_occluded.replace(false) {
                nudge_repaint(&weak_nudge); // chỉ khi THỰC SỰ vừa bị che/thu nhỏ — không nháy lúc khởi động
            }
            EventResult::Propagate
        }
        #[cfg(not(windows))]
        WE::Focused(f) => {
            if !*f {
                was_unfocused.set(true);
            } else if was_unfocused.replace(false) {
                nudge_repaint(&weak_nudge);
            }
            EventResult::Propagate
        }
        // Kéo tệp từ Explorer/Files vào cửa sổ = Tệp>Mở (winit gửi mỗi tệp một sự kiện ⇒ nhận tệp đầu, bỏ phần còn lại trong 1 s)
        WE::DroppedFile(path) => {
            let fresh = last_drop.get().map_or(true, |t| t.elapsed().as_millis() > 1000);
            if let (true, Some(a)) = (fresh, weak_drop.upgrade()) {
                last_drop.set(Some(std::time::Instant::now()));
                let g = a.global::<App>();
                let ok = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf") || e.eq_ignore_ascii_case("pdfsl"));
                if !ok {
                    g.set_status_msg(tr("Chỉ mở được tệp .pdf hoặc .pdfsl").into());
                } else if !g.get_present() && g.get_confirm_kind().is_empty() && !g.get_about_open() {
                    STARTUP_PROJECT.with(|s| *s.borrow_mut() = Some(path.clone()));
                    g.invoke_file_open();
                }
            }
            EventResult::Propagate
        }
        WE::CursorMoved { position, .. } => {
            last.set((position.x, position.y));
            EventResult::Propagate
        }
        WE::CursorLeft { .. } => {
            last.set((f64::NAN, f64::NAN));
            EventResult::Propagate
        }
        // Chuột phải/giữa: app không có chức năng nào cho chúng, nhưng handler Slint (thumbnail, bản vẽ, công cụ) không lọc nút ⇒ trước đây phải = trái (đặt trang, bắt đầu nét)
        WE::MouseInput { button, .. } if !matches!(button, MouseButton::Left) => EventResult::PreventDefault,
        WE::MouseInput { state, button, .. } => {
            let real = if test {
                Some(last.get())
            } else {
                let Some((sx, sy)) = real_cursor_screen() else { return EventResult::Propagate };
                let Some(o) = w.with_winit_window(|ww| ww.inner_position().ok()).flatten() else {
                    return EventResult::Propagate;
                };
                Some((sx - o.x as f64, sy - o.y as f64))
            };
            let Some((cx, cy)) = real else { return EventResult::Propagate };
            let (lx, ly) = last.get();
            let lech = !(lx.is_finite() && (cx - lx).abs() <= 1.0 && (cy - ly).abs() <= 1.0);
            if !(lech || test) || !cx.is_finite() {
                return EventResult::Propagate;
            }
            let sz = w.size();
            if cx < 0.0 || cy < 0.0 || cx >= sz.width as f64 || cy >= sz.height as f64 {
                return EventResult::Propagate; // ngoài vùng client: để Slint tự xử
            }
            let btn = match button {
                MouseButton::Left => slint::platform::PointerEventButton::Left,
                MouseButton::Right => slint::platform::PointerEventButton::Right,
                MouseButton::Middle => slint::platform::PointerEventButton::Middle,
                _ => return EventResult::Propagate,
            };
            let sf = w.scale_factor() as f64;
            let position = slint::LogicalPosition::new((cx / sf) as f32, (cy / sf) as f32);
            if lech {
                eprintln!(
                    "[input] {} bù vị trí: Slint ({lx:.0},{ly:.0}) → thật ({cx:.0},{cy:.0})",
                    if *state == ElementState::Pressed { "press" } else { "release" }
                );
            }
            // không cập nhật `last`: vị trí nội bộ của Slint chỉ đổi theo CursorMoved ⇒ lần
            // nhả sau đó (nếu vẫn chưa có CursorMoved) cũng được bù
            w.dispatch_event(slint::platform::WindowEvent::PointerMoved { position });
            w.dispatch_event(match state {
                ElementState::Pressed => slint::platform::WindowEvent::PointerPressed { position, button: btn },
                ElementState::Released => slint::platform::WindowEvent::PointerReleased { position, button: btn },
            });
            EventResult::PreventDefault
        }
        _ => EventResult::Propagate,
        }
    });
}

thread_local! {
    /// UX A4: lúc có sự kiện chuột/phím gần nhất + đang giữ chuột (probe --fps)
    static LAST_INPUT: Cell<std::time::Instant> = Cell::new(std::time::Instant::now());
    static BTN_HELD: Cell<bool> = const { Cell::new(false) };
    /// chẩn đoán Present: lúc bật/tắt Present gần nhất (log [ev] 1,5 s)
    static PRES_DIAG: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
    /// chẩn đoán Present (Opus đợt 25): mốc sự kiện winit 400 ms sau khi bật/tắt Present, GHI ĐỆM
    /// (không eprintln từng sự kiện — log từng dòng làm chậm UI ở máy đo), in một lần khi hết hạn.
    static PRES_TRACE: RefCell<Option<(std::time::Instant, Vec<(f32, String)>)>> = const { RefCell::new(None) };
}
/// ghi một mốc vào PRES_TRACE (nếu đang mở); hết 400 ms ⇒ in gộp một dòng [ptrace] rồi tắt
fn pres_trace(tag: &str) {
    PRES_TRACE.with(|t| {
        let mut t = t.borrow_mut();
        let Some((t0, v)) = t.as_mut() else { return };
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if ms < 400.0 && v.len() < 200 {
            v.push((ms, tag.to_string()));
        } else {
            let s: Vec<String> = v.iter().map(|(m, s)| format!("{m:.1}:{s}")).collect();
            eprintln!("[ptrace] {}", s.join(" | "));
            *t = None;
        }
    });
}
fn token_thumb(page: u32) -> u64 {
    (THUMB_SLIDE_TAG << 32) | page as u64
}

fn default_pdf() -> Option<std::path::PathBuf> {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../assets/sample/Townhouse_design_set.pdf");
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

/// Opus UX: in "[ui-slow] t=… dur=… <nhãn>" khi khối xử lý trên luồng UI vượt 8 ms (drop guard).
struct UiSlowLog(std::time::Instant, std::time::Instant, String);
impl Drop for UiSlowLog {
    fn drop(&mut self) {
        let d = self.0.elapsed().as_micros();
        if d > 8_000 {
            eprintln!("[ui-slow] t={}ms dur={:.1}ms {}", self.1.elapsed().as_millis(), d as f64 / 1000.0, self.2);
        }
    }
}
/// Ô trống đầu tiên (đọc từ trái-trên) cho một trang rộng `w`, cao `h` (đều % slide) không chạm trang đã đặt;
/// lề 4 %, khe 1,5 %. None ⇒ slide đã kín, caller rơi về xếp bậc thang.
fn free_slot(placed: &[(f32, f32, f32, f32)], w: f32, h: f32) -> Option<(f32, f32)> {
    let (m, gap) = (4.0f32, 1.5f32);
    let mut y = 6.0f32;
    while y + h <= 100.0 - m + 0.01 {
        let mut x = m;
        while x + w <= 100.0 - m + 0.01 {
            let hit = placed.iter().any(|&(px, py, pw, ph)| {
                x < px + pw + gap && px < x + w + gap && y < py + ph + gap && py < y + h + gap
            });
            if !hit { return Some((x, y)); }
            x += 2.0;
        }
        y += 2.0;
    }
    None
}

/// Lưới đều cho `aspects.len()` trang (khi slide kín): mỗi trang vừa ô, canh giữa ô, lề 4 %, khe 1,5 %.
/// Trả (x, y, w) theo %; không chồng, không tràn khung.
fn grid_layout(aspects: &[f32], rw: f32, rh: f32) -> Vec<(f32, f32, f32)> {
    let n = aspects.len().max(1);
    let cols = (n as f32).sqrt().ceil() as usize;
    let rows = n.div_ceil(cols);
    let (m, gap, top) = (4.0f32, 1.5f32, 6.0f32);
    let cw = (100.0 - 2.0 * m - gap * (cols - 1) as f32) / cols as f32;
    let ch = (100.0 - top - m - gap * (rows - 1) as f32) / rows as f32;
    aspects.iter().enumerate().map(|(i, &a)| {
        let a = a.max(0.05);
        let w = cw.min(ch * a * rh / rw);
        let h = w * rw / rh / a;
        let (c, r) = ((i % cols) as f32, (i / cols) as f32);
        (m + c * (cw + gap) + (cw - w) / 2.0, top + r * (ch + gap) + (ch - h) / 2.0, w)
    }).collect()
}

#[cfg(test)]
mod free_slot_tests {
    use super::{free_slot, grid_layout};
    #[test]
    fn grid_never_overlaps_or_overflows() {
        for n in 2..=9 {
            let asp = vec![1.414f32; n];
            let l = grid_layout(&asp, 1920.0, 1080.0);
            let r: Vec<_> = l.iter().map(|&(x, y, w)| (x, y, w, w * 1920.0 / 1080.0 / 1.414)).collect();
            for (i, a) in r.iter().enumerate() {
                assert!(a.0 >= 3.99 && a.1 >= 5.99 && a.0 + a.2 <= 96.01 && a.1 + a.3 <= 96.01, "{n}: {a:?}");
                for b in &r[i + 1..] {
                    assert!(a.0 + a.2 <= b.0 + 0.01 || b.0 + b.2 <= a.0 + 0.01 || a.1 + a.3 <= b.1 + 0.01 || b.1 + b.3 <= a.1 + 0.01, "{n}: {a:?} {b:?}");
                }
            }
        }
    }
    #[test]
    fn second_page_goes_beside_the_first_without_overlap() {
        let first = (4.0, 6.0, 46.0, 40.0);
        let (x, y) = free_slot(&[first], 46.0, 40.0).unwrap();
        assert!(x >= 4.0 + 46.0 + 1.5 - 0.01 || y >= 6.0 + 40.0 + 1.5 - 0.01, "({x},{y})");
        assert!(x + 46.0 <= 96.01 && y + 40.0 <= 96.01);
        assert!(free_slot(&[(0.0, 0.0, 100.0, 100.0)], 46.0, 40.0).is_none());
    }
}

fn scopeguard_log(t: std::time::Instant, t0: std::time::Instant, label: String) -> UiSlowLog {
    UiSlowLog(t, t0, label)
}

thread_local! {
    /// khổ các trang đang mở: đổi ngôn ngữ thì dựng lại chuỗi khổ ("nhiều khổ" / "multiple sizes")
    static LAST_SIZES: RefCell<Vec<(f32, f32)>> = const { RefCell::new(Vec::new()) };
}

fn set_sheet(g: &App, sizes: &[(f32, f32)]) {
    LAST_SIZES.with(|l| *l.borrow_mut() = sizes.to_vec());
    g.set_sheet_info(sheet_info_from_sizes(sizes).into());
}

/// L33-1: chuỗi khổ giấy thật từ sizes[0] (pt → mm) — "A1 · 841 × 594 mm";
/// nhiều khổ khác nhau trong tài liệu ⇒ "nhiều khổ"; không nhận dạng được tên
/// thì chỉ in kích thước. Thay chuỗi cứng "A1 · 841 × 594 mm" ở topbar.
fn sheet_info_from_sizes(sizes: &[(f32, f32)]) -> String {
    if sizes.is_empty() {
        return String::new();
    }
    const NAMED: &[(&str, f32, f32)] = &[
        ("A0", 841.0, 1189.0),
        ("A1", 594.0, 841.0),
        ("A2", 420.0, 594.0),
        ("A3", 297.0, 420.0),
        ("A4", 210.0, 297.0),
        ("Letter", 216.0, 279.0),
    ];
    let mm = |pt: f32| pt * 25.4 / 72.0;
    let name_of = |wm: f32, hm: f32| -> Option<&'static str> {
        for (n, a, b) in NAMED {
            let (lo, hi) = (*a, *b);
            let (pw, ph) = (wm.min(hm), wm.max(hm));
            if (pw - lo).abs() <= 3.0 && (ph - hi).abs() <= 3.0 {
                return Some(n);
            }
        }
        None
    };
    let (w0, h0) = sizes[0];
    let (wm0, hm0) = (mm(w0), mm(h0));
    let head = match name_of(wm0, hm0) {
        Some(n) => format!("{n} · "),
        None => String::new(),
    };
    // các trang khác khác khổ (sai lệch > 3mm) ⇒ "nhiều khổ"
    let mixed = sizes
        .iter()
        .any(|&(w, h)| (mm(w) - wm0).abs() > 3.0 || (mm(h) - hm0).abs() > 3.0);
    if mixed {
        format!("{}{}", head, tr("nhiều khổ"))
    } else {
        format!("{}{:.0} × {:.0} mm", head, wm0, hm0)
    }
}

/// chữ ký nội dung tệp cho cache thumbnail (xuất qua đường tệp).
fn tr_export_sig(p: &std::path::Path) -> u64 {
    tr_render::file_sig(p)
}

fn short_name(p: &str) -> String {
    let name = std::path::Path::new(p)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| p.to_string());
    // L23-2: ẩn PID trong tên tệp tạm merge (bo_A1_merged-<pid>.pdf -> bo_A1_merged.pdf)
    if let Some((stem, ext)) = name.rsplit_once('.') {
        if let Some((base, pid)) = stem.rsplit_once('-') {
            if !pid.is_empty() && pid.chars().all(|c| c.is_ascii_digit()) {
                return format!("{base}.{ext}");
            }
        }
    }
    name
}

// ---- GIỐNG MẪU: nền tone kiểu Kodi (mockup.dc.html 419-426) —
// radial nền tối + 2 quầng màu theo trang đang hover/trang cuối slide.
// Sinh 1 lần mỗi tông (cache), co giãn mượt toàn cửa sổ; đổi tông = đổi ảnh có sẵn,
// không tốn tính toán mỗi khung hình.
const TONES: [(u8, u8, u8); 8] = [
    (0x7A, 0x4B, 0xFF),
    (0xFF, 0x7A, 0x1A),
    (0x1F, 0xA6, 0x7A),
    (0x2D, 0x7F, 0xF9),
    (0xE5, 0x48, 0x4D),
    (0xC8, 0xA2, 0x1A),
    (0xE0, 0x45, 0x7B),
    (0x3B, 0xB4, 0xC8),
];
const BG_W: u32 = 288; // 1440/5 — gradient mượt khi phóng bilinear
const BG_H: u32 = 164;

thread_local! {
    static BG_CACHE: RefCell<HashMap<u8, Image>> = RefCell::new(HashMap::new());
}

fn smooth(a: f32) -> f32 {
    a * a * (3.0 - 2.0 * a)
}

fn make_bg(tone: (u8, u8, u8)) -> Image {
    let mut buf = SharedPixelBuffer::<slint::Rgba8Pixel>::new(BG_W, BG_H);
    {
        let bytes = buf.make_mut_bytes();
        for yy in 0..BG_H {
            let y = (yy as f32 + 0.5) / BG_H as f32;
            for xx in 0..BG_W {
                let x = (xx as f32 + 0.5) / BG_W as f32;
                // radial-gradient nền tối từ tâm ra biên
                let tb = ((x - 0.5) / 1.2).hypot((y - 0.4) / 0.9) / 0.7;
                let kb = tb.min(1.0);
                let lerp = |a: u8, b: u8| a as f32 + (b as f32 - a as f32) * kb;
                let (mut r, mut g, mut b) =
                    (lerp(0x1A, 0x0B), lerp(0x1D, 0x0C), lerp(0x22, 0x0E));
                // 2 quầng tone: alpha 0x55 tại (30%,35%) và 0x33 tại (75%,70%), tan ở 70% bán kính
                for (cx, cy, rx, ry, amax) in [
                    (0.30f32, 0.35f32, 0.45f32, 0.55f32, 0x55u8),
                    (0.75, 0.70, 0.40, 0.50, 0x33),
                ] {
                    let t = ((x - cx) / rx).hypot((y - cy) / ry) / 0.7;
                    if t < 1.0 {
                        let a = smooth(1.0 - t) * amax as f32 / 255.0;
                        r = r * (1.0 - a) + tone.0 as f32 * a;
                        g = g * (1.0 - a) + tone.1 as f32 * a;
                        b = b * (1.0 - a) + tone.2 as f32 * a;
                    }
                }
                let i = ((yy * BG_W + xx) * 4) as usize;
                bytes[i] = r as u8;
                bytes[i + 1] = g as u8;
                bytes[i + 2] = b as u8;
                bytes[i + 3] = 255;
            }
        }
    }
    Image::from_rgba8(buf)
}

/// focusPage = trang đang hover (nếu có) hoặc trang cuối của slide hiện tại.
fn update_bg(app: &AppWindow, forced: i32) {
    let focus = if forced >= 0 {
        forced
    } else {
        let g = app.global::<App>();
        let m = g.get_cur_items();
        if m.row_count() > 0 {
            m.row_data(m.row_count() - 1).map(|it| it.page).unwrap_or(0)
        } else {
            0
        }
    };
    let tone_idx = (focus.max(0) as usize % TONES.len()) as u8;
    let img = BG_CACHE.with(|c| {
        let mut c = c.borrow_mut();
        c.entry(tone_idx)
            .or_insert_with(|| make_bg(TONES[tone_idx as usize]))
            .clone()
    });
    app.global::<App>().set_bg_img(img);
}

/// Dựng cảnh Slide 1 theo mẫu (chủ yêu cầu: trang trái hiện TRỌN KHUNG + ô tên bản vẽ
/// nên KHÔNG crop — crop 4/22/4/12 của html cắt mất khung/ô tên trên PDF thật):
/// trang 1 (A101) tại (4,8) w=56, trang 3 (A201) tại (63,8) w=33 — trang cuối = 3 -> tông xanh.
#[allow(dead_code)] // bỏ gọi từ vòng nghiệm thu 24/10 — giữ cho tham chiếu mockup
fn build_mock_scene(app_h: &AppWindow) {
    let cur = app_h.global::<Nav>().get_cur() as usize;
    let g = app_h.global::<App>();
    let aspects = g.get_page_aspects();
    let a1 = aspects.row_data(1).unwrap_or(1.414);
    let a3 = aspects.row_data(3).unwrap_or(1.414);
    let mut ids: Vec<u64> = Vec::new();
    PROJECT.with(|p| {
        HIST.with(|h| {
            let mut hist = h.borrow_mut();
            let proj = p.borrow();
            let mut proj = proj.as_ref().unwrap().borrow_mut();
            proj.push_op(&mut hist);
            // Căn 2 bản vẽ phóng to trên slide 1920x1080 (lề ngoài 48px, w = 46.75%, y = 10.0%)
            let id1 = proj.place(cur, 1, 2.5, 10.0, 46.75, a1);
            let id2 = proj.place(cur, 3, 50.75, 10.0, 46.75, a3);
            ids.push(id1);
            ids.push(id2);
        })
    });
    let basis = render_basis(app_h);
    let mut rows: Vec<PageItem> = Vec::new();
    for id in ids {
        let Some(it) = PROJECT.with(|p| {
            p.borrow().as_ref().unwrap().borrow().find(cur, id).cloned()
        }) else { continue };
        let img = g
            .get_thumbs()
            .row_data(it.page as usize)
            .map(|t| t.img)
            .unwrap_or_default();
        rows.push(to_page_item(&it, img));
        request_item_render(app_h, cur, &it, basis);
    }
    SLIDE_MODELS.with(|sm| {
        let sm = sm.borrow();
        sm[cur].set_vec(rows.clone());
        g.set_cur_items(ModelRc::from(sm[cur].clone()));
        TAB_COUNTS.with(|t| {
            t.borrow().as_ref().unwrap().set_row_data(cur, rows.len() as i32)
        });
    });
    update_bg(app_h, -1);
}

/// Duong dan tep cai dat: TR_SETTINGS neu co, nguoc lai %APPDATA%\TorSlides\settings.json,
/// hoac thu muc tam neu khong co APPDATA.
/// Rút gọn đường dẫn cho toast: giữ 1 thư mục cha + tên file (toast không tràn cửa sổ).
fn short_path(p: &std::path::Path) -> String {
    let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let parent = p.parent().and_then(|q| q.file_name()).map(|s| s.to_string_lossy().to_string());
    match parent {
        Some(par) => format!("…/{par}/{name}"),
        None => name,
    }
}

thread_local! {
    static MAIN_WIN: std::cell::RefCell<Option<slint::Weak<AppWindow>>> = const { std::cell::RefCell::new(None) };
}

/// Hộp thoại tệp gắn cửa sổ chính làm chủ: không có chủ thì bấm lại cửa sổ chính làm hộp thoại chìm
/// xuống dưới, UI đứng (luồng UI kẹt trong hộp thoại) mà không còn thấy hộp nào (monkey Windows 30/10).
fn file_dlg() -> rfd::FileDialog {
    let d = rfd::FileDialog::new();
    match MAIN_WIN.with(|w| w.borrow().as_ref().and_then(|w| w.upgrade())) {
        Some(a) => d.set_parent(&a.window().window_handle()),
        None => d,
    }
}

/// Thư mục mở sẵn cho hộp thoại tệp: Tài liệu của người dùng (không phải đường dẫn máy dev).
fn docs_dir() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let home = std::path::PathBuf::from(home);
    let d = home.join("Documents");
    Some(if d.is_dir() { d } else { home })
}

/// Tên gợi ý khi lưu: tên bộ đang mở (bỏ đuôi), không có thì "Bản trình bày".
fn default_stem() -> String {
    let n = SHOWN_NAME.with(|d| d.borrow().clone());
    let stem = std::path::Path::new(&n).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if stem.is_empty() { tr("Bản trình bày") } else { stem }
}

/// Windows: đăng ký .pdfsl cho người dùng hiện tại (HKCU, không cần quyền admin) để bấm đúp mở TorSlides.
#[cfg(windows)]
fn register_pdfsl_assoc() {
    // API registry trực tiếp: 4 lần `reg.exe` (tiến trình con) trùng khung đầu làm stall đầu +30–60 ms (4210, A/B 3×2)
    #[link(name = "advapi32")]
    extern "system" {
        fn RegSetKeyValueW(h: isize, sub: *const u16, name: *const u16, ty: u32, data: *const core::ffi::c_void, cb: u32) -> i32;
    }
    const HKCU: isize = 0x8000_0001u32 as i32 as isize;
    let Ok(exe) = std::env::current_exe() else { return };
    let exe = exe.display().to_string();
    let w = |s: &str| -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() };
    let k = "Software\\Classes";
    let rows: [(String, String); 4] = [
        (format!("{k}\\.pdfsl"), "TorSlides.Project".into()),
        (format!("{k}\\TorSlides.Project"), tr("Dự án TorSlides")),
        (format!("{k}\\TorSlides.Project\\DefaultIcon"), format!("{exe},0")),
        (format!("{k}\\TorSlides.Project\\shell\\open\\command"), format!("\"{exe}\" \"%1\"")),
    ];
    for (key, val) in rows {
        let (key, val) = (w(&key), w(&val));
        // giá trị mặc định (tên NULL), REG_SZ, cb tính cả NUL cuối
        let r = unsafe { RegSetKeyValueW(HKCU, key.as_ptr(), std::ptr::null(), 1, val.as_ptr().cast(), (val.len() * 2) as u32) };
        if r != 0 {
            eprintln!("[win] đăng ký .pdfsl lỗi {r}");
        }
    }
}

fn settings_path() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("TR_SETTINGS") {
        return std::path::PathBuf::from(p);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        return std::path::Path::new(&appdata).join("TorSlides").join("settings.json");
    }
    std::env::temp_dir().join("TorSlides_settings.json")
}

/// Đọc một khoá chuỗi trong tệp cài đặt ({"mode":"dark","lang":"en"}; chuỗi tay, không thêm crate).
fn setting_get(key: &str) -> Option<String> {
    let s = std::fs::read_to_string(settings_path()).ok()?;
    let pat = format!("\"{key}\":\"");
    let rest = &s[s.find(&pat)? + pat.len()..];
    Some(rest[..rest.find('"')?].to_string())
}

/// Ghi một khoá, giữ nguyên khoá kia (tạo thư mục nếu thiếu).
fn setting_set(key: &str, val: &str) {
    let (mut mode, mut lang) = (setting_get("mode"), setting_get("lang"));
    match key {
        "mode" => mode = Some(val.to_string()),
        _ => lang = Some(val.to_string()),
    }
    let p = settings_path();
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let kv: Vec<String> = [("mode", mode), ("lang", lang)].into_iter().filter_map(|(k, v)| v.map(|v| format!("\"{k}\":\"{v}\""))).collect();
    let _ = std::fs::write(&p, format!("{{{}}}\n", kv.join(",")));
}

/// Doc che do tu tep cai dat. Mac dinh 0 (light) neu thieu/loi.
fn load_mode() -> i32 {
    match setting_get("mode").as_deref() {
        Some("dark") => 1,
        Some("hc") => 2,
        _ => 0,
    }
}

/// Ghi che mode vao tep cai dat.
fn save_mode(m: i32) {
    setting_set("mode", match m { 1 => "dark", 2 => "hc", _ => "light" });
}

/// Áp ngôn ngữ cho cả Slint (bảng bundled) và mã Rust; chuỗi Rust đang hiển thị lâu dài được dựng lại.
fn apply_lang(app: &AppWindow, en: bool) {
    i18n::set_en(en);
    let _ = slint::select_bundled_translation(if en { "en" } else { "" });
    let g = app.global::<App>();
    g.set_lang(if en { 1 } else { 0 });
    let sizes = LAST_SIZES.with(|l| l.borrow().clone());
    if !sizes.is_empty() {
        g.set_sheet_info(sheet_info_from_sizes(&sizes).into());
    }
}

/// Chuyen slint::Color sang chuoi "#rrggbb" (thuong).
fn color_hex(c: slint::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

/// Ghi file JSON --ui-dump roi thoat tien trinh.
fn write_ui_dump(path: &std::path::Path, app: &AppWindow) {
    use std::fmt::Write as _;
    let theme = app.global::<Theme>();
    let mode_str = match theme.get_mode() { 1 => "dark", 2 => "hc", _ => "light" };
    let mut s = String::new();
    let _ = writeln!(s, "{{");
    let _ = writeln!(s, "  \"app\": \"TorSlides\",");
    let _ = writeln!(s, "  \"mode\": \"{}\",", mode_str);
    let _ = writeln!(s, "  \"settings_path\": \"{}\",", settings_path().display());
    let _ = writeln!(s, "  \"font_disp\": \"{}\",", theme.get_font_disp());
    let _ = writeln!(s, "  \"font_body\": \"{}\",", theme.get_font_body());
    let _ = writeln!(s, "  \"font_mono\": \"{}\",", theme.get_font_mono());
    let _ = writeln!(s, "  \"font_files\": [");
    let _ = writeln!(s, "    \"assets/brand/fonts/Baloo2-Medium.ttf\",");
    let _ = writeln!(s, "    \"assets/brand/fonts/Baloo2-Bold.ttf\",");
    let _ = writeln!(s, "    \"assets/fonts/BeVietnamPro-Regular.ttf\",");
    let _ = writeln!(s, "    \"assets/fonts/BeVietnamPro-Medium.ttf\",");
    let _ = writeln!(s, "    \"assets/fonts/BeVietnamPro-SemiBold.ttf\",");
    let _ = writeln!(s, "    \"assets/fonts/BeVietnamPro-Bold.ttf\"");
    let _ = writeln!(s, "  ],");
    let _ = writeln!(s, "  \"tokens\": {{");
    let _ = writeln!(s, "    \"bg\": \"{}\",", color_hex(theme.get_bg()));
    let _ = writeln!(s, "    \"panel\": \"{}\",", color_hex(theme.get_panel()));
    let _ = writeln!(s, "    \"fg\": \"{}\",", color_hex(theme.get_fg()));
    let _ = writeln!(s, "    \"muted\": \"{}\",", color_hex(theme.get_muted()));
    let _ = writeln!(s, "    \"line\": \"{}\",", color_hex(theme.get_line()));
    let _ = writeln!(s, "    \"canvas\": \"{}\",", color_hex(theme.get_canvas()));
    let _ = writeln!(s, "    \"hover\": \"{}\",", color_hex(theme.get_hover()));
    let _ = writeln!(s, "    \"c\": \"{}\",", color_hex(theme.get_c()));
    let _ = writeln!(s, "    \"c_btn\": \"{}\",", color_hex(theme.get_c_btn()));
    let _ = writeln!(s, "    \"c_on\": \"{}\",", color_hex(theme.get_c_on()));
    let _ = writeln!(s, "    \"c_txt\": \"{}\",", color_hex(theme.get_c_txt()));
    let _ = writeln!(s, "    \"c_tint\": \"{}\",", color_hex(theme.get_c_tint()));
    let _ = writeln!(s, "    \"c_ring\": \"{}\"", color_hex(theme.get_c_ring()));
    let _ = writeln!(s, "  }},");
    let _ = writeln!(s, "  \"radius\": {{ \"r\": 20, \"r_sm\": 14, \"r_pill\": 999 }},");
    let _ = writeln!(s, "  \"toolbar\": [");
    for (i, (label, icon)) in TOOLBAR_ICONS.iter().enumerate() {
        let comma = if i + 1 < TOOLBAR_ICONS.len() { "," } else { "" };
        let _ = writeln!(
            s,
            "    {{\"label\":\"{}\",\"icon\":\"{}\",\"text_only\":false}}{}",
            label, icon, comma
        );
    }
    let _ = writeln!(s, "  ]");
    let _ = writeln!(s, "}}");
    let _ = std::fs::write(path, s);
}

thread_local! {
    /// L23-5/hạn chót Windows: lỗi gộp thư mục PDF ở launch — toast trễ tới khi
    /// cửa sổ hiện (set_status_msg trước run_event_loop bị bỏ qua màn hình đầu).
    static MERGE_ERR: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// L21-1/WINDOWS: hàng đợi autoexport đọc từ tệp autoexport.txt (cùng thư mục exe
    /// hoặc gốc repo) — mục "<act>[=<đường dẫn xuất>]" mỗi dòng. Dùng để kiểm các
    /// đường xuất chỉ-Windows (MP4 Media Foundation) qua win_kiem.sh không cần bấm UI.
    static AUTOEXPORT: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// L21-1/WINDOWS: đường tệp ghi mẫu fps (autoexport.txt dòng "fps=<đường>") —
/// probe fps bật kèm theo; mỗi giây 1 mẫu. Windows GPU dùng cho mục 3b.
static FPS_LOG: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// L33-1: nhãn THẬT theo tên tệp khi nguồn là THƯ MỤC được gộp — (tên tệp, số trang),
/// theo thứ tự gộp. None khi nguồn là 1 PDF đơn / rt-*.pdf của .pdfsl (nhãn P01 trung
/// tính). STATIC Mutex (không thread_local): Opened handler chạy trên worker thread
/// của renderer, cần thấy được từ cả hai thread.
static MERGE_META: std::sync::Mutex<Option<Vec<(String, u32)>>> = std::sync::Mutex::new(None);

/// PDF đặt mật khẩu: từ điển /Encrypt nằm ở trailer (cuối tệp) hoặc đầu tệp nếu tuyến tính hoá.
fn pdf_is_encrypted(p: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut buf = vec![0u8; 16384];
    let mut hit = |off: u64| -> bool {
        let n = if f.seek(SeekFrom::Start(off)).is_ok() { f.read(&mut buf).unwrap_or(0) } else { 0 };
        buf[..n].windows(8).any(|w| w == b"/Encrypt")
    };
    hit(0) || hit(len.saturating_sub(16384))
}

fn merge_meta_set(v: Option<Vec<(String, u32)>>) {
    if let Ok(mut g) = MERGE_META.lock() {
        *g = v;
    }
}

fn merge_meta_get() -> Option<Vec<(String, u32)>> {
    MERGE_META.lock().ok().and_then(|g| g.clone())
}

/// Gắn "page-labels" [[tên, số trang]…] vào project.json (ProjectIo bỏ qua khoá lạ ⇒ tương thích ngược).
fn with_page_labels(json: &[u8], meta: Option<Vec<(String, u32)>>) -> serde_json::Result<Vec<u8>> {
    let Some(meta) = meta else { return Ok(json.to_vec()) };
    let mut v: serde_json::Value = serde_json::from_slice(json)?;
    v["page-labels"] = serde_json::json!(meta);
    serde_json::to_vec_pretty(&v)
}

fn page_labels_from(json: &[u8]) -> Option<Vec<(String, u32)>> {
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    serde_json::from_value(v.get("page-labels")?.clone()).ok()
}

#[cfg(test)]
mod label_tests {
    use super::*;

    #[test]
    fn page_labels_roundtrip_and_compat() {
        let meta = vec![("TO 11 KET CAU".to_string(), 1u32), ("TO 6 MB LUNG".to_string(), 2)];
        let base = br#"{"version":1,"slides":[]}"#;
        let j = with_page_labels(base, Some(meta.clone())).unwrap();
        assert_eq!(page_labels_from(&j), Some(meta));
        assert_eq!(page_labels_from(base), None); // .pdfsl cũ
        assert_eq!(with_page_labels(base, None).unwrap(), base);
    }
}

/// 3b/WINDOWS-GPU: autoexport.txt dòng "probe=<giây>" — sau khi mở tài liệu 12s,
/// app TỰ chạy pha kéo item rồi pha zoom viewer (không cần thao tác ngoài —
/// win_kiem không bấm được) trong khi probe fps ghi mẫu; trong thời gian probe,
/// timestamp từng khung ([ft] µs) cũng ghi vào tệp fps để đo median/p95/max.
static PROBE_SECS: std::sync::Mutex<Option<u64>> = std::sync::Mutex::new(None);
static PROBE_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PROBE_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Ghi 1 dòng sự kiện probe vào tệp fps (nếu có) — phân tách pha khi phân tích.
fn probe_log(msg: &str) {
    eprintln!("{msg} pid={}", std::process::id());
    if let Ok(Some(p)) = FPS_LOG.lock().map(|g| g.clone()) {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
            use std::io::Write as _;
            // pid kèm marker: máy chia sẻ nhiều tiến trình app (agent khác) vẫn
            // tách được pha của từng tiến trình khi phân tích
            let _ = writeln!(f, "{msg} pid={}", std::process::id());
        }
    }
}

fn autoexport_read() {
    let mut bases: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            bases.push(dir.to_path_buf());
            if let Some(root) = dir.parent().and_then(|p| p.parent()) {
                bases.push(root.to_path_buf());
            }
        }
    }
    for b in bases {
        let f = b.join("autoexport.txt");
        let Ok(txt) = std::fs::read_to_string(&f) else { continue };
        for line in txt.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(path) = line.strip_prefix("fps=") {
                // dòng "fps=<đường>" = bật probe fps + ghi mẫu ra tệp (3b trên GPU)
                if let Ok(mut g) = FPS_LOG.lock() {
                    *g = Some(std::path::PathBuf::from(path.trim()));
                }
                continue;
            }
            if let Some(secs) = line.strip_prefix("probe=") {
                // dòng "probe=<giây>" = tự-động pha kéo/zoom sau khi mở tài liệu (3b GPU)
                if let Ok(s) = secs.trim().parse::<u64>() {
                    if let Ok(mut g) = PROBE_SECS.lock() {
                        *g = Some(s.clamp(6, 300));
                    }
                }
                continue;
            }
            AUTOEXPORT.with(|a| a.borrow_mut().push(line.to_string()));
        }
        eprintln!("[autoexport] {} mục từ {}", AUTOEXPORT.with(|a| a.borrow().len()), f.display());
        return;
    }
}

/// L24-4: đo bề rộng chữ (px) bằng phông BVP thật — hộp chữ snap theo nội dung
/// + đệm (trước đây hộp giữ kích thước lúc kéo ≈ 3× chữ).
fn measure_text_width(text: &str, size: f32, bold: bool) -> f32 {
    static FONT: std::sync::OnceLock<Option<fontdue::Font>> = std::sync::OnceLock::new();
    let font = FONT.get_or_init(|| {
        let path = if bold { "assets/fonts/BeVietnamPro-Bold.ttf" } else { "assets/fonts/BeVietnamPro-Regular.ttf" };
        std::fs::read(path).ok().and_then(|b| fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).ok())
    });
    match font {
        Some(f) => text.chars().map(|ch| f.metrics(ch, size).advance_width).sum(),
        None => text.chars().count() as f32 * size * 0.55,
    }
}

/// Chữ/Ghi chú đang gõ trong bảng mà CHƯA bấm «Áp dụng»/Enter: bỏ chọn, đặt nét khác, đóng bằng X ⇒ chữ gõ dở biến mất lặng lẽ.
/// Gọi trước khi đổi chọn để chốt chữ vào dấu (Esc là huỷ có chủ ý nên không đi qua đây).
fn flush_pending_text(app: &AppWindow) {
    let g = app.global::<App>();
    let (id, t, cur) = (g.get_msel_id(), g.get_props_text(), nav_cur());
    if id < 0 || t.is_empty() { return; }
    let differs = PROJECT.with(|p| {
        let proj = p.borrow();
        let Some(rp) = proj.as_ref() else { return false };
        let rp = rp.borrow();
        rp.find_mark(cur, id as u64).is_some_and(|m| {
            matches!(m.kind, tr_core::markup::Kind::Text | tr_core::markup::Kind::Note) && m.text != t.as_str()
        })
    });
    if differs { g.invoke_mark_apply_props(id); }
}

/// L4-05: đóng app thật (qua timer — không ẩn ngay trong callback yêu cầu đóng)
/// Hoàn tác / Làm lại: bản vẽ đang chọn còn trên trang thì GIỮ chọn (id bền qua snapshot) — trước đây luôn bỏ chọn
/// ⇒ dời bằng phím mũi tên → Ctrl+Z → mũi tên lần nữa lật sang TRANG KHÁC thay vì dời tiếp.
fn keep_sel_after_history(app: &AppWindow, cur: usize) {
    let g = app.global::<App>();
    let id = g.get_sel_id();
    let alive = id >= 0 && PROJECT.with(|p| p.borrow().as_ref().map_or(false, |pr| pr.borrow().find(cur, id as u64).is_some()));
    if !alive { g.set_sel_id(-1); }
}

/// L5-01: tệp nháp của phiên hiện tại (cạnh PDF nguồn gốc; sau khi phục hồi vẫn ghi về chỗ cũ để lần sau còn thấy)
/// Mở/đổi tài liệu khác ⇒ thẻ "Khôi phục bản nháp" của tài liệu cũ hết nghĩa: ẩn thẻ,
/// bỏ RECOVER (tệp nháp vẫn nằm đó, không xoá) để autosave của tài liệu mới chạy lại.
fn drop_pending_recover(app: &AppWindow) {
    if RECOVER.with(|r| r.borrow_mut().take()).is_some() {
        KEEP_AUTOSAVE.set(false);
        let g = app.global::<App>();
        if g.get_confirm_kind() == "recover" {
            g.set_confirm_kind("".into());
        }
    }
}

/// Thẻ «Khôi phục» còn chờ mà người dùng đã làm việc khác (sửa tiếp / mở tệp khác) ⇒ cất nháp cũ sang «(nháp cũ).pdfsl»
/// rồi mới bỏ thẻ, để Hủy hộp «Lưu?» hay thoát êm sau đó không xoá/ghi đè nháp. Err = chưa cất được ⇒ giữ nguyên thẻ + nháp.
fn release_pending_recover(app: &AppWindow) -> Result<Option<String>, String> {
    let Some((_, src)) = RECOVER.with(|r| r.borrow().clone()) else { return Ok(None) };
    let kept = shelve_old_draft(&src)?;
    drop_pending_recover(app);
    Ok(kept)
}

/// Một lượt xuất tại một thời điểm: bộ nhiều trang chạy hàng chục giây, bấm xuất lần nữa không được đẻ luồng thứ hai ghi cùng tệp
static EXPORT_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
struct ExportBusy;
impl ExportBusy {
    fn take() -> ExportBusy {
        EXPORT_BUSY.store(true, std::sync::atomic::Ordering::SeqCst);
        ExportBusy
    }
}
impl Drop for ExportBusy {
    fn drop(&mut self) {
        EXPORT_BUSY.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Lỗi mở .pdfsl hiện cho người dùng: không lộ đường dẫn/chuỗi "zip …" của thư viện (chi tiết vẫn ra stderr)
fn friendly_open_err(e: &str) -> String {
    eprintln!("[open] chi tiết lỗi: {e}");
    if e.starts_with("zip ") || e.contains("project.json") || e.contains("source.pdf") {
        tr("không đọc được tệp")
    } else if e.starts_with("newer file format") {
        tr("tệp mới hơn phiên bản app này")
    } else {
        tr("tệp không hợp lệ") // lỗi thư viện không lộ ra giao diện (chi tiết ở stderr)
    }
}

/// Lỗi ghi tệp (Lưu/Xuất) → một câu tiếng Việt vừa toast ~38 ký tự. Lý do đứng TRƯỚC đường dẫn:
/// trước đây toast hiện «tạo /tmp/…» bị cắt «…» nên không thấy «Permission denied». Chi tiết gốc vào nhật ký.
fn friendly_write_err(what: &str, e: &str) -> String {
    eprintln!("[ghi] {what}: chi tiết lỗi: {e}");
    let l = e.to_lowercase();
    let has = |ns: &[&str]| ns.iter().any(|n| l.contains(n));
    let why = if has(&["permission denied", "access is denied", "(os error 13)", "(os error 5)", "read-only file system", "(os error 30)"]) {
        tr("không có quyền ghi ở đó")
    } else if has(&["no space left", "not enough space", "(os error 28)", "(os error 112)"]) {
        tr("ổ đĩa đầy")
    } else if has(&["used by another process", "(os error 32)", "(os error 33)"]) {
        tr("tệp đang mở ở app khác")
    } else if has(&["no such file", "cannot find the path", "cannot find the file", "(os error 2)", "(os error 3)"]) {
        tr("không thấy thư mục đích")
    } else if has(&["gstreamer", "mp4"]) {
        tr("không dựng được video")
    } else {
        tr("không ghi được tệp")
    };
    trf!("{} thất bại: {}", what, why)
}

fn cur_slides() -> Option<Vec<tr_core::Slide>> {
    PROJECT.with(|p| p.borrow().as_ref().map(|p| p.borrow().slides.clone()))
}

/// Nội dung slide khác mốc mở/lưu? (bộ đếm `changes` tăng cả khi hoàn tác nên không đủ)
fn slides_differ_from_base() -> bool {
    BASE_SLIDES.with(|b| b.borrow().as_ref().is_none_or(|b| Some(b) != cur_slides().as_ref()))
}

/// Dời nháp thật của phiên sập thành «<tên> (nháp cũ).pdfsl» cạnh PDF (nguyên byte, Tệp>Mở được).
/// Ok(Some(tên)) = đã cất; Ok(None) = không có nháp; Err = có nháp nhưng KHÔNG cất được (nháp còn nguyên tại chỗ,
/// người gọi không được để autosave mới ghi đè). Tên không bao giờ trùng tệp có sẵn (cất nhiều lần không đè nhau).
fn shelve_old_draft(pdf: &std::path::Path) -> Result<Option<String>, String> {
    let auto = tr_export::pdfsl::autosave_path(pdf);
    match std::fs::metadata(&auto) {
        Ok(m) if m.len() > 0 => {}
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            eprintln!("[nháp cũ] không đọc được: {e}");
            return Err(tr("không đọc được nháp"));
        }
        _ => return Ok(None),
    }
    let stem = pdf.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let name = (1..1000)
        .map(|i| if i == 1 { trf!("{} (nháp cũ).pdfsl", stem) } else { trf!("{} (nháp cũ {}).pdfsl", stem, i) })
        .find(|n| !auto.with_file_name(n).exists())
        .ok_or_else(|| tr("quá nhiều nháp cũ cạnh PDF"))?;
    std::fs::rename(&auto, auto.with_file_name(&name)).map_err(|e| {
        eprintln!("[nháp cũ] không cất được: {e}");
        tr("không cất được nháp cũ")
    })?;
    // thư mục PDF chỉ-đọc ⇒ nháp nằm trong TEMP: nói rõ chỗ để người dùng tìm được
    let beside = auto.parent() == pdf.parent();
    if !beside { eprintln!("[nháp cũ] {}", auto.with_file_name(&name).display()); }
    Ok(Some(if beside { name } else { tr("thư mục tạm TorSlides-autosave") })) // toast chỉ ~40 ký tự: nói chỗ, không nói tên tệp
}

/// L5-01: phiên trước chết (nháp còn nằm cạnh PDF) ⇒ hỏi khôi phục. `p` = nguồn quyết định chỗ đặt nháp.
fn offer_recover(app: &AppWindow, p: &std::path::Path) {
    let auto = tr_export::pdfsl::autosave_path(p);
    let busy = autosave_file().is_none(); // cửa sổ khác đang mở đúng tài liệu này ⇒ nháp không phải của phiên chết
    if busy {
        MERGE_ERR.with(|m| *m.borrow_mut() = Some(tr("Đang mở ở cửa sổ khác — không ghi nháp")));
    } else if std::fs::metadata(&auto).map(|m| m.len() > 0).unwrap_or(false) {
        RECOVER.with(|r| *r.borrow_mut() = Some((auto, p.to_path_buf())));
        KEEP_AUTOSAVE.set(true); // sập/đóng khi chưa trả lời ⇒ vẫn giữ
        app.global::<App>().set_confirm_kind("recover".into());
    }
}

fn autosave_file() -> Option<std::path::PathBuf> {
    let src = AUTOSAVE_SRC.with(|a| a.borrow().clone()).or_else(|| SOURCE_PDF.with(|s| s.borrow().clone()))?;
    let auto = tr_export::pdfsl::autosave_path(&src);
    // cùng tài liệu mở ở cửa sổ khác còn sống ⇒ nháp là của nó: ta không ghi, không xoá, không hỏi «khôi phục»
    if AUTOSAVE_LOCK.with(|l| l.borrow().as_ref().is_some_and(|(p, _)| *p == auto)) { return Some(auto); }
    let h = auto.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let dir = std::env::temp_dir().join("TorSlides-locks");
    let _ = std::fs::create_dir_all(&dir);
    let f = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(dir.join(format!("{h:016x}.lock")));
    match f.as_ref().map(|f| f.try_lock()) {
        Ok(Err(std::fs::TryLockError::WouldBlock)) => return None,
        Ok(Ok(())) => AUTOSAVE_LOCK.with(|l| *l.borrow_mut() = f.ok().map(|f| (auto.clone(), f))),
        _ => {} // shortcut: không tạo/khoá được tệp khoá ⇒ coi như không có cửa sổ khác; nâng cấp khi gặp ổ chỉ-đọc thật
    }
    Some(auto)
}

fn hide_app(app_h: &AppWindow) {
    let weak = app_h.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(0), move || {
        presenter::close();
        if let Some(a) = weak.upgrade() {
            let _ = a.hide();
        }
    });
}

/// L4-04: số dòng chữ sau khi ngắt từ theo bề rộng `max_w` px (cùng kiểu ngắt theo từ của Slint/xuất).
fn wrapped_line_count(text: &str, size: f32, bold: bool, max_w: f32) -> usize {
    let mut lines = 0usize;
    for para in text.split('\n') {
        lines += 1;
        let mut line = String::new();
        for word in para.split(' ') {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if measure_text_width(&cand, size, bold) > max_w && !line.is_empty() {
                lines += 1;
                line = word.to_string();
            } else {
                line = cand;
            }
        }
    }
    lines
}

/// L23-3: dọn tệp tạm merge của các PHIÊN CŨ (> 24 giờ) trong /tmp — mỗi phiên
/// sinh ~17 MB (merged + autosave) và không tự xoá khi bị kill.
fn clean_tmp_pdfs_older_than_a_day() {
    let now = std::time::SystemTime::now();
    let files = std::fs::read_dir(std::env::temp_dir())
        .ok()
        .into_iter()
        .flatten()
        .flatten();
    for entry in files {
        let p = entry.path();
        let Some(name) = p.file_name().map(|s| s.to_string_lossy().to_string()) else {
            continue;
        };
        let ours = name.starts_with("bo_A1_merged-")
            || name.starts_with("torreader_merged_add-")
            || name.ends_with(".pdfsl.autosave");
        if !ours {
            continue;
        }
        // tệp "bo_A1_merged-<pid>.pdf" / "torreader_merged_add-<pid>.pdf": PID chết
        // ⇒ phiên đó đã thoát (kể cả bị kill) ⇒ xoá luôn, không đợi 24 giờ
        // autosave là bản phục hồi của phiên chết ⇒ KHÔNG xoá theo PID, chỉ theo tuổi > 24 giờ
        if let Some(pid) = name
            .rsplit_once('-')
            .filter(|_| !name.ends_with(".pdfsl.autosave"))
            .and_then(|(_, tail)| tail.split('.').next())
            .and_then(|s| s.parse::<i32>().ok())
        {
            if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
                let _ = std::fs::remove_file(&p);
                continue;
            }
        }
        if let Ok(md) = entry.metadata() {
            if let Ok(mtime) = md.modified() {
                if now.duration_since(mtime).map(|d| d.as_secs() > 86_400).unwrap_or(false) {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
    }
}

#[cfg(test)]
mod write_err_tests {
    use super::friendly_write_err as f;
    #[test]
    fn reason_comes_first_and_fits_the_toast() {
        for (e, want) in [
            ("save /tmp/a.pdf.part: Permission denied (os error 13)", "không có quyền"),
            ("Access is denied. (os error 5)", "không có quyền"),
            ("There is not enough space on the disk. (os error 112)", "đầy"),
            ("The process cannot access the file because it is being used by another process. (os error 32)", "app khác"),
            ("GStreamer set_state(Playing): Element failed to change its state", "video"),
            ("???", "không ghi được"),
        ] {
            let m = f("Xuất", e);
            assert!(m.contains(want) && m.chars().count() <= 40, "{m}");
        }
    }
}

#[cfg(test)]
mod default_stem_tests {
    #[test]
    fn save_suggests_the_name_on_screen() {
        assert_eq!(super::default_stem(), "Bản trình bày");
        super::SHOWN_NAME.with(|d| *d.borrow_mut() = "Báo cáo Quý 3.pdf".into());
        assert_eq!(super::default_stem(), "Báo cáo Quý 3");
    }
}

/// Hai bài thử dưới đây đọc/đặt TMPDIR (toàn tiến trình) ⇒ chạy song song thì lẫn thư mục tạm.
#[cfg(test)]
static TMPDIR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tmp_clean_tests {
    #[test]
    fn dead_pid_autosave_survives_but_merge_file_goes() {
        let _g = super::TMPDIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("tmpclean-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::env::set_var("TMPDIR", &d);
        let a = d.join("bo_A1_merged-999999.pdfsl.autosave");
        let m = d.join("bo_A1_merged-999999.pdf");
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&m, b"x").unwrap();
        super::clean_tmp_pdfs_older_than_a_day();
        assert!(a.exists() && !m.exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod shelve_tests {
    #[test]
    fn shelve_never_overwrites_and_reports_errors() {
        let _g = super::TMPDIR_LOCK.lock().unwrap_or_else(|e| e.into_inner()); // tmpclean đặt TMPDIR ⇒ lẫn thư mục
        let d = std::env::temp_dir().join(format!("shelve-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let pdf = d.join("a.pdf");
        let auto = tr_export::pdfsl::autosave_path(&pdf);
        assert_eq!(super::shelve_old_draft(&pdf), Ok(None)); // không có nháp
        std::fs::write(&auto, b"1").unwrap();
        assert_eq!(super::shelve_old_draft(&pdf), Ok(Some("a (nháp cũ).pdfsl".into())));
        std::fs::write(&auto, b"2").unwrap(); // lần 2: không đè nháp cũ lần 1
        assert_eq!(super::shelve_old_draft(&pdf), Ok(Some("a (nháp cũ 2).pdfsl".into())));
        assert_eq!(std::fs::read(d.join("a (nháp cũ).pdfsl")).unwrap(), b"1");
        assert_eq!(std::fs::read(d.join("a (nháp cũ 2).pdfsl")).unwrap(), b"2");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn shelve_in_readonly_dir_names_the_temp_folder() {
        use std::os::unix::fs::PermissionsExt;
        let _g = super::TMPDIR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let d = std::env::temp_dir().join(format!("shelve-ro-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let pdf = d.join("ro.pdf");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o555)).unwrap();
        if std::fs::File::create(d.join("x")).is_ok() { return; } // chạy bằng root: thư mục vẫn ghi được
        let auto = tr_export::pdfsl::autosave_path(&pdf);
        std::fs::write(&auto, b"1").unwrap();
        let r = super::shelve_old_draft(&pdf).unwrap().unwrap();
        assert!(r.contains("TorSlides-autosave"), "{r}");
        let _ = std::fs::remove_file(auto.with_file_name("ro (nháp cũ).pdfsl"));
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// Luồng UI không được chờ ống stderr: khi bộ đo/harness đọc stderr qua ống 4 KB, mỗi eprintln có thể chặn
/// luồng UI hàng chục ms (zoom A1 đứng 51 ms; mỗi sự kiện viewer 24-33 ms gần như không đổi theo cỡ ảnh).
/// Đặt stderr = ống nội bộ 4 MB, một luồng nền chép sang stderr gốc. shortcut: dòng cuối trước khi tiến trình
/// chết đột ngột có thể mất; TR_STDERR_DIRECT=1 tắt.
#[cfg(windows)]
fn stderr_async() {
    use std::os::windows::io::FromRawHandle;
    use std::io::{Read, Write};
    type H = *mut core::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(n: u32) -> H;
        fn SetStdHandle(n: u32, h: H) -> i32;
        fn CreatePipe(r: *mut H, w: *mut H, sa: *mut core::ffi::c_void, size: u32) -> i32;
    }
    const STD_ERROR: u32 = -12i32 as u32;
    if std::env::var_os("TR_STDERR_DIRECT").is_some() {
        return;
    }
    unsafe {
        let orig = GetStdHandle(STD_ERROR);
        if orig.is_null() || orig as isize == -1 {
            return; // app GUI không có stderr
        }
        let (mut r, mut w): (H, H) = (std::ptr::null_mut(), std::ptr::null_mut());
        if CreatePipe(&mut r, &mut w, std::ptr::null_mut(), 4 << 20) == 0 || SetStdHandle(STD_ERROR, w) == 0 {
            return;
        }
        let (r, orig) = (r as usize, orig as usize);
        std::thread::Builder::new()
            .name("stderr-fwd".into())
            .spawn(move || {
                let mut rd = std::fs::File::from_raw_handle(r as H);
                let mut wr = std::fs::File::from_raw_handle(orig as H);
                let mut buf = vec![0u8; 64 << 10];
                while let Ok(n) = rd.read(&mut buf) {
                    if n == 0 || wr.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            })
            .ok();
    }
}

/// S-BD20-01: vết khởi chạy (PID + mốc + panic) ở %APPDATA%\TorSlides\launch.log — gói "không cửa sổ" phải
/// truy được là app chết ở đâu (panic có dòng, bị giết ngoài thì chỉ thiếu dòng "thoat em").
fn launch_log(line: &str) {
    use std::io::Write;
    let dir = std::env::var_os("APPDATA").map(|a| std::path::PathBuf::from(a).join("TorSlides")).unwrap_or_else(std::env::temp_dir);
    let _ = std::fs::create_dir_all(&dir);
    let f = dir.join("launch.log");
    if std::fs::metadata(&f).map(|m| m.len() > 64 << 10).unwrap_or(false) {
        let _ = std::fs::remove_file(&f); // shortcut: cắt cụt thay xoay vòng, đủ cho chẩn đoán
    }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    if let Ok(mut h) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
        let _ = writeln!(h, "{t} pid={} {line}", std::process::id());
    }
}

fn main() {
    // --thumb-worker <pdf> <outdir> <width> <danh sách trang>: tiến trình con của pool
    // thumbnail (không UI) — chạy trước MỌI khởi tạo khác rồi thoát.
    {
        let mut argv = std::env::args().skip(1);
        match argv.next().as_deref() {
            Some("--thumb-worker") => {
                let rest: Vec<String> = argv.collect();
                std::process::exit(tr_render::thumb_worker_run(&rest));
            }
            // tiến trình con dựng ảnh đệm tile + render lại vùng zoom sâu (PDFium chạy ngoài tiến trình UI)
            Some("--buf-worker") => {
                let rest: Vec<String> = argv.collect();
                std::process::exit(tr_render::buf_worker_run(&rest));
            }
            _ => {}
        }
    }
    launch_log(&format!("main v{} args={:?}", env!("CARGO_PKG_VERSION"), std::env::args().skip(1).collect::<Vec<_>>()));
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        launch_log(&format!("PANIC {i}"));
        prev_hook(i);
    }));
    #[cfg(windows)]
    stderr_async();
    clean_tmp_pdfs_older_than_a_day();
    autoexport_read();
    let mut fps_flag = false;
    let mut probe_flag = false;
    let mut about_flag = false;
    let mut pdf_arg: Option<String> = None;
    let mut win_w: Option<u32> = None;
    let mut win_h: Option<u32> = None;
    let mut mode_arg: Option<String> = None;
    let mut ui_dump: Option<String> = None;
    let mut lang_arg: Option<String> = None;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--fps" => fps_flag = true,
            "--layout-probe" => probe_flag = true,
            "--about" => about_flag = true,
            "--pdf" => pdf_arg = it.next(),
            "--width" => win_w = it.next().and_then(|v| v.parse().ok()),
            "--height" => win_h = it.next().and_then(|v| v.parse().ok()),
            "--scale" => {
                if let Some(v) = it.next() {
                    std::env::set_var("SLINT_SCALE_FACTOR", v);
                }
            }
            "--mode" => mode_arg = it.next(),
            "--ui-dump" => ui_dump = it.next(),
            "--lang" => lang_arg = it.next(),
            arg => {
                if !arg.starts_with("--") && pdf_arg.is_none() {
                    pdf_arg = Some(arg.to_string());
                }
            }
        }
    }
    // UX 25/10: "skia" (tên trần) chạy vòng thử surface [opengl?, wgpu, software] — với
    // build có wgpu-30 (backend-winit bật "default" của skia) máy đo T4/RDP mất 9-18 s
    // ở lần vẽ đầu vì surface wgpu/Direct3D fail chậm. "winit-skia-opengl" = ĐI THẲNG
    // OpenGL skia, không đụng wgpu; WGL hụt thì Slint tự fallback về backend mặc định.
    // Đợt 3 (18:4x): GL nhanh (114-172 fps) NHƯNG mỗi lần chụp màn hình của bộ đo
    // (CopyFromScreen) làm UI kẹt 50-276 ms (chồng chéo GL↔BitBlt qua DWM — [stall]
    // trúng đúng 3 pha có chụp: hover/keo/present; Opus ghi cùng hiện tượng) ⇒ rơi
    // ngưỡng "UI không đứng > 50 ms". "winit-skia-software" = skia raster CPU +
    // present softbuffer — không tranh chấp GPU với BitBlt; fps 60-84 trên máy đo
    // (vẫn ≥ 55) và khởi động nhanh hơn nữa (không tạo context GL).
    // 30/10 (UX_THAT 3130, máy #4): cùng A1, zoom max 43–49 ms/pan p95 41 ms với skia-software, còn
    // skia-opengl 17–28 ms/pan p95 17 ms (đứng UI [] cả hai) ⇒ Windows dùng GL. Dùng "winit-skia"
    // (tên trần) chứ KHÔNG "winit-skia-opengl": tên trần thử [opengl (feature opengl ưu tiên), wgpu,
    // software] nên GL ok thì vẫn GL, GL hụt (RDP/VM chỉ có GL 1.1) thì rơi xuống software; "-opengl" thì GL
    // hụt là app không mở được (winit không fallback khi resume lỗi). Linux giữ software.
    if std::env::var_os("SLINT_BACKEND").is_none() {
        std::env::set_var("SLINT_BACKEND", if cfg!(windows) { "winit-skia" } else { "winit-skia-software" });
    }
    eprintln!("[app] SLINT_BACKEND={:?}", std::env::var("SLINT_BACKEND"));

    // Font Be Vietnam Pro (OFL) được nhúng lúc biên dịch qua `import "*.ttf"` trong app.slint.

    // ---- khởi tạo trạng thái thread-local
    SLIDE_MODELS.with(|s| {
        *s.borrow_mut() = (0..1).map(|_| Rc::new(VecModel::default())).collect()
    });
    TAB_COUNTS.with(|t| {
        *t.borrow_mut() = Some(Rc::new(VecModel::<i32>::from(vec![0])))
    });
    PROJECT.with(|p| {
        *p.borrow_mut() = Some(Rc::new(RefCell::new(Project::new().with_slide_count(1))))
    });

    let t0 = std::time::Instant::now();
    let app = AppWindow::new().expect("create AppWindow");
    eprintln!("[mark] AppWindow::new xong t={}ms", t0.elapsed().as_millis()); // mốc khởi động lạnh (đĩa/phông)
    MAIN_WIN.with(|w| *w.borrow_mut() = Some(app.as_weak()));
    install_press_position_fix(&app); // UX A6: bấm ngay sau khi con trỏ nhảy (Windows)

    app.global::<App>().set_app_version(env!("CARGO_PKG_VERSION").into());
    // đồng bộ số slide UI <-> Rust (Rust khởi tạo 1 slide; lệch => Space/→ vượt
    // cuối vượt guard Nav.go rồi index SM[len] panic)
    app.global::<App>().set_slide_count(1);
    if about_flag {
        app.global::<App>().set_about_open(true);
    }

    // Che do giao dien: CLI --mode (khong luu) hoac load_mode() tu tep cai dat.
    let m = match mode_arg.as_deref() {
        Some("light") => 0,
        Some("dark") => 1,
        Some("hc") => 2,
        _ => load_mode(),
    };
    app.global::<Theme>().set_mode(m);
    {
        // Ngôn ngữ: --lang (không lưu) > lựa chọn đã lưu > ngôn ngữ hệ thống ("vi" = VI, còn lại/không rõ = EN)
        let saved = setting_get("lang");
        let en = match lang_arg.as_deref() {
            Some("en") => true,
            Some("vi") => false,
            _ => i18n::pick_en(saved.as_deref(), i18n::system_locale().as_deref()),
        };
        apply_lang(&app, en);
        let w = app.as_weak();
        app.global::<App>().on_lang_changed(move |l: i32| {
            if let Some(a) = w.upgrade() {
                apply_lang(&a, l == 1);
                setting_set("lang", if l == 1 { "en" } else { "vi" });
            }
        });
    }

    // Khi nguoi dung doi che do (qua UI): luu cai dat + dong bo cua so Presenter neu dang mo.
    {
        let w = app.as_weak();
        app.global::<App>().on_kn_step(move |d: i32| {
            let w = w.clone();
            // hoãn khỏi handler phím đang chạy: đổi focus ngay trong key-pressed của chính nút đó là re-entrant
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(a) = w.upgrade() {
                    use slint::platform::{Key, WindowEvent};
                    let t: slint::SharedString = (if d < 0 { Key::Backtab } else { Key::Tab }).into();
                    let win = a.window();
                    win.dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
                    win.dispatch_event(WindowEvent::KeyReleased { text: t });
                }
            });
        });
    }
    app.global::<App>().on_mode_changed(move |m: i32| {
        save_mode(m);
        presenter::set_theme_mode(m);
    });

    // --ui-dump <file>: ghi JSON thong so UI va thoat (khong chay vong lap su kien).
    if let Some(path) = ui_dump {
        write_ui_dump(std::path::Path::new(&path), &app);
        std::process::exit(0);
    }

    // ================= M3: markup =================
    /// quy doi Mark (core) -> MarkItem (Slint): bbox + path commands trong viewbox 100x100
    /// cvw/cvh = kich thuoc canvas PX hien hanh (probe-stage) — path phat theo PX
    /// cua chinh element, viewbox = (vw, vh) cung PX => scale 1:1, khong meo du
    /// canvas bat ky ti le nao (loi markup "khong lo"/co 0.5x cua vong 3 nghiem thu).
    fn mark_to_item(m: &tr_core::markup::Mark, sel_id: i64, cvw: f32, cvh: f32) -> MarkItem {
        use tr_core::markup::{kind_name, mark_bbox, Kind};
        let color = |c: [f32; 3]| {
            slint::Color::from_argb_u8( // bb-ok: mau markup nguoi dung chon
                255,
                (c[0] * 255.0) as u8,
                (c[1] * 255.0) as u8,
                (c[2] * 255.0) as u8,
            )
        };
        let (bx, by, bw, bh) = mark_bbox(m);
        let (bw, bh) = (bw.max(0.05), bh.max(0.05));
        // 🔴 L25-3 (hạn chót): hộp Chữ = đúng rộng×cao CHỮ ĐO THẬT + đệm — TRƯỚC ĐÂY
        // dùng hộp lúc kéo; kéo tới/near mép canvas ⇒ hộp nuốt click/kéo vào bản vẽ
        // phía dưới-phải chữ (không chọn/cắt được nữa). fontdue đo cùng phông BVP.
        let mut by = by;
        let (bw, bh) = if matches!(m.kind, Kind::Text) && !m.text.is_empty() {
            let (fs, ks) = ((m.font_size * cvw / 1920.0).max(6.0), cvw / 1920.0);
            let w_px = (measure_text_width(&m.text, fs, m.bold) + 8.0 * ks).max(fs * 1.2);
            let h_px = (fs * 1.35 + 8.0 * ks).max(fs);
            (w_px / cvw * 100.0, h_px / cvh * 100.0)
        } else if matches!(m.kind, Kind::Note) && !m.text.is_empty() {
            // L67-02: hộp Ghi chú theo % canvas còn chữ cỡ px cố định ⇒ thu cửa sổ làm chữ bị cắt «…».
            // Chỉ nở hiển thị theo số dòng ngắt ở canvas hiện hành (không đổi dữ liệu).
            let (fs, ks) = ((m.font_size * cvw / 1920.0).max(6.0), cvw / 1920.0);
            let inner = (bw / 100.0 * cvw - 12.0 * ks).max(20.0 * ks);
            let n = wrapped_line_count(&m.text, fs, m.bold, inner) as f32;
            let need = (n * fs * 1.35 + 12.0 * ks) / cvh * 100.0;
            // Ghi chú sát đáy canvas: đẩy HỘP HIỂN THỊ lên cho đủ dòng thay vì cắt «…» ở mép (dữ liệu giữ nguyên).
            let nh = bh.max(need).min(100.0);
            by = by.min((100.0 - nh).max(0.0));
            (bw, nh)
        } else {
            (bw, bh)
        };
        // pad = nua do day net + 2px, quy doi % rieng ngang/duoc (ti le px khac nhau)
        let pad_px = m.width * 0.5 + 2.0;
        let x = (bx - pad_px / cvw * 100.0).max(0.0);
        let y = (by - pad_px / cvh * 100.0).max(0.0);
        let w = bw + 2.0 * pad_px / cvw * 100.0;
        let h = bh + 2.0 * pad_px / cvh * 100.0;
        let w_px = (w / 100.0 * cvw).max(2.0);
        let h_px = (h / 100.0 * cvh).max(2.0);
        let mut item = MarkItem {
            id: m.id as i32,
            kind: kind_name(m.kind).into(),
            path: "".into(),
            x, y, w, h,
            vw: w_px, vh: h_px,
            color: color(m.color),
            fill_color: color(m.fill_color),
            fill: m.fill,
            opacity: m.opacity,
            stroke_w: m.width,
            dash: m.dash as i32,
            arrows: m.arrows as i32,
            radius: m.radius,
            text: m.text.clone().into(),
            font_size: m.font_size,
            bold: m.bold,
            sel: m.id as i64 == sel_id,
        };
        // diem % canvas -> px trong element
        let gx = |p: f32| ((p - x) * cvw / 100.0).clamp(-w_px * 0.5, w_px * 1.5);
        let gy = |p: f32| ((p - y) * cvh / 100.0).clamp(-h_px * 0.5, h_px * 1.5);
        let f1 = |v: f32| format!("{:.2}", v);
        match m.kind {
            Kind::Rect => {
                item.path = format!("M 0 0 L {w} 0 L {w} {h} L 0 {h} Z", w = f1(w_px), h = f1(h_px)).into();
            }
            Kind::Ellipse => {
                let (cx, cy, rx, ry) = (w_px / 2.0, h_px / 2.0, w_px / 2.0, h_px / 2.0);
                let mut c = format!("M {} {}", f1(cx + rx), f1(cy));
                for i in 1..=40 {
                    let t = i as f32 / 40.0 * std::f32::consts::TAU;
                    c += &format!(" L {} {}", f1(cx + rx * t.cos()), f1(cy + ry * t.sin()));
                }
                c += " Z";
                item.path = c.into();
            }
            Kind::Cloud => {
                let mut c = String::new();
                for sg in tr_core::markup::cloud_segments(w_px, h_px, m.radius, 1.0) {
                    if c.is_empty() {
                        c += &format!("M {} {}", f1(sg[0].0), f1(sg[0].1));
                    }
                    c += &format!(" C {} {} {} {} {} {}", f1(sg[1].0), f1(sg[1].1), f1(sg[2].0), f1(sg[2].1), f1(sg[3].0), f1(sg[3].1));
                }
                if !c.is_empty() {
                    c += " Z";
                }
                item.path = c.into();
            }
            Kind::Pen | Kind::Highlighter | Kind::Line | Kind::Arrow => {
                let pts = &m.pts;
                if pts.len() >= 2 {
                    let seg: Vec<(f32, f32)> =
                        pts.iter().map(|p| (gx(p[0]), gy(p[1]))).collect();
                    let mut c = String::new();
                    let dashed = m.dash != 0 && m.kind != Kind::Highlighter;
                    if dashed {
                        let (on, off): (f32, f32) = if m.dash == 1 { (7.0, 5.0) } else { (1.2, 4.5) };
                        let mut drawing = true;
                        let mut left: f32 = on;
                        let mut prev = seg[0];
                        c += &format!("M {} {}", f1(prev.0), f1(prev.1));
                        for pt in seg.iter().skip(1) {
                            let mut d = ((pt.0 - prev.0).powi(2) + (pt.1 - prev.1).powi(2)).sqrt();
                            while d > 0.0 {
                                let step = left.min(d);
                                let t = if d > 0.0 { step / d } else { 0.0 };
                                let nx2 = prev.0 + (pt.0 - prev.0) * t;
                                let ny2 = prev.1 + (pt.1 - prev.1) * t;
                                if drawing {
                                    c += &format!(" L {} {}", f1(nx2), f1(ny2));
                                } else {
                                    c += &format!(" M {} {}", f1(nx2), f1(ny2));
                                }
                                d -= step;
                                left -= step;
                                prev = (nx2, ny2);
                                if left <= 0.0 {
                                    drawing = !drawing;
                                    left = if drawing { on } else { off };
                                }
                            }
                        }
                    } else {
                        c = format!("M {} {}", f1(seg[0].0), f1(seg[0].1));
                        for pt in seg.iter().skip(1) {
                            c += &format!(" L {} {}", f1(pt.0), f1(pt.1));
                        }
                    }
                    if matches!(m.kind, Kind::Line | Kind::Arrow) && m.arrows > 0 {
                        let head = (m.width * 2.5).max(8.0f32);
                        let add = |x: f32, y: f32, dx: f32, dy: f32| {
                            let len = (dx * dx + dy * dy).sqrt().max(0.001);
                            let (ux, uy) = (dx / len, dy / len);
                            let bx2 = x - ux * head * 1.6;
                            let by2 = y - uy * head * 1.6;
                            let px2 = -uy;
                            let py2 = ux;
                            format!(
                                " M {} {} L {} {} L {} {} Z",
                                f1(x), f1(y),
                                f1(bx2 + px2 * head * 0.7), f1(by2 + py2 * head * 0.7),
                                f1(bx2 - px2 * head * 0.7), f1(by2 - py2 * head * 0.7)
                            )
                        };
                        let n = seg.len();
                        let (fx, fy) = seg[0];
                        let (sx2, sy2) = seg[1.min(n - 1)];
                        let (ex, ey) = seg[n - 1];
                        let (px2, py2) = seg[n.saturating_sub(2)];
                        if m.arrows >= 1 {
                            c += &add(ex, ey, ex - px2, ey - py2);
                        }
                        if m.arrows >= 2 {
                            c += &add(fx, fy, fx - sx2, fy - sy2);
                        }
                        item.fill = true;
                        item.fill_color = color(m.color);
                    }
                    item.path = c.into();
                }
            }
            _ => {}
        }
        item
    }

    fn rebuild_marks(app_h: &AppWindow, slide: usize) {
        let sel = app_h.global::<App>().get_msel_id();
        let (cw, ch) = (app_h.get_probe_stage_w(), app_h.get_probe_stage_h());
        let rows: Vec<MarkItem> = PROJECT.with(|p| {
            let proj = p.borrow();
            let rp = proj.as_ref().unwrap();
            let rp = rp.borrow();
            Some(
                rp.slides
                    .get(slide)?
                    .marks
                    .iter()
                    .map(|m| mark_to_item(m, sel as i64, cw, ch))
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
        MARK_MODELS.with(|m| {
            let mut m = m.borrow_mut();
            while m.len() <= slide {
                m.push(Rc::new(VecModel::default()));
            }
            if let Some(model) = m.get(slide) {
                model.set_vec(rows);
            }
        });
        if let Some(model) = MARK_MODELS.with(|m| m.borrow().get(slide).cloned()) {
            app_h.global::<App>().set_mark_model(ModelRc::from(model));
        }
        // chip tab từng slide ("N đánh dấu") cần số mark của MỌI slide, không chỉ slide đang chọn
        let counts: Vec<i32> = PROJECT.with(|p| {
            p.borrow().as_ref().map_or(vec![], |rp| {
                rp.borrow().slides.iter().map(|s| s.marks.len() as i32).collect()
            })
        });
        app_h.global::<App>().set_tab_marks(ModelRc::new(VecModel::from(counts)));
    }

    /// cap nhat DUNG 1 row trong model (khong set_vec — giu TouchArea song sot giua gesture)
    fn update_mark_row(app_h: &AppWindow, slide: usize, id: i64) {
        MARK_MODELS.with(|m| {
            let m = m.borrow();
            if let Some(model) = m.get(slide) {
                for row in 0..model.row_count() {
                    if let Some(it) = model.row_data(row) {
                        if it.id == id as i32 {
                            let item = PROJECT.with(|p| {
                                let proj = p.borrow();
                                let rp = proj.as_ref().unwrap();
                                let rp = rp.borrow();
                                let sel = app_h.global::<App>().get_msel_id();
                                let (cw, ch) =
                                    (app_h.get_probe_stage_w(), app_h.get_probe_stage_h());
                                rp.slides
                                    .get(slide)
                                    .and_then(|sl| sl.marks.iter().find(|mk| mk.id == id as u64))
                                    .map(|mk| mark_to_item(mk, sel as i64, cw, ch))
                            });
                            if let Some(item) = item {
                                model.set_row_data(row, item);
                            }
                            return;
                        }
                    }
                }
            }
        });
    }

    fn prop_color(c: slint::Color) -> [f32; 3] {
        [c.red() as f32 / 255.0, c.green() as f32 / 255.0, c.blue() as f32 / 255.0]
    }

    fn draft_item(m: &tr_core::markup::Mark, app_h: &AppWindow) -> MarkItem {
        let cw = app_h.get_probe_stage_w();
        let ch = app_h.get_probe_stage_h();
        let mut it = mark_to_item(m, -1, cw, ch);
        it.id = -1;
        it
    }

    let weak = app.as_weak();

    {
        let g = app.global::<App>();
        SLIDE_MODELS.with(|s| {
            let s = s.borrow();
            g.set_cur_items(ModelRc::from(s[0].clone()));
            g.set_prev_items(ModelRc::from(s[0].clone()));
        });
        MARK_MODELS.with(|m| {
            let mut m = m.borrow_mut();
            *m = (0..SLIDE_MODELS.with(|s| s.borrow().len()))
                .map(|_| Rc::new(VecModel::default()))
                .collect();
            if let Some(first) = m.first() {
                g.set_mark_model(ModelRc::from(first.clone()));
            }
        });
        TAB_COUNTS.with(|t| {
            g.set_tab_counts(ModelRc::from(t.borrow().as_ref().unwrap().clone()))
        });
        g.set_show_fps(fps_flag);
        g.set_file_name("loading…".into());
    }

    // nền tone ban đầu (slide rỗng -> trang 0)
    update_bg(&app, -1);

    // hover thumbnail -> đổi tông nền (KIỂU KODI)
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_tone_hint(move |page| {
            let _slow = scopeguard_log(std::time::Instant::now(), t0, format!("tone_hint {page}"));
            update_bg(&app_h, page)
        });
    }

    // Thế hệ tài liệu hiện hành (L19-1): kết quả render của thế hệ cũ về sau khi
    // Open (.pdfsl/PDF mới) bị bỏ — tránh "ghost" đè lên item/thumbnail của dự án mới.
    static CUR_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    // (renderer handle được lưu vào thread_local ngay sau khi spawn)
    let weak_ev = weak.clone();
    let t0_ev = t0;
    let renderer = tr_render::spawn(move |mut ev| {
        let weak = weak_ev.clone();
        let t0 = t0_ev;
        // Sao chép RGBA → bộ đệm Slint ngay trên luồng render (ảnh viewer zoom tới 4096² ≈ 30–60 MB:
        // làm trên UI thread từng đứng 30–58 ms/khung khi zoom — SOL3-ZOOM). UI chỉ bọc lại.
        let pix = match &mut ev {
            // không lọc theo gen ở đây: CUR_GEN chỉ cập nhật khi UI xử lý Opened (đến sau)
            tr_render::Event::Done(rp) => {
                let b = SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rp.rgba, rp.w_px, rp.h_px);
                // giải phóng Vec gốc (tới 60 MB) ngay tại luồng render, không để rơi xuống UI thread
                drop(std::mem::take(&mut rp.rgba));
                Some(b)
            }
            tr_render::Event::Region(rg) => {
                let b = SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&rg.rgba, rg.w_px, rg.h_px);
                drop(std::mem::take(&mut rg.rgba));
                Some(b)
            }
            _ => None,
        };
        let _ = slint::invoke_from_event_loop(move || {
            let Some(app) = weak.upgrade() else { return };
            let g = app.global::<App>();
            // Opus UX: đo thời gian xử lý sự kiện render trên luồng UI (log khi > 8 ms)
            let t_ev = std::time::Instant::now();
            let ev_kind = match &ev {
                tr_render::Event::Done(rp) => format!("done p{} {}x{} tok={:#x}", rp.page, rp.w_px, rp.h_px, rp.token),
                tr_render::Event::Region(rg) => format!("region p{} {}x{} tok={:#x}", rg.page, rg.w_px, rg.h_px, rg.token),
                _ => "opened".to_string(),
            };
            let _ev_guard = scopeguard_log(t_ev, t0, ev_kind);
            match ev {
                tr_render::Event::Opened(Ok(info)) => {
                    CUR_GEN.store(
                        info.gen,
                        std::sync::atomic::Ordering::Relaxed,
                    );
                    // autoexport: đặt env đường dẫn xuất + lên lịch chạy (kiểm WINDOWS)
                    let acts = AUTOEXPORT.with(|a| a.borrow().clone());
                    for (i, act) in acts.iter().enumerate() {
                        let (a, out) = match act.split_once('=') {
                            Some((a, o)) => (a.trim(), Some(o.trim().to_string())),
                            None => (act.as_str(), None),
                        };
                        let envk = match a {
                            "pdf" => "TR_TEST_EXPORT_PDF",
                            "img" | "png" => "TR_TEST_EXPORT_IMG",
                            "usb" => "TR_TEST_EXPORT_USB",
                            "mp4" => "TR_TEST_EXPORT_MP4",
                            other => { eprintln!("[autoexport] bỏ mục lạ: {other}"); continue; }
                        };
                        if let Some(o) = out {
                            std::env::set_var(envk, o);
                        }
                        let app1 = app.clone_strong();
                        let act1 = a.to_string();
                        let t = slint::Timer::default();
                        t.start(
                            slint::TimerMode::SingleShot,
                            std::time::Duration::from_millis(10_000 + 25_000 * i as u64),
                            move || {
                                eprintln!("[autoexport] chạy: {act1}");
                                app1.global::<App>().invoke_export_run(act1.clone().into());
                            },
                        );
                        std::mem::forget(t);
                    }
                    // 3b/WINDOWS-GPU: probe tự-động kéo/zoom (autoexport "probe=<giây>")
                    // Pipeline render bắn Opened 2 lần ⇒ chỉ lên lịch LẦN ĐẦU
                    if PROBE_STARTED
                        .compare_exchange(
                            false,
                            true,
                            std::sync::atomic::Ordering::Relaxed,
                            std::sync::atomic::Ordering::Relaxed,
                        )
                        .is_err()
                    {
                        // đã lên lịch — bỏ qua lần Opened thứ hai
                    } else if let Some(secs) = PROBE_SECS.lock().map(|g| *g).unwrap_or(None) {
                        let app_p = app.clone_strong();
                        let t_probe = slint::Timer::default();
                        let app_p2 = app_p.clone_strong(); // handle riêng cho closure hẹn giờ
                        t_probe.start(
                            slint::TimerMode::SingleShot,
                            std::time::Duration::from_secs(12),
                            move || {
                                // FnMut closure: clone handle mỗi lần chạy, không move
                                let app = app_p2.clone_strong();
                                // mở thư mục = deck rỗng: tự đặt trang 0 (cùng đường với
                                // bấm thumbnail) để pha kéo có item
                                app.global::<App>().invoke_place_page(0, 33.0, 20.0);
                                let cur = nav_cur();
                                let base = SLIDE_MODELS.with(|sm| {
                                    let sm = sm.borrow();
                                    let m = &sm[cur];
                                    m.row_data(0).map(|it| (it.id, it.x, it.w))
                                });
                                let Some((iid, bx, _bw)) = base else {
                                    probe_log("[probe] bo qua: slide khong co item");
                                    return;
                                };
                                PROBE_ACTIVE.store(true, std::sync::atomic::Ordering::Relaxed);
                                let drag_s = (secs / 3).max(4);
                                let zoom_s = (secs / 3).max(4);
                                probe_log(&format!(
                                    "[probe] bat_dau secs={secs} drag={drag_s}s zoom={zoom_s}s"
                                ));
                                let t0p = std::time::Instant::now();
                                let app_rep = app.clone_strong();
                                let timer = Rc::new(slint::Timer::default());
                                let phase = Rc::new(Cell::new(0u8)); // 0=kéo 1=zoom 2=xong
                                let timer_cb = timer.clone();
                                timer.start(
                                    slint::TimerMode::Repeated,
                                    std::time::Duration::from_millis(16),
                                    move || {
                                        let app = app_rep.clone_strong();
                                        let el = t0p.elapsed().as_secs_f32();
                                        if el < drag_s as f32 {
                                            // kéo item: x dao động ±6% chu kỳ 1,5s
                                            let x =
                                                bx + 6.0 * (std::f32::consts::TAU * el / 1.5).sin();
                                            update_item_row(cur, iid as u64, |it| { it.x = x; });
                                        } else if el < (drag_s + zoom_s) as f32 {
                                            if phase.get() == 0 {
                                                phase.set(1);
                                                probe_log("[probe] zoom begin");
                                                update_item_row(cur, iid as u64, |it| {
                                                    it.x = bx; // trả item về chỗ
                                                });
                                                let g = app.global::<App>();
                                                g.set_viewer_page(0);
                                                g.set_viewer_zoom(1.0);
                                                g.set_viewer_open(true);
                                                g.invoke_viewer_opened(0);
                                            }
                                            // zoom viewer: dao động 1.0→1.25 chu kỳ 3s —
                                            // mỗi nhịp re-render trang theo basis mới
                                            let zel = el - drag_s as f32;
                                            let z = 1.125
                                                - 0.125
                                                    * (std::f32::consts::TAU * zel / 3.0).cos();
                                            let g = app.global::<App>();
                                            g.set_viewer_zoom(z);
                                            g.invoke_viewer_request();
                                        } else if phase.get() != 2 {
                                            phase.set(2);
                                            timer_cb.stop();
                                            let g = app.global::<App>();
                                            g.set_viewer_open(false);
                                            PROBE_ACTIVE
                                                .store(false, std::sync::atomic::Ordering::Relaxed);
                                            probe_log(&format!(
                                                "[probe] ket_thuc t={:.1}s",
                                                t0p.elapsed().as_secs_f32()
                                            ));
                                        }
                                    },
                                );
                                std::mem::forget(timer); // sống hết pha probe
                            },
                        );
                        std::mem::forget(t_probe);
                    }
                    eprintln!(
                        "[perf] t+{}ms doc opened: {} pages (open={}ms)",
                        t0.elapsed().as_millis(),
                        info.pages,
                        info.open_ms
                    );
                    let disp = DISPLAY_NAME.with(|d| d.borrow_mut().take());
                    let shown: SharedString = disp
                        .map(SharedString::from)
                        .unwrap_or_else(|| short_name(&info.source).into());
                    SHOWN_NAME.with(|d| *d.borrow_mut() = shown.to_string());
                    g.set_file_name(shown);
                    g.set_page_count(info.pages as i32);
                    update_pages_used(&app); // mở .pdfsl lúc khởi động: page_count mới có ⇒ thẻ "n bản vẽ" + viền thumbnail
                    // L33-1: chuỗi khổ giấy thật từ sizes (thay hằng "A1 · 841 × 594 mm")
                    set_sheet(&g, &info.sizes);
                    let av: Vec<f32> = info
                        .sizes
                        .iter()
                        .map(|(w, h)| if *h > 0.0 { w / h } else { 1.414 })
                        .collect();
                    g.set_page_aspects(ModelRc::new(VecModel::from(av)));
                    // L33-1: nếu nguồn là bộ THƯ MỤC gộp (MERGE_META khớp tổng số trang)
                    // thì nhãn thumbnail = TÊN TỆP; ngược lại giữ nhãn trung tính P01… của
                    // render (bỏ nhãn giả theo thứ tự trang).
                    let merge_ok = merge_meta_get()
                        .map(|meta| meta.iter().map(|(_, n)| *n).sum::<u32>() == info.pages)
                        .unwrap_or(false);
                    let merge_labels: Vec<(String, String)> = if merge_ok {
                        let mut out = Vec::with_capacity(info.pages as usize);
                        for (stem, n) in merge_meta_get().unwrap_or_default() {
                            for _ in 0..n {
                                out.push((stem.clone(), String::new()));
                            }
                        }
                        out
                    } else {
                        Vec::new()
                    };
                    let rows: Vec<ThumbItem> = info
                        .labels
                        .iter()
                        .enumerate()
                        .map(|(i, (c, t))| {
                            let (code, title) = merge_labels
                                .get(i)
                                .map(|(a, b)| (a.clone(), b.clone()))
                                .unwrap_or((c.clone(), t.clone()));
                            ThumbItem {
                                page: i as i32,
                                img: Image::default(),
                                tag: 0,
                                code: SharedString::from(code.as_str()),
                                title: SharedString::from(title.as_str()),
                            }
                        })
                        .collect();
                    let model = Rc::new(VecModel::from(rows));
                    g.set_thumbs(ModelRc::from(model.clone()));
                    THUMB_MODEL.with(|tm| *tm.borrow_mut() = Some(model));
                    g.set_thumbs_done(0);
                    VIEW_THUMBS_LOGGED.with(|l| l.set(false)); // mốc viewport tính lại cho từng tài liệu
                    g.invoke_doc_opened();
                }
                tr_render::Event::Opened(Err(e)) => {
                    eprintln!("[render] open failed: {e}");
                    // tệp đặt mật khẩu không phải tệp hỏng ⇒ nói đúng nguyên nhân (UI nhận biết qua đuôi «mật khẩu»)
                    let enc = SOURCE_PDF.with(|s| s.borrow().clone()).map(|p| pdf_is_encrypted(&p)).unwrap_or(false);
                    g.set_file_name(if enc { "open failed — password" } else { "open failed — see console" }.into());
                }
                tr_render::Event::Sizes(gen, sizes) => {
                    // khổ thật của mọi trang đến sau Opened (mở lạnh): cập nhật tỉ lệ khung + chuỗi khổ giấy
                    if gen == CUR_GEN.load(std::sync::atomic::Ordering::Relaxed) && sizes.len() == g.get_page_count() as usize {
                        set_sheet(&g, &sizes);
                        eprintln!("[perf] t+{}ms khổ thật {} trang (nhiều khổ)", t0.elapsed().as_millis(), sizes.len());
                        let av: Vec<f32> = sizes.iter().map(|(w, h)| if *h > 0.0 { w / h } else { 1.414 }).collect();
                        g.set_page_aspects(ModelRc::new(VecModel::from(av)));
                    }
                }
                tr_render::Event::BufWarn(msg) => {
                    // đĩa đầy / tiến trình dựng đệm hỏng: báo rõ, trang vẫn hiện (dựng trực tiếp, chậm hơn)
                    eprintln!("[render] bộ đệm ảnh: {msg}");
                    g.set_status_msg(tr("Bộ đệm ảnh trang không dùng được — đang dựng trực tiếp, sẽ chậm hơn").into());
                }
                tr_render::Event::Region(rg) => {
                    if rg.gen != CUR_GEN.load(std::sync::atomic::Ordering::Relaxed) { return; }
                    let Some(pix) = pix else { return };
                    // chỉ nhận vùng của yêu cầu mới nhất khi viewer còn mở đúng trang đó
                    if (rg.token & 0xFFFF_FFFF) != REGION_SEQ.with(|s| s.get()) || !g.get_viewer_open() || g.get_viewer_page() as u32 != rg.page { return; }
                    g.set_viewer_rx(rg.f[0]);
                    g.set_viewer_ry(rg.f[1]);
                    g.set_viewer_rw(rg.f[2] - rg.f[0]);
                    g.set_viewer_rh(rg.f[3] - rg.f[1]);
                    g.set_viewer_region_img(Image::from_rgba8(pix));
                    eprintln!("[viewer] vùng {} {}x{} t={}ms", if rg.deep { "src-pdf" } else { "tile" }, rg.w_px, rg.h_px, t0.elapsed().as_millis());
                }
                tr_render::Event::Done(rp) => {
                    if rp.gen != CUR_GEN.load(std::sync::atomic::Ordering::Relaxed) {
                        eprintln!(
                            "[render] bỏ kết quả thế hệ cũ (token {:#x}, gen {}) — L19-1",
                            rp.token,
                            rp.gen
                        );
                        return;
                    }
                    let Some(pix) = pix else { return };
                    let t_img = std::time::Instant::now();
                    let img = Image::from_rgba8(pix);
                    let ms_img = t_img.elapsed().as_micros() as f64 / 1000.0;
                    if ms_img > 4.0 { eprintln!("[viewer] Image::from_rgba8 {ms_img:.1}ms ({}x{})", rp.w_px, rp.h_px); }
                    let slide = ((rp.token >> 32) & 0xFFFF_FFFF) as u32;
                    if slide == VIEWER_TAG as u32 {
                        let seq = rp.token & 0xFFFF_FFFF;
                        if seq == VIEWER_SEQ.with(|s| s.get()) {
                            // đo từng bước (SOL3-ZOOM): thời điểm ảnh viewer vào cảnh; đối chiếu [ft]/[slow-render]/[ui-slow]
                            let t_lg = std::time::Instant::now();
                            eprintln!("[viewer] t={}ms set_img {}x{} seq={seq}", t0.elapsed().as_millis(), rp.w_px, rp.h_px);
                            eprintln!("[viewer] eprintln {:.2}ms", t_lg.elapsed().as_micros() as f64 / 1000.0);
                            let t_set = std::time::Instant::now();
                            g.set_viewer_img(img);
                            eprintln!("[viewer] set_viewer_img {:.1}ms", t_set.elapsed().as_micros() as f64 / 1000.0);
                            eprintln!("[viewer] handler +{:.1}ms (trước drop)", t_ev.elapsed().as_micros() as f64 / 1000.0);
                        }
                    } else if slide == THUMB_SLIDE_TAG as u32 {
                        let tm = THUMB_MODEL.with(|tm| tm.borrow().clone());
                        if let Some(tm) = tm {
                            let row = rp.page as usize;
                            if let Some(mut t) = tm.row_data(row) {
                                t.img = img.clone();
                                t.tag += 1;
                                tm.set_row_data(row, t);
                            }
                            // Dong thoi truyen anh CHI cho item CHUA co anh (tag == 0).
                            // Trước đây tag <= 1: sau khi mở lại .pdfsl, item render nét
                            // (1536px) về TRƯỚC thumbnail (200px) thì bị thumbnail ĐÈ LÊN
                            // ⇒ trang trên slide mờ vĩnh viễn (nghiệm thu vòng 3-8).
                            SLIDE_MODELS.with(|sm| {
                                let sm = sm.borrow();
                                for m in sm.iter() {
                                    for r in 0..m.row_count() {
                                        if let Some(mut it) = m.row_data(r) {
                                            if it.page as usize == row && it.tag == 0 {
                                                it.img = img.clone();
                                                m.set_row_data(r, it);
                                            }
                                        }
                                    }
                                }
                            });
                            let done = g.get_thumbs_done() + 1;
                            g.set_thumbs_done(done);
                            // mốc (2): các thumbnail trong khung nhìn dải trang (ô 144 + khoảng 24 px, +1 ô cắt dở) đều đã có ảnh
                            let view_k = ((app.get_probe_strip_w() / 168.0).ceil() as usize + 1).min(g.get_page_count() as usize);
                            if !VIEW_THUMBS_LOGGED.with(|l| l.get()) && (0..view_k).all(|r| tm.row_data(r).is_some_and(|t| t.tag > 0)) {
                                VIEW_THUMBS_LOGGED.with(|l| l.set(true));
                                eprint!("{}", format!("[perf] t+{}ms viewport thumbnails rendered ({} of {})\n", t0.elapsed().as_millis(), view_k, g.get_page_count()));
                            }
                            if done == 1 {
                                // một lần ghi (các con thumb-worker chung stderr, ghi từng mảnh sẽ xen dòng)
                                eprint!("{}", format!("[perf] t+{}ms first thumbnail rendered\n", t0.elapsed().as_millis()));
                            }
                            if done == g.get_page_count() {
                                eprint!("{}", format!(
                                    "[perf] t+{}ms all thumbnails rendered (done={} of {})\n",
                                    t0.elapsed().as_millis(),
                                    done,
                                    g.get_page_count()
                                ));
                            }
                        }
                    } else {
                        // item: tìm model của slide tương ứng, đổi ảnh theo id
                        let slide = slide as usize;
                        // A8 RAM (Private ≤250 MB): cùng (trang, cỡ) dùng chung 1 ảnh — mỗi bản vẽ riêng ~3 bản sao
                        // trong GL (đệm Slint + Skia + texture). Chỉ giữ ảnh của trang còn đang đặt trên slide nào đó.
                        // Mỗi lần đổi cỡ/cắt tạo khoá (trang, cỡ) mới: giữ tối đa «số bản vẽ đang đặt trang đó» ảnh
                        // mỗi trang (bỏ cũ nhất) để kéo/cắt nhiều lần không phình RAM.
                        let img = SLIDE_MODELS.with(|sm| {
                            let sm = sm.borrow();
                            let mut used: HashMap<i32, usize> = HashMap::new();
                            for it in sm.iter().flat_map(|m| (0..m.row_count()).filter_map(|r| m.row_data(r))) {
                                *used.entry(it.page).or_insert(0) += 1;
                            }
                            ITEM_IMG.with(|c| {
                                let seq = ITEM_SEQ.with(|s| { s.set(s.get() + 1); s.get() });
                                share_item_img(&mut c.borrow_mut(), &used, (rp.page as i32, rp.w_px, rp.h_px), seq, img)
                            })
                        });
                        SLIDE_MODELS.with(|sm| {
                            let sm = sm.borrow();
                            if let Some(m) = sm.get(slide) {
                                for row in 0..m.row_count() {
                                    if let Some(mut it) = m.row_data(row) {
                                        if it.id == (rp.token & 0xFFFF_FFFF) as i32 {
                                            it.img = img;
                                            it.tag += 1;
                                            m.set_row_data(row, it);
                                            break;
                                        }
                                    }
                                }
                            }
                        });
                    }
                }
            }
        });
    });

    // "+ Thêm bản vẽ" (topbar): mở PDF bổ sung — GỘP với PDF nguồn hiện hành qua
    // pdfunite (cùng cơ chế mở thư mục bộ A1) để giữ các trang cũ + thêm trang mới.
    // TR_TEST_OPEN_PDF: cổng kiểm thử không dialog (luật bộ máy).
    {
        let app_h = app.clone_strong();
        let weak_app_open = app.as_weak();
        let renderer_open = renderer.clone();
        let add_pdf = Rc::new(move |new_pdf: std::path::PathBuf| {
            let cur_src = SOURCE_PDF.with(|s| s.borrow().clone());
            app_h.global::<App>().set_sel_id(-1);
            app_h.global::<App>().set_msel_id(-1);
            // UX 25/10: gộp (merge_pdfs pdfium) từng đứng UI thread — chạy luồng nền,
            // xong mới SOURCE_PDF + renderer.open (đúng thứ tự chống-rơi-render L33-1)
            match cur_src {
                Some(old) if old.exists() => {
                    let renderer2 = renderer_open.clone();
                    let weak_m = weak_app_open.clone();
                    let merged = std::env::temp_dir()
                        .join(format!("torreader_merged_add-{}.pdf", std::process::id()));
                    let new_pdf2 = new_pdf.clone();
                    // nháp neo vào tài liệu gốc (không theo tệp gộp tạm mang PID ⇒ sập rồi vẫn hỏi Khôi phục được)
                    let anchor = AUTOSAVE_SRC.with(|a| a.borrow().clone()).unwrap_or_else(|| old.clone());
                    let new_stem = new_pdf
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| tr("trang PDF"));
                    std::thread::Builder::new()
                        .name("merge-add".into())
                        .spawn(move || {
                            let combo = tr_render::combine_sigs(&[
                                tr_render::file_sig(&old),
                                tr_render::file_sig(&new_pdf2),
                            ]);
                            let r = tr_export::merge_pdfs(&[old.clone(), new_pdf2.clone()], &merged);
                            let _ = slint::invoke_from_event_loop(move || {
                                let Some(_app_h2) = weak_m.upgrade() else { return };
                                let target = match r {
                                    Ok(per_source) => {
                                        // L23-2: hiển thị tên bản vẽ vừa thêm (không lộ tệp tạm + PID)
                                        DISPLAY_NAME.with(|d| {
                                            *d.borrow_mut() = new_pdf2
                                                .file_name()
                                                .map(|s| s.to_string_lossy().to_string())
                                        });
                                        // L33-1: nối MERGE_META của nguồn cũ (nếu có) + tệp vừa thêm;
                                        // nguồn cũ là PDF đơn (không meta) thì giữ nhãn P trung tính.
                                        if merge_meta_get().is_some() {
                                            let mut meta = merge_meta_get().unwrap_or_default();
                                            meta.push((new_stem, per_source.get(1).copied().unwrap_or(1)));
                                            merge_meta_set(Some(meta));
                                        }
                                        AUTOSAVE_SRC.with(|a| *a.borrow_mut() = Some(anchor));
                                        merged
                                    }
                                    Err(_) => new_pdf2,
                                };
                                SOURCE_PDF.with(|s| *s.borrow_mut() = Some(target.clone()));
                                eprintln!("[app] thêm bản vẽ: {}", target.display());
                                renderer2.open_with_sig(&target, Some(combo));
                            });
                        })
                        .ok();
                }
                _ => {
                    SOURCE_PDF.with(|s| *s.borrow_mut() = Some(new_pdf.clone()));
                    eprintln!("[app] thêm bản vẽ: {}", new_pdf.display());
                    RENDERER.with(|r| {
                        if let Some(r) = r.borrow().as_ref() {
                            r.open(&new_pdf);
                        }
                    });
                }
            }
        });
        ADD_PDF.with(|a| *a.borrow_mut() = Some(add_pdf.clone()));
        app.global::<App>().on_open_pdfs(move || {
            let new_pdf = match std::env::var("TR_TEST_OPEN_PDF") {
                Ok(p) if !p.is_empty() => std::path::PathBuf::from(p),
                _ => {
                    let Some(p) = file_dlg()
                        .add_filter("PDF", &["pdf"])
                        .set_title(tr("Thêm trang PDF"))
                        .pick_file()
                    else {
                        return;
                    };
                    p
                }
            };
            add_pdf(new_pdf);
        });
    }

    RENDERER.with(|r| *r.borrow_mut() = Some(renderer.clone()));

    // ---- callbacks
    {
        let app_h = app.clone_strong();
        let _renderer = renderer.clone();
        // bấm đúp / giữ Enter trên cùng một bản vẽ chỉ đặt MỘT bản (không đẻ hai tấm chồng lệch nhau)
        // Chỉ chặn khi cùng trang + cùng slide + số bản vẽ đúng bằng «sau lần đặt trước» (Hoàn tác/đổi slide ⇒ đặt được ngay)
        let last_click: std::cell::Cell<Option<(i32, usize, usize, std::time::Instant)>> = std::cell::Cell::new(None);
        app.global::<App>().on_place_page(move |page, x, y| {
            if x == 33.0 && y == 20.0 {
                let cur = app_h.global::<Nav>().get_cur() as usize;
                let n = SLIDE_MODELS.with(|sm| sm.borrow().get(cur).map(|m| m.row_count()).unwrap_or(0));
                if let Some((p, c, n0, t)) = last_click.get() {
                    if p == page && c == cur && n == n0 + 1 && t.elapsed() < std::time::Duration::from_millis(450) { return; }
                }
                last_click.set(Some((page, cur, n, std::time::Instant::now())));
            }
            let _slow = scopeguard_log(std::time::Instant::now(), t0, format!("place_page p{page}"));
            let g = app_h.global::<App>();
            let cur = app_h.global::<Nav>().get_cur() as usize;
            let aspect = g
                .get_page_aspects()
                .row_data(page as usize)
                .unwrap_or(1.414);
            // 1c' (nghiệm thu vòng 9/10): bản vẽ phải VỪA KHUNG cả 2 chiều —
            // cap 85% chiều CAO (bản A1 ngang 80% rộng => cao 665px > slide 661px tràn
            // đáy, mất khung tên). w% sao cho h% = w·(W/H)/aspect ≤ 85.
            let (rw, rh) = (g.get_res_w().max(1) as f32, g.get_res_h().max(1) as f32);
            let w_cap_h = 90.0 * aspect * rh / rw;   // w% tối đa để cao ≤ 90% (my_thuat: lề nhỏ hơn)
            let mut relayout: Option<Vec<(f32, f32, f32)>> = None;
            let (w_rel, x, y) = {
                let n_items = SLIDE_MODELS.with(|sm| {
                    sm.borrow().get(cur).map(|m| m.row_count()).unwrap_or(0)
                });
                if n_items == 0 {
                    // vừa khung: min(80% rộng, cap cao) rồi canh giữa 2 chiều
                    let w: f32 = 85.0f32.min(w_cap_h);
                    let h = w * rw / rh / aspect;
                    (w, (100.0 - w) / 2.0, (100.0 - h) / 2.0)
                } else {
                    // bậc thang không chồng — cũng phải tuân cap cao
                    // ưu tiên ô trống (không chồng, trong lề an toàn); thu dần 46→36→28 % rồi mới xếp bậc thang
                    let placed: Vec<(f32, f32, f32, f32)> = PROJECT.with(|p| {
                        p.borrow().as_ref().and_then(|pr| {
                            pr.borrow().slides.get(cur).map(|sl| sl.items.iter()
                                .map(|i| (i.x, i.y, i.w, i.w * rw / rh / i.aspect.max(0.05))).collect())
                        }).unwrap_or_default()
                    });
                    let free = [46.0f32, 36.0, 28.0].into_iter().find_map(|w0| {
                        let w = w0.min(w_cap_h);
                        free_slot(&placed, w, w * rw / rh / aspect).map(|(x, y)| (w, x, y))
                    });
                    free.unwrap_or_else(|| {
                        // slide kín: xếp lại cả slide thành lưới đều (cùng 1 bước hoàn tác), trang mới là ô cuối
                        let mut asp: Vec<f32> = PROJECT.with(|p| {
                            p.borrow().as_ref().and_then(|pr| pr.borrow().slides.get(cur).map(|sl| sl.items.iter().map(|i| i.aspect).collect())).unwrap_or_default()
                        });
                        asp.push(aspect);
                        let l = grid_layout(&asp, rw, rh);
                        let last = l[l.len() - 1];
                        relayout = Some(l);
                        (last.2, last.0, last.1)
                    })
                }
            };
            let (_id, item) = PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut hist);
                    if let Some(l) = &relayout {
                        if let Some(sl) = proj.slides.get_mut(cur) {
                            for (it, &(ix, iy, iw)) in sl.items.iter_mut().zip(l.iter()) { it.x = ix; it.y = iy; it.w = iw; }
                        }
                    }
                    let id = proj.place(cur, page as u32, x, y, w_rel, aspect);
                    let item = proj.find(cur, id).unwrap().clone();
                    (id, item)
                })
            });
            let img = g
                .get_thumbs()
                .row_data(page as usize)
                .map(|t| t.img)
                .unwrap_or_default();
            SLIDE_MODELS.with(|sm| {
                let sm = sm.borrow();
                if let Some(l) = &relayout {
                    // dòng model theo thứ tự items của project (cùng nguồn) — đổi x/y/w, giữ ảnh
                    let ids: Vec<u64> = PROJECT.with(|p| p.borrow().as_ref().map(|pr| pr.borrow().slide_items(cur).iter().map(|i| i.id).collect()).unwrap_or_default());
                    for (id, &(ix, iy, iw)) in ids.iter().zip(l.iter()) {
                        if let Some(i) = (0..sm[cur].row_count()).find(|&i| sm[cur].row_data(i).is_some_and(|r| r.id == *id as i32)) {
                            let mut r = sm[cur].row_data(i).unwrap();
                            r.x = ix; r.y = iy; r.w = iw; sm[cur].set_row_data(i, r);
                        }
                    }
                }
                sm[cur].push(to_page_item(&item, img));
                TAB_COUNTS.with(|t| {
                    t.borrow().as_ref().unwrap().set_row_data(cur, sm[cur].row_count() as i32)
                });
            });
            // Z4 (YEU_CAU_Z4 muc 1): dùng đúng helper của Z1 theo it.w — trước đây
            // hardcode 34% ⇒ ảnh lúc đặt mọn hơn lúc mở lại (diff 6,6 vòng 11).
            request_item_render(&app_h, cur, &item, render_basis(&app_h));
            update_bg(&app_h, -1);
            // L21-1: thẻ "TRÊN TRANG NÀY n/6" + viền thumbnail phải cập nhật NGAY
            // khi đặt item (trước đây chỉ nav_applied mới gọi ⇒ kẹt "0 / 6")
            update_pages_used(&app_h);
        });
    }

    {
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        app.global::<App>().on_nav_applied(move |cur, prev| {
            flush_pending_text(&app_h);   // chữ gõ dở được chốt vào trang CŨ (CUR_SLIDE chưa đổi) — trước: đổi/thêm trang làm mất chữ
            // khoá chặn: UI state lệch (slide-count > model) không được phép panic
            let n = SLIDE_MODELS.with(|sm| sm.borrow().len() as i32);
            let cur = cur.clamp(0, n.saturating_sub(1));
            let prev = prev.clamp(0, n.saturating_sub(1));
            CUR_SLIDE.with(|c| c.set(cur as usize));
            // M4: mốc cho đồng hồ chuyển cảnh (tick-ms chạy 700ms từ đây)
            LAST_NAV.with(|n| n.set(Some(std::time::Instant::now())));
            {
                let g0 = app_h.global::<App>();
                // ph đo theo WALL TIME: tick-ms = ms trôi từ LAST_NAV (xem timer 16ms
                // bên dưới). Trước đây flip-tick = tick-ms đếm TICK — máy nặng timer
                // bắn chậm ⇒ ph đứng giữa chừng ⇒ slide editor render BÓNG MỢ (0.09)
                // cho tới lần nav kế. flip-tick = 0 => ph = elapsed/600ms luôn đúng.
                g0.set_flip_tick(0);
            }
            let g = app_h.global::<App>();
            g.set_msel_id(-1);
            g.set_props_open(false);
            // nghiệm thu vòng 10 #7: menu nổi của trang phải ẨN khi chuyển slide
            g.set_sel_id(-1);
            // viền "đang dùng" của thumbnail cũng phải theo slide hiện hành
            update_pages_used(&app_h);
            // label "Vừa khung · n%" — % THẬT theo tỉ lệ canvas/độ phân giải
            {
                let cvw = app_h.get_probe_stage_w().max(1.0);
                let rw = app_h.global::<App>().get_res_w().max(1) as f32;
                app_h.global::<App>().set_frame_pct((cvw / rw * 100.0).round() as i32);
            }
            // chip "đang dùng n / tổng" của topbar = số bản vẽ slide hiện hành
            let cnt = SLIDE_MODELS
                .with(|sm| sm.borrow().get(cur as usize).map(|m| m.row_count() as i32))
                .unwrap_or(0);
            g.set_cur_count(cnt);
            rebuild_marks(&app_h, cur as usize);
            // M4: mark-model của slide TRƯỚC cho lớp chuyển cảnh (marks fade cùng slide)
            MARK_MODELS.with(|m| {
                let m = m.borrow();
                if let Some(pm) = m.get(prev as usize) {
                    g.set_prev_mark_model(ModelRc::from(pm.clone()));
                }
            });
            SLIDE_MODELS.with(|sm| {
                let sm = sm.borrow();
                g.set_cur_items(ModelRc::from(sm[cur as usize].clone()));
                g.set_prev_items(ModelRc::from(sm[prev as usize].clone()));
                // các item chưa có ảnh -> yêu cầu render lại (worker có cache nên rẻ)
                let m = &sm[cur as usize];
                let basis = render_basis(&app_h);
                for row in 0..m.row_count() {
                    if let Some(it) = m.row_data(row) {
                        if it.tag == 0 {
                            let vw = f32::max(0.05, 1.0 - it.cl - it.cr);
                            let page_aspect = g
                                .get_page_aspects()
                                .row_data(it.page as usize)
                                .unwrap_or(1.414);
                            let w_px = ((it.w / 100.0 * basis / vw) as u32).clamp(64, 4096);
                            let h_px = (w_px as f32 / page_aspect) as u32 + 4;
                            renderer.request(
                                it.page as u32,
                                w_px,
                                h_px,
                                token_item(cur as usize, it.id as u64),
                            );
                        }
                    }
                }
            });
            update_bg(&app_h, -1);
            set_warm_next(&app_h, cur as usize);
            // thả ảnh slide xa ngay; slide trước (lớp chuyển cảnh) giữ thêm 1 s rồi thả
            evict_slide_imgs(&app_h, &keep_slides(&app_h, Some(prev as usize)));
            let weak_ev = app_h.as_weak();
            let gen = NAV_GEN.with(|n| { n.set(n.get() + 1); n.get() });
            slint::Timer::single_shot(std::time::Duration::from_millis(1000), move || {
                // lật tiếp trong lúc chờ ⇒ để lần lật sau lo (tránh thả nhầm lớp đang chuyển cảnh)
                if NAV_GEN.with(|n| n.get()) != gen { return; }
                if let Some(a) = weak_ev.upgrade() { evict_slide_imgs(&a, &keep_slides(&a, None)); }
            });
            // M8: bitmap cho transition Cube — pre-render cả 2 slide (stale theo
            // HIST.changes) để warp sẵn sàng TỪ khung đầu của lần flip kế tiếp.
            // UX đợt 3: chỉ dựng khi transition == "cube" — chuyển cảnh khác (Trượt/
            // Zoom/Fade) KHÔNG dùng bitmap cube ⇒ mỗi flip bắn 2 luồng compose (nạp
            // lại PDF nguồn + render 2 slide) là lãng phí CPU 4 lõi, làm UI trượt
            // scheduler (bộ đo ghi đứng 86-170 ms trong Present).
            if app_h.global::<App>().get_transition() == "cube" {
                cube_request_cache(&app_h, prev as usize);
                cube_request_cache(&app_h, cur as usize);
            }
        });
    }

    {
        let app_h = app.clone_strong();
        app.global::<App>().on_add_slide(move || {
            // L4-03: tạo slide là một bước Hoàn tác/Làm lại như mọi thao tác khác
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut h.borrow_mut());
                    proj.slides.push(Default::default());
                })
            });
            sync_slide_count(&app_h);
            let n = SLIDE_MODELS.with(|sm| sm.borrow().len()) as i32;
            app_h.global::<Nav>().invoke_go(n - 1, 1);
        });
    }

    {
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        let initial_fill = Rc::new(Cell::new(false));
        app.global::<App>().on_doc_opened(move || {
            let g = app_h.global::<App>();
            // % khung hiển thị tính NGAY khi mở tài liệu (không đợi lần nav đầu)
            {
                let cvw = app_h.get_probe_stage_w().max(1.0);
                let rw = g.get_res_w().max(1) as f32;
                g.set_frame_pct((cvw / rw * 100.0).round() as i32);
            }
            let n = g.get_page_count();
            let aspects = g.get_page_aspects();
            for i in 0..n {
                let a = aspects.row_data(i as usize).unwrap_or(1.414);
                let h = (THUMB_W as f32 / a) as u32 + 4;
                renderer.request(i as u32, THUMB_W, h, token_thumb(i as u32));
            }
            // (nghiệm thu vòng 4) KHÔNG còn scene mồi: mở bộ thật => slide 1 trống
            // có vùng thả hướng dẫn; người dùng tự kéo bản vẽ cần trình bày.
            let _ = (&initial_fill, n);
        });
    }

    // ================= M2: thao tác PlacedPage =================
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_gesture_begin(move |id| {
            let _slow = scopeguard_log(std::time::Instant::now(), t0, "gesture_begin".into());
            GEST_ACTIVE.with(|g| g.set(true));
            tr_render::set_quiet(true);
            eprintln!("[drag] start id={} t={}", id, t0.elapsed().as_micros());
            PROJECT.with(|p| {
                HIST.with(|h| {
                    GEST_ORIG.with(|g| {
                        CANCEL_SNAP.with(|c| CANCEL_DIRTY.with(|d| {
                            let cur = app_h.global::<Nav>().get_cur() as usize;
                            let proj = p.borrow();
                            let mut proj = proj.as_ref().unwrap().borrow_mut();
                            proj.begin_op(&mut h.borrow_mut());
                            *c.borrow_mut() = Some(proj.snapshot());
                            d.set(false);
                            let orig = proj.find(cur, id as u64).cloned();
                            *g.borrow_mut() = orig;
                        }));
                    });
                });
            });
        });
    }
    {
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        app.global::<App>().on_gesture_end(move || {
            let _slow = scopeguard_log(std::time::Instant::now(), t0, "gesture_end".into());
            GEST_ACTIVE.with(|g| g.set(false));
            tr_render::set_quiet(false);
            eprintln!("[drag] end t={}", t0.elapsed().as_micros());
            live_commit(&app_h); // UX A4: ghi row 1 lần (trong cử chỉ chỉ đi qua App.live-it)
            let cur = app_h.global::<Nav>().get_cur() as usize;
            let orig = GEST_ORIG.with(|g| g.borrow_mut().take());
            let committed = PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    let c = proj.commit_op(&mut hist);
                    if c {
                        CANCEL_DIRTY.with(|d| d.set(true));
                    }
                    c
                })
            });
            if committed {
                if let Some(o) = orig {
                    let cur_item = PROJECT.with(|p| {
                        let proj = p.borrow();
                        let rp = proj.as_ref().unwrap();
                        let rp = rp.borrow();
                        rp.find(cur, o.id).cloned()
                    });
                    if let Some(it) = cur_item {
                        // crop/aspect/w đổi -> render lại ảnh (vùng hiển thị mới)
                        if it.crop != o.crop || it.aspect != o.aspect || (it.w - o.w).abs() > 0.01 {
                            let g = app_h.global::<App>();
                            let basis = render_basis(&app_h);
                            request_item_render(&app_h, cur, &it, basis);
                            let _ = &g;
                        }
                    }
                }
            }
            let _ = &renderer;
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_move(move |id, dx, dy| {
            eprintln!("[M2] move-rel id={} dx={:.1} dy={:.1}", id, dx, dy);
            let cur = app_h.global::<Nav>().get_cur() as usize;
            let (nx, ny) = PROJECT.with(|p| {
                let proj = p.borrow();
                let mut proj = proj.as_ref().unwrap().borrow_mut();
                if proj.find(cur, id as u64).is_some() {
                    HIST.with(|h| NUDGE_LAST.with(|l| proj.push_nudge(&mut h.borrow_mut(), id as u64, &mut l.borrow_mut())));
                }
                if proj.move_item(cur, id as u64, dx, dy) {
                    let it = proj.find(cur, id as u64).unwrap();
                    (it.x, it.y)
                } else {
                    (0.0, 0.0)
                }
            });
            update_item_row(cur, id as u64, |it| {
                it.x = nx;
                it.y = ny;
            });
            let _ = &app_h;
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_scale(move |id, w| {
            scale_common(&app_h, id, Some(w), None);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_move_at(move |id, x, y| {
            let cur = app_h.global::<Nav>().get_cur() as usize;
            let (nx, ny) = PROJECT.with(|p| {
                let proj = p.borrow();
                let mut proj = proj.as_ref().unwrap().borrow_mut();
                if proj.move_item_at(cur, id as u64, x, y) {
                    let it = proj.find(cur, id as u64).unwrap();
                    (it.x, it.y)
                } else {
                    (0.0, 0.0)
                }
            });
            live_item(&app_h, cur, id as u64, |it| {
                it.x = nx;
                it.y = ny;
            });
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_scale_free(move |id, w, aspect| {
            scale_common(&app_h, id, Some(w), Some(aspect));
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_crop_delta(move |id, edge, dx, dy| {
            eprintln!("[M2] crop-delta id={} edge={} dx={:.1} dy={:.1}", id, edge, dx, dy);
            let cur = app_h.global::<Nav>().get_cur() as usize;
            let orig = GEST_ORIG.with(|g| g.borrow().clone());
            let Some(o) = orig else { return };
            let page_aspect = app_h
                .global::<App>()
                .get_page_aspects()
                .row_data(o.page as usize)
                .unwrap_or(1.414);
            let cl0 = o.crop.left;
            let cr0 = o.crop.right;
            let ct0 = o.crop.top;
            let cb0 = o.crop.bottom;
            let vw0 = (1.0 - cl0 - cr0).max(0.05);
            let vh0 = (1.0 - ct0 - cb0).max(0.05);
            let w0 = o.w;
            let x0 = o.x;
            let y0 = o.y;
            let h0 = w0 / o.aspect;
            // dy tới bằng % CHIỀU CAO canvas, h0 bằng % CHIỀU RỘNG canvas
            // => phải chia slide aspect (cv-h = cv-w/slide_aspect) trước khi đổi cb/ct
            let sa = app_h.global::<App>().get_res_w() as f32
                / app_h.global::<App>().get_res_h() as f32;
            let cc = |v: f32| v.clamp(0.0, 0.8);
            let (mut cl, mut cr, mut ct, mut cb) = (cl0, cr0, ct0, cb0);
            match edge {
                0 => cl = cc(cl0 + dx / w0 * vw0),
                1 => cr = cc(cr0 - dx / w0 * vw0),
                2 => ct = cc(ct0 + dy / h0 * vh0 / sa),
                3 => cb = cc(cb0 - dy / h0 * vh0 / sa),
                4 => {
                    cl = cc(cl0 + dx / w0 * vw0);
                    ct = cc(ct0 + dy / h0 * vh0 / sa);
                }
                5 => {
                    cr = cc(cr0 - dx / w0 * vw0);
                    ct = cc(ct0 + dy / h0 * vh0 / sa);
                }
                6 => {
                    cl = cc(cl0 + dx / w0 * vw0);
                    cb = cc(cb0 - dy / h0 * vh0 / sa);
                }
                _ => {
                    cr = cc(cr0 - dx / w0 * vw0);
                    cb = cc(cb0 - dy / h0 * vh0 / sa);
                }
            }
            let vw = (1.0 - cl - cr).max(0.05);
            let vh = (1.0 - ct - cb).max(0.05);
            let (mut w, mut x, mut y) = (w0, x0, y0);
            if edge == 1 || edge == 5 || edge == 7 {
                // cắt từ phải: mép trái đứng yên
                w = w0 * (1.0 - cl0 - cr) / vw0;
            } else if edge == 0 || edge == 4 || edge == 6 {
                // cắt từ trái: mép phải đứng yên, x dồn theo
                w = w0 * (1.0 - cl - cr0) / vw0;
                x = x0 + (w0 - w);
            }
            if edge == 2 || edge == 4 || edge == 5 {
                // cắt từ trên: mép dưới đứng yên, y dồn theo (y theo % chiều cao canvas
                // => nhân slide aspect, chia vh0 để ra đúng px dịch của item)
                y = y0 + (ct - ct0) / vh0 * h0 * sa;
            }
            // cắt từ dưới (3/6/7): y giữ nguyên, khung co theo aspect mới
            let aspect = page_aspect * vw / vh;
            PROJECT.with(|p| {
                p.borrow()
                    .as_ref()
                    .unwrap()
                    .borrow_mut()
                    .set_item(cur, id as u64, |it| {
                        it.crop = Crop { left: cl, right: cr, top: ct, bottom: cb };
                        it.w = w.clamp(6.0, 120.0);
                        it.x = tr_core::clamp_pos(x);
                        it.y = tr_core::clamp_pos(y);
                        it.aspect = aspect;
                    });
            });
            live_item(&app_h, cur, id as u64, |it| {
                it.cl = cl;
                it.cr = cr;
                it.ct = ct;
                it.cb = cb;
                it.w = w.clamp(6.0, 120.0);
                it.x = tr_core::clamp_pos(x);
                it.y = tr_core::clamp_pos(y);
                it.aspect = aspect;
            });
            let _ = &app_h;
        });
    }
    {
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        app.global::<App>().on_item_delete(move |id| {
            let cur = app_h.global::<Nav>().get_cur() as usize;
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut hist);
                    proj.remove_item(cur, id as u64);
                })
            });
            app_h.global::<App>().set_sel_id(-1);
            rebuild_slide_model(&app_h, cur);
            update_pages_used(&app_h);   // L21-1 (đồng bộ thẻ n/6 khi xoá item)
            let _ = &renderer;
        });
    }
    {
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        app.global::<App>().on_item_duplicate(move |id| {
            let cur = app_h.global::<Nav>().get_cur() as usize;
            // L38-1: bản nhân bản thừa hưởng ảnh của bản gốc NGAY (trước đây tag=0
            // ⇒ giấy trắng ~0,5 s chờ render lại dù cùng khổ/cùng trang)
            let src_img = SLIDE_MODELS.with(|sm| {
                let sm = sm.borrow();
                sm.get(cur).and_then(|m| {
                    (0..m.row_count()).filter_map(|r| m.row_data(r)).find(|it| it.id == id as i32).map(|it| it.img)
                })
            });
            let new_id = PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut hist);
                    proj.duplicate_item(cur, id as u64)
                })
            });
            if let Some(nid) = new_id {
                rebuild_slide_model(&app_h, cur);
                if let Some(img) = src_img {
                    update_item_row(cur, nid, |it| {
                        if it.tag == 0 {
                            it.img = img.clone();
                            it.tag = 1;
                        }
                    });
                }
                update_pages_used(&app_h);   // L21-1 (đồng bộ thẻ n/6 khi nhân bản)
                app_h.global::<App>().set_sel_id(nid as i32);
                let it = PROJECT.with(|p| {
                    let proj = p.borrow();
                    let rp = proj.as_ref().unwrap();
                    let rp = rp.borrow();
                    rp.find(cur, nid).cloned()
                });
                if let Some(it) = it {
                    let _g = app_h.global::<App>();
                    request_item_render(&app_h, cur, &it, render_basis(&app_h));
                }
            }
            let _ = &renderer;
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_front(move |id| {
            let cur = app_h.global::<Nav>().get_cur() as usize;
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut hist);
                    proj.reorder(cur, id as u64, true);
                })
            });
            rebuild_slide_model(&app_h, cur);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_back(move |id| {
            let cur = app_h.global::<Nav>().get_cur() as usize;
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut hist);
                    proj.reorder(cur, id as u64, false);
                })
            });
            rebuild_slide_model(&app_h, cur);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_item_reset_crop(move |id| {
            let cur = app_h.global::<Nav>().get_cur() as usize;
            let page_aspect = PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut hist);
                    let page = proj.find(cur, id as u64).map(|i| i.page);
                    let pa = page
                        .and_then(|pg| {
                            app_h.global::<App>().get_page_aspects().row_data(pg as usize)
                        })
                        .unwrap_or(1.414);
                    let sa = app_h.global::<App>().get_res_w() as f32
                        / app_h.global::<App>().get_res_h() as f32;
                    proj.set_item(cur, id as u64, |it| {
                        // reset = trả về NGUYÊN trang ở cùng tỉ lệ hiển thị: khung phóng
                        // ra 1/vw (1/vh theo phương dọc), mép trái/trên lùi về gốc trang
                        let vw = (1.0 - it.crop.left - it.crop.right).max(0.05);
                        let pw = it.w / vw;
                        it.x = tr_core::clamp_pos(it.x - it.crop.left * pw);
                        it.y = tr_core::clamp_pos(it.y - it.crop.top * pw * sa / pa);
                        it.w = pw.clamp(6.0, 120.0);
                        it.crop = Crop::default();
                        it.aspect = pa;
                    });
                    pa
                })
            });
            rebuild_slide_model(&app_h, cur);
            let it = PROJECT.with(|p| {
                let proj = p.borrow();
                let rp = proj.as_ref().unwrap();
                let rp = rp.borrow();
                rp.find(cur, id as u64).cloned()
            });
            if let Some(it) = it {
                request_item_render(&app_h, cur, &it, render_basis(&app_h));
            }
            let _ = page_aspect;
        });
    }

    {
        // ---- M3: ve markup + eraser + text/note
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_begin(move |tool, x, y| {
            flush_pending_text(&app_h);
            let cur = nav_cur();
            let g = app_h.global::<App>();
            let toolname = match tool {
                0 => "pen", 1 => "hi", 2 => "line", 3 => "arrow", 4 => "rect",
                5 => "ellipse", 6 => "cloud", 7 => "text", 8 => "note", 9 => "eraser",
                _ => "select",
            };
            if toolname == "text" {
                // Chữ rỗng cũ bị bỏ TRƯỚC begin_op ⇒ snapshot trước không chứa dấu rỗng (Ctrl+Z không hiện lại)
                PROJECT.with(|p| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    if proj.remove_empty_text_marks(cur) {
                        HIST.with(|h| proj.drop_noop_undo(&mut h.borrow_mut()));
                    }
                });
            }
            HIST.with(|h| {
                PROJECT.with(|p| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.begin_op(&mut h.borrow_mut());
                });
            });
            if toolname == "eraser" {
                ERASE_ACTIVE.with(|e| e.set(true));
                ERASE_LAST.with(|l| l.set((x, y)));
                // xoa mark duoi con tro (session xoa chia 1 undo entry: begin o day, commit o mark-end)
                let hit = PROJECT.with(|p| {
                    let proj = p.borrow();
                    let rp = proj.as_ref().unwrap();
                    let rp = rp.borrow();
                    rp.mark_at(cur, x, y)
                });
                if let Some(id) = hit {
                    PROJECT.with(|p| {
                        let proj = p.borrow();
                        let mut proj = proj.as_ref().unwrap().borrow_mut();
                        proj.remove_mark(cur, id);
                    });
                    if g.get_msel_id() == id as i32 {
                        g.set_msel_id(-1);
                        g.set_props_open(false);
                    }
                    rebuild_marks(&app_h, cur);
                }
                return;
            }
            let kind = tr_core::markup::kind_from_name(toolname);
            if let Some(k) = kind {
                let mut m = tr_core::markup::Mark {
                    kind: k,
                    color: prop_color(g.get_mark_color()),
                    width: g.get_mark_width().clamp(1.0, 20.0),
                    opacity: g.get_mark_opacity().clamp(0.1, 1.0),
                    fill: g.get_mark_fill(),
                    fill_color: prop_color(g.get_mark_fill_color()),
                    dash: g.get_mark_dash().clamp(0, 2) as u8,
                    arrows: g.get_mark_arrows().clamp(0, 2) as u8,
                    radius: g.get_mark_radius().clamp(0.05, 0.5),
                    font_size: g.get_mark_font().clamp(8.0, 96.0),
                    bold: g.get_mark_bold(),
                    ..Default::default()
                };
                if k == tr_core::markup::Kind::Highlighter {
                    // Tô sáng phải KHÁC Bút: nét dày + trong mờ (trước đây giống hệt Bút ⇒ người dùng tưởng nút hỏng)
                    m.width = (m.width * 4.0).clamp(10.0, 20.0);
                    m.opacity = m.opacity.min(0.4);
                }
                m.pts.push([x, y]);
                if !matches!(k, tr_core::markup::Kind::Pen | tr_core::markup::Kind::Highlighter) {
                    m.pts.push([x, y]); // loai 2 diem: diem cuoi se theo chuot
                }
                if m.is_text_kind() {
                    m.pts.push([x + 24.0, y + 8.0]);
                    let id = PROJECT.with(|p| {
                        let proj = p.borrow();
                        let mut proj = proj.as_ref().unwrap().borrow_mut();
                        proj.remove_empty_text_marks(cur); // đặt Chữ mới khi Chữ trước còn rỗng ⇒ bỏ cái rỗng, không để dấu vô hình
                        proj.add_mark(cur, m.clone())
                    });
                    eprintln!("[M3] text/note id={} at {:.1},{:.1}", id, x, y);
                    g.set_msel_id(id as i32);
                    g.set_props_open(true);
                    // mark mới = chữ trống — không kế thừa props-text của mark cũ
                    // (bug 21/10: tạo note thứ 2 hiện lại chữ note 1 trong ô soạn)
                    g.set_props_text("".into());
                    HIST.with(|h| {
                        PROJECT.with(|p| {
                            let proj = p.borrow();
                            let mut proj = proj.as_ref().unwrap().borrow_mut();
                            proj.commit_op(&mut h.borrow_mut());
                        });
                    });
                    rebuild_marks(&app_h, cur);
                } else {
                    // UX 25/10: Bút không ra nét trên Windows — log 2 đầu (begin/end)
                    // để truy sự kiện qua app_err.log của bộ đo
                    eprintln!("[M3] begin tool={toolname} at {x:.1},{y:.1}");
                    let it = draft_item(&m, &app_h);
                    MARK_DRAFT.with(|d| *d.borrow_mut() = Some(m));
                    g.set_drawing(true);
                    g.set_draft(it);
                }
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_move(move |x, y| {
            if app_h.global::<App>().get_tool() == "eraser" {
                if !ERASE_ACTIVE.with(|e| e.get()) { return; } // chưa nhấn chuột: rê không được xoá
                let cur = nav_cur();
                let (px, py) = ERASE_LAST.with(|l| l.replace((x, y)));
                let n = (((x - px).abs().max((y - py).abs())) / 0.4).ceil().clamp(1.0, 400.0) as usize;
                let mut xoa = false;
                for i in 1..=n {
                    let t = i as f32 / n as f32;
                    let (sx, sy) = (px + (x - px) * t, py + (y - py) * t);
                    let hit = PROJECT.with(|p| {
                        let proj = p.borrow();
                        let rp = proj.as_ref().unwrap();
                        let rp = rp.borrow();
                        rp.mark_at(cur, sx, sy)
                    });
                    if let Some(id) = hit {
                        PROJECT.with(|p| {
                            let proj = p.borrow();
                            let mut proj = proj.as_ref().unwrap().borrow_mut();
                            proj.remove_mark(cur, id);
                        });
                        xoa = true;
                    }
                }
                if xoa { rebuild_marks(&app_h, cur); }
                return;
            }
            MARK_DRAFT.with(|d| {
                let mut d = d.borrow_mut();
                if let Some(m) = d.as_mut() {
                    let push = matches!(
                        m.kind,
                        tr_core::markup::Kind::Pen | tr_core::markup::Kind::Highlighter
                    );
                    if push {
                        let last = *m.pts.last().unwrap();
                        let dx = (x - last[0]) * 8.74;
                        let dy = (y - last[1]) * 4.88;
                        if dx * dx + dy * dy > 4.0 {
                            m.pts.push([x, y]);
                        }
                    } else if m.pts.len() >= 1 {
                        m.pts[1] = [x, y];
                    }
                    let it = draft_item(m, &app_h);
                    app_h.global::<App>().set_draft(it);
                }
            });
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_end(move || {
            let cur = nav_cur();
            if app_h.global::<App>().get_tool() == "eraser" {
                ERASE_ACTIVE.with(|e| e.set(false));
                PROJECT.with(|p| {
                    HIST.with(|h| {
                        let proj = p.borrow();
                        let mut proj = proj.as_ref().unwrap().borrow_mut();
                        proj.commit_op(&mut h.borrow_mut());
                    });
                });
                rebuild_marks(&app_h, cur);
                return;
            }
            let m = MARK_DRAFT.with(|d| d.borrow_mut().take());
            app_h.global::<App>().set_drawing(false);
            if let Some(m) = m {
                // bấm không kéo với Đường/Mũi tên/Khung/Elip/Mây ⇒ hình dài ~0 (chấm đỏ + số thứ tự mồ côi) — bỏ như Bút bấm 1 điểm
                let dot = !matches!(m.kind, tr_core::markup::Kind::Pen | tr_core::markup::Kind::Highlighter)
                    && m.pts.len() >= 2
                    && ((m.pts[1][0] - m.pts[0][0]) * 8.74).powi(2) + ((m.pts[1][1] - m.pts[0][1]) * 4.88).powi(2) < 64.0;
                if m.pts.len() >= 2 && !dot {
                    eprintln!("[M3] end commit pts={}", m.pts.len());
                    PROJECT.with(|p| {
                        let proj = p.borrow();
                        let mut proj = proj.as_ref().unwrap().borrow_mut();
                        proj.add_mark(cur, m);
                        HIST.with(|h| {
                            proj.commit_op(&mut h.borrow_mut());
                        });
                    });
                    rebuild_marks(&app_h, cur);
                } else {
                    HIST.with(|h| {
                        PROJECT.with(|p| {
                            let proj = p.borrow();
                            let mut proj = proj.as_ref().unwrap().borrow_mut();
                            proj.take_pending(&mut h.borrow_mut());
                        });
                    });
                }
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_erase(move |x, y| {
            let cur = nav_cur();
            let hit = PROJECT.with(|p| {
                let proj = p.borrow();
                let rp = proj.as_ref().unwrap();
                let rp = rp.borrow();
                rp.mark_at(cur, x, y)
            });
            if let Some(id) = hit {
                PROJECT.with(|p| {
                    HIST.with(|h| {
                        let proj = p.borrow();
                        let mut proj = proj.as_ref().unwrap().borrow_mut();
                        proj.push_op(&mut h.borrow_mut());
                        proj.remove_mark(cur, id);
                    });
                });
                if app_h.global::<App>().get_msel_id() == id as i32 {
                    app_h.global::<App>().set_msel_id(-1);
                    app_h.global::<App>().set_props_open(false);
                }
                rebuild_marks(&app_h, cur);
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_select(move |id| {
            flush_pending_text(&app_h);
            let cur = nav_cur();
            eprintln!("[M3] select id={}", id);
            // 🔴 L27-1: bỏ chọn (id < 0) — xoá mark Chữ RỖNG trên slide hiện hành
            // (tạo rồi bỏ mặc không gõ ⇒ item vô hình chiếm GHI CHÚ + lưu .pdfsl)
            if id < 0 {
                let removed = PROJECT.with(|p| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    let r = proj.remove_empty_text_marks(cur);
                    if r { HIST.with(|h| proj.drop_noop_undo(&mut h.borrow_mut())); }
                    r
                });
                if removed {
                    rebuild_marks(&app_h, cur);
                }
            }
            if id >= 0 { app_h.global::<App>().set_sel_id(-1); }   // chọn nét ⇒ bỏ chọn bản vẽ (trước: 2 bảng nổi chồng nhau)
            app_h.global::<App>().set_msel_id(id);
            app_h.global::<App>().set_props_open(id >= 0);
            if id >= 0 {
                let g = app_h.global::<App>();
                PROJECT.with(|p| {
                    let proj = p.borrow();
                    let rp = proj.as_ref().unwrap();
                    let rp = rp.borrow();
                    if let Some(m) = rp.find_mark(cur, id as u64) {
                        MARK_SEL_ORIG.with(|o| *o.borrow_mut() = Some(m.clone()));
                        g.set_mark_color(slint::Color::from_argb_u8( // bb-ok: mau markup nguoi dung chon
                            255,
                            (m.color[0] * 255.0) as u8,
                            (m.color[1] * 255.0) as u8,
                            (m.color[2] * 255.0) as u8,
                        ));
                        g.set_mark_width(m.width);
                        g.set_mark_opacity(m.opacity);
                        g.set_mark_fill(m.fill);
                        g.set_mark_fill_color(slint::Color::from_argb_u8( // bb-ok: mau markup nguoi dung chon
                            255,
                            (m.fill_color[0] * 255.0) as u8,
                            (m.fill_color[1] * 255.0) as u8,
                            (m.fill_color[2] * 255.0) as u8,
                        ));
                        g.set_mark_dash(m.dash as i32);
                        g.set_mark_arrows(m.arrows as i32);
                        g.set_mark_radius(m.radius);
                        g.set_mark_font(m.font_size);
                        g.set_mark_bold(m.bold);
                        g.set_props_text(m.text.clone().into());
                    }
                });
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_move_at(move |id, dx, dy| {
            let cur = nav_cur();
            if id < 0 { return; }
            let orig = MARK_SEL_ORIG.with(|o| o.borrow().clone());
            if let Some(o) = orig {
                PROJECT.with(|p| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.set_mark(cur, id as u64, |m| {
                        m.pts = o.pts.iter().map(|p| [p[0] + dx, p[1] + dy]).collect();
                    });
                });
                update_mark_row(&app_h, cur, id as i64);
            }
        });
    }
    {
        let _app_h = app.clone_strong();
        app.global::<App>().on_mark_begin_drag(move |id| {
            let cur = nav_cur();
            eprintln!("[M3] begin-drag id={}", id);
            if id < 0 { return; }
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.begin_op(&mut h.borrow_mut());
                    if let Some(m) = proj.find_mark(cur, id as u64) {
                        MARK_SEL_ORIG.with(|o| *o.borrow_mut() = Some(m.clone()));
                    }
                });
            });
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_end_drag(move || {
            let cur = nav_cur();
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.commit_op(&mut h.borrow_mut());
                });
            });
            rebuild_marks(&app_h, cur);
        });
    }
    {
        // dải trang cuộn ⇒ pool thumbnail cấp trang GẦN tâm khung nhìn trước (ô 144 + khoảng 24 px)
        let app_s = app.clone_strong();
        app.global::<App>().on_strip_scrolled(move |x| {
            let c = ((-x + app_s.get_probe_strip_w() / 2.0) / 168.0).max(0.0) as u32;
            tr_render::prioritize_thumbs(c);
        });
        // Chữ đo bằng px nhưng hộp lưu theo %: khung slide đổi cỡ (thu cửa sổ, hoặc mở tệp trước khi bố cục xong) ⇒ dựng lại hộp
        let app_h = app.clone_strong();
        let last = Cell::new((0.0f32, 0.0f32));
        app.global::<App>().on_stage_resized(move || {
            let sz = (app_h.get_probe_stage_w(), app_h.get_probe_stage_h());
            if sz == last.get() || sz.0 < 1.0 || sz.1 < 1.0 { return; }
            last.set(sz);
            let g = app_h.global::<App>();
            if g.get_mdrag() || g.get_drawing() { return; }
            refresh_item_renders(&app_h); // set_vec giữa cử chỉ làm chết TouchArea đang kéo
            let cur = nav_cur();
            if PROJECT.with(|p| p.borrow().as_ref().is_some_and(|rp| cur < rp.borrow().slides.len())) {
                rebuild_marks(&app_h, cur);
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_apply_props(move |id| {
            let cur = nav_cur();
            eprintln!("[M3] apply-props id={} fill={}", id, app_h.global::<App>().get_mark_fill());
            if id < 0 { return; }
            let g = app_h.global::<App>();
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    // Chữ/Ghi chú rỗng nhận nội dung lần đầu = cùng 1 bước undo với lúc đặt (không để bước giữa có dấu rỗng;
                    // trước đây Ghi chú tốn 2 mục lịch sử cho 1 lần Ctrl+Z ⇒ độ sâu hiệu dụng <100 bước)
                    let first_text = !g.get_props_text().is_empty()
                        && proj.find_mark(cur, id as u64).is_some_and(|m| matches!(m.kind, tr_core::markup::Kind::Text | tr_core::markup::Kind::Note) && m.text.is_empty());
                    if !first_text { proj.push_op(&mut h.borrow_mut()); }
                    proj.set_mark(cur, id as u64, |m| {
                        m.color = prop_color(g.get_mark_color());
                        m.width = g.get_mark_width().clamp(1.0, 20.0);
                        m.opacity = g.get_mark_opacity().clamp(0.1, 1.0);
                        m.fill = g.get_mark_fill();
                        m.fill_color = prop_color(g.get_mark_fill_color());
                        m.dash = g.get_mark_dash().clamp(0, 2) as u8;
                        m.arrows = g.get_mark_arrows().clamp(0, 2) as u8;
                        m.radius = g.get_mark_radius().clamp(0.05, 0.5);
                        m.font_size = g.get_mark_font().clamp(8.0, 96.0);
                        m.bold = g.get_mark_bold();
                        let t = g.get_props_text();
                        if !t.is_empty() {
                            m.text = t.to_string();
                        }
                        // 🔴 L24-4: hộp Chữ snap theo nội dung + đệm 4px (trước đây
                        // giữ hộp lúc kéo ≈ 3× bề rộng chữ thật)
                        if matches!(m.kind, tr_core::markup::Kind::Text) && !m.text.is_empty() {
                            let cvw = app_h.get_probe_stage_w().max(1.0);
                            let cvh = app_h.get_probe_stage_h().max(1.0);
                            let ks = cvw / 1920.0;
                            let fs = (m.font_size * ks).max(6.0);
                            let w_px = measure_text_width(&m.text, fs, m.bold) + 8.0 * ks;
                            let h_px = fs * 1.35 + 8.0 * ks;
                            let (x0, y0) = (m.pts[0][0], m.pts[0][1]);
                            let w_pct = (w_px / cvw * 100.0).clamp(2.0, 95.0);
                            let h_pct = (h_px / cvh * 100.0).clamp(1.0, 95.0);
                            m.pts = vec![[x0, y0], [x0 + w_pct, y0 + h_pct]];
                        }
                        // L4-04: tờ Ghi chú cao theo số dòng đã ngắt (không cắt "tầng…"); chỉ nở thêm, không thu
                        if matches!(m.kind, tr_core::markup::Kind::Note) && !m.text.is_empty() {
                            let cvw = app_h.get_probe_stage_w().max(1.0);
                            let cvh = app_h.get_probe_stage_h().max(1.0);
                            let (bx, by, bw, bh) = tr_core::markup::mark_bbox(m);
                            let ks = cvw / 1920.0;
                            let fs = (m.font_size * ks).max(6.0);
                            let inner = (bw / 100.0 * cvw - 12.0 * ks).max(20.0 * ks);
                            let n = wrapped_line_count(&m.text, fs, m.bold, inner) as f32;
                            let need = (n * fs * 1.35 + 12.0 * ks) / cvh * 100.0;
                            let h_pct = bh.max(need).min(100.0 - by);
                            m.pts = vec![[bx, by], [bx + bw, by + h_pct]];
                        }
                    });
                });
            });
            rebuild_marks(&app_h, cur);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_hex(move |hex| {
            let g = app_h.global::<App>();
            let t = hex.trim().trim_start_matches('#').to_string();
            if t.len() == 6 {
                let v = u32::from_str_radix(&t, 16).unwrap_or(0xFF0000); // bb-ok: mau mac dinh markup
                g.set_mark_color(slint::Color::from_argb_u8( // bb-ok: mau markup nguoi dung chon
                    255,
                    ((v >> 16) & 0xFF) as u8,
                    ((v >> 8) & 0xFF) as u8,
                    (v & 0xFF) as u8,
                ));
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_delete(move |id| {
            let cur = nav_cur();
            if id < 0 { return; }
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut h.borrow_mut());
                    proj.remove_mark(cur, id as u64);
                });
            });
            app_h.global::<App>().set_msel_id(-1);
            app_h.global::<App>().set_props_open(false);
            rebuild_marks(&app_h, cur);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_dup(move |id| {
            let cur = nav_cur();
            if id < 0 { return; }
            let nid = PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut h.borrow_mut());
                    let m = proj.find_mark(cur, id as u64).cloned();
                    m.map(|mut m| {
                        for p in m.pts.iter_mut() {
                            p[0] += 4.0;
                            p[1] += 4.0;
                        }
                        proj.add_mark(cur, m)
                    })
                })
            });
            if let Some(nid) = nid {
                app_h.global::<App>().set_msel_id(nid as i32);
                rebuild_marks(&app_h, cur);
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_front(move |id| {
            let cur = nav_cur();
            if id < 0 { return; }
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut h.borrow_mut());
                    proj.mark_to_front(cur, id as u64);
                });
            });
            rebuild_marks(&app_h, cur);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_back(move |id| {
            let cur = nav_cur();
            if id < 0 { return; }
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut h.borrow_mut());
                    proj.mark_to_back(cur, id as u64);
                });
            });
            rebuild_marks(&app_h, cur);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_mark_clear(move || {
            let cur = nav_cur();
            PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.push_op(&mut h.borrow_mut());
                    proj.clear_marks(cur);
                });
            });
            app_h.global::<App>().set_msel_id(-1);
            app_h.global::<App>().set_props_open(false);
            rebuild_marks(&app_h, cur);
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_undo(move || {
            let changed = PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.undo(&mut hist)
                })
            });
            if changed {
                // L67-01: Ctrl+Z về bước «Ghi chú/Chữ vừa đặt, chưa có chữ» ⇒ bỏ luôn mark rỗng (không để khối vô hình/đỏ trơ), như khi bỏ chọn
                PROJECT.with(|p| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    if proj.remove_empty_text_marks(nav_cur()) {
                        HIST.with(|h| proj.drop_noop_undo(&mut h.borrow_mut()));
                    }
                });
                sync_slide_count(&app_h);
                let n = SLIDE_MODELS.with(|sm| sm.borrow().len());
                for i in 0..n {
                    rebuild_slide_model(&app_h, i);
                }
                let cur = nav_cur();
                keep_sel_after_history(&app_h, cur);
                app_h.global::<App>().set_msel_id(-1);
                app_h.global::<App>().set_props_open(false);
                rebuild_marks(&app_h, cur);
            }
        });
    }
    {
        let app_h = app.clone_strong();
        app.global::<App>().on_redo(move || {
            let changed = PROJECT.with(|p| {
                HIST.with(|h| {
                    let mut hist = h.borrow_mut();
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    proj.redo(&mut hist)
                })
            });
            if changed {
                sync_slide_count(&app_h);
                let n = SLIDE_MODELS.with(|sm| sm.borrow().len());
                for i in 0..n {
                    rebuild_slide_model(&app_h, i);
                }
                let cur = nav_cur();
                keep_sel_after_history(&app_h, cur);
                app_h.global::<App>().set_msel_id(-1);
                app_h.global::<App>().set_props_open(false);
                rebuild_marks(&app_h, cur);
            }
        });
    }
    {
        // Esc trong crop/gesture: trả item về trạng thái LÚC NHẤN, KHÔNG ghi undo.
        // Hai trường hợp: (1) đang giữ chuột — pending còn nguyên, restore pending;
        // (2) chuột ĐÃ nhả — gesture-end đã commit (pending rỗng, undo có đúng 1 entry
        // là snapshot trước gesture) => restore CANCEL_SNAP + pop entry đó ra khỏi undo.
        let app_h = app.clone_strong();
        app.global::<App>().on_gesture_cancel(move || {
            let mut restored = false;
            let snap = PROJECT.with(|p| {
                HIST.with(|h| {
                    let proj = p.borrow();
                    let mut proj = proj.as_ref().unwrap().borrow_mut();
                    if let Some(snap) = proj.take_pending(&mut h.borrow_mut()) {
                        restored = true;
                        return Some(snap);
                    }
                    let dirty = CANCEL_DIRTY.with(|d| d.replace(false));
                    if dirty {
                        if let Some(snap) = CANCEL_SNAP.with(|c| c.borrow_mut().take()) {
                            proj.drop_last_undo(&mut h.borrow_mut());
                            restored = true;
                            return Some(snap);
                        }
                    }
                    None
                })
            });
            if restored {
                if let Some(snap) = snap {
                    PROJECT.with(|p| {
                        p.borrow().as_ref().unwrap().borrow_mut().restore(snap);
                    });
                    let n = SLIDE_MODELS.with(|sm| sm.borrow().len());
                    for i in 0..n {
                        rebuild_slide_model(&app_h, i);
                    }
                }
            }
        });
    }
    {
        // Present bật/tắt -> fullscreen toàn màn hình đang chứa cửa sổ
        // (winit tự phủ đúng monitor chứa cửa sổ; thoát trả lại size/vị trí cũ)
        let app_h = app.clone_strong();
        app.global::<App>().on_present_changed(move |b| {
            let tp = std::time::Instant::now();
            // UX Present (Opus đợt 17): log [ev] CHỈ khi TR_PRES_DIAG=1 — trên máy đo Windows, 1,5 s
            // log [ev] sau khi vào Present trùng khớp khung 19–20 ms + mỗi sự kiện winit cách 13 ms
            // (hết log ⇒ 5,7 ms/khung) ⇒ khối vào Present 140 ms ⇒ dung_ui [53–69] (win_ux 1026_053837/054300/054450).
            if std::env::var_os("TR_PRES_DIAG").is_some() {
                PRES_DIAG.with(|d| d.set(Some(tp)));
            }
            PRES_TRACE.with(|t| *t.borrow_mut() = Some((tp, Vec::with_capacity(64))));
            app_h.window().set_fullscreen(b);
            let t_fs = tp.elapsed().as_micros() as f64 / 1000.0;
            if b {
                // 🔴 L24-3: vào Present phải XOÁ selection — viền xanh hộp chữ/item
                // còn vẽ trên màn trình chiếu nếu Chữ vừa tạo/đang chọn.
                flush_pending_text(&app_h);   // chữ gõ dở được chốt (như click ra ngoài), không mất khi bấm Trình chiếu
                app_h.global::<App>().set_msel_id(-1);
                app_h.global::<App>().set_props_open(false);
                app_h.global::<App>().set_sel_id(-1);
                set_warm_next(&app_h, app_h.global::<Nav>().get_cur() as usize);
            }
            let t_sel = tp.elapsed().as_micros() as f64 / 1000.0;
            refresh_item_renders(&app_h);
            presenter::on_present_changed(&app_h, b);
            let t_pr = tp.elapsed().as_micros() as f64 / 1000.0;
            // UX Present (Opus đợt 25): KHÔNG eprintln trong callback này — [ptrace] win_ux 1026_074602:
            // set_fullscreen+sel+presenter xong ở 2,7 ms nhưng dòng eprintln ngay sau đó mất 31 ms
            // (ra 18 → 50 ms khi thoát) ⇒ khối vào Present 90 ms ⇒ dung_ui [55]. Ghi đệm vào
            // PRES_TRACE, in gộp sau 400 ms.
            pres_trace(&format!("present t={}ms on={b} fs {t_fs:.1} sel {t_sel:.1} pres {t_pr:.1}", t0.elapsed().as_millis()));
            if !b {
                // 🔴 L22-1: trong Present stage đổi kích thước (toàn màn) nên
                // frame-pct tính lúc đó là sai và kéo dài sau khi thoát (65% → 93%
                // trong khi canvas không đổi). Tính lại sau khi winit trả lại kích
                // thước cửa sổ — 2 mốc cho chắc (layout có thể lệch 1-2 frame).
                for delay in [350u64, 800u64] {
                    let app1 = app_h.clone_strong();
                    let t = slint::Timer::default();
                    t.start(
                        slint::TimerMode::SingleShot,
                        std::time::Duration::from_millis(delay),
                        move || {
                            let g = app1.global::<App>();
                            let cvw = app1.get_probe_stage_w().max(1.0);
                            let rw = g.get_res_w().max(1) as f32;
                            g.set_frame_pct((cvw / rw * 100.0).round() as i32);
                            refresh_item_renders(&app1);
                        },
                    );
                    std::mem::forget(t);
                }
            }
        });
    }

    // ---- M1: viewer + độ phân giải
    {
        // mở viewer — đặt title từ label của trang + yêu cầu render
        let app_h = app.clone_strong();
        app.global::<App>().on_viewer_opened(move |page| {
            let g = app_h.global::<App>();
            let aspect = g
                .get_page_aspects()
                .row_data(page as usize)
                .unwrap_or(1.414);
            g.set_viewer_aspect(aspect);
            let title = get_thumb_model()
                .and_then(|tm| tm.row_data(page as usize))
                .map(|t| {
                    if t.title.is_empty() {
                        trf!("Trang {} · {}", page + 1, t.code)
                    } else {
                        trf!("Trang {} · {} {}", page + 1, t.code, t.title)
                    }
                })
                .unwrap_or_else(|| trf!("Trang PDF {}", page + 1));
            g.set_viewer_title(SharedString::from(title));
            VIEWER_SEQ.with(|s| s.set(s.get().wrapping_add(1)));
            VIEWER_BASE.with(|b| b.set(None)); // trang mới ⇒ bắt buộc xin lại ảnh nền
            g.set_viewer_region_img(Image::default());
            g.invoke_viewer_request();
        });
    }

    {
        // render lại trang trong viewer theo zoom hiện tại (nét theo mức zoom)
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        app.global::<App>().on_viewer_request(move || {
            let g = app_h.global::<App>();
            let zoom = g.get_viewer_zoom() as f32;
            let page = g.get_viewer_page();
            let aspect = g.get_page_aspects().row_data(page as usize).unwrap_or(1.414);
            // 1250 ≈ 0,86 × bề rộng cửa sổ chuẩn (đúng cỡ hiển thị, bỏ dư 20% cũ); nhân hệ số DPI để màn 150% vẫn nét.
            // Ảnh nền gửi GPU ≤4096 cả hai chiều (trang đứng A1 trước đây tới ~96 MB): upload texture lớn là nghi phạm khung ~50 ms khi zoom.
            let dpi = app_h.window().scale_factor().max(1.0);
            let mut w = ((1250.0 * zoom * dpi).ceil() as u32).clamp(200, VIEWER_BASE_MAX);
            if (w as f32 / aspect) as u32 > VIEWER_BASE_MAX { w = ((VIEWER_BASE_MAX as f32 * aspect) as u32).max(200); }
            let h = (w as f32 / aspect) as u32 + 4;
            // ảnh nền: chỉ xin lại khi (trang, cỡ) đổi — kéo (pan) ở zoom sâu không dựng lại cả trang.
            // Mỗi yêu cầu nền một số riêng: kết quả của yêu cầu cũ không được hiện/upload GPU, và
            // render nền bỏ qua yêu cầu cũ chưa chạy (zoom 8 nấc ⇒ trước đây 8 ảnh 5–47 MB lần lượt đứng UI)
            if VIEWER_BASE.with(|b| b.get()) != Some((page, w)) {
                VIEWER_BASE.with(|b| b.set(Some((page, w))));
                let seq = VIEWER_SEQ.with(|s| { s.set(s.get().wrapping_add(1)); s.get() }) & 0xFFFF_FFFF;
                tr_render::VIEWER_LATEST.store(seq, std::sync::atomic::Ordering::Relaxed);
                eprintln!("[viewer] t={}ms request seq={seq}", t0.elapsed().as_millis());
                renderer.request(page as u32, w, h, (VIEWER_TAG << 32) | seq);
            }
            // ZOOM SÂU: tờ hiển thị rộng hơn ảnh nền ⇒ dựng riêng VÙNG đang nhìn (tile 8K; vượt 150% so với đệm thì từ PDF gốc)
            let disp_px = g.get_viewer_disp_w() as f64 * dpi as f64;
            let (aw, ah) = (g.get_viewer_area_w() as f64, g.get_viewer_area_h() as f64);
            if disp_px > w as f64 * 1.05 && aw > 1.0 && ah > 1.0 {
                let (dw, dh) = (g.get_viewer_disp_w() as f64, g.get_viewer_disp_w() as f64 / aspect as f64);
                let (x0, y0) = ((aw - dw) / 2.0 + g.get_viewer_px() as f64, (ah - dh) / 2.0 + g.get_viewer_py() as f64);
                // phần tờ đang thấy + chừa 20% mỗi cạnh để kéo nhẹ không lộ ảnh mờ
                let span = |o: f64, d: f64, a: f64| {
                    let (v0, v1) = ((-o) / d, (a - o) / d);
                    let m = (v1 - v0).max(0.0) * 0.2;
                    ((v0 - m).clamp(0.0, 1.0), (v1 + m).clamp(0.0, 1.0))
                };
                let ((fx0, fx1), (fy0, fy1)) = (span(x0, dw, aw), span(y0, dh, ah));
                if fx1 > fx0 && fy1 > fy0 {
                    let mut ow = (((fx1 - fx0) * disp_px).round() as u32).clamp(8, 8192);
                    let mut oh = (((fy1 - fy0) * disp_px / aspect as f64).round() as u32).clamp(8, 8192);
                    // trần 16 MP (64 MB RGBA): cả tờ ở zoom lớn (ví dụ lúc zoom/đóng viewer, px/py chưa kịp chỉnh) từng xin 8192×5791 = 190 MB
                    // ⇒ WS 310 MB (S-SOL3-RAM). Vùng chỉ là ảnh phủ lên, GPU co giãn khi hiển thị.
                    let mp = ow as f64 * oh as f64;
                    if mp > 16.0e6 { let k = (16.0e6 / mp).sqrt(); ow = ((ow as f64 * k) as u32).max(8); oh = ((oh as f64 * k) as u32).max(8); }
                    let seq = REGION_SEQ.with(|s| { s.set(s.get().wrapping_add(1)); s.get() }) & 0xFFFF_FFFF;
                    tr_render::REGION_LATEST.store(seq, std::sync::atomic::Ordering::Relaxed);
                    renderer.request_region(page as u32, [fx0, fy0, fx1, fy1], ow, oh, (REGION_TAG << 32) | seq);
                }
            } else {
                REGION_SEQ.with(|s| s.set(s.get().wrapping_add(1)));
                tr_render::REGION_LATEST.store(REGION_SEQ.with(|s| s.get()) & 0xFFFF_FFFF, std::sync::atomic::Ordering::Relaxed);
                g.set_viewer_region_img(Image::default());
            }
        });
        // zoom liên tục (lăn chuột/±): chỉ dựng lại ảnh nét khi dừng ~220 ms; trong lúc đó GPU co giãn ảnh cũ
        let app_w = app.as_weak();
        let soon = slint::Timer::default();
        app.global::<App>().on_viewer_request_soon(move || {
            let app_w = app_w.clone();
            soon.start(slint::TimerMode::SingleShot, std::time::Duration::from_millis(220), move || {
                if let Some(a) = app_w.upgrade() { a.global::<App>().invoke_viewer_request(); }
            });
        });
    }

    {
        // đổi độ phân giải — đánh dấu tất cả item cần render lại, render ngay slide hiện tại
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        app.global::<App>().on_res_changed(move |_w, _h| {
            let g = app_h.global::<App>();
            let basis = render_basis(&app_h);
            RENDERED_BASIS.with(|c| c.set(basis));
            // label "Vừa khung · n%" theo độ phân giải mới (đỏ thông số cũ)
            {
                let cvw = app_h.get_probe_stage_w().max(1.0);
                let rw = g.get_res_w().max(1) as f32;
                g.set_frame_pct((cvw / rw * 100.0).round() as i32);
            }
            SLIDE_MODELS.with(|sm| {
                let sm = sm.borrow();
                for m in sm.iter() {
                    for row in 0..m.row_count() {
                        if let Some(mut it) = m.row_data(row) {
                            it.tag = 0; // giữ ảnh cũ hiển thị, đánh dấu render lại
                            m.set_row_data(row, it);
                        }
                    }
                }
                let cur = app_h.global::<Nav>().get_cur() as usize;
                let m = &sm[cur];
                for row in 0..m.row_count() {
                    if let Some(it) = m.row_data(row) {
                        let w_px = ((it.w / 100.0 * basis) as u32).clamp(64, 4096);
                        let h_px = (w_px as f32 / it.aspect) as u32 + 4;
                        renderer.request(
                            it.page as u32,
                            w_px,
                            h_px,
                            token_item(cur, it.id as u64),
                        );
                    }
                }
            });
        });
    }

    // ---- M4: Ken Burns — Present + bật KB: phóng 1..1.07 ping-pong ~14s + drift nhẹ
    {
        let app_h = app.clone_strong();
        let t0 = std::time::Instant::now();
        let timer = slint::Timer::default();
        KB_TIMER.with(|t| *t.borrow_mut() = Some(timer));
        KB_TIMER.with(|t| {
            t.borrow().as_ref().unwrap().start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(60),
            move || {
                let g = app_h.global::<App>();
                if !(g.get_present() && g.get_ken_burns()) {
                    if g.get_kb_scale() != 1.0 {
                        g.set_kb_scale(1.0);
                        g.set_kb_dx(0.0);
                    }
                    return;
                }
                let t = t0.elapsed().as_secs_f64();
                let phase = (t % 28.0) / 14.0; // qua lại 14s một chiều
                let p = if phase < 1.0 { phase } else { 2.0 - phase };
                let s = 1.0 + 0.07 * (1.0 - (p * std::f64::consts::PI).cos()) / 2.0;
                g.set_kb_scale(s as f32);
                g.set_kb_dx((2.0 * (t / 14.0 * std::f64::consts::PI).sin()) as f32);
            },
        );
        });
    }

    // ---- M4 §5: chrome Present hiện khi di chuột, tự ẩn sau 2s đứng im.
    // Poll GetCursorPos 150ms (chỉ Windows — nền khác giữ chrome luôn hiện, M6 bổ sung).
    // Không đụng cửa sổ (KHÔNG MoveWindow — wgpu panic).
    {
        let app_h = app.clone_strong();
        let timer = Rc::new(slint::Timer::default());
        let last = Rc::new(Cell::new((0i32, 0i32)));
        let deadline = Rc::new(Cell::new(None::<std::time::Instant>));
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(150),
            move || {
                let g = app_h.global::<App>();
                if !g.get_present() {
                    if !g.get_chrome_show() {
                        g.set_chrome_show(true);
                    }
                    deadline.set(None);
                    return;
                }
                let moved = cfg_windows_cursor_moved(&last);
                if moved {
                    deadline.set(Some(std::time::Instant::now() + std::time::Duration::from_secs(2)));
                    if !g.get_chrome_show() {
                        g.set_chrome_show(true);
                    }
                } else if let Some(d) = deadline.get() {
                    if std::time::Instant::now() >= d && g.get_chrome_show() {
                        g.set_chrome_show(false);
                    }
                } else {
                    // vừa vào Present: chrome hiện, bắt đầu hẹn 2s
                    deadline.set(Some(std::time::Instant::now() + std::time::Duration::from_secs(2)));
                }
            },
        );
        std::mem::forget(timer);
    }

    // ---- M4: đồng hồ chuyển cảnh — ghi tick-ms 16ms khi Present HOẶC trong 700ms
    // sau một lần lật slide. GHI property (không phải đọc) mới kéo wgpu render khi
    // idle (cơ chế giống Ken Burns timer); SlideLayer nội suy ph từ tick-ms.
    // last-nav + flip-tick được đặt trong on_nav_applied GỐC (đăng ký 2 lần = ghi đè).
    {
        let app_h = app.clone_strong();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(16),
            move || {
                let g = app_h.global::<App>();
                let active = g.get_present()
                    || LAST_NAV.with(|n| {
                        n.get().map(|t| t.elapsed().as_millis() < 700).unwrap_or(false)
                    });
                if active {
                    // tick-ms = ms WALL TIME kể từ lần nav gần nhất (LAST_NAV) — ph
                    // luôn hoàn tất 600ms đúng hạn kể cả khi timer bị đói CPU
                    // UX Present (Opus đợt 14): KẸP 700 — chuyển cảnh xong (ph = 1) thì tick-ms
                    // đứng yên. Trước: Present ghi tick-ms mới mỗi 16 ms mãi ⇒ ph/opacity của
                    // SlideLayer bẩn mỗi khung ⇒ renderer tô lại CẢ slide toàn màn mỗi khung (khung
                    // thứ 2 sau set_fullscreen 65–78 ms trên máy đo ⇒ dung_ui). set() cùng giá trị = no-op.
                    // Chưa lật slide lần nào (LAST_NAV None) ⇒ 700 (trước: 0 ⇒ 700→0 lúc vào Present ⇒ khung 2 tô lại 100%).
                    let ms = LAST_NAV.with(|n| {
                        n.get().map(|t| t.elapsed().as_millis().min(700) as i32).unwrap_or(700)
                    });
                    g.set_tick_ms(ms);
                    // M8: overlay Cube — warp 1 ảnh/tick THẲNG vào SharedPixelBuffer
                    // (không clone 2MB bitmap; cả 2 bitmap cache phải còn mới theo
                    // HIST.changes; thiếu → fallback fade của SlideLayer phía dưới).
                    // ph_ms ≥ 700 → tắt overlay.
                    let trans = g.get_transition().to_string();
                    let ph_ms = g.get_tick_ms().wrapping_sub(g.get_flip_tick());
                    if trans == "cube" && ph_ms >= 0 && ph_ms < 700 {
                        let ph = ph_ms as f32 / 600.0;
                        let prev = app_h.global::<Nav>().get_prev() as usize;
                        let cur = app_h.global::<Nav>().get_cur() as usize;
                        let changes = HIST.with(|h| h.borrow().changes);
                        let aspect = g.get_res_w() as f32 / g.get_res_h() as f32;
                        let w = CUBE_W;
                        let h = ((CUBE_W as f32 / aspect).round() as u32).max(2);
                        let mut buf = SharedPixelBuffer::<slint::Rgba8Pixel>::new(w, h);
                        let made = CUBE_CACHE.with(|c| {
                            let c = c.borrow();
                            let ok = |k: usize| {
                                c.get(&k).map(|(ch, _)| *ch == changes).unwrap_or(false)
                            };
                            if !(ok(prev) && ok(cur)) {
                                return false;
                            }
                            let a = &c[&prev].1;
                            let b = &c[&cur].1;
                            tr_export::warp::cube_frame_buf(
                                a,
                                b,
                                w,
                                h,
                                ph,
                                app_h.global::<Nav>().get_dir(),
                                buf.make_mut_bytes(),
                            );
                            true
                        });
                        if made {
                            g.set_cube_img(slint::Image::from_rgba8(buf));
                            g.set_cube_on(true);
                        }
                    } else if g.get_cube_on() {
                        g.set_cube_on(false);
                    }
                } else if g.get_cube_on() {
                    g.set_cube_on(false);
                } else if g.get_tick_ms() < 700 {
                    // UX Present (Opus đợt 14): chốt ở 700 (= giá trị kẹp lúc active), không phải 600 —
                    // khi vào Present timer ghi min(elapsed,700)=700; nếu đang đứng 600/6xx thì lần ghi
                    // đó đổi giá trị ⇒ ph/opacity SlideLayer bẩn ⇒ khung THỨ 2 toàn màn tô lại 100%
                    // (Windows 47–77 ms ⇒ dung_ui). Đứng sẵn 700 ⇒ set() cùng giá trị = no-op.
                    // 🔴 L20-1/L19-1 (nghiệm thu r21): máy tải cao làm timer 16ms đói —
                    // lần ghi tick-ms cuối có thể ở elapsed < 600 rồi tick kế đã ≥ 700
                    // ⇒ tick-ms kẹt, ph < 1 vĩnh viễn ⇒ editor render bóng mờ + lệch
                    // 1–19px cho tới nav kế (t21_rt 4/6 lượt). Ghi MỘT lần giá trị
                    // hoàn-tất: flip-tick luôn = 0 (nav_applied) ⇒ 600 đủ để ph = 1;
                    // điều kiện tự hết sau khi ghi, nav kế chạy bình thường.
                    g.set_tick_ms(700);
                }
            },
        );
        std::mem::forget(timer);
    }

    // ---- fps probe: Timer 8ms đọc probe-tick (binding phụ thuộc animation-tick(),
    // được đánh giá lại mỗi khung hình) -> đếm số giá trị phân biệt trong 1s = fps.
    let fps_log_on = FPS_LOG.lock().map(|g| g.is_some()).unwrap_or(false);
    if fps_flag || fps_log_on {
        let weak = weak.clone();
        let t0f = t0;
        let timer = Rc::new(slint::Timer::default());
        let last_tick = Rc::new(Cell::new(f32::NAN));
        let frames = Rc::new(Cell::new(0u32));
        let window_start = Rc::new(RefCell::new(std::time::Instant::now()));
        // UX A4/A2/A7 (Opus): dò ĐỨNG UI — luồng canh đọc nhịp tim do timer 4 ms dưới đây ghi
        // (UI_BEAT µs từ t0); nhịp im > 45 ms ⇒ in "[stall] t=…ms dur=…ms" khi UI chạy lại, để
        // đối chiếu với log sự kiện (bộ đo SendMessageTimeout chỉ cho thời lượng, không cho lúc).
        static UI_BEAT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        {
            let t0w = t0f;
            let _ = std::thread::Builder::new().name("ui-stall-watch".into()).spawn(move || {
                use std::sync::atomic::Ordering::Relaxed;
                let mut stall_from: Option<u64> = None;
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                    let now = t0w.elapsed().as_micros() as u64;
                    let beat = UI_BEAT.load(Relaxed);
                    if beat == 0 {
                        continue;
                    }
                    match stall_from {
                        None if now.saturating_sub(beat) > 45_000 => stall_from = Some(beat),
                        Some(s) if beat > s => {
                            eprintln!("[stall] t={}ms dur={}ms", s / 1000, (beat - s) / 1000);
                            stall_from = None;
                        }
                        _ => {}
                    }
                }
            });
            // [mem@…] CHỈ khi TR_MEM_LOG=1: K32GetProcessMemoryInfo (PrivateUsage) khoá không gian
            // địa chỉ tiến trình ⇒ luồng UI kẹt theo dù gọi ở luồng riêng (win_ux 1026_092736:
            // [stall] 56 ms @13237 ↔ mem@13240, 83 ms @15273 ↔ mem@15269 ⇒ present dung_ui [56]).
            // RAM A8 do bộ đo đọc từ ngoài, không dùng dòng này.
            let t0m = t0f;
            let mem_log = std::env::var_os("TR_MEM_LOG").is_some();
            if mem_log { let _ = std::thread::Builder::new().name("mem-log".into()).spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(1000));
                if let Some((ws_mb, pv_mb)) = mem_mb() {
                    eprintln!("[mem@{}ms] ws={ws_mb} priv={pv_mb} MB", t0m.elapsed().as_millis());
                }
            }); }
        }
        // khung vẽ lâu (dựng cảnh + flush GPU) > 12 ms — CHỈ khi TR_SLOW_RENDER=1: notifier của
        // renderer skia chèn thêm 1 flush/khung và tắt partial rendering (không để chạy mặc định).
        if std::env::var_os("TR_SLOW_RENDER").is_some() {
            let t_begin = Rc::new(Cell::new(None::<std::time::Instant>));
            let t0r = t0f;
            let _ = app.window().set_rendering_notifier(move |st, _| match st {
                slint::RenderingState::BeforeRendering => t_begin.set(Some(std::time::Instant::now())),
                slint::RenderingState::AfterRendering => {
                    if let Some(b) = t_begin.take() {
                        let d = b.elapsed().as_micros();
                        if d > 12_000 {
                            eprintln!("[slow-render] t={}ms dur={:.1}ms", t0r.elapsed().as_millis(), d as f64 / 1000.0);
                        }
                    }
                }
                _ => {}
            });
        }
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(4),
            move || {
                UI_BEAT.store(t0f.elapsed().as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
                pres_trace("b");
                let Some(app) = weak.upgrade() else { return };
                // chẩn đoán Present: ghi lúc cỡ cửa sổ đổi (đối chiếu [stall]/[ft])
                {
                    let sz = app.window().size();
                    let k = ((sz.width as u64) << 32) | sz.height as u64;
                    if LAST_SZ.with(|c| c.replace(k)) != k {
                        // đang vào/thoát Present ⇒ ghi đệm (eprintln lúc đổi toàn màn chậm 10–30 ms)
                        if PRES_TRACE.with(|t| t.borrow().is_some()) {
                            pres_trace(&format!("sz {}x{}", sz.width, sz.height));
                        } else {
                            eprintln!("[sz] t={}ms {}x{}", t0f.elapsed().as_millis(), sz.width, sz.height);
                        }
                    }
                }
                // UX A4 (Opus): ép vẽ liên tục CHỈ khi đang thao tác — sự kiện chuột/phím ≤ 250 ms,
                // đang giữ chuột, hoặc Present. Rảnh ⇒ không vẽ (như bản thường không --fps): khi
                // cửa sổ vẽ liên tục ~130 khung/s, mỗi lần chụp màn hình (CopyFromScreen) làm luồng
                // UI kẹt 50–230 ms trong lượt present GL (win_ux 173620/174832: mọi lần chụp ⇒ [stall]).
                // 250 ms = ngưỡng ThongKe bỏ khoảng hở ⇒ khoảng nghỉ không làm sai fps đo.
                {
                    let g = app.global::<App>();
                    let on = g.get_present()
                        || BTN_HELD.with(|b| b.get())
                        || LAST_INPUT.with(|l| l.get().elapsed() < std::time::Duration::from_millis(250));
                    if on != g.get_probe_on() {
                        g.set_probe_on(on);
                    }
                }
                let t = app.global::<App>().get_probe_tick();
                if t < 0.0 {
                    last_tick.set(t); // probe nghỉ (không thao tác): không phải khung hình
                } else if t != last_tick.get() {
                    // timestamp từng khung hình (µs) — chênh lệch = frame time
                    let ft_us = t0f.elapsed().as_micros();
                    eprintln!("[ft] {ft_us}");
                    pres_trace("F");
                    // trong lúc probe kéo/zoom: ghi cả timestamp khung vào tệp fps
                    // (thêm [ft] µs xen "ms<TAB>fps" — bộ phân tích tách theo tiền tố)
                    if PROBE_ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
                        if let Ok(Some(p)) = FPS_LOG.lock().map(|g| g.clone()) {
                            if let Ok(mut f) = std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(&p)
                            {
                                use std::io::Write as _;
                                let _ = writeln!(f, "[ft] {} {ft_us}", std::process::id());
                            }
                        }
                    }
                    last_tick.set(t);
                    frames.set(frames.get() + 1);
                }
                let mut ws = window_start.borrow_mut();
                let el = ws.elapsed();
                if el >= std::time::Duration::from_millis(1000) {
                    let fps = frames.get() as f64 / el.as_secs_f64();
                    app.global::<App>()
                        .set_fps_text(format!("FPS {:.0}", fps).into());
                    eprintln!("[fps@{}ms] {:.1}", t0f.elapsed().as_millis(), fps);
                    // [mem@…] ghi ở luồng "mem-log" (K32GetProcessMemoryInfo tốn 13–24 ms —
                    // gọi trên luồng UI ⇒ win_ux 1026_014926 present dung_ui [60])
                    if let Ok(Some(p)) = FPS_LOG.lock().map(|g| g.clone()) {
                        if let Ok(mut f) = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&p)
                        {
                            use std::io::Write as _;
                            let _ = writeln!(f, "{}	{:.1}", t0f.elapsed().as_millis(), fps);
                        }
                    }
                    frames.set(0);
                    *ws = std::time::Instant::now();
                }
            },
        );
        std::mem::forget(timer); // sống hết vòng đời app
    }

    // ---- UX đợt 2: timer dự phòng vẽ Bút trên Windows (xem chú thích trên pen_tool_index)
    #[cfg(windows)]
    {
        let app_h = app.clone_strong();
        let pen_timer = slint::Timer::default();
        pen_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(16),
            move || {
                if GEST_ACTIVE.with(|g| g.get()) {
                    POLL_DOWN.with(|d| d.set(false));
                    return;
                }
                let down = win_lbutton_down();
                let was = POLL_DOWN.with(|d| d.get());
                let g = app_h.global::<App>();
                let tool = g.get_tool().to_string();
                POLL_DOWN.with(|d| d.set(down));
                if tool == "select" || g.get_present() {
                    return;
                }
                let idx = pen_tool_index(&tool);
                if idx < 0 || idx == 7 || idx == 8 {
                    return; // chữ/ghi chú có đường riêng (click = thêm), để dta xử
                }
                let drawing = g.get_drawing() || (idx == 9 && ERASE_ACTIVE.with(|e| e.get()));
                if !down {
                    POLL_TICKS.with(|t| t.set(0));
                    let own = POLL_OWN.with(|o| o.replace(false));
                    if drawing && was && own {
                        // nút đã nhả mà dta chưa phát mark-end ⇒ kết thúc nét
                        g.invoke_mark_end();
                        eprintln!("[M3] poll-end (pointer up tối)");
                    }
                    return;
                }
                let ticks = POLL_TICKS.with(|t| { let n = t.get().saturating_add(1); t.set(n); n });
                let own = POLL_OWN.with(|o| o.get());
                if drawing && !own {
                    return; // dta đang vẽ đúng đường — không chen điểm
                }
                if !drawing && (own || ticks != 2) {
                    // nét poll đã kết thúc (vd. dta mark-end) hoặc không phải lúc mở: chờ nhả
                    return;
                }
                // nút trái đang giữ: con trỏ (screen) → canvas %
                let Some((cx, cy)) = win_cursor_screen() else { return };
                let scale = app_h.window().scale_factor() as f32;
                // gốc VÙNG CLIENT (inner) — window().position() là gốc ngoài (kèm thanh tiêu đề
                // + viền) ⇒ lệch ~31 px dọc / ~8 px ngang
                let (wx, wy) = {
                    use slint::winit_030::WinitWindowAccessor;
                    match app_h.window().with_winit_window(|ww| ww.inner_position().ok()).flatten() {
                        Some(o) => (o.x as f32, o.y as f32),
                        None => return,
                    }
                };
                let mx = (cx as f32 - wx) / scale;
                let my = (cy as f32 - wy) / scale;
                let (vx, vy, vw, vh) = (
                    app_h.get_probe_stage_x(), app_h.get_probe_stage_y(),
                    app_h.get_probe_stage_w().max(1.0), app_h.get_probe_stage_h().max(1.0),
                );
                let px = (mx - vx) / vw * 100.0;
                let py = (my - vy) / vh * 100.0;
                if !(-2.0..=102.0).contains(&px) || !(-2.0..=102.0).contains(&py) {
                    return; // ngoài canvas
                }
                if drawing {
                    g.invoke_mark_move(px, py);
                } else {
                    eprintln!("[M3] poll-begin tool={tool} tại {px:.1},{py:.1}");
                    g.invoke_mark_begin(idx, px, py);
                    if g.get_drawing() || ERASE_ACTIVE.with(|e| e.get()) {
                        POLL_OWN.with(|o| o.set(true));
                    }
                }
            },
        );
        std::mem::forget(pen_timer); // sống hết vòng đời app
    }

    // ---- GIONG_MAU V3 A: layout probe — lấy mẫu toạ độ 5 vùng mỗi 16ms
    if probe_flag {
        let app_h = app.clone_strong();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(16),
            move || {
                use std::io::Write as _;
                let fmt = |v: f32| format!("{:.0}", v);
                let line = format!(
                    "hdr={},{},{},{} strip={},{},{},{} rack={},{},{},{} stage={},{},{},{} ftr={},{},{},{} win={}x{} props={},{},{},{}",
                    fmt(app_h.get_probe_hdr_x()), fmt(app_h.get_probe_hdr_y()),
                    fmt(app_h.get_probe_hdr_w()), fmt(app_h.get_probe_hdr_h()),
                    fmt(app_h.get_probe_strip_x()), fmt(app_h.get_probe_strip_y()),
                    fmt(app_h.get_probe_strip_w()), fmt(app_h.get_probe_strip_h()),
                    fmt(app_h.get_probe_rack_x()), fmt(app_h.get_probe_rack_y()),
                    fmt(app_h.get_probe_rack_w()), fmt(app_h.get_probe_rack_h()),
                    fmt(app_h.get_probe_stage_x()), fmt(app_h.get_probe_stage_y()),
                    fmt(app_h.get_probe_stage_w()), fmt(app_h.get_probe_stage_h()),
                    fmt(app_h.get_probe_ftr_x()), fmt(app_h.get_probe_ftr_y()),
                    fmt(app_h.get_probe_ftr_w()), fmt(app_h.get_probe_ftr_h()),
                    fmt(app_h.get_probe_win_w()), fmt(app_h.get_probe_win_h()),
                    fmt(app_h.get_probe_props_x()), fmt(app_h.get_probe_props_y()),
                    fmt(app_h.get_probe_props_w()), fmt(app_h.get_probe_props_h()),
                );
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open("proof/GIONG_MAU/layout_probe.log")
                {
                    let _ = writeln!(f, "{line}");
                }
            },
        );
        std::mem::forget(timer);
    }

    // ================= M5: Save / Open / autosave / export =================

    let status_timer = Rc::new(slint::Timer::default());
    // Repeated 400ms chạy suốt phiên; khi toast đang hiện (msg != ""): mỗi nhịp đổi
    // status-tick (ép vẽ frame — wgpu ngừng present khi idle làm toast không lên
    // màn hình) và tự tắt msg sau ~3.6s. Khi msg rỗng callback no-op (không dirty).
    {
        let app_h = app.clone_strong();
        status_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(400),
            move || {
                let g = app_h.global::<App>();
                if g.get_status_msg().is_empty() {
                    return;
                }
                let t = g.get_status_tick() + 1;
                g.set_status_tick(t);
                if t >= 9 {
                    g.set_status_msg("".into());
                    g.set_status_tick(0);
                }
            },
        );
    }
    let _ = &status_timer;
    // Undo toolbar bật theo History (không theo số nét: Clear/gộp thao tác vẫn hoàn tác được)
    let undo_timer = Rc::new(slint::Timer::default());
    {
        let app_h = app.clone_strong();
        undo_timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(100), move || {
            let can = HIST.with(|h| h.borrow().can_undo());
            let g = app_h.global::<App>();
            if g.get_can_undo() != can {
                g.set_can_undo(can);
            }
        });
    }
    let _ = &undo_timer;
    // set_status: CHỈ gọi trên UI thread; thread xuất dùng weak + invoke
    let set_status = Rc::new({
        let app_h = app.clone_strong();
        move |msg: &str| {
            let g = app_h.global::<App>();
            g.set_status_tick(0);
            g.set_status_msg(msg.into());
            eprintln!("[M5] {msg}");
        }
    });
    let weak = app.as_weak();

    fn collect_aspects(g: &App) -> Vec<f32> {
        let m = g.get_page_aspects();
        (0..m.row_count()).filter_map(|i| m.row_data(i)).collect()
    }

    // UX 25/10: do_save từng chạy NGAY TRÊN UI THREAD — đọc cả PDF nguồn + compose_one
    // (chờ PDFIUM_GUARD đang bị worker giữ) + nén zip ⇒ đứng UI ~1,4 s (log [M5] autosave
    // trúng đúng lúc kéo Bút — bộ đo ghi UI ĐỨNG ~1,3 s + nét Bút bị nuốt). Chuẩn bị dữ
    // liệu trên UI (mượn Rc/RefCell), việc nặng chạy luồng nền "save-pdfsl".
    static SAVE_IN_FLIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn do_save_bg(
        app_h: &AppWindow,
        path: std::path::PathBuf,
        on_done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) {
        let Some(src) = SOURCE_PDF.with(|s| s.borrow().clone()) else {
            on_done(Err(tr("chưa có PDF nguồn")));
            return;
        };
        let g = app_h.global::<App>();
        let aspects = collect_aspects(&g);
        let project = PROJECT.with(|p| p.borrow().as_ref().unwrap().borrow().clone());
        let file_name = g.get_file_name().to_string();
        let io = tr_core::io::ProjectIo::from_parts(
            &project,
            g.get_res_w(),
            g.get_res_h(),
            &g.get_transition().to_string(),
            g.get_ken_burns(),
            &aspects,
            &file_name,
        );
        let json = match io.to_json().and_then(|j| with_page_labels(&j, merge_meta_get())) {
            Ok(j) => j,
            Err(e) => {
                on_done(Err(e.to_string()));
                return;
            }
        };
        let changes = HIST.with(|h| h.borrow().changes);
        SAVE_IN_FLIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::Builder::new().name("save-pdfsl".into()).spawn(move || {
            let r = (|| -> Result<(), String> {
                let pdf_bytes = std::fs::read(&src).map_err(|e| format!("read source pdf: {e}"))?;
                let fonts = tr_export::load_fonts(BVP_REG, BVP_BOLD)?;
                let thumb = tr_export::compose_one(
                    // thumb luôn là slide 1 (như pdfsl.rs ghi): lưu→mở→lưu lại cho tệp giống từng byte, không phụ thuộc slide đang chọn
                    &src, &project, 0, 320, 180, &aspects, &fonts,
                )?;
                let thumb_png = tr_export::encode_png(&thumb)?;
                tr_export::save_pdfsl(&path, &json, &pdf_bytes, &thumb_png)?;
                Ok(())
            })();
            let _ = slint::invoke_from_event_loop(move || {
                SAVE_IN_FLIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                if r.is_ok() {
                    LAST_SAVED.set(changes);
                }
                on_done(r);
            });
        }).ok();
    }

    fn do_open(
        app_h: &AppWindow,
        path: &std::path::Path,
        renderer: &tr_render::Renderer,
    ) -> Result<(), String> {
        let (json, pdf_extracted, _thumb) = tr_export::open_pdfsl(path)?;
        let io = tr_core::io::ProjectIo::from_json(&json).map_err(|e| e.to_string())?;
        if io.version > tr_core::io::FORMAT_VERSION {
            return Err(format!("newer file format v{}", io.version));
        }
        if let Some(n) = release_pending_recover(app_h)? {
            app_h.global::<App>().set_status_msg(trf!("Nháp cũ được giữ lại: {}", n).into());
        }
        let g = app_h.global::<App>();
        g.set_res_w(io.res_w);
        g.set_res_h(io.res_h);
        g.set_transition(io.transition.clone().into());
        g.set_ken_burns(io.ken_burns);
        g.set_sel_id(-1);
        g.set_msel_id(-1);
        g.set_props_open(false);
        let n = io.slides.len();
        let project = io.to_project();
        let slides = project.slides.clone();
        PROJECT.with(|p| {
            *p.borrow_mut() = Some(Rc::new(RefCell::new(project)));
        });
        HIST.with(|h| *h.borrow_mut() = History::default());
        LAST_SAVED.set(0);
        USER_SAVED.set(0);
        BASE_SLIDES.with(|b| *b.borrow_mut() = Some(slides.clone()));
        AUTOSAVE_SRC.with(|a| *a.borrow_mut() = None);
        SLIDE_MODELS.with(|s| {
            *s.borrow_mut() = (0..n).map(|_| Rc::new(VecModel::<PageItem>::default())).collect();
        });
        TAB_COUNTS.with(|t| {
            *t.borrow_mut() = Some(Rc::new(VecModel::<i32>::from(vec![0; n])));
        });
        // hồi phục model item từng slide từ dự án đã mở; tag=0 để nav_applied xin render
        for (si, slide) in slides.iter().enumerate() {
            let rows: Vec<PageItem> = slide
                .items
                .iter()
                .map(|it| {
                    let mut pi = to_page_item(it, Image::default());
                    pi.tag = 0;
                    pi
                })
                .collect();
            SLIDE_MODELS.with(|s| {
                let s = s.borrow();
                for r in rows {
                    s[si].push(r);
                }
            });
            TAB_COUNTS.with(|t| {
                t.borrow().as_ref().unwrap().set_row_data(si, slide.items.len() as i32);
            });
        }
        g.set_slide_count(n as i32);
        // aspects tạm từ json (renderer Opened sẽ cập nhật lại từ file thật)
        if !io.page_aspects.is_empty() {
            g.set_page_aspects(ModelRc::new(VecModel::from(io.page_aspects.clone())));
        }
        SOURCE_PDF.with(|s| *s.borrow_mut() = Some(pdf_extracted.clone()));
        // LỖI #3 (vòng 8 nghiệm thu): mọi mong đỏ dưới đây từng sai —
        // (a) App.tab-counts phải NHẬN model mới (set_tab_counts chỉ chạy lúc khởi động
        //     app; model thread-local bị thay bằng Rc mới => footer giữ model cũ = 1 tab);
        // (b) renderer.open phải VÀO CHANNEL TRƯỚC invoke_nav_applied — nav_applied phát
        //     request render item tag=0; nếu Render đứng trước Open thì worker thấy
        //     doc=None và request RƠI (mất) => item slides giữ ảnh mờ 200px;
        // (c) giữ tên hiển thị bộ gốc (source-name) thay vì tên tạm rt-*.pdf.
        TAB_COUNTS.with(|t| {
            g.set_tab_counts(ModelRc::from(t.borrow().as_ref().unwrap().clone()))
        });
        if !io.source_name.is_empty() {
            DISPLAY_NAME.with(|d| *d.borrow_mut() = Some(io.source_name.clone()));
        }
        MOCK_FILL.set(true); // dự án đã lưu — KHÔNG dựng scene mẫu đè lên
        // Nhãn tên bản vẽ (tên tệp gộp) lưu kèm project.json ("page-labels"); .pdfsl cũ
        // không có khoá này ⇒ None ⇒ nhãn P01… như trước.
        merge_meta_set(page_labels_from(&json));
        renderer.open(&pdf_extracted);
        // Nav về slide 0 + kích hoạt nav-applied (rebuild models/marks/bg) — SAU Open
        let nav = app_h.global::<Nav>();
        nav.set_cur(0);
        nav.set_prev(n.saturating_sub(1) as i32);
        nav.set_dir(1);
        nav.set_flip(nav.get_flip() + 1);
        app_h.global::<App>().invoke_nav_applied(0, n.saturating_sub(1) as i32);
        Ok(())
    }

    // M5: save/open gói thành closure dùng chung — menu Export gọi export-run("save"/"open"),
    // cùng đường với callback file-save/file-open (ExportItem chỉ phát export-run).
    let run_save = {
        let app_h = app.clone_strong();
        let _set_status = set_status.clone();
        Rc::new(move |then: Option<Rc<dyn Fn()>>| {
            flush_pending_text(&app_h);   // Ctrl+S khi đang gõ chữ: chữ phải vào tệp
            AFTER_SAVE.with(|a| *a.borrow_mut() = then);
            // TR_TEST_SAVE: cổng kiểm thử không hộp thoại (luật DE_CHUNG — không
            // chiếm chuột/màn hình của chủ khi driver kiểm GUI)
            let path = match std::env::var("TR_TEST_SAVE") {
                Ok(p) if !p.is_empty() => std::path::PathBuf::from(p),
                _ => {
                    let Some(path) = file_dlg()
                        .add_filter("TorSlides", &["pdfsl"])
                        .set_title(tr("Lưu dự án"))
                        .set_directory(docs_dir().unwrap_or_default())
                        .set_file_name(format!("{}.pdfsl", default_stem()))
                        .save_file()
                    else {
                        AFTER_SAVE.with(|a| a.borrow_mut().take());
                        return;
                    };
                    let mut p = path;
                    if p.extension().map(|e| e.to_ascii_lowercase() != "pdfsl").unwrap_or(true) {
                        p.set_extension("pdfsl");
                    }
                    p
                }
            };
            let ten = path
                .file_name()
                .map(|f| f.to_string_lossy())
                .unwrap_or_default()
                .to_string();
            let weak_s = app_h.as_weak();
            let changes0 = HIST.with(|h| h.borrow().changes);
            let slides0 = cur_slides();
            do_save_bg(&app_h, path, move |r| {
                let ok = r.is_ok();
                if let Some(a) = weak_s.upgrade() {
                    a.global::<App>().set_status_msg(match r {
                        Ok(()) => trf!("Đã lưu → {}", ten).into(),
                        Err(e) => friendly_write_err(&tr("Lưu"), &e).into(),
                    });
                }
                let next = AFTER_SAVE.with(|a| a.borrow_mut().take());
                if ok {
                    USER_SAVED.set(changes0);
                    BASE_SLIDES.with(|b| *b.borrow_mut() = slides0);
                    if let Some(f) = next {
                        f();
                    }
                }
            });
        })
    };
    let run_open = {
        let app_h = app.clone_strong();
        let renderer = renderer.clone();
        let set_status = set_status.clone();
        Rc::new(move || {
            let startup = STARTUP_PROJECT.with(|s| s.borrow_mut().take());
            let path = match (startup, std::env::var("TR_TEST_OPEN")) {
                (Some(p), _) => p,
                (None, Ok(p)) if !p.is_empty() => std::path::PathBuf::from(p),
                _ => {
                    let Some(path) = file_dlg()
                        .add_filter(tr("Dự án TorSlides / PDF"), &["pdfsl", "pdf"])
                        .add_filter("TorSlides", &["pdfsl"])
                        .add_filter("PDF", &["pdf"])
                        .set_title(tr("Mở dự án hoặc PDF"))
                        .set_directory(docs_dir().unwrap_or_default())
                        .pick_file()
                    else {
                        return;
                    };
                    path
                }
            };
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
                // PDF: app trắng mở thẳng; đã có tài liệu thì mở cửa sổ mới (không trộn vào bộ đang làm)
                let has_doc = SOURCE_PDF.with(|s| s.borrow().is_some());
                if !has_doc {
                    if let Some(f) = ADD_PDF.with(|a| a.borrow().clone()) {
                        // File>Mở không hiện hộp phục hồi (chỉ lúc khởi động) nhưng nháp thật của phiên sập
                        // không được bị autosave ghi đè / thoát êm xoá ⇒ dời thành «<tên> (nháp cũ).pdfsl» (còn nguyên, Tệp>Mở được)
                        let kept = match shelve_old_draft(&path) {
                            Ok(k) => k,
                            Err(e) => return set_status(&trf!("Chưa mở {}: {} (nháp giữ nguyên)", short_path(&path), e)),
                        };
                        f(path.clone());
                        set_status(&match kept {
                            Some(n) => trf!("Đã mở {} — giữ nháp cũ: {}", short_path(&path), n),
                            None => trf!("Đã mở {}", short_path(&path)),
                        });
                    }
                } else {
                    // cửa sổ mới khởi động như lần chạy đầu ⇒ nháp cạnh PDF sẽ bật hộp «Khôi phục» (Tệp>Mở không được hiện hộp) ⇒ cất nháp trước, như nhánh app trắng
                    // lỗi cất ⇒ nháp còn nguyên, cửa sổ con vẫn hiện hộp «Khôi phục» (không mất gì)
                    let (kept, warn) = match shelve_old_draft(&path) {
                        Ok(k) => (k, None),
                        Err(e) => (None, Some(e)),
                    };
                    match std::env::current_exe().and_then(|exe| std::process::Command::new(exe).arg(&path).spawn()) {
                        Ok(_) => set_status(&match (kept, warn) {
                            (_, Some(e)) => trf!("Mở {} ở cửa sổ mới — nháp cũ chưa cất được: {}", short_path(&path), e),
                            (Some(n), _) => trf!("Đã mở {} trong cửa sổ mới — giữ nháp cũ: {}", short_path(&path), n),
                            _ => trf!("Đã mở {} trong cửa sổ mới", short_path(&path)),
                        }),
                        Err(e) => {
                            eprintln!("[open] không mở được cửa sổ mới: {e}");
                            set_status(&tr("Mở thất bại"))
                        }
                    }
                }
                return;
            }
            match do_open(&app_h, &path, &renderer) {
                Ok(()) => set_status(&trf!("Đã mở {}", short_path(&path))),
                Err(e) => {
                    // chưa có tài liệu (nhấp đúp .pdfsl hỏng lúc khởi động): toast 3 s tan rồi app trông như trắng ⇒ hiện thẻ lỗi như PDF hỏng
                    if SOURCE_PDF.with(|s| s.borrow().is_none()) {
                        app_h.global::<App>().set_file_name("open failed — see console".into());
                    }
                    set_status(&trf!("Mở thất bại: {}", friendly_open_err(&e)))
                }
            }
        })
    };
    // L4-05: Mở dự án / Đóng app khi còn sửa chưa lưu => hỏi Lưu / Không lưu / Hủy
    let guard_open = {
        let app_h = app.clone_strong();
        let ro = run_open.clone();
        Rc::new(move || {
            if HIST.with(|h| h.borrow().changes) != USER_SAVED.get() && slides_differ_from_base() {
                // hộp "Lưu?" sẽ đè thẻ nháp ⇒ cất nháp cũ trước (Hủy hộp rồi vẫn còn nháp). Lỗi cất ⇒ giữ nguyên thẻ
                match release_pending_recover(&app_h) {
                    Ok(Some(n)) => app_h.global::<App>().set_status_msg(trf!("Nháp cũ được giữ lại: {}", n).into()),
                    Ok(None) => {}
                    Err(e) => app_h.global::<App>().set_status_msg(trf!("Nháp cũ chưa cất được: {}", e).into()),
                }
                app_h.global::<App>().set_confirm_kind("open".into());
            } else {
                ro();
            }
        })
    };
    {
        let rs = run_save.clone();
        app.global::<App>().on_file_save(move || rs(None));
    }
    {
        let go = guard_open.clone();
        app.global::<App>().on_file_open(move || go());
    }
    {
        let app_h = app.clone_strong();
        let rs = run_save.clone();
        let ro = run_open.clone();
        let renderer = renderer.clone();
        app.global::<App>().on_confirm_answer(move |ans| {
            let g = app_h.global::<App>();
            let kind = g.get_confirm_kind().to_string();
            if kind == "recover" && ans != "close-request" {
                // L5-01: "save" = Khôi phục · "discard" = Bỏ nháp · "cancel" = Để sau (giữ tệp)
                // «Khôi phục» sau khi đã sửa tiếp (chưa tới nhịp autosave 60 s) ⇒ mở nháp sẽ ghi đè việc vừa làm mà không hỏi:
                // giữ việc vừa làm, cất nháp cũ thành «(nháp cũ).pdfsl» (Tệp>Mở được)
                if ans == "save" && HIST.with(|h| h.borrow().changes) != LAST_SAVED.get() && slides_differ_from_base() {
                    // Err = chưa cất được ⇒ giữ nguyên thẻ + nháp (không ẩn thẻ, không đổi KEEP_AUTOSAVE)
                    g.set_status_msg(match release_pending_recover(&app_h) {
                        Ok(Some(n)) => if n.ends_with(".pdfsl") { tr("Đang sửa dở — nháp cũ cất cạnh PDF") } else { tr("Đang sửa dở — nháp cũ ở thư mục tạm") },
                        Ok(None) => String::new(),
                        Err(e) => trf!("Nháp cũ chưa cất được: {}", e),
                    }.into());
                    return;
                }
                g.set_confirm_kind("".into());
                KEEP_AUTOSAVE.set(ans == "cancel");
                let Some((auto, src)) = RECOVER.with(|r| r.borrow_mut().take()) else { return };
                match ans.as_str() {
                    "save" => match do_open(&app_h, &auto, &renderer) {
                        Ok(()) => {
                            AUTOSAVE_SRC.with(|a| *a.borrow_mut() = Some(src));
                            HIST.with(|h| h.borrow_mut().changes = 1); // chưa lưu thật ⇒ còn "sửa"
                            BASE_SLIDES.with(|b| *b.borrow_mut() = None);
                            g.set_status_msg(tr("Đã khôi phục bản nháp — nhớ Lưu dự án").into());
                        }
                        Err(e) => g.set_status_msg(trf!("Khôi phục thất bại: {}", friendly_open_err(&e)).into()),
                    },
                    "discard" => {
                        let _ = std::fs::remove_file(&auto);
                    }
                    _ => {}
                }
                return;
            }
            let dirty = HIST.with(|h| h.borrow().changes) != USER_SAVED.get() && slides_differ_from_base();
            let proceed: Rc<dyn Fn()> = {
                let (app_h, ro) = (app_h.clone_strong(), ro.clone());
                Rc::new(move || if kind == "open" { ro() } else { hide_app(&app_h) })
            };
            match ans.as_str() {
                "close-request" => {
                    // thẻ «Khôi phục» là thẻ nổi, không chặn: bấm đóng cửa sổ vẫn phải đóng được (trước đây im lặng)
                    let k = g.get_confirm_kind();
                    if k.is_empty() || k == "recover" {
                        if dirty {
                            if k == "recover" {
                                if let Err(e) = release_pending_recover(&app_h) {
                                    g.set_status_msg(trf!("Nháp cũ chưa cất được: {}", e).into());
                                }
                            }
                            g.set_confirm_kind("close".into())
                        } else {
                            hide_app(&app_h) // chưa sửa gì: nháp còn nguyên (KEEP_AUTOSAVE) cho lần mở sau
                        }
                    }
                }
                "cancel" => {
                    // Hủy hộp «Lưu?» mà nháp cũ chưa cất được (còn RECOVER) ⇒ trả lại thẻ «Khôi phục», không để nháp mồ côi
                    g.set_confirm_kind(if RECOVER.with(|r| r.borrow().is_some()) { "recover" } else { "" }.into());
                    STARTUP_PROJECT.with(|s| s.borrow_mut().take()); // tệp kéo-thả đang chờ trả lời: Hủy = bỏ
                }
                // S6-01: hộp «Lưu?» phải biến mất TRƯỚC khi hộp chọn tệp của hệ điều hành chặn luồng UI
                "discard" => {
                    g.set_confirm_kind("".into());
                    slint::Timer::single_shot(std::time::Duration::from_millis(60), move || proceed());
                }
                "save" => {
                    g.set_confirm_kind("".into());
                    let rs = rs.clone();
                    slint::Timer::single_shot(std::time::Duration::from_millis(60), move || rs(Some(proceed)));
                }
                _ => {}
            }
        });
    }
    {
        // ---- Export PDF / PNG / USB for TV (luồng nền — pdfium guard lo đồng bộ)
        let app_h = app.clone_strong();
        let guard_open = guard_open.clone();
        let export_run = Rc::new(move |action: slint::SharedString| {
            let action = action.to_string();
            flush_pending_text(&app_h);   // xuất/mở khi đang gõ chữ: chữ phải vào tệp xuất, và hộp «Lưu?» của Mở phải thấy chữ đó
            // Mở không cần PDF nguồn: app trắng phải mở được tệp (trước đây bị chặn bởi "Chưa có PDF nguồn")
            if action == "open" {
                guard_open();
                return;
            }
            let src = SOURCE_PDF.with(|s| s.borrow().clone());
            let Some(src) = src else {
                set_status(&if action == "save" { tr("Chưa có trang PDF nào để lưu") } else { tr("Chưa có trang PDF nào để xuất") });
                return;
            };
            let g = app_h.global::<App>();
            let aspects = collect_aspects(&g);
            let project = PROJECT.with(|p| p.borrow().as_ref().unwrap().borrow().clone());
            let res_w = g.get_res_w() as u32;
            let res_h = g.get_res_h() as u32;
            if matches!(action.as_str(), "pdf" | "img" | "usb" | "mp4") && EXPORT_BUSY.load(std::sync::atomic::Ordering::SeqCst) {
                set_status(&tr("Đang xuất — đợi xong rồi xuất tiếp"));
                return;
            }
            match action.as_str() {
                "save" => run_save(None),
                "pdf" => {
                    // TR_TEST_EXPORT_PDF: cổng kiểm thử không dialog
                    let out = match std::env::var("TR_TEST_EXPORT_PDF") {
                        Ok(p) if !p.is_empty() => std::path::PathBuf::from(p),
                        _ => {
                            let Some(out) = file_dlg()
                                .add_filter("PDF", &["pdf"])
                                .set_title(tr("Xuất tệp PDF"))
                                .set_directory(docs_dir().unwrap_or_default())
                                .set_file_name(trf!("{} (trình chiếu).pdf", default_stem()))
                                .save_file()
                            else {
                                return;
                            };
                            out
                        }
                    };
                    let weak2 = weak.clone();
                    let weak3 = weak.clone();
                    let busy = ExportBusy::take();
                    set_status(&tr("Đang xuất PDF…"));
                    std::thread::Builder::new().name("export-pdf".into()).spawn(move || {
                        let _busy = busy;
                        // Z4: nhúng Be Vietnam Pro để chữ markup TIẾNG VIỆT
                        // giữ nguyên trong PDF xuất (trước đây WinAnsi → '?')
                        let text_fonts = tr_export::pdfvec::TextFonts {
                            regular: std::sync::Arc::new(BVP_REG.to_vec()),
                            bold: std::sync::Arc::new(BVP_BOLD.to_vec()),
                        };
                        let opts = tr_export::PdfExportOpts {
                            res_w: res_w as i64,
                            res_h: res_h as i64,
                            aspects: &aspects,
                            text_fonts: Some(text_fonts),
                        };
                        let r = tr_export::export_pdf(&src, &project, &opts, &out);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(a) = weak2.upgrade() {
                                a.global::<App>().set_status_msg(match &r {
                                    Ok(()) => trf!("Đã xuất PDF → {}", out.file_name().map(|f| f.to_string_lossy()).unwrap_or_default()).into(),
                                    Err(e) => friendly_write_err(&tr("Xuất"), e).into(),
                                });
                            }
                            eprintln!("[M5] export pdf: {:?}", r.as_ref().map(|_| out.display().to_string()).map_err(|e| e.clone()));
                            drop(weak3);
                        });
                    }).ok();
                }
                "img" | "usb" => {
                    // TR_TEST_EXPORT_IMG / TR_TEST_EXPORT_USB: cổng kiểm thử không dialog
                    let dir = match std::env::var(if action == "usb" {
                        "TR_TEST_EXPORT_USB"
                    } else {
                        "TR_TEST_EXPORT_IMG"
                    }) {
                        Ok(p) if !p.is_empty() => std::path::PathBuf::from(p),
                        _ => {
                            let Some(dir) = file_dlg()
                                .set_title(if action == "usb" { tr("Chọn thư mục USB cho TV") } else { tr("Chọn thư mục ảnh") })
                                .set_directory(docs_dir().unwrap_or_default())
                                .pick_folder()
                            else {
                                return;
                            };
                            dir
                        }
                    };
                    let numbered = action == "usb";
                    let fmt = if numbered { tr_export::ImageFormat::Jpeg } else { tr_export::ImageFormat::Png };
                    let weak2 = weak.clone();
                    let busy = ExportBusy::take();
                    let what = if numbered { "JPG" } else { "PNG" };
                    set_status(&trf!("Đang xuất {}… 0%", what));
                    std::thread::Builder::new().name("export-img".into()).spawn(move || {
                        let _busy = busy;
                        let weak_p = weak2.clone();
                        let progress = move |done: usize, tot: usize| {
                            let msg = trf!("Đang xuất {}… {}%", what, done * 100 / tot.max(1));
                            let wk = weak_p.clone();
                            let _ = slint::invoke_from_event_loop(move || {
                                if let Some(a) = wk.upgrade() {
                                    a.global::<App>().set_status_tick(0);
                                    a.global::<App>().set_status_msg(msg.into());
                                }
                            });
                        };
                        let r = tr_export::load_fonts(BVP_REG, BVP_BOLD).and_then(|f| {
                            tr_export::export_images_progress(
                                &src, &project, res_w, res_h, &aspects, &f, &dir, fmt, numbered, &progress,
                            )
                        });
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(a) = weak2.upgrade() {
                                a.global::<App>().set_status_msg(match &r {
                                    Ok(n) => trf!("Đã xuất {} slide → {}", n, dir.file_name().map(|f| f.to_string_lossy()).unwrap_or_default()).into(),
                                    Err(e) => friendly_write_err(&tr("Xuất"), e).into(),
                                });
                            }
                            eprintln!("[M5] export images: {:?}", r.as_ref().map(|n| *n).map_err(|e| e.clone()));
                        });
                    }).ok();
                }
                "mp4" => {
                    // M8: MP4 H.264 chiếu vòng — TR_TEST_EXPORT_MP4: cổng kiểm thử không dialog
                    let out = match std::env::var("TR_TEST_EXPORT_MP4") {
                        Ok(p) if !p.is_empty() => std::path::PathBuf::from(p),
                        _ => {
                            let Some(out) = file_dlg()
                                .add_filter(tr("Video MP4"), &["mp4"])
                                .set_title(tr("Xuất video MP4 cho TV"))
                                .set_file_name("slides.mp4")
                                .save_file()
                            else {
                                return;
                            };
                            out
                        }
                    };
                    let trans = g.get_transition().to_string();
                    let weak2 = weak.clone();
                    let busy = ExportBusy::take();
                    set_status(&tr("Đang xuất MP4…"));
                    std::thread::Builder::new().name("export-mp4".into()).spawn(move || {
                        let _busy = busy;
                        // Z4 (nghiệm thu vòng 9: "MP4 không tiến độ, tưởng nút
                        // chết"): callback tiến độ của crate cập nhật thanh trạng
                        // thái ~mỗi 5% (toast riêng là việc UI — Z1).
                        let weak_p = weak2.clone();
                        let progress: tr_export::mp4::ProgressFn =
                            std::sync::Arc::new(move |stage, done, tot| {
                                let pct = if tot > 0 { done * 100 / tot } else { 0 };
                                let msg = if stage == "compose" {
                                    trf!("Đang xuất MP4… dựng slide {}/{}", done, tot)
                                } else {
                                    trf!("Đang xuất MP4… {}% (khung {}/{})", pct, done, tot)
                                };
                                let wk = weak_p.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(a) = wk.upgrade() {
                                        a.global::<App>().set_status_tick(0); // đang chạy: toast không được tự tắt sau 3,6 s
                                        a.global::<App>().set_status_msg(msg.into());
                                    }
                                });
                            });
                        let opts = tr_export::mp4::Mp4Opts {
                            fps: 30,
                            sec_per_slide: 3.0,
                            transition: trans,
                            bitrate: 8_000_000,
                            progress: Some(progress),
                        };
                        let r = tr_export::load_fonts(BVP_REG, BVP_BOLD).and_then(|f| {
                            tr_export::mp4::export_mp4(
                                &src, &project, res_w, res_h, &aspects, &f, &out, &opts,
                            )
                        });
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(a) = weak2.upgrade() {
                                a.global::<App>().set_status_msg(match &r {
                                    Ok(n) => trf!("Đã xuất MP4 ({} khung) → {}", n, out.file_name().map(|f| f.to_string_lossy()).unwrap_or_default()).into(),
                                    Err(e) => {
                                        // GStreamer chỉ nói «không đổi trạng thái được» dù nguyên nhân thường là thư mục đích: thử ghi thật để biết
                                        // tên riêng + create_new: không bao giờ cắt/xoá tệp có sẵn của người dùng
                                        let probe = out.with_file_name(format!(".tor_probe_{}", std::process::id()));
                                        let why = match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
                                            Ok(_) => { let _ = std::fs::remove_file(&probe); e.clone() }
                                            Err(pe) => pe.to_string(),
                                        };
                                        friendly_write_err(&tr("Xuất"), &why).into()
                                    }
                                });
                            }
                            eprintln!("[M8] export mp4: {:?}", r.as_ref().map(|n| *n).map_err(|e| e.clone()));
                        });
                    }).ok();
                }
                _ => {}
            }
        });
        // S6-01: hộp chọn tệp của hệ điều hành chặn luồng UI ⇒ menu/thẻ vừa đóng vẫn nằm trên màn hình tới khi chọn xong.
        // Hoãn 60 ms cho UI vẽ lại trước khi mở hộp.
        app.global::<App>().on_export_run(move |a| { let f = export_run.clone(); slint::Timer::single_shot(std::time::Duration::from_millis(60), move || f(a)); });
    }
    {
        // ---- M5: autosave 60s — chỉ ghi khi có thay đổi từ lần lưu trước
        let app_h = app.clone_strong();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(60),
            move || {
                // nháp cũ chưa được trả lời ⇒ không ghi đè lên nó. Nhưng người dùng đã bỏ qua thẻ và sửa tiếp
                // ⇒ cất nháp cũ sang «(nháp cũ).pdfsl» để việc mới vẫn có autosave (không phải sửa cả buổi mà không có nháp)
                if RECOVER.with(|r| r.borrow().is_some()) {
                    if HIST.with(|h| h.borrow().changes) == LAST_SAVED.get() || !slides_differ_from_base() {
                        return;
                    }
                    match release_pending_recover(&app_h) {
                        Ok(Some(n)) => app_h.global::<App>().set_status_msg(trf!("Nháp cũ được giữ lại: {}", n).into()),
                        Ok(None) => {}
                        Err(e) => {
                            // không cất được ⇒ giữ nguyên RECOVER (không ghi đè nháp), báo rõ
                            app_h.global::<App>().set_status_msg(trf!("Nháp cũ chưa cất được: {}", e).into());
                            return;
                        }
                    }
                }
                let Some(autosave) = autosave_file() else { return };
                let changes = HIST.with(|h| h.borrow().changes);
                if changes == LAST_SAVED.get() {
                    return;
                }
                // sửa rồi hoàn tác về đúng như lúc mở/lưu ⇒ không có gì để phục hồi: bỏ nháp cũ (nếu có), không ghi mới
                if !slides_differ_from_base() {
                    let _ = std::fs::remove_file(&autosave);
                    LAST_SAVED.set(changes);
                    return;
                }
                // UX 25/10: đợt lưu trước chưa xong thì bỏ nhịp (autosave kế nhịp sau
                // sẽ ghi đủ — không xếp hàng đống việc nặng trên UI)
                if SAVE_IN_FLIGHT.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                do_save_bg(&app_h, autosave.clone(), move |r| match r {
                    Ok(()) => eprintln!("[M5] autosave -> {}", autosave.display()),
                    Err(e) => eprintln!("[M5] autosave FAILED: {e}"),
                });
            },
        );
        std::mem::forget(timer);
    }

    // ---- mở PDF
    // UX 25/10: gộp thư mục PDF (merge_pdfs pdfium) từng chạy NGAY TRÊN UI THREAD trước
    // app.show() ⇒ cửa sổ chờ 9-18 s mới hiện (với bộ lớn). Giờ chỉ đọc danh sách tệp
    // (rẻ); việc gộp chạy luồng nền, xong thì mở tài liệu qua event loop.
    // bấm đúp .pdfsl trong Explorer: Windows chuyển đường dẫn làm đối số ⇒ mở như Tệp > Mở dự án
    let startup_project = pdf_arg
        .as_deref()
        .filter(|a| a.to_ascii_lowercase().ends_with(".pdfsl"))
        .map(std::path::PathBuf::from);
    let pdf_arg = if startup_project.is_some() { None } else { pdf_arg };
    let raw_pdf = if startup_project.is_some() { None } else { pdf_arg.map(std::path::PathBuf::from).or_else(default_pdf) };
    let mut open_started_async = false;
    let pdf_path = match raw_pdf {
        Some(p) if p.is_dir() => {
            let mut entries: Vec<_> = std::fs::read_dir(&p)
                .ok()
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|path| path.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("pdf")).unwrap_or(false))
                .collect();
            entries.sort();
            if !entries.is_empty() {
                // 🔴 L22-2 + L23-5: gộp bằng pdfium (merge_pdfs) — tên theo PID (riêng từng tiến trình)
                let merged = std::env::temp_dir()
                    .join(format!("bo_A1_merged-{}.pdf", std::process::id()));
                let dirname = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.display().to_string());
                let first = entries[0].clone();
                // tệp gộp tạm mang PID ⇒ nháp theo nó mồ côi sau khi sập; nháp của hồ sơ thư mục neo vào tên THƯ MỤC (ổn định giữa các phiên)
                let draft_src = p.join(format!("{dirname}.pdf"));
                let e0 = entries.clone();
                let renderer2 = renderer.clone();
                let weak_m = app.as_weak();
                std::thread::Builder::new()
                    .name("merge-pdfs".into())
                    .spawn(move || {
                        let r = tr_export::merge_pdfs(&e0, &merged);
                        // chữ ký cache thumbnail hợp từ các tệp GỐC (tệp gộp tạm nhúng
                        // ngày giờ/ID của pdfium ⇒ nội dung đổi mỗi phiên)
                        let sigs: Vec<u64> =
                            e0.iter().map(|e| tr_export_sig(e)).collect();
                        let combo = tr_render::combine_sigs(&sigs);
                        let _ = slint::invoke_from_event_loop(move || {
                            let Some(app_h2) = weak_m.upgrade() else { return };
                            match r {
                                Ok(per_source) => {
                                    // L23-2: tên hiển thị = tên THƯ MỤC hồ sơ (không phải tệp tạm + PID)
                                    DISPLAY_NAME.with(|d| *d.borrow_mut() = Some(dirname));
                                    // L33-1: nhãn thumbnail = TÊN TỆP nguồn (thật), theo số trang từng tệp
                                    let mut meta: Vec<(String, u32)> =
                                        Vec::with_capacity(e0.len());
                                    for (e, n) in e0.iter().zip(per_source.iter()) {
                                        let stem = e
                                            .file_stem()
                                            .map(|s| s.to_string_lossy().to_string())
                                            .unwrap_or_else(|| tr("trang PDF"));
                                        meta.push((stem, *n));
                                    }
                                    merge_meta_set(Some(meta));
                                    SOURCE_PDF.with(|s| *s.borrow_mut() = Some(merged.clone()));
                                    AUTOSAVE_SRC.with(|a| *a.borrow_mut() = Some(draft_src.clone()));
                                    eprintln!("[app] opening {}", merged.display());
                                    renderer2.open_with_sig(&merged, Some(combo));
                                    offer_recover(&app_h2, &draft_src);
                                }
                                Err(e) => {
                                    // L23-5: lỗi gộp KHÔNG được im lặng — log cạnh exe + toast
                                    eprintln!(
                                        "[merge] gộp {} tệp thất bại: {e} — rơi về tệp đầu",
                                        e0.len()
                                    );
                                    if let Ok(exe) = std::env::current_exe() {
                                        if let Some(dir) = exe.parent() {
                                            let lf = dir.join("merge_result.log");
                                            if let Ok(mut fp) = std::fs::OpenOptions::new()
                                                .create(true)
                                                .append(true)
                                                .open(&lf)
                                            {
                                                use std::io::Write as _;
                                                let _ = writeln!(
                                                    fp,
                                                    "[{}] {} files: {e}",
                                                    std::time::SystemTime::now()
                                                        .duration_since(std::time::UNIX_EPOCH)
                                                        .map(|d| d.as_secs())
                                                        .unwrap_or(0),
                                                    e0.len()
                                                );
                                            }
                                        }
                                    }
                                    app_h2.global::<App>().set_status_msg(
                                        {
                eprintln!("[merge] {e}");
                tr("Không gộp được hồ sơ — chỉ mở tệp đầu")
            }
                                            .into(),
                                    );
                                    SOURCE_PDF.with(|s| *s.borrow_mut() = Some(first.clone()));
                                    renderer2.open(&first);
                                }
                            }
                        });
                    })
                    .ok();
                open_started_async = true;
                None
            } else {
                merge_meta_set(None);
                Some(p)
            }
        }
        // L33-1: tệp ĐƠN / không tệp — không nhãn theo tên tệp (nhãn P trung tính)
        other => {
            merge_meta_set(None);
            other
        }
    };
    match &pdf_path {
        Some(p) => {
            eprintln!("[app] opening {}", p.display());
            SOURCE_PDF.with(|s| *s.borrow_mut() = Some(p.clone()));
            renderer.open(p);
            offer_recover(&app, p);
        }
        None if open_started_async => {
            // hồ sơ thư mục đang gộp ở luồng nền — cửa sổ hiện NGAY, tài liệu mở xong báo sau
            app.global::<App>().set_file_name(tr("Đang mở hồ sơ…").into());
        }
        None => {
            eprintln!("[app] no pdf given and sample missing; starting empty");
            app.global::<App>().set_file_name("no file".into());
        }
    }
    if let Some(p) = startup_project {
        STARTUP_PROJECT.with(|s| *s.borrow_mut() = Some(p));
        let ro = run_open.clone();
        slint::Timer::single_shot(std::time::Duration::from_millis(0), move || ro());
    }
    // baseline autosave: mock scene ban đầu coi như đã lưu
    LAST_SAVED.set(HIST.with(|h| h.borrow().changes));
    USER_SAVED.set(LAST_SAVED.get());
    BASE_SLIDES.with(|b| *b.borrow_mut() = cur_slides());

    // M7: presenter view (cua so trinh dien) — cai dat callback, TRUOC app.show()
    presenter::setup(&app);

    #[cfg(windows)]
    {
        std::thread::spawn(register_pdfsl_assoc);
        win_prewarm_taskbar_com();
    }
    #[cfg(windows)]
    win_center_before_show(&app);
    eprintln!("[mark] truoc show t={}ms", t0.elapsed().as_millis());
    app.show().expect("show window");
    eprintln!("[mark] sau show t={}ms", t0.elapsed().as_millis());
    if let (Some(w), Some(h)) = (win_w, win_h) {
        app.window().set_size(slint::PhysicalSize::new(w, h));
    }
    #[cfg(windows)]
    win_fix_position_after_show(&app);
    eprintln!("[perf] t+{}ms window shown", t0.elapsed().as_millis());
    launch_log(&format!("cua so da hien t={}ms", t0.elapsed().as_millis()));
    if let Some(msg) = MERGE_ERR.with(|m| m.borrow_mut().take()) {
        // L23-5/hạn chót: toast hiện ngay từ màn đầu (win_kiem chụp lúc 3 s)
        app.global::<App>().set_status_msg(msg.into());
    }
    slint::run_event_loop().expect("event loop");
    launch_log("thoat em");
    // ảnh đệm: dừng tiến trình con + XOÁ SẠCH thư mục đệm của phiên (đóng cửa sổ/Alt+F4 đều về đây)
    tr_render::shutdown();
    // L5-01: thoát êm ⇒ nháp hết cần (kill/sập mới để lại nháp cho lần mở sau)
    if !KEEP_AUTOSAVE.get() {
        if let Some(f) = autosave_file() {
            let _ = std::fs::remove_file(f);
        }
    }

    // L23-3: thoát êm — xoá tệp tạm merge của phiên này (autosave giữ lại cho phục hồi)
    for f in [
        format!("bo_A1_merged-{}.pdf", std::process::id()),
        format!("torreader_merged_add-{}.pdf", std::process::id()),
    ] {
        let _ = std::fs::remove_file(std::env::temp_dir().join(f));
    }
    // dọn xong: thoát luôn, không chạy destructor cửa sổ/GL (S-SOL10-01: kẹt tiến trình sau khi cửa sổ đã đóng)
    std::process::exit(0);
}
