# Security policy — Fusion UI

## Supported versions

Fusion UI is pre-1.0 (`0.1.x`). Only the latest commit on the default
branch receives fixes; older milestone snapshots do not.

## Reporting a vulnerability

Please report privately instead of opening a public issue:

- Preferred: GitHub private security advisory on this repository
  ("Report a vulnerability" under the Security tab), once the repo is
  published.
- Until then: open an issue titled `security:` with no technical details,
  and a maintainer will move it to a private channel.

Include: affected feature (`window`/`shaped-text`/core), a minimal
reproduction if you have one, and impact (memory safety, crash, data
exposure). UI frameworks' main risks are panics/aborts reachable from
untrusted input (text shaping, image paths) — crashes on crafted input
count as security-relevant reports here.

## Scope notes

- The core crate is dependency-free and `unsafe`-free in its own code;
  optional features (`wigpu`/`winit`/`cosmic-text`) inherit their upstream
  policies.
- `FrameInput` and interner inputs are treated as untrusted: no
  length-prefixed parsing of external data exists in the core today.
