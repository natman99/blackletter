//! Currency, gems, and the transaction ledger (purse design, 2026-12-13).
//!
//! SRD 2014 coinage (PHB 2014 p.15): `1 pp = 10 gp = 2 ep = 10 sp = 100 cp`.
//! Coins are stored as ACTUAL coins, never a gp float: "3 gp 14 sp" is 3
//! gp and 14 sp, because coins you find are coins you have. All
//! arithmetic runs through `total_cp` — copper is the common
//! denominator, integers only, no floats anywhere in the ledger.

/// One denomination, ordered ascending by value (derive Ord relies on
/// the variant order: Cp < Sp < Ep < Gp < Pp).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Coin {
    #[default]
    Cp,
    Sp,
    Ep,
    Gp,
    Pp,
}

impl Coin {
    pub const ASC: [Coin; 5] = [Coin::Cp, Coin::Sp, Coin::Ep, Coin::Gp, Coin::Pp];
    pub const DESC: [Coin; 5] = [Coin::Pp, Coin::Gp, Coin::Ep, Coin::Sp, Coin::Cp];

    #[must_use]
    pub fn cp_value(self) -> i64 {
        match self {
            Self::Cp => 1,
            Self::Sp => 10,
            Self::Ep => 50,
            Self::Gp => 100,
            Self::Pp => 1000,
        }
    }

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Cp => "cp",
            Self::Sp => "sp",
            Self::Ep => "ep",
            Self::Gp => "gp",
            Self::Pp => "pp",
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Cp => "Copper",
            Self::Sp => "Silver",
            Self::Ep => "Electrum",
            Self::Gp => "Gold",
            Self::Pp => "Platinum",
        }
    }

    /// What one coin breaks into when you make change (PHB 2014
    /// p.15). Breaking gold yields silver (the common split), not
    /// electrum; electrum breaks to silver.
    #[must_use]
    pub fn breaks_into(self) -> Option<(Coin, i64)> {
        match self {
            Self::Cp => None,
            Self::Sp => Some((Self::Cp, 10)),
            Self::Ep => Some((Self::Sp, 5)),
            Self::Gp => Some((Self::Sp, 10)),
            Self::Pp => Some((Self::Gp, 10)),
        }
    }

    /// Consolidation target and ratio. Skips electrum (10 sp -> 1 gp,
    /// not 2 ep): electrum only appears when the table hands it out.
    #[must_use]
    pub fn consolidates_into(self) -> Option<(Coin, i64)> {
        match self {
            Self::Cp => Some((Self::Sp, 10)),
            Self::Sp => Some((Self::Gp, 10)),
            Self::Ep => Some((Self::Gp, 2)),
            Self::Gp => Some((Self::Pp, 10)),
            Self::Pp => None,
        }
    }
}

/// A gem, trade bar, or art object: liquid wealth that is not coin
/// (PHB 2014 treasure). Value in cp so fractional-gp objects (25 sp
/// trinkets) stay exact.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Treasure {
    pub name: String,
    pub qty: i64,
    pub value_cp: i64,
}

/// One purse transaction, newest last (capped by `Purse::push_ledger`).
/// `delta_cp` 0 marks a conversion (make change / consolidate).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LedgerEntry {
    pub delta_cp: i64,
    pub note: String,
}

const LEDGER_CAP: usize = 12;

/// What a payment handed over and what came back as change.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Payment {
    pub given: Vec<(Coin, i64)>,
    pub change: Vec<(Coin, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PurseError {
    Insufficient { need_cp: i64, have_cp: i64 },
    NoCoinToBreak,
    NothingToBreak,
    EmptyStack,
}

impl std::fmt::Display for PurseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Insufficient { need_cp, have_cp } => {
                write!(f, "cannot pay {need_cp} cp (purse holds {have_cp} cp)")
            }
            Self::NoCoinToBreak => write!(f, "no coin large enough to break"),
            Self::NothingToBreak => write!(f, "copper cannot be broken"),
            Self::EmptyStack => write!(f, "no coins of that denomination"),
        }
    }
}

