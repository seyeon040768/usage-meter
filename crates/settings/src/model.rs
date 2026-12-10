//! UI-independent logic: the service list, the agy model choices and value formatting.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::Deserialize;
use usage_meter_core::model::ServiceId;

/// Every service in display order, with a visibility flag. Only visible services are saved;
/// hidden ones keep their place so re-showing them restores the order.
#[derive(Clone, Debug, PartialEq)]
pub struct ServiceList(Vec<(ServiceId, bool)>);

impl ServiceList {
    pub fn from_visible(visible: &[ServiceId]) -> Self {
        let mut items: Vec<(ServiceId, bool)> = Vec::new();
        for &id in visible {
            if !items.iter().any(|(other, _)| *other == id) {
                items.push((id, true));
            }
        }
        for id in ServiceId::ALL {
            if !items.iter().any(|(other, _)| *other == id) {
                items.push((id, false));
            }
        }
        Self(items)
    }

    pub fn items(&self) -> &[(ServiceId, bool)] {
        &self.0
    }

    pub fn visible(&self) -> Vec<ServiceId> {
        self.0
            .iter()
            .filter(|(_, shown)| *shown)
            .map(|(id, _)| *id)
            .collect()
    }

    /// True for the only visible service, which must not be hidden.
    pub fn is_last_visible(&self, id: ServiceId) -> bool {
        self.visible() == [id]
    }

    pub fn set_visible(&mut self, id: ServiceId, shown: bool) {
        if !shown && self.is_last_visible(id) {
            return;
        }
        if let Some(item) = self.0.iter_mut().find(|(other, _)| *other == id) {
            item.1 = shown;
        }
    }

    /// Swaps the service with its neighbour above (`up`) or below.
    pub fn move_service(&mut self, id: ServiceId, up: bool) {
        let Some(from) = self.0.iter().position(|(other, _)| *other == id) else {
            return;
        };
        let to = if up {
            from.checked_sub(1)
        } else {
            Some(from + 1)
        };
        if let Some(to) = to.filter(|&to| to < self.0.len()) {
            self.0.swap(from, to);
        }
    }
}

/// The model quotas the widget cached for agy.
#[derive(Clone, Debug, Deserialize)]
pub struct AgyQuotas {
    #[serde(default)]
    default_id: String,
    #[serde(default)]
    pro_id: String,
    models: BTreeMap<String, AgyQuota>,
}

#[derive(Clone, Debug, Deserialize)]
struct AgyQuota {
    remaining_pct: f32,
}

#[derive(Deserialize)]
struct AgyCache {
    quotas: AgyQuotas,
}

/// One entry of an agy model select.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelChoice {
    /// What is written to the config.
    pub value: String,
    pub label: String,
    /// Secondary text: the model's remaining quota.
    pub detail: Option<String>,
}

impl AgyQuotas {
    pub fn parse(json: &str) -> Option<Self> {
        let cache: AgyCache = serde_json::from_str(json).ok()?;
        (!cache.quotas.models.is_empty()).then_some(cache.quotas)
    }

    /// Reads the widget's cache; `None` if agy has not been fetched yet.
    pub fn load() -> Option<Self> {
        let path: PathBuf = dirs::config_dir()?
            .join("usage-meter")
            .join("agy-cache.json");
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }

    /// Choices for `agy.model`. `current` stays selectable even if the cache lacks it.
    pub fn model_choices(&self, current: &str) -> Vec<ModelChoice> {
        self.choices(vec![default_choice(&self.default_id)], current)
    }

    /// Choices for `agy.week_model`.
    pub fn week_model_choices(&self, current: &str) -> Vec<ModelChoice> {
        let none = ModelChoice {
            value: "none".into(),
            label: "표시 안 함".into(),
            detail: None,
        };
        self.choices(vec![default_choice(&self.pro_id), none], current)
    }

    fn choices(&self, mut choices: Vec<ModelChoice>, current: &str) -> Vec<ModelChoice> {
        choices.extend(self.models.iter().map(|(id, quota)| ModelChoice {
            value: id.clone(),
            label: id.clone(),
            detail: Some(format!("{:.0}% 남음", quota.remaining_pct)),
        }));
        if !choices.iter().any(|choice| choice.value == current) {
            choices.push(ModelChoice {
                value: current.to_owned(),
                label: current.to_owned(),
                detail: Some("목록에 없음".into()),
            });
        }
        choices
    }
}

