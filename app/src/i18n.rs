//! i18n (VI/EN): MỘT bảng chuỗi duy nhất = `app/i18n/en/LC_MESSAGES/torreader-slides.po`.
//! msgid = chuỗi tiếng Việt gốc, msgstr = tiếng Anh. `.slint` dùng `@tr("…")` (Slint nhúng chính tệp .po lúc build,
//! đổi ngôn ngữ ngay qua `select_bundled_translation`); mã Rust dùng `tr("…")` / `trf!("… {}", a)` đọc cùng tệp.
//! Chuỗi không có trong bảng ⇒ trả nguyên văn (test `bang_chuoi` bắt thiếu).

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

const PO: &str = include_str!("../i18n/en/LC_MESSAGES/torreader-slides.po");

static EN: AtomicBool = AtomicBool::new(false);

pub fn is_en() -> bool {
    EN.load(Ordering::Relaxed)
}
pub fn set_en(en: bool) {
    EN.store(en, Ordering::Relaxed)
}

/// Phân tích .po tối thiểu: msgid/msgstr (có dòng nối), bỏ comment và msgctxt.
fn parse_po(src: &str) -> HashMap<String, String> {
    fn unq(l: &str) -> String {
        let l = l.trim();
        let l = l.strip_prefix('"').and_then(|x| x.strip_suffix('"')).unwrap_or("");
        let mut o = String::new();
        let mut it = l.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                o.push(c);
                continue;
            }
            match it.next() {
                Some('n') => o.push('\n'),
                Some('t') => o.push('\t'),
                Some(x) => o.push(x),
                None => {}
            }
        }
        o
    }
    let mut m = HashMap::new();
    let (mut id, mut st, mut cur) = (String::new(), String::new(), 0u8); // cur: 1 = msgid, 2 = msgstr
    let mut flush = |id: &mut String, st: &mut String| {
        if !id.is_empty() && !st.is_empty() {
            m.insert(std::mem::take(id), std::mem::take(st));
        }
        id.clear();
        st.clear();
    };
    for line in src.lines() {
        let t = line.trim_start();
        if let Some(r) = t.strip_prefix("msgid ") {
            flush(&mut id, &mut st);
            id = unq(r);
            cur = 1;
        } else if let Some(r) = t.strip_prefix("msgstr ") {
            st = unq(r);
            cur = 2;
        } else if t.starts_with('"') {
            if cur == 1 { id.push_str(&unq(t)) } else if cur == 2 { st.push_str(&unq(t)) }
        } else if t.is_empty() || t.starts_with('#') {
            if t.is_empty() {
                flush(&mut id, &mut st);
                cur = 0;
            }
        }
    }
    flush(&mut id, &mut st);
    m
}

fn table() -> &'static HashMap<String, String> {
    static T: OnceLock<HashMap<String, String>> = OnceLock::new();
    T.get_or_init(|| parse_po(PO))
}

/// Chuỗi theo ngôn ngữ đang chọn (VI = nguyên văn msgid).
pub fn tr(vi: &str) -> String {
    tr_in(is_en(), vi)
}

fn tr_in(en: bool, vi: &str) -> String {
    if en {
        if let Some(e) = table().get(vi) {
            return e.clone();
        }
    }
    vi.to_string()
}

/// Như `tr` rồi thay lần lượt từng `{}` bằng đối số.
pub fn trf(vi: &str, args: &[&dyn Display]) -> String {
    trf_in(is_en(), vi, args)
}

fn trf_in(en: bool, vi: &str, args: &[&dyn Display]) -> String {
    let t = tr_in(en, vi);
    let mut out = String::with_capacity(t.len() + 16);
    let mut it = args.iter();
    let mut rest = t.as_str();
    while let Some(p) = rest.find("{}") {
        out.push_str(&rest[..p]);
        if let Some(a) = it.next() {
            out.push_str(&a.to_string());
        }
        rest = &rest[p + 2..];
    }
    out.push_str(rest);
    out
}

#[macro_export]
macro_rules! trf {
    ($vi:literal $(, $a:expr)* $(,)?) => { $crate::i18n::trf($vi, &[$(&$a as &dyn std::fmt::Display),*]) };
}

/// Chỉ "vi…" là VI; mọi ngôn ngữ khác hoặc không rõ là EN. Lựa chọn đã lưu (nếu hợp lệ) thắng hệ thống.
pub fn pick_en(saved: Option<&str>, system: Option<&str>) -> bool {
    match saved.map(str::trim) {
        Some("vi") => false,
        Some("en") => true,
        _ => !system.map_or(false, |s| s.trim().to_ascii_lowercase().starts_with("vi")),
    }
}

/// Ngôn ngữ giao diện hệ điều hành (vd "vi-VN", "en_US.UTF-8"); None nếu không biết.
#[cfg(windows)]
pub fn system_locale() -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(buf: *mut u16, cch: i32) -> i32;
    }
    let mut b = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(b.as_mut_ptr(), b.len() as i32) };
    if n > 1 { Some(String::from_utf16_lossy(&b[..(n - 1) as usize])) } else { None }
}

