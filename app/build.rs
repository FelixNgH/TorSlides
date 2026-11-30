fn main() {
    let conf = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_bundled_translations("i18n") // MỘT bảng chuỗi: i18n/en/LC_MESSAGES/torreader-slides.po (msgid = tiếng Việt)
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    println!("cargo:rerun-if-changed=i18n");
    slint_build::compile_with_config("ui/app.slint", conf).expect("compile slint ui");
    embed_exe_icon();
}

/// Icon .exe riêng của TorSlides (Explorer/thanh tác vụ), nhúng bằng rc.exe của MSVC (có trong PATH sau vcvarsall).
/// Không có rc.exe thì BUILD HỎNG (không im lặng ra exe không icon). Linux/macOS: bỏ qua.
fn embed_exe_icon() {
    println!("cargo:rerun-if-changed=slides.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("slides.ico");
    let (rc, res) = (dir.join("slides_icon.rc"), dir.join("slides_icon.res"));
    // ID 1 = nhóm icon đầu tiên: Explorer lấy làm icon exe; main.rs đăng ký {exe},0 cho .pdfsl
    std::fs::write(&rc, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "/"))).unwrap();
    let st = std::process::Command::new("rc.exe")
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg(&rc)
        .status()
        .expect("rc.exe không chạy được — cần Windows SDK (chạy trong vcvarsall)");
    assert!(st.success(), "rc.exe lỗi khi biên dịch icon");
    println!("cargo:rustc-link-arg-bins={}", res.display());
}
