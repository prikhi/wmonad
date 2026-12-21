# Security

## Report a vulnerability

Please report a security problem privately, not in a public issue.

1. Open the repository's **Security** tab on GitHub.
2. Choose **Report a vulnerability**, or go straight to
   <https://github.com/prikhi/wmonad/security/advisories/new>.
3. Say what an attacker can do, which version or commit you tested, and
   how to reproduce it.

Only you and the owner see the report. The owner answers in the
report, works out a fix with you there, and publishes an advisory once
the fix is out. Please give the owner a reasonable time to fix it
before you tell anyone else.

## What counts

docs/architecture.md, section 13, describes the threat model. In short:

- Programs that run unsandboxed as the same user are trusted. They can
  read the user's files already.
- Protections target sandboxed clients, other users and accidents.
- A buggy config or a WM crash must never unlock the session or expose
  anything.

So these are vulnerabilities, for example:

- another user, or a sandboxed client, reaching the control socket or a
  privileged Wayland protocol
- a window title or app id that reaches a shell or runs a command
- a crash or hang in the WM that unlocks the session or shows what a lock
  hides

A bug that needs code the user already runs unsandboxed is a normal bug.
Report it with the bug form.

## Supported versions

wmonad has no release yet. Reports apply to the `master` branch.
