# Tauri command permission matrix

`src-tauri/build.rs` is the single generated AppManifest input. Its `COMMANDS` list must stay byte-for-byte complete with the `tauri::generate_handler!` list in `src-tauri/src/main.rs`. The `default` capability is attached only to `main`; `search-window` receives only the read-only/window-internal subset below.

Rust dispatch also admits app commands only from main or, for the ten commands
granted in search.json, search. Other window labels are rejected. The internal
guard column describes additional checks inside individual commands.
Quit and update installation reject active or queued file mutations. Installation
requires a verified download and acknowledged worker shutdown. Operation
preview lookups by scope, selection or file IDs run off the command thread
with unchanged permissions.

U3 extends the existing Browse start/change-refresh query with optional `sort`
(field/direction/foldersFirst) and Browse pages with cumulative `skippedEntries`.
Sorting is read-only, session-scoped and bounded to 20,000 raw children; cursor
publication retains existing generation/cancellation/ref validation. No new
command, registration, build-manifest entry or capability grant is introduced.
Comparison uses these admitted Browse projections; transfer actions retain the
existing Main-only capture/preview/confirm/execute permission boundary.

| Rust command | Category | Window | Side effect | Capability | Internal main-window guard | Test |
| --- | --- | --- | --- | --- | --- | --- |
| `list_automation_intents` | `read_only` | main | PM-02B read durable Intents/Runs and sanitized trigger status | default | no | PM-02A/PM-02B + command permission tests |
| `get_automation_intent` | `read_only` | main | PM-02B read durable Intents/Runs and sanitized trigger status | default | no | PM-02A/PM-02B + command permission tests |
| `list_automation_runs` | `read_only` | main | PM-02B read durable Intents/Runs and sanitized trigger status | default | no | PM-02A/PM-02B + command permission tests |
| `create_automation_intent` | `main_state_mutation` | main | PM-02B Trigger V2 Intent CAS/reset or manual plan generation for any enabled trigger; reserved automatic keys rejected; no filesystem execution | default | no | PM-02A/PM-02B + command permission tests |
| `update_automation_intent` | `main_state_mutation` | main | PM-02B Trigger V2 Intent CAS/reset or manual plan generation for any enabled trigger; reserved automatic keys rejected; no filesystem execution | default | no | PM-02A/PM-02B + command permission tests |
| `set_automation_intent_enabled` | `main_state_mutation` | main | PM-02B Trigger V2 Intent CAS/reset or manual plan generation for any enabled trigger; reserved automatic keys rejected; no filesystem execution | default | no | PM-02A/PM-02B + command permission tests |
| `archive_automation_intent` | `main_state_mutation` | main | PM-02B Trigger V2 Intent CAS/reset or manual plan generation for any enabled trigger; reserved automatic keys rejected; no filesystem execution | default | no | PM-02A/PM-02B + command permission tests |
| `run_automation_intent_manual` | `main_state_mutation` | main | Generate a manual plan on a worker for an enabled trigger under PM-02B Trigger V2 CAS. Reject reserved automatic keys and perform no filesystem execution. | default | no | PM-02A/PM-02B + command permission tests |
| `init_db` | `main_state_mutation` | main | Initialize database | default | yes | command permission contract |
| `insert_file` | `main_state_mutation` | main | Write indexed file | default | yes | command permission contract |
| `search_global_entries` | `read_only` | main/search | Read the independent global metadata index with typed filters and opaque cursors. Standalone Search can receive an in-memory continuation ID | default/search-window | no | global index isolation tests |
| `get_global_index_status` | `read_only` | main | Read global index status | default | no | global index status tests |
| `list_global_index_sources` | `read_only` | main | Read discovered index sources | default | no | global index source tests |
| `start_global_index` | `main_state_mutation` | main | Start global indexing | default | yes | command permission contract |
| `pause_global_index` | `main_state_mutation` | main | Pause global indexing | default | yes | command permission contract |
| `resume_global_index` | `main_state_mutation` | main | Resume global indexing | default | yes | command permission contract |
| `rebuild_global_index_source` | `main_state_mutation` | main | Rebuild one global index source | default | yes | command permission contract |
| `set_global_index_source_enabled` | `main_state_mutation` | main | Enable or disable one global index source | default | yes | command permission contract |
| `authorize_global_index_source` | `main_state_mutation` | main | Record explicit full-volume consent before enabling a supported Windows NTFS source | default | yes | command permission contract |
| `open_global_search_result` | `read_only` | main/search | Revalidate ID off-thread in main/search, open ordinary folders and allowed document types, otherwise reveal | default/search-window | no | global search navigation tests |
| `reveal_global_search_result` | `read_only` | main/search | Revalidate ID off-thread in main/search and reveal the resolved result | default/search-window | no | global search navigation tests |
| `list_managed_scopes` | `read_only` | main | Read AI-managed scopes | default | no | managed scope isolation tests |
| `add_managed_scope` | `main_state_mutation` | main | Add an explicit AI-managed scope | default | yes | managed scope isolation tests |
| `remove_managed_scope` | `main_state_mutation` | main | Remove an AI-managed scope | default | yes | managed scope isolation tests |
| `update_managed_scope_policy` | `main_state_mutation` | main | Update AI processing policy for a scope | default | yes | managed scope isolation tests |
| `get_ai_management_status` | `read_only` | main | Read AI-managed queue status and worker recovery / availability | default | no | managed scope isolation tests |
| `query_file_library_v2` | `read_only` | main | Read the durable File Library query snapshot | default | no | File Library V2 query tests |
| `resolve_file_library_exact_count_v2` | `read_only` | main | Resolve a deferred exact count bound to the canonical query snapshot | default | no | File Library V2 deferred-count tests |
| `get_file_library_detail` | `read_only` | main | Read metadata-only detail by durable file ID | default | no | File Library V2 detail tests |
| `get_file_library_selection_summary` | `read_only` | main | Summarize an explicit or all-matching File Library selection | default | no | File Library V2 selection tests |
| `reveal_file_library_entry` | `read_only` | main | Reveal a durable file ID after backend path resolution | default | no | File Library V2 reveal tests |
| `request_macos_thumbnail` | `read_only` | main | Request a bounded, managed-file Quick Look thumbnail through the macOS safety adapter | default | yes | macOS thumbnail safety tests |
| `cancel_macos_thumbnail` | `read_only` | main | Cancel one bounded Quick Look thumbnail request by its in-memory request ID | default | yes | macOS thumbnail cancellation tests |
| `file_workspace_eject_volume` | `main_state_mutation` | main | Explicit identity-checked native safe removal; serialized with existing operation run guard, OS veto preserved; no forced dismount | default | yes | storage identity/capacity and command permission tests |
| `file_workspace_system_clipboard` | `main_state_mutation` | main | Explicit OS file clipboard read into existing Transfer tickets, or export live revalidated ticket paths; no renderer paths, background polling or filesystem mutation | default | yes | clipboard request/transfer ownership tests |
| `file_workspace_native_drag_out` | `main_state_mutation` | main | Revalidate bounded Transfer ticket identities and start the OS file drag with backend-resolved paths; never accepts renderer paths | default | yes | identity-bound drag-out and permission tests |
| `file_workspace_transfer_capture` | `main_state_mutation` | main | Resolve managed/Browse references or revalidate a rolled-back Journal item or interrupted Windows Copy range with an absent target into fresh bounded session identity tickets | default | yes | U1 transfer regressions |
| `file_workspace_transfer_capture_selection_page` | `main_state_mutation` | main | Capture one bounded page from a Rust-owned directory selection snapshot after revalidating the full direct-child identity set | default | yes | directory selection identity tests |
| `file_workspace_basket_add` | `main_state_mutation` | main | Persist selected sources and physical identity metadata in SQLite; renderer-supplied runtime ticket IDs only | default | yes | basket identity and restart tests |
| `file_workspace_basket_page` | `main_state_mutation` | main | Paginate persisted basket metadata and revalidate each entry's physical identity and availability | default | yes | basket state and pagination tests |
| `file_workspace_basket_capture` | `main_state_mutation` | main | Revalidate persisted basket identities and convert selected available rows to fresh bounded transfer tickets | default | yes | basket identity and restart tests |
| `file_workspace_basket_remove` | `main_state_mutation` | main | Remove explicitly selected persisted basket entry IDs | default | yes | basket lifecycle tests |
| `file_workspace_basket_clear` | `main_state_mutation` | main | Clear persisted basket entries on explicit user request | default | yes | basket lifecycle tests |
| `file_workspace_basket_reconcile_moves` | `main_state_mutation` | main | Update persisted basket location only from a successful journaled Move log and matching destination physical identity | default | yes | basket move reconciliation tests |
| `file_workspace_sync_plan` | `main_state_mutation` | main | Compare two Browse-bound local roots. Resume a pending scan with its single-use cursor. Only a completed scan can prepare Transfer or Safe Trash previews. No execution. | default | yes | S06 tree sync |
| `file_workspace_transfer_preview` | `main_state_mutation` | main | Prepare session-bound, same-folder PNG image copy or identity-bound manual Copy/Move previews with Windows hard-link expansion notice and non-overwrite conflicts, reject overlapping Browse roots for sync Copy and folder creation | default | yes | U1 transfer regressions |
| `file_workspace_transfer_tasks` | `read_only` | main | Project scheduled tasks with first source and destination, item progress and queue order | default | yes | Transfer queue tests |
| `file_workspace_transfer_control` | `main_state_mutation` | main | Reorder or cancel a queued or active preview-bound Transfer, pause at item boundaries, resume or pace streaming copies | default | yes | Transfer control regression |
| `file_workspace_transfer_execute` | `filesystem_mutation` | main | Execute confirmed opaque preview through existing cancellation, journal and reconciliation. PNG creates revalidate the active preview and original before publishing without replacement. Duplicate review additionally revalidates group revision, keeper, copy identities and full hashes before Safe Trash | default | yes | U1 transfer regressions |
| `file_workspace_zip_create` | `filesystem_mutation` | main | Create a ZIP from bounded identity tickets, stream into a temporary sibling, publish without replacement, record in operation history and report progress/cancellation | default | yes | ZIP safety and operation history tests |
| `file_workspace_zip_extract` | `filesystem_mutation` | main | Revalidate a ZIP ticket, preflight archive paths/types/size and stream files through temporary siblings with no overwrite; record partial outcomes in operation history | default | yes | ZIP traversal, conflict, cancellation and integrity tests |
| `file_workspace_places` | `main_state_mutation` | main | Store navigation hints in existing SQLite settings and recheck availability | default | yes | U1 transfer regressions |
| `file_workspace_browse_mark_keys` | `read_only` | main | Hash physical identity and birth time for up to 128 live Browse refs. No renderer paths or resolution by hash | default | yes | Browse mark ownership tests |
| `file_workspace_browse_reveal` | `main_state_mutation` | main | Resolve a live opaque Browse entry for read-only OS Reveal; no renderer path or execution | default | yes | U4 Browse reveal ownership tests |
| `file_workspace_browse_launch` | `main_state_mutation` | main | Explicit OS Open/Open with for a current opaque Browse ref; native association/app chooser, live identity revalidation, no renderer paths or app arguments | default | yes | Browse launch ownership/type/staleness and permission tests |
| `file_workspace_browse_shell_menu` | `main_state_mutation` | main | Opens an isolated Windows Shell menu for current same-folder BrowseEntryRefs only; backend checks live physical identities and protected paths before handing paths over versioned stdin IPC; no renderer paths or executable commands; Shell operations remain outside Fylura Journal/Restore | default | yes | Browse Shell-menu ownership, selection and Windows helper IPC tests |
| `file_workspace_browse_open` | `main_state_mutation` | main | Admit one user-intent Browse location, a backend-revalidated Global Index result parent or an existing session’s directory ref into fresh opaque session refs | default | yes | W1-10 integration tests |
| `file_workspace_browse_restore` | `main_state_mutation` | main | Re-resolve a non-authoritative Browse restore locator into fresh opaque refs | default | yes | W1-10 integration tests |
| `file_workspace_location_browse` | `main_state_mutation` | main | Re-admit one backend-owned LocationRef into a fresh Browse session without renderer path authority | default | yes | W2-R3 integration tests |
| `file_workspace_browse_start_enumeration` | `main_state_mutation` | main | Start one bounded ephemeral Browse enumeration by opaque path ref | default | yes | W1-10 integration tests |
| `file_workspace_browse_selection_snapshot_create` | `main_state_mutation` | main | Capture a bounded, query and hidden-policy-bound direct-child selection snapshot from one opaque Browse path; no renderer paths or recursive enumeration | default | yes | directory selection snapshot tests |
| `file_workspace_browse_selection_snapshot_release` | `main_state_mutation` | main | Release one Browse-session-owned direct-child selection snapshot | default | yes | directory selection snapshot tests |
| `file_workspace_browse_next_page` | `main_state_mutation` | main | Continue one generation-bound Browse enumeration by opaque cursor | default | yes | W1-10 integration tests |
| `file_workspace_browse_cancel_enumeration` | `main_state_mutation` | main | Cancel one ephemeral Browse enumeration | default | yes | W1-10 integration tests |
| `file_workspace_browse_release_page` | `main_state_mutation` | main | Release one published Browse page's ephemeral ownership | default | yes | W1-10 integration tests |
| `file_workspace_browse_release_path` | `main_state_mutation` | main | Release one opaque Browse navigation path reference | default | yes | W1-10 integration tests |
| `file_workspace_browse_retain_path` | `main_state_mutation` | main | Promote one opaque page-owned Browse path reference to history ownership | default | yes | W1-10 integration tests |
| `file_workspace_browse_dispose` | `main_state_mutation` | main | Dispose one Browse session and attached process-local resources | default | yes | W1-10 integration tests |
| `file_workspace_location_list` | `read_only` | main | Project managed and active ephemeral locations without creating a location authority | default | yes | W1-10 integration tests |
| `file_workspace_known_locations` | `read_only` | main | Project well-known user folders and mounted volumes as navigation entry points; no session, scan root, index source, stored preference or directory enumeration | default | yes | known-locations projection tests |
| `file_workspace_change_start` | `main_state_mutation` | main | Attach a bounded ephemeral change monitor to an existing Browse path ref | default | yes | W1-10 integration tests |
| `file_workspace_change_pending` | `read_only` | main | Read one coalesced ephemeral Browse refresh hint | default | yes | W1-10 integration tests |
| `file_workspace_change_refresh` | `main_state_mutation` | main | Consume a bounded change hint through the existing BrowseService | default | yes | W1-10 integration tests |
| `file_workspace_change_dispose` | `main_state_mutation` | main | Dispose one ephemeral change monitor | default | yes | W1-10 integration tests |
| `file_workspace_compare_content` | `read_only` | main | Compare two current Browse file refs or the two verified basket IDs through bounded local reads, returning equality only | default | yes | compare_content integration tests |
| `file_workspace_cancel_compare` | `read_only` | main | Interrupt an active main-window comparison by request ID | default | yes | compare_content integration tests |
| `file_workspace_read_eligibility` | `read_only` | main | Project current W1-07 content-read eligibility for an opaque source ref | default | yes | W1-10 integration tests |
| `file_workspace_thumbnail_request` | `main_state_mutation` | main | Request a shared W1-08 thumbnail artifact from an opaque EntryRef | default | yes | W1-10 integration tests |
| `file_workspace_thumbnail_cancel` | `main_state_mutation` | main | Cancel one requesting owner of a shared thumbnail task | default | yes | W1-10 integration tests |
| `file_workspace_preview_create` | `main_state_mutation` | main | Create one disposable headless W1 Preview session | default | yes | W1-10 integration tests |
| `file_workspace_preview_snapshot` | `read_only` | main | Read one headless W1 Preview lifecycle/metadata snapshot | default | yes | W1-10 integration tests |
| `file_workspace_preview_start` | `main_state_mutation` | main | Resolve one W1 Preview source and publish metadata fallback only | default | yes | W1-10 integration tests |
| `file_workspace_preview_cancel` | `main_state_mutation` | main | Cancel one disposable W1 Preview operation | default | yes | W1-10 integration tests |
| `file_workspace_preview_dispose` | `main_state_mutation` | main | Dispose one headless W1 Preview session | default | yes | W1-10 integration tests |
| `file_workspace_preview_switch_source` | `main_state_mutation` | main | Switch one disposable W1 Preview session to a new opaque source ref | default | yes | W1-10 integration tests |
| `file_workspace_preview_preload` | `main_state_mutation` | main | One cancellable read-ahead per ready preview, for a local sibling in the same scope. Opaque IDs only, at most two 128 KiB windows via Read Gate. No bytes returned, no materialization. | default | yes | Preview neighbor tests |
| `file_workspace_preview_open_external` | `main_state_mutation` | main | Explicitly open a supported local file in its default system app after checking the live Preview session, request, source version, capabilities, Read Gate and current file identity. No renderer path, program, verb or URL. | default | yes | Preview launch authorization tests |
| `file_workspace_preview_asset_request` | `main_state_mutation` | main | Read one bounded Preview asset by exact session/request/sourceVersion-bound opaque token, including audio/video ranges up to 1 MiB, bounded WAVE audio for compatible media tokens without a range, validated EPUB/ODF raster illustrations or a live backend-issued PPTX selector for one validated slide layout or one internal picture (PNG, JPEG, static GIF first frame or supported raw TIFF, both latter formats returned as PNG) without ranges | default | yes | W3-01 asset transport tests |
| `list_user_tags` | `read_only` | main | Read durable File Library user tags | default | no | File Library V2 tag tests |
| `create_user_tag` | `main_state_mutation` | main | Create a durable File Library user tag | default | yes | File Library V2 tag tests |

