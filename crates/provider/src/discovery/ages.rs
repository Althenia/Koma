use super::*;
use crate::advanced::age;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 86_400;

pub(super) struct Ages {
    from: Option<u64>,
    until: Option<u64>,
}

impl Ages {
    pub(super) fn of(filters: &Advanced) -> Result<Self> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let days = |written: &str| -> Result<Option<u64>> {
            if written.is_empty() {
                return Ok(None);
            }
            let (count, unit) = age(written)?;
            let count = u64::from(count);
            Ok(Some(if unit == 'm' { count * 365 / 12 } else { count }))
        };
        Ok(Self {
            from: days(&filters.newer)?.map(|days| now.saturating_sub(days * DAY)),
            until: days(&filters.older)?.map(|days| (now / DAY + 1).saturating_sub(days) * DAY),
        })
    }

    pub(super) fn first_day(&self) -> Option<String> {
        let last_second = self.until?.saturating_sub(1);
        let at = time::UtcDateTime::from_unix_timestamp(last_second.try_into().ok()?).ok()?;
        Some(at.date().to_string())
    }

    pub(super) fn limited(&self) -> bool {
        self.from.is_some() || self.until.is_some()
    }

    pub(super) fn has_end(&self) -> bool {
        self.from.is_some()
    }

    pub(super) fn too_old(&self, at: u64) -> bool {
        self.from.is_some_and(|from| at < from)
    }

    pub(super) fn too_new(&self, at: u64) -> bool {
        self.until.is_some_and(|until| at >= until)
    }

    pub(super) fn hold(&self, at: u64) -> bool {
        !self.too_old(at) && !self.too_new(at)
    }
}
