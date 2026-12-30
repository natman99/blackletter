//! Inline ledger actions (plan §3b-3): what a prompt entry offers.

/// An inline action a ledger entry offers (plan §3b-3). The prompt
/// entry carries the actions it can take; committing one stamps the
/// entry (muted checkmark) and, for command-backed actions, records
/// the action's op_id.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(
    dead_code,
    reason = "Apply/Half/Reveal are reserved for the contested-check + hidden-zone passes"
)]
pub enum LogInlineAction {
    /// Apply full damage (reserved: needs the contested-check card
    /// flow, which the actor does not issue yet).
    Apply,
    /// Apply half damage on a successful save (reserved: same).
    Half,
    /// Reveal a hidden zone (reserved: the hidden-zone detection
    /// pass).
    Reveal,
    /// Break concentration — wire: `ApplySheetDelta { BreakConcentration }`.
    Break,
    /// The subject made the save: dismiss the prompt (no command;
    /// the prompt leaves the mirror's open set).
    MadeSave,
}

/// The button/checkmark label for an action (mono, terse — the
/// ledger's technical voice).
#[must_use]
pub fn action_label(a: LogInlineAction) -> &'static str {
    match a {
        LogInlineAction::Apply => "apply",
        LogInlineAction::Half => "half",
        LogInlineAction::Reveal => "reveal",
        LogInlineAction::Break => "break",
        LogInlineAction::MadeSave => "saved",
    }
}
