//! M5: tuần tự hoá dự án cho file .pdfsl (project.json trong zip).
//! Toàn bộ toạ độ % slide nên độc lập độ phân giải; cài đặt app (res, transition,
//! ken-burns) lưu kèm để mở lại đúng như lúc lưu.

use crate::markup::Mark;
use crate::{Crop, PlacedPage, Project, Slide};
use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct ProjectIo {
    pub version: u32,
    #[serde(rename = "app")]
    pub app_name: String,
    #[serde(rename = "res-w")]
    pub res_w: i32,
    #[serde(rename = "res-h")]
    pub res_h: i32,
    pub transition: String,
    #[serde(rename = "ken-burns")]
    pub ken_burns: bool,
    /// tên file PDF gốc trong zip (luôn "source.pdf")
    #[serde(rename = "pdf-file")]
    pub pdf_file: String,
    /// tên hiển thị của PDF nguồn lúc lưu (giữ nguyên sau khi mở lại — lỗi #3c)
    #[serde(rename = "source-name", default)]
    pub source_name: String,
    /// aspect (w/h) từng trang PDF gốc — mở lại không cần chờ render
    #[serde(rename = "page-aspects")]
    pub page_aspects: Vec<f32>,
    #[serde(rename = "next-id")]
    pub next_id: u64,
    pub slides: Vec<SlideIo>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct SlideIo {
    pub items: Vec<PlacedPage>,
    pub marks: Vec<Mark>,
}

impl ProjectIo {
    pub fn from_parts(
        project: &Project,
        res_w: i32,
        res_h: i32,
        transition: &str,
        ken_burns: bool,
        page_aspects: &[f32],
        source_name: &str,
    ) -> Self {
        Self {
            version: FORMAT_VERSION,
            app_name: "TorReader Slides".into(),
            res_w,
            res_h,
            transition: transition.into(),
            ken_burns,
            pdf_file: "source.pdf".into(),
            source_name: source_name.into(),
            page_aspects: page_aspects.to_vec(),
            next_id: project.next_id,
            slides: project
                .slides
                .iter()
                // L27-1: mark Chữ RỖNG (chưa gõ chữ) không lưu — vô hình với người
                // dùng nhưng chiếm GHI CHÚ/khung chọn và leo thang qua các phiên.
                .map(|s| SlideIo {
                    items: s.items.clone(),
                    marks: s
                        .marks
                        .iter()
                        .filter(|mk| !mk.is_blank_text())
                        .cloned()
                        .collect(),
                })
                .collect(),
        }
    }

    /// tái tạo Project (slides + next_id); cài đặt app do bên gọi áp lên UI
    pub fn to_project(&self) -> Project {
        Project {
            slides: self
                .slides
                .iter()
                .map(|s| Slide {
                    items: {
                    let mut items = s.items.clone();
                    for it in items.iter_mut() {
                        // file .pdfsl co the tay sua — gia tri vo ly khong duoc vào renderer
                        it.aspect = crate::clamp_aspect(it.aspect);
                        it.w = crate::clamp_w(it.w);
                    }
                    items
                },
                    marks: s.marks.clone(),
                })
                .collect(),
            next_id: self.next_id,
        }
    }

    pub fn to_json(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec_pretty(self)
    }

    pub fn from_json(bytes: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(bytes)
    }
}

// re-export để export crate dùng gọn
pub use crate::markup as markup_types;
pub type IoCrop = Crop;
pub type IoPlacedPage = PlacedPage;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut p = Project::new().with_slide_count(3);
        p.place(0, 1, 4.0, 8.0, 56.0, 1.414);
        let mut m = Mark::default();
        m.pts = vec![[10.0, 10.0], [50.0, 40.0]];
        m.text = "KIEM TRA".into();
        p.add_mark(0, m);
        let io = ProjectIo::from_parts(&p, 1920, 1080, "slide", false, &[1.414, 1.414, 1.414], "");
        let bytes = io.to_json().unwrap();
        let back = ProjectIo::from_json(&bytes).unwrap();
        assert_eq!(back.version, FORMAT_VERSION);
        let p2 = back.to_project();
        assert_eq!(p2.slides[0].items.len(), 1);
        assert_eq!(p2.slides[0].items[0].w, 56.0);
        assert_eq!(p2.slides[0].marks.len(), 1);
        assert_eq!(p2.slides[0].marks[0].text, "KIEM TRA");
        assert_eq!(p2.next_id, p.next_id);
    }

    /// L67-01: sau chuỗi đặt/undo/redo (có Ghi chú/Chữ trắng) lưu → mở lại phải ra đúng trạng thái đang xem,
    /// không mark rỗng, next-id không lùi (id mới không đụng id cũ).
    #[test]
    fn save_load_after_undo_redo() {
        use crate::{markup::Kind, History};
        let mk = |k: Kind, t: &str| {
            let mut m = Mark::default();
            m.kind = k;
            m.text = t.into();
            m.pts = vec![[10.0, 10.0], [40.0, 30.0]];
            m
        };
        let mut p = Project::new().with_slide_count(2);
        let mut h = History::default();
        for (k, t) in [(Kind::Rect, ""), (Kind::Note, "ghi chú"), (Kind::Text, " \t"), (Kind::Note, "")] {
            p.push_op(&mut h);
            p.add_mark(1, mk(k, t));
        }
        for step in 0..6 {
            if step % 3 == 2 { p.redo(&mut h); } else { p.undo(&mut h); }
            let io = ProjectIo::from_parts(&p, 1920, 1080, "slide", false, &[1.4, 1.4], "x");
            let q = ProjectIo::from_json(&io.to_json().unwrap()).unwrap().to_project();
            assert!(q.slides.iter().all(|s| s.marks.iter().all(|m| !m.is_blank_text())), "bước {step}");
            let mut want = p.snapshot();
            for s in &mut want { s.marks.retain(|m| !m.is_blank_text()); }
            assert_eq!(q.snapshot(), want, "bước {step}");
            assert!(q.next_id >= p.next_id);
        }
    }

    #[test]
    fn version_mismatch_detected() {
        let io = ProjectIo::from_parts(&Project::new(), 1920, 1080, "slide", false, &[], "");
        let mut bytes = io.to_json().unwrap();
        // thay version = 99
        let s = String::from_utf8(bytes.clone()).unwrap().replace("\"version\": 1", "\"version\": 99");
        bytes = s.into_bytes();
        let back = ProjectIo::from_json(&bytes).unwrap();
        assert_ne!(back.version, FORMAT_VERSION);
    }

    /// aspect 0/NaN từ file .pdfsl (tay sửa/hỏng) không được vào renderer —
    /// clamp về giới hạn hợp lý khi to_project
    #[test]
    fn absurd_aspect_clamped_on_load() {
        let mut p = Project::new().with_slide_count(1);
        p.place(0, 0, 4.0, 8.0, 56.0, 0.0); // chỗ đặt cũng bị chặn
        assert_eq!(p.slides[0].items[0].aspect, 0.05);
        let mut q = Project::new().with_slide_count(1);
        q.place(0, 0, 4.0, 8.0, 56.0, f32::NAN);
        assert_eq!(q.slides[0].items[0].aspect, 1.414);
        // đường serialize: sửa json trực tiếp thành aspect vô lý
        let io = ProjectIo::from_parts(&p, 1920, 1080, "slide", false, &[], "");
        let json = io.to_json().unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(&json).unwrap();
        v["slides"][0]["items"][0]["aspect"] = serde_json::json!(0.0);
        let io2 = ProjectIo::from_json(&serde_json::to_vec(&v).unwrap()).unwrap();
        let back = io2.to_project();
        assert_eq!(back.slides[0].items[0].aspect, 0.05, "aspect 0 từ file phải bị chặn");
    }

    #[test]
    fn crop_serializes() {
        let c = Crop { left: 0.2, right: 0.0, top: 0.1, bottom: 0.0 };
        let j = serde_json::to_string(&c).unwrap();
        let back: Crop = serde_json::from_str(&j).unwrap();
        assert_eq!(back, c);
    }
}
