//! Mô hình dữ liệu TorReader Slides: Project, Slide, PlacedPage.
//! Không phụ thuộc UI. Toạ độ lưu theo % slide (độc lập độ phân giải),
//! aspect lưu tỉ lệ w/h của trang PDF gốc. Chứa undo/redo từ M2.

use serde::{Deserialize, Serialize};

/// Một trang PDF đặt lên slide.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacedPage {
    pub id: u64,
    /// chỉ số trang (0-based) trong PDF gốc
    pub page: u32,
    /// góc trên-trái, % chiều rộng slide
    pub x: f32,
    /// góc trên-trái, % chiều cao slide
    pub y: f32,
    /// chiều rộng, % chiều rộng slide
    pub w: f32,
    /// tỉ lệ w/h HIỂN THỊ (đổi theo crop hoặc scale tự do)
    pub aspect: f32,
    /// crop theo tỉ lệ trang gốc: 0.0..0.8 mỗi cạnh
    pub crop: Crop,
    /// thứ tự vẽ trong slide (lớn = trên cùng)
    pub z: u32,
}

impl PlacedPage {
    /// tỉ lệ w/h của vùng crop trong trang gốc
    pub fn visible_vw_vh(&self) -> (f32, f32) {
        let vw = (1.0 - self.crop.left - self.crop.right).max(0.05);
        let vh = (1.0 - self.crop.top - self.crop.bottom).max(0.05);
        (vw, vh)
    }
}

