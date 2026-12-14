use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::fs_ops::{self, ChildEntry};

/// 우측 트리의 한 노드 상태 (lazy-load)
pub struct TreeNode {
    pub expanded: bool,
    pub loaded: bool,
    pub children: Vec<ChildEntry>,
}

/// 우측 복사 대상 트리 상태
pub struct TreeState {
    pub roots: Vec<PathBuf>,
    pub nodes: HashMap<PathBuf, TreeNode>,
}

/// 트리에서 발생한 이벤트
#[derive(Clone)]
pub enum TreeEvent {
    /// 우클릭 (폴더 경로, 마우스 위치) → 컨텍스트 메뉴
    RightClick { path: PathBuf, pos: egui::Pos2 },
    /// 폴더명 좌클릭 → 복사지정 토글
    Pick { path: PathBuf },
}

impl TreeState {
    pub fn new() -> Self {
        Self { roots: Vec::new(), nodes: HashMap::new() }
    }

    /// 루트 폴더들 지정 (최대 2개, 이전 상태 초기화)
    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        self.roots = roots.into_iter().take(2).collect();
        self.nodes.clear();
        for r in self.roots.clone() {
            self.ensure_loaded(&r);
        }
    }

    /// 노드의 자식을 필요할 때만 로딩
    pub fn ensure_loaded(&mut self, path: &Path) {
        let node = self.nodes.entry(path.to_path_buf()).or_insert(TreeNode {
            expanded: false,
            loaded: false,
            children: Vec::new(),
        });
        if !node.loaded {
            node.children = fs_ops::list_children(path, true);
            node.loaded = true;
        }
    }

    /// 이미 열려 있는 노드들 새로고침 (폴더 생성/삭제/복사 후)
    pub fn refresh_loaded(&mut self) {
        let paths: Vec<PathBuf> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.loaded)
            .map(|(p, _)| p.clone())
            .collect();
        for p in paths {
            if let Some(n) = self.nodes.get_mut(&p) {
                n.loaded = false;
            }
            self.ensure_loaded(&p);
        }
    }
}

/// 우측 트리를 그린다. 이벤트(우클릭→컨텍스트 메뉴, 폴더명 클릭→복사지정) 발생 시 반환.
/// `show_headers=true`면 지정 1/지정 2 섹션 헤더와 함께 두 루트를,
/// `false`면 첫 번째 루트만 헤더 없이 그린다 (구조가 동일한 경우).
pub fn show_tree(
    ui: &mut egui::Ui,
    state: &mut TreeState,
    targets: &[PathBuf],
    show_headers: bool,
) -> Option<TreeEvent> {
    let roots = state.roots.clone();
    let mut result = None;

    if !show_headers {
        // 구조 동일: 첫 루트만 헤더 없이 표시
        let Some(root) = roots.first() else {
            return None;
        };
        state.ensure_loaded(root);
        let root_name = fs_ops::explorer_label(root);
        if let Some(rc) = draw_row(ui, root, &root_name, state, targets, 0) {
            result = Some(rc);
        }
        let root_expanded = state.nodes.get(root).map(|n| n.expanded).unwrap_or(false);
        if root_expanded {
            let children = state
                .nodes
                .get(root)
                .map(|n| n.children.clone())
                .unwrap_or_default();
            draw_deep(ui, state, targets, &children, 1, &mut result);
        }
        return result;
    }

    for (i, root) in roots.iter().enumerate() {
        if result.is_some() {
            break;
        }
        state.ensure_loaded(root);

        // 섹션 헤더: 지정 N + 전체 경로
        ui.add_space(if i == 0 { 0.0 } else { 8.0 });
        ui.label(crate::theme::semibold_text(format!("지정 {}", i + 1), 14.0));
        ui.label(egui::RichText::new(root.display().to_string()).small().weak());
        ui.separator();

        let root_name = fs_ops::explorer_label(root);

        // 루트 행
        if let Some(rc) = draw_row(ui, root, &root_name, state, targets, 0) {
            result = Some(rc);
        }
        // 루트가 펼쳐져 있으면 자식들을 재귀 그리기
        let root_expanded = state.nodes.get(root).map(|n| n.expanded).unwrap_or(false);
        if root_expanded && result.is_none() {
            let children = state
                .nodes
                .get(root)
                .map(|n| n.children.clone())
                .unwrap_or_default();
            draw_deep(ui, state, targets, &children, 1, &mut result);
        }
    }
    result
}

