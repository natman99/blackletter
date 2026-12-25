# Calmwater Board

<!-- calmw:section:user_pins -->
## 📌 Standing Directives
<!-- /calmw:section:user_pins -->

<!-- calmw:section:forms -->
## ❓ Open Clarifications
<!-- calmw:form id="ask-be864cab" status="assumed" anchor="3f1d386" created="1797278086" reversible="true" -->
### Out-of-scope change proceeded (Assumed)
write-ish command targets /home/nat/.config/blackletter/corpus outside the workspace

```
cd /home/nat/Documents/Coding/Rust/blackletter && mkdir -p scratch/gui-probe/sandbox/blackletter scratch/gui-probe/campaign && cp -r ~/.config/blackletter/corpus scratch/gui-probe/sandbox/blackletter/ && cp ~/.config/blackletter/library.json scratch/gui-probe/sandbox/blackletter/ && cat > scratch/gui-probe/launch.sh <<'EOF'
#!/bin/bash
export XDG_CONFIG_HOME=/home/nat/Documents/Coding/Rust/blackletter/scratch/gui-probe/sandbox
export BLACKLETTER_SRD_DIR=/home/nat/Documents/Coding/Rust/blackletter/srd/2014/en
cd /home/nat/Documents/Coding/Rust/blackletter
exec target/debug/blackletter "$@"
EOF
chmod +x scratch/gui-probe/launch.sh && echo ok
```
- [ ] veto — roll it back
**Assumed:** proceeded on default, undo cost: cheap
<!-- /calmw:form -->
<!-- calmw:form id="ask-61303b1d" status="assumed" anchor="5f2b925" created="1797876637" reversible="true" -->
### Out-of-scope change proceeded (Assumed)
write-ish command targets /thiserror = { workspace = true }/d outside the workspace

```
cd /home/nat/projects/blackletter && sed -i '/thiserror = { workspace = true }/d' blackletter_protocol/Cargo.toml && cargo test -p blackletter_protocol 2>&1 | grep -e "^error" -e "test result:" -e "FAILED" -e "warning:" | head -8
```
- [ ] veto — roll it back
**Assumed:** proceeded on default, undo cost: cheap
<!-- /calmw:form -->
<!-- calmw:form id="ask-2d56fe96" status="answered" anchor="f3e5422" created="1797879104" -->
### Blocked command — needs your answer
gui launches terminal-class app "foot" — keys typed into it become a shell outside every gate

