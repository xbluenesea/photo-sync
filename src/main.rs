// 콘솔 창 숨기기 (Windows GUI 앱)
#![windows_subsystem = "windows"]

mod config;
mod fs_ops;
mod source;
mod sync;
mod theme;
mod tree;
#[cfg(windows)]
mod win_dpi_fix;

use config::Config;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use sync::{ConflictChoice, SyncEvent};

/// 우클릭 컨텍스트 메뉴 상태
#[derive(Clone)]
struct ContextMenu {
    path: PathBuf,
    pos: egui::Pos2,
}

/// 새 폴더 만들기 다이얼로그
struct NewFolderDialog {
    parent: PathBuf,
    name: String,
    focus: bool,
}

struct PhotoSyncApp {
    config: Config,
    /// 원본 폴더 내 사진/동영상 (상대 경로)
    source_files: Vec<PathBuf>,
    /// 우측 대상 트리
    tree: tree::TreeState,
    /// 지정 1·2 구조 비교 결과 (None=미검사, 빈 vec=동일)
    struct_diff: Option<Vec<fs_ops::DiffEntry>>,
    /// 우클릭 메뉴
    ctx_menu: Option<ContextMenu>,
    /// 다이얼로그
    new_folder: Option<NewFolderDialog>,
    confirm_delete: Option<PathBuf>,
    /// 불일치 폴더 일괄 삭제 확인 다이얼로그
    confirm_delete_diffs: bool,
    /// 불일치 폴더 일괄 삭제 — 한 번 더 확인하는 경고 다이얼로그
    confirm_delete_warn: bool,
    /// 복사 진행
    sync_rx: Option<Receiver<SyncEvent>>,
    sync_cancel: Option<Arc<AtomicBool>>,
    /// 2단계(원본 삭제) 진행 여부 — 진행바 문구 전환용
    sync_deleting: bool,
    progress_done: usize,
    progress_total: usize,
    /// 동일한 이름 충돌 다이얼로그 (파일, 대상 경로, 스레드 응답 채널)
    pending_conflict: Option<(String, String, Sender<ConflictChoice>)>,
    /// 불일치 폴더 미러링(생성+복사) 백그라운드 이벤트
    fix_rx: Option<Receiver<fs_ops::FixEvent>>,
    /// 로그
    log: Vec<String>,
}