/// 3뎁스 이상 무한 재귀
fn draw_deep(
    ui: &mut egui::Ui,
    state: &mut TreeState,
    targets: &[PathBuf],
    entries: &[ChildEntry],
    depth: usize,
    result: &mut Option<TreeEvent>,
) {
    for e in entries {
        if result.is_some() {
            return;
        }
        if let Some(rc) = draw_row(ui, &e.path, &e.name, state, targets, depth) {
            *result = Some(rc);
        }
        if state.nodes.get(&e.path).map(|n| n.expanded).unwrap_or(false) {
            let children = state.nodes.get(&e.path).map(|n| n.children.clone()).unwrap_or_default();
            draw_deep(ui, state, targets, &children, depth + 1, result);
        }
    }
}

/// 폴더 한 행 그리기
/// - `▸/▾` 클릭: 하위 폴더 펼침/접기
/// - 폴더명 좌클릭: 복사지정 토글 (지정되면 ✔ + 초록 강조 배경)
/// - 우클릭: 컨텍스트 메뉴
/// 행은 좌측 정렬, depth가 깊을수록 오른쪽으로 들여쓰기
fn draw_row(
    ui: &mut egui::Ui,
    path: &Path,
    name: &str,
    state: &mut TreeState,
    targets: &[PathBuf],
    depth: usize,
) -> Option<TreeEvent> {
    state.ensure_loaded(path);
    let expanded = state.nodes.get(path).map(|n| n.expanded).unwrap_or(false);
    let arrow = if expanded { "▾" } else { "▸" };
    let is_target = targets.iter().any(|t| t == path);
    let mark = if is_target { "✔ " } else { "" };

    let indent = depth as f32 * 16.0;
    let mut result = None;
    let mut toggle_expand = false;
    ui.horizontal(|ui| {
        ui.add_space(indent);
        // 화살표 — 하위 폴더 펼침/접기
        let arrow_resp = ui.add(
            egui::Button::new(egui::RichText::new(arrow).color(crate::theme::MUTED)).frame(false),
        );
        let arrow_clicked = arrow_resp.clicked();
        arrow_resp.on_hover_text(if expanded { "접기" } else { "펼치기" });
        if arrow_clicked {
            toggle_expand = true;
        }
        // 폴더명 — 클릭 시 복사지정 토글
        let name_text = format!("📁 {}{}", mark, name);
        let name_text = if is_target {
            egui::RichText::new(name_text)
                .color(crate::theme::GREEN)
                .strong()
                .background_color(crate::theme::GREEN_BG)
        } else {
            egui::RichText::new(name_text)
        };
        let name_resp = ui.add(egui::Button::new(name_text).frame(false));
        let secondary = name_resp.secondary_clicked();
        let primary = name_resp.clicked();
        let click_pos = name_resp.interact_pointer_pos();
        name_resp.on_hover_text(format!(
            "{}\n클릭: 복사지정{} | 우클릭: 폴더 관리",
            path.display(),
            if is_target { " 해제" } else { "" },
        ));
        if secondary {
            if let Some(pos) = click_pos {
                result = Some(TreeEvent::RightClick {
                    path: path.to_path_buf(),
                    pos,
                });
            }
        } else if primary {
            result = Some(TreeEvent::Pick {
                path: path.to_path_buf(),
            });
        }
        // 복사지정된 폴더는 이름 끝에 ✕(취소) 버튼 — 클릭 시 해제
        if is_target {
            let cancel_resp = ui.small_button("✕");
            let cancel_clicked = cancel_resp.clicked();
            cancel_resp.on_hover_text("복사지정 취소");
            if cancel_clicked {
                result = Some(TreeEvent::Pick {
                    path: path.to_path_buf(),
                });
            }
        }
    });

    if toggle_expand {
        let node = state.nodes.get_mut(path).unwrap();
        node.expanded = !node.expanded;
        if node.expanded {
            node.loaded = false; // 펼칠 때마다 실시간 로딩
            state.ensure_loaded(path);
        }
    }
    result
}