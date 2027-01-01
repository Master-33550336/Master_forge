//! Polling asks the writer for one row. A slow client holds no catalog
//! transaction, and dropping the stream prevents any further reads.
use super::{Error, Frame, Message, Project, Status, authority::Watch, status};
use std::{
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use tokio::task::JoinHandle;
use tokio_stream::Stream;

type Read = JoinHandle<Result<(Watch, Option<Frame>), Error>>;

pub(super) struct Events {
    project: Arc<Mutex<Project>>,
    clock: fn() -> Result<u64, Error>,
    canonical: bool,
    next: Option<Watch>,
    pending: Option<Read>,
}

impl std::fmt::Debug for Events {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Events").finish_non_exhaustive()
    }
}

impl Events {
    pub(super) fn new(
        project: Arc<Mutex<Project>>,
        clock: fn() -> Result<u64, Error>,
        canonical: bool,
        watch: Watch,
    ) -> Self {
        Self {
            project,
            clock,
            canonical,
            next: Some(watch),
            pending: None,
        }
    }
}
impl Stream for Events {
    type Item = Result<Frame, Status>;
    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(mut watch) = self.next.take() {
            let project = self.project.clone();
            let clock = self.clock;
            self.pending = Some(tokio::task::spawn_blocking(move || {
                let mut project = project.lock().map_err(|_| Error::Unavailable)?;
                let item = watch.pull(&mut project, clock)?;
                Ok((watch, item))
            }));
        }
        let Some(read) = self.pending.as_mut() else {
            return Poll::Ready(None);
        };
        let Poll::Ready(result) = Pin::new(read).poll(cx) else {
            return Poll::Pending;
        };
        self.pending = None;
        let item = match result {
            Ok(Ok((_, None))) => return Poll::Ready(None),
            Ok(Ok((watch, Some(frame)))) => {
                if matches!(frame.body, Message::Event { .. }) {
                    self.next = Some(watch);
                    Ok(frame)
                } else if self.canonical {
                    Ok(frame)
                } else {
                    Err(Status::failed_precondition(
                        "Expired cursor. Negotiate contract records and reload the project view.",
                    ))
                }
            }
            Ok(Err(e)) => Err(status(e)),
            Err(_) => Err(status(Error::Unavailable)),
        };
        Poll::Ready(Some(item))
    }
}
