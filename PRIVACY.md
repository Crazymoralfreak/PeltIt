# Privacy

PeltIt has no account, no analytics and no telemetry. Models, textures and settings stay on your computer.

## Outgoing connections

These are the only connections PeltIt is meant to make. Anything else is a bug; please report it.

| Connection | When | Can be turned off |
|---|---|---|
| Update check: `https://github.com/Crazymoralfreak/PeltIt/releases/latest/download/latest.json` | The installed copy, on start, at most once a day | Yes, in the settings |
| Update download from the GitHub release | Only after you choose "Update" | — |

Features that need other connections (model downloads, the assistant, ComfyUI) are added to this table in the same change that adds them.

## Secrets

Keys are kept in the system keyring: Windows Credential Manager, macOS Keychain or the Secret Service on Linux. They never go to settings files, logs or problem reports.
