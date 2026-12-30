# Own runners

A job runs on the owner's Mac while the repository variable `OWN_MAC` is `on`,
else on GitHub. Only macOS so far; nothing here is tied to one repository.

```sh
sudo bash scripts/own-runner/mac.sh install ksanrse/mundus ksanrse/atlas
sudo /usr/local/own-runner/mac.sh pause          # or resume, status, verify
sudo /usr/local/own-runner/mac.sh add owner/repo # one more repository
sudo /usr/local/own-runner/mac.sh uninstall      # removes everything
```

Running `install` again after a partial failure is safe.

## First enable

An environment failure on the Mac (a missing tool, a test that needs a screen)
is an ordinary red job: nothing re-runs it on GitHub. So prove the machine
before anything is routed to it, in this order:

1. Install (above). It names any missing system tool and installs none; node,
   just, bun and cargo-nextest are downloaded by the jobs themselves. The Metal
   compiler is a separate Xcode download:
   `xcodebuild -downloadComponent MetalToolchain`.
2. Run the trial, the steps of `Check (macos-15)` on the Mac:
   `gh workflow run ci.yml -R owner/repo --ref main -f own_mac=true`.
   With the Mac off or paused it stays queued: it never moves to GitHub.
3. It counts only if the first attempt is green and its `Check (macos-15)` job
   shows the `mac-…` runner.
4. Only then `gh variable set OWN_MAC -R owner/repo -b on`.

`gh variable set OWN_MAC -b off` sends everything back to GitHub.

## Routing

`pick.sh` chooses the Mac, without any API call or token, for:

- a push of `main`;
- a pull request the owner opened from a branch of the repository itself. Forks,
  Dependabot, `pull_request_target` and pull requests of others stay on GitHub;
- the trial above.

A job the Mac has not taken five minutes after the rest of the run finished is
cancelled by `guard.sh` and re-run on GitHub. So is a job whose runner went away.
Releases build on GitHub. `release-mac` moves to the Mac in a later change, once
`Check (macos-15)` has passed there several times.

## The machine

- The runner is a hidden account `ownrunner`: no administrator rights, no
  password, its own group, and a deny entry on your home folder.
- `job-gate.sh` is the lock. A pull request can change any workflow or script of
  the repository, so the gate, owned by root, checks the same rules again and
  kills every other job before its first step. It also refuses a job when less
  than 15 GB is free.
- Jobs run one at a time, at lowered priority, without a window or focus.
- A repository that uses this copies `pick.sh`, `guard.sh`, the guard job and
  the re-run step of `requeue-stranded-jobs.yml`.