impl std::error::Error for PurseError {}

/// The purse: coin counts per denomination, gems/art objects, and the
/// last transactions.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct Purse {
    pub cp: i64,
    pub sp: i64,
    pub ep: i64,
    pub gp: i64,
    pub pp: i64,
    #[cfg_attr(feature = "serde", serde(default))]
    pub treasures: Vec<Treasure>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub ledger: Vec<LedgerEntry>,
}

impl Purse {
    /// A purse of plain gold (background starting wealth, legacy saves).
    #[must_use]
    pub fn from_gold(gp: i64) -> Self {
        Self {
            gp: gp.max(0),
            ..Default::default()
        }
    }

    #[must_use]
    pub fn count(&self, c: Coin) -> i64 {
        match c {
            Coin::Cp => self.cp,
            Coin::Sp => self.sp,
            Coin::Ep => self.ep,
            Coin::Gp => self.gp,
            Coin::Pp => self.pp,
        }
    }

    pub fn set_count(&mut self, c: Coin, n: i64) {
        let n = n.max(0);
        match c {
            Coin::Cp => self.cp = n,
            Coin::Sp => self.sp = n,
            Coin::Ep => self.ep = n,
            Coin::Gp => self.gp = n,
            Coin::Pp => self.pp = n,
        }
    }

    /// Nudge one denomination (GM handout, +/- rows). Coins never go
    /// negative; a negative nudge clamps at 0.
    pub fn add(&mut self, c: Coin, n: i64, note: &str) {
        if n == 0 {
            return;
        }
        let before = self.count(c);
        self.set_count(c, before + n);
        let applied = self.count(c) - before;
        if applied != 0 {
            self.push_ledger(
                applied * c.cp_value(),
                &format!("{note} {} {}", applied.abs(), c.label()),
            );
        }
    }

    #[must_use]
    pub fn total_cp(&self) -> i64 {
        Coin::ASC
            .iter()
            .map(|c| self.count(*c) * c.cp_value())
            .sum()
    }

    /// Physical coins carried (PHB: 50 coins = 1 lb).
    #[must_use]
    pub fn coin_count(&self) -> i64 {
        Coin::ASC.iter().map(|c| self.count(*c)).sum()
    }

    #[must_use]
    pub fn weight_lb(&self) -> f64 {
        self.coin_count() as f64 / 50.0
    }

    /// "4 pp 92 gp 145 sp 195 cp", zero denominations skipped;
    /// "empty" when there is nothing.
    #[must_use]
    pub fn display(&self) -> String {
        let parts: Vec<String> = Coin::DESC
            .iter()
            .filter(|c| self.count(**c) > 0)
            .map(|c| format!("{} {}", self.count(*c), c.label()))
            .collect();
        if parts.is_empty() {
            "empty".to_string()
        } else {
            parts.join(" ")
        }
    }

    /// Pay `amount` cp with SMART change (user ruling 2026-12-13):
    /// withdraw greedily from the largest coin that fits the debt; if
    /// the remainder cannot be made exactly, break the SMALLEST coin
    /// that covers it and take change in the largest denominations
    /// that fit (1 gp for a 1 sp club leaves 9 sp, not 90 cp). Change
    /// never comes out in electrum.
    ///
    /// The purse is unchanged on error.
    pub fn pay_cp(&mut self, amount: i64, note: &str) -> Result<Payment, PurseError> {
        if amount <= 0 {
            return Ok(Payment::default());
        }
        let total = self.total_cp();
        if total < amount {
            return Err(PurseError::Insufficient {
                need_cp: amount,
                have_cp: total,
            });
        }
        let mut payment = Payment::default();
        let mut debt = amount;
        // Greedy: largest coins that fit the debt, no breaking yet.
        for c in Coin::DESC {
            let val = c.cp_value();
            let take = self.count(c).min(debt / val);
            if take > 0 {
                self.set_count(c, self.count(c) - take);
                payment.given.push((c, take));
                debt -= take * val;
            }
        }
        if debt > 0 {
            // Break the smallest held coin that covers the remainder.
            let breaker = Coin::ASC
                .into_iter()
                .find(|c| self.count(*c) > 0 && c.cp_value() >= debt)
                .ok_or(PurseError::NoCoinToBreak)?;
            // Roll back the greedy withdrawals, then pay with the
            // broken coin plus exact change: simpler and exact.
            for &(c, n) in &payment.given {
                self.set_count(c, self.count(c) + n);
            }
            payment.given.clear();
            payment.change.clear();
            self.set_count(breaker, self.count(breaker) - 1);
            payment.given.push((breaker, 1));
            let mut change = breaker.cp_value() - debt;
            for c in Coin::DESC {
                if c == Coin::Ep {
                    continue;
                }
                let give = change / c.cp_value();
                if give > 0 {
                    self.set_count(c, self.count(c) + give);
                    payment.change.push((c, give));
                    change -= give * c.cp_value();
                }
            }
            debug_assert_eq!(change, 0, "change must bottom out in cp");
        }
        self.push_ledger(-amount, note);
        Ok(payment)
    }

