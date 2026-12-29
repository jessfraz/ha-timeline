// A view of the original evidence, not a new detection for every frame.
export function groupClips(rows, gap = 300) {
  const groups = [];
  for (const clip of [...rows].sort((a, b) => a.at - b.at)) {
    const name = (clip.correction || clip.label || "").toLowerCase();
    let group = groups.at(-1);
    const distinct = name && group?.name && name !== group.name;
    const related =
      group && (clip.camera === group.last || (name && name === group.name));
    if (
      !group ||
      distinct ||
      clip.at - group.end > gap ||
      (!related && clip.at - group.end > 35) ||
      clip.at - group.at > 1200
    ) {
      group = { at: clip.at, end: clip.at, last: clip.camera, name, clips: [] };
      groups.push(group);
    }
    group.name ||= name;
    group.last = clip.camera;
    group.end = Math.max(group.end, clip.at + clip.duration);
    group.clips.push(clip);
  }
  return groups.reverse().map((g) => {
    const best = [...g.clips].sort((a, b) => strength(b) - strength(a))[0];
    return {
      ...g,
      id: best.id,
      best,
      named: g.clips.some((c) => c.correction),
      count: Math.max(...g.clips.map((c) => c.count || 0)),
      saved: g.clips.some((c) => c.favorite),
    };
  });
}
const strength = (c) =>
  Number(Boolean(c.favorite)) * 6 +
  Number(Boolean(c.correction)) * 3 +
  (c.score || 0) +
  Number(Boolean(c.preview)) * 0.2 +
  Math.min(c.count || 0, 4) * 0.09;
export function visibleWildlife(data, { favorites = false } = {}) {
  return data.clips.filter(
    (c) =>
      c.kind === "animal" &&
      c.status !== "private" &&
      (!data.classify || c.status === "ready") &&
      (!favorites || c.favorite),
  );
}
export function fullReel(encounters) {
  return encounters.flatMap((g) => g.clips).sort((a, b) => a.at - b.at);
}

export function walkOptions(walk, at) {
  const age = at - walk.observed_at;
  const live = Boolean(
    walk.live && walk.observed_at != null && age >= 0 && age < 300,
  );
  const choices = [];
  for (const slot of walk.windows) {
    if (slot.at < at - 300 || (slot.station && !live)) continue;
    if (choices.every((w) => Math.abs(w.at - slot.at) >= 2 * 3600))
      choices.push(slot);
    if (choices.length === 3) break;
  }
  return { live, choices };
}

export function fastRefresh(active, liveOpen, pending) {
  return liveOpen || (["wildlife", "guide"].includes(active) && pending > 0);
}
export function stateAt(changes, at) {
  const result = new Map();
  for (const row of changes) {
    if (row.at > at || row.source.startsWith("event.")) continue;
    const last = result.get(row.source);
    if (!last || last.at < row.at) result.set(row.source, row);
  }
  return result;
}
const missing = (value) => value === "unavailable" || value === "unknown";
export function departure(data) {
  const rows = data.changes
    .filter((c) => c.source === data.presence)
    .sort((a, b) => a.at - b.at);
  return rows.findLast(
    (c, i) => !c.seed && c.value === "away" && rows[i - 1]?.value === "home",
  )?.at;
}
function cameraLinks(data, at, end, area, delivery = false) {
  const cameras = new Set(
    data.cameras
      .filter((c) =>
        delivery ? c.delivery : c.replay && area && c.area === area,
      )
      .map((c) => c.entity),
  );
  const from = delivery ? at - 600 : at - 15;
  const to = delivery ? at + 600 : Math.min(end + 15, at + 300);
  return data.clips
    .filter(
      (c) =>
        c.kind !== "animal" &&
        cameras.has(c.camera) &&
        c.at <= to &&
        c.at + c.duration >= from,
    )
    .sort((a, b) =>
      delivery
        ? Number(b.kind === "package") - Number(a.kind === "package") ||
          Math.abs(a.at - at) - Math.abs(b.at - at)
        : a.at - b.at,
    );
}
export function parcels(data) {
  return data.deliveries.map((p) => ({
    ...p,
    clips: cameraLinks(data, p.at, p.at, "", true),
  }));
}
export function incidents(data, until = data.now) {
  const items = [];
  const active = new Map();
  const last = new Map();
  const changes = data.changes
    .filter((c) => c.at <= until)
    .sort((a, b) => a.at - b.at);
  for (const c of changes) {
    const cover = c.source.startsWith("cover.");
    const unknown = missing(c.value);
    const previous = last.get(c.source);
    last.set(c.source, c.value);
    const event = c.source.startsWith("event.");
    // An identical reading or the first sample after a gap is a baseline,
    // not evidence that somebody left, closed a door, or flipped a switch.
    if (!event && (previous === c.value || missing(previous))) continue;
    if (cover) {
      const started = active.get(c.source);
      if (unknown) {
        if (started) {
          started.detail = "Last state unknown";
          started.end = c.at;
        }
        active.delete(c.source);
        continue;
      }
      if (c.value === "closed") {
        if (started) {
          started.detail = "Closed";
          started.end = c.at;
          started.done = true;
        } else if (!c.seed)
          items.push({ ...c, kind: "Access", detail: "Closed" });
        active.delete(c.source);
      } else if (!started && ["opening", "open", "closing"].includes(c.value)) {
        const item = {
          ...c,
          kind: "Access",
          detail: c.value === "closing" ? "Closing" : "Open",
          done: false,
        };
        active.set(c.source, item);
        items.push(item);
      } else if (started)
        started.detail = c.value === "closing" ? "Closing" : "Open";
      continue;
    }
    if (c.seed || unknown) continue;
    const kind = c.source.startsWith("event.")
      ? "Access"
      : c.source.startsWith("weather.")
        ? "Weather"
        : "House";
    if (c.source === "sun.sun") continue;
    const detail =
      c.value === "on"
        ? "On"
        : c.value === "off"
          ? "Off"
          : c.value.replaceAll("_", " ");
    items.push({ ...c, kind, detail });
  }
  for (const item of active.values()) item.ongoing = true;
  for (const event of items) {
    if (event.kind === "Access")
      event.clips = event.seed
        ? []
        : cameraLinks(data, event.at, event.end || until, event.area).filter(
            (x) => x.at <= until,
          );
    if (event.source.startsWith("cover.") && !event.seed) {
      const weather = [...changes]
        .reverse()
        .find((c) => c.at <= event.at && c.source.startsWith("weather."));
      event.weather =
        weather && !["unavailable", "unknown"].includes(weather.value)
          ? weather.value
          : "";
    }
  }
  for (const p of parcels(data))
    if (p.at <= until)
      items.push({
        ...p,
        kind: "Packages",
        name: p.title,
        detail: p.location_match
          ? "Carrier delivery scan"
          : "Carrier scan · location unverified",
        clips: p.location_match ? p.clips.filter((x) => x.at <= until) : [],
      });
  for (const t of data.tasks)
    if (t.at <= until)
      items.push({
        ...t,
        kind: "Maintenance",
        name: t.title,
        detail: "Completed",
      });
  for (const g of groupClips(
    visibleWildlife(data).filter((c) => c.at <= until),
  )) {
    items.push({
      ...g,
      kind: "Wildlife",
      name: g.name || "Animal",
      detail: "Wildlife TV",
    });
  }
  return items.sort((a, b) => b.at - a.at);
}

