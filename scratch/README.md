# scratch/ — throwaway, gitignored

Nothing here is a fixture, a spec, or an input to anything. It is debris moved
out of the repo root on 2026-12-12 so the root stays readable.

- `sheets/` — 48 character sheets built by `blackletter_cli build --out` during
  subclass-coverage probes, theorycraft passes, and companion testing. Regenerate
  any of them from a spec; they are outputs, not inputs.
- `logs/` — stale `cargo clippy` dumps (some from before the project was renamed,
  when the crates were `ataxia_*`). Regenerable with `cargo clippy`.

Delete freely. Real regression inputs live in the specs dir with their
`*-expect.json` pins (see `skills/blackletter-build-testing/SKILL.md`), and the
SRD data lives in `srd/2014/en/`.
