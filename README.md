# Luna Clipboard

Clipboard history for the Luna environment: recently copied texts, a filter
across the entire content, pinning (`Ctrl+P` / star) and pasting back
(`Enter` / double-click). Pinned entries never fall out of the history.
The file `~/.config/luna/clipboard.conf` has permissions `0600`; the app does
not connect to the network.

## Building and running

```sh
cargo build --release --locked
cargo run --locked
cargo run --bin preview   # previews into docs/images
```

Requires the Selene compositor. `cargo` fetches libLuna from the repository
https://github.com/LunaDesktop/libLuna (in the Luna monorepo these are paths `../libluna`).
More: `docs/clipboard.md` in the Luna monorepo.

## Screenshots

![Luna Clipboard history](../../docs/images/clipboard-list.png)

![Empty clipboard](../../docs/images/clipboard-empty.png)

![About Luna Clipboard](../../docs/images/clipboard-about.png)
