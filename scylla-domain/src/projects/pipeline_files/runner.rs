//! The runner settings of a pipeline file: the labels that the runner of a job must have.

use schemars::{json_schema, JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};

use crate::identity::runners::{RunnerLabel, RunnerLabels};

/// What the runner of a job of the pipeline must have.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunnerSettings {
    /// The labels that the runner must have, each of them: at most 16. Default: none, so any runner
    /// of the project runs the jobs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(schema_with = "labels_schema")]
    pub labels: Vec<String>,
}

impl RunnerSettings {
    /// Makes the settings of the labels of a pipeline.
    pub fn of(labels: &RunnerLabels) -> Self {
        Self {
            labels: labels.texts(),
        }
    }

    /// Returns `true` if each setting has its default value.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// Returns the JSON Schema of the labels: a list of at most 16 unique labels of their form.
fn labels_schema(_: &mut SchemaGenerator) -> Schema {
    let pattern = format!("^[a-z0-9][a-z0-9._-]{{0,{}}}$", RunnerLabel::MAX_LEN - 1);
    json_schema!({
        "description": "The labels that the runner must have, each of them. A label has 1 to 32 \
            lower case letters, digits, dots, dashes or underscores, and starts with a letter or \
            a digit.",
        "type": "array",
        "maxItems": RunnerLabels::MAX,
        "uniqueItems": true,
        "items": { "type": "string", "pattern": pattern },
    })
}
