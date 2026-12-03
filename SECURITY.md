# Security policy

atria renders content produced by language models, so it treats every agent message as untrusted input.

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's private vulnerability reporting ("Report a vulnerability" under the repository's Security tab) and include:

- the affected crate and commit;
- a minimal A2UI message or fixture that reproduces the problem;
- the impact you observed (crash, hang, file or network access outside the configured `ResourceLoader`, and so on).

You should get an acknowledgement within a week.

## In scope

- Escaping the `ResourceLoader` (path traversal, symlinks, disallowed hosts).
- Inputs that bypass catalog or schema validation.
- Inputs that exhaust CPU or memory despite `Limits` (deep trees, shared subtrees, regular expressions, large data URIs).
- Panics reachable from agent-controlled input.