impl PhotoSyncApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // 멀티모니터 간 드래그 시 DPI 변경 떨림 방지 (winit WM_DPICHANGED 워크어라운드)
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(handle) = cc.window_handle() {
                if let RawWindowHandle::Win32(wh) = handle.as_raw() {
                    win_dpi_fix::install(wh.hwnd.get() as isize);
                }
            }
        }
        // Pretendard 폰트 + Apple 스타일 테마
        theme::apply(&cc.egui_ctx);
        let config = Config::load();
        let mut app = Self {
            config,
            source_files: Vec::new(),
            tree: tree::TreeState::new(),
            struct_diff: None,
            ctx_menu: None,
            new_folder: None,
            confirm_delete: None,
            confirm_delete_diffs: false,
            confirm_delete_warn: false,
            sync_rx: None,
            sync_cancel: None,
            sync_deleting: false,
            progress_done: 0,
            progress_total: 0,
            pending_conflict: None,
            fix_rx: None,
            log: Vec::new(),
        };
        // 저장된 원본 폴더가 있으면 목록 로딩
        if let Some(s) = app.config.source_folder.clone() {
            app.scan_source(Some(PathBuf::from(s)));
        }
        // 저장된 복사 대상 지정이 있으면 트리 루트 설정
        // 저장된 복사 대상 지정이 있으면 트리 루트 설정 (루트 변경 없으면 재검사 안 함)
        app.apply_target_roots(false);
        app
    }

    /// 상태 메시지 — 3번 패널(로그)에 기록으로 표시되고,
    /// 패널이 숨겨져 있으면 자동으로 펼침
    fn set_status(&mut self, msg: &str) {
        self.push_log(msg.to_string());
        if !self.config.show_log_panel {
            self.config.show_log_panel = true;
            let _ = self.config.save();
        }
    }

    fn push_log(&mut self, msg: String) {
        self.log.push(msg);
        if self.log.len() > 1000 {
            self.log.drain(0..500);
        }
    }

    /// 오류·문제를 3번 패널(로그)에 보고 — set_status가 이미 로그 기록 +
    /// 자동 펼침을 처리하므로 ⚠ 강조 줄만 기록
    fn report_error(&mut self, msg: &str) {
        self.set_status(msg);
    }

    fn save_config(&mut self) {
        if let Err(e) = self.config.save() {
            self.report_error(&format!("설정 저장 실패: {}", e));
        }
    }

    /// 트리 경로의 반대편 지정 루트에서의 대응 경로를 반환
    /// (폴더 추가·삭제 시 두 지정 드라이브에 동일하게 적용하기 위함)
    fn mirror_path(&self, path: &std::path::Path) -> Option<PathBuf> {
        let roots = &self.tree.roots;
        if roots.len() < 2 {
            return None;
        }
        for root in roots.iter() {
            if let Ok(rel) = path.strip_prefix(root) {
                if let Some(other) = roots.iter().find(|r| *r != root) {
                    return Some(other.join(rel));
                }
            }
        }
        None
    }

    fn scan_source(&mut self, source: Option<PathBuf>) {
        self.source_files.clear();
        let Some(source) = source else { return };
        if !source.is_dir() {
            self.report_error("원본 폴더가 올바르지 않습니다");
            return;
        }
        let exts = self.config.extension_list();
        let files = sync::scan_media(&source, &exts);
        for f in files {
            let rel = f.strip_prefix(&source).unwrap_or(&f).to_path_buf();
            self.source_files.push(rel);
        }
        self.set_status(&format!("원본 스캔 완료: {} 개 파일", self.source_files.len()));
    }

    fn target_paths(&self) -> Vec<PathBuf> {
        self.config.targets.iter().map(PathBuf::from).collect()
    }

    fn toggle_target(&mut self, path: PathBuf) {
        let s = path.to_string_lossy().to_string();
        if let Some(pos) = self.config.targets.iter().position(|t| t == &s) {
            self.config.targets.remove(pos);
            self.set_status(&format!("복사 대상 해제: {}", s));
        } else {
            self.config.targets.push(s.clone());
            self.set_status(&format!("복사 대상 지정: {}", s));
        }
        self.save_config();
    }

    /// 복사 대상 지정 1·2 모두 설정되었는지
    fn both_roots_set(&self) -> bool {
        self.config.target_root_1.is_some() && self.config.target_root_2.is_some()
    }

    /// config의 지정 1·2를 트리 루트에 반영 (둘 다 설정되어야 표시)
    ///
    /// 구조 검사는 **루트가 마지막 검사와 달라졌을 때(또는 처음)** 만 자동 실행하고,
    /// 변경이 없으면 저장된 검사 결과를 다시 스캔하지 않고 복원한다.
    /// `force` = 항상 재검사 (🔄 버튼, 불일치 삭제 후).
    fn apply_target_roots(&mut self, force: bool) {
        let roots: Vec<PathBuf> = if self.both_roots_set() {
            [self.config.target_root_1.clone(), self.config.target_root_2.clone()]
                .into_iter()
                .flatten()
                .map(PathBuf::from)
                .collect()
        } else {
            Vec::new()
        };
        self.tree.set_roots(roots);
        if !self.both_roots_set() {
            self.struct_diff = None;
            return;
        }
        let r1s = self.config.target_root_1.clone().unwrap();
        let r2s = self.config.target_root_2.clone().unwrap();
        // 루트 변경 없으면 저장된 결과 복원 — 재검사 안 함
        let unchanged = !force
            && self.config.checked_roots.as_ref() == Some(&[r1s.clone(), r2s.clone()])
            && self.config.checked_diff.is_some();
        if unchanged {
            self.struct_diff = self.config.checked_diff.clone();
            // 구조 검사 결과는 중앙 패널에만 표시 (툴바 상태 문구는 중복이라 생략)
            return;
        }
        self.run_struct_check();
    }

    /// 폴더 구조 검사 실행 + 결과를 config에 저장
    fn run_struct_check(&mut self) {
        let r1s = self.config.target_root_1.clone().unwrap();
        let r2s = self.config.target_root_2.clone().unwrap();
        let r1 = PathBuf::from(&r1s);
        let r2 = PathBuf::from(&r2s);
        let d = fs_ops::compare_folder_structure(&r1, &r2);
        // 구조 검사 결과는 중앙 패널에만 표시
        self.config.checked_roots = Some([r1s, r2s]);
        self.config.checked_diff = Some(d.clone());
        self.save_config();
        self.struct_diff = Some(d);
    }

    /// 불일치 폴더(상대상에 없는 쪽) 일괄 삭제 — 휴지통으로 이동 후 재검사
    fn remove_mismatched(&mut self) {
        let Some(diffs) = self.struct_diff.clone() else {
            return;
        };
        let r1 = PathBuf::from(self.config.target_root_1.clone().unwrap_or_default());
        let r2 = PathBuf::from(self.config.target_root_2.clone().unwrap_or_default());
        let mut ok = 0usize;
        let mut fail = 0usize;
        for d in &diffs {
            let root = match d.side {
                fs_ops::DiffSide::OnlyIn1 => &r1,
                fs_ops::DiffSide::OnlyIn2 => &r2,
            };
            let path = root.join(&d.rel);
            if !path.exists() {
                // 상위 폴더가 이미 삭제된 경우 — 무시
                continue;
            }
            match fs_ops::delete_folder_to_trash(&path) {
                Ok(_) => ok += 1,
                Err(e) => {
                    fail += 1;
                    self.report_error(&format!("삭제 실패: {} — {}", path.display(), e));
                }
            }
        }
        self.set_status(&format!(
            "불일치 폴더 삭제 완료: {} 개 휴지통 이동{}",
            ok,
            if fail > 0 { format!(" (실패 {} 개)", fail) } else { String::new() }
        ));
        // 삭제 후 구조 재검사 (강제)
        self.apply_target_roots(true);
    }

    /// 불일치 폴더 미러링 — 없는 쪽에 동일한 폴더를 만들고
    /// 있는 쪽의 원본 데이터를 전부 복사 (백그라운드 실행)
    fn create_missing_diffs(&mut self, ctx: &egui::Context) {
        let Some(diffs) = self.struct_diff.clone() else { return };
        let r1 = PathBuf::from(self.config.target_root_1.clone().unwrap_or_default());
        let r2 = PathBuf::from(self.config.target_root_2.clone().unwrap_or_default());
        let tasks: Vec<(PathBuf, PathBuf)> = diffs
            .iter()
            .map(|d| match d.side {
                fs_ops::DiffSide::OnlyIn1 => (r1.join(&d.rel), r2.join(&d.rel)),
                fs_ops::DiffSide::OnlyIn2 => (r2.join(&d.rel), r1.join(&d.rel)),
            })
            .collect();
        if tasks.is_empty() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.log.clear();
        self.push_log(format!("── 폴더 생성 + 데이터 복사 시작: {} 개 폴더", tasks.len()));
        std::thread::spawn(move || {
            let mut copied = 0usize;
            let mut failed = 0usize;
            let _ = tx.send(fs_ops::FixEvent::Started { total: tasks.len() });
            for (src, dest) in &tasks {
                match fs_ops::copy_folder_contents(src, dest, |_| {}) {
                    Ok(n) => {
                        copied += n;
                        let _ = tx.send(fs_ops::FixEvent::Copied {
                            rel: format!("{} (파일 {} 개)", dest.display(), n),
                        });
                    }
                    Err(e) => {
                        failed += 1;
                        let _ = tx.send(fs_ops::FixEvent::Failed {
                            rel: src.to_string_lossy().to_string(),
                            msg: e.to_string(),
                        });
                    }
                }
            }
            let _ = tx.send(fs_ops::FixEvent::Finished { copied, failed });
        });
        self.fix_rx = Some(rx);
        self.set_status("폴더 생성 + 데이터 복사 진행 중...");
        ctx.request_repaint();
    }

    /// 백그라운드 미러링 이벤트 수집 — 완료되면 구조 재검사
    fn drain_fix(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.fix_rx.take() else { return };
        let mut finished: Option<(usize, usize)> = None;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                fs_ops::FixEvent::Started { .. } => {}
                fs_ops::FixEvent::Copied { rel } => {
                    self.push_log(format!("복사: {}", rel));
                }
                fs_ops::FixEvent::Failed { rel, msg } => {
                    self.report_error(&format!("복사 실패: {} — {}", rel, msg));
                }
                fs_ops::FixEvent::Finished { copied, failed } => {
                    finished = Some((copied, failed));
                }
            }
        }
        if let Some((copied, failed)) = finished {
            self.set_status(&format!(
                "── 폴더 미러링 완료: 파일 {} 개 복사{}",
                copied,
                if failed > 0 { format!(" (폴더 {} 개 실패)", failed) } else { String::new() }
            ));
            // 미러링 후 구조 재검사 (강제)
            self.apply_target_roots(true);
        } else {
            self.fix_rx = Some(rx);
            ctx.request_repaint();
        }
    }

    /// 복사 대상 지정 슬롯(1 또는 2)에 폴더 선택
    fn pick_target_root(&mut self, slot: u8) {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            let s = folder.to_string_lossy().to_string();
            if slot == 1 {
                self.config.target_root_1 = Some(s.clone());
            } else {
                self.config.target_root_2 = Some(s.clone());
            }
            self.save_config();
            // 루트가 변경되었으므로 자동 재검사됨 (변경 없으면 복원만)
            self.apply_target_roots(false);
            self.set_status(&format!("복사 대상 지정 {}: {}", slot, s));
        }
    }

    fn start_sync(&mut self, ctx: &egui::Context) {
        let Some(src) = self.config.source_folder.clone() else {
            self.report_error("원본 폴더를 먼저 지정하세요");
            return;
        };
        let source = PathBuf::from(src);
        if !source.is_dir() {
            self.report_error("원본 폴더가 올바르지 않습니다");
            return;
        }
        let mut targets: Vec<PathBuf> = self
            .target_paths()
            .into_iter()
            .filter(|p| p.is_dir())
            .collect();
        // 복사 대상 지정이 없으면 지정 드라이브(지정 1·2) 두 곳 모두에 복사
        let mut used_default = false;
        if targets.is_empty() {
            let roots: Vec<PathBuf> = [
                self.config.target_root_1.as_deref(),
                self.config.target_root_2.as_deref(),
            ]
            .into_iter()
            .flatten()
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
            if roots.is_empty() {
                self.report_error("복사 대상 폴더 또는 지정 드라이브를 지정하세요");
                return;
            }
            targets = roots;
            used_default = true;
        }
        let exts = self.config.extension_list();
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        // 실행마다 로그를 비우고 이번 실행의 최신 기록만 표시
        self.log.clear();
        self.push_log(format!(
            "── 복사 시작: {} → 대상 {} 곳{} — {}",
            source.display(),
            targets.len(),
            if used_default { " (지정 없음 → 지정 드라이브)" } else { "" },
            targets
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        self.push_log("   모든 대상 복사가 끝난 뒤 원본이 삭제됩니다".to_string());
        sync::spawn_sync(
            source,
            targets,
            exts,
            self.config.append_source_name,
            tx,
            cancel.clone(),
        );
        self.sync_rx = Some(rx);
        self.sync_cancel = Some(cancel);
        self.sync_deleting = false;
        self.progress_done = 0;
        self.progress_total = 0;
        self.pending_conflict = None;
        self.set_status("복사 진행 중...");
        ctx.request_repaint();
    }

    /// 백그라운드 복사 이벤트 수집
    fn drain_sync(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.sync_rx.take() else { return };
        let mut finished = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                SyncEvent::Started { total } => {
                    self.progress_total = total;
                    self.progress_done = 0;
                }
                SyncEvent::Copied { rel } => {
                    self.progress_done += 1;
                    self.push_log(format!("복사: {}", rel));
                }
                SyncEvent::Skipped { .. } => {
                    self.progress_done += 1;
                }
                SyncEvent::Failed { rel, msg } => {
                    self.progress_done += 1;
                    self.report_error(&format!("복사 실패: {} — {}", rel, msg));
                }
                SyncEvent::Conflict { rel, dest, response } => {
                    // 동일한 이름의 파일 존재 — 다이얼로그를 띄우고 스레드 응답을 기다림
                    self.pending_conflict = Some((rel, dest, response));
                    ctx.request_repaint();
                }
                SyncEvent::DeletingOriginals => {
                    // 1단계(복사) 완료 → 2단계(원본 삭제) 시작
                    self.sync_deleting = true;
                    self.set_status("원본 삭제 중...");
                }
                SyncEvent::OriginalRemoved { rel } => {
                    self.progress_done += 1;
                    self.push_log(format!("원본 삭제: {}", rel));
                }
                SyncEvent::Finished { copied, skipped, failed, removed } => {
                    finished = true;
                    self.sync_deleting = false;
                    self.set_status(&format!(
                        "── 완료: 복사 {} · 건너뜀 {} · 원본 삭제 {} · 실패 {}",
                        copied, skipped, removed, failed
                    ));
                }
            }
        }
        if finished {
            self.sync_cancel = None;
            self.tree.refresh_loaded();
            // 복사·삭제 후 비워진 원본 목록 갱신
            if let Some(s) = self.config.source_folder.clone() {
                self.scan_source(Some(PathBuf::from(s)));
            }
        } else {
            self.sync_rx = Some(rx);
            ctx.request_repaint();
        }
    }
}

