//! The settings window: a scrolling form over a working copy of the config, and a fixed
//! footer with the save state and commands.
//!
//! `working` is the single source of truth for what will be saved; `sync_controls` pushes it
//! into the retained control states after any wholesale replacement (load, revert, save).

use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, IndexPath, Sizable as _, Theme, WindowExt as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
    input::{Input, InputEvent, InputState, NumberInput},
    radio::RadioGroup,
    scroll::ScrollableElement as _,
    searchable_list::SearchableListItem,
    select::{Select, SelectEvent, SelectState},
    separator::Separator,
    switch::Switch,
    tab::{Tab, TabBar},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use usage_meter_core::config::{self, Config, ThemeMode, parse_hex_color};

use crate::analytics_view::AnalyticsView;
use crate::model::{AgyQuotas, ModelChoice, ServiceList, format_number, hex_from_channels};

const SAVED_NOTICE: Duration = Duration::from_secs(3);
const THEMES: [(ThemeMode, &str); 3] = [
    (ThemeMode::Auto, "자동"),
    (ThemeMode::Light, "라이트"),
    (ThemeMode::Dark, "다크"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum NumberField {
    Refresh,
    Warn,
    Scale,
    Offset,
}

impl NumberField {
    /// In declaration order, so `field as usize` indexes the controls.
    const ALL: [Self; 4] = [Self::Refresh, Self::Warn, Self::Scale, Self::Offset];

    fn text(self, config: &Config) -> String {
        match self {
            Self::Refresh => config.refresh_secs.to_string(),
            Self::Warn => format_number(config.warn_threshold),
            Self::Scale => format_number(config.appearance.scale),
            Self::Offset => config.placement.offset_x.to_string(),
        }
    }

    /// Writes `text` into `config`; `false` if it is not a number for this field.
    fn apply(self, text: &str, config: &mut Config) -> bool {
        let text = text.trim();
        match self {
            Self::Refresh => text.parse().map(|v| config.refresh_secs = v).is_ok(),
            Self::Offset => text.parse().map(|v| config.placement.offset_x = v).is_ok(),
            Self::Warn | Self::Scale => match text.parse::<f32>() {
                Ok(value) if value.is_finite() => {
                    // Stepping by 0.05 accumulates float noise; keep two decimals.
                    let value = (value * 100.).round() / 100.;
                    if self == Self::Warn {
                        config.warn_threshold = value;
                    } else {
                        config.appearance.scale = value;
                    }
                    true
                }
                _ => false,
            },
        }
    }

    fn state(self, window: &mut Window, cx: &mut Context<InputState>) -> InputState {
        let state = InputState::new(window, cx).validate(move |text, _| {
            let extra = match self {
                Self::Refresh => "",
                Self::Warn | Self::Scale => ".",
                Self::Offset => "-",
            };
            text.chars()
                .all(|c| c.is_ascii_digit() || extra.contains(c))
        });
        match self {
            Self::Refresh => state.min(30.).step(10.),
            Self::Warn => state.min(0.).max(100.).step(1.),
            Self::Scale => state.min(0.75).max(1.5).step(0.05),
            Self::Offset => state.step(1.),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColorField {
    Claude,
    Codex,
    Agy,
    Warn,
}

impl ColorField {
    const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Agy, Self::Warn];

    fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude 막대 색",
            Self::Codex => "Codex 막대 색",
            Self::Agy => "agy 막대 색",
            Self::Warn => "경고 색",
        }
    }

    fn get(self, config: &Config) -> &str {
        let a = &config.appearance;
        match self {
            Self::Claude => &a.claude_color,
            Self::Codex => &a.codex_color,
            Self::Agy => &a.agy_color,
            Self::Warn => &a.warn_color,
        }
    }

    fn set(self, config: &mut Config, value: String) {
        let a = &mut config.appearance;
        match self {
            Self::Claude => a.claude_color = value,
            Self::Codex => a.codex_color = value,
            Self::Agy => a.agy_color = value,
            Self::Warn => a.warn_color = value,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AgyField {
    Model,
    WeekModel,
}

impl AgyField {
    const ALL: [Self; 2] = [Self::Model, Self::WeekModel];

    fn get(self, config: &Config) -> &str {
        match self {
            Self::Model => &config.agy.model,
            Self::WeekModel => &config.agy.week_model,
        }
    }

    fn set(self, config: &mut Config, value: String) {
        match self {
            Self::Model => config.agy.model = value,
            Self::WeekModel => config.agy.week_model = value,
        }
    }

    fn choices(self, quotas: &AgyQuotas, current: &str) -> Vec<ModelChoice> {
        match self {
            Self::Model => quotas.model_choices(current),
            Self::WeekModel => quotas.week_model_choices(current),
        }
    }
}

#[derive(Clone)]
struct ModelItem(ModelChoice);

impl SearchableListItem for ModelItem {
    type Value = String;

    fn title(&self) -> SharedString {
        self.0.label.clone().into()
    }

    fn value(&self) -> &String {
        &self.0.value
    }

    fn render(&self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex()
            .w_full()
            .items_center()
            .justify_between()
            .gap_3()
            .child(div().min_w_0().truncate().child(self.0.label.clone()))
            .children(self.0.detail.clone().map(|detail| {
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(detail)
            }))
    }
}

type ModelSelect = SelectState<Vec<ModelItem>>;

struct NumberControl {
    field: NumberField,
    input: Entity<InputState>,
}

struct ColorControl {
    field: ColorField,
    input: Entity<InputState>,
    picker: Entity<ColorPickerState>,
}

struct AgyControl {
    field: AgyField,
    select: Entity<ModelSelect>,
    /// Used instead of the select when the model cache is unavailable.
    input: Entity<InputState>,
}

enum Notice {
    None,
    Saved,
    Failed(SharedString),
}

/// The tabs of the window. Their order matches the tab bar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Settings,
    Analytics,
}

impl Page {
    const ALL: [(Page, &'static str); 2] =
        [(Page::Settings, "설정"), (Page::Analytics, "사용량 분석")];
}

pub struct SettingsView {
    saved: Config,
    working: Config,
    services: ServiceList,
    quotas: Option<AgyQuotas>,
    numbers: Vec<NumberControl>,
    invalid_numbers: Vec<NumberField>,
    colors: Vec<ColorControl>,
    agy: Vec<AgyControl>,
    notice: Notice,
    notice_timer: Option<Task<()>>,
    page: Page,
    analytics: Entity<AnalyticsView>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = Vec::new();

        let numbers = NumberField::ALL
            .into_iter()
            .map(|field| {
                let input = cx.new(|cx| field.state(window, cx));
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this: &mut Self, input, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change | InputEvent::Blur) {
                            let text = input.read(cx).value();
                            this.edit_number(field, &text, cx);
                        }
                    },
                ));
                NumberControl { field, input }
            })
            .collect();

        let colors = ColorField::ALL
            .into_iter()
            .map(|field| {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("#RRGGBB"));
                let picker = cx.new(|cx| ColorPickerState::new(window, cx));
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this: &mut Self, input, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::Change) {
                            let text = input.read(cx).value().to_string();
                            this.edit_color_text(field, text, window, cx);
                        }
                    },
                ));
                subscriptions.push(cx.subscribe_in(
                    &picker,
                    window,
                    move |this: &mut Self, _, event: &ColorPickerEvent, window, cx| {
                        let ColorPickerEvent::Change(color) = event;
                        if let Some(color) = color {
                            this.pick_color(field, *color, window, cx);
                        }
                    },
                ));
                ColorControl {
                    field,
                    input,
                    picker,
                }
            })
            .collect();

        let agy = AgyField::ALL
            .into_iter()
            .map(|field| {
                let select =
                    cx.new(|cx| SelectState::new(Vec::<ModelItem>::new(), None, window, cx));
                let input = cx.new(|cx| InputState::new(window, cx));
                subscriptions.push(cx.subscribe_in(
                    &select,
                    window,
                    move |this: &mut Self, _, event: &SelectEvent<Vec<ModelItem>>, _, cx| {
                        let SelectEvent::Confirm(value) = event;
                        if let Some(value) = value {
                            field.set(&mut this.working, value.clone());
                            this.edited(cx);
                        }
                    },
                ));
                subscriptions.push(cx.subscribe_in(
                    &input,
                    window,
                    move |this: &mut Self, input, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Change) {
                            field.set(&mut this.working, input.read(cx).value().to_string());
                            this.edited(cx);
                        }
                    },
                ));
                AgyControl {
                    field,
                    select,
                    input,
                }
            })
            .collect();

        Theme::sync_system_appearance(Some(window), cx);
        subscriptions.push(window.observe_window_appearance(|window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        }));

        let view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| this.confirm_close(window, cx))
                .unwrap_or(true)
        });

        let config = config::load_or_create();
        let mut this = Self {
            services: ServiceList::from_visible(&config.services),
            saved: config.clone(),
            working: config,
            quotas: AgyQuotas::load(),
            numbers,
            invalid_numbers: Vec::new(),
            colors,
            agy,
            notice: Notice::None,
            notice_timer: None,
            page: Page::Settings,
            analytics: cx.new(|_| AnalyticsView::new()),
            _subscriptions: subscriptions,
        };
        this.sync_controls(window, cx);
        this
    }

    /// Shows `working` in every retained control.
    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Rebuilding would move hidden services to the end, so only do it when they differ.
        if self.services.visible() != self.working.services {
            self.services = ServiceList::from_visible(&self.working.services);
        }
        self.invalid_numbers.clear();
        for control in &self.numbers {
            let text = control.field.text(&self.working);
            control
                .input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        for control in &self.colors {
            let text = control.field.get(&self.working).to_owned();
            if let Some(color) = color_from_hex(&text) {
                control
                    .picker
                    .update(cx, |picker, cx| picker.set_value(color, window, cx));
            }
            control
                .input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        for control in &self.agy {
            let current = control.field.get(&self.working).to_owned();
            control
                .input
                .update(cx, |input, cx| input.set_value(current.clone(), window, cx));
            let Some(quotas) = &self.quotas else { continue };
            let items: Vec<ModelItem> = control
                .field
                .choices(quotas, &current)
                .into_iter()
                .map(ModelItem)
                .collect();
            let selected = items
                .iter()
                .position(|item| item.0.value == current)
                .map(|row| IndexPath::default().row(row));
            control.select.update(cx, |select, cx| {
                select.set_items(items, window, cx);
                select.set_selected_index(selected, window, cx);
            });
        }
        cx.notify();
    }

    fn is_dirty(&self) -> bool {
        self.working != self.saved || !self.invalid_numbers.is_empty()
    }

    fn is_valid(&self) -> bool {
        self.invalid_numbers.is_empty()
            && ColorField::ALL
                .iter()
                .all(|f| parse_hex_color(f.get(&self.working)).is_some())
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        self.notice = Notice::None;
        self.notice_timer = None;
        cx.notify();
    }

    fn edit_number(&mut self, field: NumberField, text: &str, cx: &mut Context<Self>) {
        let before = (self.working.clone(), self.invalid_numbers.contains(&field));
        self.invalid_numbers.retain(|f| *f != field);
        let valid = field.apply(text, &mut self.working);
        if !valid {
            self.invalid_numbers.push(field);
        }
        // Blur reports unchanged values too; only a real edit clears the notice.
        if before != (self.working.clone(), !valid) {
            self.edited(cx);
        }
    }

    fn edit_color_text(
        &mut self,
        field: ColorField,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(color) = color_from_hex(&text) {
            let picker = self.colors[field as usize].picker.clone();
            picker.update(cx, |picker, cx| picker.set_value(color, window, cx));
        }
        field.set(&mut self.working, text);
        self.edited(cx);
    }

    fn pick_color(
        &mut self,
        field: ColorField,
        color: Hsla,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rgb = color.to_rgb();
        let text = hex_from_channels(rgb.r, rgb.g, rgb.b);
        let input = self.colors[field as usize].input.clone();
        input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        field.set(&mut self.working, text);
        self.edited(cx);
    }

    fn set_services(&mut self, change: impl FnOnce(&mut ServiceList), cx: &mut Context<Self>) {
        change(&mut self.services);
        self.working.services = self.services.visible();
        self.edited(cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = config::save(&self.working) {
            self.notice = Notice::Failed(format!("저장하지 못했습니다: {error}").into());
            cx.notify();
            return;
        }
        // `save` writes the sanitized config; show the same clamped values.
        self.working = self.working.clone().sanitized();
        self.saved = self.working.clone();
        self.sync_controls(window, cx);
        self.notice = Notice::Saved;
        self.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVED_NOTICE).await;
            // The window may be gone by now; then there is nothing to update.
            let _ = this.update(cx, |this, cx| {
                this.notice = Notice::None;
                cx.notify();
            });
        }));
    }

    /// Switching to the analytics tab starts its one scan, if it has not run yet.
    fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        if page == Page::Analytics {
            self.analytics
                .update(cx, |view, cx| view.ensure_scanned(cx));
        }
        cx.notify();
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.saved = config::load_or_create();
        self.working = self.saved.clone();
        self.quotas = AgyQuotas::load();
        self.sync_controls(window, cx);
        self.edited(cx);
    }

    fn restore_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.working = Config::default();
        self.sync_controls(window, cx);
        self.edited(cx);
    }

    /// `true` if the window may close now; otherwise asks before discarding changes.
    fn confirm_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.is_dirty() {
            return true;
        }
        if !window.has_active_dialog(cx) {
            window.open_alert_dialog(cx, |alert, _, _| {
                alert
                    .confirm()
                    .title("저장하지 않은 변경 사항을 버릴까요?")
                    .description("버린 변경 사항은 되살릴 수 없습니다.")
                    .ok_text("버리고 닫기")
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text("계속 편집")
                    .on_ok(|_, window, _| {
                        window.remove_window();
                        true
                    })
            });
        }
        false
    }

    fn number_input(&self, field: NumberField, label: &'static str) -> NumberInput {
        NumberInput::new(&self.numbers[field as usize].input).accessibility_label(label)
    }

    fn number_error(&self, field: NumberField) -> Option<&'static str> {
        self.invalid_numbers
            .contains(&field)
            .then_some("숫자를 입력하세요.")
    }

    fn general_section(&self, cx: &mut Context<Self>) -> Div {
        section("일반")
            .child(
                row("사용량 갱신 간격", cx)
                    .hint("30초 이상")
                    .error(self.number_error(NumberField::Refresh))
                    .control(
                        self.number_input(NumberField::Refresh, "사용량 갱신 간격(초)")
                            .suffix(unit("초", cx)),
                    ),
            )
            .child(
                row("경고 기준", cx)
                    .hint("남은 양이 이보다 적으면 경고 색")
                    .error(self.number_error(NumberField::Warn))
                    .control(
                        self.number_input(NumberField::Warn, "경고 기준(%)")
                            .suffix(unit("%", cx)),
                    ),
            )
            .child(
                row("Windows 시작 시 실행", cx)
                    .hint("위젯이 실행 중일 때 반영")
                    .control(trailing(
                        Switch::new("autostart")
                            .accessibility_label("Windows 시작 시 실행")
                            .checked(self.working.autostart)
                            .on_change(cx.listener(|this, on, _, cx| {
                                this.working.autostart = *on;
                                this.edited(cx);
                            })),
                    )),
            )
    }

    fn services_section(&self, cx: &mut Context<Self>) -> Div {
        let count = self.services.items().len();
        let mut section = section("서비스").child(caption(
            "위에 있는 서비스가 위젯의 왼쪽에 표시됩니다. 하나 이상 켜 두어야 합니다.",
            cx,
        ));
        for (index, &(id, shown)) in self.services.items().iter().enumerate() {
            let name = id.label();
            let arrow = |up: bool, cx: &mut Context<Self>| {
                let (prefix, icon, tooltip) = if up {
                    ("up", IconName::ChevronUp, "위로 이동")
                } else {
                    ("down", IconName::ChevronDown, "아래로 이동")
                };
                Button::new((prefix, id as usize))
                    .ghost()
                    .small()
                    .icon(icon)
                    .accessibility_label(format!("{name} {tooltip}"))
                    .tooltip(tooltip)
                    .disabled(if up { index == 0 } else { index + 1 == count })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_services(|list| list.move_service(id, up), cx);
                    }))
            };
            let up = arrow(true, cx);
            let down = arrow(false, cx);
            let switch = Switch::new(("show", id as usize))
                .accessibility_label(format!("{name} 표시"))
                .checked(shown)
                .disabled(self.services.is_last_visible(id))
                .on_change(cx.listener(move |this, on, _, cx| {
                    let on = *on;
                    this.set_services(|list| list.set_visible(id, on), cx);
                }));
            section = section.child(
                row(name, cx).control(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_1()
                        .child(up)
                        .child(down)
                        .child(div().pl_3().child(switch)),
                ),
            );
        }
        section
    }

    fn appearance_section(&self, cx: &mut Context<Self>) -> Div {
        let selected = THEMES
            .iter()
            .position(|(mode, _)| *mode == self.working.appearance.theme);
        let mut section = section("모양").child(
            row("테마", cx)
                .hint("자동은 작업 표시줄 색을 따름")
                .control(trailing(
                    RadioGroup::horizontal("theme")
                        .children(THEMES.map(|(_, label)| label))
                        .selected_index(selected)
                        .on_change(cx.listener(|this, index: &usize, _, cx| {
                            if let Some((mode, _)) = THEMES.get(*index) {
                                this.working.appearance.theme = *mode;
                                this.edited(cx);
                            }
                        })),
                )),
        );
        for control in &self.colors {
            let label = control.field.label();
            let invalid = parse_hex_color(control.field.get(&self.working)).is_none();
            section = section.child(
                row(label, cx)
                    .error(invalid.then_some("#RRGGBB 형식으로 입력하세요."))
                    .control(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(ColorPicker::new(&control.picker).accessibility_label(label))
                            .child(div().flex_1().min_w_0().child(Input::new(&control.input))),
                    ),
            );
        }
        section
            .child(
                row("크기 배율", cx)
                    .hint("0.75 ~ 1.5")
                    .error(self.number_error(NumberField::Scale))
                    .control(self.number_input(NumberField::Scale, "크기 배율")),
            )
            .child(
                row("5h · 1w 라벨 표시", cx).control(trailing(
                    Switch::new("window-labels")
                        .accessibility_label("5h · 1w 라벨 표시")
                        .checked(self.working.appearance.show_window_labels)
                        .on_change(cx.listener(|this, on, _, cx| {
                            this.working.appearance.show_window_labels = *on;
                            this.edited(cx);
                        })),
                )),
            )
    }

    fn placement_section(&self, cx: &mut Context<Self>) -> Div {
        section("위치")
            .child(
                row("가로 위치 보정", cx)
                    .hint("알림 영역과의 간격. 음수 가능")
                    .error(self.number_error(NumberField::Offset))
                    .control(
                        self.number_input(NumberField::Offset, "가로 위치 보정(px)")
                            .suffix(unit("px", cx)),
                    ),
            )
            .child(
                row("전체 화면에서 숨기기", cx).control(trailing(
                    Switch::new("hide-on-fullscreen")
                        .accessibility_label("전체 화면에서 숨기기")
                        .checked(self.working.placement.hide_on_fullscreen)
                        .on_change(cx.listener(|this, on, _, cx| {
                            this.working.placement.hide_on_fullscreen = *on;
                            this.edited(cx);
                        })),
                )),
            )
    }

    fn agy_section(&self, cx: &mut Context<Self>) -> Div {
        let mut section = section("agy").when(self.quotas.is_none(), |this| {
            this.child(caption("agy를 한 번 실행하면 모델 목록이 표시됩니다.", cx))
        });
        for control in &self.agy {
            let (label, hint) = match control.field {
                AgyField::Model => ("5h 막대 모델", "비우면 기본 에이전트 모델"),
                AgyField::WeekModel => ("1w 막대 모델", "비우면 pro, none이면 숨김"),
            };
            let row = row(label, cx);
            section = section.child(if self.quotas.is_some() {
                row.control(
                    Select::new(&control.select)
                        .menu_width(rems(20.))
                        .accessibility_label(label),
                )
            } else {
                row.hint(hint).control(Input::new(&control.input))
            });
        }
        section
    }

    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let dirty = self.is_dirty();
        let (status, color): (SharedString, Hsla) = match &self.notice {
            Notice::Failed(message) => (message.clone(), cx.theme().danger),
            _ if !self.is_valid() => ("입력값을 확인하세요".into(), cx.theme().danger),
            _ if dirty => ("저장하지 않은 변경 사항".into(), cx.theme().foreground),
            Notice::Saved => ("저장됨".into(), cx.theme().muted_foreground),
            Notice::None => ("".into(), cx.theme().muted_foreground),
        };
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("defaults")
                    .ghost()
                    .label("기본값")
                    .on_click(cx.listener(|this, _, window, cx| this.restore_defaults(window, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(color)
                    .child(status),
            )
            .child(
                Button::new("revert")
                    .label("되돌리기")
                    .disabled(!dirty)
                    .on_click(cx.listener(|this, _, window, cx| this.revert(window, cx))),
            )
            .child(Button::new("close").label("닫기").on_click(cx.listener(
                |this, _, window, cx| {
                    if this.confirm_close(window, cx) {
                        window.remove_window();
                    }
                },
            )))
            .child(
                Button::new("save")
                    .primary()
                    .label("저장")
                    .disabled(!dirty || !self.is_valid())
                    .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
            )
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let selected = Page::ALL
            .iter()
            .position(|(page, _)| *page == self.page)
            .unwrap_or(0);
        let tabs = TabBar::new("pages")
            .underline()
            .selected_index(selected)
            .on_click(move |index: &usize, _, cx| {
                let page = Page::ALL[*index].0;
                view.update(cx, |this, cx| this.set_page(page, cx));
            })
            .children(Page::ALL.map(|(_, label)| Tab::new().label(label)));
        let page = match self.page {
            Page::Settings => self.settings_page(cx).into_any_element(),
            Page::Analytics => self.analytics.clone().into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(div().px_4().pt_2().flex_shrink_0().child(tabs))
            .child(page)
    }
}

impl SettingsView {
    fn settings_page(&self, cx: &mut Context<Self>) -> Div {
        let form = div()
            .flex()
            .flex_col()
            .gap_6()
            .p_4()
            .child(self.general_section(cx))
            .child(Separator::horizontal())
            .child(self.services_section(cx))
            .child(Separator::horizontal())
            .child(self.appearance_section(cx))
            .child(Separator::horizontal())
            .child(self.placement_section(cx))
            .child(Separator::horizontal())
            .child(self.agy_section(cx));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(div().size_full().overflow_y_scrollbar().child(form)),
            )
            .child(self.footer(cx))
    }
}

