//! STUB — replaced by the `providers` agent. See claudedocs/data-sources.md.
use crate::config::Config;
use crate::model::{ServiceId, UsageSnapshot};
use super::Provider;

#[derive(Default)]
pub struct ClaudeProvider;

impl Provider for ClaudeProvider {
    fn id(&self) -> ServiceId {
        ServiceId::Claude
    }
    fn fetch(&self, _config: &Config) -> UsageSnapshot {
        UsageSnapshot::error(self.id(), "not implemented")
    }
}
