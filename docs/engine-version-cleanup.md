# Engine version-dir cleanup policy

The Windows installer extracts every Engine into
`%LOCALAPPDATA%\Mundus\Engine\versions\<version>\` and points
`current.json` at the active one. This document is the contract for how
old version dirs are cleaned up. The implementation lives in
`runtime/src/install_cleanup.rs` (startup pass) and
`runtime/src/engine_versions/` (the installer's post-install prune).

## Startup pass: deletion default-ON, opt-out by config

At every Engine startup (under the singleton, after the temp sweep) the
install the running exe belongs to is scanned and **one summary line is
written to the Engine log** listing what was cleaned. **Deletion is the
default**, behind the safety checks below (current + one rollback kept,
grace period, process/lock checks, tombstone rename guard, pointer
disagreement fail-closed). `MUNDUS_CLEANUP_OLD_VERSIONS=0` **opts out**:
the pass then only classifies and reports, deleting nothing. Any other
value (or unset) keeps deletion enabled. `MUNDUS_CLEANUP_GRACE_DAYS`
overrides the default 7-day grace period (whole days).

A dev build launched from `target/` matches no install layout and never
scans anything.

## Classification rules

Each entry of `versions/` is classified as:

| Class | Rule |
| --- | --- |
| CURRENT | the running Engine's own version dir, derived from the exe path |
| POINTER | the version `current.json` names when it differs from the running exe (mid-update handoff) — protected, and while pointer and exe disagree **nothing is deleted** (fail closed) |
| ROLLBACK | exactly one previous version — the highest semver strictly below current — kept for a manual rollback |
| NEWER | versions above current — a rolled-back install must not lose the newer payload |
| UNKNOWN | names that are not strict install versions (`X.Y.Z` or `X.Y.Z-nightly.N`), and non-directories — never touched |
| OLD | everything else — deleted only when **all** guards pass |

An OLD dir is deleted only when all of these hold:

1. outside the grace period (dir mtime older than 7 days by default);
2. no live process has its executable image inside the dir (read-only
   ToolHelp enumeration on Windows — **nothing is ever killed**; without
   an enumeration backend, non-Windows, every candidate is preserved);
3. no `*.lock.json` in the data dir references the version via its
   `engine_version` field;
4. the tombstone rename succeeds — on Windows a rename fails while any
   file inside is mapped or open, which is the in-use guard of last
   resort. A victim is renamed to `.tombstone-<v>-<n>` first and only
   then removed; stale tombstones of a crashed pass are removed by the
   next opted-in pass.

## Preservation guarantees

Never touched, whether deletion is enabled or opted out:

- the profile/data dir (`%APPDATA%\Mundus`), `ark.db` and every other
  database, and the `backups/` directories;
- the current install and the one rollback version;
- anything outside `versions/` (including `current.json` itself);
- version dirs with a live process inside, referenced by a lock file, or
  younger than the grace period;
- running processes — the cleanup only ever opens processes with query
  rights and never terminates anything.

## Relation to `engine_versions::prune`

`runtime/src/engine_versions/prune.rs` keeps its own retention rule for
the installer flow: `mundus-engine install` prunes in-process after
switching `current.json`, and the `prune-versions` one-shot CLI remains
available — both still delete unconditionally, but only as part of an
explicit install or an explicit CLI invocation. The startup pass formerly
called `engine_versions::prune_self_install()`, which deleted superseded
dirs unconditionally at every boot; that call was replaced by the
`install_cleanup` pass and the function was removed. The startup pass now
deletes by default behind its stricter safety checks (grace period,
process/lock checks, pointer fail-closed) and can be opted out with
`MUNDUS_CLEANUP_OLD_VERSIONS=0`.
