# Publishing the contribution

## Preparation status

The package lives in `research/xa3/` and was prepared against upstream base
`b317664a01be7f307a66a9e67b2663f1952ae60d`. It is source-only: no DAT, ELF,
Ghidra project, photo, serial number, capture or private path is included.
The public firmware input is identified by SHA-256 only; readers obtain it
from the official Fujifilm page listed in `REPRODUCING.md`.

## Local checks before uploading

```sh
python3 research/xa3/audit-public.py
python3 -m unittest discover -s research/xa3 -p 'test_*.py'
```

The audit script must report `PASS publication audit`. The unittest command
currently has no test files in this package; it succeeds trivially and is
included for consistency with `research/xpro2`. If no test files are present,
this is expected and not an error.

## Branch and commit

FujiMod requires topic branches and pull requests against `main`. From a clean
checkout of the upstream base, create the branch and commit only this
directory:

```sh
mise run rebase
git switch -c contrib/xa3-research
mise run commit -- -m "research(xa3): source-only 2.22 handoff" research/xa3
```

Do not commit to `main`. Push after every commit.

## Fork and draft PR

Create a fork of `justjake/fujimod` under the intended GitHub account, then add
that fork as a separate remote. Replace `YOUR_ACCOUNT` with the chosen public
account name. Do not put credentials in the remote URL.

```sh
git remote add xa3-fork https://github.com/YOUR_ACCOUNT/fujimod.git
git push xa3-fork contrib/xa3-research
```

Open a **draft pull request** from that branch to `justjake/fujimod:main`, using
[PR-DRAFT.md](PR-DRAFT.md). The first review is for the reproducible research
handoff. Current-runtime code ports, if any, should follow in smaller tested
PRs.

Push only the named contribution branch. Do not use `push --all`, mirror the
local repository, or upload private history, raw captures or generated inputs.

## Reach out before or with the PR

The project maintains a FujiHack community Discord at
<https://discord.gg/UZXDktvAZP>. A short message there can confirm the
preferred reviewer and whether the maintainers want the evidence as a research
PR first or as catalog-input changes. Do not paste captures, personal data or
firmware files into chat.

## Environment note

Direct `github.com` access from the preparation machine has hit SSL timeouts;
`api.github.com` and `codeload.github.com` were reachable. If `git push` fails
for that reason, the package can be uploaded file-by-file to a fork through
the GitHub API, or the network can be changed. A successful API upload must be
verified by fetching the files back before opening the PR. No upload method
changes the source-only boundary described above.

## Optional Git bundle

A bundle of only the contribution branch beyond its public base can be handed
off locally:

```sh
git bundle create xa3-research.bundle contrib/xa3-research ^b317664a01be7f307a66a9e67b2663f1952ae60d
git fetch /path/to/xa3-research.bundle \
  refs/heads/contrib/xa3-research:refs/heads/contrib/xa3-research
git switch contrib/xa3-research
```

A bundle is a local transfer artifact, not evidence that anything was uploaded
to GitHub. No PR, push or public message is created by the preparation tools.