The `fylura-media` URI handler is an alternate transport for the main window's
active playback asset. It accepts only GET and HEAD with an encoded preview ID,
request ID, source version and asset token. It accepts no filesystem path. Each
GET uses the existing preview asset gate and reads a single range of at most
1 MiB. Switching the active source or closing the preview invalidates the old
binding. The search window has no access to this handler.

For a local playback fallback the same bound token can request an in-memory
PCM rendition. Both input and decoded output are capped at 16 MiB. Decoding
acquires a scheduler lease and reads the original through the range gate.
The `pcm-` URI variant is audio-only and serves up to 1 MiB of WAVE per
response after revalidating the original asset. Its buffer shares the existing
asset registry budget and expires or is revoked with the original token.
The command and window allowlists are unchanged.

The Windows Shell menu uses the classic `IContextMenu` family and forwards
`IContextMenu2/3` menu messages inside a short-lived same-user helper process.
This isolates a Shell extension crash from Fylura; it is not a sandbox, and an
extension can still access files available to that user. Fylura rechecks Browse
physical identity immediately before `InvokeCommand`, but the Shell API is
path-based so a narrow TOCTOU window remains. Extensions registered only via
the Windows 11 `IExplorerCommand` surface are outside this classic-menu
compatibility contract.
| `update_user_tag` | `main_state_mutation` | main | Update a durable File Library user tag | default | yes | File Library V2 tag tests |
| `delete_user_tag` | `main_state_mutation` | main | Delete a durable File Library user tag with usage confirmation | default | yes | File Library V2 tag tests |
| `file_library_personal_metadata` | `main_state_mutation` | main | Read/list and CAS-edit identity-bound managed notes and favorites; no filesystem writes | default | yes | U4 personal metadata tests |
| `mutate_file_user_tags` | `main_state_mutation` | main | Apply durable user tags to an explicit or all-matching selection | default | yes | File Library V2 selection tests |
| `list_library_saved_views` | `read_only` | main | Read durable File Library or Global Search Saved Views | default | no | File Library V2 Saved View tests |
| `create_library_saved_view` | `main_state_mutation` | main | Create a canonical durable File Library or Global Search Saved View | default | yes | File Library V2 Saved View tests |
| `update_library_saved_view` | `main_state_mutation` | main | Update a canonical durable File Library or Global Search Saved View with CAS | default | yes | File Library V2 Saved View tests |
| `delete_library_saved_view` | `main_state_mutation` | main | Delete a durable File Library or Global Search Saved View with CAS | default | yes | File Library V2 Saved View tests |
| `create_organization_plan` | `main_state_mutation` | main | Atomically materialize a V1 File Library selection or V2 one-off folder source from live window-owned Browse refs into the existing Plan; backend captures identity snapshots without adding Managed/Global sources | default | yes | organization plan materialization tests |
| `list_organization_plans` | `read_only` | main | List durable organization plan summaries | default | no | organization plan query tests |
| `get_organization_plan` | `read_only` | main | Read one durable organization plan summary by ID | default | no | organization plan query tests |
| `query_organization_plan_items` | `read_only` | main | Read organization plan items with a keyset cursor | default | no | organization plan cursor tests |
| `query_organization_plan_groups` | `read_only` | main | Read complete backend-derived organization plan group summaries with a keyset cursor | default | no | organization group projection tests |
| `query_organization_plan_group_items` | `read_only` | main | Read one backend-derived organization plan group with a keyset cursor | default | no | organization group cursor tests |
| `update_organization_plan_decisions` | `main_state_mutation` | main | Persist review decisions with plan and item revision CAS | default | yes | organization plan decision tests |
| `update_organization_plan_group_decision` | `main_state_mutation` | main | Resolve a backend-derived group decision with revision/projection CAS; one-off group folder edits stay within the selected folder and require fresh review | default | yes | organization group decision tests |
| `refresh_organization_plan` | `main_state_mutation` | main | Revalidate plan items against current indexed metadata and previews | default | yes | organization plan refresh tests |
| `cancel_organization_plan` | `main_state_mutation` | main | Cancel a non-terminal plan with revision CAS | default | yes | organization plan state tests |
| `delete_organization_plan` | `main_state_mutation` | main | Delete a confirmed terminal plan with revision CAS | default | yes | organization plan retention tests |
| `analyze_organization_plan_items` | `main_state_mutation` | main | Enqueue legacy managed-scope items, or analyze one explicitly consented one-off Plan source through the configured provider with identity/policy revalidation; metadata only, no automatic root/index registration | default | yes | organization managed-AI adapter tests |
| `get_organization_plan_dry_run` | `read_only` | main | Build a live metadata-only authoritative dry run by plan and item IDs on a background worker | default | no | organization dry-run tests |
| `execute_organization_plan` | `filesystem_mutation` | main | Execute a confirmed non-stale dry run through the existing operation journal | default | yes | organization execution and recovery tests |
| `get_operation_previews_for_scope` | `read_only` | main | Read preview data | default | no | capability allow-list |
| `get_stats_summary` | `read_only` | main | Read statistics | default | no | capability allow-list |
| `get_operation_logs` | `read_only` | main | Read operation history | default | no | command permission contract |
| `get_operation_batch` | `read_only` | main | Read a complete operation batch by batch ID, including recorded expected count and detected completeness | default | no | undo batch integrity tests |
| `get_latest_operation_batch` | `read_only` | main | Read the most recent operation batch independently of the paged history view, including completeness | default | no | undo batch integrity tests |
| `get_operation_logs_by_ids` | `read_only` | main | Read a bounded caller-selected set of operation log rows for explicit Restore revalidation | default | no | operation restore selection tests |
| `get_rule_catalog_state` | `read_only` | main | Read the monotonic Rule Catalog revision | default | no | Rule Repository V2 CAS tests |
| `list_user_rules_v2` | `read_only` | main | Read canonical user rules with per-rule revision/provenance | default | no | Rule Repository V2 tests |
| `create_user_rule_v2` | `main_state_mutation` | main | Canonicalize a renderer draft and create a backend-ID, default-disabled user rule | default | yes | Rule Repository V2 create/CAS tests |
| `update_user_rule_v2` | `main_state_mutation` | main | Update canonical AST under rule/catalog revision CAS | default | yes | Rule Repository V2 update/CAS tests |
| `set_user_rule_enabled_v2` | `main_state_mutation` | main | Independently enable/disable a user rule under rule/catalog CAS | default | yes | toggle separation tests |
| `delete_user_rule_v2` | `main_state_mutation` | main | Confirmed source=user delete under rule/catalog CAS | default | yes | Rule Repository V2 delete tests |
| `execute_rules_for_scope_v2` | `main_state_mutation` | main | Load enabled rules from SQLite and update classification/suggestion metadata in a durable-ID scope | default | yes | backend-authoritative execution tests |
| `get_content_scope_policy` | `read_only` | main | Read the consent policy for one durable File Library root | default | yes | content policy/CAS tests |
| `get_content_catalog_revision` | `read_only` | main | Read the schema34 content catalog revision used by keyset search cursors | default | yes | content catalog/search tests |
| `set_content_scope_policy` | `main_state_mutation` | main | Change one root's content consent and invalidate its artifacts under policy CAS on a background worker | default | yes | content policy/CAS tests |
| `preview_content` | `read_only` | main | Build a bounded, backend-authoritative content preview from durable scope/selection IDs | default | yes | content preview/privacy tests |
| `start_content_run` | `main_state_mutation` | main | Confirm and materialize a bounded local extraction run; source files remain unchanged | default | yes | content run/identity tests |
| `get_content_run` | `read_only` | main | Read one durable content run by opaque ID | default | yes | content lifecycle tests |
| `list_content_runs` | `read_only` | main | List bounded content run projections | default | yes | content paging tests |
| `get_active_content_run_for_file` | `read_only` | main | Find the newest non-terminal durable content run for one file ID and return its run item | default | yes | active-run discovery tests |
| `cancel_content_query` | `main_state_mutation` | main | Cancel one local search by opaque query UUID | default | yes | managed content cancellation tests |
| `cancel_content_run` | `main_state_mutation` | main | Request content run cancellation under run revision CAS | default | yes | content cancellation tests |
| `query_content_run_items` | `read_only` | main | Read content run items with an ordinal keyset cursor | default | yes | content item cursor tests |
| `get_content_artifact` | `read_only` | main | Read bounded content facts by durable file ID | default | yes | artifact identity/privacy tests |
| `query_content_artifacts` | `read_only` | main | Search current managed Content Artifacts with scope IDs and keyset cursor | default | yes | managed content FTS tests |
| `rebuild_content_artifact` | `main_state_mutation` | main | Confirm and rebuild one identity-bound artifact | default | yes | rebuild/stale tests |
| `delete_content_artifact` | `main_state_mutation` | main | Delete one confirmed artifact and its FTS fact on a worker. Leave the source file intact. | default | yes | delete safety tests |
| `purge_content_scope` | `main_state_mutation` | main | Confirmed deletion of content facts/runs for a durable managed scope on a background worker | default | yes | purge/source safety tests |
| `understand_content_artifacts` | `main_state_mutation` | main | Confirmed, sequential provider understanding for at most 20 current artifacts; payload is bounded text only | default | yes | provider privacy/envelope tests |
| `create_rule_proposal` | `main_state_mutation` | main | Persist a draft, claim one interactive generation owner and store only validated canonical output | default | yes | proposal lifecycle/AI boundary tests |
| `regenerate_rule_proposal` | `main_state_mutation` | main | Regenerate an eligible proposal under revision/target CAS | default | yes | owner/cancel/latest-wins tests |
| `get_rule_proposal` | `read_only` | main | Read one durable proposal by opaque ID | default | yes | lifecycle and Search denial tests |
| `list_rule_proposals` | `read_only` | main | Read a bounded keyset proposal page | default | yes | proposal paging/retention tests |
| `cancel_rule_proposal` | `main_state_mutation` | main | Cancel an eligible proposal and signal its process-local request owner | default | yes | cancel/late-response tests |
| `delete_rule_proposal` | `main_state_mutation` | main | Delete only a confirmed terminal proposal under revision CAS | default | yes | terminal retention tests |
| `replace_rule_proposal_candidate` | `main_state_mutation` | main | Recanonicalize, revalidate and refingerprint a manually edited candidate | default | yes | correction/stale-preview tests |
| `preview_rule_proposal` | `read_only` | main | Compute bounded metadata-only exact/deferred impact in a managed scope on a background worker | default | yes | impact truthfulness tests |
| `resolve_rule_proposal_exact_impact` | `read_only` | main | Resolve an opaque bound impact token to an exact count on a background worker | default | yes | token/stale tests |
| `apply_rule_proposal` | `main_state_mutation` | main | Atomically apply an exact, confirmed proposal as a disabled user rule on a background worker | default | yes | Apply CAS/atomicity/no-file-mutation tests |
| `get_settings` | `read_only` | main/search | Read app settings on a background worker | default/search-window | no | capability allow-list |
| `save_settings` | `main_state_mutation` | main | Write settings and watcher state on a background worker | default | yes | command permission contract |
| `get_ai_settings` | `read_only` | main | Read AI metadata | default | no | command permission contract |
| `get_ai_feature_readiness` | `read_only` | main | Read the current provider, Managed AI scope and Cleanup readiness projection | default | no | readiness projection contract |
| `save_ai_settings` | `credential_mutation` | main | Credential store plus metadata | default | yes | credential transaction tests |
| `list_ai_provider_presets` | `read_only` | main | Read static presets | default | no | command permission contract |
| `list_ai_models` | `read_only` | main | Model list GET only. Automatic requests require enabled, saved, same-origin settings or local Ollama. No file contents. | default | no | model discovery tests |
| `test_ai_provider_connection` | `read_only` | main | Network request, no persistence | default | no | redirect tests |
| `list_ai_request_traces` | `read_only` | main | Read in-memory diagnostics | default | no | trace redaction tests |
| `clear_ai_request_traces` | `main_state_mutation` | main | Clear in-memory diagnostics | default | yes | trace lifecycle tests |
| `export_ai_request_traces` | `read_only` | main | Export in-memory diagnostics | default | no | trace redaction tests |
| `classify_files_with_ai` | `main_state_mutation` | main | Request Managed AI admission only | default | yes | command permission contract |
| `classify_selected_files_with_ai` | `main_state_mutation` | main | Request Managed AI admission only | default | yes | command permission contract |
| `cancel_ai_classification` | `main_state_mutation` | main | Cancel classification job | default | yes | command permission contract |
| `debug_ai_classification_once` | `debug_only` | main/debug | Debug provider request | default (runtime-gated) | yes | release debug gate |
| `get_runtime_capabilities` | `read_only` | main/search | Read feature flags | default/search-window | no | capability allow-list |
| `analyze_cleanup_candidates_with_ai` | `main_state_mutation` | main | Write cleanup suggestions | default | yes | command permission contract |
| `quit_app` | `window_internal` | main | Quit application | default | yes | command permission contract |
| `enter_background` | `window_internal` | main | Save the small last-view session, dispose Main-owned FileWorkspace resources, and destroy Main while the resident process remains active | default | yes | window lifecycle and owner teardown tests |
| `activate_search_result` | `window_internal` | search | Navigate main with a fixed target, global entry ID or the current Search session’s opaque continuation ID | default/search-window | no | capability allow-list + navigation DTO tests |
| `get_search_window_state` | `read_only` | main/search | Hydrate the Rust-owned search-window lifecycle projection | default/search-window | no | lifecycle CAS tests |
| `search_window_ready` | `window_internal` | search | Complete the current showing transition with session/revision CAS | search-window | no | lifecycle CAS tests |
| `resize_search_window` | `window_internal` | search | Serialize session/revision CAS, native resize/center, and revision commit under one Rust operation owner | default/search-window | no | lifecycle CAS/race tests |
| `hide_search_window_command` | `window_internal` | search | Hide search window with session/revision CAS and retryable native-failure rollback | search-window | no | lifecycle CAS/failure tests |
| `mark_main_window_ready` | `window_internal` | main | Publish main renderer readiness | default | yes | navigation readiness tests |
| `acknowledge_main_window_ready` | `window_internal` | main | Acknowledge a Rust-issued nonce. Only an armed continuation can return the current in-memory query and filters once to that Main generation | default | yes | navigation readiness tests |
| `acknowledge_search_navigation` | `window_internal` | main | Confirm applied/rejected navigation with fixed generation/nonce/Search session/revision/outcome DTO; caller generation and armed Rust request must match; no view/path/SQL or execution authority | default | yes | shared Rust handoff and mounted commit tests |
| `get_global_hotkey_status` | `read_only` | main | Read hotkey status | default | no | command permission contract |
| `register_global_search_hotkey` | `main_state_mutation` | main | Register global shortcut | default | yes | command permission contract |
| `check_app_update` | `read_only` | main | Read stable release metadata from the fixed Fylura repository | default | no | command permission contract |
| `install_app_update` | `main_state_mutation` | main | Recheck newer stable release, require native confirmation and verify version-bound signature before install | default | yes | command permission contract |
| `get_windows_file_manager_status` | `read_only` | main | Read per-user Windows folder integration on a background worker | default | no | command permission contract |
| `set_windows_file_manager` | `main_state_mutation` | main | Apply or restore the three fixed current-user Shell entries on a background worker | default | yes | command permission contract |
| `take_windows_folder_request` | `main_state_mutation` | main | Consume a transient Browse navigation request | default | yes | command permission contract |
| `start_managed_scan` | `main_state_mutation` | main | Start durable File Library scan session | default | yes | command permission contract |
| `cancel_scan_run` | `main_state_mutation` | main | Request durable scan run cancellation | default | yes | command permission contract |
| `get_managed_scan_snapshot` | `read_only` | main | Read durable scan session mappings and runs | default | no | command permission contract |
| `get_scan_run` | `read_only` | main | Read durable scan run projection | default | no | command permission contract |
| `list_scan_runs` | `read_only` | main | List durable scan run projections | default | no | command permission contract |
| `list_scan_roots` | `read_only` | main | List durable File Library roots | default | no | command permission contract |
| `get_scan_root_health` | `read_only` | main | Read durable scan root health | default | no | command permission contract |
| `retry_interrupted_scan` | `main_state_mutation` | main | Create a new generation for an interrupted scan | default | yes | command permission contract |
| `scan_directory` | `main_state_mutation` | main | Start filesystem scan and index writes | default | yes | command permission contract |
| `create_scan_job_id` | `read_only` | main | Create opaque job ID | default | no | command permission contract |
| `cancel_scan` | `main_state_mutation` | main | Cancel scan job | default | yes | command permission contract |
| `cancel_dedupe` | `main_state_mutation` | main | Cancel dedupe job | default | yes | command permission contract |
| `start_dedupe_run` | `main_state_mutation` | main | Admit and start a durable managed-scope duplicate run | default | yes | durable dedupe admission tests |
| `retry_dedupe_run` | `main_state_mutation` | main | Create a new attempt for a terminal durable duplicate run | default | yes | durable retry/restart tests |
| `cancel_dedupe_run` | `main_state_mutation` | main | Request cancellation of a durable duplicate run | default | yes | durable cancellation tests |
| `get_dedupe_run` | `read_only` | main | Read one durable duplicate run | default | no | durable dedupe query tests |
| `list_dedupe_runs` | `read_only` | main | List durable duplicate runs | default | no | durable dedupe query tests |
| `get_active_dedupe_run` | `read_only` | main | Read the active durable duplicate run | default | no | durable admission tests |
| `list_duplicate_groups` | `read_only` | main | Read active duplicate groups with a keyset cursor. Optional enabled root limits groups before pagination. | default | no | duplicate group cursor tests |
| `get_duplicate_group` | `read_only` | main | Read one duplicate group | default | no | duplicate group query tests |
| `list_duplicate_group_members` | `read_only` | main | Read the members of one duplicate group | default | no | duplicate group query tests |
| `get_file_duplicate_membership` | `read_only` | main | Read duplicate groups containing one file | default | no | duplicate membership query tests |
| `list_analysis_detectors` | `read_only` | main | Read the fixed analysis detector registry | default | no | analysis contract tests |
| `start_analysis_run` | `main_state_mutation` | main | Admit and start a durable analysis run | default | yes | analysis admission tests |
| `cancel_analysis_run` | `main_state_mutation` | main | Request durable analysis cancellation | default | yes | analysis cancellation tests |
| `retry_analysis_run` | `main_state_mutation` | main | Create a new analysis request attempt | default | yes | analysis retry tests |
| `get_analysis_run` | `read_only` | main | Read one durable analysis run and its optional revision-bound, session-only logical usage projection | default | no | analysis query tests |
| `get_active_analysis_run` | `read_only` | main | Read the active analysis run | default | no | analysis admission tests |
| `list_analysis_runs` | `read_only` | main | List durable analysis run history | default | no | analysis query tests |
| `list_analysis_run_detectors` | `read_only` | main | Read detector progress for a run | default | no | detector lifecycle tests |
| `list_analysis_findings` | `read_only` | main | Read typed Finding pages; approved Cleanup scopes include complete groups and Run revision | default | no | finding cursor tests |
| `get_analysis_finding` | `read_only` | main | Read one finding and its decision projection | default | no | finding detail tests |
| `list_analysis_finding_evidence` | `read_only` | main | Read typed finding evidence | default | no | evidence tests |
| `get_dedupe_authority` | `read_only` | main | Read the global duplicate authority watermark | default | no | authority tests |
| `set_analysis_finding_decision` | `main_state_mutation` | main | Persist a triage decision with CAS | default | yes | decision tests |
| `revalidate_analysis_finding` | `main_state_mutation` | main | Revalidate a finding identity and stale state | default | yes | cleanup safety tests |
| `reveal_in_folder` | `read_only` | main | Reveal an absolute path from the main window, restricted to drive paths on Windows | default | no | command permission contract |
| `get_operation_previews_by_file_ids` | `read_only` | main | Read operation previews for exact File Library file IDs | default | no | operation queue exact-selection tests |
| `get_manual_move_operation_preview` | `read_only` | main | Preview an explicit file-ID/destination/basename same-volume move without filesystem mutation | default | no | manual move authority tests |
| `get_manual_rename_operation_preview` | `read_only` | main | Preview an explicit file-ID/basename rename without filesystem mutation | default | no | manual rename authority tests |
| `get_manual_rename_operation_previews` | `read_only` | main | Preview up to 500 explicitly chosen basenames with parent identity and conflict checks | default | no | manual rename authority tests |
| `get_permanent_delete_operation_preview` | `read_only` | main | Build a backend-authoritative Permanent Delete preview for one current File Library file; never executes deletion | default | no | R-FL-01 T10-T12 tests |
| `get_operation_previews_for_selection` | `read_only` | main | Read operation previews for an authoritative File Library selection | default | no | operation queue selection tests |
| `execute_moves` | `filesystem_mutation` | main | Move/rename files with optional materialization operationOwner for cancellation only | default | yes | filesystem safety tests |
| `materialize_provider_preview` | `filesystem_mutation` | main | Explicitly download provider/iCloud bytes for an authoritative preview with optional cancellation owner and no renderer path | default | yes | provider materialization contract tests |
| `restore_moves` | `filesystem_mutation` | main | Restore files | default | yes | identity/restore tests |
| `resolve_operation_recovery` | `filesystem_mutation` | main | Resolve a manual-review recovery object through the existing operation journal | default | yes | recovery action tests |
| `cancel_operations` | `main_state_mutation` | main | Cancel a file operation, scoped by operationOwner across materialization when supplied | default | yes | command permission contract |
| `start_storage_cleanup_scan` | `main_state_mutation` | main | Start cleanup analysis | default | yes | cleanup state tests |
| `get_storage_cleanup_scan_status` | `read_only` | main | Read cleanup status | default | no | capability allow-list |
| `get_storage_cleanup_candidate_page` | `read_only` | main | Read cleanup candidates | default | no | capability allow-list |
| `cancel_storage_cleanup_scan` | `main_state_mutation` | main | Cancel cleanup scan | default | yes | cleanup cancel tests |
| `reveal_storage_candidate` | `read_only` | main | Reveal a storage candidate from the main window with the same path validation as reveal_in_folder | default | no | command permission contract |
| `preview_cleanup_candidates` | `read_only` | main | Build cleanup preview | default | no | preview tests |
| `preview_cleanup_operations` | `read_only` | main | Preview qualified and refused Finding selections for app-owned Safe Trash | default | no | preview tests |
| `move_cleanup_candidates_to_safe_trash` | `filesystem_mutation` | main | Revalidate selections, journal Safe Trash and return Finding-bound outcomes/batch | default | yes | cleanup safety tests |
| `list_cleanup_trash_batches` | `read_only` | main | Read Safe Trash journal | default | no | command permission contract |
| `preview_restore_cleanup_trash` | `read_only` | main | Build restore preview | default | no | restore tests |
| `restore_cleanup_trash_items` | `filesystem_mutation` | main | Restore Safe Trash items | default | yes | restore identity tests |
| `cancel_cleanup_restore` | `main_state_mutation` | main | Cancel restore job | default | yes | command permission contract |

