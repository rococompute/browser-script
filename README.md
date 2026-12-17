# BrowserScript

BrowserScript runs line-oriented, Tcl-style browser instructions from a `.bs` file in an existing Chromium session.

```sh
bs --endpoint "$(browser)" review.bs
```

Kykeon's `browser` command provides a CDP WebSocket endpoint. You can also supply a browser or page `ws://` DevTools URL directly. With a browser endpoint, BrowserScript attaches to the first page target or creates one if needed.

```tcl
open https://yev.bar/
wait text body -timeout 15s
print [location] [text body]
```

Each line contains one command. Use single or double quotes around selectors containing spaces or brackets and around multiword values. For example, `expect [text 'label[for=task]'] 'New task'` checks the text of a label. Inside either kind of quoted string, a backslash escapes the next character. A line starting with `#` is a comment. Brackets evaluate a query, and `$name` reads a variable.

| Instruction | Behavior |
| --- | --- |
| `open URL` | Navigate the current tab and wait for the new document to commit. |
| `preview FILE.html` | Load a self-contained guest HTML file at a private test origin inside Chromium. Keep the script connected for reloads. This exercises page behavior independently of the app’s HTTP server. |
| `fill SELECTOR VALUE`, `focus SELECTOR`, `click SELECTOR` | Replace a text field, focus an element, or activate it. |
| `press KEY` | Send Enter, Tab, Space, Escape, or Backspace to the focused element. |
| `reload` | Reload the current document and wait for the new document to commit. |
| `expect QUERY VALUE` | Fail the script when the query differs from the expected value. `[exists SELECTOR]` and `[checked SELECTOR]` return booleans. |
| `wait text SELECTOR -timeout 15s` | Wait for nonempty rendered text. The default is 15 seconds. Durations accept seconds or milliseconds. |
| `[location]` | Read the current URL after redirects. |
| `[text SELECTOR]` | Read trimmed rendered text from the first matching element. |
| `[links -same-origin -unique -limit 3]` | Collect link URLs in document order. Each filter is optional. |
| `set name VALUE` | Store a string or query result. |
| `foreach name $pages {` | Run the following lines for each item. Close the block with a line containing `}`. |
| `print VALUE ...` | Write a tab-separated line to standard output. |

[Example script](examples/review.bs)

## Build and test

Run `make build` with Rust, Cargo and Soma installed. Set `SOMA` to the compiler executable if needed. Soma defines the page queries. Rust implements the interpreter and WebSocket transport. The resulting `target/release/bs` is standalone. Chromium evaluates the built-in page queries through CDP.

For Kykeon, install the Rust target with `rustup target add aarch64-unknown-linux-musl` and run `make guest`. When this checkout is beside Kykeon, new browser-enabled agents can use the guest build as `/usr/bin/bs`. Set `KYKEON_BROWSER_SCRIPT` to select a guest binary from another location.

Run `make test` for the local Chromium integration test. Set `CHROME` to the Chrome executable on systems outside the default macOS installation.
