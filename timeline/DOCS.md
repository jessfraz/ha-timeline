# Timeline

Timeline opens through Home Assistant ingress. The sidebar panel is
admin-only. The app uses the Supervisor's Home Assistant API credential,
which has broad access. It does not require a personal access token, a
public port, a camera password or direct database access.

## Start small

Choose entity IDs, not friendly names. Example configuration:

```yaml
entities:
  - cover.shed
  - event.shed_button
  - sun.sun
wildlife_cameras:
  - camera.meadow
replay_cameras:
  - camera.shed
classify: true
days: 7
history_days: 30
```

Save the options, start Timeline and open its web UI. The browser and the
app use Home Assistant's configured time zone for dates. Initial indexing
and model downloads take time. Without any cameras, House Rewind works with
Recorder alone.

### Rewind

- `entities`: discrete state sources. Use covers, events, locks, lights,
  binary sensors, switches, valves, weather, sun, climate, alarms, vacuums,
  fans, sirens and media players. Include `sun.sun` for overnight playback.
  The app stores projected states, not attributes or actor identities.
- `presence`: optional `person` entity. Stores home, away or unknown, not
  coordinates or zone names. An away baseline is not a departure.
- `replay_cameras`: Protect cameras assigned to the same Home Assistant area
  as a cover or event. Rewind offers nearby recordings, not a claim about
  what caused a state change.
- `maintenance`: opt in to completed items from
  [Maintenance](https://github.com/jessfraz/ha-maintenance). Timeline keeps
  completions it observes, not an invented history of past services.
- The Rewind clock sets the end of the event window. The preview shows the
  latest matching recording at or before that time, labeled with its actual
  recording time. Select **End** to return to the end of the range.
- A cover that's already open at the first observation doesn't have a known
  opening time. Rewind shows its baseline without attaching footage to it.
  Use **Range → Saved access clips** to revisit favorites from replay cameras,
  even after the original incident has rolled out of the history window.
- `history_days`: 1 to 365, at least `days`. The initial range depends on
  available source history. Timeline retains a baseline per state source to
  interpret later events. The UI loads up to 30,000 recent changes.

### Wildlife

- `wildlife_cameras`: UniFi Protect camera entities. Use one stream per
  physical camera. Enable animal detections and recording in Protect. The
  integration needs permission to read events, thumbnails and recordings.
- `days`: initial recording lookup, 1 to 31 days. Changing the value does not
  extend the NVR's retention policy. Live view is a sequence of snapshots,
  not a continuous stream or a guarantee of animal presence.
- `classify`: off by default. When enabled, the app downloads and verifies
  [SpeciesNet](https://github.com/google/cameratrapai) and
  [MegaDetector](https://github.com/agentmorris/MegaDetector) weights from
  Kaggle and GitHub. The model is run locally on CPU, one clip at a time.
  The image and model cache require several GB of free disk space. Use a
  machine with enough memory to run PyTorch alongside Home Assistant.
- Select a thumbnail to preview a visit. Select the large frame to play
  the recording shown, then browse other clips from that encounter.
- Use **Play all** for every clip in the selection, in time order, or
  **Play highlights** for up to twelve representative clips. Select
  **Overnight** to use sunset and sunrise, or **Favorites** for just the
  angles you saved. Typing a correction pauses playback.
- Optional `country` (three uppercase ISO letters) and `region` (two-letter
  US state with country `USA`) narrow the classifier's suggestions.
- A label needs support in at least two sampled frames. Counts are peak
  detections in one frame, not unique individuals. Mistakes are possible,
  especially with night vision or small subjects. Edit a name in the player;
  clear the correction to restore the machine suggestion.
- `rare_notify`: optional `notify.mobile_app_…` service. Set `rare_species`
  to a list of exact common names. Only a recent, high-scoring suggestion
  after a 90-day gap can send a passive text notification. No image is sent.
  Leave the service blank to avoid push notifications.

### Deliveries

Enable `packages` with the
[Packages integration](https://github.com/jessfraz/ha-packages) installed.
Choose `delivery_cameras` and optionally set `package_postcodes` to a list
of destination postal codes as strings. For scans without a postal code,
`package_localities` accepts a list of "City, State" strings in the carrier's
spelling. Keep these private. The postal code takes precedence. Timeline
omits known mismatches. An area match is not an address match.

Timeline checks inbound delivery scans, not estimates. If the location is
missing, review the candidates manually. Search ten minutes either side of
a scan or enter a time in Home Assistant's local time zone. The latter works
without a tracking record and never edits a shipment. Ambiguous clock changes
are not guessed. Packages remains the source of truth.

### Today

- `weather`: a weather entity with hourly forecasts. Optionally supply
  `temperature`, `wind`, `precipitation` (current rate) and `observation`
  (timestamp) sensor IDs for current conditions. Observation age must be
  under five minutes, even when the underlying feed is cached.
  `air_quality` is a current AQI sensor, not a forecast.
  The ranking compares weather, not the safety of a particular route.
- `import_meter`: a grid import energy statistic in Wh or kWh. Use just one
  meter, not a sum of grid and device readings. Optional `rack_power` is
  compared separately. Use a sensor in watts.
- The index compares a completed hour with the median of at least three
  similar hours in four weeks. It matches local hour and, if configured,
  outside temperature within 8°F and home/away status. A score of 100 means
  typical use, 110 means 10% less, and 90 means 10% more. Scores are bounded
  to 0–200. Missing data is not zero.

## Privacy and retention

Only enable trusted cameras. Mixed human and animal detections are excluded
from the wildlife feed when identified. The classifier can miss people.
Live snapshots, delivery and access footage may show people. Timeline
does not anonymize video and is not a security or safety system.

The source video is temporary. Playback copies are silent H.264, up to
90 seconds and 40 MiB each. The playback cache is approximately 768 MiB
and expires after a day. A favorite stores a separate local copy (4 GiB
total limit). Unsaving it removes the saved copy, not the NVR original.
Wildlife metadata and keyframes are kept for up to 366 days, other history
for the configured period. Older footage may be gone even when a thumbnail
remains. Removing a source hides it; it does not immediately erase old data.

Home Assistant backups contain the private settings and SQLite history.
Protect and encrypt them. Camera stills, saved clips, temporary videos and
models stay out of backups, including when Home Assistant uploads a backup
elsewhere. Favorites are local, not archival: a restored favorite can only
be played again if the NVR still has the recording. A restore may need to
download weights again. No footage is sent to a cloud classifier.
