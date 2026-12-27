# Local single-instance dependency patch

Upstream `tauri-plugin-single-instance` 2.4.5 from crates.io, Apache-2.0 OR MIT.
The packaged crate SHA-256 is
`db817fe9295e19b7d8357e900af31edb93703dd9fb6de524b007b47b6afc63b0`.

Upstream requires zbus 5 on Linux. The fix for
[RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html)
requires zbus 6.9 or later. Only the Linux dependency and its D-Bus calls
are adapted, using the zbus 6 builder and `block_on` in the synchronous
plugin hooks. The Windows and macOS sources are unchanged.

Remove this directory and the crates.io patch when the upstream plugin
resolves a patched zbus. Refresh the app lockfile, check the Linux dependency
tree, run the Rust audit and verify single-instance activation again.
