//! UI-independent logic: the service list, the agy group choices and value formatting.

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

/// One entry of an agy select.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelChoice {
    /// What is written to the config.
    pub value: String,
    pub label: String,
    /// Secondary text; unused for the agy groups.
    pub detail: Option<String>,
}

/// Choices for `agy.group`: the two quota groups `agy usage` reports.
pub fn agy_group_choices() -> Vec<ModelChoice> {
    vec![
        ModelChoice {
            value: "gemini".into(),
            label: "Gemini 모델 (기본)".into(),
            detail: None,
        },
        ModelChoice {
            value: "claude-gpt".into(),
            label: "Claude · GPT 모델".into(),
            detail: None,
        },
    ]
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

    #[test]
    fn agy_group_choices_are_the_two_reported_groups() {
        let choices = agy_group_choices();
        let values: Vec<&str> = choices.iter().map(|c| c.value.as_str()).collect();
        assert_eq!(values, ["gemini", "claude-gpt"]);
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