The search capability intentionally contains no settings save, credential, rule write, scan, cleanup, file operation, restore, or debug permission. The runtime check remains defense in depth for mutation commands; capability denial is not treated as the only boundary.

## Phase 5 renderer contracts

The existing managed detail response can carry an optional `organizationAdvice` projection after backend validation. The indexed fields keep their Query V2 meaning. Advice grants no mutation rights. Main continues to pass preview references and transfer tickets to the existing commands. Search Window retains ID-only activation.

Thumbnail and preview asset decoders share bounded frame slicing. Each checks its own framing and errors. The change introduces no new command, grant, fallback to mock on native error or change to the Search Window capability.

## Search navigation DTO boundary

`activate_search_result` accepts `sessionId`, `expectedRevision`, `view`, `fileId`, and an optional `settingsTarget`. The target is a Rust-deserialized fixed enum (`search-scope`, `global-index`, `appearance`, or `ai`); arbitrary DOM selectors, paths, command IDs, and native commands are rejected. The emitted `search-main-ready-request` and `search-navigate` payloads carry the nonce plus the optional session/revision context and the same fixed target. Both event payloads bind Main generation as well as nonce and Search session/revision. Main requires the current view to match its readiness snapshot. For non-null `fileId`, selected ID, Library selection identity and focused ID must also match; file-less commands ignore unrelated selection projection churn. An illegal fixed target, view/file combination or stale binding fails closed. Main sends `acknowledge_search_navigation` only with the armed fixed binding and an explicit applied/rejected outcome; a positive outcome follows synchronous navigation/selection mutation and mounted React commit. Rust revalidates the original Search session/revision/visible phase after readiness ACK before navigation emission, then waits at most three seconds for the commit ACK and revalidates before scoped hide using the original session/revision. Rejection, timeout, stale Main or changed Search returns an error without hiding Search. Search receives no new permission; the ACK has no Rule, filesystem or navigation-target authority.

