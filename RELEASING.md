---
type: guide
summary: Prepare the public repository and release the Constellation CLI on GitHub and npm.
created_date: 2026-12-13
updated_date: 2026-12-30
---

# Releasing the Constellation CLI

## Before public launch

1. Run `make ci`, `npm test --prefix npm` and `bash scripts/smoke-npm.sh "$PWD/target/debug/constellation"`.
   Dispatch **Release binaries** on `agent-main` to rehearse the four native builds and CI without publishing.
   Automatic jobs stay off while the repository is private.
2. Check the history, release assets, links, license and [security policy](SECURITY.md) before the owner
   changes visibility. Enable GitHub private vulnerability reporting once public.
3. Confirm the public pull request checks match the contexts in [.github/rulesets](.github/rulesets).
   Activate the saved `agent-main` ruleset in Settings → Rules → Rulesets.
   It blocks deletion and force pushes, requires a squash PR, resolved discussions and passing Linux
   and minimum Rust jobs (`ci (ubuntu-latest)` and `msrv`); `ci (macos-latest)` is not required on
   `agent-main` (it reports as skipped unless the pull request carries the `mac-ci` label, and a
   skipped macOS check never counts as green for a release). The `main` ruleset still requires all
   three jobs, including `ci (macos-latest)`. No approval count is required.
   The JSON files capture the initial disabled state. Reapplying them after launch would turn
   enforcement off.
4. Keep development on `agent-main`. Bootstrap `main` at the first verified release tag,
   then activate its ruleset. Promote later verified tags through a merge PR to `main`.

## GitHub release

Prepare one stable version in Cargo.toml, Cargo.lock, npm/package.json, README.md and
[CHANGELOG.md](CHANGELOG.md), and add the `mac-ci` label to the preparation PR so `ci (macos-latest)`
runs before merge (the label takes effect on open, push, or reopen; dispatch
`gh workflow run ci.yml --ref <branch>` to run at once without pushing). Merge the preparation PR
and wait for the Linux and minimum Rust checks on the merged commit. Branch pushes skip
`ci (macos-latest)`, and a skipped macOS check never counts as green for a release. Before pushing
the tag, dispatch [ci.yml](.github/workflows/ci.yml) on the exact release commit
(`gh workflow run ci.yml --ref agent-main` while `agent-main` points at that commit, confirming the
run's `headSha` matches the commit to be tagged) and wait for `ci (macos-latest)` to pass
(STD-04 R32). Before pushing the tag, the release owner must also check the target version's notes
on that commit with
`bash scripts/check-release-notes.sh X.Y.Z` (replace `X.Y.Z` with the stable version). This check
needs only `CHANGELOG.md`; it names a missing, empty or over-limit section without requiring a tag
or release artifacts. Only the release owner should push the corresponding `vX.Y.Z` tag after this
check passes.

On a public tag push, [release.yml](.github/workflows/release.yml) reruns CI, builds native
macOS and glibc Linux executables for arm64 and x64 and drives each through the packed npm wrapper.
It verifies tag ancestry, versions and four SHA-256 sidecars, signs a build provenance attestation
for the four executables, then publishes the tagged version's
[CHANGELOG.md](CHANGELOG.md) section as the release notes. The section must exist, be non-empty
and stay under 125,000 characters. `check-release.sh` repeats this validation in the post-tag
release and npm workflows, alongside their tag, ancestry and artifact checks; it cannot serve as
the pre-tag check because those checks require the tag and release artifacts.
The sidecars detect corruption. They share the release's trust boundary and authenticate nothing.
The attestation does: Sigstore signs it for `release.yml` at this tag and commit, and GitHub stores it
outside the release's assets. Attestations need a public repository (or GitHub Enterprise Cloud).
Do not move tags or replace published binaries. Correct a bad release with a new version.

## npm

The npm installer trusts only the digests packaged with it, never a file from the GitHub release.
`npm/release-digests.json` is generated for each release and ignored by Git, so a source checkout
cannot download a binary, and `npm publish` refuses a package without all four digests.

Run [npm.yml](.github/workflows/npm.yml) on the released tag with publication off first.
It downloads the release and runs [pin-npm-digests.sh](scripts/pin-npm-digests.sh), which repeats the
release checks, requires each executable's attestation from `release.yml` at this tag and commit,
and writes the four SHA-256 digests to `npm/release-digests.json`. It then installs the tarball with
those digests on all four platforms.
For example, use `gh workflow run npm.yml --ref v0.1.0 -f publish=false` for version 0.1.0.

The package is `@orbit-tools/constellation`. Confirm ownership of that scope.
If the registry requires an initial publication before configuring a trusted publisher,
the owner can run `npm publish --access public` from `npm/` at the verified tag using interactive
authentication after the smoke tests pass. First download that workflow run's digests with
`gh run download <run-id> --name npm-release-digests --dir npm`. Never republish that version.

Configure [npm trusted publishing](https://docs.npmjs.com/trusted-publishers/) for
`constellation-works/constellation-cli`, workflow `npm.yml`, environment `npm`, immediately before
the first automated publish. The GitHub environment allows only `v*` tags. No npm token is stored.
For a new version, dispatch the same workflow at its tag with `publish=true` to run the checks
again and publish with provenance. Verify the registry version and run
`npm exec --yes --package=@orbit-tools/constellation@X.Y.Z -- constellation --version` in an empty directory.
