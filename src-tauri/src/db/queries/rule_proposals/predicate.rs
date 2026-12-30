use super::*;
use crate::db::classification::engine::{effective_file_type, matches_rule_text};
use rusqlite::functions::FunctionFlags;
use serde_json::Value;

pub(super) struct CompiledPredicate {
    pub(super) sql: String,
    pub(super) params: Vec<SqlValue>,
}

pub(super) fn compile_candidate_predicate(
    conn: &Connection,
    candidate: &CanonicalRuleAstV1,
) -> Result<CompiledPredicate, DbError> {
    // SQLite's lower() only handles ASCII. Evaluate text with the same Rust
    // functions as execution, before SQL COUNT, ORDER BY and LIMIT. No user
    // values or candidate state are retained on the pooled connection.
    let flags = FunctionFlags::SQLITE_UTF8
        | FunctionFlags::SQLITE_DETERMINISTIC
        | FunctionFlags::SQLITE_DIRECTONLY;
    conn.create_scalar_function("fylura_rule_text", 3, flags, |ctx| {
        Ok(matches_rule_text(
            ctx.get_raw(0).as_str()?,
            ctx.get_raw(1).as_str()?,
            ctx.get_raw(2).as_str()?,
        ))
    })?;
    conn.create_scalar_function("fylura_rule_type", 3, flags, |ctx| {
        Ok(effective_file_type(
            ctx.get_raw(0).as_str()?,
            ctx.get_raw(1).as_str()?,
            ctx.get::<i64>(2)? != 0,
        )
        .to_string())
    })?;
    conn.create_scalar_function("fylura_rule_directory", 1, flags, |ctx| {
        Ok(parent_directory(ctx.get_raw(0).as_str()?))
    })?;
    let mut params = Vec::new();
    let mut groups = Vec::new();
    for group in &candidate.groups {
        let mut conditions = Vec::new();
        for condition in &group.conditions {
            conditions.push(compile_condition(condition, &mut params)?);
        }
        let joiner = match group.operator.as_str() {
            "AND" => " AND ",
            "OR" => " OR ",
            _ => return Err(DbError::Validation("rule_operator_invalid".to_string())),
        };
        groups.push(format!("({})", conditions.join(joiner)));
    }
    let root_joiner = match candidate.root_operator.as_str() {
        "AND" => " AND ",
        "OR" => " OR ",
        _ => return Err(DbError::Validation("rule_operator_invalid".to_string())),
    };
    let sql = groups.join(root_joiner);
    Ok(CompiledPredicate { sql, params })
}

// Replace only the equality leaf, preserving its position inside AND/OR.
// Enumerate every binary spelling or fall back to the Rust matcher as a unit.
fn indexed_extension(expected: &str, params: &mut Vec<SqlValue>) -> Option<String> {
    const MAX_SPELLINGS: usize = 128;
    const MAX_INDEXED_PARAMS: usize = 512;
    if expected == "folder" || !expected.is_ascii() {
        return None;
    }
    let mut count = 1;
    for byte in expected.bytes() {
        count *= match byte {
            b'k' => 3, // Both K and the Kelvin sign lowercase to k.
            b'a'..=b'z' => 2,
            _ => 1,
        };
        if count > MAX_SPELLINGS || params.len() + count > MAX_INDEXED_PARAMS {
            return None;
        }
    }
    for mut variant in 0..count {
        let spelling = expected
            .chars()
            .map(|c| {
                if !c.is_ascii_alphabetic() {
                    return c;
                }
                let choices = if c == 'k' { 3 } else { 2 };
                let index = variant % choices;
                variant /= choices;
                [c, c.to_ascii_uppercase(), 'K'][index]
            })
            .collect();
        params.push(SqlValue::Text(spelling));
    }
    let slots = std::iter::repeat_n("?", count)
        .collect::<Vec<_>>()
        .join(",");
    Some(format!("(f.extension IN ({slots}) AND f.is_dir = 0)"))
}

fn compile_condition(
    condition: &RuleCondition,
    params: &mut Vec<SqlValue>,
) -> Result<String, DbError> {
    let expression = match condition.field.as_str() {
        "name" => "f.name".to_string(),
        "extension" => "CASE WHEN f.is_dir <> 0 THEN 'folder' ELSE f.extension END".to_string(),
        "file_type" => "fylura_rule_type(f.file_type, f.extension, f.is_dir)".to_string(),
        "path" => "f.path".to_string(),
        "directory" => "fylura_rule_directory(f.path)".to_string(),
        "size" => "f.size".to_string(),
        "modified_at" => {
            "CAST(max(0, strftime('%s','now') - f.mtime) / 86400 AS INTEGER)".to_string()
        }
        "is_duplicate" => {
            "(EXISTS (SELECT 1 FROM active_duplicate_membership AS dm WHERE dm.file_id = f.id))"
                .to_string()
        }
        "risk_level" => "f.risk_level".to_string(),
        _ => return Err(DbError::Validation("rule_field_invalid".to_string())),
    };
    match condition.operator.as_str() {
        "equals" | "is" if condition.field.as_str() == "is_duplicate" => {
            params.push(SqlValue::Integer(i64::from(
                condition.value.as_bool().unwrap_or(false),
            )));
            Ok(format!("{expression} = ?"))
        }
        "equals" if condition.field.as_str() == "size" => {
            params.push(value_to_sql(&condition.value)?);
            Ok(format!("{expression} = ?"))
        }
        "equals" | "is" | "contains" | "startsWith" | "endsWith" => {
            let expected = condition
                .value
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::Validation("rule_condition_value_invalid".to_string()))?;
            let expected = expected.to_lowercase();
            if condition.field.as_str() == "extension" && condition.operator.as_str() == "equals" {
                if let Some(sql) = indexed_extension(&expected, params) {
                    return Ok(sql);
                }
            }
            params.push(SqlValue::Text(condition.operator.as_str().to_string()));
            params.push(SqlValue::Text(expected));
            Ok(format!("fylura_rule_text({expression}, ?, ?)"))
        }
        "greaterThan" | "olderThanDays" => {
            params.push(value_to_sql(&condition.value)?);
            Ok(format!("{expression} > ?"))
        }
        "lessThan" | "newerThanDays" => {
            params.push(value_to_sql(&condition.value)?);
            Ok(format!("{expression} < ?"))
        }
        _ => Err(DbError::Validation(
            "rule_condition_operator_invalid".to_string(),
        )),
    }
}

fn value_to_sql(value: &Value) -> Result<SqlValue, DbError> {
    if let Some(value) = value.as_str() {
        Ok(SqlValue::Text(value.to_string()))
    } else if let Some(value) = value.as_i64() {
        Ok(SqlValue::Integer(value))
    } else if let Some(value) = value.as_f64() {
        Ok(SqlValue::Real(value))
    } else if let Some(value) = value.as_bool() {
        Ok(SqlValue::Integer(i64::from(value)))
    } else {
        Err(DbError::Validation(
            "rule_condition_value_invalid".to_string(),
        ))
    }
}

pub(super) fn candidate_is_expensive(candidate: &CanonicalRuleAstV1) -> bool {
    candidate.groups.len() > 1 && candidate.root_operator.as_str() == "OR"
        || candidate.groups.iter().any(|group| {
            (group.conditions.len() > 1 && group.operator.as_str() == "OR")
                || group.conditions.iter().any(|condition| {
                    condition.operator.as_str() == "contains" || condition.field.as_str() == "path"
                })
        })
}
