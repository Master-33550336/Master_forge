//! The completion event and stored bytes have separate sources. A new
//! reader must be able to reconcile both by logical visit after a stop.
use super::{Authority, Binding, Permission, Reader, Reason, Refused};
use mf_types::{
    ObjectId, ObjectType,
    records::{Capture, Loss, NonEmpty, PredictionMode, PredictionValue},
};

/// JOIN: the commitment service supplies the completed event and durable
/// capture, all calls sharing a target (including this one), and the
/// authorized target copy. It records the release under the current fence.
pub trait Commitments: Authority {
    fn completed(&mut self, binding: &Binding) -> Option<Capture>;
    fn stored(&mut self, key: ObjectId) -> Option<Capture>;
    fn sharing(&mut self, permission: &Permission) -> Option<Vec<Binding>>;
    fn targets(
        &mut self,
        permission: &Permission,
        key: ObjectId,
    ) -> Option<NonEmpty<PredictionValue>>;
}

impl Binding {
    fn matches(&self, c: &Capture) -> bool {
        self.trajectory == c.trajectory
            && self.attempt == c.attempt
            && self.epoch == c.epoch
            && self.generation == c.generation
            && self.visit == c.visit
            && self.lane == c.lane
            && self.inputs == c.inputs
            && self.predecessor == c.predecessor
            && self.targets == c.targets
    }
}

impl Reader {
    fn reconcile(
        &self,
        service: &mut impl Commitments,
        binding: &Binding,
    ) -> Result<ObjectId, Reason> {
        let event = service.completed(binding).ok_or(Reason::Capture)?;
        if !binding.matches(&event) || event.next_states.len() != binding.states {
            return Err(Reason::Capture);
        }
        let bytes = event
            .encode(self.limit, self.depth)
            .map_err(|_| Reason::Capture)?;
        let key = ObjectType::BLOB.id_of(&bytes);
        if service.stored(key).as_ref() != Some(&event) {
            return Err(Reason::Capture);
        }
        Ok(key)
    }

    pub fn loss(
        &self,
        service: &mut impl Commitments,
        permission: &Permission,
        key: ObjectId,
    ) -> Result<Loss, Refused> {
        self.check_loss(service, permission, key).map_err(|why| {
            service.refused(why);
            Refused
        })
    }

    fn check_loss(
        &self,
        service: &mut impl Commitments,
        permission: &Permission,
        key: ObjectId,
    ) -> Result<Loss, Reason> {
        if !service.current(permission) {
            return Err(Reason::Authority);
        }
        let binding = &permission.binding;
        if !permission.valid() || self.reconcile(service, binding)? != key {
            return Err(Reason::Capture);
        }
        if matches!(permission.plan.mode, PredictionMode::O(_)) {
            let sharing = service.sharing(permission).ok_or(Reason::Capture)?;
            if !sharing.contains(binding) {
                return Err(Reason::Capture);
            }
            for other in sharing.iter().filter(|b| *b != binding) {
                if other.trajectory != binding.trajectory
                    || other.attempt != binding.attempt
                    || other.epoch != binding.epoch
                    || other.generation != binding.generation
                {
                    return Err(Reason::Capture);
                }
                self.reconcile(service, other)?;
            }
        }
        if !service.current(permission) {
            return Err(Reason::Authority);
        }
        let loss = Loss {
            capture: *key.as_bytes(),
            target_views: service.targets(permission, key).ok_or(Reason::Target)?,
        };
        let bytes = loss
            .encode(self.limit, self.depth)
            .map_err(|_| Reason::Copy)?;
        let out = Loss::decode(&bytes, self.limit, self.depth).map_err(|_| Reason::Copy)?;
        if !service.current(permission) {
            return Err(Reason::Authority);
        }
        Ok(out)
    }
}
