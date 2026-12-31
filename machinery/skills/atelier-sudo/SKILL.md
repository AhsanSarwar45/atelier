---
name: atelier-sudo
description: Read before root operations. Request a grant once.
---

# Root access

Never run `sudo` or `pkexec`: nobody is there to type the password. Request a
grant; the user approves it once in the chat.

1. Find the cause without root: logs, `systemctl status`, versions, config files.
2. `atelier sudo request` with exactly what the fix needs, JSON on stdin:

```json
{"title": "Fix audio after the kernel update",
 "why": "wireplumber 0.5.6 crashes on 6.12 (journal: SIGSEGV in libspa-alsa)",
 "minutes": 60, "scope": "listed",
 "packages": {"install": [], "reinstall": ["wireplumber"], "remove": []},
 "services": [{"name": "wireplumber", "actions": ["restart"]}],
 "files": ["/etc/pipewire/pipewire.conf"],
 "commands": [["grub2-mkconfig", "-o", "/boot/grub2/grub.cfg"]]}
```

3. `atelier sudo wait ID`; exit 0 means approved. The user may untick items: read
   `atelier sudo status ID`. `approval` there means they are typing the password,
   so keep waiting; `problem` says why it failed.
4. Act with `atelier sudo package|service|write|run`. Anything not listed is
   refused. Need more: `atelier sudo extend ID` with only the new items.

- `why`: the evidence, in one line.
- `files`: single files; a trailing `/` allows the whole folder.
- `commands`: run exactly as listed, without a shell, and cannot be undone. List one
  only when no package, service or file entry does the job.
- `"scope": "anything"`: any command, no snapshot, no undo. Only when no list can
  describe the fix.
- Every action is logged. When the grant ends the user can undo the changes.
