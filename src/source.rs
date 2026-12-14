use std::path::PathBuf;

/// 좌측 원본 폴더의 파일 목록 위젯
pub fn show(ui: &mut egui::Ui, files: &[PathBuf]) {
    ui.label(
        egui::RichText::new(format!("사진/동영상 {} 개", files.len())).weak(),
    );
    ui.separator();
    egui::ScrollArea::vertical()
        .id_salt("source_list")
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
        .show(ui, |ui| {
        for f in files {
            ui.label(
                egui::RichText::new(f.to_string_lossy().to_string()).monospace(),
            );
        }
    });
}