// A camera may be evidence for both an access event and a delivery. Never
// surface an unrelated, future, or duplicate clip as a second occurrence.
export function recordingTrail(events, from, until) {
  const clips = new Map();
  for (const event of events) {
    for (const clip of event.clips || []) {
      if (clip.at >= from && clip.at <= until) clips.set(clip.id, clip);
    }
  }
  return [...clips.values()].sort((a, b) => b.at - a.at);
}

export function findEvents(events, text) {
  const words = text
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean);
  return events.filter((e) => {
    const description = [
      e.name,
      e.kind,
      e.detail,
      e.value,
      e.weather,
      e.carrier,
      e.area,
      e.source?.startsWith("cover.") && e.done ? "opened closed" : "",
    ]
      .join(" ")
      .toLowerCase();
    return words.every((w) => description.includes(w));
  });
}

export function guide(encounters) {
  const index = new Map();
  for (const e of encounters) {
    const name = e.name || "Unidentified";
    if (!index.has(name)) index.set(name, []);
    index.get(name).push(e);
  }
  return [...index].map(([name, rows]) => ({
    name,
    rows,
    first: rows.at(-1).at,
    last: rows[0].at,
    best: [...rows].sort((a, b) => strength(b.best) - strength(a.best))[0],
  }));
}
export function highlights(encounters, max = 12) {
  const chosen = new Set();
  for (const s of guide(encounters)) chosen.add(s.best);
  for (const e of [...encounters].sort(
    (a, b) => strength(b.best) - strength(a.best),
  ))
    chosen.add(e);
  return [...chosen]
    .slice(0, max)
    .sort((a, b) => a.at - b.at)
    .map((x) => x.best);
}
export function solarTime(at, changes) {
  const transitions = changes
    .filter(
      (c) =>
        c.source === "sun.sun" &&
        !c.seed &&
        ["above_horizon", "below_horizon"].includes(c.value),
    )
    .sort((a, b) => Math.abs(a.at - at) - Math.abs(b.at - at));
  const nearest = transitions[0];
  if (!nearest || Math.abs(nearest.at - at) > 12 * 3600) return "";
  const offset = Math.round(Math.abs(at - nearest.at) / 60);
  const solar = nearest.value === "above_horizon" ? "sunrise" : "sunset";
  const delta =
    offset < 60
      ? offset + "m"
      : Math.floor(offset / 60) + "h " + (offset % 60) + "m";
  return offset === 0
    ? "At " + solar
    : delta + (at > nearest.at ? " after " : " before ") + solar;
}
export function localDay(at, zone) {
  const parts = Object.fromEntries(
    new Intl.DateTimeFormat("en-US", {
      timeZone: zone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
    })
      .formatToParts(at * 1000)
      .map((x) => [x.type, x.value]),
  );
  return [parts.year, parts.month, parts.day].join("-");
}
export function overnight(data) {
  const sun = data.changes
    .filter((x) => !x.seed && x.source === "sun.sun" && x.at <= data.now)
    .sort((a, b) => b.at - a.at);
  const set = sun.find((c) => c.value === "below_horizon")?.at;
  if (!set || data.now - set > 36 * 3600) return null;
  const rise = sun.find((c) => c.at > set && c.value === "above_horizon")?.at;
  return { start: set, end: rise || data.now };
}
