//! Section 6.6.1. Record the place at the check, before leaving any child.
use super::{Error, RuleSite, error};

// Only the cursor may construct a refusal. In particular, an unlocated
// dimension error cannot be propagated with ? in a rule or a table.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Located(Error);
pub(super) type Checked<T> = std::result::Result<T, Located>;

impl std::ops::Deref for Located {
    type Target = Error;
    fn deref(&self) -> &Error {
        &self.0
    }
}
impl From<Located> for Error {
    fn from(e: Located) -> Error {
        e.0
    }
}
impl Located {
    pub(super) fn for_count(mut self) -> Self {
        if self.0.name == "DefinitionInvalid" {
            self.0.name = "PortMismatch";
            self.0.reason = "count";
        }
        self
    }
    pub(super) fn at(self, bytes: &[u8], part: &[u8]) -> Self {
        Self(self.0.at(Some(bytes), part))
    }
}

#[derive(Default)]
pub(super) struct Cursor(Vec<RuleSite>);
impl Cursor {
    pub(super) fn start(&mut self, root: RuleSite) {
        self.clear();
        self.enter(root);
    }
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
    pub(super) fn enter(&mut self, site: RuleSite) {
        self.0.push(site);
    }
    pub(super) fn leave(&mut self) {
        self.0.pop();
    }
    // A conversion may fail after all children have returned. Keep its
    // operand on the path through the check, including recursive calls.
    pub(super) fn within<T>(&mut self, site: RuleSite, run: impl FnOnce(&mut Self) -> T) -> T {
        self.enter(site);
        let result = run(self);
        self.leave();
        result
    }
    fn site(&self, site: RuleSite, e: Error) -> Located {
        let mut e = e.site(site);
        e.place.extend(self.0.iter().rev().copied());
        Located(e)
    }
    fn failure(&self, check: &'static str, e: Error) -> Located {
        self.site(RuleSite::Check(check), e)
    }
    pub(super) fn error(&self, name: &'static str, reason: &'static str) -> Located {
        self.failure(name, error(name, reason))
    }

    pub(super) fn invalid(&self, check: &'static str) -> Located {
        self.failure(check, error("DefinitionInvalid", "rule"))
    }
    pub(super) fn limit(&self, check: &'static str) -> Located {
        self.failure(check, super::limit())
    }
    pub(super) fn range_limit(&self) -> Located {
        self.site(RuleSite::Range, super::limit())
    }
    pub(super) fn count(&self, check: &'static str) -> Located {
        self.failure(check, super::count())
    }
    pub(super) fn shape(&self, check: &'static str) -> Located {
        self.failure(check, super::shape())
    }
    pub(super) fn open_count(&self) -> Located {
        self.failure("open count", error("PortMismatch", "open count"))
    }
    pub(super) fn large(&self, check: &'static str) -> Located {
        self.failure(check, error("ProductTooLarge", "i64"))
    }
    pub(super) fn checked<T>(
        &self,
        check: &'static str,
        value: std::result::Result<T, super::Refusal>,
    ) -> Checked<T> {
        value.map_err(|e| self.type_error(check, e))
    }
    pub(super) fn type_error(&self, check: &'static str, e: super::Refusal) -> Located {
        self.failure(check, e.into())
    }
    // Exhaustion belongs to the whole meaning, regardless of where the
    // last proof event was charged.
    pub(super) fn exhausted() -> Located {
        Located(error("LimitExceeded", "definition proof"))
    }
}
