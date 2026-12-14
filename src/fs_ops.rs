use std::path::{Path, PathBuf};

/// 트리/목록에 표시할 폴더 항목
#[derive(Clone, Debug)]
pub struct ChildEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
}

/// 폴더의 바로 안 항목 목록 (폴더 먼저, 이름 오름차순). 접근 불가 항목은 건너뜀.
pub fn list_children(path: &Path, dirs_only: bool) -> Vec<ChildEntry> {
    let mut dirs: Vec<ChildEntry> = Vec::new();
    let mut files: Vec<ChildEntry> = Vec::new();
    let rd = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => return Vec::new(),
    };
    for entry in rd.flatten() {
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().to_string();
        let p = entry.path();
        if ft.is_dir() {
            // 숨김/시스템 폴더는 트리에 표시하지 않음 (구조 비교와 동일 규칙)
            if is_hidden(&p) {
                continue;
            }
            dirs.push(ChildEntry { name, path: p, is_dir: true });
        } else if !dirs_only {
            files.push(ChildEntry { name, path: p, is_dir: false });
        }
    }
    let cmp = |a: &ChildEntry, b: &ChildEntry| a.name.to_lowercase().cmp(&b.name.to_lowercase());
    dirs.sort_by(cmp);
    files.sort_by(cmp);
    dirs.extend(files);
    dirs
}

/// 부모 폴더 안에 새 하위 폴더 생성
pub fn create_folder(parent: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let name = name.trim();
    anyhow::ensure!(!name.is_empty(), "폴더 이름이 비어 있습니다");
    anyhow::ensure!(
        !name.contains('/') && !name.contains('\\') && !name.contains(':') && !name.contains('*')
            && !name.contains('?') && !name.contains('"') && !name.contains('<')
            && !name.contains('>') && !name.contains('|'),
        "사용할 수 없는 문자가 포함된 이름입니다"
    );
    let new_path = parent.join(name);
    anyhow::ensure!(!new_path.exists(), "'{}' 이미 존재합니다", name);
    std::fs::create_dir(&new_path)?;
    Ok(new_path)
}

/// 드라이브 루트 등 삭제하면 안 되는 경로인지
pub fn is_protected(path: &Path) -> bool {
    // 부모가 없으면 드라이브 루트(C:\, D:\ 등)
    match path.parent() {
        None => true,
        Some(p) => p == path,
    }
}

/// 폴더를 휴지통으로 이동 (복구 가능)
pub fn delete_folder_to_trash(path: &Path) -> anyhow::Result<()> {
    anyhow::ensure!(path.exists(), "폴더가 이미 없습니다");
    anyhow::ensure!(!is_protected(path), "드라이브 루트는 삭제할 수 없습니다");
    trash::delete(path)?;
    Ok(())
}

/// 폴더의 모든 내용(파일·하위 폴더)을 재귀 복사 — 폴더 미러링(불일치 해소)용.
/// 동일한 이름의 파일이 있으면 덮어쓴다. 숨김/시스템 파일·폴더는 건너뜀.
/// 복사된 파일 절대 경로를 콜백으로 반환.
pub fn copy_folder_contents(
    src: &Path,
    dest: &Path,
    mut on_file: impl FnMut(PathBuf),
) -> anyhow::Result<usize> {
    anyhow::ensure!(src.is_dir(), "원본 폴더가 아닙니다: {}", src.display());
    let mut count = 0usize;
    let mut stack = vec![(src.to_path_buf(), dest.to_path_buf())];
    while let Some((dir, dest_dir)) = stack.pop() {
        std::fs::create_dir_all(&dest_dir)?;
        for entry in std::fs::read_dir(&dir)? {
            let entry = match entry {
                Ok(e) => e,
                Err(_) => continue,
            };
            let ft = match entry.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            let name = entry.file_name();
            let src_path = entry.path();
            let dest_path = dest_dir.join(&name);
            if ft.is_dir() {
                if is_hidden(&src_path) {
                    continue;
                }
                stack.push((src_path, dest_path));
            } else {
                if let Some(parent) = dest_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::copy(&src_path, &dest_path)?;
                count += 1;
                on_file(dest_path);
            }
        }
    }
    Ok(count)
}

/// 불일치 폴더 미러링(생성+복사) 백그라운드 작업 → UI 이벤트
#[derive(Clone, Debug)]
pub enum FixEvent {
    Started { total: usize },
    /// 복사 완료된 파일 (대상 기준 상대 경로)
    Copied { rel: String },
    /// 실패 — 경로 + 오류 메시지
    Failed { rel: String, msg: String },
    Finished { copied: usize, failed: usize },
}

/// 구조 차이 항목이 어느 쪽에 있는지
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum DiffSide {
    /// 지정 1에만 있음
    OnlyIn1,
    /// 지정 2에만 있음
    OnlyIn2,
}

/// 폴더 구조 차이 한 건 (루트 기준 상대 경로)
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DiffEntry {
    pub rel: String,
    pub side: DiffSide,
}

/// 두 폴더의 하위 폴더 구조(디렉터리만, 대소문자 무시)가 동일한지 비교.
/// 차이 항목 목록 반환 — 비어 있으면 동일한 구조.
pub fn compare_folder_structure(a: &Path, b: &Path) -> Vec<DiffEntry> {
    let mut diffs = Vec::new();
    let mut stack: Vec<(PathBuf, PathBuf, String)> =
        vec![(a.to_path_buf(), b.to_path_buf(), String::new())];
    while let Some((pa, pb, rel)) = stack.pop() {
        let da = dir_names(&pa);
        let db = dir_names(&pb);
        for (k, name) in &da {
            match db.iter().find(|(k2, _)| k2 == k) {
                Some((_, name2)) => {
                    let child_rel = join_rel(&rel, name);
                    stack.push((pa.join(name), pb.join(name2), child_rel));
                }
                None => diffs.push(DiffEntry {
                    rel: join_rel(&rel, name),
                    side: DiffSide::OnlyIn1,
                }),
            }
        }
        for (k, name) in &db {
            if !da.iter().any(|(k2, _)| k2 == k) {
                diffs.push(DiffEntry {
                    rel: join_rel(&rel, name),
                    side: DiffSide::OnlyIn2,
                });
            }
        }
    }
    diffs.sort_by(|x, y| x.rel.to_lowercase().cmp(&y.rel.to_lowercase()));
    diffs
}

