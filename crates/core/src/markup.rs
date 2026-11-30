//! Markup M3 (SPEC §4): vector, thuộc slide. Toạ độ pts: % canvas
//! (x theo % chiều rộng, y theo % chiều cao) — độc lập độ phân giải.

use crate::Project;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub id: u64,
    pub kind: Kind,
    pub pts: Vec<[f32; 2]>,
    pub color: [f32; 3],
    pub width: f32,     // độ dày nét 1..20 px
    pub opacity: f32,   // 0.1..1
    pub fill: bool,
    pub fill_color: [f32; 3],
    pub dash: u8,       // 0 liền, 1 gạch, 2 chấm
    pub arrows: u8,     // line/arrow: 0 không, 1 một đầu, 2 hai đầu
    pub radius: f32,    // cloud: bán kính vòm (phần chiều cao bbox, 0.05..0.5)
    pub font_size: f32, // text/note: cỡ chữ px
    pub bold: bool,
    pub text: String,
}

impl Default for Mark {
    fn default() -> Self {
        Self {
            id: 0,
            kind: Kind::Pen,
            pts: Vec::new(),
            color: [0.898, 0.282, 0.302], // #E5484D
            width: 3.0,
            opacity: 1.0,
            fill: false,
            fill_color: [1.0, 0.698, 0.239], // #FFB224
            dash: 0,
            arrows: 1,
            radius: 0.12,
            font_size: 18.0,
            bold: true,
            text: String::new(),
        }
    }
}

impl Mark {
    /// L67-01: Chữ/Ghi chú không có ký tự nhìn thấy (rỗng, chỉ dấu cách/tab/xuống dòng) = rác vô hình.
    pub fn is_blank_text(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Note) && self.text.trim().is_empty()
    }

    pub fn is_path_kind(&self) -> bool {
        matches!(
            self.kind,
            Kind::Pen
                | Kind::Highlighter
                | Kind::Line
                | Kind::Arrow
                | Kind::Rect
                | Kind::Ellipse
                | Kind::Cloud
        )
    }

    pub fn is_text_kind(&self) -> bool {
        matches!(self.kind, Kind::Text | Kind::Note)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Select,
    Pen,
    Highlighter,
    Line,
    Arrow,
    Rect,
    Ellipse,
    Cloud,
    Text,
    Note,
    Eraser,
}

pub fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Select => "select",
        Kind::Pen => "pen",
        Kind::Highlighter => "hi",
        Kind::Line => "line",
        Kind::Arrow => "arrow",
        Kind::Rect => "rect",
        Kind::Ellipse => "ellipse",
        Kind::Cloud => "cloud",
        Kind::Text => "text",
        Kind::Note => "note",
        Kind::Eraser => "eraser",
    }
}

pub fn kind_from_name(s: &str) -> Option<Kind> {
    Some(match s {
        "pen" => Kind::Pen,
        "hi" => Kind::Highlighter,
        "line" => Kind::Line,
        "arrow" => Kind::Arrow,
        "rect" => Kind::Rect,
        "ellipse" => Kind::Ellipse,
        "cloud" => Kind::Cloud,
        "text" => Kind::Text,
        "note" => Kind::Note,
        _ => return None,
    })
}

impl Project {
    pub fn add_mark(&mut self, slide: usize, mut m: Mark) -> u64 {
        self.next_id += 1;
        m.id = self.next_id;
        if let Some(sl) = self.slides.get_mut(slide) {
            sl.marks.push(m);
        }
        self.next_id
    }

    pub fn find_mark_mut(&mut self, slide: usize, id: u64) -> Option<&mut Mark> {
        self.slides
            .get_mut(slide)?
            .marks
            .iter_mut()
            .find(|m| m.id == id)
    }

    pub fn find_mark(&self, slide: usize, id: u64) -> Option<&Mark> {
        self.slides.get(slide)?.marks.iter().find(|m| m.id == id)
    }

    pub fn set_mark(&mut self, slide: usize, id: u64, f: impl FnOnce(&mut Mark)) -> bool {
        match self.find_mark_mut(slide, id) {
            Some(m) => {
                f(m);
                true
            }
            None => false,
        }
    }