#[cfg(not(windows))]
pub fn system_locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|k| std::env::var(k).ok()).find(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(rel: &str) -> String {
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).unwrap()
    }
    fn files(dir: &str, ext: &str) -> Vec<(String, String)> {
        let mut v: Vec<_> = std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir))
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.path().extension().map_or(false, |x| x == ext))
            .map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap()))
            .collect();
        v.sort();
        v
    }

    /// Tách mã nguồn thành (literal đã bỏ escape, đoạn văn bản ngay trước literal). Bỏ comment `//` và `/* */`;
    /// `slint` = true cho phép `\{…}` trong literal.
    fn literals(code: &str) -> Vec<(String, String)> {
        let b: Vec<char> = code.chars().collect();
        let (mut i, mut out, mut pre) = (0, Vec::new(), String::new());
        while i < b.len() {
            if b[i] == '/' && b.get(i + 1) == Some(&'/') {
                while i < b.len() && b[i] != '\n' { i += 1 }
            } else if b[i] == '/' && b.get(i + 1) == Some(&'*') {
                i += 2;
                while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') { i += 1 }
                i += 2;
            } else if b[i] == '\'' && b.get(i + 2) == Some(&'\'') {
                i += 3; // 'x'
            } else if b[i] == '"' {
                let mut s = String::new();
                i += 1;
                while i < b.len() && b[i] != '"' {
                    if b[i] == '\\' && i + 1 < b.len() {
                        s.push(match b[i + 1] { 'n' => '\n', c => c });
                        i += 2;
                    } else {
                        s.push(b[i]);
                        i += 1;
                    }
                }
                i += 1;
                out.push((s, pre.clone()));
                pre.clear();
            } else {
                pre.push(b[i]);
                i += 1;
            }
            if pre.len() > 4000 { pre = pre[pre.len() - 2000..].to_string() }
        }
        out
    }

    fn has_vi(s: &str) -> bool {
        s.chars().any(|c| "àáảãạăằắẳẵặâầấẩẫậèéẻẽẹêềếểễệìíỉĩịòóỏõọôồốổỗộơờớởỡợùúủũụưừứửữựỳýỷỹỵđĐ".contains(c.to_lowercase().next().unwrap()))
    }

    #[test]
    fn pick_lang() {
        assert!(!pick_en(None, Some("vi-VN")));
        assert!(!pick_en(None, Some("vi_VN.UTF-8")));
        assert!(pick_en(None, Some("en-US")));
        assert!(pick_en(None, Some("fr-FR")));
        assert!(pick_en(None, None)); // không rõ ⇒ EN
        assert!(pick_en(Some("en"), Some("vi-VN"))); // lựa chọn đã lưu thắng hệ thống
        assert!(!pick_en(Some("vi"), Some("en-US")));
        assert!(!pick_en(Some("hỏng"), Some("vi-VN"))); // giá trị hỏng ⇒ theo hệ thống
        assert!(pick_en(Some(""), Some("de")));
    }

    #[test]
    fn dich_va_thay_doi_so() {
        assert_eq!(trf_in(true, "Trang {}", &[&3]), "Slide 3");
        assert_eq!(tr_in(true, "không có trong bảng"), "không có trong bảng");
        assert_eq!(trf_in(false, "Trang {}", &[&3]), "Trang 3");
        assert_eq!(trf_in(true, "Trang {} · {}", &[&3, &"T1"]), "Page 3 · T1");
        assert_eq!(parse_po("msgid \"a\"\nmsgstr \"b\\n\"\n\"c\"\n").get("a").unwrap(), "b\nc");
    }

    /// Bảng: không msgstr rỗng, cùng số `{}` hai ngôn ngữ, EN không còn chữ Việt, không còn giả định "bản vẽ".
    #[test]
    fn bang_chuoi() {
        let t = table();
        assert!(t.len() > 100, "bảng chuỗi quá ít: {}", t.len());
        let ids = PO.lines().filter(|l| l.starts_with("msgid \"") && *l != "msgid \"\"").count();
        assert_eq!(ids, t.len(), "msgid trùng hoặc msgstr rỗng trong .po");
        for (vi, en) in t {
            assert_eq!(vi.matches("{}").count(), en.matches("{}").count(), "lệch {{}}: {vi:?} / {en:?}");
            assert!(!has_vi(en), "bản EN còn chữ Việt: {en:?}");
            assert!(!vi.to_lowercase().contains("bản vẽ"), "VI còn 'bản vẽ': {vi:?}");
            assert!(!en.to_lowercase().contains("drawing"), "EN còn 'drawing': {en:?}");
        }
    }

    fn tr_literals_ok(code: &str, what: &str, re_open: &str) -> usize {
        let t = table();
        let mut n = 0;
        for (s, pre) in literals(code) {
            if pre.trim_end().ends_with(re_open) {
                n += 1;
                assert!(t.contains_key(&s), "{what}: chuỗi {s:?} chưa có trong bảng .po");
            }
        }
        n
    }

    /// Mọi `@tr("…")` ở .slint và `tr("…")`/`trf!("…")` ở Rust đều có trong bảng; và mọi msgid đều được dùng.
    #[test]
    fn moi_chuoi_co_trong_bang() {
        let mut used = std::collections::HashSet::new();
        let mut total = 0;
        for (f, s) in files("ui", "slint") {
            for (lit, pre) in literals(&s) {
                if pre.trim_end().ends_with("@tr(") {
                    total += 1;
                    assert!(table().contains_key(&lit), "{f}: @tr({lit:?}) chưa có trong .po");
                    used.insert(lit);
                }
            }
        }
        for (f, s) in files("src", "rs") {
            if f == "i18n.rs" { continue }
            for (lit, pre) in literals(&s) {
                let p = pre.trim_end();
                if p.ends_with("tr(") || p.ends_with("trf!(") || p.ends_with("trf(") {
                    total += 1;
                    assert!(table().contains_key(&lit), "{f}: tr({lit:?}) chưa có trong .po");
                    used.insert(lit);
                }
            }
        }
        assert!(total > 150);
        let mut dead: Vec<_> = table().keys().filter(|k| !used.contains(*k)).collect();
        dead.sort();
        assert!(dead.is_empty(), "msgid không còn dùng: {dead:?}");
        let _ = tr_literals_ok; // (giữ tiện ích cho test sau)
    }

    /// Không còn chuỗi cứng: .slint — literal có chữ Việt phải nằm trong @tr(; Rust — literal có chữ Việt
    /// ngoài log/test/assert phải qua tr()/trf!, và các "đầu ra UI" không được nhận literal trần.
    #[test]
    fn khong_con_chuoi_cung() {
        // allowlist: chuỗi hiển thị cố ý không dịch (tên riêng, đơn vị, ký hiệu)
        const OK: &[&str] = &["TorSlides", "Slides", "Tor", "Lucide", "torreader.cloud", "PDF", "slides.mp4"];
        // dấu hiệu trạng thái nội bộ (không hiển thị nguyên văn: topbar/stage ánh xạ sang chuỗi dịch)
        const SENTINEL: &[&str] = &["loading", "no file", "open failed"];
        let mut bad = Vec::new();
        for (f, s) in files("ui", "slint") {
            for (lit, pre) in literals(&s) {
                if pre.trim_end().ends_with("@tr(") || OK.contains(&lit.as_str()) { continue }
                if has_vi(&lit) {
                    bad.push(format!("{f}: {lit:?}"));
                }
            }
        }
        let sinks = ["set_status_msg(", "set_status(", "set_file_name(", "set_title(", "add_filter(", "set_description(", "set_sheet_info("];
        for (f, s) in files("src", "rs") {
            if f == "i18n.rs" { continue }
            // bỏ phần test (từ `#[cfg(test)]` đầu tiên của mỗi mod đến hết tệp là xấp xỉ quá rộng ⇒ cắt từng khối)
            let mut code = String::new();
            let mut skip_depth: i32 = -1;
            let mut pending = false;
            let mut started = false;
            for line in s.lines() {
                let t = line.trim();
                if t.starts_with("#[cfg(test)]") { pending = true; continue }
                if pending && skip_depth < 0 {
                    skip_depth = 0;
                    pending = false;
                    started = false;
                }
                if skip_depth >= 0 {
                    started |= line.contains('{');
                    skip_depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
                    if (started && skip_depth <= 0) || (!started && t.ends_with(';')) { skip_depth = -1 }
                    continue;
                }
                code.push_str(line);
                code.push('\n');
            }
            for (lit, pre) in literals(&code) {
                let stmt: String = pre.rsplit(|c| c == ';' || c == '{' || c == '}').next().unwrap_or("").trim().to_string();
                let log = ["eprintln!", "println!", "panic!", "assert", "debug_assert", "expect(", "unreachable!", "write!(f", "writeln!(s"]
                    .iter()
                    .any(|k| stmt.contains(k));
                let p = pre.trim_end();
                let via_tr = p.ends_with("tr(") || p.ends_with("trf!(") || p.ends_with("trf(");
                if log || via_tr { continue }
                if has_vi(&lit) {
                    bad.push(format!("{f}: {lit:?}"));
                } else if OK.contains(&lit.as_str()) || SENTINEL.iter().any(|k| lit.starts_with(k)) {
                } else if sinks.iter().any(|k| p.ends_with(k)) && lit.chars().any(|c| c.is_alphabetic()) {
                    bad.push(format!("{f}: đầu ra UI nhận literal trần {lit:?}"));
                }
            }
        }
        assert!(bad.is_empty(), "còn {} chuỗi cứng:\n{}", bad.len(), bad.join("\n"));
    }
}
