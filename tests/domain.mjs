import { test } from "node:test";
import assert from "node:assert/strict";
import {
  groupClips,
  highlights,
  incidents,
  parcels,
  departure,
  stateAt,
  overnight,
  visibleWildlife,
  fullReel,
  fastRefresh,
  walkOptions,
  findEvents,
  recordingTrail,
  localDay,
} from "../web/timeline.js";
const clip = (id, at, overrides = {}) => ({
  id,
  at,
  camera: "field",
  kind: "animal",
  duration: 9,
  label: "deer",
  status: "ready",
  ...overrides,
});
test("encounters are neither alert counts nor sums of animals", () => {
  const c = [
    clip("b", 120, { score: 0.83, count: 2 }),
    clip("a", 100, { count: 1 }),
    clip("c", 126, { count: 3 }),
    clip("d", 135, { label: "hare" }),
  ];
  const results = groupClips(c);
  assert.equal(results.length, 2);
  assert.equal(results[1].best.id, "b");
  assert.equal(results[1].count, 3);
  assert.deepEqual(
    results[1].clips.map((v) => v.id),
    ["a", "b", "c"],
  );
  assert.deepEqual(
    highlights(results).map((x) => x.id),
    ["b", "d"],
  );
  assert.equal(groupClips([...c, clip("e", 600)]).length, 3);
});
test("private or pending clips do not appear as classified wildlife", () => {
  const clips = ["native", "pending", "private", "ready", "unreadable"].map(
    (status, i) => clip(String(i), i, { status }),
  );
  assert.equal(visibleWildlife({ classify: true, clips }).length, 1);
});
const row = (source, at, value, area = "Workshop", seed = false) => ({
  source,
  at,
  value,
  area,
  name: "Side door",
  seed,
});
const house = {
  now: 500,
  history_days: 3,
  cameras: [
    { entity: "workshop", area: "Workshop", replay: true, delivery: true },
    { entity: "road", area: "Drive", replay: true },
  ],
  deliveries: [],
  tasks: [],
  presence: "person.visitor",
  changes: [
    row("cover.workshop", 100, "opening"),
    row("cover.workshop", 112, "open"),
    row("cover.workshop", 143, "closing"),
    row("cover.workshop", 155, "closed"),
    row("weather.local", 90, "rainy"),
  ],
  clips: [
    clip("1", 101, { kind: "person", camera: "workshop" }),
    clip("2", 108, { kind: "vehicle", camera: "road" }),
  ],
};
test("rewinding before closure cannot see the future", () => {
  const future = incidents(house);
  assert.equal(future[0].end - future[0].at, 55);
  assert.equal(future[0].done, true);
  assert.equal(future[0].clips.length, 1);
  assert.equal(findEvents(future, "side open rain").length, 1);
  const early = incidents(house, 120);
  assert.equal(early[0].detail, "Open");
  assert(!early[0].done);
  assert.equal(stateAt(house.changes, 120).get("cover.workshop").value, "open");
});
test("a gap never becomes a successful closure", () => {
  const data = {
    ...house,
    changes: [...house.changes, row("cover.workshop", 150, "unavailable")],
  };
  const items = incidents(data);
  assert(!items.some((x) => x.done));
  assert(items.some((x) => x.detail === "Last state unknown"));
});
test("date, sunset and departures use local evidence, not an assumed default", () => {
  const changes = [
    row("person.visitor", 90, "away", "", true),
    row("sun.sun", 150, "below_horizon"),
    row("sun.sun", 400, "above_horizon"),
  ];
  assert.equal(departure({ ...house, changes }), undefined);
  assert.deepEqual(overnight({ ...house, changes }), { start: 150, end: 400 });
  assert.equal(localDay(1704067200, "America/Chicago"), "2023-12-31");
});
test("only opted-in delivery cameras supply evidence within the scan window", () => {
  const data = {
    ...house,
    deliveries: [
      { id: "demo", at: 120, location_match: false },
      { id: "far", at: 1220 },
    ],
  };
  assert.deepEqual(
    parcels(data).map((p) => p.clips.length),
    [1, 0],
  );
  assert.equal(incidents(data).find((e) => e.id === "demo").clips.length, 0);
});
test("a recovered reading is not a departure or a new household event", () => {
  const source = "person.visitor";
  const changes = [
    row(source, 100, "home", "", true),
    row(source, 140, "unavailable"),
    row(source, 150, "away"),
    row("cover.shop", 160, "unknown"),
    row("cover.shop", 165, "closed"),
  ];
  const data = { ...house, changes };
  assert.equal(departure(data), undefined);
  assert.deepEqual(incidents(data), []);
  changes.push(
    row(source, 220, "home"),
    row(source, 270, "away"),
    row(source, 360, "away"),
  );
  assert.equal(departure(data), 270);
  assert.equal(incidents(data).length, 2);
});