/// 바로 안의 폴더 이름 목록 — (소문자 키, 원본 이름), 정렬됨
/// 숨김/시스템 폴더는 구조 비교에서 제외
fn dir_names(p: &Path) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            let ft = match e.file_type() {
                Ok(f) => f,
                Err(_) => continue,
            };
            if ft.is_dir() {
                let path = e.path();
                if is_hidden(&path) {
                    continue;
                }
                let name = e.file_name().to_string_lossy().to_string();
                v.push((name.to_lowercase(), name));
            }
        }
    }
    v.sort();
    v
}

/// Windows 숨김/시스템 속성 여부
fn is_hidden(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let attr = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attr == u32::MAX {
        // 조회 실패 — 불일치로 오검출하지 않도록 숨김 아닌 것으로 처리
        return false;
    }
    attr & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFileAttributesW(path: *const u16) -> u32;
}

fn join_rel(rel: &str, name: &str) -> String {
    if rel.is_empty() {
        name.to_string()
    } else {
        format!("{}\\{}", rel, name)
    }
}

/// Windows 탐색기 방식 표시 이름: "볼륨 레이블 (D:)"
/// 폴더면 "폴더이름 (D:)", 드라이브 루트면 볼륨 레이블 또는 "로컬 디스크 (D:)"
pub fn explorer_label(root: &Path) -> String {
    match drive_letter(root) {
        Some(d) => {
            let folder = root.file_name().map(|s| s.to_string_lossy().to_string());
            let name = match folder {
                Some(n) => n,
                None => volume_label(d).unwrap_or_else(|| "로컬 디스크".to_string()),
            };
            format!("{} ({}:)", name, d)
        }
        None => root
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| root.display().to_string()),
    }
}

fn drive_letter(root: &Path) -> Option<char> {
    use std::path::Component;
    root.components().find_map(|c| match c {
        Component::Prefix(p) => {
            // "D:\"의.prefix는 "D:" — 첫 문자가 알파벳이면 드라이브 문자
            let s = p.as_os_str().to_string_lossy();
            s.chars().next().filter(|ch| ch.is_ascii_alphabetic())
        }
        _ => None,
    })
}

/// 드라이브 볼륨 레이블 조회 (예: "Back up 4T")
fn volume_label(drive: char) -> Option<String> {
    let root_path: Vec<u16> = format!("\\\\.\\{}:", drive)
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut name_buf = vec![0u16; 521];
    let ok = unsafe {
        GetVolumeInformationW(
            root_path.as_ptr(),
            name_buf.as_mut_ptr(),
            520,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let s: String = name_buf
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| char::from_u32(c as u32).unwrap_or('?'))
        .collect();
    if s.trim().is_empty() {
        None
    } else {
        Some(s)
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetVolumeInformationW(
        root_path_name: *const u16,
        volume_name_buffer: *mut u16,
        volume_name_size: u32,
        serial_number: *mut u32,
        max_component_length: *mut u32,
        file_system_flags: *mut u32,
        file_system_name_buffer: *mut u16,
        file_system_name_size: u16,
    ) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("photo_sync_fsops_test_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn write_file(path: &Path, content: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// 폴더 내용 재귀 복사: 하위 폴더·파일이 모두 대상에 미러링되고 원본은 보존
    #[test]
    fn copies_all_contents_recursively() {
        let root = tmpdir("copy_all");
        let src = root.join("src");
        let dest = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        write_file(&src.join("a.jpg"), b"A");
        write_file(&src.join("sub").join("b.jpg"), b"B");
        write_file(&src.join("sub").join("deep").join("c.txt"), b"C");

        let mut copied = Vec::new();
        let n = copy_folder_contents(&src, &dest, |p| copied.push(p)).unwrap();
        assert_eq!(n, 3);
        assert_eq!(copied.len(), 3);
        assert_eq!(std::fs::read(dest.join("a.jpg")).unwrap(), b"A");
        assert_eq!(std::fs::read(dest.join("sub").join("b.jpg")).unwrap(), b"B");
        assert_eq!(
            std::fs::read(dest.join("sub").join("deep").join("c.txt")).unwrap(),
            b"C"
        );
        // 원본 보존
        assert!(src.join("a.jpg").exists());
        assert!(src.join("sub").join("b.jpg").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 동일한 이름의 파일이 이미 있어도 덮어쓴다
    #[test]
    fn overwrites_existing_files() {
        let root = tmpdir("overwrite");
        let src = root.join("src");
        let dest = root.join("dest");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        write_file(&src.join("a.jpg"), b"NEW");
        write_file(&dest.join("a.jpg"), b"OLD");

        let n = copy_folder_contents(&src, &dest, |_| {}).unwrap();
        assert_eq!(n, 1);
        assert_eq!(std::fs::read(dest.join("a.jpg")).unwrap(), b"NEW");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 없는 원본 폴더는 오류
    #[test]
    fn missing_source_is_error() {
        let root = tmpdir("missing");
        let err = copy_folder_contents(&root.join("nope"), &root.join("dest"), |_| {});
        assert!(err.is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}