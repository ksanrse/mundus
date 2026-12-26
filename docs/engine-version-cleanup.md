# Engine version-dir cleanup policy

The Windows installer extracts every Engine into
`%LOCALAPPDATA%\Mundus\Engine\versions\<version>\` and points
`current.json` at the active one. This document is the contract for how
old version dirs are cleaned up. The implementation lives in
`runtime/src/install_cleanup.rs` (startup pass) and
`runtime/src/engine_versions/` (the installer's post-install prune).

## Startup pass: dry-run by default, deletion by explicit opt-in

At every Engine startup (under the singleton, after the temp sweep) the
install the running exe belongs to is scanned and **one summary line is
written to the Engine log** listing what would be cleaned. **Nothing is
deleted by default.** Deletion happens only when the environment variable
`MUNDUS_CLEANUP_OLD_VERSIONS=1` is set — the behavior is auditable in the
log first and reversible by config. `MUNDUS_CLEANUP_GRACE_DAYS` overrides
the default 7-day grace period (whole days).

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

Never touched, in dry-run and opted-in modes alike:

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
`install_cleanup` pass and the function was removed, so no version dir is
deleted at startup without the explicit opt-in.

## Policy decision pending (owner final review)

Two default policies are on the table; the code currently implements
option A and switching to option B is a one-line change in
`CleanupOptions::from_env`:

- **A — opt-in (current):** startup is dry-run; deletion only with
  `MUNDUS_CLEANUP_OLD_VERSIONS=1`. Auditable and reversible by config,
  but old dirs accumulate until someone opts in.
- **B — default-ON:** deletion at every startup behind the same safety
  checks (current + one rollback kept, grace period, process/lock
  checks, tombstone rename guard). Matches the "trash cleans itself"
  directive, but deletion becomes the default rather than an explicit
  choice.
