use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::buttons::PhysicalButton;
use crate::protocol::codec::{MACRO_TICK_MS, MAX_MACRO_ACTIONS};
use crate::{Error, Result};

/// How an onboard macro executes when triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroTriggerMode {
    Once,
    HoldLoop,
    ToggleLoop,
}

/// Single timed event inside an onboard macro sequence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum MacroStep {
    Press { button: PhysicalButton },
    Release { button: PhysicalButton },
    WaitMs { ms: u32 },
}

/// One onboard hardware macro definition referenced by ID from a button mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacroDefinition {
    pub id: u8,
    pub name: String,
    pub trigger_mode: MacroTriggerMode,
    pub steps: Vec<MacroStep>,
}

/// Collection of onboard macro definitions for a profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacrosConfig {
    #[serde(default)]
    pub definitions: Vec<MacroDefinition>,
}

impl MacrosConfig {
    pub fn validate(&self) -> Result<()> {
        if self.definitions.len() > 5 {
            return Err(Error::Validation("onboard flash supports at most 5 macros".into()));
        }
        let mut ids = HashSet::new();
        let mut total_actions = 0usize;
        for def in &self.definitions {
            if def.id == 0 {
                return Err(Error::Validation("macro id must be >= 1".into()));
            }
            if !ids.insert(def.id) {
                return Err(Error::Validation(format!("duplicate macro id {}", def.id)));
            }
            if def.steps.is_empty() {
                return Err(Error::Validation(format!(
                    "macro {} ('{}') must contain at least one step",
                    def.id, def.name
                )));
            }
            if matches!(def.steps.last(), Some(MacroStep::WaitMs { .. })) {
                return Err(Error::Validation(format!(
                    "macro {} ends with a delay; each delay needs a following press or release",
                    def.id
                )));
            }
            let mut elapsed_ms = 0u32;
            for step in &def.steps {
                if let MacroStep::WaitMs { ms } = step {
                    if *ms == 0 || *ms > 60_000 {
                        return Err(Error::Validation(format!(
                            "macro {} wait_ms {ms} must be 1..=60000",
                            def.id
                        )));
                    }
                    elapsed_ms = elapsed_ms.saturating_add(*ms);
                    let max_ms = u32::from(u16::MAX) * MACRO_TICK_MS;
                    if elapsed_ms > max_ms {
                        return Err(Error::Validation(format!(
                            "macro {} exceeds the maximum duration of {max_ms} ms",
                            def.id
                        )));
                    }
                } else {
                    total_actions += 1;
                    if total_actions > MAX_MACRO_ACTIONS {
                        return Err(Error::Validation(format!(
                            "the controller allows at most {MAX_MACRO_ACTIONS} press/release actions across all macros"
                        )));
                    }
                }
            }
        }
        Ok(())
    }
}