impl eframe::App for PhotoSyncApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.drain_sync(&ctx);
        self.drain_fix(&ctx);

        // ── 동일 파일 이름 충돌 다이얼로그 (모달) ──────────────────
        if let Some((rel, dest, response)) = self.pending_conflict.clone() {
            let mut choice: Option<ConflictChoice> = None;
            let mut cancel_all = false;
            egui::Window::new("동일한 이름의 파일 발견")
                .title_bar(false)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    // 커스텀 헤더 — 제목(좌) + X 취소 버튼(우)
                    ui.horizontal(|ui| {
                        ui.label(theme::semibold_text("동일한 이름의 파일 발견", 15.0));
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui
                                    .small_button("✕")
                                    .on_hover_text("취소 — 실행 전체를 중단합니다")
                                    .clicked()
                                {
                                    // 전체 취소: 중단 플래그 설정 + 대기 스레드를 건너뛰기로 해제
                                    cancel_all = true;
                                    choice = Some(ConflictChoice::Skip);
                                }
                            },
                        );
                    });
                    ui.add_space(6.0);
                    ui.label(theme::semibold_text("이미 같은 이름의 파일이 존재합니다", 15.0));
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(format!("파일: {}", rel))
                            .color(theme::INK),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("대상: {}", dest))
                                .small()
                                .weak(),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend),
                    );
                    ui.add_space(12.0);
                    // 세 버튼을 한 줄(horizontal)로 배치 — 버튼마다 내용만큼 너비 확보
                    ui.horizontal(|ui| {
                        if ui
                            .add(theme::destructive_button("덮어쓰기"))
                            .on_hover_text("대상 폴더의 기존 파일을 새 파일로 덮어씀")
                            .clicked()
                        {
                            choice = Some(ConflictChoice::Overwrite);
                        }
                        if ui
                            .add(theme::secondary_button("건너뛰기"))
                            .on_hover_text("이 파일은 복사하지 않고 넘어감 (양쪽 모두 보관)")
                            .clicked()
                        {
                            choice = Some(ConflictChoice::Skip);
                        }
                        if ui
                            .add(theme::primary_button("다른 이름 저장"))
                            .on_hover_text("이름 뒤에 (1), (2)… 를 붙여 저장")
                            .clicked()
                        {
                            choice = Some(ConflictChoice::Rename);
                        }
                    });
                    ui.add_space(4.0);
                });
            ctx.request_repaint(); // 다이얼로그가 떠 있는 동안 새로고침 유지
            if let Some(c) = choice {
                if cancel_all {
                    // 실행 전체 중단 — 스레드는 다음 파일로 넘어가기 전에 중단 감지
                    if let Some(cm) = &self.sync_cancel {
                        cm.store(true, Ordering::Relaxed);
                    }
                    self.push_log(format!("✕ 취소 — 실행 중단: {}", rel));
                } else if c == ConflictChoice::Skip {
                    self.push_log(format!("건너뜀: {}", rel));
                }
                let _ = response.send(c);
                self.pending_conflict = None;
            }
        }

        // ── 상단 툴바 ─────────────────────────────────────────────
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.horizontal(|ui| {
                egui::containers::menu::MenuButton::new("☰ 메뉴").ui(ui, |ui| {
                    let short = |s: &Option<String>| -> String {
                        match s {
                            Some(v) => {
                                if v.chars().count() > 40 {
                                    format!("…{}", &v.chars().skip(v.chars().count() - 39).collect::<String>())
                                } else {
                                    v.clone()
                                }
                            }
                            None => "미지정".to_string(),
                        }
                    };
                    if ui
                        .button(format!("📌 복사 대상 지정 1: {}", short(&self.config.target_root_1)))
                        .on_hover_text("클릭하면 폴더 선택 창이 열립니다")
                        .clicked()
                    {
                        self.pick_target_root(1);
                    }
                    if ui
                        .button(format!("📌 복사 대상 지정 2: {}", short(&self.config.target_root_2)))
                        .on_hover_text("클릭하면 폴더 선택 창이 열립니다")
                        .clicked()
                    {
                        self.pick_target_root(2);
                    }
                    ui.separator();
                    // "BlueNEsea"/"bluenesea" 만 Action Blue, 나머지는 옅은 회색
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("made by ").small().weak());
                        ui.label(
                            egui::RichText::new("BlueNEsea")
                                .small()
                                .color(theme::PRIMARY),
                        );
                    });
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("bluenesea")
                                .small()
                                .color(theme::PRIMARY),
                        );
                        ui.label(egui::RichText::new("@gmail.com").small().weak());
                    });
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(theme::semibold_text("Photo Sync", 16.0));
                    ui.label(
                        egui::RichText::new("Ver. 1.0")
                            .small()
                            .weak(),
                    );
                });
                // 우측 끝: 3번 패널(진행 상황·로그) 펼치기/숨기기 토글
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let shown = self.config.show_log_panel;
                    let (icon, hover) = if shown {
                        ("▶", "3번 패널 숨기기 (진행 상황·로그)")
                    } else {
                        ("◀", "3번 패널 펼치기 (진행 상황·로그)")
                    };
                    if ui.button(icon).on_hover_text(hover).clicked() {
                        self.config.show_log_panel = !shown;
                        self.save_config();
                    }
                });
            });
        });

        // ── 좌측: 원본 폴더 ──────────────────────────────────────
        egui::Panel::left("source_panel")
            .default_size(300.0)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("📂 원본 폴더 지정").clicked() {
                        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                            let s = folder.to_string_lossy().to_string();
                            self.config.source_folder = Some(s.clone());
                            self.save_config();
                            self.scan_source(Some(folder));
                        }
                    }
                    let running = self.sync_rx.is_some();
                    if ui
                        .add_enabled(!running, theme::primary_button("▶ 실행"))
                        .on_hover_text("모든 대상에 복사 후 원본 삭제")
                        .clicked()
                    {
                        self.start_sync(&ctx);
                    }
                    if running {
                        if ui.button("■ 중지").clicked() {
                            if let Some(c) = &self.sync_cancel {
                                c.store(true, Ordering::Relaxed);
                            }
                            self.set_status("중지 요청 — 현재 작업 후 중단됩니다");
                        }
                    }
                    if ui.button("🔄").on_hover_text("원본 새로고침").clicked() {
                        if let Some(s) = self.config.source_folder.clone() {
                            self.scan_source(Some(PathBuf::from(s)));
                        }
                    }
                });
                if let Some(s) = self.config.source_folder.clone() {
                    ui.add(
                        egui::Label::new(egui::RichText::new(&s).weak())
                            .wrap_mode(egui::TextWrapMode::Extend),
                    );
                    ui.separator();
                    source::show(ui, &self.source_files);
                } else {
                    ui.separator();
                    ui.label(egui::RichText::new("원본 폴더를 지정하세요").weak());
                }
            });

        // ── 우측: 진행 상황 + 로그 (상단 ▶/◀ 버튼으로 펼치기·숨기기) ──
        // ※ 중앙 트리보다 먼저 선언해야 남는 공간이 중앙으로 할당됨
        if self.config.show_log_panel {
            egui::Panel::right("log_panel")
                .default_size(360.0)
                .resizable(true)
                .show(ui, |ui| {
                    if self.sync_rx.is_some() {
                        let frac = if self.progress_total > 0 {
                            self.progress_done as f32 / self.progress_total as f32
                        } else {
                            0.0
                        };
                        ui.add(
                            egui::ProgressBar::new(frac)
                                .fill(theme::PRIMARY)
                                .text(if self.sync_deleting {
                                    format!(
                                        "원본 삭제 중... {}/{}",
                                        self.progress_done, self.progress_total
                                    )
                                } else {
                                    format!(
                                        "복사 중... {}/{}",
                                        self.progress_done, self.progress_total
                                    )
                                }),
                        );
                    }
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("log_view")
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &self.log {
                                // ⚠로 시작하는 오류·문제 줄은 주황색으로 강조
                                let color = if line.starts_with('⚠') {
                                    theme::ORANGE
                                } else {
                                    egui::Color32::from_rgb(0x3A, 0x3A, 0x3C)
                                };
                                ui.label(
                                    egui::RichText::new(line)
                                        .small()
                                        .monospace()
                                        .color(color),
                                );
                            }
                        });
                });
        }

        // ── 중앙: 복사 대상 트리 (흰 캔버스) ──────────────────────
        theme::canvas(ui, |ui| {
            if self.tree.roots.is_empty() {
                    if ui.button("🔄").on_hover_text("트리 새로고침").clicked() {
                        self.apply_target_roots(false);
                    }
                    ui.separator();
                    ui.label(
                        egui::RichText::new("메뉴에서 복사 대상 지정 1·2를\n모두 설정하면 트리가 표시됩니다")
                            .weak(),
                    );
                } else {
                    let has_diffs = self
                        .struct_diff
                        .as_ref()
                        .map(|d| !d.is_empty())
                        .unwrap_or(false);
                    ui.horizontal(|ui| {
                        if ui.button("🔄").on_hover_text("트리 새로고침 + 구조 다시 검사").clicked() {
                            self.apply_target_roots(true);
                        }
                        if ui
                            .add_enabled(has_diffs, egui::Button::new("🔧 불일치 해소"))
                            .on_hover_text("불일치 폴더 삭제 또는 동일한 폴더 생성 + 데이터 복사 선택")
                            .clicked()
                        {
                            self.confirm_delete_diffs = true;
                        }
                    });
                    ui.separator();

                    let targets = self.target_paths();
                    match &self.struct_diff {
                        Some(diffs) if diffs.is_empty() => {
                            // 구조 동일: 드라이브 표시 없이 하나의 폴더 구조만
                            ui.label(theme::semibold_text("✔ 두 지정 대상의 폴더 구조가 동일합니다", 14.0).color(theme::GREEN));
                            ui.separator();
                            let rc = egui::ScrollArea::vertical()
                                .id_salt("tree_same")
                                .auto_shrink([false, false])
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                .show(ui, |ui| {
                                    tree::show_tree(ui, &mut self.tree, &targets, false)
                                })
                                .inner;
                            if let Some(rc) = rc {
                                match rc {
                                    tree::TreeEvent::RightClick { path, pos } => {
                                        self.ctx_menu = Some(ContextMenu { path, pos });
                                    }
                                    tree::TreeEvent::Pick { path } => self.toggle_target(path),
                                }
                            }
                        }
                        _ => {
                            // 구조 불일치: 차이 위치 보고 + 양쪽 트리
                            let diffs = self.struct_diff.clone().unwrap_or_default();
                            ui.label(theme::semibold_text(format!("⚠ 폴더 구조 불일치 (차이 {} 곳)", diffs.len()), 14.0).color(theme::ORANGE));
                            ui.label(
                                egui::RichText::new("상대상에 없는 폴더 (전체 경로 표시)")
                                    .small()
                                    .weak(),
                            );
                            let r1 = self.config.target_root_1.clone().unwrap_or_default();
                            let r2 = self.config.target_root_2.clone().unwrap_or_default();
                            egui::ScrollArea::vertical()
                                .id_salt("diff_list")
                                .max_height(180.0)
                                .show(ui, |ui| {
                                    for d in &diffs {
                                        let (tag, color, full) = match d.side {
                                            fs_ops::DiffSide::OnlyIn1 => (
                                                "지정1에만 있음",
                                                theme::ORANGE,
                                                format!("{}\\{}", r1, d.rel),
                                            ),
                                            fs_ops::DiffSide::OnlyIn2 => (
                                                "지정2에만 있음",
                                                theme::PRIMARY,
                                                format!("{}\\{}", r2, d.rel),
                                            ),
                                        };
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!("📁 {} ({})", full, tag))
                                                    .color(color),
                                            )
                                            .wrap(),
                                        );
                                    }
                                });
                            ui.separator();
                            ui.label(theme::semibold_text("폴더 구조 (지정 1 / 지정 2)", 14.0));
                            let rc = egui::ScrollArea::vertical()
                                .id_salt("tree_diff")
                                .auto_shrink([false, false])
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                                .show(ui, |ui| {
                                    tree::show_tree(ui, &mut self.tree, &targets, true)
                                })
                                .inner;
                            if let Some(rc) = rc {
                                match rc {
                                    tree::TreeEvent::RightClick { path, pos } => {
                                        self.ctx_menu = Some(ContextMenu { path, pos });
                                    }
                                    tree::TreeEvent::Pick { path } => self.toggle_target(path),
                                }
                            }
                        }
                    }
                }

        });

        // ── 우클릭 컨텍스트 메뉴 ─────────────────────────────────
        if let Some(menu) = self.ctx_menu.clone() {
            egui::Area::new(egui::Id::unique("ctx_menu"))
                .fixed_pos(menu.pos)
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    egui::Frame::popup(&ui.style()).show(ui, |ui| {
                        if ui.button("📁 폴더생성").clicked() {
                            self.new_folder = Some(NewFolderDialog {
                                parent: menu.path.clone(),
                                name: String::new(),
                                focus: true,
                            });
                        }
                        ui.separator();
                        let protected = fs_ops::is_protected(&menu.path);
                        let del_btn = ui.add_enabled(
                            !protected,
                            egui::Button::new("🗑 폴더삭제"),
                        );
                        if del_btn.clicked() {
                            self.confirm_delete = Some(menu.path.clone());
                        }
                        if protected {
                            del_btn.on_hover_text("드라이브 루트는 삭제할 수 없습니다");
                        }
                    });
                });
            // 메뉴 밖 좌클릭 또는 Esc로 닫기
            if ctx.input(|i| i.pointer.primary_clicked() || i.key_pressed(egui::Key::Escape)) {
                self.ctx_menu = None;
            }
        }

        // ── 새 폴더 만들기 다이얼로그 ────────────────────────────
        let mut submit_new = false;
        let mut close_new = false;
        if let Some(dlg) = self.new_folder.as_mut() {
            let mut open = true;
            egui::Window::new("새 폴더 만들기")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(egui::RichText::new(dlg.parent.display().to_string()).weak().small());
                    ui.label(
                        egui::RichText::new("다른 지정 드라이브에도 같은 이름의 폴더가 함께 생성됩니다")
                            .weak()
                            .small(),
                    );
                    ui.separator();
                    let resp = ui
                        .add_sized(
                            [320.0, 0.0],
                            egui::TextEdit::singleline(&mut dlg.name)
                                .hint_text("폴더 이름"),
                        );
                    if dlg.focus {
                        resp.request_focus();
                        dlg.focus = false;
                    }
                    ui.horizontal(|ui| {
                        if ui.add(theme::primary_button("확인")).clicked() {
                            submit_new = true;
                        }
                        if ui.button("취소").clicked() {
                            close_new = true;
                        }
                    });
                });
            if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                submit_new = true;
            }
            if !open {
                close_new = true;
            }
        }
        if submit_new {
            if let Some(dlg) = self.new_folder.take() {
                match fs_ops::create_folder(&dlg.parent, &dlg.name) {
                    Ok(p) => {
                        self.set_status(&format!("폴더 생성: {}", p.display()));
                        // 반대편 지정 드라이브에도 동일하게 생성
                        if let Some(mparent) = self.mirror_path(&dlg.parent) {
                            if let Err(e) = fs_ops::create_folder(&mparent, &dlg.name) {
                                self.report_error(&format!(
                                    "미러 폴더 생성 실패 ({}): {}",
                                    mparent.display(),
                                    e
                                ));
                            }
                        }
                        self.tree.refresh_loaded();
                    }
                    Err(e) => self.report_error(&format!("폴더 생성 실패: {}", e)),
                }
            }
        }
        if close_new {
            self.new_folder = None;
        }

        // ── 폴더 삭제 확인 다이얼로그 ────────────────────────────
        let mut do_delete = false;
        let mut close_del = false;
        if let Some(path) = self.confirm_delete.clone() {
            let mut open = true;
            egui::Window::new("폴더 삭제 확인")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label("정말 삭제할까요?");
                    ui.label(egui::RichText::new(path.display().to_string()).strong());
                    ui.label(
                        egui::RichText::new("내부 파일·하위 폴더도 함께 삭제됩니다.\n다른 지정 드라이브의 동일 폴더도 함께 삭제됩니다.\n(휴지통으로 이동 → 복구 가능)")
                            .weak()
                            .small(),
                    );
                    ui.horizontal(|ui| {
                        if ui.add(theme::destructive_button("삭제")).clicked() {
                            do_delete = true;
                        }
                        if ui.button("취소").clicked() {
                            close_del = true;
                        }
                    });
                });
            if !open {
                close_del = true;
            }
        }
        if do_delete {
            if let Some(path) = self.confirm_delete.clone() {
                match fs_ops::delete_folder_to_trash(&path) {
                    Ok(_) => {
                        self.set_status(&format!("휴지통으로 이동: {}", path.display()));
                        // 반대편 지정 드라이브에도 동일하게 삭제
                        if let Some(mp) = self.mirror_path(&path) {
                            if mp.exists() {
                                if let Err(e) = fs_ops::delete_folder_to_trash(&mp) {
                                    self.report_error(&format!(
                                        "미러 폴더 삭제 실패 ({}): {}",
                                        mp.display(),
                                        e
                                    ));
                                }
                            }
                        }
                        self.tree.refresh_loaded();
                    }
                    Err(e) => self.report_error(&format!("삭제 실패: {}", e)),
                }
            }
        }
        if close_del || do_delete {
            self.confirm_delete = None;
        }

        // ── 불일치 폴더 일괄 삭제 확인 다이얼로그 ────────────────
        if self.confirm_delete_diffs {
            let count = self
                .struct_diff
                .as_ref()
                .map(|d| d.len())
                .unwrap_or(0);
            let preview: Vec<String> = self
                .struct_diff
                .as_ref()
                .map(|diffs| {
                    let r1 = self.config.target_root_1.clone().unwrap_or_default();
                    let r2 = self.config.target_root_2.clone().unwrap_or_default();
                    diffs
                        .iter()
                        .take(8)
                        .map(|d| {
                            let root = match d.side {
                                fs_ops::DiffSide::OnlyIn1 => &r1,
                                fs_ops::DiffSide::OnlyIn2 => &r2,
                            };
                            format!("{}\\{}", root, d.rel)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut do_all = false;
            let mut do_create = false;
            egui::Window::new("불일치 폴더 해소")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(
                        theme::semibold_text(format!("불일치 폴더 {} 개", count), 15.0),
                    );
                    ui.label("어떻게 처리할까요?");
                    for p in &preview {
                        ui.label(egui::RichText::new(p).small());
                    }
                    if count > preview.len() {
                        ui.label(egui::RichText::new(format!("... 외 {} 개", count - preview.len()))
                            .small()
                            .weak());
                    }
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new("🗑 폴더 삭제 — 있는 쪽 폴더를 휴지통으로 이동\n    (내부 파일·하위 폴더 포함 → 복구 가능)")
                                .small()
                                .weak(),
                        );
                        ui.label(
                            egui::RichText::new("📁 폴더 생성 + 복사 — 없는 쪽에 동일한 폴더를 만들고\n    있는 쪽의 원본 데이터를 전부 복사 (기존 파일은 덮어씀)")
                                .small()
                                .weak(),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(theme::destructive_button("🗑 폴더 삭제"))
                            .clicked()
                        {
                            do_all = true;
                        }
                        if ui
                            .add(theme::primary_button("📁 폴더 생성 + 복사"))
                            .clicked()
                        {
                            do_create = true;
                        }
                        if ui.button("취소").clicked() {
                            self.confirm_delete_diffs = false;
                        }
                    });
                });
            if do_all {
                // 즉시 삭제하지 않고 2차 경고 다이얼로그를 띄운 뒤 실행
                self.confirm_delete_diffs = false;
                self.confirm_delete_warn = true;
            }
            if do_create {
                self.confirm_delete_diffs = false;
                self.create_missing_diffs(&ctx);
            }
        }

        // ── 불일치 폴더 삭제 — 2차 확인 경고 다이얼로그 ─────────────
        if self.confirm_delete_warn {
            let count = self
                .struct_diff
                .as_ref()
                .map(|d| d.len())
                .unwrap_or(0);
            let mut confirm = false;
            egui::Window::new("⚠ 삭제 확인")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label(theme::semibold_text("정말로 삭제하시겠습니까?", 15.0));
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(format!(
                            "불일치 폴더 {} 개가 각 지정 드라이브에서 휴지통으로 이동됩니다.",
                            count
                        ))
                        .color(theme::INK),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "폴더 안의 파일·하위 폴더가 모두 포함됩니다.\n휴지통에서 언제든 복구할 수 있습니다."
                        )
                        .small()
                        .weak(),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(theme::destructive_button(format!(
                                "🗑 확인 — {} 개 삭제",
                                count
                            )))
                            .on_hover_text("휴지통으로 이동 (복구 가능)")
                            .clicked()
                        {
                            confirm = true;
                        }
                        if ui.button("취소").clicked() {
                            self.confirm_delete_warn = false;
                        }
                    });
                    ui.add_space(4.0);
                });
            ctx.request_repaint();
            if confirm {
                self.confirm_delete_warn = false;
                self.remove_mismatched();
            }
        }
    }
}

fn main() {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };
    if let Err(e) = eframe::run_native(
        "PhotoSync — 사진/동영상 복사 도구",
        options,
        Box::new(|cc| Ok(Box::new(PhotoSyncApp::new(cc)))),
    ) {
        eprintln!("앱 실행 실패: {e}");
    }
}
