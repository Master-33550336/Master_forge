#![forbid(unsafe_code)]
//! Fixed echo diagnostic. Local transport only. The controller supplies
//! request bindings and independently checks the grant at both boundaries.
//! There is no model, network endpoint, command interpreter or retry.
use mf_types::RequestId;

const SEEDS: [u64; 3] = [211, 222, 232];

enum State {
    Ready(usize),
    Waiting(usize, [u8; 64]),
    End,
}

pub struct Session {
    bindings: [(RequestId, [u8; 32]); 3],
    state: State,
}

type Result<T> = std::result::Result<T, &'static str>;

impl Session {
    pub fn new(bindings: [(RequestId, [u8; 32]); 3]) -> Result<Self> {
        for (i, (id, challenge)) in bindings.iter().enumerate() {
            if bindings[..i].iter().any(|(r, c)| r == id || c == challenge) {
                return Err("Use a different request and challenge for each echo.");
            }
        }
        Ok(Self {
            bindings,
            state: State::Ready(0),
        })
    }

    /// Only an exact request gets an echo. Any failure ends the session.
    pub fn echo(
        &mut self,
        request: RequestId,
        operation: &str,
        input: &[u8],
        current: impl FnOnce(RequestId) -> bool,
    ) -> Result<[u8; 64]> {
        let State::Ready(i) = std::mem::replace(&mut self.state, State::End) else {
            return Err("Stop. An echo is outstanding or the session has ended.");
        };
        let Some(&(id, challenge)) = self.bindings.get(i) else {
            return Err("Stop after the three approved requests.");
        };
        if operation != "echo" || request != id || !current(id) {
            return Err("Stop. Check the operation, request binding and current grant.");
        }
        let frame: &[u8; 64] = input
            .try_into()
            .map_err(|_| "Use exactly one 64-byte echo frame.")?;
        if frame[..32] != challenge
            || frame[32..40] != SEEDS[i].to_le_bytes()
            || frame[40..] != [0; 24]
        {
            return Err("Stop. Check the challenge, seed order and zero padding.");
        }
        self.state = State::Waiting(i, *frame);
        Ok(*frame)
    }

    /// Compare all returned bytes with the retained request, never with
    /// data supplied as an expected answer by the endpoint.
    pub fn accept(
        &mut self,
        request: RequestId,
        reply: &[u8],
        current: impl FnOnce(RequestId) -> bool,
    ) -> Result<()> {
        let State::Waiting(i, original) = std::mem::replace(&mut self.state, State::End) else {
            return Err("Stop. There is no pending echo.");
        };
        if self.bindings[i].0 != request || !current(request) || reply != original {
            return Err("Stop. Check the grant, request binding and exact reply.");
        }
        self.state = State::Ready(i + 1);
        Ok(())
    }

    pub fn close(&mut self, clean: bool) -> Result<()> {
        match std::mem::replace(&mut self.state, State::End) {
            State::Ready(n) if n == SEEDS.len() && clean => Ok(()),
            _ => Err("Stop. Require three exact replies and a clean close."),
        }
    }
}

#[cfg(test)]
mod tests;
