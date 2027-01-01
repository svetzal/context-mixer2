//! The cmx source that stands for an artifact a tool bundles: its name, and its
//! entry in `sources.json` (see `cmx-core/SPEC.md` §8.2).

use std::path::PathBuf;

use crate::types::{SourceEntry, SourceType};

/// The source name of the bundled artifact `artifact`.
pub(crate) fn name(artifact: &str) -> String {
    format!("bundled:{artifact}")
}

/// The entry for a bundled artifact whose home copy is at `path`.
pub(crate) fn entry(path: PathBuf, registered_at: String) -> SourceEntry {
    SourceEntry {
        source_type: SourceType::Local,
        path: Some(path),
        url: None,
        local_clone: None,
        branch: None,
        last_updated: Some(registered_at),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_has_the_bundled_prefix() {
        assert_eq!(name("mytool"), "bundled:mytool");
    }

    #[test]
    fn entry_is_a_local_source_at_the_home_copy() {
        let entry = entry(PathBuf::from("/home/skills/mytool"), "2024-01-01T00:00:00+00:00".into());
        assert_eq!(
            serde_json::to_value(&entry).unwrap(),
            serde_json::json!({
                "type": "local",
                "path": "/home/skills/mytool",
                "last_updated": "2024-01-01T00:00:00+00:00",
            })
        );
    }
}
