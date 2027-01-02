use super::{Class, Id, Limits, ObjectId, ObjectType, Record, read_binding};
use mf_types::records::{
    CheckResult, Claim, ProofReceipt, ReadDeclaration, ReadHandle, Subject, Use,
};

/// Trusted challenge and definition identities from the current request.
/// The original proof belongs to the evidence, not the theorem lookup key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProofTarget {
    pub theorem: String,
    pub challenge: Id,
    pub definition_closure: Id,
    pub toolchain: Id,
}

/// JOIN: the trusted resolver rebuilds the ordered subject, normalized
/// statement and complete dependency closure from the current authorized
/// snapshot. It must decline a partial closure or an unresolved meaning.
/// The defining policy is distinct from the gate for the current action.
#[derive(Clone)]
pub struct Inputs {
    pub subject: Subject,
    pub class: Class,
    pub claim: Claim,
    pub uses: Vec<Use>,
    pub declaration: ReadDeclaration,
    pub reads: ReadHandle,
    pub statement_key: Id,
    pub scope: Id,
    pub policy: Id,
    pub dependencies: Vec<Id>,
    pub producer: Id,
    pub proof: Option<ProofTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub(super) obligation: ObjectId,
    pub(super) class: Class,
    pub(super) claim: Id,
    pub(super) uses: Vec<Id>,
    pub(super) scope: Id,
    pub(super) producer: Id,
    pub(super) tools: Id,
    pub(super) dependencies: Vec<Id>,
    pub(super) proof: Option<ProofTarget>,
    pub(super) statement_key: Id,
    policy: Id,
    reads: ObjectId,
}

fn list(tag: &'static str, values: &[Id]) -> Id {
    let mut r = Record::new(tag);
    for v in values {
        r.field(v);
    }
    *r.finish().as_bytes()
}

impl Inputs {
    pub fn binding(&self, limits: Limits) -> Result<Binding, &'static str> {
        let mut remaining = limits.bytes;
        let depth = limits.depth;
        let mut take = |size: usize| -> Result<(), &'static str> {
            remaining = remaining
                .checked_sub(size)
                .ok_or("Increase the binding budget.")?;
            Ok(())
        };
        take(self.dependencies.len().saturating_mul(32))?;
        if let Some(target) = &self.proof {
            if target.theorem.is_empty() {
                return Err("Name the theorem in the trusted challenge.");
            }
            take(target.theorem.len())?;
        }
        if self.subject.profile != mf_air::se3::PROFILE
            || &self.subject.schema != mf_air::se3::schema()
        {
            return Err("Rebuild the ordered subject with the pinned AIR profile.");
        }
        let subject = self
            .subject
            .encode(remaining, depth)
            .map_err(|_| "Check the subject and its encoding budget.")?;
        remaining -= subject.len();
        if &self.claim.subject != ObjectType::BLOB.id_of(&subject).as_bytes() {
            return Err("Rebuild the claim for the current subject.");
        }
        let bytes = self
            .claim
            .encode(remaining, depth)
            .map_err(|_| "Check the claim and its encoding budget.")?;
        remaining -= bytes.len();
        let claim = *ObjectType::BLOB.id_of(&bytes).as_bytes();
        let mut uses = Vec::new();
        for edge in &self.uses {
            if edge.parent != claim {
                return Err("Rebuild this use for its parent claim.");
            }
            let bytes = edge
                .encode(remaining, depth)
                .map_err(|_| "Check the use and its encoding budget.")?;
            remaining -= bytes.len();
            uses.push(*ObjectType::BLOB.id_of(&bytes).as_bytes());
        }
        let reads = read_binding(&self.declaration, &self.reads, remaining, depth)?;
        // The encoded subject includes the exact semantics level and carrier.
        let mut index = Record::new("obligation/1");
        index.field(Subject::SCHEMA);
        index.field(self.claim.property);
        index.field(self.statement_key);
        index.field(self.claim.subject);
        Ok(Binding {
            obligation: index.finish(),
            class: self.class,
            claim,
            uses,
            reads,
            scope: self.scope,
            policy: self.policy,
            producer: self.producer,
            tools: self.declaration.executable_closure,
            dependencies: self.dependencies.clone(),
            proof: self.proof.clone(),
            statement_key: self.statement_key,
        })
    }
}

impl Binding {
    pub fn obligation_hash(&self) -> ObjectId {
        self.obligation
    }

    fn fields(&self) -> Vec<(&'static str, Id)> {
        let class: &[u8] = match self.class {
            Class::Structural => b"structural",
            Class::Causality => b"causality",
            Class::Equivalence => b"equivalence",
            Class::Numerical => b"numerical",
            Class::SignOff => b"sign-off",
            Class::Gradient => b"gradient",
            Class::Cost => b"cost",
        };
        let mut fields = vec![
            ("class", *ObjectType::BLOB.id_of(class).as_bytes()),
            ("obligation", *self.obligation.as_bytes()),
            ("claim", self.claim),
            ("statement_key", self.statement_key),
            ("uses", list("uses/1", &self.uses)),
            ("scope", self.scope),
            ("policy", self.policy),
            ("producer", self.producer),
            ("tools", self.tools),
            ("dependencies", list("dependencies/1", &self.dependencies)),
            ("reads", *self.reads.as_bytes()),
        ];
        if let Some(t) = &self.proof {
            fields.extend([
                (
                    "theorem",
                    *ObjectType::BLOB.id_of(t.theorem.as_bytes()).as_bytes(),
                ),
                ("challenge", t.challenge),
                ("definition_closure", t.definition_closure),
                ("toolchain", t.toolchain),
            ]);
        }
        fields
    }

