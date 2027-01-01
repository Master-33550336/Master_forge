//! Only the composition root creates project grants. The handler borrows
//! the command for one attempt and cannot get a broker or a reusable grant.
use super::random;
use mf_platform::{
    authority::{Actor, Call, Constraint, Factor, Permit, Policy, Right},
    broker::{Broker, Error, Result},
};
use mf_types::ProjectId;
use mf_wire::service::{Access, Limits, Method};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
pub(super) struct Peer {
    pub(super) principal: u64,
    pub(super) session: u64,
}

impl Peer {
    fn call(self, project: ProjectId, purpose: u64, now: u64) -> Result<Call> {
        Ok(Call {
            actor: Actor {
                principal: self.principal,
                session: self.session,
                audience: project.raw(),
                purpose,
                recipient: self.principal,
                attempt: u64::from_ne_bytes(random().map_err(|_| Error::Unavailable)?),
            },
            grant: u128::from_ne_bytes(random().map_err(|_| Error::Unavailable)?),
            now,
        })
    }
}

pub(super) fn now_ms() -> Result<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| d.as_millis().try_into().ok())
        .ok_or(Error::Unavailable)
}

/// A handler can only use operations offered for this command.
///
/// ```compile_fail,E0616
/// fn escalate(command: &mut mf_daemon::root::Command<'_>) {
///     let _: &mut mf_platform::broker::Broker = command.broker;
/// }
/// ```
pub struct Command<'a> {
    broker: &'a mut Broker,
    call: Call,
    method: Method,
    project: ProjectId,
}

impl Command<'_> {
    pub fn project(&self) -> ProjectId {
        self.project
    }

    pub fn method(&self) -> Method {
        self.method
    }

    fn check(&mut self, now: u64, rights: &[Right]) -> Result<()> {
        if now < self.call.now {
            return Err(Error::Unavailable);
        }
        self.call.now = now;
        for right in rights {
            self.broker.authorize(self.call, *right)?;
        }
        Ok(())
    }
}

pub(super) struct Project {
    broker: Broker,
    id: ProjectId,
    owner: Call,
    revision: u64,
}

impl Project {
    // JOIN: opening OpenFolder / Adopt. Only trusted picker or CLI consent
    // supplies the owner policy and lifetime. No RPC can mint this grant.
    #[cfg_attr(not(test), expect(dead_code, reason = "awaiting folder consent"))]
    pub(super) fn after_consent(
        mut broker: Broker,
        id: ProjectId,
        peer: Peer,
        policy: Policy,
        expires: u64,
        quota: u64,
        now: u64,
    ) -> Result<Self> {
        let revision = policy.revision;
        let owner = peer.call(id, Right::PolicyAdmin as u64, now)?;
        broker.grant(
            owner,
            Permit {
                policy,
                expires,
                quota,
                objects: None,
                parent: None,
            },
        )?;
        Ok(Self {
            broker,
            id,
            owner,
            revision,
        })
    }

