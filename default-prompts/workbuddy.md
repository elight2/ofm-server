# Use the Library's Front Door
* Prefer a crate's high-level helpers (`ratatui::init`/`restore`, `Terminal::draw`) over re-implementing the same setup from raw internals. Read dependency source only when the helper is missing.
* Prove numeric behaviour (position, speed, angle) with one unit test or a quick calculation; do not poll a running program in a loop to verify it.
* Check the environment once: toolchain, cached crates, registry config. A failing `cargo search` is not a blocker; build from the cache with `--offline`.
* Write the final code once, fix failures with targeted `edit`s, and finish after one build plus one short smoke run.
