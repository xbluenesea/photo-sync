use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::fs_ops;

/// 앱 설정 (저장/로드 대상)
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    /// 원본 폴더 경로
    pub source_folder: Option<String>,
    /// 복사 대상 폴더 목록 (우클릭으로 추가)
    pub targets: Vec<String>,
    /// 대상 폴더 아래에 원본 폴더명을 만들어 복사할지
    pub append_source_name: bool,
    /// 복사 대상 지정 1 (메뉴에서 지정)
    pub target_root_1: Option<String>,
    /// 복사 대상 지정 2 (메뉴에서 지정)
    pub target_root_2: Option<String>,
    /// 복사할 확장자 필터 (쉼표 구분, 소문자)
    pub extensions: String,
    /// 마지막 구조 검사 시의 지정 루트 ([지정1, 지정2])
    #[serde(default)]
    pub checked_roots: Option<[String; 2]>,
    /// 마지막 구조 검사 결과 — 루트 변경 없으면 재검사 대신 이 결과를 복원
    #[serde(default)]
    pub checked_diff: Option<Vec<fs_ops::DiffEntry>>,
    /// 3번 패널(진행 상황·로그) 표시 여부 — 상단 ▶/◀ 버튼으로 토글
    #[serde(default = "default_show_log_panel")]
    pub show_log_panel: bool,
}

fn default_show_log_panel() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            source_folder: None,
            targets: Vec::new(),
            append_source_name: false,
            target_root_1: None,
            target_root_2: None,
            extensions: "jpg,jpeg,png,gif,heic,webp,bmp,dng,cr2,nef,mp4,mov,avi,mkv,m4v,wmv,3gp"
                .to_string(),
            checked_roots: None,
            checked_diff: None,
            show_log_panel: true,
        }
    }
}

impl Config {
    /// 설정 파일 경로: %APPDATA%\PhotoSync\config.json
    pub fn config_path() -> PathBuf {
        let mut path = dirs_appdata();
        path.push("PhotoSync");
        path.set_file_name("config.json");
        path
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(data) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<Config>(&data) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_string_pretty(self)?;
        std::fs::write(path, data)?;
        Ok(())
    }

    /// 확장자 필터를 소문자 Vec로 파싱
    pub fn extension_list(&self) -> Vec<String> {
        self.extensions
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect()
    }
}

/// %APPDATA% 경로 (Windows). 폴백으로 홈 디렉터리.
fn dirs_appdata() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata)
    } else {
        std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."))
    }
}