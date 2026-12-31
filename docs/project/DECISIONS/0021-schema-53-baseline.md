# ADR-0021 — SQLite Schema 53 and upgrade boundary

Accepted for the isolated stage 3 candidate under the Owner's R11–R15 authorization.
Real database migration, integration and release remain separate Owner decisions.

## Decision

SQLite remains the only durable store. An empty, unversioned database installs the
current schema directly. Versions 1–51 use the retained historical conversions
once, then share the 52→53 transaction. Check the version again under the
write lock and commit the version last. A current database validates without
replaying DDL. Background launches may never upgrade a versioned old database.
Refuse unknown, future, malformed or conflicting sources. Use SQLite transactions,
online backup and WAL recovery. Never substitute a copy of a live main file.

Retire only the exact, unused Schema 42 candidate family. Reject unexpected
objects, experiment data, non-default heads or external dependencies. SQLite
owns FTS shadows. Preserve the active volume revision, rebuild, coverage,
Library identity, managed authorization, recovery and journal authorities.
Index referencing columns before lifting the historical GC size veto. Retain
bounded revalidation and all reference exclusions. Keep FULL journal writes.

## Consequences and exit

New indexes cost space and write time. Measure on disposable fixtures, reserve
upgrade space and keep cancellation and retry. A failed migration rolls back.
An older binary must refuse a committed 53. To revert use a verified pre-upgrade
SQLite snapshot in isolation, reconcile newer writes and recovery work with
the Owner first. Never decrement the version or overwrite a live database.

Retain the historical reader and retirement signature until the Owner confirms
the disposition of every supported older database and a separately verified
recovery route. Require semantic and integrity tests on fresh and migrated
databases. Native power-loss and large-volume qualification remain open.
