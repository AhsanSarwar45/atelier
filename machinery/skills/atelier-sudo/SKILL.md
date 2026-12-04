---
name: atelier-sudo
description: Read before any command that needs root (sudo, dnf, apt, systemctl, editing /etc). Ask the user for a grant once instead of stopping at a password prompt.
---

# Atelier root access

Never run `sudo` or `pkexec` yourself: they wait for a password nobody is
there to type. Ask the user for a grant instead. They approve it once in the
chat, with their password or a passkey, and you then work without asking again
until it ends.

| Do | Run |
|---|---|
| Ask for a grant | `atelier sudo request` with the grant's JSON on stdin |
| Wait for the answer (exit 0 means approved) | `atelier sudo wait ID` |
| Install, reinstall or remove listed packages | `atelier sudo package install ID NAME...` |
| Start, stop, restart, reload, enable or disable a listed service | `atelier sudo service ID restart NAME` |
| Write a listed file | `atelier sudo write ID /etc/PATH < FILE` |
| Run a listed command, exactly as listed | `atelier sudo run ID -- PROGRAM ARG...` |
| Ask for more items on a grant | `atelier sudo extend ID` with the added items' JSON on stdin |
| Run any command (full-access grant only) | `atelier sudo run ID -- COMMAND ...` |
| See a grant, every grant, or every action tried under one | `atelier sudo status ID`, `atelier sudo list`, `atelier sudo log ID` |

## Asking

Find the cause first without root: logs, `systemctl status`, package versions
and config files need none. Then ask for exactly what the fix needs:

```json
{"title": "Fix audio after the kernel update",
 "why": "wireplumber 0.5.6 crashes on 6.12 (journal: SIGSEGV in libspa-alsa)",
 "minutes": 60, "scope": "listed",
 "packages": {"install": [], "reinstall": ["wireplumber"], "remove": []},
 "services": [{"name": "wireplumber", "actions": ["restart"]}],
 "files": ["/etc/pipewire/pipewire.conf"]}
```

- `why` is the evidence, in one line. The user reads it on their phone.
- A file entry ending in `/` allows every file under that folder. List single
  files when you can.
- `"commands"` lists commands a fix must run, each as its program and
  arguments: `[["grub2-mkconfig", "-o", "/boot/grub2/grub.cfg"]]`. `run`
  takes only those, with exactly those arguments, and no shell. A command
  cannot be undone, so list one only when no package, service or file
  entry does the job. Write a file and run one command (changing the boot
  menu, rebuilding the initramfs) is a listed grant, not full access.
- The command prints the card, so the chat shows it. Then run `atelier sudo
  wait ID`. The user may untick items, so read what `status` says was
  approved. While the user types their password or a snapshot is taken,
  `status` shows `approval` and the grant is still `waiting`; keep waiting.
  If an approval fails, `problem` says why.
- If you find later that you need more, `extend` asks only for the new items.
  Everything already approved keeps working meanwhile.
- `"scope": "anything"` lets `run` take any command. Ask for it only when no
  list can describe the fix, such as reinstalling the boot loader from a
  rescue shell. `request` says whether the system can roll back. Approving
  it takes a full system snapshot first, which can take many minutes.

## What happens

Anything not listed is refused. Every action, allowed or refused, is logged.
When the grant ends, the user can undo all its changes.
