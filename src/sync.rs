use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::thread;

/// 동일한 이름의 파일이 이미 존재할 때의 사용자 선택지
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    /// 기존 파일을 덮어씀
    Overwrite,
    /// 건너뜀
    Skip,
    /// 이름 뒤에 (1), (2)… 를 붙여 다른 이름으로 저장
    Rename,
}

/// 백그라운드 복사 스레드 → UI 로 전달할 이벤트
#[derive(Clone, Debug)]
pub enum SyncEvent {
    Started { total: usize },
    Copied { rel: String },
    Skipped { rel: String },
    Failed { rel: String, msg: String },
    /// 대상에 동일한 이름의 파일이 존재 — UI 다이얼로그에서 선택을 받음.
    /// `response` 로 ConflictChoice 전달까지 스레드가 대기한다.
    Conflict {
        rel: String,
        dest: String,
        response: Sender<ConflictChoice>,
    },
    /// 1단계(모든 대상 복사) 완료 → 2단계(원본 삭제) 시작
    DeletingOriginals,
    OriginalRemoved { rel: String },
    Finished { copied: usize, skipped: usize, failed: usize, removed: usize },
}

/// 사진/동영상 확장자 여부
pub fn is_media_file(exts: &[String], path: &Path) -> bool {
    match path.extension() {
        Some(e) => exts.iter().any(|x| x == &e.to_string_lossy().to_lowercase()),
        None => false,
    }
}

/// 원본 폴더를 재귀 순회하며 복사할 파일 목록 (상대 경로)
fn collect_media(source: &Path, exts: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(source)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if entry.file_type().is_file() && is_media_file(exts, entry.path()) {
            out.push(entry.path().to_path_buf());
        }
    }
    out.sort();
    out
}

/// `.part` 임시 파일에 복사 후 rename (중단 시 깨진 파일 방지)
fn copy_atomic(src: &Path, dest: &Path) -> anyhow::Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut part = dest.as_os_str().to_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    match std::fs::copy(src, &part) {
        Ok(_) => {}
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e.into());
        }
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

/// 대상에 이미 같은 이름의 파일이 존재하는지 (덮어쓰기 여부 결정용)
fn dest_exists(dest: &Path) -> bool {
    dest.exists()
}

/// `이름(1).jpg`, `이름(2).jpg`… 처럼 비어 있는 첫 번째 이름을 반환
fn unique_dest(dest: &Path) -> PathBuf {
    if !dest_exists(dest) {
        return dest.to_path_buf();
    }
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let parent = dest.parent().unwrap_or(Path::new(""));
    for i in 1.. {
        let cand = parent.join(format!("{}({}){}", stem, i, ext));
        if !cand.exists() {
            return cand;
        }
    }
    unreachable!("빈 이름 공간 없음")
}

/// 원본 폴더의 사진/동영상 파일 목록 (절대 경로, 정렬됨)
pub fn scan_media(source: &Path, exts: &[String]) -> Vec<PathBuf> {
    collect_media(source, exts)
}

