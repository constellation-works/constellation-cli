---
type: guide
summary: Prepare the public repository and release the Constellation CLI on GitHub and npm.
created_date: 2026-12-13
updated_date: 2026-12-17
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
   It blocks deletion and force pushes, requires a squash PR, resolved discussions and passing Linux,
   macOS and minimum Rust jobs. No approval count is required. The JSON files capture the initial
   disabled state. Reapplying them after launch would turn enforcement off.
4. Keep development on `agent-main`. Bootstrap `main` at the first verified release tag,
   then activate its ruleset. Promote later verified tags through a merge PR to `main`.

## GitHub release

Prepare one stable version in Cargo.toml, Cargo.lock, npm/package.json, README.md and
[CHANGELOG.md](CHANGELOG.md). Merge the preparation PR and wait for all checks on the merged commit.
Before pushing the tag, the release owner must check the target version's notes on that commit with
`bash scripts/check-release-notes.sh X.Y.Z` (replace `X.Y.Z` with the stable version). This check
needs only `CHANGELOG.md`; it names a missing, empty or over-limit section without requiring a tag
or release artifacts. Only the release owner should push the corresponding `vX.Y.Z` tag after this
check passes.

On a public tag push, [release.yml](.github/workflows/release.yml) reruns CI, builds native
macOS and glibc Linux executables for arm64 and x64 and drives each through the packed npm wrapper.
It verifies tag ancestry, versions and four SHA-256 sidecars, then publishes the tagged version's
[CHANGELOG.md](CHANGELOG.md) section as the release notes. The section must exist, be non-empty
and stay under 125,000 characters. `check-release.sh` repeats this validation in the post-tag
release and npm workflows, alongside their tag, ancestry and artifact checks; it cannot serve as
the pre-tag check because those checks require the tag and release artifacts.
The sidecars detect corruption. They share the release's trust boundary and provide no independent signature.
Do not move tags or replace published binaries. Correct a bad release with a new version.

## npm

Run [npm.yml](.github/workflows/npm.yml) on the released tag with publication off first.
It checks the downloads and installs the tarball on all four platforms.
For example, use `gh workflow run npm.yml --ref v0.1.0 -f publish=false` for version 0.1.0.

The package is `@orbit-tools/constellation`. Confirm ownership of that scope.
If the registry requires an initial publication before configuring a trusted publisher,
the owner can run `npm publish --access public` from `npm/` at the verified tag using interactive
authentication after the smoke tests pass. Never republish that version.

Configure [npm trusted publishing](https://docs.npmjs.com/trusted-publishers/) for
`constellation-works/constellation-cli`, workflow `npm.yml`, environment `npm`, immediately before
the first automated publish. The GitHub environment allows only `v*` tags. No npm token is stored.
For a new version, dispatch the same workflow at its tag with `publish=true` to run the checks
again and publish with provenance. Verify the registry version and run
`npm exec --yes --package=@orbit-tools/constellation@X.Y.Z -- constellation --version` in an empty directory.
