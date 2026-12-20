use super::antispr::gate_antispr;
use super::links::{gate_antilink, gate_antilink_all, gate_antilink_gc};
use super::media::{gate_antidocument, gate_antimedia, gate_antisticker};
use super::moderation::{
    gate_antibot, gate_mute, gate_muted_member, gate_mutegc, gate_slowmode,
    slowmode_records_timestamp,
};
use super::status::{gate_anti_swgc, gate_antitagsw, gate_hidetag};
use super::text::{gate_anti_custom, gate_anti_judol, gate_anti_phising};
use super::types::{Decision, GateInput, GateOutcome};

pub(super) type GateFn = fn(&GateInput<'_>) -> GateOutcome;

/// One named gate entry. Names make chain order testable independent of
/// function addresses.
#[derive(Clone)]
pub struct Gate {
    pub name: &'static str,
    pub run: GateFn,
}

impl Gate {
    pub const fn new(name: &'static str, run: GateFn) -> Self {
        Self { name, run }
    }
}

/// Rantai gate. Urutan daftar = urutan eksekusi.
pub struct GroupGuard {
    gates: Vec<Gate>,
}

impl GroupGuard {
    pub fn new(gates: Vec<Gate>) -> Self {
        Self { gates }
    }

    /// Gate names in execution order.
    pub fn gate_names(&self) -> Vec<&'static str> {
        self.gates.iter().map(|g| g.name).collect()
    }

    /// Run gates in order; the first gate that returns `Decide` wins.
    pub fn run(&self, input: &GateInput<'_>) -> Decision {
        if !input.caller.is_group || input.caller.is_newsletter {
            return Decision::Allow;
        }
        for gate in &self.gates {
            if let GateOutcome::Decide(d) = (gate.run)(input) {
                return d;
            }
        }
        Decision::Allow
    }
}

/// Default gate chain in execution order.
///
/// Spam and toxic-message gates are not included: spam tracking spans
/// messages and toxic warnings need per-member persistence.
pub fn default_gate_chain() -> GroupGuard {
    GroupGuard::new(vec![
        Gate::new("antispr", gate_antispr),
        Gate::new("antijudol", gate_anti_judol),
        Gate::new("antiphising", gate_anti_phising),
        Gate::new("anticustom", gate_anti_custom),
        Gate::new("antilink", gate_antilink),
        Gate::new("antilinkgc", gate_antilink_gc),
        Gate::new("antilinkall", gate_antilink_all),
        Gate::new("antihidetag", gate_hidetag),
        Gate::new("antitagsw", gate_antitagsw),
        Gate::new("antiswgc", gate_anti_swgc),
        Gate::new("antidocument", gate_antidocument),
        Gate::new("antibot", gate_antibot),
        Gate::new("mute", gate_mute),
        Gate::new("mutedmember", gate_muted_member),
        Gate::new("mutegc", gate_mutegc),
        Gate::new("slowmode", gate_slowmode),
        Gate::new("antisticker", gate_antisticker),
        Gate::new("antimedia", gate_antimedia),
    ])
}

impl GroupGuard {
    /// Like [`Self::run`], also reporting whether the caller should record
    /// the current timestamp for this chat/sender pair.
    pub fn run_with_record(&self, input: &GateInput<'_>) -> (Decision, bool) {
        let (decision, record, _) = self.run_with_record_gate(input);
        (decision, record)
    }

    /// Like [`Self::run_with_record`], also returning the gate that decided.
    pub fn run_with_record_gate(
        &self,
        input: &GateInput<'_>,
    ) -> (Decision, bool, Option<&'static str>) {
        if !input.caller.is_group || input.caller.is_newsletter {
            return (Decision::Allow, false, None);
        }
        for gate in &self.gates {
            if let GateOutcome::Decide(d) = (gate.run)(input) {
                let record = d == Decision::Allow && slowmode_records_timestamp(input);
                return (d, record, Some(gate.name));
            }
        }
        (Decision::Allow, slowmode_records_timestamp(input), None)
    }
}
