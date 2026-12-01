# Root access for a chat

An agent fixing your computer often needs root: to install a package, restart
a service or change a file in `/etc`. Without help, it stops at `sudo` and
waits until you come and type your password. Root access lets you approve that
work once, in the chat, with a passkey, from your computer or your phone.

## Setting it up

Run this once in a terminal. It asks for your password:

```
atelier sudo setup
```

It installs a small root helper as a system service and prints a setup code.
Open **Settings → Root access**, press **Add passkey**, enter the code, and let
the browser make a passkey (fingerprint, face or PIN).

A passkey belongs to the address Atelier was opened at. Add one on each device
you approve from. Setup lists the addresses it trusts: `localhost` and, when
remote access is on, your Tailscale name. If the second address changes, run
`atelier sudo setup` again. Run it again after updating Atelier too, so the
helper runs the new version.

To add a passkey later, get a new code with `sudo atelier sudo enroll-code`.
A code works for 10 minutes.

## What the agent asks for

The agent first finds the cause without root. Then it asks for a **grant**:

- a title and the evidence for it, in one line
- how long it lasts, in minutes
- exactly what it may do: packages to install, reinstall or remove; service
  actions (start, stop, restart, reload, enable, disable); and files to write

The chat shows the grant as a card. You can:

- **Approve** it with your passkey.
- **Edit** it first: untick anything you do not want, then approve the rest.
- **Deny** it.

Until you approve it, the grant does nothing. Once approved, the agent works
without asking again until the time is up or you press **Revoke**. If it finds
it needs more, it asks for only the added items. The card then says
"Wants N more", and the items already approved keep working.

### Full access

Some fixes cannot be listed, such as repairing the boot loader. For those an
agent can ask for **any command as root**. The card says so plainly. Where the
system has a snapshot tool (Timeshift, Snapper, or Time Machine on a Mac), a
snapshot is taken when you approve. Where it has none, the card says
"No rollback on this system". Prefer a listed grant when one will do.

## Undo

When a grant ends, its card lists what it changed. **Undo all** puts each change
back:

- a package it installed is removed, and one it removed is installed again
- a service is put back to how it was
- a file gets its old content back, or is deleted if the grant created it

This works on any file system. It does not need snapshots.

## Why it is safe

- Approval is a passkey signature over that grant's exact contents, checked
  by the root helper. An agent runs as you and can reach the helper, but it
  cannot make that signature. An approval for one grant does not work for
  another, or for different items.
- Adding a passkey needs a setup code that only root can make.
- The helper runs from its own root-owned copy of Atelier, so nothing you can
  write to can change what root runs.
- The helper takes package and service names that cannot be read as options,
  and file paths that are absolute and clean and do not pass through a
  symbolic link.
- Every action, allowed or refused, is written to an audit log:
  `atelier sudo log ID` shows a grant's log.

Root access needs Linux with systemd for now.
