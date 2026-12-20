//! Three-way merges preserve independent saves, deletions and conflicting copies.
use anyhow::{ensure, Result};
use serde_json::Value;
use std::collections::BTreeMap;
pub type Libraries = BTreeMap<String, Value>;

/// Workflow sliders and brush parameters are f32. JSON checkpoints and
/// MessagePack replies can encode the same setting as 4, 4.0, or with
/// different numbers of decimal digits. Compare at the editor's precision
/// without changing which representation is saved or rounding integer IDs.
pub fn same_data(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
            let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) else {
                return false;
            };
            if a.is_f64() && b.is_f64() {
                if x.fract() == 0.0 || y.fract() == 0.0 {
                    return x == y;
                }
                x == y || ((x as f32).is_finite() && x as f32 == y as f32)
            } else {
                // Larger integers may round to the same double.
                x == y && x.abs() < (1_u64 << 53) as f64
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_data(x, y))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, x)| b.get(k).is_some_and(|y| same_data(x, y)))
        }
        _ => left == right,
    }
}

pub fn same_libraries(left: &Libraries, right: &Libraries) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|(kind, a)| right.get(kind).is_some_and(|b| same_data(a, b)))
}

pub fn merge(kind: &str, base: Option<&Value>, local: &Value, remote: &Value) -> Result<Value> {
    let key = match kind {
        "brushes" => "presets",
        "actions" => "actions",
        "export_recipes" => "recipes",
        _ => anyhow::bail!(schist_i18n::t("common.unsupported_format")),
    };
    fn entries(value: &Value, key: &str) -> Result<BTreeMap<String, Value>> {
        let rows = value
            .get(key)
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!(schist_i18n::t("common.unsupported_format")))?;
        let mut entries = BTreeMap::new();
        for row in rows {
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!(schist_i18n::t("common.unsupported_format")))?;
            let mut name = name.to_string();
            let root = name.clone();
            let mut suffix = 2;
            while entries.contains_key(&name) {
                name = format!("{root} ({suffix})");
                suffix += 1;
            }
            let mut row = row.clone();
            row["name"] = name.clone().into();
            entries.insert(name, row);
        }
        Ok(entries)
    }
    let base = base
        .map(|b| entries(b, key))
        .transpose()?
        .unwrap_or_default();
    let local = entries(local, key)?;
    let mut merged = entries(remote, key)?;
    for (name, old) in &base {
        if !local.contains_key(name) && merged.get(name).is_some_and(|row| same_data(row, old)) {
            merged.remove(name);
        }
    }
    for (name, row) in local {
        let unchanged = |value: &Value| base.get(&name).is_some_and(|old| same_data(old, value));
        if unchanged(&row) {
            continue;
        }
        match merged.get(&name) {
            Some(other) if same_data(other, &row) => {}
            Some(other) if !unchanged(other) => {
                let mut suffix = 2;
                let mut copy = format!("{name} ({suffix})");
                let mut existing_copy = false;
                while let Some(existing) = merged.get(&copy) {
                    let mut renamed = row.clone();
                    renamed["name"] = copy.clone().into();
                    if same_data(existing, &renamed) {
                        existing_copy = true;
                        break;
                    }
                    suffix += 1;
                    copy = format!("{name} ({suffix})");
                }
                if existing_copy {
                    continue;
                }
                let mut row = row;
                row["name"] = copy.clone().into();
                merged.insert(copy, row);
            }
            _ => {
                merged.insert(name, row);
            }
        }
    }
    ensure!(
        merged.len() <= if kind == "brushes" { 128 } else { 256 },
        schist_i18n::t("actions.library_too_large")
    );
    let mut result = remote.clone();
    result[key] = Value::Array(merged.into_values().collect());
    if kind == "export_recipes" {
        result["selected"] = 0.into();
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn book(rows: Value) -> Value {
        json!({"schema":1,"actions":rows})
    }
    #[test]
    fn recipe_number_encodings_do_not_generate_conflict_copies() {
        let recipes = |finishing: Value| {
            let rows: Vec<_> = (1..=197)
                .map(|i| json!({"name": format!("Recipe {i:03}"), "outputs": [{"finishing": finishing}]}))
                .collect();
            json!({"version":1, "recipes":rows, "selected":0})
        };
        let local = recipes(json!({"opacity":0.6f32, "sharpen":0.0, "text_size":4.0}));
        let remote = recipes(json!({"opacity":0.6, "sharpen":0, "text_size":4}));
        let checkpoint = recipes(json!({"opacity":0.6000000238418578, "sharpen":0, "text_size":4}));
        for base in [None, Some(&checkpoint), Some(&remote)] {
            let merged = merge("export_recipes", base, &local, &remote).unwrap();
            assert_eq!(merged, remote);
        }
        let library = |rows| Libraries::from([("export_recipes".to_owned(), rows)]);
        assert!(same_libraries(&library(local), &library(remote)));
    }
    #[test]
    fn different_settings_counts_and_order_still_conflict() {
        let next = f32::from_bits(0.6_f32.to_bits() + 1);
        assert!(!same_data(&json!(0.6f32), &json!(next)));
        assert!(!same_data(&json!([4, 5]), &json!([5, 4])));
        assert!(!same_data(&json!(16_777_217), &json!(16_777_216.0)));
        assert!(!same_data(&json!(16_777_217.0), &json!(16_777_216.0)));
        assert!(!same_data(&json!(u64::MAX), &json!(u64::MAX as f64)));
        assert!(!same_data(
            &json!({"size": 4}),
            &json!({"size": 4, "other": 0})
        ));
        assert!(!same_data(&json!({"size": "4"}), &json!({"size": 4})));
        let brush = |opacity| json!({"presets":[{"name":"Pen","opacity":opacity}]});
        let before = brush(0.5f32);
        let local = brush(0.6f32);
        let remote = brush(next);
        let merged = merge("brushes", Some(&before), &local, &remote).unwrap();
        assert_eq!(merged["presets"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn a_number_format_change_neither_resurrects_nor_protects_a_deleted_workflow() {
        let base = book(json!([{"name":"A","gain":4.0}]));
        let other = book(json!([{"name":"A","gain":4}]));
        let empty = book(json!([]));
        assert_eq!(
            merge("actions", Some(&base), &other, &empty).unwrap(),
            empty
        );
        assert_eq!(
            merge("actions", Some(&base), &empty, &other).unwrap(),
            empty
        );
    }

    #[test]
    fn concurrent_changes_keep_both_copies_and_independent_deletions() {
        let base = book(json!([{"name":"A","steps":[1]},{"name":"B","steps":[]}]));
        let local = book(json!([{"name":"A","steps":[2]}]));
        let remote =
            book(json!([{"name":"A","steps":[3]},{"name":"B","steps":[]},{"name":"C","steps":[]}]));
        let merged = merge("actions", Some(&base), &local, &remote).unwrap();
        assert_eq!(
            merged["actions"],
            json!([{"name":"A","steps":[3]},{"name":"A (2)","steps":[2]},{"name":"C","steps":[]}])
        )
    }
    #[test]
    fn retry_after_lost_acknowledgement_does_not_duplicate_conflicting_copy() {
        let base = book(json!([{ "name": "A", "steps": [1] }]));
        let local = book(json!([{ "name": "A", "steps": [2] }]));
        let remote = book(json!([{ "name": "A", "steps": [3] }]));
        let merged = merge("actions", Some(&base), &local, &remote).unwrap();
        assert_eq!(
            merge("actions", Some(&base), &local, &merged).unwrap(),
            merged
        );
    }
    #[test]
    fn first_sync_unions_and_unchanged_local_does_not_resurrect_remote_deletion() {
        let local = book(json!([{"name":"A","steps":[]}]));
        let remote = book(json!([]));
        assert_eq!(merge("actions", None, &local, &remote).unwrap(), local);
        assert_eq!(
            merge("actions", Some(&local), &local, &remote).unwrap(),
            remote
        );
    }
    #[test]
    fn remote_edit_survives_local_deletion() {
        let base = book(json!([{"name":"A","steps":[]}]));
        let remote = book(json!([{"name":"A","steps":[3]}]));
        assert_eq!(
            merge("actions", Some(&base), &book(json!([])), &remote).unwrap(),
            remote
        );
    }
}
