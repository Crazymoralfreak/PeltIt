# Privacy

PeltIt has no account, no analytics and no telemetry. Models, textures and settings stay on your computer.

## Outgoing connections

These are the only connections PeltIt is meant to make. Anything else is a bug; please report it.

| Connection | When | Can be turned off |
|---|---|---|
| Update check: `https://github.com/Crazymoralfreak/PeltIt/releases/latest/download/latest.json` | The installed copy, on start, at most once a day | Yes, in the settings |
| Update download from the GitHub release | Only after you choose "Update" | — |
| Download of a neural network from the source shown on its card (GitHub, Hugging Face or NuGet) | Only after you press its button, run `peltit models`, or allow the assistant to download | — |
| The language model of the assistant | Only after you have set its address, when you send a message or look for models. A server on another computer needs a permission of its own | Yes, it is off at first |
| MCP servers you have added | When a server is turned on and when the assistant answers. One on another computer needs the same permission | Yes, there are none at first |

The assistant sends your messages, the shape and settings of the project, and what its tools have found, such as names of files in the folders you opened. It does not send models or textures. Chats are kept only on your computer.

Features that need other connections (ComfyUI) are added to this table in the same change that adds them.

## Secrets

Keys are kept in the system keyring: Windows Credential Manager, macOS Keychain or the Secret Service on Linux. They never go to settings files, logs or problem reports.
