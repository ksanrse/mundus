# Own runners

A job runs on the owner's machine when that is on and idle, else on GitHub.
Only macOS so far; nothing here is tied to one repository.

```sh
sudo bash scripts/own-runner/mac.sh install ksanrse/mundus    # once
sudo /usr/local/own-runner/mac.sh pause                       # or resume, status, verify
sudo /usr/local/own-runner/mac.sh add owner/repo              # one more repository
sudo /usr/local/own-runner/mac.sh uninstall                   # removes everything
```

## First enable

An environment failure on the Mac (a missing tool, a test that needs a screen)
is an ordinary red job: nothing re-runs it on GitHub. So prove the machine
before any push can reach it, in this order:

1. Install (above). It names any missing system tool and installs none; node,
   just, bun and cargo-nextest are downloaded by the jobs themselves. The Metal
   compiler is a separate Xcode download:
   `xcodebuild -downloadComponent MetalToolchain`.
2. Run the trial, the steps of `Check (macos-15)` on the Mac:
   `gh workflow run ci.yml -R ksanrse/mundus --ref main -f own_mac=true`.
   With the Mac off or paused it stays queued: it never moves to GitHub.
3. It counts only if the first attempt is green and its `Check (macos-15)` job
   shows the `mac-…` runner.
4. Only then add the secret `OWN_RUNNER_PROBE`.

Releases still build on GitHub. `release-mac` moves to the Mac in a later
change, once `Check (macos-15)` has passed there several times.

## Routing

Jobs are sent to the machine only once the repository has the secret
`OWN_RUNNER_PROBE`: a fine-grained token for that repository with
`Administration: read` and nothing else (`gh secret set OWN_RUNNER_PROBE`).
It lets the workflow see whether the runner is online and idle. Without it, or
when it expires, everything runs on GitHub.

- The runner is a hidden account `ownrunner`: no administrator rights, no
  password, its own group, and a deny entry on your home folder.
- `job-gate.sh` is the lock against pull requests. A workflow in a pull request
  can name this machine in `runs-on`; the gate kills every job that is not a
  `push`, `schedule` or `workflow_dispatch` of an allowed repository on `main`.
- A background daemon of another account has no window or focus.
- A repository that uses this copies `pick.sh`, `guard.sh`, the guard job and
  the re-run step of `requeue-stranded-jobs.yml`.
