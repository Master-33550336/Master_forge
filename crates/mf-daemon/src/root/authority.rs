//! Only the composition root creates project grants. The handler borrows
//! the command for one attempt and cannot get a broker or a reusable grant.
mod operations;
#[cfg(test)]
mod restart;
use super::random;
use mf_platform::{
    authority::{Actor, Call, Constraint, Factor, Permit, Policy, Right},
    broker::{Broker, Error, Result},
};
use mf_types::ProjectId;
use mf_wire::service::{Access, Limits, Method};
pub(super) use operations::Watch;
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
    clock: &'a dyn Fn() -> Result<u64>,
    limits: Limits,
    intent: Option<mf_types::Intent>,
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

// JOIN: register make, show and invalidate when the typed campaign pin requests land.
fn rights(method: Method) -> Result<&'static [Right]> {
    match method.access() {
        Access::LocalHandshake => Err(Error::NotFound),
        Access::ProjectRead => Ok(&[Right::Read]),
        Access::CommitIntent => Ok(&[Right::WriteNew, Right::Read]),
    }
}

pub(super) struct Project {
    broker: Broker,
    id: ProjectId,
    owner: Call,
    revision: u64,
}

impl Project {
    pub(super) fn id(&self) -> ProjectId {
        self.id
    }

    // JOIN: trusted directory grant and installation authority. Only
    // picker or CLI consent supplies the owner policy and lifetime.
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
        let rights = rights(method)?;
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
            clock: &clock,
            limits,
            intent: None,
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
        let root = crate::root::test_directory(name);
        let project = fixture(&root, owner, random().unwrap(), true);
        (root, project)
    }

    fn fixture(root: &Path, owner: Peer, key: [u8; 32], create: bool) -> Project {
        try_fixture(root, owner, key, create).unwrap()
    }

    pub(super) fn try_fixture(
        root: &Path,
        owner: Peer,
        mut key: [u8; 32],
        create: bool,
    ) -> Result<Project> {
        if create {
            for dir in ["catalog", "control", "project", "backup"] {
                fs::create_dir(root.join(dir)).unwrap();
            }
        }
        let id = ProjectId::from_raw(42);
        let open = if create { Broker::create } else { Broker::open };
        let broker = open(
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
                key,
                store_id: 1,
                generation: 1,
            },
        );
        key.fill(0);
        std::hint::black_box(&key);
        let broker = broker?;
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
        Project::after_consent(broker, id, owner, policy, 100_000, 1 << 20, 1)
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
    #[test]
    fn writer_replay_and_cursors_cross_the_control_boundary() {
        use crate::root::{Service, Session};
        use mf_platform::store::RevisionType;
        use mf_types::{
            Amount, Intent, RequestId, RevisionId,
            records::{BoundedPage, PageRequest, Resync, ViewCursor},
        };
        use mf_wire::{
            CONTRACTS, Frame, MAX_DEPTH, Message, SUBMIT, VIEW, WATCH,
            service::{SESSION, control_server::Control},
        };
        use std::sync::Arc;
        use tokio_stream::StreamExt;

        let limits = Limits::default();
        let max = limits.frame_bytes as usize;
        let features = [VIEW, WATCH, SUBMIT, CONTRACTS];
        let session = Arc::new(Session::from_peer(501, Some(501)).unwrap());
        let token = session.start(features.to_vec()).unwrap();
        let peer = session.handshake.get().unwrap().peer;
        let (root, mut project) = consent("writer", peer);
        let id = project.id;
        let object = project
            .broker
            .stage_intent(project.owner, b"payload", RevisionType::Report, "fixture")
            .unwrap();
        let service = Service::new(limits, || Ok(2), [project]).unwrap();
        let request = RequestId::from_raw(9);
        let intent = Intent {
            project: id,
            request,
            object,
            if_match: RevisionId::from_raw(0),
            amount: Amount::from_parts(3, 7, -3).unwrap(),
        };
        let call = |body| {
            let mut req = tonic::Request::new(Frame { request, body });
            req.extensions_mut().insert(session.clone());
            req.metadata_mut().insert_bin(SESSION, token.clone());
            req
        };
        let check = |frame: Frame| {
            let bytes = service.codec.encode(frame).unwrap();
            assert!(bytes.len() <= max);
            service.codec.decode(&bytes).unwrap().body
        };
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let first = check(
                    service
                        .submit(call(Message::Submit(intent)))
                        .await
                        .unwrap()
                        .into_inner(),
                );
                let Message::Receipt(ref receipt) = first else {
                    panic!("no receipt")
                };
                assert_eq!(receipt.read().revision().raw(), 1);
                assert_eq!(receipt.read().object(), object);
                assert_eq!(
                    first,
                    check(
                        service
                            .submit(call(Message::Submit(intent)))
                            .await
                            .unwrap()
                            .into_inner()
                    )
                );
                let changed = Intent {
                    amount: Amount::from_parts(3, 9, -3).unwrap(),
                    ..intent
                };
                assert_eq!(
                    service
                        .submit(call(Message::Submit(changed)))
                        .await
                        .unwrap_err()
                        .code(),
                    tonic::Code::Aborted
                );
                let watch = |incarnation, after_seq| {
                    call(Message::Watch {
                        project: id,
                        incarnation,
                        after_seq,
                    })
                };
                let mut stream = service.watch(watch(1, 0)).await.unwrap().into_inner();
                assert!(matches!(
                    check(stream.next().await.unwrap().unwrap()),
                    Message::Event { sequence: 1, .. }
                ));
                assert!(stream.next().await.is_none());
                let mut stale = service.watch(watch(2, 0)).await.unwrap().into_inner();
                let Message::Canonical(bytes) = check(stale.next().await.unwrap().unwrap()) else {
                    panic!("need resync")
                };
                let resync = Resync::decode(&bytes, max, MAX_DEPTH).unwrap();
                assert_eq!(
                    resync.resume,
                    ViewCursor {
                        project: id.raw(),
                        incarnation: 1,
                        after_seq: 1
                    }
                );
                assert_eq!(resync.snapshot.request.cursor, resync.resume);
                assert!(stale.next().await.is_none());
                let mut page = PageRequest {
                    cursor: resync.resume,
                    viewport: 0,
                    page: 0,
                    max_items: u64::MAX,
                    max_bytes: u64::MAX,
                };
                let get = |page: &PageRequest| {
                    call(Message::Canonical(page.encode(max, MAX_DEPTH).unwrap()))
                };
                let Message::Canonical(bytes) =
                    check(service.get_view(get(&page)).await.unwrap().into_inner())
                else {
                    panic!("need bounded page")
                };
                let data = BoundedPage::decode(&bytes, max, MAX_DEPTH).unwrap();
                assert_eq!(data.watermark, 1);
                assert_eq!(data.request.max_bytes, max as u64);
                assert!(data.request.max_items <= mf_wire::MAX_OBJECTS as u64);
                page.max_bytes = 1;
                assert_eq!(
                    service.get_view(get(&page)).await.unwrap_err().code(),
                    tonic::Code::InvalidArgument
                );
                page.max_bytes = max as u64;
                page.cursor.after_seq = 0;
                let Message::Canonical(bytes) =
                    check(service.get_view(get(&page)).await.unwrap().into_inner())
                else {
                    panic!("stale page")
                };
                assert_eq!(
                    Resync::decode(&bytes, max, MAX_DEPTH)
                        .unwrap()
                        .resume
                        .after_seq,
                    1
                );
                page.cursor.project += 1;
                assert_eq!(
                    service.get_view(get(&page)).await.unwrap_err().code(),
                    tonic::Code::NotFound
                );
            });
        drop(service);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn retry_after_reopening_rechecks_the_intent_and_keeps_the_first_receipt() {
        use mf_platform::store::RevisionType;
        use mf_types::{Amount, Intent, ObjectType, RequestId, RevisionId};
        let root = crate::root::test_directory("reopen");
        let installation = restart::Installation::new();
        let peer = Peer {
            principal: 1,
            session: 3,
        };
        let mut p = installation.open(&root, peer, true).unwrap();
        let bytes = b"checked artifact";
        let id = p.id;
        let intent = Intent {
            project: id,
            request: RequestId::from_raw(83),
            object: ObjectType::BLOB.id_of(bytes),
            if_match: RevisionId::from_raw(0),
            amount: Amount::from_parts(1, 1, 0).unwrap(),
        };
        let limits = Limits::default();
        let receipt = p
            .dispatch(
                peer,
                id,
                Method::Submit,
                limits,
                || Ok(3),
                |cmd| {
                    cmd.bind(intent)?;
                    assert_eq!(
                        cmd.publish(b"other", RevisionType::Report, "fixture"),
                        Err(Error::Conflict)
                    );
                    assert_eq!(
                        cmd.publish(bytes, RevisionType::Report, "fixture")?,
                        intent.object
                    );
                    cmd.submit(mf_wire::Frame {
                        request: intent.request,
                        body: mf_wire::Message::Submit(intent),
                    })
                },
            )
            .unwrap();
        drop(p);
        let peer = Peer { session: 4, ..peer };
        assert!(matches!(
            restart::Installation::new().open(&root, peer, false),
            Err(Error::RecoveryOnly)
        ));
        let mut p = installation.open(&root, peer, false).unwrap();
        let retry = p
            .dispatch(
                peer,
                id,
                Method::Submit,
                limits,
                || Ok(4),
                |cmd| {
                    cmd.bind(intent)?;
                    cmd.submit(mf_wire::Frame {
                        request: intent.request,
                        body: mf_wire::Message::Submit(intent),
                    })
                },
            )
            .unwrap();
        assert_eq!(retry, receipt);
        let mf_wire::Message::Receipt(record) = retry.body else {
            panic!()
        };
        assert_eq!(record.read().revision().raw(), 1);
        p.dispatch(
            peer,
            id,
            Method::GetView,
            limits,
            || Ok(5),
            |cmd| {
                assert_eq!(
                    cmd.publish(bytes, RevisionType::Report, "fixture"),
                    Err(Error::NotFound)
                );
                assert_eq!(cmd.bind(intent), Err(Error::NotFound));
                Ok(())
            },
        )
        .unwrap();
        drop(p);
        fs::remove_dir_all(root).unwrap();
    }
}
