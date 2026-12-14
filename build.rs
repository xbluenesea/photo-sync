//! Windows 실행파일 아이콘 임베드
//! mingw windres로 app_icon.rc → app_icon.o 컴파일 후 링커에 전달.
//! windres가 없으면 경고만 남기고 아이콘 없이 빌드 계속 (테스트 환경 안전).

fn main() {
    #[cfg(windows)]
    {
        let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let out = std::env::var("OUT_DIR").expect("OUT_DIR");
        let ico = format!("{manifest}/assets/app_icon.ico");
        println!("cargo:rerun-if-changed={ico}");
        println!("cargo:rerun-if-changed=build.rs");
        if !std::path::Path::new(&ico).exists() {
            println!("cargo:warning=app_icon.ico 없음 — 아이콘 없이 빌드");
            return;
        }
        // windres는 한글 경로를 못 읽으므로 ico를 OUT_DIR(영문 경로)로 복사
        let ico_copy = format!("{out}/app_icon.ico");
        std::fs::copy(&ico, &ico_copy).expect("ico copy");
        let rc = format!("{out}/app_icon.rc");
        std::fs::write(
            &rc,
            format!("MAINICON ICON \"{}\"\n", ico_copy.replace('\\', "/")),
        )
        .expect("rc write");
        let obj = format!("{out}/app_icon.o");
        let status = std::process::Command::new("windres")
            .args([
                "-O", "coff",
                "-i", &rc,
                "-o", &obj,
            ])
            .status();
        match status {
            Ok(st) if st.success() => {
                println!("cargo:warning=아이콘 임베드 완료");
                println!("cargo:rustc-link-arg={obj}");
            }
            Ok(st) => {
                println!("cargo:warning=windres 실패({st}) — 아이콘 없이 빌드");
            }
            Err(e) => {
                println!("cargo:warning=windres를 찾을 수 없음({e}) — 아이콘 없이 빌드");
            }
        }
    }
}