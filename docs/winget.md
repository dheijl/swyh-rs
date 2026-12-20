# Publishing swyh-rs to winget

Maintainer notes for publishing swyh-rs releases to the
[winget community repository](https://github.com/microsoft/winget-pkgs).

- Package identifier: `dheijl.swyh-rs`
- Installer: `Setup-swyh-rs.zip` (a zip containing the Inno Setup installer `Setup-swyh-rs.exe`)
- Manifests: <https://github.com/microsoft/winget-pkgs/tree/master/manifests/d/dheijl/swyh-rs>

Commands are given in bash (Git Bash). Use `wingetcreate.exe` if Git Bash
can't find `wingetcreate`. For cmd, put each command on a single line without
the `\` line continuations.

## One-time setup

```bash
# install the manifest creation tool
winget install Microsoft.WingetCreate

# store a GitHub token so wingetcreate can fork winget-pkgs and open PRs
# (opens a browser for device login; alternatively pass --token <PAT> with public_repo scope)
wingetcreate token --store
```

Optional, for testing an install from a local manifest (run from an admin terminal):

```bash
winget settings --enable LocalManifestFiles
```

## Initial creation (first submission)

This only had to be done once (for 1.21.0). It's kept here in case the
package ever has to be recreated.

```bash
wingetcreate new https://github.com/dheijl/swyh-rs/releases/download/1.21.0/Setup-swyh-rs.zip
```

`wingetcreate new` is interactive. It downloads the zip, detects the
nested Inno installer, and asks for:

- `PackageIdentifier`: `dheijl.swyh-rs`
- `PackageVersion`, `Publisher`, `PackageName`, `License`, `ShortDescription`, URLs, tags, ...
- the nested installer path: `Setup-swyh-rs.exe`
- **Architecture: `x64`**. The Inno Setup bootstrapper is a 32-bit exe, so
  wingetcreate detects it as x86. Make sure the manifest says x64.

At the end it asks whether to submit the PR to `microsoft/winget-pkgs`.

## Updating for a new release

After the GitHub release (with `Setup-swyh-rs.zip`) is published, replace
`X.Y.Z` with the new version:

```bash
wingetcreate update dheijl.swyh-rs \
  --version X.Y.Z \
  --urls "https://github.com/dheijl/swyh-rs/releases/download/X.Y.Z/Setup-swyh-rs.zip|x64" \
  --release-notes-url https://github.com/dheijl/swyh-rs/releases/tag/X.Y.Z \
  --submit
```

Notes:

- **The `|x64` suffix is required.** Without it, wingetcreate detects the
  32-bit Inno bootstrapper as X86 and fails with *"Multiple matches found for
  X86 Zip installer"*, because the existing manifest only has an x64 installer.
  The URL must be quoted, otherwise bash/cmd treat `|` as a pipe.
- `--release-notes-url` is needed because wingetcreate would otherwise keep the
  previous version's release notes URL.
- All other metadata (description, tags, license, nested installer) is copied
  from the previous version's manifest, and the SHA256 is recalculated.

### Optional: validate and test before submitting

Replace `--submit` with `--out` to write the manifest locally instead:

```bash
wingetcreate update dheijl.swyh-rs \
  --version X.Y.Z \
  --urls "https://github.com/dheijl/swyh-rs/releases/download/X.Y.Z/Setup-swyh-rs.zip|x64" \
  --release-notes-url https://github.com/dheijl/swyh-rs/releases/tag/X.Y.Z \
  --out ./winget-X.Y.Z

M=./winget-X.Y.Z/manifests/d/dheijl/swyh-rs/X.Y.Z

winget validate "$M"              # expect "Manifest validation succeeded."
winget install --manifest "$M"    # needs LocalManifestFiles enabled (see setup)
winget uninstall dheijl.swyh-rs

wingetcreate submit "$M"
```

## After submitting

1. Fill in the PR checklist (tick the applicable boxes).
2. The winget-pkgs bots validate the PR and test the install in a sandbox. If
   the PR gets a `Needs-Author-Feedback` label, read the bot comment, fix the
   problem, and push to the same PR branch (or resubmit).
3. A moderator reviews and merges the PR.
4. After the merge, it can take a few hours before the new version shows up:

```bash
winget source update
winget search swyh-rs
```

Users can then upgrade with `winget upgrade dheijl.swyh-rs`.

## After the PR is merged

- **Delete the PR branch.** Use the "Delete branch" button on the merged PR,
  or remove it from your fork's branches page. The manifest now lives
  upstream, so this has no effect on the published package. Every update
  creates a new branch, so old branches are never reused.
- **Keep the fork** of `microsoft/winget-pkgs`. `wingetcreate` submits future
  updates through it.
- **Optional:** before the next submission, sync your fork's `master` with
  upstream ("Sync fork" on GitHub) so you start from a current base.
