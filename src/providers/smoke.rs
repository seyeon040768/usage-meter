//! Manual check against the real services: `cargo test -- --ignored --nocapture live_smoke`.
//! Prints only service, status and remaining percentages.

use crate::config::Config;

#[test]
#[ignore = "uses real credentials and the network"]
fn live_smoke() {
    for provider in super::all() {
        let s = provider.fetch(&Config::default());
        let pct = |w: &Option<crate::model::UsageWindow>| {
            w.as_ref()
                .map_or("-".into(), |w| format!("{:.1}%", w.remaining_pct))
        };
        println!(
            "{}: {:?} 5h={} 1w={}",
            s.service,
            s.status,
            pct(&s.five_hour),
            pct(&s.week)
        );
    }
}