    /// L27-1: xoá các mark Chữ RỖNG (chưa gõ chữ) của slide — trả về true nếu có xoá.
    /// Chữ rỗng = item vô hình chiếm GHI CHÚ/khung chọn và leo thang qua các phiên lưu.
    pub fn remove_empty_text_marks(&mut self, slide: usize) -> bool {
        let Some(sl) = self.slides.get_mut(slide) else { return false };
        let before = sl.marks.len();
        sl.marks
            .retain(|m| !m.is_blank_text());
        before != sl.marks.len()
    }

    pub fn remove_mark(&mut self, slide: usize, id: u64) -> bool {
        let sl = match self.slides.get_mut(slide) {
            Some(sl) => sl,
            None => return false,
        };
        let n = sl.marks.len();
        sl.marks.retain(|m| m.id != id);
        sl.marks.len() != n
    }

    pub fn clear_marks(&mut self, slide: usize) -> bool {
        match self.slides.get_mut(slide) {
            Some(sl) => {
                let had = !sl.marks.is_empty();
                sl.marks.clear();
                had
            }
            None => false,
        }
    }

    pub fn mark_to_front(&mut self, slide: usize, id: u64) -> bool {
        let sl = match self.slides.get_mut(slide) {
            Some(sl) => sl,
            None => return false,
        };
        if let Some(i) = sl.marks.iter().position(|m| m.id == id) {
            let m = sl.marks.remove(i);
            sl.marks.push(m);
            true
        } else {
            false
        }
    }

    pub fn mark_to_back(&mut self, slide: usize, id: u64) -> bool {
        let sl = match self.slides.get_mut(slide) {
            Some(sl) => sl,
            None => return false,
        };
        if let Some(i) = sl.marks.iter().position(|m| m.id == id) {
            let m = sl.marks.remove(i);
            sl.marks.insert(0, m);
            true
        } else {
            false
        }
    }

    /// mark dưới điểm (x%, y%) — bán kính hit ~ nửa độ dày + 6px quy đổi
    pub fn mark_at(&self, slide: usize, x: f32, y: f32) -> Option<u64> {
        let sl = self.slides.get(slide)?;
        for m in sl.marks.iter().rev() {
            if m.is_text_kind() {
                let (bx, by, bw, bh) = mark_bbox(m);
                let bw = bw.max(m.text.len() as f32 * 0.0).max(8.0);
                let bh = bh.max(m.font_size / 4.88);
                if x >= bx - 1.0 && x <= bx + bw + 1.0 && y >= by - 1.0 && y <= by + bh + 1.0 {
                    return Some(m.id);
                }
                continue;
            }
            let hit_r = (m.width * 0.5 + 6.0) / 8.74; // % canvas — các nhánh so %
            // 🔴 eraser chết (quét nút 24/10): seg_dist trả PX ẢO (874×488) nhưng
            // hit_r cũ là % ⇒ bán kính hít nhỏ hơn ~8,74×, chỉ hit trúng tâm tuyệt đối.
            let hit_r_vp = hit_r * 8.74; // cùng bán kính, đơn vị px ảo cho seg_dist
            let pts = if m.pts.len() >= 2 { &m.pts[..] } else { continue };
            if matches!(m.kind, Kind::Rect | Kind::Cloud) {
                // hit vien bbox: tren/duoi (y gan by/by+bh, x trong day) hoac trai/phai
                let (bx, by, bw, bh) = mark_bbox(m);
                let on_tb = ((y - by).abs() <= hit_r || (y - (by + bh)).abs() <= hit_r)
                    && x >= bx - hit_r
                    && x <= bx + bw + hit_r;
                let on_lr = ((x - bx).abs() <= hit_r || (x - (bx + bw)).abs() <= hit_r)
                    && y >= by - hit_r
                    && y <= by + bh + hit_r;
                if on_tb || on_lr {
                    return Some(m.id);
                }
                continue;
            }
            if matches!(m.kind, Kind::Ellipse) {
                let (bx, by, bw, bh) = mark_bbox(m);
                let rx = (bw / 2.0).max(0.5);
                let ry = (bh / 2.0).max(0.5);
                let cx = bx + rx;
                let cy = by + ry;
                let v = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
                // khoảng cách xấp xỉ tới viền, đổi sang px ảo để cùng bán kính hít với nét/Khung
                if (v - 1.0).abs() * (rx * 8.74).min(ry * 4.88) <= hit_r_vp {
                    return Some(m.id);
                }
                continue;
            }
            for (a, b) in pts.iter().zip(pts.iter().skip(1)) {
                if seg_dist(x, y, a[0], a[1], b[0], b[1]) <= hit_r_vp {
                    return Some(m.id);
                }
            }
        }
        None
    }
}