/// 복사 작업 시작. 백그라운드 스레드에서 실행되고 이벤트 채널로 진행 상황 전달.
///
/// **1단계(복사)**: 각 파일을 `.part` 임시 저장 → rename으로 모든 대상에 안전하게 복사
/// (하위 폴더 구조 그대로 미러링).
/// **2단계(원본 삭제)**: 모든 대상 복사가 끝난 뒤, 모든 대상 복사에 성공한 파일만
/// 원본을 삭제한다. 하나라도 실패·건너뜀·중단된 파일의 원본은 보존된다.
/// **3단계(빈 폴더 정리)**: 파일 삭제 후 비워진 원본 내 하위 폴더를 deepest-first로
/// 삭제한다. 비미디어·숨김 파일이 남아 있는 폴더와 원본 루트는 보존된다.
///
/// `append_source_name`이 켜져 있으면 `대상\원본폴더명\...` 구조로,
/// 꺼져 있으면 `대상\...` 바로 미러링.
pub fn spawn_sync(
    source: PathBuf,
    targets: Vec<PathBuf>,
    exts: Vec<String>,
    append_source_name: bool,
    tx: Sender<SyncEvent>,
    cancel: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let files = collect_media(&source, &exts);
        // 하위 폴더 수 (3단계 빈 폴더 삭제 작업 상한)
        let dir_count = walkdir::WalkDir::new(&source)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_dir())
            .count();
        // 전체 진행량 = 복사(파일 × 대상 수) + 원본 파일 삭제 + 빈 폴더 삭제
        let total = files.len() * targets.len() + files.len() + dir_count;
        let _ = tx.send(SyncEvent::Started { total });

        let source_name = source
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();

        let mut copied = 0usize;
        let mut skipped = 0usize;
        let mut failed = 0usize;
        let mut removed = 0usize;
        // 2단계에서 삭제할 원본 목록 (1단계 복사가 모두 끝난 뒤 처리)
        let mut removable: Vec<PathBuf> = Vec::new();

        // ── 1단계: 모든 대상에 복사 ──
        for file in &files {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let rel = match file.strip_prefix(&source) {
                Ok(r) => r.to_path_buf(),
                Err(_) => continue,
            };
            let mut file_copied = 0usize;
            let mut file_failed = 0usize;
            for target in &targets {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let dest = if append_source_name && !source_name.is_empty() {
                    target.join(&source_name).join(&rel)
                } else {
                    target.join(&rel)
                };
                let rel_str = rel.to_string_lossy().to_string();
                // 동일한 이름의 파일이 이미 있으면 사용자에게 선택을 받는다
                // (덮어쓸지 / 건너뜀 / 다른 이름으로 저장)
                let choice = if dest.exists() {
                    let (rtx, rrx) = std::sync::mpsc::channel();
                    let _ = tx.send(SyncEvent::Conflict {
                        rel: rel_str.clone(),
                        dest: dest.to_string_lossy().to_string(),
                        response: rtx,
                    });
                    // UI 응답 대기 — 실패(창 종료 등) 시 안전하게 건너뜀
                    match rrx.recv() {
                        Ok(c) => c,
                        Err(_) => ConflictChoice::Skip,
                    }
                } else {
                    ConflictChoice::Skip // 충돌 없음 → 그대로 복사 (아래 분기 참조)
                };
                if dest.exists() {
                    // 충돌 상황에서 사용자가 고른 처리
                    match choice {
                        ConflictChoice::Skip => {
                            skipped += 1;
                            let _ = tx.send(SyncEvent::Skipped { rel: rel_str });
                            continue;
                        }
                        ConflictChoice::Overwrite => {}
                        ConflictChoice::Rename => {
                            let new_dest = unique_dest(&dest);
                            match copy_atomic(file, &new_dest) {
                                Ok(_) => {
                                    copied += 1;
                                    file_copied += 1;
                                    let _ = tx.send(SyncEvent::Copied {
                                        rel: format!("{} → {}", rel_str, new_dest.display()),
                                    });
                                    continue;
                                }
                                Err(e) => {
                                    failed += 1;
                                    file_failed += 1;
                                    let _ = tx.send(SyncEvent::Failed {
                                        rel: rel_str,
                                        msg: e.to_string(),
                                    });
                                    continue;
                                }
                            }
                        }
                    }
                }
                match copy_atomic(file, &dest) {
                    Ok(_) => {
                        copied += 1;
                        file_copied += 1;
                        let _ = tx.send(SyncEvent::Copied { rel: rel_str });
                    }
                    Err(e) => {
                        failed += 1;
                        file_failed += 1;
                        let _ = tx.send(SyncEvent::Failed { rel: rel_str, msg: e.to_string() });
                    }
                }
            }
            // 모든 대상 복사가 성공 && 중단 요청이 없었던 파일만 원본 삭제 대상에 포함.
            // 하나라도 실패하거나 중단된 경우 원본을 남겨 데이터 유실을 방지한다.
            if file_failed == 0
                && file_copied == targets.len()
                && !cancel.load(Ordering::Relaxed)
            {
                removable.push(file.clone());
            }
        }

        // ── 2단계: 원본 삭제 (복사가 모두 끝난 뒤 진행) ──
        if !removable.is_empty() {
            let _ = tx.send(SyncEvent::DeletingOriginals);
            for file in &removable {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let rel_str = file
                    .strip_prefix(&source)
                    .map(|r| r.to_string_lossy().to_string())
                    .unwrap_or_else(|_| file.to_string_lossy().to_string());
                match std::fs::remove_file(file) {
                    Ok(_) => {
                        removed += 1;
                        let _ = tx.send(SyncEvent::OriginalRemoved { rel: rel_str });
                    }
                    Err(e) => {
                        failed += 1;
                        let _ = tx.send(SyncEvent::Failed {
                            rel: rel_str,
                            msg: format!("원본 삭제 실패 (대상 복사는 완료됨): {}", e),
                        });
                    }
                }
            }
        }
        // ── 3단계: 복사로 비워진 원본 내 하위 폴더 삭제 (가장 깊은 폴더 우선) ──
        if !cancel.load(Ordering::Relaxed) {
            let mut dirs: Vec<PathBuf> = walkdir::WalkDir::new(&source)
                .follow_links(false)
                .contents_first(true)
                .into_iter()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_dir())
                .map(|e| e.path().to_path_buf())
                .collect();
            // 깊은 폴더부터 (자식 삭제 후 부모 삭제 가능)
            dirs.sort_by(|a, b| b.components().count().cmp(&a.components().count()));
            for dir in dirs {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if dir == source {
                    continue; // 원본 루트는 보존
                }
                // 완전히 빈 폴더만 삭제 — 비미디어·숨김 파일이 남아 있으면 보존
                let is_empty = std::fs::read_dir(&dir)
                    .map(|mut rd| rd.next().is_none())
                    .unwrap_or(false);
                if !is_empty {
                    continue;
                }
                let rel_str = dir
                    .strip_prefix(&source)
                    .map(|r| r.to_string_lossy().to_string())
                    .unwrap_or_else(|_| dir.to_string_lossy().to_string());
                match std::fs::remove_dir(&dir) {
                    Ok(_) => {
                        removed += 1;
                        let _ = tx.send(SyncEvent::OriginalRemoved {
                            rel: format!("{} (폴더)", rel_str),
                        });
                    }
                    Err(e) => {
                        failed += 1;
                        let _ = tx.send(SyncEvent::Failed {
                            rel: rel_str,
                            msg: format!("원본 폴더 삭제 실패 (대상 복사는 완료됨): {}", e),
                        });
                    }
                }
            }
        }
        let _ = tx.send(SyncEvent::Finished { copied, skipped, failed, removed });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exts() -> Vec<String> {
        vec!["jpg".to_string()]
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("photo_sync_test_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn write_file(path: &Path, content: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn run_events(source: &Path, targets: Vec<PathBuf>) -> Vec<SyncEvent> {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        spawn_sync(source.to_path_buf(), targets, exts(), false, tx, cancel)
            .join()
            .unwrap();
        let mut events = Vec::new();
        while let Ok(ev) = rx.recv() {
            events.push(ev);
        }
        events
    }

    fn run(source: &Path, targets: Vec<PathBuf>) -> (usize, usize, usize, usize) {
        let mut copied = 0;
        let mut skipped = 0;
        let mut failed = 0;
        let mut removed = 0;
        for ev in run_events(source, targets) {
            match ev {
                SyncEvent::Copied { .. } => copied += 1,
                SyncEvent::Skipped { .. } => skipped += 1,
                SyncEvent::Failed { .. } => failed += 1,
                SyncEvent::OriginalRemoved { .. } => removed += 1,
                SyncEvent::Finished {
                    copied: c,
                    skipped: s,
                    failed: f,
                    removed: r,
                } => {
                    copied = c;
                    skipped = s;
                    failed = f;
                    removed = r;
                }
                _ => {}
            }
        }
        (copied, skipped, failed, removed)
    }

    /// 충돌(동일한 이름 존재)이发生时 자동으로 주어진 선택지를 응답하며 실행
    fn run_with_choice(
        source: &Path,
        targets: Vec<PathBuf>,
        choice: ConflictChoice,
    ) -> (usize, usize, usize, usize) {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let src = source.to_path_buf();
        let handle = std::thread::spawn(move || {
            spawn_sync(src, targets, exts(), false, tx, cancel)
                .join()
                .unwrap();
        });
        let mut copied = 0;
        let mut skipped = 0;
        let mut failed = 0;
        let mut removed = 0;
        loop {
            let ev = match rx.recv() {
                Ok(ev) => ev,
                Err(_) => break,
            };
            match ev {
                SyncEvent::Copied { .. } => copied += 1,
                SyncEvent::Skipped { .. } => skipped += 1,
                SyncEvent::Failed { .. } => failed += 1,
                SyncEvent::OriginalRemoved { .. } => removed += 1,
                SyncEvent::Finished {
                    copied: c,
                    skipped: s,
                    failed: f,
                    removed: r,
                } => {
                    copied = c;
                    skipped = s;
                    failed = f;
                    removed = r;
                }
                SyncEvent::Conflict { response, .. } => {
                    let _ = response.send(choice);
                }
                _ => {}
            }
        }
        handle.join().unwrap();
        (copied, skipped, failed, removed)
    }

    /// 동일한 이름 존재 + 덮어쓰기 선택 → 기존 파일이 새 내용으로 대체되고 원본 삭제
    #[test]
    fn conflict_overwrite_replaces_existing() {
        let root = tmpdir("overwrite");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("a.jpg"), b"NEW");
        write_file(&target.join("a.jpg"), b"OLD");

        let (copied, skipped, failed, removed) =
            run_with_choice(&source, vec![target.clone()], ConflictChoice::Overwrite);
        assert_eq!((copied, skipped, failed, removed), (1, 0, 0, 1));
        assert_eq!(std::fs::read(target.join("a.jpg")).unwrap(), b"NEW");
        assert!(!source.join("a.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 동일한 이름 존재 + 건너뜀 선택 → 기존 파일 보존, 원본도 보존
    #[test]
    fn conflict_skip_keeps_both() {
        let root = tmpdir("skip2");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("a.jpg"), b"NEW");
        write_file(&target.join("a.jpg"), b"OLD");

        let (copied, skipped, failed, removed) =
            run_with_choice(&source, vec![target.clone()], ConflictChoice::Skip);
        assert_eq!((copied, skipped, failed, removed), (0, 1, 0, 0));
        assert_eq!(std::fs::read(target.join("a.jpg")).unwrap(), b"OLD");
        assert!(source.join("a.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 동일한 이름 존재 + 다른 이름 선택 → "a(1).jpg"로 저장되고 원본 삭제
    #[test]
    fn conflict_rename_saves_with_suffix() {
        let root = tmpdir("rename");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("a.jpg"), b"NEW");
        write_file(&target.join("a.jpg"), b"OLD");

        let (copied, _, failed, removed) =
            run_with_choice(&source, vec![target.clone()], ConflictChoice::Rename);
        assert_eq!((copied, failed, removed), (1, 0, 1));
        assert_eq!(std::fs::read(target.join("a.jpg")).unwrap(), b"OLD");
        assert_eq!(std::fs::read(target.join("a(1).jpg")).unwrap(), b"NEW");
        assert!(!source.join("a.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// unique_dest: 같은 이름이 반복되어도 (1), (2)… 순차적으로 빈 이름을 찾음
    #[test]
    fn unique_dest_increments_suffix() {
        let root = tmpdir("unique");
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a.jpg");
        write_file(&a, b"X");
        assert_eq!(unique_dest(&root.join("b.jpg")), root.join("b.jpg"));
        let a1 = root.join("a(1).jpg");
        write_file(&a1, b"Y");
        assert_eq!(unique_dest(&a), root.join("a(2).jpg"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 복사 후 원본 삭제: 모든 대상에 복사되고 나면 원본에서 삭제되고,
    /// 비워진 하위 폴더도 함께 삭제된다
    #[test]
    fn copies_to_target_then_removes_source() {
        let root = tmpdir("copy_remove");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("a.jpg"), b"AAA");
        write_file(&source.join("sub").join("b.jpg"), b"BBB");

        let (copied, skipped, failed, removed) = run(&source, vec![target.clone()]);
        // 파일 2개 + 비워진 "sub" 폴더 1개 삭제
        assert_eq!((copied, skipped, failed, removed), (2, 0, 0, 3));
        assert!(target.join("a.jpg").exists());
        assert!(target.join("sub").join("b.jpg").exists());
        assert!(!source.join("a.jpg").exists());
        assert!(!source.join("sub").join("b.jpg").exists());
        assert!(!source.join("sub").exists()); // 빈 하위 폴더 삭제
        assert!(source.exists()); // 원본 루트는 보존
        assert_eq!(std::fs::read(target.join("a.jpg")).unwrap(), b"AAA");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 중첩 하위 폴더: 폴더 구조 그대로 복사 후 비워진 폴더는 deepest-first로 삭제,
    /// 비미디어 파일이 남은 폴더는 보존
    #[test]
    fn removes_empty_subfolders_deepest_first() {
        let root = tmpdir("folderclean");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("trip").join("2024").join("a.jpg"), b"A");
        write_file(&source.join("keep").join("note.txt"), b"N"); // 비미디어 → 폴더 보존

        let (copied, _, failed, removed) = run(&source, vec![target.clone()]);
        assert_eq!((copied, failed), (1, 0));
        // 대상에는 폴더 구조 그대로 복사됨
        assert!(target.join("trip").join("2024").join("a.jpg").exists());
        // 원본: 복사로 비워진 중첩 폴더는 모두 삭제
        assert!(!source.join("trip").join("2024").exists());
        assert!(!source.join("trip").exists());
        // 비미디어 파일이 남은 폴더는 보존
        assert!(source.join("keep").join("note.txt").exists());
        // 파일 1개 + 폴더 2개(trip/2024, trip) 삭제
        assert_eq!(removed, 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 여러 대상(두 드라이브): 모든 대상에 복사 성공해야 원본 삭제
    #[test]
    fn copies_to_multiple_targets_then_removes_source() {
        let root = tmpdir("multi");
        let source = root.join("src");
        let t1 = root.join("dst1");
        let t2 = root.join("dst2");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&t1).unwrap();
        std::fs::create_dir_all(&t2).unwrap();
        write_file(&source.join("a.jpg"), b"AAA");

        let (copied, _, failed, removed) = run(&source, vec![t1.clone(), t2.clone()]);
        assert_eq!((copied, failed, removed), (2, 0, 1));
        assert!(t1.join("a.jpg").exists());
        assert!(t2.join("a.jpg").exists());
        assert!(!source.join("a.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 같은 이름이 대상에 있으면(건너뜀 응답) 기존 파일 보존, 원본도 보존
    #[test]
    fn skips_existing_dest_and_keeps_source() {
        let root = tmpdir("skip");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("a.jpg"), b"NEW");
        write_file(&target.join("a.jpg"), b"OLD");

        let (copied, skipped, failed, removed) =
            run_with_choice(&source, vec![target.clone()], ConflictChoice::Skip);
        assert_eq!((copied, skipped, failed, removed), (0, 1, 0, 0));
        assert_eq!(std::fs::read(target.join("a.jpg")).unwrap(), b"OLD");
        assert!(source.join("a.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 실행 후 새 파일이 추가되면 다시 실행 시 복사·삭제된다 (반복 실행)
    #[test]
    fn repeated_runs_copy_then_remove() {
        let root = tmpdir("repeat");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("a.jpg"), b"AAA");

        let (c1, _, f1, r1) = run(&source, vec![target.clone()]);
        assert_eq!((c1, f1, r1), (1, 0, 1));
        assert!(!source.join("a.jpg").exists());

        // 새 파일 추가 후 재실행
        write_file(&source.join("b.jpg"), b"BBB");
        let (c2, _, f2, r2) = run(&source, vec![target.clone()]);
        assert_eq!((c2, f2, r2), (1, 0, 1));
        assert!(target.join("b.jpg").exists());
        assert!(!source.join("b.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 중단 요청 시 복사도 삭제도 진행되지 않고 원본이 보존된다
    #[test]
    fn cancel_keeps_originals() {
        let root = tmpdir("cancel");
        let source = root.join("src");
        let target = root.join("dst");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        write_file(&source.join("a.jpg"), b"AAA");

        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(true)); // 시작 전 중단
        spawn_sync(source.to_path_buf(), vec![target.clone()], exts(), false, tx, cancel)
            .join()
            .unwrap();
        let mut removed = 0;
        let mut copied = 0;
        while let Ok(ev) = rx.recv() {
            match ev {
                SyncEvent::Copied { .. } => copied += 1,
                SyncEvent::OriginalRemoved { .. } => removed += 1,
                _ => {}
            }
        }
        assert_eq!((copied, removed), (0, 0));
        assert!(source.join("a.jpg").exists());
        assert!(!target.join("a.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 순서 검증: 모든 복사 이벤트가 끝난 뒤에야 원본 삭제가 시작된다
    #[test]
    fn deletes_originals_only_after_all_copies() {
        let root = tmpdir("order");
        let source = root.join("src");
        let t1 = root.join("dst1");
        let t2 = root.join("dst2");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&t1).unwrap();
        std::fs::create_dir_all(&t2).unwrap();
        write_file(&source.join("a.jpg"), b"AAA");

        let events = run_events(&source, vec![t1, t2]);
        let last_copy = events
            .iter()
            .rposition(|e| matches!(e, SyncEvent::Copied { .. }))
            .unwrap();
        let delete_start = events
            .iter()
            .position(|e| matches!(e, SyncEvent::DeletingOriginals))
            .unwrap();
        let last_remove = events
            .iter()
            .rposition(|e| matches!(e, SyncEvent::OriginalRemoved { .. }))
            .unwrap();
        assert!(delete_start > last_copy, "복사 완료 전 삭제 시작됨");
        assert!(last_remove > delete_start);
        let _ = std::fs::remove_dir_all(&root);
    }
}