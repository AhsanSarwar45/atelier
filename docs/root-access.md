# Root access for a chat

An agent fixing your computer often needs root: to install a package, restart
a service or change a file in `/etc`. Without help, it stops at `sudo` and
waits until you come and type your password. Root access lets you approve that
work once, in the chat, with a passkey, from your computer or your phone.

## Setting it up

Open **Settings → Root access** and press **Enable**. Your computer's password
window opens. Enter your password there. Atelier installs a small root helper
as a system service.

Your password is only checked by the system. Atelier never sees or stores it.

Run `atelier sudo setup` again after updating Atelier, so the root helper runs
the new version.

## Approving

- **On the computer Atelier runs on**, press **Approve** in the chat. Your
  computer's password window opens. You need no passkey here.
- **From your phone or another device**, approve with a passkey. Open Atelier
  on that device, go to **Settings → Root access** and press **Add passkey**.
  The password window then opens on the computer, so add it while you are
  there. If you are away from the computer, press **Use setup code** and, on
  the computer, run:

  ```
  sudo /usr/local/libexec/atelier/atelier-root-helper sudo enroll-code
  ```

  The code is only for adding the passkey and expires after 10 minutes.

A passkey belongs to the address Atelier was opened at: your Tailscale name
when remote access is on. If that name changes, run `atelier sudo setup` again.

How long an agent keeps root access is set on each request.

## What the agent asks for

The agent first finds the cause without root. Then it asks for a **grant**:

- a title and the evidence for it, in one line
- how long it lasts, in minutes
- exactly what it may do: packages to install, reinstall or remove; service
  actions (start, stop, restart, reload, enable, disable); and files to write

The chat shows the grant as a card. You can:

- **Approve** it with your computer password, or with a passkey from another
  device.
- **Edit** it first: untick anything you do not want, then approve the rest.
- **Deny** it.

Until you approve it, the grant does nothing. Once approved, the agent works
without asking again until the time is up or you press **Revoke**. If it finds
it needs more, it asks for only the added items. The card then says
"Wants N more", and the items already approved keep working.

### Full access

A listed grant can also name exact commands, such as
`grub2-mkconfig -o /boot/grub2/grub.cfg`. The agent can run only those, with
exactly those arguments. A command cannot be undone, so the card lists each
one under **Run**, and you can untick it before approving.

Some fixes cannot be listed at all. For those an agent can ask for **any
command as root**. The card says so plainly. Where the system has a snapshot
tool (Timeshift, Snapper, or Time Machine on a Mac), a snapshot is taken when
you approve, and the grant starts once it is done. The card says "Taking a
timeshift snapshot" meanwhile; a full snapshot can take several minutes.
Where the system has none, the card says "No rollback on this system".
Prefer a listed grant when one will do.

While you type your password, the card says "Waiting for your password in the
system window". If the approval fails (you cancel the window, or the snapshot
cannot be taken), the card says why and you can approve again.

## Undo

When a grant ends, its card lists what it changed. **Undo all** puts each change
back:

- a package it installed is removed, and one it removed is installed again
- a service is put back to how it was
- a file gets its old content back, or is deleted if the grant created it

This works on any file system. It does not need snapshots.

## Why it is safe

- Approval is either your password, typed into the system's password window,
  or a passkey signature. Both name that grant's exact contents, which the
  root helper checks. An agent runs as you and can reach the helper, but it
  has neither your password nor your passkey. An approval for one grant does
  not work for another, or for different items.
- Adding a passkey needs a setup code that only root can make.
- The root helper runs from its own root-owned copy of Atelier, so nothing you can
  write to can change what root runs.
- The root helper takes package and service names that cannot be read as options,
  and file paths that are absolute and clean and do not pass through a
  symbolic link.
- Every action, allowed or refused, is written to an audit log:
  `atelier sudo log ID` shows a grant's log.

Root access needs Linux with systemd for now.