/// khoảng cách điểm-đoạn thẳng, quy đổi % sang px ảo (canvas ~874x488 đơn vị)
fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    const SX: f32 = 8.74; // % -> "px": 100% ~ 874
    const SY: f32 = 4.88; // 100% ~ 488
    let (ax, ay, bx, by) = (ax * SX, ay * SY, bx * SX, by * SY);
    let (px, py) = (px * SX, py * SY);
    let (dx, dy) = (bx - ax, by - ay);
    let l2 = dx * dx + dy * dy;
    let t = if l2 <= 0.0 {
        0.0
    } else {
        ((px - ax) * dx + (py - ay) * dy) / l2
    }
    .clamp(0.0, 1.0);
    let (cx, cy) = (ax + t * dx, ay + t * dy);
    let (ex, ey) = (px - cx, py - cy);
    (ex * ex + ey * ey).sqrt()
}

/// bbox của mark theo % canvas
pub fn mark_bbox(m: &Mark) -> (f32, f32, f32, f32) {
    let mut minx = f32::MAX;
    let mut miny = f32::MAX;
    let mut maxx = f32::MIN;
    let mut maxy = f32::MIN;
    for p in &m.pts {
        minx = minx.min(p[0]);
        miny = miny.min(p[1]);
        maxx = maxx.max(p[0]);
        maxy = maxy.max(p[1]);
    }
    if minx > maxx {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        (minx, miny, maxx - minx, maxy - miny)
    }
}