test("a saved sighting does not play unsaved angles or private clips", () => {
  const clips = [
    clip("unselected", 120),
    clip("chosen", 125, { favorite: true }),
    clip("hidden", 127, { status: "private", favorite: true }),
    clip("truck", 130, { kind: "vehicle", favorite: true }),
  ];
  const data = { classify: true, clips };
  const favorites = groupClips(visibleWildlife(data, { favorites: true }));
  assert.deepEqual(
    favorites.flatMap((g) => g.clips.map((c) => c.id)),
    ["chosen"],
  );
  assert.deepEqual(
    visibleWildlife({ ...data, classify: false }).map((c) => c.id),
    ["unselected", "chosen"],
  );
});
test("an existing open cover can span a rewind window without inventing its start", () => {
  const data = {
    ...house,
    changes: [
      row("cover.workshop", 100, "open", "Workshop", true),
      row("cover.workshop", 130, "closing"),
      row("cover.workshop", 150, "closed"),
    ],
  };
  const earlier = incidents(data, 120);
  assert.equal(earlier.length, 1);
  assert.equal(earlier[0].seed, true);
  assert.equal(earlier[0].detail, "Open");
  assert.equal(earlier[0].done, false);
  assert.equal(earlier[0].clips.length, 0);
  const later = incidents(data);
  assert.equal(later.length, 1);
  assert.equal(later[0].at, 100);
  assert.equal(later[0].end, 150);
  assert.equal(later[0].done, true);
  assert.equal(later[0].clips.length, 0);
  const interrupted = incidents({
    ...data,
    changes: [...data.changes, row("cover.workshop", 120, "unavailable")],
  });
  assert.equal(interrupted.find((e) => e.seed)?.detail, "Last state unknown");
  assert(!interrupted.some((e) => e.done));
});

test("playing a reel keeps the selected angles in chronological order", () => {
  const encounters = groupClips([
    clip("third", 1200),
    clip("second", 105),
    clip("first", 100),
  ]);
  assert.deepEqual(
    fullReel(encounters).map((c) => c.id),
    ["first", "second", "third"],
  );
  assert.equal(encounters[0].best.id, "third");
  assert(incidents(house, 118).some((e) => e.ongoing));
  assert(!incidents(house).some((e) => e.ongoing));
});

test("only a live view or a processing wildlife gallery needs rapid refresh", () => {
  for (const tab of ["wildlife", "guide", "rewind", "parcels", "day"]) {
    assert.equal(fastRefresh(tab, false, 0), false);
    assert.equal(
      fastRefresh(tab, false, 2),
      ["wildlife", "guide"].includes(tab),
    );
  }
  assert.equal(fastRefresh("wildlife", true, 0), true);
});

test("a cached station slot expires relative to its measurement, not the last fetch", () => {
  const walk = {
    live: true,
    observed_at: 100,
    windows: [
      { station: true, at: 300 },
      { at: 3600 },
      { at: 7200 },
      { at: 10800 },
      { at: 18000 },
    ],
  };
  assert(walkOptions(walk, 399).live);
  assert.equal(walkOptions(walk, 399).choices[0].at, 300);
  assert.deepEqual(walkOptions(walk, 400), {
    live: false,
    choices: [{ at: 3600 }, { at: 10800 }, { at: 18000 }],
  });
  assert(!walkOptions(walk, 99).live);
  assert(!walkOptions({ ...walk, observed_at: null }, 300).live);
});

test("the Rewind strip only shows distinct evidence inside the selected window", () => {
  const shared = clip("shared", 20);
  const latest = clip("now", 30);
  const events = [
    { clips: [clip("before", 19), shared] },
    { clips: [latest, shared, clip("later", 31)] },
    { kind: "Weather" },
  ];
  assert.deepEqual(recordingTrail(events, 20, 30), [latest, shared]);
  assert.deepEqual(recordingTrail(events, 20, 20), [shared]);
  assert.deepEqual(recordingTrail(events, 21, 29), []);
});
