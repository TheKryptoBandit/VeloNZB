use chrono::{Datelike, Local, Timelike};
use std::collections::HashSet;
use velonzb_core::config::{ScheduleAction, ScheduleRuleConfig};

pub struct ScheduleTracker {
    last_minute_key: String,
    fired_ids: HashSet<String>,
}

impl Default for ScheduleTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ScheduleTracker {
    pub fn new() -> Self {
        Self {
            last_minute_key: String::new(),
            fired_ids: HashSet::new(),
        }
    }

    /// Returns rules due at the current local weekday + HH:MM (firing at most once per minute).
    pub fn due_rules(&mut self, rules: &[ScheduleRuleConfig]) -> Vec<(String, String, ScheduleAction, String)> {
        let now = Local::now();
        let weekday = now.weekday().num_days_from_monday() as u8; // 0=Mon..6=Sun
        let hhmm = format!("{:02}:{:02}", now.hour(), now.minute());
        let minute_key = format!("{}-{}-{hhmm}", now.ordinal(), now.year());

        if minute_key != self.last_minute_key {
            self.last_minute_key = minute_key;
            self.fired_ids.clear();
        }

        let mut triggered = Vec::new();
        for rule in rules {
            if !rule.enabled {
                continue;
            }
            if !rule.days.contains(&weekday) {
                continue;
            }
            if rule.time_hhmm.trim() == hhmm && self.fired_ids.insert(rule.id.clone()) {
                triggered.push((
                    rule.id.clone(),
                    rule.name.clone(),
                    rule.action,
                    rule.value.clone(),
                ));
            }
        }
        triggered
    }
}
