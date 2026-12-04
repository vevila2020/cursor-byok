---
name: release
description: Prepare, authorize, publish, troubleshoot, and verify Cursor BYOK desktop GitHub Releases. Use for version bumps, release tags, GitHub Actions release runs, updater manifests, signing, or release-readiness checks.
---

# Desktop release

Use `.github/workflows/release.yml` as the release implementation and this file as the project release prompt. Preserve the Tauri updater manifest `latest.json` and legacy updater manifests and archives.

## Tooling and trigger

- Do not search for, install, or wait on a local GitHub CLI (`gh`). Local publication needs Git and the verified GitHub SSH identity. This public repository can be monitored through GitHub's unauthenticated REST API or its Actions page.
- The release workflow runs on GitHub-hosted runners. Those runners provide `gh`, and the workflow authenticates it with `GITHUB_TOKEN`. This is separate from whether `gh` is installed on the developer's computer.
- The sole desktop release trigger is pushing a new matching `v*` tag after its commit is on `origin/main`. A normal `main` push does not publish a release. Do not add a manual dispatch or rely on pushing an unchanged tag to retrigger a run.
- After pushing the tag, verify the remote tag and `main` point to the intended commit. Find the Actions run by both tag name (`head_branch`) and commit SHA (`head_sha`). Follow its jobs through `Publish GitHub Release` before reporting completion. Allow for platform builds to take tens of minutes. Poll every 30–60 seconds instead of repeatedly probing for local tools.
- For local monitoring, derive `<owner>/<repo>` from `git remote get-url origin` and use public `GET` endpoints such as `/repos/<owner>/<repo>/actions/workflows/release.yml/runs`, `/repos/<owner>/<repo>/actions/runs/<run_id>/jobs`, `/repos/<owner>/<repo>/releases/tags/v<version>`, and `/repos/<owner>/<repo>/releases/latest`. Do not expose credentials in command output. Do not make successful publication depend on local `gh` or an API token for this public repository.
- If no matching Actions run appears within two minutes, check the remote tag, `origin/main` ancestry, the `v*` tag filter, the workflow on the default branch, and the release-author check. Do not force-push or move a tag. Diagnose the missing trigger before considering another authorized publication attempt.

## Publication authority

- Determine the repository owner and name from the `origin` remote at release time. Never hard-code an account when verifying the publisher.
- Before a live publication, require an explicit release instruction from the repository owner in the current task. Verify the SSH identity with `ssh -T git@github.com`; it must match the repository owner and `.github/workflows/release.yml`'s release-author check. Do not install GitHub CLI as an identity check.
- Treat pushing a `v*` tag, rerunning a release workflow, and publishing or editing a GitHub Release as publication actions. A push to `main` only prepares a release.
- Without explicit publication authorization, limit work to inspection, edits, validation, or a release-ready commit. Do not infer authorization from “prepare”, “check”, or “ready to release”.
- Never print, commit, or upload `.tauri/cursor-byok.key` anywhere except the repository's `TAURI_SIGNING_PRIVATE_KEY` Actions Secret when the author explicitly requests that secret configuration.
- Never delete, replace, or move an existing tag or published Release without separate explicit authorization. After a failed release, diagnose the failed job and report the run URL. Do not rerun or push another release tag without authorization.

## Version and release policy

- Keep desktop versions identical in `apps/desktop/package.json`, `apps/desktop/package-lock.json`, `apps/desktop/src-tauri/Cargo.toml`, `apps/desktop/src-tauri/tauri.conf.json`, and the root `Cargo.lock`. Do not change the independent `cursor-server` version just to release the desktop app.
- Use `vMAJOR.MINOR.PATCH` for stable releases. A test tag uses `vMAJOR.MINOR.PATCH-beta.N`. Keep GitHub Releases as normal releases with `prerelease: false`, including beta builds, because installed clients use `/releases/latest/download/`.
- Windows beta builds use the NSIS bundle. WiX/MSI rejects nonnumeric prerelease identifiers such as `beta.1`.
- Publish the completed stable release as Latest. Never republish a version that already has a published Release. Select a new version instead.

## Release inputs

```text
cursor-byok/
├── Cargo.lock                                      # desktop dependency lockfile
├── protocols/cursor/
│   ├── agent_v1.proto                              # required generated-code build input
│   └── aiserver_v1.proto                           # required generated-code build input
├── apps/desktop/
│   ├── package.json                                # desktop version and scripts
│   ├── package-lock.json                           # frontend lockfile and desktop version
│   └── src-tauri/
│       ├── Cargo.toml                              # Tauri crate version
│       └── tauri.conf.json                         # app version and updater public key
└── .github/workflows/release.yml                   # tag trigger, build, sign, and publish
```

The listed Proto files are tracked build inputs. Keep locally extracted Proto files ignored unless the build starts depending on them.

## Prepare and validate

1. Inspect `git status`, fetch `origin/main`, and preserve unrelated changes. Confirm the release commit is based on the current remote head.
2. Choose stable or beta numbering. Update the desktop version in all listed manifests and locks. Do not change the independent `cursor-server` version.
3. Verify the updater public key embedded in `apps/desktop/src-tauri/tauri.conf.json` matches the verification key in `server/src/plugin/update.rs`. There is no required local `.tauri/cursor-byok.key.pub` file. Never read or print the private signing key.
4. The workflow checks that `TAURI_SIGNING_PRIVATE_KEY` exists in GitHub Actions. `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` is only needed when that configured key has a password.
5. Confirm the intended remote tag and Release do not already exist.
6. From `apps/desktop`, run:

   ```bash
   npm run check
   npm run tauri:build -- --debug --no-bundle
   ```

7. Validate `.github/workflows/release.yml`, inspect the staged diff, and ensure `.tauri/`, unrelated local files, and unrelated user changes are not staged.
8. Keep `tauri-apps/tauri-action@v1` configured with `uploadUpdaterJson: true`. `includeUpdaterJson` is not a valid v1 input.

## Publish and verify

After explicit publication authorization:

1. Commit only the reviewed release changes and push the commit to `main`.
2. Fetch `origin/main`; verify the release commit is present there. Verify the intended tag is absent both locally and remotely.
3. Create `v<version>` on the release commit and push only that tag, for example `git push origin refs/tags/v1.2.0`. This tag push starts the desktop release workflow.
4. Follow the Actions run matching the pushed tag and commit SHA until all platform jobs and `Publish GitHub Release` complete. Report its URL. If it fails, diagnose the failure and stop before retrying publication.
5. Verify `v<version>` exists, the Release is published rather than draft, `prerelease` is false, and it is the repository's Latest release.
6. Verify the Release contains signed Tauri updater artifacts and `latest.json`, plus the legacy platform archives and `update.json`. Check `portable-latest.json` when the Windows portable update is part of that release.
7. For a beta version, report clearly that it is a test version even though GitHub represents it as a normal Latest Release.