    /// Break one coin down a step (the coinage ritual).
    pub fn break_down(&mut self, c: Coin) -> Result<(), PurseError> {
        let (into, n) = c.breaks_into().ok_or(PurseError::NothingToBreak)?;
        if self.count(c) == 0 {
            return Err(PurseError::EmptyStack);
        }
        self.set_count(c, self.count(c) - 1);
        self.set_count(into, self.count(into) + n);
        self.push_ledger(
            0,
            &format!("Broke 1 {} into {n} {}", c.label(), into.label()),
        );
        Ok(())
    }

    /// Consolidate every full stack upward (145 sp -> 14 gp + 5 sp),
    /// one ledger line. Returns the cp value moved (0 = nothing to do).
    pub fn consolidate_all(&mut self) -> i64 {
        let mut moved = 0;
        for c in Coin::ASC {
            let Some((up, ratio)) = c.consolidates_into() else {
                continue;
            };
            let stacks = self.count(c) / ratio;
            if stacks > 0 {
                self.set_count(c, self.count(c) - stacks * ratio);
                self.set_count(up, self.count(up) + stacks);
                moved += stacks * ratio * c.cp_value();
            }
        }
        if moved > 0 {
            self.push_ledger(0, &format!("Consolidated to {}", self.display()));
        }
        moved
    }

    pub fn add_treasure(&mut self, name: &str, qty: i64, value_cp: i64) {
        if let Some(t) = self.treasures.iter_mut().find(|t| t.name == name) {
            t.qty = (t.qty + qty).max(0);
            if t.qty == 0 {
                self.treasures.retain(|t| t.name != name);
            }
        } else if qty > 0 && !name.is_empty() {
            self.treasures.push(Treasure {
                name: name.to_string(),
                qty,
                value_cp: value_cp.max(0),
            });
        }
    }

    /// Sell one unit: credits its value (whole gp when it divides,
    /// copper otherwise) and logs it. Returns the credited cp.
    pub fn sell_treasure(&mut self, index: usize) -> Option<i64> {
        let t = self.treasures.get(index)?.clone();
        if t.qty <= 0 {
            return None;
        }
        self.treasures[index].qty -= 1;
        if self.treasures[index].qty == 0 {
            self.treasures.remove(index);
        }
        if t.value_cp % 100 == 0 {
            self.gp += t.value_cp / 100;
        } else {
            self.cp += t.value_cp;
        }
        self.push_ledger(t.value_cp, &format!("Sold 1x {}", t.name));
        Some(t.value_cp)
    }

