# Commit and PR titles

Use English [Conventional Commits](https://www.conventionalcommits.org/) for every
commit and pull request title:

```text
<type>(<optional-scope>): <description>
```

The description starts with an English letter or number. Use ASCII text only.
Scopes are lowercase and may be comma-separated.

| Type | Release notes group |
| --- | --- |
| `feat` | Features |
| `fix` | Bug Fixes |
| `perf` | Performance |
| `refactor` | Refactoring |
| `docs` | Documentation |
| `test` | Tests |
| `build`, `ci`, `chore`, `revert`, `style` | Other Changes |

Mark a breaking change with `!` before the colon:

```text
feat!: remove the old engine API
fix(manager)!: change the settings file format
```

Examples:

```text
feat: add tray menu
fix(engine): restart stalled supervisor
perf(usage): batch writes and range reads
feat(pill, manager): add a global hotkey
```

CI checks every PR title. With squash merge, that title becomes the commit
subject and the source of the release notes, so do not add `(#123)` yourself;
GitHub adds the PR reference. To check a title locally:

```sh
node scripts/check-pr-title.mjs "fix(engine): restart stalled supervisor"
```

Both nightly and stable notes include every non-merge commit since the last
published stable release. Grouping changes only the presentation; commits from
nightly builds therefore remain in the final stable notes.
