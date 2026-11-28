# Security Policy

## Supported versions

Gazetteer is pre-1.0. Only the latest 0.x release receives security fixes. Please upgrade to the latest release before reporting an issue, and confirm it still reproduces there.

## Reporting a vulnerability

Please report vulnerabilities privately through GitHub's private vulnerability reporting:

https://github.com/future-cyborg/gazetteer/security/advisories/new

Do not open a public issue or pull request for a suspected vulnerability. Public reports can expose users before a fix is available.

Include, where you can:

- the Gazetteer version (`gazetteer --version`) and your platform
- a minimal reproduction (the input files, workspace layout, config, or JSON request involved)
- the impact you observed or expect

## Scope

Gazetteer is a CLI that parses arbitrary source files with tree-sitter and reads config and ignore files (`.gazetteer.config.json`, `.gazetteerignore`, and the global config) from a workspace path supplied by the caller. The following are in scope:

- **Parser panics or crashes** on malicious or malformed source input.
- **Path traversal** through crafted workspace paths, request paths, or symlinks that causes reads or writes outside the intended workspace.
- **Resource exhaustion** from adversarial inputs, such as very large files, deeply nested source, or pathological directory trees.

This list is guidance, not an exhaustive guarantee. If you are unsure whether something is in scope, report it privately anyway.

## Response

This is a small, pre-1.0 project maintained on a best-effort basis, so we do not commit to a specific response or fix timeline. We will acknowledge valid reports as soon as we reasonably can and coordinate disclosure with you. We ask that you keep the details private until a fix is released or we agree on a disclosure date.