/// Crop theo tỉ lệ trang: 0.0..0.8 mỗi cạnh (tỷ lệ phần trang bị cắt).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Crop {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl Crop {
    pub fn is_none(&self) -> bool {
        self.left == 0.0 && self.right == 0.0 && self.top == 0.0 && self.bottom == 0.0
    }
    /// tỉ lệ w/h của vùng nhìn thấy
    pub fn visible_aspect(&self, page_aspect: f32) -> f32 {
        let vw = (1.0 - self.left - self.right).max(0.05);
        let vh = (1.0 - self.top - self.bottom).max(0.05);
        page_aspect * vw / vh
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Slide {
    pub items: Vec<PlacedPage>,
    pub marks: Vec<crate::markup::Mark>, // M3
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Project {
    pub slides: Vec<Slide>,
    pub next_id: u64,
}

/// giới hạn đặt trang: w 6..120 %, x/y 0..85 %
pub const W_MIN: f32 = 6.0;
pub const W_MAX: f32 = 120.0;
pub const POS_MAX: f32 = 85.0;

pub fn clamp_pos(v: f32) -> f32 {
    v.clamp(0.0, POS_MAX)
}

pub fn clamp_w(v: f32) -> f32 {
    v.clamp(W_MIN, W_MAX)
}

/// tỉ lệ w/h hiển thị: mọi đường đặt (place/set_item/serialize) đều qua đây —
/// aspect 0 hoặc NaN làm chia-0 ở raster (dh = inf) và PDF xuất hỏng
pub fn clamp_aspect(v: f32) -> f32 {
    if !v.is_finite() {
        return 1.414; // A1 mặc định — giá trị vô lý từ tệp/hàm gọi
    }
    v.clamp(0.05, 1000.0)
}

impl Project {
    pub fn new() -> Self {
        Self {
            slides: vec![Slide::default()],
            next_id: 1,
        }
    }

    pub fn with_slide_count(mut self, n: usize) -> Self {
        while self.slides.len() < n {
            self.slides.push(Slide::default());
        }
        self
    }

    /// Đặt 1 trang lên slide, trả về id. Toạ độ được kẹp trong biên hợp lệ.
    pub fn place(
        &mut self,
        slide: usize,
        page: u32,
        x: f32,
        y: f32,
        w: f32,
        aspect: f32,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let z = self
            .slides
            .get(slide)
            .map(|s| s.items.iter().map(|i| i.z).max().unwrap_or(0) + 1)
            .unwrap_or(1);
        let item = PlacedPage {
            id,
            page,
            x: clamp_pos(x),
            y: clamp_pos(y),
            w: clamp_w(w),
            aspect: clamp_aspect(aspect),
            crop: Crop::default(),
            z,
        };
        let s = match self.slides.get_mut(slide) {
            Some(s) => s,
            None => self.slides.last_mut().unwrap(),
        };
        s.items.push(item);
        id
    }

    pub fn remove(&mut self, slide: usize, id: u64) -> bool {
        let Some(s) = self.slides.get_mut(slide) else {
            return false;
        };
        let before = s.items.len() + s.marks.len();
        s.items.retain(|i| i.id != id);
        s.marks.retain(|m| m.id != id);
        before != s.items.len() + s.marks.len()
    }
}

/// Undo/redo theo snapshot toàn bộ slides (items + marks), tối đa 100 bước.
/// Gesture (kéo di chuyển/scale/crop): gọi `begin_op` lúc nhấn, `commit_op` lúc thả —
/// chỉ ghi vào undo nếu trạng thái thật sự thay đổi.
/// `changes` đếm mọi lần ghi undo/redo — M5 autosave so với mốc lưu cuối.
#[derive(Default)]
pub struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pending: Option<Snapshot>,
    pub changes: u64,
}

pub type Snapshot = Vec<Slide>;

impl History {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
}

impl Project {
    pub fn snapshot(&self) -> Snapshot {
        self.slides.clone()
    }

    pub fn restore(&mut self, snap: Snapshot) {
        self.slides = snap;
    }

    pub fn find(&self, slide: usize, id: u64) -> Option<&PlacedPage> {
        self.slides
            .get(slide)?
            .items
            .iter()
            .find(|i| i.id == id)
    }

    pub fn slide_items(&self, slide: usize) -> &[PlacedPage] {
        match self.slides.get(slide) {
            Some(s) => &s.items,
            None => &[],
        }
    }

    pub fn find_mut(&mut self, slide: usize, id: u64) -> Option<&mut PlacedPage> {
        self.slides
            .get_mut(slide)?
            .items
            .iter_mut()
            .find(|i| i.id == id)
    }

    // ---- history
    pub fn begin_op(&mut self, hist: &mut History) {
        hist.pending = Some(self.snapshot());
    }

    /// commit gesture nếu có thay đổi; trả về true nếu đã ghi
    pub fn commit_op(&mut self, hist: &mut History) -> bool {
        if let Some(pending) = hist.pending.take() {
            if pending != self.snapshot() {
                hist.undo.push(pending);
                hist.redo.clear();
                hist.changes += 1;
                if hist.undo.len() > 100 {
                    hist.undo.remove(0);
                }
                return true;
            }
        }
        false
    }

    /// huỷ gesture: bỏ pending (người gọi tự restore snapshot nếu cần)
    pub fn take_pending(&mut self, hist: &mut History) -> Option<Snapshot> {
        hist.pending.take()
    }

    /// bỏ entry undo cuối (Esc huỷ gesture ĐÃ commit: entry cuối là snapshot trước
    /// gesture, việc restore do bên gọi đảm nhiệm; xoá luôn redo)
    pub fn drop_last_undo(&mut self, hist: &mut History) {
        hist.undo.pop();
        hist.redo.clear();
    }

    /// bỏ entry undo cuối nếu nó giống hệt trạng thái hiện tại (op đã bị tự dọn, vd Chữ rỗng
    /// bị Esc/bỏ chọn xoá) — tránh bước Ctrl+Z «ma» không đổi gì thấy được
    pub fn drop_noop_undo(&self, hist: &mut History) {
        if hist.undo.last().is_some_and(|s| *s == self.snapshot()) {
            hist.undo.pop();
        }
    }

    /// op tức thời: lưu snapshot trước khi đổi (gọi TRƯỚC khi mutate)
    pub fn push_op(&mut self, hist: &mut History) {
        hist.undo.push(self.snapshot());
        hist.redo.clear();
        hist.changes += 1;
        if hist.undo.len() > 100 {
            hist.undo.remove(0);
        }
    }

    /// gộp các nudge phím liên tiếp trên cùng item thành 1 bước undo
    /// (`last` = (id, thời điểm, hist.changes sau nudge trước)); op nào khác chen vào → changes lệch → bước mới.
    pub fn push_nudge(&mut self, hist: &mut History, id: u64, last: &mut Option<(u64, std::time::Instant, u64)>) {
        let now = std::time::Instant::now();
        let merge = matches!(last, Some((i, t, c)) if *i == id && *c == hist.changes && now.duration_since(*t).as_millis() < 800);
        if !merge {
            self.push_op(hist);
        }
        *last = Some((id, now, hist.changes));
    }

    /// L67-01: đẩy trạng thái hiện tại sang chồng đối diện, BỎ Ghi chú/Chữ rỗng (khối vô hình chưa gõ chữ) —
    /// không thì Ctrl+Y sau «Hoàn tác đặt Ghi chú» hồi sinh khối đỏ trơ. Nếu chỉ khác ở mark rỗng thì không đẩy gì.
    fn keep_other_side(&self, target: &Snapshot, stack: &mut Vec<Snapshot>) {
        let mut cur = self.snapshot();
        for sl in &mut cur {
            sl.marks.retain(|m| !m.is_blank_text());
        }
        if cur != *target {
            stack.push(cur);
        }
    }

    pub fn undo(&mut self, hist: &mut History) -> bool {
        match hist.undo.pop() {
            Some(snap) => {
                self.keep_other_side(&snap, &mut hist.redo);
                hist.changes += 1;
                self.restore(snap);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, hist: &mut History) -> bool {
        match hist.redo.pop() {
            Some(snap) => {
                self.keep_other_side(&snap, &mut hist.undo);
                hist.changes += 1;
                self.restore(snap);
                true
            }
            None => false,
        }
    }

    // ---- mutations (không tự push — caller quyết định)
    pub fn move_item(&mut self, slide: usize, id: u64, dx: f32, dy: f32) -> bool {
        match self.find_mut(slide, id) {
            Some(it) => {
                it.x = clamp_pos(it.x + dx);
                it.y = clamp_pos(it.y + dy);
                true
            }
            None => false,
        }
    }

    /// đặt vị trí tuyệt đối (%) — dùng cho kéo chuột: target hội tụ, không tích luỹ sai số
    pub fn move_item_at(&mut self, slide: usize, id: u64, x: f32, y: f32) -> bool {
        match self.find_mut(slide, id) {
            Some(it) => {
                it.x = clamp_pos(x);
                it.y = clamp_pos(y);
                true
            }
            None => false,
        }
    }

    pub fn set_item(&mut self, slide: usize, id: u64, f: impl FnOnce(&mut PlacedPage)) -> bool {
        match self.find_mut(slide, id) {
            Some(it) => {
                f(it);
                true
            }
            None => false,
        }
    }

    pub fn remove_item(&mut self, slide: usize, id: u64) -> bool {
        match self.slides.get_mut(slide) {
            Some(s) => {
                let before = s.items.len();
                s.items.retain(|i| i.id != id);
                before != s.items.len()
            }
            None => false,
        }
    }

    /// nhân bản item: đặt lệch +2%/+2%, trả về id mới
    pub fn duplicate_item(&mut self, slide: usize, id: u64) -> Option<u64> {
        let src = self
            .slides
            .get(slide)?
            .items
            .iter()
            .find(|i| i.id == id)?
            .clone();
        let new_id = self.next_id;
        self.next_id += 1;
        let mut it = src.clone();
        it.id = new_id;
        it.x = clamp_pos(it.x + 2.0);
        it.y = clamp_pos(it.y + 2.0);
        let z = self
            .slides
            .get(slide)
            .map(|s| s.items.iter().map(|i| i.z).max().unwrap_or(0) + 1)
            .unwrap_or(1);
        it.z = z;
        self.slides.get_mut(slide)?.items.push(it);
        Some(new_id)
    }

    /// đưa item lên trên cùng / xuống đáy (theo z)
    pub fn reorder(&mut self, slide: usize, id: u64, to_front: bool) -> bool {
        let Some(s) = self.slides.get_mut(slide) else { return false };
        let zmax = s.items.iter().map(|i| i.z).max().unwrap_or(0);
        let zmin = s.items.iter().map(|i| i.z).min().unwrap_or(0);
        match s.items.iter_mut().find(|i| i.id == id) {
            Some(it) => {
                if to_front {
                    it.z = zmax + 1;
                } else {
                    it.z = zmin.saturating_sub(1);
                }
                true
            }
            None => false,
        }
    }
}

pub mod markup;
pub mod io;


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_assigns_ids_and_clamps() {
        let mut p = Project::new();
        let id = p.place(0, 0, -5.0, 200.0, 300.0, 1.414);
        assert_eq!(id, 1);
        let it = &p.slides[0].items[0];
        assert_eq!(it.x, 0.0);
        assert_eq!(it.y, POS_MAX);
        assert_eq!(it.w, W_MAX);
        let id2 = p.place(9, 1, 10.0, 10.0, 34.0, 1.414); // slide không tồn tại -> rơi về slide cuối
        assert_eq!(id2, 2);
        assert_eq!(p.slides[0].items.len(), 2);
    }

    #[test]
    fn history_undo_redo() {
        let mut p = Project::new();
        let mut h = History::default();
        p.begin_op(&mut h);
        p.place(0, 0, 10.0, 10.0, 34.0, 1.414);
        assert!(p.commit_op(&mut h));
        assert_eq!(p.slide_items(0).len(), 1);
        assert!(p.undo(&mut h));
        assert_eq!(p.slide_items(0).len(), 0);
        assert!(p.redo(&mut h));
        assert_eq!(p.slide_items(0).len(), 1);
        // gesture không đổi gì -> không ghi vào undo
        p.begin_op(&mut h);
        assert!(!p.commit_op(&mut h));
        assert!(p.undo(&mut h));
        assert_eq!(p.slide_items(0).len(), 0);
    }

    /// L67-01: Hoàn tác việc đặt Ghi chú rỗng rồi Làm lại không được hồi sinh khối rỗng.
    #[test]
    fn redo_does_not_resurrect_blank_note() {
        let mut p = Project::new();
        let mut h = History::default();
        p.push_op(&mut h);
        let mut m = crate::markup::Mark::default();
        m.kind = crate::markup::Kind::Note;
        m.pts = vec![[10.0, 10.0], [30.0, 20.0]];
        p.add_mark(0, m);
        assert!(p.undo(&mut h));
        assert!(p.slides[0].marks.is_empty());
        assert!(!p.redo(&mut h), "không có gì để làm lại");
        assert!(p.slides[0].marks.is_empty());
    }

    /// L67-01: Chữ chỉ có dấu cách/tab/xuống dòng cũng không được hồi sinh qua Ctrl+Y; mark thật vẫn giữ.
    #[test]
    fn redo_does_not_resurrect_whitespace_text() {
        use crate::markup::{Kind, Mark};
        for txt in ["", "  ", "\t", "\n\n", " \t\n "] {
            let mut p = Project::new();
            let mut h = History::default();
            p.push_op(&mut h);
            let mut r = Mark::default();
            r.kind = Kind::Rect;
            r.pts = vec![[5.0, 5.0], [20.0, 20.0]];
            p.add_mark(0, r);
            p.push_op(&mut h);
            let mut m = Mark::default();
            m.kind = Kind::Text;
            m.text = txt.into();
            m.pts = vec![[10.0, 10.0], [30.0, 20.0]];
            p.add_mark(0, m);
            assert!(p.undo(&mut h));
            assert_eq!(p.slides[0].marks.len(), 1, "undo giữ Khung ({txt:?})");
            assert!(!p.redo(&mut h), "Chữ trắng không hồi sinh ({txt:?})");
            assert_eq!(p.slides[0].marks.len(), 1);
            assert!(p.undo(&mut h));
            assert!(p.slides[0].marks.is_empty());
            assert!(p.redo(&mut h), "Khung redo được ({txt:?})");
            assert_eq!(p.slides[0].marks.len(), 1);
        }
    }

    #[test]
    fn history_cap_100() {
        let mut p = Project::new();
        let mut h = History::default();
        for _ in 0..150 {
            p.begin_op(&mut h);
            p.place(0, 0, 10.0, 10.0, 34.0, 1.414);
            p.commit_op(&mut h);
        }
        assert_eq!(h.undo.len(), 100);
        let mut undone = 0;
        while p.undo(&mut h) {
            undone += 1;
        }
        assert_eq!(undone, 100);
        assert_eq!(p.slide_items(0).len(), 150 - 100);
        // redo đủ 100 bước phải về đúng trạng thái trước undo (B4: ≥100 bước có đối chiếu)
        let mut redone = 0;
        while p.redo(&mut h) {
            redone += 1;
            assert_eq!(p.slide_items(0).len(), 50 + redone);
        }
        assert_eq!(redone, 100);
        assert_eq!(p.slide_items(0).len(), 150);
    }

    #[test]
    fn move_duplicate_reorder() {
        let mut p = Project::new();
        let id1 = p.place(0, 0, 10.0, 10.0, 34.0, 1.414);
        let id2 = p.place(0, 1, 50.0, 10.0, 34.0, 1.414);
        assert!(p.move_item(0, id1, 5.0, -3.0));
        let it = p.find(0, id1).unwrap();
        assert_eq!(it.x, 15.0);
        assert_eq!(it.y, 7.0);
        let id3 = p.duplicate_item(0, id1).unwrap();
        assert_ne!(id3, id1);
        assert!(p.reorder(0, id2, true));
        assert!(p.find(0, id2).unwrap().z > p.find(0, id1).unwrap().z);
        assert!(p.reorder(0, id2, false));
        assert!(p.find(0, id2).unwrap().z < p.find(0, id1).unwrap().z);
        assert!(p.remove_item(0, id3));
        assert!(p.find(0, id3).is_none());
    }

    #[test]
    fn crop_math() {
        let mut p = Project::new();
        let id = p.place(0, 0, 10.0, 10.0, 34.0, 1.414);
        p.set_item(0, id, |it| {
            it.crop = Crop { left: 0.2, right: 0.0, top: 0.0, bottom: 0.25 };
            let (vw, vh) = it.visible_vw_vh();
            it.aspect = it.aspect * vw / vh;
        });
        let it = p.find(0, id).unwrap();
        let (vw, vh) = it.visible_vw_vh();
        assert!((vw - 0.8).abs() < 1e-5 && (vh - 0.75).abs() < 1e-5);
        assert!((it.aspect - 1.414 * 0.8 / 0.75).abs() < 1e-3);
    }

    #[test]
    fn crop_aspect_math() {
        let c = Crop {
            left: 0.1,
            right: 0.1,
            ..Default::default()
        };
        assert!((c.visible_aspect(1.414) - 1.414 * 0.8).abs() < 1e-4);
        assert!(Crop::default().is_none());
    }
}
