# Security policy

## Supported versions

The latest release on the default branch receives security fixes.

## Reporting a vulnerability

Please do not open public issues for security problems. Report them privately
to the maintainer contact listed in the repository settings (the private
contact is not yet documented here - owner decision).

Include: affected version, a minimal reproduction, and the impact you
observed. LeanCode stores exact tool-output bytes under `~/.leancode/blobs`
(0600) and can redact secret-looking values in logs - if you find a leak path,
report it privately.
