//! Who wrote a discovery lock. A folder check cannot tell that the Engine
//! behind a lock serves live data: the lock may be a copy, or the installed
//! Engine may have been started on another folder. So the lock says which
//! build wrote it, and an unofficial client talks only to an unofficial one.

use std::fmt;

/// The lock does not say `"official_build": false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForeignLock;

impl fmt::Display for ForeignLock {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(
            "Неофициальная сборка Mundus не подключается к этому Engine: его lock-файл \
             не содержит \"official_build\": false, то есть за ним официальная или старая \
             программа. Запустите Engine, собранный из этой копии репозитория",
        )
    }
}

impl std::error::Error for ForeignLock {}

/// `official_build` is the lock's field, `None` when it has none. Official
/// clients do not look at it.
pub fn check_lock_origin(official_build: Option<bool>) -> Result<(), ForeignLock> {
    verdict(crate::OFFICIAL_BUILD, official_build)
}

fn verdict(client_is_official: bool, official_build: Option<bool>) -> Result<(), ForeignLock> {
    if client_is_official || official_build == Some(false) {
        Ok(())
    } else {
        Err(ForeignLock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unofficial_client_needs_the_field_to_say_false() {
        assert_eq!(verdict(false, Some(false)), Ok(()));
        assert_eq!(verdict(false, Some(true)), Err(ForeignLock));
        assert_eq!(verdict(false, None), Err(ForeignLock));
        for field in [Some(false), Some(true), None] {
            assert_eq!(verdict(true, field), Ok(()));
        }
    }
}