    pub(super) fn dispatch<T>(
        &mut self,
        peer: Peer,
        project: ProjectId,
        method: Method,
        limits: Limits,
        clock: impl Fn() -> Result<u64>,
        handler: impl FnOnce(&mut Command<'_>) -> Result<T>,
    ) -> Result<T> {
        if project != self.id || peer.principal != self.owner.actor.principal {
            return Err(Error::NotFound);
        }
        let rights: &[Right] = match method.access() {
            Access::LocalHandshake => return Err(Error::NotFound),
            Access::ProjectRead => &[Right::Read],
            // Replaying an existing receipt also requires read authority.
            Access::CommitIntent => &[Right::WriteNew, Right::Read],
        };
        let now = clock()?;
        if now < self.owner.now {
            return Err(Error::Unavailable);
        }
        let purpose = method.feature().ok_or(Error::NotFound)?;
        let call = peer.call(project, u64::from(purpose), now)?;
        self.broker.grant(
            call,
            Permit {
                policy: Policy {
                    factors: Factor::ALL
                        .into_iter()
                        .map(|f| (f, Constraint::Rights(rights.iter().copied().collect())))
                        .collect(),
                    revision: self.revision,
                    extension: false,
                    campaign: false,
                },
                expires: now
                    .checked_add(u64::from(limits.rpc_ms))
                    .ok_or(Error::Unavailable)?,
                // No byte disclosure. Only project summaries, events and receipts.
                quota: 0,
                objects: None,
                parent: Some(self.owner.grant),
            },
        )?;
        let mut command = Command {
            broker: &mut self.broker,
            call,
            method,
            project,
        };
        command.check(clock()?, rights)?;
        let result = handler(&mut command)?;
        command.check(clock()?, rights)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mf_platform::{authority::Scope, broker::Local, store::Config};
    use mf_types::{Bytes, DomainId};
    use std::{cell::Cell, fs, path::Path};

    fn consent(name: &str, owner: Peer) -> (std::path::PathBuf, Project) {
        let root = Path::new("../../target").join(format!("{name}-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for dir in ["catalog", "control", "project", "backup"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        let id = ProjectId::from_raw(42);
        let broker = Broker::create(
            &root.join("catalog"),
            Scope {
                domain: DomainId::from_raw(1),
                project: id,
                incarnation: 1,
            },
            Config::new(
                Some(30.),
                Bytes::new(1 << 30),
                Bytes::new(1 << 20),
                Bytes::new(1 << 30),
                Bytes::new(1 << 20),
            )
            .unwrap(),
            Local {
                control: root.join("control"),
                project: root.join("project"),
                backup: root.join("backup"),
                key: random().unwrap(),
                store_id: 1,
                generation: 1,
            },
        )
        .unwrap();
        let policy = Policy {
            factors: Factor::ALL
                .into_iter()
                .map(|f| {
                    (
                        f,
                        Constraint::Rights(
                            [Right::Read, Right::WriteNew, Right::PolicyAdmin].into(),
                        ),
                    )
                })
                .collect(),
            extension: false,
            campaign: false,
            revision: 1,
        };
        let project =
            Project::after_consent(broker, id, owner, policy, 100_000, 1 << 20, 1).unwrap();
        (root, project)
    }

    #[test]
    fn authenticated_dispatch_passes_only_the_scoped_command() {
        use crate::root::{Service, Session};
        use mf_wire::{Codec, Frame, MAX_BYTES, MAX_DEPTH, Message, VIEW, service::SESSION};
        use std::sync::{Arc, Mutex};
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let session = Arc::new(Session::from_peer(501, Some(501)).unwrap());
        let token = session.start(vec![VIEW]).unwrap();
        let peer = session.handshake.get().unwrap().peer;
        let (root, project) = consent("authenticated", peer);
        let id = project.id;
        let service = Service {
            codec: Codec::new(MAX_BYTES, MAX_DEPTH, &[VIEW]).unwrap(),
            limits: Limits::default(),
            clock: || Ok(2),
            projects: Mutex::new([(id.raw(), Arc::new(Mutex::new(project)))].into()),
        };
        let mut request = tonic::Request::new(Frame {
            request: mf_types::RequestId::from_raw(5),
            body: Message::GetView {
                project: id,
                viewport: 0,
                page: 0,
            },
        });
        request.extensions_mut().insert(session);
        request.metadata_mut().insert_bin(SESSION, token);
        let result = runtime
            .block_on(service.dispatch(Method::GetView, request, |cmd, _| {
                Ok((cmd.project(), cmd.method(), cmd.call.actor.session))
            }))
            .unwrap();
        assert_eq!(result.into_inner(), (id, Method::GetView, peer.session));
        drop(service);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn one_grant_per_attempt_under_current_consent() {
        let owner = Peer {
            principal: 1,
            session: 2,
        };
        let peer = Peer {
            session: 3,
            ..owner
        };
        let limits = Limits::default();
        let (root, mut project) = consent("consent", owner);
        let id = project.id;
        let now = Cell::new(2_u64);
        let clock = || Ok(now.get());
        let view = Method::GetView;
        let deny = |_: &mut Command<'_>| -> Result<()> { panic!("unauthorized dispatch") };
        for (who, target, method) in [
            (
                Peer {
                    principal: 4,
                    ..peer
                },
                id,
                view,
            ),
            (peer, ProjectId::from_raw(7), view),
            (peer, id, Method::Negotiate),
        ] {
            assert_eq!(
                project.dispatch(who, target, method, limits, clock, deny),
                Err(Error::NotFound)
            );
        }
        let first = project
            .dispatch(peer, id, view, limits, clock, |cmd| {
                assert_eq!((cmd.project(), cmd.method()), (id, view));
                assert_eq!(cmd.call.actor.session, peer.session);
                assert_eq!(cmd.call.actor.audience, id.raw());
                assert_eq!(cmd.call.actor.recipient, peer.principal);
                assert_eq!(cmd.call.actor.purpose, u64::from(mf_wire::VIEW));
                assert_eq!(
                    cmd.broker.authorize(cmd.call, Right::WriteNew),
                    Err(Error::NotFound)
                );
                let actor = cmd.call.actor;
                for altered in [
                    Actor {
                        purpose: u64::from(mf_wire::WATCH),
                        ..actor
                    },
                    Actor {
                        attempt: actor.attempt ^ 1,
                        ..actor
                    },
                    Actor {
                        audience: actor.audience ^ 1,
                        ..actor
                    },
                    Actor {
                        recipient: actor.recipient ^ 1,
                        ..actor
                    },
                    Actor {
                        session: actor.session ^ 1,
                        ..actor
                    },
                    Actor {
                        principal: actor.principal ^ 1,
                        ..actor
                    },
                ] {
                    let call = Call {
                        actor: altered,
                        ..cmd.call
                    };
                    assert_eq!(
                        cmd.broker.authorize(call, Right::Read),
                        Err(Error::NotFound)
                    );
                }
                Ok(cmd.call)
            })
            .unwrap();
        project
            .dispatch(peer, id, Method::Submit, limits, clock, |cmd| {
                assert_ne!(first.actor.attempt, cmd.call.actor.attempt);
                assert_ne!(first.grant, cmd.call.grant);
                assert_eq!(
                    cmd.broker.authorize(cmd.call, Right::PolicyAdmin),
                    Err(Error::NotFound)
                );
                cmd.broker.authorize(cmd.call, Right::WriteNew)
            })
            .unwrap();
        // Neither an expired grant nor a revoked parent may release a result.
        assert_eq!(
            project.dispatch(peer, id, Method::Watch, limits, clock, |_| {
                now.set(now.get() + u64::from(limits.rpc_ms));
                Ok(())
            }),
            Err(Error::NotFound)
        );
        assert_eq!(
            project.dispatch(peer, id, view, limits, clock, |_| {
                now.set(now.get() - 1);
                Ok(())
            }),
            Err(Error::Unavailable)
        );
        let parent = project.owner.grant;
        assert_eq!(
            project.dispatch(peer, id, view, limits, clock, |cmd| {
                cmd.broker.revoke(parent)
            }),
            Err(Error::NotFound)
        );
        assert_eq!(
            project.dispatch(peer, id, view, limits, clock, deny),
            Err(Error::NotFound)
        );
        drop(project);
        fs::remove_dir_all(root).unwrap();
    }
}