    pub fn push_ledger(&mut self, delta_cp: i64, note: &str) {
        self.ledger.push(LedgerEntry {
            delta_cp,
            note: note.to_string(),
        });
        if self.ledger.len() > LEDGER_CAP {
            self.ledger.remove(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srd_exchange_rates() {
        assert_eq!(Coin::Pp.cp_value(), 10 * Coin::Gp.cp_value());
        assert_eq!(Coin::Gp.cp_value(), 2 * Coin::Ep.cp_value());
        assert_eq!(Coin::Gp.cp_value(), 10 * Coin::Sp.cp_value());
        assert_eq!(Coin::Gp.cp_value(), 100 * Coin::Cp.cp_value());
    }

    #[test]
    fn smart_change_pays_from_smallest_coins_first() {
        // A 1 sp club with only a gp: break it, change in silver.
        let mut p = Purse::from_gold(1);
        let pay = p.pay_cp(10, "1 sp club").expect("affordable");
        assert_eq!(p.gp, 0);
        assert_eq!(p.sp, 9, "smart change: 9 sp, not 90 cp");
        assert_eq!(pay.given, vec![(Coin::Gp, 1)]);
        assert_eq!(pay.change, vec![(Coin::Sp, 9)]);
    }

    #[test]
    fn greedy_avoids_breaking_coins() {
        let mut p = Purse {
            gp: 1,
            sp: 3,
            ..Default::default()
        };
        p.pay_cp(20, "2 sp").expect("affordable");
        assert_eq!(p.gp, 1, "the gp stays whole");
        assert_eq!(p.sp, 1);
    }

    #[test]
    fn breaking_a_platinum_for_gold_change() {
        let mut p = Purse {
            pp: 1,
            ..Default::default()
        };
        p.pay_cp(500, "5 gp room").expect("affordable");
        assert_eq!(p.pp, 0);
        assert_eq!(p.gp, 5, "change in the largest coins that fit");
    }

    #[test]
    fn insufficient_leaves_the_purse_untouched() {
        let mut p = Purse {
            gp: 1,
            ..Default::default()
        };
        let before = p.clone();
        assert!(matches!(
            p.pay_cp(150, "1.5 gp"),
            Err(PurseError::Insufficient { .. })
        ));
        assert_eq!(p, before);
    }

    #[test]
    fn consolidate_skips_electrum_stacks() {
        let mut p = Purse {
            sp: 145,
            cp: 25,
            ep: 4,
            ..Default::default()
        };
        p.consolidate_all();
        // 25 cp -> 2 sp; 147 sp -> 14 gp + 7 sp; 4 ep -> 2 gp;
        // 16 gp -> 1 pp + 6 gp. Full cascade, value preserved.
        assert_eq!(p.pp, 1);
        assert_eq!(p.gp, 6);
        assert_eq!(p.ep, 0, "electrum consolidates up, never spawns");
        assert_eq!(p.sp, 7);
        assert_eq!(p.cp, 5);
        assert_eq!(p.total_cp(), 145 * 10 + 25 + 4 * 50);
    }

    #[test]
    fn break_down_one_step() {
        let mut p = Purse::from_gold(2);
        p.break_down(Coin::Gp).expect("has gp");
        assert_eq!(p.gp, 1);
        assert_eq!(p.sp, 10);
        assert_eq!(
            p.total_cp(),
            200,
            "breaking never creates or destroys value"
        );
    }

    #[test]
    fn selling_gems_credits_exact_value() {
        let mut p = Purse::default();
        p.add_treasure("Bloodstone", 2, 50 * 100);
        assert_eq!(p.sell_treasure(0), Some(5000));
        assert_eq!(p.gp, 50);
        assert_eq!(p.treasures.len(), 1);
        assert_eq!(p.ledger.last().unwrap().note, "Sold 1x Bloodstone");
    }

    #[test]
    fn coin_weight_is_fifty_per_pound() {
        let p = Purse {
            gp: 100,
            sp: 50,
            ..Default::default()
        };
        assert_eq!(p.coin_count(), 150);
        assert!((p.weight_lb() - 3.0).abs() < f64::EPSILON);
    }

    #[test]
    fn ledger_caps_and_marks_conversions() {
        let mut p = Purse::from_gold(100);
        for i in 0..20 {
            p.push_ledger(-1, &format!("spend {i}"));
        }
        assert_eq!(p.ledger.len(), LEDGER_CAP);
        assert_eq!(p.ledger.last().unwrap().note, "spend 19");
    }
}