fn color_from_hex(text: &str) -> Option<Hsla> {
    parse_hex_color(text).map(|value| rgb(value).into())
}

fn section(title: &'static str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
}

fn caption(text: &'static str, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

fn unit(text: &'static str, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

/// Aligns a compact control to the trailing edge of the control lane.
fn trailing(control: impl IntoElement) -> Div {
    div().flex().justify_end().child(control)
}

/// A settings row: label, hint and error on the left; the control in a fixed trailing lane.
struct Row {
    label: &'static str,
    hint: Option<&'static str>,
    error: Option<&'static str>,
    muted: Hsla,
    danger: Hsla,
}

fn row(label: &'static str, cx: &App) -> Row {
    Row {
        label,
        hint: None,
        error: None,
        muted: cx.theme().muted_foreground,
        danger: cx.theme().danger,
    }
}

impl Row {
    fn hint(mut self, hint: &'static str) -> Self {
        self.hint = Some(hint);
        self
    }

    fn error(mut self, error: Option<&'static str>) -> Self {
        self.error = error;
        self
    }

    fn control(self, control: impl IntoElement) -> Div {
        div()
            .flex()
            .items_center()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_sm().child(self.label))
                    .children(
                        self.hint
                            .map(|hint| div().text_xs().text_color(self.muted).child(hint)),
                    )
                    .children(
                        self.error
                            .map(|error| div().text_xs().text_color(self.danger).child(error)),
                    ),
            )
            .child(div().w_64().flex_shrink_0().child(control))
    }
}
