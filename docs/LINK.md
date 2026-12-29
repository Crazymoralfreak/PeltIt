# The link with Blender

How the add-on in [blender/peltit_link](../blender/peltit_link) talks to PeltIt. Any program on the same computer can do the same.

## Finding PeltIt

While the link is on, PeltIt listens on a free port of `127.0.0.1` and writes a card:

```json
{ "protocol": 1, "port": 50123, "key": "…" }
```

| System | Place of the card |
|---|---|
| Windows | `%LOCALAPPDATA%\PeltIt\link.json` |
| macOS | `~/Library/Application Support/PeltIt/link.json` |
| Linux | `$XDG_DATA_HOME/PeltIt/link.json`, else `~/.local/share/PeltIt/link.json` |

`PELTIT_LINK` names another file for both sides. The key opens one connection, then the card gets a new one: read the card anew before every attempt. The card goes away with the link.

## Talking

It is a WebSocket without extensions. Requests with an `Origin` are refused, so a web page cannot join.

1. The client sends text: `{ "protocol": 1, "key": "…", "program": "Blender 5.3" }`.
2. PeltIt answers `{ "type": "welcome", "protocol": 1 }`, or `{ "type": "version", "protocol": … }` if it speaks another version, or ends the connection.
3. The client sends a header as text and then its data as binary messages. It waits for the answer before the next one.

A model is one GLB:

```json
{ "type": "model", "slot": "low", "name": "Crate", "live": false, "bytes": 123456 }
```

`slot` is `high`, `low`, `cage` or `decals`. `live` is true for an update that nobody asked for: PeltIt takes it only while the model sent before is still in that place.

A material is up to five PNG files, one message each, in the order of the list:

```json
{ "type": "material", "name": "Red paint", "maps": [{ "channel": "base_color", "bytes": 2345 }] }
```

`channel` is `base_color`, `metallic`, `roughness`, `normal` (green up) or `emissive`.

The answer is `{ "type": "taken" }` or `{ "type": "refused", "reason": "…" }`:

| Reason | Meaning |
|---|---|
| `busy` | A tour is running; try again |
| `not_linked` | Another project or model is there; the user has to send it again |
| `damaged` | It could not be read |
| `disk` | It could not be written |
| `internal` | A fault of PeltIt |

Limits: 2 GiB for one thing sent, 8 clients. The bytes must be exactly as many as the header says.

## Checking it

`cargo test -p peltit-live` checks the server. With `PELTIT_BLENDER` set to the program of Blender, `cargo test -p peltit-app -- --ignored a_real_blender_is_linked` installs the add-on into a folder of its own and goes through sending, updating and a lost link.
