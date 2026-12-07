use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMode {
    All,
    Any,
}

impl Default for MatchMode {
    fn default() -> Self {
        Self::All
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleCondition {
    NameRegex { pattern: String },
    SubjectRegex { pattern: String },
    PosterRegex { pattern: String },
    GroupRegex { pattern: String },
    CategoryEquals { category: String },
    SizeMinMb { mb: u64 },
    SizeMaxMb { mb: u64 },
    AgeMinDays { days: f32 },
    AgeMaxDays { days: f32 },
    HasExtension { extension: String },
    HasPar2 { value: bool },
    IsPassworded { value: bool },
    SourceEquals { source: String },
    FileCountMin { count: usize },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RuleAction {
    SetCategory { category: String },
    AddTag { tag: String },
    SetPriority { priority: i32 },
    Pause,
    Reject { reason: String },
    SetScript { script: String },
    SetPostProc { pp_option: i32 },
    SetDirectUnpack { enabled: bool },
    SetOutputDir { dir: String },
    SetPassword { password: String },
    SetBandwidthCapKbps { kbps: u64 },
    RenameRegex { pattern: String, replacement: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RuleConfig {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub order: i32,
    pub match_mode: MatchMode,
    pub stop_on_match: bool,
    pub conditions: Vec<RuleCondition>,
    pub actions: Vec<RuleAction>,
    pub hit_count: u64,
}

impl Default for RuleConfig {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: "New Rule".to_string(),
            enabled: true,
            order: 0,
            match_mode: MatchMode::All,
            stop_on_match: false,
            conditions: Vec::new(),
            actions: Vec::new(),
            hit_count: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleEvalContext {
    pub name: String,
    pub subjects: Vec<String>,
    pub poster: String,
    pub groups: Vec<String>,
    pub category: String,
    pub size_bytes: u64,
    pub age_days: f32,
    pub extensions: Vec<String>,
    pub has_par2: bool,
    pub is_passworded: bool,
    pub source: String,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RuleOutcome {
    pub matched_rule_ids: Vec<String>,
    pub matched_rule_names: Vec<String>,
    pub rejected: Option<(String, String)>,
    pub new_name: Option<String>,
    pub category: Option<String>,
    pub tags: Vec<String>,
    pub priority: Option<i32>,
    pub paused: bool,
    pub script: Option<String>,
    pub pp_option: Option<i32>,
    pub direct_unpack: Option<bool>,
    pub output_dir: Option<String>,
    pub password: Option<String>,
    pub bandwidth_cap_kbps: Option<u64>,
    pub traces: Vec<RuleTrace>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleTrace {
    pub rule_id: String,
    pub rule_name: String,
    pub enabled: bool,
    pub matched: bool,
    pub condition_results: Vec<bool>,
    pub error: Option<String>,
}

/// Evaluates an ordered list of rules against a candidate NZB context (used both live and for dry-run testing).
pub fn evaluate_rules(rules: &[RuleConfig], ctx: &RuleEvalContext, include_disabled_in_trace: bool) -> RuleOutcome {
    let mut sorted: Vec<&RuleConfig> = rules.iter().collect();
    sorted.sort_by_key(|r| r.order);

    let mut outcome = RuleOutcome::default();
    let mut working_name = ctx.name.clone();
    let mut working_cat = ctx.category.clone();

    for rule in sorted {
        if !rule.enabled {
            if include_disabled_in_trace {
                outcome.traces.push(RuleTrace {
                    rule_id: rule.id.clone(),
                    rule_name: rule.name.clone(),
                    enabled: false,
                    matched: false,
                    condition_results: vec![false; rule.conditions.len()],
                    error: None,
                });
            }
            continue;
        }
        if rule.conditions.is_empty() {
            continue;
        }

        let mut cond_results = Vec::with_capacity(rule.conditions.len());
        let mut first_err: Option<String> = None;

        for cond in &rule.conditions {
            match eval_condition(cond, ctx, &working_name, &working_cat) {
                Ok(v) => cond_results.push(v),
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                    cond_results.push(false);
                }
            }
        }

        let matched = match rule.match_mode {
            MatchMode::All => cond_results.iter().all(|&b| b),
            MatchMode::Any => cond_results.iter().any(|&b| b),
        };

        outcome.traces.push(RuleTrace {
            rule_id: rule.id.clone(),
            rule_name: rule.name.clone(),
            enabled: true,
            matched,
            condition_results: cond_results,
            error: first_err,
        });

        if !matched {
            continue;
        }

        outcome.matched_rule_ids.push(rule.id.clone());
        outcome.matched_rule_names.push(rule.name.clone());

        for action in &rule.actions {
            match action {
                RuleAction::SetCategory { category } => {
                    working_cat = category.clone();
                    outcome.category = Some(category.clone());
                }
                RuleAction::AddTag { tag } => {
                    if !outcome.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
                        outcome.tags.push(tag.clone());
                    }
                }
                RuleAction::SetPriority { priority } => {
                    outcome.priority = Some(*priority);
                }
                RuleAction::Pause => {
                    outcome.paused = true;
                }
                RuleAction::Reject { reason } => {
                    outcome.rejected = Some((rule.name.clone(), reason.clone()));
                }
                RuleAction::SetScript { script } => {
                    outcome.script = Some(script.clone());
                }
                RuleAction::SetPostProc { pp_option } => {
                    outcome.pp_option = Some(*pp_option);
                }
                RuleAction::SetDirectUnpack { enabled } => {
                    outcome.direct_unpack = Some(*enabled);
                }
                RuleAction::SetOutputDir { dir } => {
                    outcome.output_dir = Some(dir.clone());
                }
                RuleAction::SetPassword { password } => {
                    outcome.password = Some(password.clone());
                }
                RuleAction::SetBandwidthCapKbps { kbps } => {
                    outcome.bandwidth_cap_kbps = Some(*kbps);
                }
                RuleAction::RenameRegex {
                    pattern,
                    replacement,
                } => {
                    if let Ok(re) = Regex::new(pattern) {
                        working_name = re.replace_all(&working_name, replacement.as_str()).into_owned();
                        outcome.new_name = Some(working_name.clone());
                    }
                }
            }
        }

        if outcome.rejected.is_some() || rule.stop_on_match {
            break;
        }
    }

    outcome
}

fn eval_condition(
    cond: &RuleCondition,
    ctx: &RuleEvalContext,
    working_name: &str,
    working_cat: &str,
) -> std::result::Result<bool, String> {
    let size_mb = ctx.size_bytes as f64 / (1024.0 * 1024.0);
    Ok(match cond {
        RuleCondition::NameRegex { pattern } => {
            let re = Regex::new(pattern).map_err(|e| format!("invalid regex '{pattern}': {e}"))?;
            re.is_match(working_name)
        }
        RuleCondition::SubjectRegex { pattern } => {
            let re = Regex::new(pattern).map_err(|e| format!("invalid regex '{pattern}': {e}"))?;
            ctx.subjects.iter().any(|s| re.is_match(s))
        }
        RuleCondition::PosterRegex { pattern } => {
            let re = Regex::new(pattern).map_err(|e| format!("invalid regex '{pattern}': {e}"))?;
            re.is_match(&ctx.poster)
        }
        RuleCondition::GroupRegex { pattern } => {
            let re = Regex::new(pattern).map_err(|e| format!("invalid regex '{pattern}': {e}"))?;
            ctx.groups.iter().any(|g| re.is_match(g))
        }
        RuleCondition::CategoryEquals { category } => working_cat.eq_ignore_ascii_case(category),
        RuleCondition::SizeMinMb { mb } => size_mb >= *mb as f64,
        RuleCondition::SizeMaxMb { mb } => size_mb <= *mb as f64,
        RuleCondition::AgeMinDays { days } => ctx.age_days >= *days,
        RuleCondition::AgeMaxDays { days } => ctx.age_days <= *days,
        RuleCondition::HasExtension { extension } => {
            let needle = extension.trim_start_matches('.').to_lowercase();
            ctx.extensions.iter().any(|e| e.eq_ignore_ascii_case(&needle))
        }
        RuleCondition::HasPar2 { value } => ctx.has_par2 == *value,
        RuleCondition::IsPassworded { value } => ctx.is_passworded == *value,
        RuleCondition::SourceEquals { source } => ctx.source.eq_ignore_ascii_case(source),
        RuleCondition::FileCountMin { count } => ctx.file_count >= *count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_and_chains_rules_with_rename_and_reject() {
        let rules = vec![
            RuleConfig {
                id: "r1".into(),
                name: "Tag 4K".into(),
                enabled: true,
                order: 0,
                match_mode: MatchMode::All,
                stop_on_match: false,
                conditions: vec![
                    RuleCondition::NameRegex {
                        pattern: "(?i)2160p".into(),
                    },
                    RuleCondition::SizeMinMb { mb: 1000 },
                ],
                actions: vec![
                    RuleAction::SetCategory {
                        category: "movies".into(),
                    },
                    RuleAction::AddTag { tag: "4k".into() },
                    RuleAction::SetPriority { priority: 1 },
                    RuleAction::RenameRegex {
                        pattern: r"\.OBFUSCATED$".into(),
                        replacement: String::new(),
                    },
                ],
                hit_count: 0,
            },
            RuleConfig {
                id: "r2".into(),
                name: "Movies Direct Unpack".into(),
                enabled: true,
                order: 1,
                match_mode: MatchMode::All,
                stop_on_match: true,
                conditions: vec![RuleCondition::CategoryEquals {
                    category: "movies".into(),
                }],
                actions: vec![RuleAction::SetDirectUnpack { enabled: true }],
                hit_count: 0,
            },
        ];

        let ctx = RuleEvalContext {
            name: "Big.Buck.Bunny.2160p.HDR.OBFUSCATED".into(),
            subjects: vec![],
            poster: "user@usenet".into(),
            groups: vec!["alt.binaries.movies".into()],
            category: "default".into(),
            size_bytes: 8 * 1024 * 1024 * 1024,
            age_days: 2.0,
            extensions: vec!["rar".into(), "par2".into()],
            has_par2: true,
            is_passworded: false,
            source: "sab_api".into(),
            file_count: 42,
        };

        let out = evaluate_rules(&rules, &ctx, true);
        assert_eq!(out.matched_rule_ids, vec!["r1", "r2"]);
        assert_eq!(out.category.as_deref(), Some("movies"));
        assert_eq!(out.tags, vec!["4k"]);
        assert_eq!(out.priority, Some(1));
        assert_eq!(out.direct_unpack, Some(true));
        assert_eq!(out.new_name.as_deref(), Some("Big.Buck.Bunny.2160p.HDR"));
    }
}