The browser mock validates the same target field but performs no native window or navigation mutation. Search-window resize/show/hide native side effects are serialized by one Rust lifecycle operation owner, and a native failure restores the prior durable phase for retry.

### Continue a standalone search in Main

Only a visible Search session receives a `continuationId` for its latest
accepted query. A new query or hiding Search clears that in-memory record.
`activate_search_result` accepts the ID on the Library route with no file,
global entry or Settings target. Neither activation nor navigation events
carry query text, filter values or paths. Only the matching Main generation
can receive the query and filters once via its armed readiness nonce. Main
checks the session, revision, nonce, deadline and token before mounting
Spotlight. Main starts a fresh first page under current source permissions.
Search remains open if Main cannot commit. Browser mocks reject this native
handoff. The window capability lists are unchanged.

### U1-S1 Global Search parent handoff

`activate_search_result` accepts an optional `globalEntryId` only with the
Library route and no managed `fileId` or Settings target. The existing
session/revision/generation/nonce handshake and three-second commit ACK remain
in force. Search has no Browse permission. Main resolves the ID through
`file_workspace_browse_open` with optional `globalEntryId`. Renderer routing and
display hints are ignored for this intent. The backend reuses Global Index
open/reveal revalidation and BrowseService admission/enumeration. Only fresh
opaque refs and a display-only search focus result are returned. The initial
root query or its first sorted/filtered replacement may continue that lookup
on its existing cursor. A match requires fresh source and native object checks
and a ref on the current page. Path-only hits open the parent without selection.
Page release ignores the echoed focus result.
Main checks the original visible Search revision and expiry before publication.
Rejected or timed-out admission disposes the candidate session. No scan, index,
managed identity or mutation authority is granted. Standalone query edits pause
while this bounded handoff is pending; Escape still cancels the Search session.

| `global_index_coverage` | `main_state_mutation` | main | Read/preview/CAS-edit Index Scope; preserves explicit source authorization and user metadata | default | yes | Index Scope tests |