    pub fn id(&self) -> ObjectId {
        let mut r = Record::new("verification-binding/1");
        for schema in [
            Claim::SCHEMA,
            Use::SCHEMA,
            ReadDeclaration::SCHEMA,
            ReadHandle::SCHEMA,
            ProofReceipt::SCHEMA,
        ] {
            r.field(schema);
        }
        for (field, value) in self.fields() {
            r.field(field);
            r.field(value);
        }
        r.finish()
    }

    /// Within this request, a second producer can contradict the same
    /// proposition without having the same toolchain or proof artifact.
    pub(super) fn same_claim(&self, other: &Self) -> bool {
        self.obligation == other.obligation
            && self.claim == other.claim
            && self.class == other.class
            && self.scope == other.scope
            && self.policy == other.policy
            && self.uses == other.uses
    }

    pub(super) fn differences(&self, other: &Self) -> Vec<&'static str> {
        let a = self.fields();
        let b = other.fields();
        a.iter()
            .filter(|pair| !b.contains(pair))
            .map(|(name, _)| *name)
            .chain(
                b.iter()
                    .filter(|pair| !a.contains(pair))
                    .map(|(name, _)| *name),
            )
            .collect()
    }
}

impl Binding {
    pub(super) fn check(
        &self,
        answer: &super::Answer,
        proof: Option<&ProofReceipt>,
    ) -> Result<(), &'static str> {
        if answer.claim != self.claim
            || answer.uses != self.uses
            || answer.scope != self.scope
            || answer.dependencies != self.dependencies
            || answer.producer != self.producer
            || answer.tool_closure != self.tools
        {
            return Err("The answer belongs to another request. Recompute it.");
        }
        match (&self.proof, proof) {
            (None, None) if answer.challenge.is_none() && answer.solution.is_none() => Ok(()),
            (Some(target), Some(p))
                if p.obligation_hash == *self.obligation.as_bytes()
                    && p.binding == *self.id().as_bytes()
                    && p.theorem == target.theorem
                    && p.statement_key == self.statement_key
                    && p.toolchain == target.toolchain
                    && p.claim == self.claim
                    && p.challenge == target.challenge
                    && p.definition_closure == target.definition_closure
                    && Some(p.solution) == answer.solution
                    && Some(p.challenge) == answer.challenge
                    && p.evidence.result == answer.result
                    && p.provenance == *Self::provenance(answer, p).as_bytes()
                    && !p.evidence.checkers.is_empty()
                    && p.evidence
                        .checkers
                        .iter()
                        .all(|c| c.ok && c.claim == self.claim) =>
            {
                Ok(())
            }
            _ => Err("Reopen the proof for this statement, challenge and checker run."),
        }
    }

    /// Bind the original proof and its producer to the actual checker runs.
    /// A changed proof can never inherit the receipt of an earlier one.
    pub fn provenance(answer: &super::Answer, proof: &ProofReceipt) -> ObjectId {
        let mut r = Record::new("proof-provenance/1");
        r.field(super::Answer::SCHEMA);
        r.field(ProofReceipt::SCHEMA);
        r.field(proof.binding);
        r.field(answer.claim);
        r.field(answer.producer);
        r.field(answer.tool_closure);
        r.field(answer.attempt.to_le_bytes());
        r.field(answer.cost);
        r.field(list("residual-trust/1", &answer.residual_trust.0));
        r.field(proof.solution);
        let (result, detail) = match &proof.evidence.result {
            CheckResult::Proven => ("Proven", ""),
            CheckResult::ConditionallyProven => ("ConditionallyProven", ""),
            CheckResult::EmpiricallyValidated => ("EmpiricallyValidated", ""),
            CheckResult::Inconclusive(why) => ("Inconclusive", why.as_str()),
            CheckResult::Unverified => ("Unverified", ""),
            CheckResult::Disproven => ("Disproven", ""),
            CheckResult::NotApplicable(why) => ("NotApplicable", why.as_str()),
        };
        r.field(result);
        r.field(detail);
        r.field(&proof.evidence.kind);
        r.field(proof.evidence.proof_identity);
        r.field((proof.evidence.axioms.0.len() as u64).to_le_bytes());
        for axiom in &proof.evidence.axioms.0 {
            r.field(axiom);
        }
        r.field(proof.terms);
        r.field(proof.logs);
        r.field(proof.axiom_audit);
        r.field(list("checked-artifacts/1", &proof.checked_artifacts));
        r.field(list("kernels/1", &proof.kernels_accepted.0));
        for check in &proof.evidence.checkers {
            r.field(check.id);
            r.field(check.claim);
            r.field(check.run);
            r.field([u8::from(check.ok)]);
        }
        r.finish()
    }
}
