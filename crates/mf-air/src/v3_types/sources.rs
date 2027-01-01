//! Source availability is checked in submitted order, including dead rows.
//! Version 1 has no operation that can supply a fresh length.
use super::*;

pub struct RowSources<'a> {
    scope: &'a Scope,
    constants: super::control::Constants,
}
impl Scope {
    pub fn rows(&self) -> Result<RowSources<'_>> {
        self.rows_with_entry(&[])
    }
    pub fn rows_with_entry(&self, entry: &[Constraint]) -> Result<RowSources<'_>> {
        self.validate(entry)?;
        Ok(RowSources {
            scope: self,
            constants: Default::default(),
        })
    }
    /// A completed region, including any unused declarations, must have
    /// a source for each slot. Check rows first to preserve error order.
    pub(super) fn require_open(&self) -> Result<()> {
        if let Some(k) = self
            .lengths
            .iter()
            .position(|l| matches!(l, Length::Fresh(_)))
        {
            return Err(UNBOUND.at(k as u64, &[]));
        }
        Ok(())
    }
    pub(super) fn check_sources(
        &self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        checks: &Checks,
    ) -> Result<()> {
        let available = |d: &Dim| -> Result<()> {
            for k in d.variables()? {
                if !matches!(self.lengths.get(index(k)?), Some(Length::Open(_))) {
                    return Err(UNBOUND.at(k, &[]));
                }
            }
            Ok(())
        };
        for a in args {
            a.walk_axes(|_, x| available(x))?;
        }
        for s in settings.iter().flatten() {
            if let Setting::Length(d) = s {
                available(d)?;
            }
        }
        for d in &checks.required {
            available(d)?;
        }
        for t in results {
            t.walk_axes(|_, d| available(d))?;
        }
        Ok(())
    }
}
impl RowSources<'_> {
    pub fn admit(
        &mut self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        checks: &Checks,
    ) -> Result<()> {
        self.scope.check_sources(args, results, settings, checks)?;
        self.constants.merge(checks.constants);
        Ok(())
    }
    /// Run after state links and before checking key uses.
    pub fn check_constants(&self) -> Result<()> {
        self.constants.check()
    }
    /// Run after key uses and before checking token uses.
    pub fn check_token_constants(&self) -> Result<()> {
        self.constants.tokens()
    }
    pub fn finish(&self) -> Result<()> {
        self.scope.require_open()
    }
}
