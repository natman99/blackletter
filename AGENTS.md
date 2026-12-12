Write ergonomic 2024 Rust. No unsafe.

Test behavior and verify against SRD and PHB.

Tests should not rely on external state-- single use probes are fine but never let anything accessing a project-external file touch the git history.

Blackletter uses strict 2014 D&D 5e rules - Do not implement behavior and logic using 2024 rules.

The recurring workflows live in `skills/` at the repo root (build suite, CLI,
corpus packs, house rules, MCP server, wiki DSL, rule verification). Load the
matching one before doing that kind of work instead of re-deriving the commands.
`.agents/skills` is a symlink to `skills/` so agent CLIs that follow the
cross-tool convention find them. Scratch build output lives in `scratch/`
(gitignored) — never commit sheets or probe dumps to the repo root.

