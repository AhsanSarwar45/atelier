---
name: atelier-sudo
description: Read before any command that needs root (sudo, dnf, apt, systemctl, editing /etc). Ask the owner for a grant once instead of stopping at a password prompt.
---

# Atelier root access

Never run `sudo` or `pkexec` yourself: they wait for a password nobody is
there to type. Ask the owner for a grant instead. They approve it once in the
chat, with their password or a passkey, and you then work without asking again
until it ends.

| Do | Run |
|---|---|
| Ask for a grant | `atelier sudo request` with the grant's JSON on stdin |
| Wait for the answer (exit 0 means approved) | `atelier sudo wait ID` |
| Install, reinstall or remove listed packages | `atelier sudo package install ID NAME...` |
| Start, stop, restart, reload, enable or disable a listed service | `atelier sudo service ID restart NAME` |
| Write a listed file | `atelier sudo write ID /etc/PATH < FILE` |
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

- `why` is the evidence, in one line. The owner reads it on their phone.
- A file entry ending in `/` allows every file under that folder. List single
  files when you can.
- The command prints the card, so the chat shows it. Then run `atelier sudo
  wait ID`. The owner may untick items, so read what `status` says was
  approved.
- If you find later that you need more, `extend` asks only for the new items.
  Everything already approved keeps working meanwhile.
- `"scope": "anything"` lets `run` take any command. Ask for it only when no
  list can describe the fix, such as repairing the boot loader. `request`
  says whether the system can roll back.

## What happens

Anything not listed is refused. Every action, allowed or refused, is logged.
When the grant ends, the owner can undo all its changes.
