---
name: atelier-devices
description: Windows, navigation, sync and notifications.
---

# Device actions

Select a device and window with `atelier device list` and `atelier device windows DEVICE`.
Use the returned IDs. For example, `atelier device open DEVICE --window WINDOW --chat CHAT`.

A queued action may still be offline. Check `atelier device pending DEVICE`,
then `atelier device acknowledgements DEVICE` for the request ID.
Verify the result with `atelier device screen DEVICE`. Respect private drafts.
Use `atelier notification list` to inspect notifications before changing delivery.
