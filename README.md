# Timeline

<img src="timeline/icon.png" width="64" height="64" alt="Timeline">

Replay Home Assistant events, find a delivery on camera, or watch last
night's wildlife. Timeline uses the recordings you already have. It doesn't
run a second NVR.

- **Wildlife TV** groups nearby animal detections into encounters. Watch
  every camera angle in order, play the highlights, follow live snapshots
  or save a silent clip. Optional SpeciesNet analysis suggests names from
  multiple frames on your own machine.
- **Field guide** keeps first and last sightings, favorite recordings, a
  camera activity map and a highlights reel. Correct a name without losing
  the original suggestion.
- **House Rewind** shows what was known at a point in time. Scrub through
  state changes, search an incident, or look back to the last time you left.
- **Package Detective** puts inbound delivery scans next to possible video
  evidence. A nearby timestamp is not proof of delivery.
- **Today** compares dog-walking weather and shows how the last complete
  hour of grid use compares with similar hours.

## Install

Add this repository under **Settings → Apps → Install app → Repositories**:

```text
https://github.com/jessfraz/ha-timeline
```

Install **Timeline**, select your sources on the Configuration tab and start
the app. Only selected sources are indexed. Start with one entity and one
UniFi Protect camera. [Configuration and privacy](timeline/DOCS.md) covers
optional inputs, downloads, limits, retention and backups.

## Code

One Rust service, a [Dropshot](https://github.com/oxidecomputer/dropshot)
API, SQLite, and a browser UI using
[Home Assistant App Kit](https://github.com/jessfraz/ha-app-kit).
The Python worker receives only sampled frames and optional coarse region
codes, never Home Assistant credentials. No browser-side model or CDN.

```sh
nix develop
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
node --test tests/domain.mjs
python3 -m unittest discover -s tests -p '*_test.py'
cargo run --locked -- --openapi
```

Use `uv sync --frozen` for local inference. For a one-shot, read-only check
outside Supervisor, put a private JSON options file and data directory
outside the checkout. Set `HOME_ASSISTANT_URL` to an HTTPS origin and
`HOME_ASSISTANT_TOKEN` through your credential manager. Then run:

```sh
cargo run --locked -- --probe --options "$OPTIONS" --data "$DATA"
```

Add `--analyze-one --worker "$PWD/worker/identify.py"` and
`--python "$PWD/.venv/bin/python"` to analyze one pending recording. Probe
mode does not open a listener or send notifications. Do not commit options,
exports, databases, photos, recordings or model files.

Source: [MIT](LICENSE) and [Apache-2.0](LICENSE-Apache-2.0). Third-party
software and model weights retain their respective licenses.
