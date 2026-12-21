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
<!-- /calmw:section:forms -->

<!-- calmw:section:tests -->
## 🧪 Human Smoke Tests
<!-- /calmw:section:tests -->
