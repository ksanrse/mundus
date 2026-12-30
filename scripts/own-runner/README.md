# Own runners

A job runs on the owner's machine when that is on and idle, else on GitHub.
Only macOS so far; nothing here is tied to one repository.

```sh
sudo bash scripts/own-runner/mac.sh install ksanrse/mundus    # once
sudo /usr/local/own-runner/mac.sh pause                       # or resume, status, verify
sudo /usr/local/own-runner/mac.sh add owner/repo              # one more repository
sudo /usr/local/own-runner/mac.sh uninstall                   # removes everything
```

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
