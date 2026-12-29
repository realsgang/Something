# Agent Guidelines

## Git workflow
- Commit and push only when the user explicitly asks for it. Otherwise leave finished changes
  uncommitted and say so.
- Work directly on `main`; when asked to push, push to `main`.
- One commit per fix or feature — never bundle unrelated changes.
- Write clear commit messages describing the fix or feature.

## Documentation
- Update docs with every fix or feature: `README.md`, `CHANGELOG.md`, and `docs/` as relevant.
- Docs changes go in the same commit as the code they describe.

## Changelog and versioning
- Keep a changelog in `CHANGELOG.md` following [Keep a Changelog](https://keepachangelog.com/en/1.1.0/):
  record every user-visible change under `## [Unreleased]` in the matching section
  (`추가` Added, `변경` Changed, `지원 중단 예정` Deprecated, `제거` Removed, `수정` Fixed, `보안` Security).
- Write the changelog in Korean, for users: its section becomes the notes of the GitHub release.
  Keep the `## [X.Y.Z] - YYYY-MM-DD` headings as they are; the release workflow looks for them.
- Version with [Semantic Versioning 2.0.0](https://semver.org/spec/v2.0.0.html) (`MAJOR.MINOR.PATCH`):
  MAJOR for breaking changes, MINOR for backward-compatible features, PATCH for backward-compatible fixes.
- On release, move `[Unreleased]` entries to `## [X.Y.Z] - YYYY-MM-DD`, bump `version` in `Cargo.toml`
  to match, and tag the release commit `vX.Y.Z` (annotated tag, pushed with the commit).
- Name versioned files consistently with the same version: `something-vX.Y.Z-<platform>.<ext>`
  (for example `something-v0.1.0-windows-x64-setup.exe`).
