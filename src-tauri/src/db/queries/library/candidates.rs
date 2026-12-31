use super::*;

// Probe at most 513 indexed candidates inside the page/count snapshot.
// Only a complete small superset can drive the join. Reapply every original
// filter, root predicate and keyset condition. Rows never escape the transaction.
pub(super) fn small_candidate_rowids(
    conn: &Connection,
    spec: &FileQuerySpecV2,
    scope: &ResolvedScope,
) -> Result<Option<String>, DbError> {
    if spec.text.is_some() {
        return Ok(None);
    }
    let filters = &spec.filters;
    let tags = if let Some(first) = filters.tags_all_of.first() {
        std::slice::from_ref(first)
    } else {
        filters.tags_any_of.as_slice()
    };
    let (source, values) = if !tags.is_empty() {
        let keys = std::iter::repeat_n("?", tags.len())
            .collect::<Vec<_>>()
            .join(",");
        (
            format!("SELECT f.rowid FROM file_user_tags t CROSS JOIN files f ON f.id=t.file_id WHERE t.tag_id IN ({keys})"),
            tags.iter().cloned().map(SqlValue::Text).collect()
        )
    } else if filters.duplicate == LibraryMatchMode::Only {
        (
            "SELECT f.rowid FROM active_duplicate_membership d CROSS JOIN files f ON f.id=d.file_id".into(),
            vec![]
        )
    } else if !matches!(spec.scope, FileLibraryScopeV2::AllEnabledRoots) && scope.params.len() == 3
    {
        (
            format!("SELECT f.rowid FROM files f WHERE {}", scope.clause),
            scope.params.clone(),
        )
    } else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(&format!("{source} LIMIT 513"))?;
    let mut rowids = stmt
        .query_map(params_from_iter(values.iter()), |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    if rowids.len() > 512 {
        return Ok(None);
    }
    rowids.sort_unstable();
    rowids.dedup();
    Ok(Some(serde_json::to_string(&rowids)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_tag_probe_falls_back_and_small_pages_use_rowids() {
        let c = Connection::open_in_memory().unwrap();
        crate::db::schema::migrate(&c).unwrap();
        c.execute_batch("INSERT INTO scan_roots(id,normalized_path,display_name,enabled,health_status,needs_reconciliation,created_at,updated_at)
            VALUES('root','/lib','Library',1,'healthy',0,1,1);
            INSERT INTO user_tags(id,display_name,normalized_name,created_at,updated_at) VALUES('t','test','test',1,1);
            WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<513)
            INSERT INTO files(id,name,path) SELECT 'f'||i,'file','/lib/'||i FROM n;
            INSERT INTO file_user_tags(file_id,tag_id,created_at) SELECT id,'t',1 FROM files;").unwrap();
        let spec = FileQuerySpecV2 {
            scope: FileLibraryScopeV2::AllEnabledRoots,
            text: None,
            filters: FileQueryFiltersV2 {
                tags_any_of: vec!["t".into()],
                ..Default::default()
            },
            sort: FileLibrarySortV2::default(),
        };
        let mut scope = resolve_scope(&c, &spec.scope).unwrap();
        assert!(small_candidate_rowids(&c, &spec, &scope).unwrap().is_none());
        let page = |scope: &ResolvedScope| {
            build_query_parts(
                &c,
                &CanonicalQuery {
                    spec: spec.clone(),
                    fingerprint: String::new(),
                },
                scope,
                None,
                false,
                QueryPartsOptions {
                    include_rank: true,
                    materialize_fts: false,
                    force_sort_index: true,
                },
            )
            .unwrap()
        };
        assert!(page(&scope)
            .from
            .contains("INDEXED BY idx_library_files_modified"));
        c.execute_batch(
            "DELETE FROM file_user_tags WHERE file_id NOT IN ('f1','f2','f3');
            UPDATE files SET path='/lib-other/1' WHERE id='f1';",
        )
        .unwrap();
        scope.small_candidate_rowids = small_candidate_rowids(&c, &spec, &scope).unwrap();
        let parts = page(&scope);
        let query = format!(
            "SELECT f.id FROM {} WHERE {} ORDER BY {} LIMIT 51",
            parts.from, parts.where_clause, parts.order
        );
        let result = c
            .prepare(&query)
            .unwrap()
            .query_map(params_from_iter(parts.params.iter()), |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(result, ["f2", "f3"]);
        let plan = c
            .prepare(&format!("EXPLAIN QUERY PLAN {query}"))
            .unwrap()
            .query_map(params_from_iter(parts.params.iter()), |row| {
                row.get::<_, String>(3)
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            plan.iter().any(|line| line.contains("INTEGER PRIMARY KEY")),
            "{plan:?}"
        );
    }
}