fn default_choice(id: &str) -> ModelChoice {
    let label = if id.is_empty() {
        "기본값".to_owned()
    } else {
        format!("기본값 ({id})")
    };
    ModelChoice {
        value: String::new(),
        label,
        detail: None,
    }
}

/// Formats a decimal setting without float noise: `10`, `12.5`, `0.85`.
pub fn format_number(value: f32) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// `#RRGGBB` from channels in 0.0..=1.0.
pub fn hex_from_channels(r: f32, g: f32, b: f32) -> String {
    let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ServiceId::{Agy, Claude, Codex};

    #[test]
    fn hidden_services_are_listed_after_the_visible_ones() {
        let list = ServiceList::from_visible(&[Codex]);
        assert_eq!(list.items(), [(Codex, true), (Claude, false), (Agy, false)]);
        assert_eq!(list.visible(), [Codex]);
    }

    #[test]
    fn hiding_and_showing_keeps_the_order() {
        let mut list = ServiceList::from_visible(&[Agy, Codex, Claude]);
        list.set_visible(Codex, false);
        assert_eq!(list.visible(), [Agy, Claude]);
        list.set_visible(Codex, true);
        assert_eq!(list.visible(), [Agy, Codex, Claude]);
    }

    #[test]
    fn last_visible_service_cannot_be_hidden() {
        let mut list = ServiceList::from_visible(&[Claude]);
        assert!(list.is_last_visible(Claude));
        list.set_visible(Claude, false);
        assert_eq!(list.visible(), [Claude]);
    }

    #[test]
    fn moving_swaps_neighbours_and_stops_at_the_ends() {
        let mut list = ServiceList::from_visible(&ServiceId::ALL);
        list.move_service(Claude, true);
        list.move_service(Agy, false);
        assert_eq!(list.visible(), [Claude, Codex, Agy]);
        list.move_service(Agy, true);
        assert_eq!(list.visible(), [Claude, Agy, Codex]);
        list.move_service(Claude, false);
        assert_eq!(list.visible(), [Agy, Claude, Codex]);
    }

    const CACHE: &str = r#"{"fetched_at":1,"quotas":{"default_id":"opus","pro_id":"pro",
        "models":{"pro":{"remaining_pct":2.8,"resets_at":2},
                  "opus":{"remaining_pct":100.0,"resets_at":null}}}}"#;

    fn values(choices: &[ModelChoice]) -> Vec<&str> {
        choices.iter().map(|c| c.value.as_str()).collect()
    }

    #[test]
    fn model_choices_start_with_the_default_and_show_remaining_quota() {
        let quotas = AgyQuotas::parse(CACHE).unwrap();
        let choices = quotas.model_choices("");
        assert_eq!(values(&choices), ["", "opus", "pro"]);
        assert_eq!(choices[0].label, "기본값 (opus)");
        assert_eq!(choices[2].detail.as_deref(), Some("3% 남음"));
    }

    #[test]
    fn week_choices_offer_hiding_the_bar() {
        let quotas = AgyQuotas::parse(CACHE).unwrap();
        let choices = quotas.week_model_choices("none");
        assert_eq!(values(&choices), ["", "none", "opus", "pro"]);
        assert_eq!(choices[0].label, "기본값 (pro)");
        assert_eq!(choices[1].label, "표시 안 함");
    }

    #[test]
    fn configured_model_missing_from_the_cache_stays_selectable() {
        let quotas = AgyQuotas::parse(CACHE).unwrap();
        let choices = quotas.model_choices("gone");
        assert_eq!(values(&choices), ["", "opus", "pro", "gone"]);
    }

    #[test]
    fn unusable_cache_is_rejected() {
        assert!(AgyQuotas::parse("not json").is_none());
        assert!(AgyQuotas::parse(r#"{"quotas":{"models":{}}}"#).is_none());
    }

    #[test]
    fn numbers_and_colors_format_cleanly() {
        assert_eq!(format_number(10.0), "10");
        assert_eq!(format_number(12.5), "12.5");
        assert_eq!(format_number(0.85), "0.85");
        assert_eq!(
            hex_from_channels(217. / 255., 119. / 255., 87. / 255.),
            "#D97757"
        );
    }
}
