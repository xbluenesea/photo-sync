//! Pretendard 폰트 + Apple 스타일 라이트 테마
//! (색/타이포 참고: DESIGN-apple.md — Action Blue 단일 강조색, 잉크 텍스트, 여백 강조)

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontFamily, FontId, Stroke, Style, TextStyle,
    style::WidgetVisuals,
};

// ── Apple 디자인 팔레트 ────────────────────────────────────────────
/// Action Blue — 유일한 강조(인터랙티브) 색
pub const PRIMARY: Color32 = Color32::from_rgb(0x00, 0x66, 0xCC);
/// 잉크 — 기본 텍스트
pub const INK: Color32 = Color32::from_rgb(0x1D, 0x1D, 0x1F);
/// 보조(뮤트) 텍스트
pub const MUTED: Color32 = Color32::from_rgb(0x6E, 0x6E, 0x73);
/// 캔버스 — 순수 흰색 (중앙 작업 영역)
pub const CANVAS: Color32 = Color32::WHITE;
/// 퍼치먼트 — 옆 패널 배경
pub const PARCHMENT: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF7);
/// 헤얼라인 — 구분선
pub const HAIRLINE: Color32 = Color32::from_rgb(0xD9, 0xD9, 0xDE);
/// 보조 버튼 채움 (secondary system fill)
pub const FILL_GRAY: Color32 = Color32::from_rgb(0xE8, 0xE8, 0xED);
pub const FILL_GRAY_HOVER: Color32 = Color32::from_rgb(0xDD, 0xDD, 0xE2);
pub const FILL_GRAY_ACTIVE: Color32 = Color32::from_rgb(0xD0, 0xD0, 0xD6);
/// 상태 색 (화이트 배경 위에서 읽히는 어두운 톤)
pub const GREEN: Color32 = Color32::from_rgb(0x24, 0x8A, 0x3D);
/// 복사지정(초록) 행 강조 배경 — 초록 12% 틴트 (미리 계산한 premultiplied RGBA)
pub const GREEN_BG: Color32 = Color32::from_rgba_unmultiplied_const(0x24, 0x8A, 0x3D, 30);
pub const ORANGE: Color32 = Color32::from_rgb(0xB2, 0x50, 0x00);
pub const RED: Color32 = Color32::from_rgb(0xD7, 0x00, 0x15);

/// 세미볼드 폰트 패밀리에 접근할 때 쓰는 이름
const SEMIBOLD_FAMILY: &str = "PretendardSemiBold";

/// 앱 시작 시 1회 호출: 폰트 설치 + 스타일 적용
pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::Theme::Light);
    ctx.all_styles_mut(|s| *s = style());
}

fn install_fonts(ctx: &egui::Context) {
    let regular = FontData::from_static(include_bytes!("../assets/Pretendard-Regular.otf"));
    let semibold = FontData::from_static(include_bytes!("../assets/Pretendard-SemiBold.otf"));
    ctx.add_font(egui::FontInsert::new(
        "Pretendard",
        regular,
        vec![
            egui::InsertFontFamily {
                family: FontFamily::Proportional,
                priority: egui::FontPriority::Highest,
            },
            egui::InsertFontFamily {
                family: FontFamily::Monospace,
                priority: egui::FontPriority::Highest,
            },
        ],
    ));
    ctx.add_font(egui::FontInsert::new(
        "Pretendard SemiBold",
        semibold,
        vec![egui::InsertFontFamily {
            family: FontFamily::Name(SEMIBOLD_FAMILY.into()),
            priority: egui::FontPriority::Highest,
        }],
    ));
}

/// 세미볼드 리치 텍스트 (제목·강조에 사용)
pub fn semibold_text(text: impl Into<String>, size: f32) -> egui::RichText {
    egui::RichText::new(text)
        .font(FontId::new(size, FontFamily::Name(SEMIBOLD_FAMILY.into())))
        .color(INK)
}

/// 기본(필) 버튼 — Action Blue 채움, 흰 세미볼드 글자
pub fn primary_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(semibold_text(text, 14.0).color(Color32::WHITE)).fill(PRIMARY)
}