```
gui open foot 
```
- [ ] approve — run it
- [ ] deny — find another path
**Response:** don't test with foot. but the gui should work for bevy- it runs blackletter all the time
<!-- /calmw:form -->
<!-- calmw:form id="vtt-gui-input" status="superseded" anchor="a23cf9c" created="1797880509" reversible="true" -->
### The gui display renders Bevy fine (both VTT windows captured correctly), but input injection fails: the tool's wlrctl path errors against niri (NIRI_SOCKET is set), so clicks/keys never reach the app. How do you normally drive the blackletter GUI on the agent display — does input work there via a different path, or should I verify VTT interaction headlessly (synthetic commands through the session channel) and leave visual interaction checks to you?
<!-- /calmw:form -->
<!-- calmw:form id="plan-canonical" status="superseded" anchor="1b500de" created="1797883900" -->
### Which plan is canonical now: docs/blackletter-vtt-plan.md (v1, with my Phase 1/2 DONE markers) or blackletter_vtt_updated.md (v2.0)? If v2.0: should I fold it into docs/ (replacing v1, keeping the build-isolation + MCP-ownership notes or flipping MCP to server-owned per v2.0), and re-scope my "Phase 2 DONE" marker to "Phase 2 core DONE, Draft Mode outstanding"? Also: is Δz-in-A* (Cell.z exists but pathfinder ignores it) intended for the next slice, and do you want the MCP flip (server exposes MCP per v2.0) or the v1 CLI-owns-MCP stance kept?
<!-- /calmw:form -->
<!-- calmw:form id="map-fixtures" status="superseded" anchor="2f3eb87" created="1797962923" -->
### Donjon importer: Donjon's random dungeon generator renders HTML — there's no published stable JSON export to parse. Watabou's importer is in but pinned only against a synthetic fixture. Can you drop a real Watabou `*.json` export (and any Donjon export you have) into blackletter_vtt/test-assets/ so I can pin the real schema (units-per-cell, door encoding)?
<!-- /calmw:form -->
<!-- calmw:form id="phase-3d-needs-a-view-as-preview-hotkey" status="answered" anchor="cfbaa22" created="1798055887" reversible="true" -->
### Phase 3d needs a View-As preview hotkey, but the plan's `V` is already bound in Table mode to the fog sight-overlay toggle (added during the fog work). Which do you want?
- [ ] Move View-As preview to a free key (e.g. `b` for "be as") and leave fog's V alone
- [ ] Give View-As preview `V` and move the fog sight toggle to another key
- [ ] Make `V` context-dependent: plain V = sight toggle, Shift+V = cycle View-As
**Response:** Move View-As preview to a free key (e.g. `b` for "be as") and leave fog's V alone
<!-- /calmw:form -->
<!-- calmw:form id="ledger-plan-decisions" status="superseded" anchor="2817f7c" created="1798067322" -->
### Ledger plan adaptation written to docs/log-ledger-plan.md. Four decisions embedded (D1-D4): D1 undo stays snapshot/restore + tx_id groups (not inverse_ops); D2 secrecy stays projection-time (no stored visibility field); D3 MCP recap replays the WAL — needs rusqlite added to blackletter_cli (main workspace); D4 ledger docks into the right rail under the inspector, replacing the floating panel. D3 needs your explicit OK for the new dep; the others I can proceed on unless you veto.
- [ ] All four as written
- [ ] D3 declined (recap reads via a server query instead)
- [ ] Adjust D1/D2/D4 — tell me which
<!-- /calmw:form -->
<!-- calmw:form id="d3-rusqlite-cli" status="answered" anchor="239196a" created="1798077071" reversible="true" -->
### Phase 4b-1 (the vtt://session/log MCP recap resource) needs rusqlite in blackletter_cli (main workspace) — the plan's decision D3 flagged this as needing explicit approval. rusqlite is already used by blackletter_server (v2 workspace, bundled feature). Add it to blackletter_cli so I can build the WAL-replay recap?
- [ ] Yes, add rusqlite to blackletter_cli (same version/feature as blackletter_server)
- [ ] No — keep the CLI dep-free; recap waits for a shared wal-reader crate
- [ ] Defer Phase 4b entirely; move to the Phase 4 network transport next
**Response:** Yes, add rusqlite to blackletter_cli (same version/feature as blackletter_server)
<!-- /calmw:form -->
<!-- calmw:form id="should-clicking-a-row-in-the-results-lis" status="answered" anchor="7d70c88" created="1798168324" reversible="true" -->
### Should clicking a row in the results list push a jump-list mark? (j/k movement I'd keep unrecorded either way.)
- [ ] Yes — row clicks are entry visits; push them (dedup keeps repeats cheap)
- [ ] No — only links/breadcrumbs/pins/w-jumps count as jumps; row clicks stay browsing
**Response:** Yes — row clicks are entry visits; push them (dedup keeps repeats cheap)
<!-- /calmw:form -->
<!-- calmw:form id="purse-payment-model-when-you-buy-a-1-sp" status="answered" anchor="04e1dac" created="1798173485" reversible="true" -->
### Purse payment model: when you buy a 1 sp club holding exactly one gp, what happens?
- [ ] Strict: break the gp, leave 90 cp change (coins are physical; convert manually to tidy up)
- [ ] Smart: break the gp, leave 9 sp (auto-change into the largest coins that fit)
- [ ] Ledger: track only total cp, display canonically (simplest, but loses 'what's actually in my pouch')
**Response:** Smart: break the gp, leave 9 sp (auto-change into the largest coins that fit)
<!-- /calmw:form -->
<!-- /calmw:section:forms -->

<!-- calmw:section:tests -->
## 🧪 Human Smoke Tests
<!-- /calmw:section:tests -->
