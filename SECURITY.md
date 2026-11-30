# Security policy

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's private vulnerability reporting on this repository (Security tab, "Report a vulnerability"). Include the version, how to reproduce it and the impact you see.

You can expect an acknowledgement within a few days. Fixes are released as a new version and credited in the changelog unless you prefer otherwise.

## Scope

- The terminal, its control socket, the Claude panel and the plugin system are in scope.
- Plugins run with the permissions of the user who enabled them. The permission list in a plugin manifest is informed consent, not a sandbox, so a plugin doing what its manifest says is not a vulnerability. Escaping the plugin folder while importing an archive, or running anything before the user confirms, is.
- The control socket is local to the user's runtime directory and rejects other users. Anything that lets another user or another origin reach it is in scope.

## Supported versions

Only the latest release receives fixes.