/// 파괴적 동작 버튼 — 빨강 채움, 흰 세미볼드 글자
pub fn destructive_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(semibold_text(text, 14.0).color(Color32::WHITE)).fill(RED)
}

/// 보조 버튼 — 옅은 회색 채움 + 잉크 세미볼드 글자 (기본 동작 대비 구분)
pub fn secondary_button(text: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(semibold_text(text, 14.0)).fill(FILL_GRAY)
}

fn wv(bg: Color32, weak_bg: Color32, fg: Color32, radius: u8) -> WidgetVisuals {
    WidgetVisuals {
        bg_fill: bg,
        weak_bg_fill: weak_bg,
        bg_stroke: Stroke::NONE,
        fg_stroke: Stroke::new(1.0, fg),
        corner_radius: CornerRadius::same(radius),
        expansion: 0.0,
    }
}

fn style() -> Style {
    let mut style = Style::default();
    style.visuals = egui::Visuals::light();

    // 간격 — Apple은 여백으로 계단을 만든다
    style.spacing.item_spacing = egui::vec2(10.0, 7.0);
    style.spacing.button_padding = egui::vec2(14.0, 6.0);
    style.spacing.window_margin = egui::Margin::same(16);
    style.spacing.menu_margin = egui::Margin::symmetric(10, 8);
    style.spacing.indent = 18.0;

    // 타이포 — Pretendard 기준 크기 재조정
    let mut texts = std::mem::take(&mut style.text_styles);
    texts.insert(TextStyle::Body, FontId::proportional(14.0));
    texts.insert(TextStyle::Button, FontId::proportional(14.0));
    texts.insert(TextStyle::Small, FontId::proportional(12.0));
    texts.insert(TextStyle::Heading, FontId::proportional(18.0));
    texts.insert(
        TextStyle::Monospace,
        FontId::new(12.5, FontFamily::Monospace),
    );
    style.text_styles = texts;

    let v = &mut style.visuals;
    v.dark_mode = false;
    // 텍스트/구분선
    v.widgets.noninteractive = wv(PARCHMENT, PARCHMENT, INK, 6);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, HAIRLINE); // 구분선·트리 들여쓰기 선
    // 일반 버튼: 옅은 회색 필, 테두리 없음
    v.widgets.inactive = wv(FILL_GRAY, FILL_GRAY, INK, 8);
    v.widgets.hovered = wv(FILL_GRAY_HOVER, FILL_GRAY_HOVER, INK, 8);
    v.widgets.active = wv(FILL_GRAY_ACTIVE, FILL_GRAY_ACTIVE, INK, 8);
    // 열려 있는 메뉴 버튼은 강조색
    v.widgets.open = wv(
        PRIMARY,
        PRIMARY,
        Color32::WHITE,
        8,
    );
    // 선택 하이라이트 —/action blue 18%
    v.selection.bg_fill = Color32::from_rgba_unmultiplied(0x00, 0x66, 0xCC, 46);
    v.selection.stroke = Stroke::new(1.0, INK);
    // 보조 텍스트
    v.weak_text_color = Some(MUTED);
    v.hyperlink_color = PRIMARY;
    v.faint_bg_color = Color32::from_rgb(0xF0, 0xF0, 0xF2);
    v.extreme_bg_color = CANVAS; // 텍스트 입력 배경
    v.warn_fg_color = ORANGE;
    v.error_fg_color = RED;
    // 패널(툴바·좌우)은 퍼치먼트, 다이얼로그는 흰색 + 둥근 모서리 + 부드러운 그림자
    v.panel_fill = PARCHMENT;
    v.window_fill = CANVAS;
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_stroke = Stroke::new(1.0, HAIRLINE);
    v.window_shadow = egui::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(46),
    };
    v.popup_shadow = egui::Shadow {
        offset: [0, 8],
        blur: 22,
        spread: 0,
        color: Color32::from_black_alpha(40),
    };

    style
}

/// 중앙 작업 영역 — 패널들을 다 그린 *후*에 호출.
/// 남은 전체 중앙 공간을 흰 캔버스로 채운다.
pub fn canvas(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(CANVAS)
                .inner_margin(egui::Margin::same(14)),
        )
        .show(ui, add_contents);
}