/// Mây (revision cloud): các cung bezier bậc 3 `[a, c1, c2, b]` trong hệ px của hộp bw×bh — MỘT công thức cho
/// màn hình, PNG/JPG, PDF vector. `radius` (0.05..0.5) quyết định bề rộng vòm = 3,5 × bán kính ⇒ tăng/giảm vòm
/// luôn đổi số vòm (bản cũ lấy mẫu chu vi 8/6/8/6 điểm cố định nên nấc ±0,02 gần như không đổi gì).
/// `ks` = hệ số quy đổi sàn 4/8 px của màn hình (canvas ≈ 960 px) sang hệ đang vẽ.
pub fn cloud_segments(bw: f32, bh: f32, radius: f32, ks: f32) -> Vec<[(f32, f32); 4]> {
    if !(bw > 0.5 && bh > 0.5) {
        return Vec::new();
    }
    let r = (radius.clamp(0.05, 0.5) * bw.min(bh) / 2.0).max(4.0 * ks);
    let step = (3.5 * r).max(8.0 * ks);
    let sp = (step / 8.0).max(0.5);
    let mut ring: Vec<(f32, f32)> = Vec::new();
    for (sx, sy, ex, ey) in [(0.0, 0.0, bw, 0.0), (bw, 0.0, bw, bh), (bw, bh, 0.0, bh), (0.0, bh, 0.0, 0.0)] {
        let n = (((ex - sx).abs() + (ey - sy).abs()) / sp).ceil().max(1.0) as usize;
        for i in 0..n {
            let t = i as f32 / n as f32;
            ring.push((sx + (ex - sx) * t, sy + (ey - sy) * t));
        }
    }
    ring.push(ring[0]);
    let (ccx, ccy) = (bw / 2.0, bh / 2.0);
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < ring.len() {
        let a = ring[i];
        let mut j = i + 1;
        while j + 1 < ring.len() {
            let d = ((ring[j].0 - a.0).powi(2) + (ring[j].1 - a.1).powi(2)).sqrt();
            if d >= step {
                break;
            }
            j += 1;
        }
        let b = ring[j];
        let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-3);
        // pháp tuyến hướng RA NGOÀI hộp, độ phồng tỉ lệ với dây cung (vòm đều dù hộp to hay nhỏ)
        let (mut nx, mut ny) = (-(b.1 - a.1) / len, (b.0 - a.0) / len);
        if nx * (mx - ccx) + ny * (my - ccy) < 0.0 {
            nx = -nx;
            ny = -ny;
        }
        let off = len * 0.5;
        out.push([
            a,
            (a.0 + (mx - a.0) * 0.2 + nx * off, a.1 + (my - a.1) * 0.2 + ny * off),
            (b.0 - (b.0 - mx) * 0.2 + nx * off, b.1 - (b.1 - my) * 0.2 + ny * off),
            b,
        ]);
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_with_pen() -> Project {
        let mut p = Project::new().with_slide_count(1);
        let mut m = Mark::default();
        m.kind = Kind::Pen;
        m.pts = vec![[40.0, 50.0], [60.0, 50.0]];
        m.width = 3.0;
        p.add_mark(0, m);
        p
    }

    /// Eraser chết trước đây: mark_at so khoảng cách px-ảo (874) với hit_r (%) —
    /// bán kính hít nhỏ ~8,74×. Bấm cách tâm nét ~2-4px ảo phải HIT, xa phải MISS.
    #[test]
    fn mark_at_pen_hits_near_centerline() {
        let p = project_with_pen();
        let hit = p.mark_at(0, 50.0, 50.6); // ~3px ảo dưới tâm nét (bán kính 7.5)
        assert!(hit.is_some(), "bấm gần tâm nét phải hit (eraser/chọn)");
        let miss = p.mark_at(0, 50.0, 54.0); // ~19.5px ảo — ngoài bán kính
        assert!(miss.is_none(), "bấm xa nét không được hit");
        let on_line = p.mark_at(0, 45.0, 50.0);
        assert!(on_line.is_some(), "bấm trúng tâm phải hit");
    }

    /// Elip trước đây hít chỉ ~2px ảo (nửa Khung/Bút): bấm cách viền ~3px ảo phải HIT (Tẩy/chọn).
    #[test]
    fn mark_at_ellipse_hits_near_outline() {
        let mut p = Project::new().with_slide_count(1);
        let mut m = Mark::default();
        m.kind = Kind::Ellipse;
        m.pts = vec![[30.0, 30.0], [70.0, 70.0]];
        m.width = 3.0;
        p.add_mark(0, m);
        assert!(p.mark_at(0, 50.0, 30.6).is_some(), "trong viền ~3px ảo phải hit");
        assert!(p.mark_at(0, 50.0, 29.4).is_some(), "ngoài viền ~3px ảo phải hit");
        assert!(p.mark_at(0, 50.0, 50.0).is_none(), "tâm Elip rỗng không hit");
        assert!(p.mark_at(0, 50.0, 25.0).is_none(), "xa viền không hit");
    }

    /// Ghi chú/Chữ rỗng bị bỏ khi bỏ chọn; ghi chú đã có chữ và nét khác giữ nguyên.
    #[test]
    fn remove_empty_drops_empty_note_keeps_filled() {
        let mut p = project_with_pen();
        for (k, t) in [(Kind::Note, ""), (Kind::Note, "x"), (Kind::Text, "")] {
            let mut m = Mark::default();
            m.kind = k;
            m.text = t.into();
            m.pts = vec![[10.0, 10.0], [30.0, 20.0]];
            p.add_mark(0, m);
        }
        assert!(p.remove_empty_text_marks(0));
        assert_eq!(p.slides[0].marks.len(), 2);
        // L67-01: chỉ dấu cách/tab/xuống dòng cũng bị bỏ
        for t in ["   ", "\t\n ", "\n"] {
            let mut m = Mark::default();
            m.kind = Kind::Note;
            m.text = t.into();
            m.pts = vec![[10.0, 10.0], [30.0, 20.0]];
            p.add_mark(0, m);
        }
        assert!(p.remove_empty_text_marks(0));
        assert_eq!(p.slides[0].marks.len(), 2);
    }

    /// Vòm mây: tăng/giảm `radius` PHẢI đổi số vòm (bản cũ: 0 thay đổi trong cả dải 0,10..0,30 trên hộp 220×110).
    #[test]
    fn cloud_radius_changes_bump_count() {
        let n = |r: f32| cloud_segments(220.0, 110.0, r, 1.0).len();
        assert!(n(0.08) > n(0.12) && n(0.12) > n(0.16) && n(0.16) > n(0.30), "{} {} {} {}", n(0.08), n(0.12), n(0.16), n(0.30));
        let segs = cloud_segments(220.0, 110.0, 0.12, 1.0);
        for w in segs.windows(2) {
            assert_eq!(w[0][3], w[1][0], "cung liền nhau");
        }
        assert_eq!(segs.first().unwrap()[0], segs.last().unwrap()[3], "vòng khép kín");
    }
}
