---
name: atelier-system
description: App health, memory, disk, updates and remote access.
---

# System operations

Use `atelier system diagnose` for connectivity and dependency issues.
Check `atelier system logs` for recent events and `atelier update check`
for available versions.

- Disk — inspect `atelier storage usage` and `atelier storage preview` before cleanup.
- RAM — use `atelier memory processes`. Verify PID, start time and ownership
  before stopping a process. Saved agent memory uses `atelier-memory`.
- Access — inspect `atelier remote status` and `atelier remote diagnose`.
  Only change exposure, login services or installed versions within the user's authorization.
